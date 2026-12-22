using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Media.Imaging;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using SkiaSharp;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Wallpaper_coverage_includes_margins_corners_and_scroll_viewports() => session.Run(folder =>
    {
        // With no user overlay, even a narrow hole in the safety layer would show pure green.
        string path = Path.Combine(folder, "solid.png");
        using var solid = new SKBitmap(64, 64);
        solid.Erase(new SKColor(0, 255, 0));
        using var png = solid.Encode(SKEncodedImageFormat.Png, 100);
        File.WriteAllBytes(path, png.ToArray());

        foreach (var (width, height, scale, theme) in new[]
        {
            (1200, 800, 1.25, ThemeChoice.Light),
            (780, 570, 1.5, ThemeChoice.Dark),
            (420, 480, 2d, ThemeChoice.Light)
        })
        {
            var (services, _, backend, _) = Fixture(folder);
            var wallpaper = new WallpaperSettings(path, WallpaperFit.Tile, Opacity: 1, Overlay: 0);
            ThemeStore.Commit(services, new(theme, wallpaper, LayoutOperations.Hide(LayoutRegistry.Default, "clock")));
            using var vm = ThemeModel(services);
            var window = new MainWindow { Width = width, Height = height, DataContext = vm };
            window.Show();
            try
            {
                window.SetRenderScaling(scale);
                var surface = Get<WallpaperSurface>(window, "ActiveWallpaper");
                var layer = Get<Border>(window, "ReadabilityLayer");
                var card = Get<Border>(window, "PageSurface");
                Settle(surface);
                Assert.True(surface.HasImage);
                Assert.False(layer.IsHitTestVisible);
                Assert.False(card.IsVisible);
                Assert.True(Get<ScrollViewer>(window, "BoardScroll").IsVisible);
                CheckCoverage(window, Get<ScrollViewer>(window, "BoardScroll"), true);

                vm.NavigateCommand.Execute("Settings");
                var settings = Get<SettingsPage>(window, "Preferences");
                var scroll = Get<ScrollViewer>(settings, "SettingsScroll");
                CheckCoverage(window, scroll, false);
                var themeButton = Get<Button>(window, "ThemeButton");
                var point = Centre(window, themeButton);
                AvaloniaHeadlessPlatform.ForceRenderTimerTick(1);
                window.MouseMove(point);
                var hit = Assert.IsAssignableFrom<Visual>(window.InputHitTest(point));
                Assert.True(hit == themeButton || hit.GetVisualAncestors().Contains(themeButton));

                scroll.ScrollToEnd();
                Flush(window);
                var last = Get<UpdatePanel>(settings, "UpdateRow");
                var end = last.TranslatePoint(new Point(0, last.Bounds.Height), scroll)!.Value.Y;
                Assert.InRange(end, 1, scroll.Bounds.Height - 1);

                vm.ChooseThemeCommand.Execute(nameof(ThemeChoice.Light));
                Flush(window);
                Assert.False(surface.HasImage);
                Assert.False(layer.IsVisible);
                Assert.True(card.IsVisible);
                Assert.True(card.CornerRadius.TopLeft > 0);
                Assert.Equal(0, backend.Calls);
            }
            finally { window.Close(); }
        }
    });

    static void CheckCoverage(Window window, ScrollViewer scroll, bool arranged)
    {
        Flush(window);
        var layer = Get<Border>(window, "ReadabilityLayer");
        Assert.True(layer.IsEffectivelyVisible);
        Assert.Equal(Get<WallpaperSurface>(window, "ActiveWallpaper").Bounds, layer.Bounds);
        var page = Get<Border>(window, "PageContent");
        var start = page.TranslatePoint(default, window)!.Value;
        var finish = page.TranslatePoint(new Point(page.Bounds.Width, page.Bounds.Height), window)!.Value;
        var bottom = scroll.TranslatePoint(new Point(0, scroll.Bounds.Height), window)!.Value.Y;
        Assert.True(scroll.IsEffectivelyVisible);
        Assert.True(bottom <= finish.Y - 9, $"Scroll viewport {bottom} touches page bottom {finish.Y}");

        var scale = window.RenderScaling;
        using var frame = new RenderTargetBitmap(PixelSize.FromSize(window.Bounds.Size, scale), new Vector(96 * scale, 96 * scale));
        frame.Render(window);
        using var bytes = new MemoryStream();
        frame.Save(bytes, PngBitmapEncoderOptions.Default);
        using var pixels = SKBitmap.Decode(bytes.ToArray());
        SKColor Read(double x, double y) => pixels.GetPixel((int)(x * scale), (int)(y * scale));

        var right = window.Bounds.Width - 2;
        var foot = window.Bounds.Height - 2;
        var reference = Read(start.X + 3, finish.Y - 3);
        Assert.True(reference.Red > 0 && reference.Green > reference.Red + 10, $"Expected tinted wallpaper, got {reference}");
        foreach (var x in new[] { start.X + 2, finish.X - 2, right })
        foreach (var y in new[] { start.Y + 2, finish.Y - 2, foot })
            Assert.True(Read(x, y) == reference, $"Seam at {x},{y} on {window.Bounds.Size} @ {scale}×");

        var header = Read(right, 2);
        Assert.Equal(header, Read(2, 2));
        if (Get<Sidebar>(window, "SideNavigation").IsVisible)
        {
            Assert.Equal(header, Read(start.X - 2, start.Y - 2));
            Assert.Equal(header, Read(start.X - 2, foot));
        }
        if (arranged) Assert.NotEqual(reference, header);
        else Assert.Equal(reference, header);
    }
}
