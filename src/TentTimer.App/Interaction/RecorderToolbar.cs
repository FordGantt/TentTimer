#if WINDOWS
using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Platform;
using Avalonia.Threading;
using TentTimer.App.Advanced;
using TentTimer.Core;
using TentTimer.Platform.Windows;
using UI = TentTimer.App.Advanced.AdvancedUi;

namespace TentTimer.App.Interaction;

/// <summary>Recording exists only for the lifetime of this visible topmost window.</summary>
internal sealed class RecorderToolbar : Window
{
    readonly TextBlock title = UI.Text("", "label");
    readonly TextBlock application = UI.Text("", "caption");
    readonly TextBlock countdown = UI.Text("", "digits");
    readonly TextBlock count = UI.Text("", "caption");
    readonly Border indicator = new() { Name = "RecorderIndicator", Width = 11, Height = 11, CornerRadius = new CornerRadius(6) };
    readonly Button pause = UI.Button("PauseRecorder", T("Pause"), "tonal");
    readonly Button stop = UI.Button("FinishRecorder", T("Stop"), "primary");
    readonly TextBlock pauseLabel;
    readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromMilliseconds(100) };
    WindowsMouseRecorder? recording;
    CancellationToken cancelToken;
    RecorderState? state;
    bool attached;

    static string T(string name) => Words.Get("Interaction." + name);

    public RecorderToolbar()
    {
        Title = "TentTimer · " + T("Title");
        WindowDecorations = WindowDecorations.None;
        TransparencyLevelHint = [WindowTransparencyLevel.Transparent];
        Background = Brushes.Transparent;
        FlowDirection = UiText.Culture.TextInfo.IsRightToLeft ? FlowDirection.RightToLeft : FlowDirection.LeftToRight;
        WindowStartupLocation = WindowStartupLocation.CenterOwner;
        SizeToContent = SizeToContent.Height;
        CanResize = false;
        ShowInTaskbar = true;
        Topmost = true;
        Width = 416;
        MinWidth = 310;
        var grip = UI.Icon("Icon.Grip", 18);
        title.VerticalAlignment = countdown.VerticalAlignment = VerticalAlignment.Center;
        countdown.FontSize = 18;
        title.Name = "RecorderStatus";
        var handle = UI.Pair(UI.Pair(grip, UI.Pair(indicator, title, true, 8), true, 8), countdown);
        handle.Background = Brushes.Transparent;
        handle.Cursor = new(Avalonia.Input.StandardCursorType.SizeAll);
        ToolTip.SetTip(handle, T("DragBar"));
        handle.PointerPressed += (_, e) =>
        {
            if (!e.GetCurrentPoint(this).Properties.IsLeftButtonPressed) return;
            BeginMoveDrag(e);
            Dispatcher.UIThread.Post(KeepOnScreen);
        };
        application.TextTrimming = TextTrimming.CharacterEllipsis;
        application.TextWrapping = TextWrapping.NoWrap;
        application.FlowDirection = FlowDirection.LeftToRight;
        var details = UI.Pair(application, count);
        var cancel = UI.Button("DiscardRecording", T("Cancel"), "plain");
        var actions = new Grid { ColumnDefinitions = new("*,*,*"), ColumnSpacing = 6 };
        pauseLabel = (TextBlock)pause.Content!;
        Button[] buttons = [cancel, pause, stop];
        for (var i = 0; i < buttons.Length; i++)
        {
            var button = buttons[i];
            // Long localized labels stay on one line without shrinking the click area.
            button.Padding = new Thickness(4, 7);
            var label = (TextBlock)button.Content!;
            label.TextWrapping = TextWrapping.NoWrap;
            button.Content = null;
            button.Content = new Viewbox
            {
                Child = label, Stretch = Stretch.Uniform, StretchDirection = StretchDirection.DownOnly
            };
            button.HorizontalAlignment = HorizontalAlignment.Stretch;
            Grid.SetColumn(button, i);
            actions.Children.Add(button);
        }
        var card = UI.Card(UI.Column(10, handle, details, actions), "SurfaceBrush", 16, 20);
        card.BorderThickness = new Thickness(1);
        card.Bind(Border.BorderBrushProperty, card.GetResourceObservable("StrongOutlineBrush"));
        Content = Space.SpaceEnvironment.Frame(this, card, 18);
        cancel.Click += (_, _) => Close();
        pause.Click += (_, _) =>
        {
            if (recording is null) return;
            if (recording.State == RecorderState.Paused) recording.Resume();
            else recording.Pause();
            Refresh();
        };
        stop.Click += (_, _) =>
        {
            recording?.Dispose();
            Close(recording?.Result);
        };
        Opened += (_, _) =>
        {
            if (Screens.ScreenFromWindow(this) is not { } screen) return;
            var work = screen.WorkingArea;
            Width = Math.Clamp(work.Width / screen.Scaling - 16, MinWidth, 416);
            Position = new PixelPoint(work.X + Math.Max(0, (work.Width - (int)(Width * screen.Scaling)) / 2),
                work.Y + (int)(16 * screen.Scaling));
        };
        ActualThemeVariantChanged += (_, _) => UpdateIndicator();
        Present(RecorderState.Waiting, null, TimeSpan.Zero, 0, 0);
        pause.IsEnabled = stop.IsEnabled = false;
    }

    void KeepOnScreen()
    {
        if (!IsVisible || WindowState != WindowState.Normal || Screens.ScreenFromWindow(this) is not { } screen) return;
        var area = screen.WorkingArea;
        var size = PixelSize.FromSize(ClientSize, screen.Scaling);
        var location = new PixelPoint(
            Math.Clamp(Position.X, area.X, Math.Max(area.X, area.Right - size.Width)),
            Math.Clamp(Position.Y, area.Y, Math.Max(area.Y, area.Bottom - size.Height)));
        if (Position != location) Position = location;
    }

    internal void Attach(Func<nint, WindowsMouseRecorder> begin, CancellationToken cancel)
    {
        cancelToken = cancel;
        Closing += (_, _) => Detach();
        Closed += (_, _) => Detach();
        Opened += (_, _) =>
        {
            // Wait until the toolbar has been painted before allowing any registration.
            timer.Tick += (_, _) =>
            {
                if (cancel.IsCancellationRequested) { Close(); return; }
                try
                {
                    if (recording is null)
                    {
                        var handle = this.TryGetPlatformHandle()?.Handle ?? 0;
                        recording = begin(handle);
                        Win32Properties.AddWndProcHookCallback(this, OnWindowMessage);
                        attached = true;
                        pause.IsEnabled = stop.IsEnabled = true;
                    }
                    KeepOnScreen();
                    recording.Pulse();
                    Refresh();
                    if (recording.State is RecorderState.Failed or RecorderState.Complete) Detach();
                }
                catch (Exception error)
                {
                    Detach();
                    ShowError(error);
                }
            };
            timer.Start();
        };
    }

    void Detach()
    {
        timer.Stop();
        recording?.Dispose();
        if (!attached) return;
        attached = false;
        Win32Properties.RemoveWndProcHookCallback(this, OnWindowMessage);
    }

    nint OnWindowMessage(nint hwnd, uint message, nint wParam, nint lParam, ref bool handled)
    {
        // This callback belongs only to our own toolbar window, and never consumes the message.
        if (message != 0x00FF || recording is null || cancelToken.IsCancellationRequested) return 0;
        try { recording.ReadMouse(lParam); }
        catch (Exception error)
        {
            recording.Dispose();
            Dispatcher.UIThread.Post(() => { Detach(); ShowError(error); });
        }
        return 0;
    }

    void ShowError(Exception error)
    {
        Present(RecorderState.Failed, null, TimeSpan.Zero, recording?.Count ?? 0, recording?.Skipped ?? 0);
        title.Text = error switch
        {
            StepException e => Words.Get(e.Code),
            InvalidOperationException ex when InteractionWords.Entries.ContainsKey(ex.Message) => Words.Get(ex.Message),
            _ => T("LaunchError")
        };
        stop.IsEnabled = recording is { Count: > 0 };
    }

    void Refresh()
    {
        if (recording is not { } rec) return;
        Present(rec.State, rec.ApplicationName, rec.Remaining, rec.Count, rec.Skipped);
    }

    void UpdateIndicator()
    {
        var brush = state == RecorderState.Recording ? "DangerBrush" :
            state == RecorderState.Failed ? "WarningBrush" : "TrackBrush";
        indicator.Background = this.FindResource(ActualThemeVariant, brush) as IBrush;
    }

    internal void Present(RecorderState mode, string? app, TimeSpan remaining, int total, int skipped)
    {
        if (state != mode)
        {
            state = mode;
            title.Text = T(mode switch
            {
                RecorderState.Recording => "Recording", RecorderState.Paused => "Paused",
                RecorderState.Complete => "Stopped", RecorderState.Failed => "Registration", _ => "Switch"
            });
            UpdateIndicator();
            stop.IsEnabled = mode != RecorderState.Failed || total > 0;
            pause.IsEnabled = mode is not (RecorderState.Failed or RecorderState.Complete);
            var label = T(mode == RecorderState.Paused ? "Continue" : "Pause");
            pauseLabel.Text = label;
            AutomationProperties.SetName(pause, label);
        }
        application.Text = string.IsNullOrWhiteSpace(app) ? "TentTimer" : app;
        countdown.Text = TimeSpan.FromSeconds(Math.Ceiling(remaining.TotalSeconds)).ToString(@"mm\:ss");
        count.Text = Words.Format("Interaction.Count", total, skipped);
    }
}
#endif
