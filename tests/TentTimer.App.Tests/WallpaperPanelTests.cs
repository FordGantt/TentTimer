using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Styling;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;
using SkiaSharp;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Wallpaper_panel_previews_only_the_draft_and_handles_picker_and_file_failures() => session.Run(folder =>
    {
        UiText.SetLanguage("zh-Hans");
        var editor = new EditSession(ThemeProfile.Default);
        var panel = new WallpaperPanel();
        var preview = new WallpaperSurface();
        panel.Attach(editor);
        panel.RetryRequested += preview.Reload;
        preview.StateChanged += (_, _) => panel.Refresh(preview.LoadFailed);
        editor.Changed += () =>
        {
            preview.Settings = editor.Draft.Wallpaper;
            panel.Refresh(preview.LoadFailed);
        };

        var content = new Grid { ColumnDefinitions = new ColumnDefinitions("*,280") };
        var side = new ScrollViewer { Content = panel };
        Grid.SetColumn(side, 1);
        content.Children.Add(preview);
        content.Children.Add(side);
        var window = new Window { Width = 760, Height = 760, Content = content, RequestedThemeVariant = ThemeVariant.Light };
        window.Show();
        try
        {
            var choose = Get<Button>(panel, "ChooseWallpaper");
            var remove = Get<Button>(panel, "RemoveWallpaper");
            var fit = Get<ComboBox>(panel, "FitChoice");
            var error = Get<TextBlock>(panel, "PickerError");
            var missing = Get<Border>(panel, "MissingImage");
            Assert.False(fit.IsEffectivelyEnabled);
            Assert.False(remove.IsEffectivelyVisible);
            panel.PickImage = _ => Task.FromResult<string?>(null);
            Click(window, choose);
            Assert.False(editor.Dirty);
            panel.PickImage = _ => Task.FromException<string?>(new IOException("Device unavailable"));
            Click(window, choose);
            Assert.True(error.IsEffectivelyVisible);
            Assert.True(choose.IsEffectivelyEnabled);
            Assert.False(editor.Dirty);

            Click(window, Get<Button>(panel, "BaseDark"));
            Assert.Equal(ThemeChoice.Dark, editor.Draft.BaseTheme);
            Assert.Equal(ThemeVariant.Light, window.ActualThemeVariant);
            Assert.Contains("selected", Get<Button>(panel, "BaseDark").Classes);
            editor.Undo();
            Assert.Contains("selected", Get<Button>(panel, "BaseSystem").Classes);
            Assert.False(editor.Dirty);

            string selection = Path.Combine(folder, "壁纸 sample.png");
            panel.PickImage = _ => Task.FromResult<string?>(selection);
            Click(window, choose);
            Settle(preview);
            Assert.True(missing.IsEffectivelyVisible);
            Assert.False(error.IsEffectivelyVisible);
            Assert.False(fit.IsEffectivelyEnabled);
            Assert.True(remove.IsEffectivelyVisible);
            Assert.Equal(Path.GetFileName(selection), Get<TextBlock>(panel, "ImageName").Text);
            Capture(window, "wallpaper-panel-missing");

            // Re-selecting the same path after recovering the file must trigger a fresh decode.
            Assert.Equal(selection, WallpaperSample(folder, "png", SKEncodedImageFormat.Png));
            Click(window, choose);
            Settle(preview);
            Assert.True(preview.HasImage);
            Assert.False(missing.IsEffectivelyVisible);
            Assert.True(fit.IsEffectivelyEnabled);
            foreach (var mode in Enum.GetValues<WallpaperFit>())
            {
                fit.SelectedIndex = (int)mode;
                Assert.Equal(mode, preview.Settings.Fit);
            }
            Get<Slider>(panel, "OpacitySlider").Value = 45;
            Get<Slider>(panel, "BlurSlider").Value = 8;
            Get<Slider>(panel, "OverlaySlider").Value = 33;
            var expected = new WallpaperSettings(selection, WallpaperFit.Tile, 0.45, 8, 0.33);
            Assert.Equal(expected, preview.Settings);
            Capture(window, "wallpaper-panel");

            selection = WallpaperSample(folder, "webp", SKEncodedImageFormat.Webp);
            Click(window, choose);
            Settle(preview);
            Assert.Equal(expected with { Path = selection }, preview.Settings);
            Assert.True(preview.HasImage);
            Click(window, remove);
            Assert.False(preview.HasImage);
            Assert.Equal(new WallpaperSettings(), editor.Draft.Wallpaper);
            Assert.True(File.Exists(selection));
            editor.Undo();
            Settle(preview);
            Assert.True(preview.HasImage);
            Assert.Equal(expected with { Path = selection }, preview.Settings);
            Assert.Equal(new WallpaperSettings(), ThemeProfile.Default.Wallpaper);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task Wallpaper_panel_groups_multiple_pointer_samples_into_one_undo_step() => session.Run(folder =>
    {
        UiText.SetLanguage("en");
        var original = ThemeProfile.Default with { Wallpaper = new WallpaperSettings(WallpaperSample(folder, "png", SKEncodedImageFormat.Png)) };
        var editor = new EditSession(original);
        var panel = new WallpaperPanel();
        panel.Attach(editor);
        editor.Changed += () => panel.Refresh(false);
        var window = new Window { Width = 280, Height = 760, Content = new ScrollViewer { Content = panel } };
        window.Show();
        try
        {
            Flush(window);
            var slider = Get<Slider>(panel, "OpacitySlider");
            var thumb = slider.GetVisualDescendants().OfType<Thumb>().First(control => control.IsEffectivelyVisible);
            var start = Centre(window, thumb);
            var left = slider.TranslatePoint(default, window)!.Value.X;
            window.MouseMove(start);
            window.MouseDown(start, MouseButton.Left);
            var point = start;
            foreach (var ratio in new[] { 0.53, 0.41, 0.27 })
            {
                point = new Point(left + slider.Bounds.Width * ratio, start.Y);
                window.MouseMove(point, RawInputModifiers.LeftMouseButton);
                Flush(window);
            }
            window.MouseUp(point, MouseButton.Left);
            Flush(window);
            var final = editor.Draft;
            Assert.True(editor.Dirty);
            Assert.True(final.Wallpaper.Opacity < 0.4);
            editor.Undo();
            Assert.True(editor.Draft.Matches(original));
            Assert.Equal(65d, slider.Value);
            Assert.False(editor.CanUndo);
            Assert.True(editor.CanRedo);
            editor.Redo();
            Assert.True(editor.Draft.Matches(final));
        }
        finally { window.Close(); }
    });
}
