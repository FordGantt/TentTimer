using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Interactivity;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.Core;

namespace TentTimer.App.Views;

/// <summary>Edits the studio draft only. The studio renders it and decides when to persist it.</summary>
public partial class WallpaperPanel : UserControl
{
    EditSession? session;
    Slider? dragging;
    bool refreshing;

    internal Func<TopLevel, Task<string?>> PickImage { get; set; } = WallpaperPicker.PickAsync;
    internal event Action? RetryRequested;

    public WallpaperPanel()
    {
        InitializeComponent();
        BaseSystem.Click += (_, _) => SelectBase(ThemeChoice.System);
        BaseLight.Click += (_, _) => SelectBase(ThemeChoice.Light);
        BaseDark.Click += (_, _) => SelectBase(ThemeChoice.Dark);
        ChooseWallpaper.Click += SelectFile;
        RemoveWallpaper.Click += (_, _) =>
        {
            PickerError.IsVisible = false;
            session?.SetWallpaper(new WallpaperSettings());
        };
        FitChoice.SelectionChanged += (_, _) =>
        {
            if (!refreshing && session is { } editor && FitChoice.SelectedItem is ComboBoxItem { Tag: WallpaperFit fit })
                editor.SetWallpaper(editor.Draft.Wallpaper with { Fit = fit });
        };
        Wire(OpacitySlider, (image, value) => image with { Opacity = value / 100 });
        Wire(BlurSlider, (image, value) => image with { Blur = value });
        Wire(OverlaySlider, (image, value) => image with { Overlay = value / 100 });
        DetachedFromVisualTree += (_, _) => FinishGesture();
    }

    internal void Attach(EditSession editor)
    {
        FinishGesture();
        session = editor;
        Refresh(false);
    }

    internal void Refresh(bool failed)
    {
        if (session is null) return;
        var draft = session.Draft;
        var image = draft.Wallpaper;
        bool chosen = image.Path is not null;
        refreshing = true;
        try
        {
            BaseSystem.Classes.Set("selected", draft.BaseTheme == ThemeChoice.System);
            BaseLight.Classes.Set("selected", draft.BaseTheme == ThemeChoice.Light);
            BaseDark.Classes.Set("selected", draft.BaseTheme == ThemeChoice.Dark);
            ImageFile.IsVisible = ReplaceLabel.IsVisible = chosen;
            ChooseLabel.IsVisible = !chosen;
            AutomationProperties.SetName(ChooseWallpaper, UiText.Get(chosen ? "ReplaceImage" : "ChooseImage"));
            ImageName.Text = Path.GetFileName(image.Path);
            ToolTip.SetTip(ImageName, ImageName.Text);
            MissingImage.IsVisible = chosen && failed;
            ImageControls.IsEnabled = chosen && !failed;

            if (FitChoice.SelectedItem is not ComboBoxItem { Tag: WallpaperFit fit } || fit != image.Fit)
                FitChoice.SelectedItem = FitChoice.Items.OfType<ComboBoxItem>()
                    .FirstOrDefault(item => Equals(item.Tag, image.Fit));
            OpacitySlider.Value = Math.Round(image.Opacity * 100);
            BlurSlider.Value = image.Blur;
            OverlaySlider.Value = Math.Round(image.Overlay * 100);
            OpacityValue.Text = image.Opacity.ToString("P0", UiText.Culture);
            BlurValue.Text = image.Blur.ToString("0.#", UiText.Culture) + " px";
            OverlayValue.Text = image.Overlay.ToString("P0", UiText.Culture);
        }
        finally { refreshing = false; }
    }

    void SelectBase(ThemeChoice theme)
    {
        if (session is { } editor) editor.Change(editor.Draft with { BaseTheme = theme });
    }

    async void SelectFile(object? sender, RoutedEventArgs args)
    {
        if (session is not { } editor || TopLevel.GetTopLevel(this) is not { } owner) return;
        ChooseWallpaper.IsEnabled = false;
        PickerError.IsVisible = false;
        try
        {
            var path = await PickImage(owner);
            if (string.IsNullOrWhiteSpace(path) || session != editor || TopLevel.GetTopLevel(this) != owner) return;
            if (editor.Draft.Wallpaper.Path == path) RetryRequested?.Invoke();
            else editor.SetWallpaper(editor.Draft.Wallpaper with { Path = path });
        }
        catch (OperationCanceledException) { }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or InvalidOperationException
            or NotSupportedException or System.ComponentModel.Win32Exception or System.Runtime.InteropServices.COMException)
        {
            PickerError.Text = UiText.Format("OpenError", error.Message);
            PickerError.IsVisible = true;
        }
        finally { ChooseWallpaper.IsEnabled = true; }
    }

    void Wire(Slider slider, Func<WallpaperSettings, double, WallpaperSettings> update)
    {
        // Enter before the track handles a click. Release may be handled by its captured thumb.
        slider.AddHandler(PointerPressedEvent, (_, e) =>
        {
            if (session is null || dragging is not null || !e.GetCurrentPoint(slider).Properties.IsLeftButtonPressed) return;
            dragging = slider;
            session.BeginGesture();
        }, RoutingStrategies.Tunnel, true);
        slider.AddHandler(PointerReleasedEvent, (_, _) => FinishGesture(slider), RoutingStrategies.Bubble, true);
        slider.AddHandler(Thumb.DragCompletedEvent, (_, _) => FinishGesture(slider), RoutingStrategies.Bubble, true);
        slider.PointerCaptureLost += (_, _) => FinishGesture(slider);
        slider.LostFocus += (_, _) => FinishGesture(slider);
        slider.ValueChanged += (_, _) =>
        {
            if (refreshing || !slider.IsEffectivelyEnabled || session is not { } editor) return;
            editor.SetWallpaper(update(editor.Draft.Wallpaper, slider.Value));
        };
    }

    void FinishGesture(Slider? owner = null)
    {
        if (dragging is null || owner is not null && owner != dragging) return;
        dragging = null;
        session?.EndGesture();
    }
}
