using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Layout;
using Avalonia.Threading;
using TentTimer.Core;
using static TentTimer.App.Advanced.AdvancedUi;

namespace TentTimer.App.Advanced;

/// <summary>Always-visible, non-activating execution status. Closing is an emergency stop, never a detach.</summary>
internal sealed class RunPanel : Window
{
    readonly CancellationTokenSource stop = new();
    readonly TextBlock title = Text(Words.Get("Adv.Live"), "label");
    readonly TextBlock detail = Text(Words.Get("Adv.Check"), "caption");
    readonly Button stopButton = Button("EmergencyStop", Words.Get("Adv.Stop"), "danger", "Icon.Stop");
    readonly AutomationJob job;
    bool finished;
    internal AutomationRun? Result { get; private set; }

    internal RunPanel(AutomationJob job)
    {
        this.job = job;
        Title = "TentTimer · " + Words.Get("Adv.Live");
        Topmost = true;
        ShowActivated = false;
        CanResize = false;
        CanMinimize = false;
        CanMaximize = false;
        Width = 420;
        SizeToContent = SizeToContent.Height;
        WindowStartupLocation = WindowStartupLocation.Manual;
        var grip = Icon("Icon.Grip", 18);
        grip.Cursor = new Cursor(StandardCursorType.SizeAll);
        var body = Pair(grip, Column(4, title, detail), true, 8);
        body.PointerPressed += (_, e) =>
        {
            if (e.GetCurrentPoint(this).Properties.IsLeftButtonPressed) BeginMoveDrag(e);
        };
        stopButton.VerticalAlignment = VerticalAlignment.Center;
        stopButton.MaxWidth = 145;
        stopButton.Click += (_, _) => Stop();
        Content = Space.SpaceEnvironment.Frame(this, Card(Pair(body, stopButton), pad: 14, radius: 0));
        if (Screens.Primary is { } screen)
        {
            var area = screen.WorkingArea;
            Width = Math.Min(Width, Math.Max(310, area.Width / screen.Scaling - 32));
            Position = new PixelPoint(Math.Max(area.X, area.Right - (int)((Width + 16) * screen.Scaling)), area.Y + 22);
        }
        Opened += async (_, _) => await ExecuteAsync();
        Closing += (_, e) =>
        {
            if (finished || e.CloseReason == WindowCloseReason.OSShutdown) return;
            e.Cancel = true;
            Stop();
        };
        Closed += (_, _) => { if (!finished) stop.Cancel(); };
        KeyDown += (_, e) => { if (e.Key == Key.Escape) Stop(); };
    }

    void Stop()
    {
        if (finished || stop.IsCancellationRequested) return;
        stopButton.IsEnabled = false;
        detail.Text = Words.Get("Adv.Stopping");
        stop.Cancel();
    }

    async Task ExecuteAsync()
    {
        await Dispatcher.UIThread.InvokeAsync(() => { }, DispatcherPriority.Background);
        var progress = new Progress<StepReport>(e =>
        {
            if (finished || stop.IsCancellationRequested) return;
            if (e.Kind is { } kind) title.Text = Words.Format("Adv.Plan", e.Number, Words.Get("Step." + kind));
            detail.Text = Words.Get(e is { Kind: StepKind.Focus, Message: "StepStarted" }
                ? "Adv.FocusWait" : e.Message);
        });
        try
        {
            Result = await job.Start(progress, stop.Token);
            title.Text = Words.Get("State." + Result.Status);
            detail.Text = Result.Events.Length > 0 ? Words.Get(Result.Events[^1].Message) : "";
        }
        catch (OperationCanceledException) { detail.Text = Words.Get("Adv.Stopped"); }
        catch (Exception) { detail.Text = Words.Get("Adv.SaveFailed"); }
        finally
        {
            finished = true;
            stopButton.IsEnabled = false;
            stop.Dispose();
        }
        await Task.Delay(Result?.Status is RunStatus.Failed or RunStatus.TimedOut ? 3500 : 1000);
        if (IsVisible) Close();
    }
}
