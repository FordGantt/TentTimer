using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using Avalonia.Styling;
using Avalonia.Threading;
using TentTimer.App.Personalization;
using SkiaSharp;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Wallpaper_formats_and_placement_render_in_the_surface_bounds() => session.Run(folder =>
    {
        var surface = new WallpaperSurface();
        var window = WallpaperWindow(surface);
        try
        {
            Assert.False(surface.IsHitTestVisible);
            Assert.False(surface.Focusable);
            Assert.True(surface.ClipToBounds);
            foreach (var (extension, format) in new[]
            {
                ("jpg", SKEncodedImageFormat.Jpeg), ("jpeg", SKEncodedImageFormat.Jpeg),
                ("webp", SKEncodedImageFormat.Webp), ("png", SKEncodedImageFormat.Png),
            })
            {
                string path = WallpaperSample(folder, extension, format);
                surface.Settings = new WallpaperSettings(path, Opacity: 1, Overlay: 0);
                Settle(surface);
                Assert.True(surface.HasImage, extension);
                Assert.False(surface.LoadFailed);
                using var frame = RenderWallpaper(window);
                Assert.True(frame.GetPixel(37, 30).Red > 200, extension);
                Assert.True(frame.GetPixel(220, 23).Blue > 200, extension);
            }

            var loaded = surface.WaitForLoadAsync();
            void Check(WallpaperFit fit, params (int x, int y, SKColor color)[] spots)
            {
                surface.Settings = surface.Settings with { Fit = fit };
                using var pixels = RenderWallpaper(window);
                foreach (var (x, y, expected) in spots)
                    Assert.True(pixels.GetPixel(x, y) == expected,
                        $"{fit} pixel {x},{y} expected {expected}, got {pixels.GetPixel(x, y)}");
                Assert.Same(loaded, surface.WaitForLoadAsync());
                Capture(window, $"wallpaper-{fit}");
            }
            Check(WallpaperFit.Fill, (5, 8, SKColors.Red), (217, 164, SKColors.Yellow));
            Check(WallpaperFit.Fit, (5, 8, SKColors.White), (5, 63, SKColors.Magenta), (175, 64, SKColors.Blue));
            Check(WallpaperFit.Stretch, (5, 8, SKColors.Magenta), (217, 164, SKColors.Yellow));
            Check(WallpaperFit.Center, (18, 8, SKColors.White), (112, 87, SKColors.Red), (147, 101, SKColors.Yellow));
            Check(WallpaperFit.Tile, (16, 8, SKColors.Red), (47, 23, SKColors.Yellow), (80, 8, SKColors.Red));

            surface.Settings = surface.Settings with { Opacity = 0.5 };
            using var faded = RenderWallpaper(window);
            Assert.InRange((int)faded.GetPixel(16, 8).Green, 115, 140);
            surface.Settings = surface.Settings with { Opacity = 1, Overlay = 0.8 };
            using var light = RenderWallpaper(window);
            window.RequestedThemeVariant = ThemeVariant.Dark;
            using var dark = RenderWallpaper(window);
            Assert.True(light.GetPixel(16, 8).Green > dark.GetPixel(16, 8).Green + 100);
            surface.Settings = surface.Settings with { Blur = 12, Overlay = 0 };
            Assert.IsType<BlurEffect>(surface.Children[0].Effect);
            Assert.Same(loaded, surface.WaitForLoadAsync());
            Capture(window, "wallpaper-blur");
        }
        finally { window.Close(); }
        Assert.False(surface.HasImage);
    });

    [Fact]
    public Task Wallpaper_failures_fall_back_and_stale_loads_cannot_restore_removed_images() => session.Run(folder =>
    {
        var clean = new WallpaperSettings(" ", (WallpaperFit)98, double.PositiveInfinity, -9, 16).Normalize();
        Assert.Equal(new WallpaperSettings(null, WallpaperFit.Fill, 0.65, 0, 1), clean);
        var path = WallpaperSample(folder, "png", SKEncodedImageFormat.Png);
        var surface = new WallpaperSurface();
        var window = WallpaperWindow(surface);
        try
        {
            var bad = Path.Combine(folder, "bad.png");
            File.WriteAllText(bad, "invalid image");
            foreach (var invalid in new[] { bad, Path.Combine(folder, "missing.jpg"), "https://example.invalid/img.jpg", @"\\invalid\share\a.png" })
            {
                surface.Settings = new WallpaperSettings(invalid);
                Settle(surface);
                Assert.True(surface.LoadFailed);
                Assert.False(surface.HasImage);
                using var pixels = RenderWallpaper(window);
                Assert.Equal(SKColors.White, pixels.GetPixel(20, 12));
            }

            surface.Settings = new WallpaperSettings(path);
            var oldRequest = surface.WaitForLoadAsync();
            surface.Settings = new WallpaperSettings();
            PumpUntil(() => oldRequest.IsCompleted);
            Assert.True(oldRequest.IsCompletedSuccessfully, oldRequest.Exception?.ToString());
            Assert.False(surface.HasImage);
            Assert.False(surface.LoadFailed);
            surface.Settings = new WallpaperSettings(path);
            Settle(surface);
            Assert.True(surface.HasImage);
            File.Delete(path);
            if (OperatingSystem.IsWindows()) PumpUntil(() => surface.LoadFailed);
            else surface.Reload();
            Settle(surface);
            Assert.False(surface.HasImage);
            Assert.True(surface.LoadFailed);
            WallpaperSample(folder, "png", SKEncodedImageFormat.Png);
            surface.Reload();
            Settle(surface);
            Assert.True(surface.HasImage);
            surface.Settings = new WallpaperSettings();
            Assert.False(surface.HasImage);
            Assert.False(surface.LoadFailed);
        }
        finally { window.Close(); }
    });

    static Window WallpaperWindow(WallpaperSurface surface)
    {
        var window = new Window
        {
            Width = 256, Height = 192, Background = Brushes.White,
            RequestedThemeVariant = ThemeVariant.Light, Content = surface,
        };
        window.Show();
        Flush(window);
        return window;
    }

    static string WallpaperSample(string folder, string extension, SKEncodedImageFormat format)
    {
        string path = Path.Combine(folder, "壁纸 sample." + extension);
        using var pixels = new SKBitmap(64, 32);
        using var canvas = new SKCanvas(pixels);
        using var paint = new SKPaint();
        canvas.Clear(SKColors.Red);
        paint.Color = SKColors.Blue;
        canvas.DrawRect(32, 0, 32, 16, paint);
        paint.Color = SKColors.Yellow;
        canvas.DrawRect(32, 16, 32, 16, paint);
        paint.Color = SKColors.Magenta;
        canvas.DrawRect(0, 0, 4, 32, paint);
        using var bytes = pixels.Encode(format, 95);
        File.WriteAllBytes(path, bytes.ToArray());
        return path;
    }

    static SKBitmap RenderWallpaper(Window window)
    {
        Flush(window);
        using var image = new RenderTargetBitmap(new PixelSize(256, 192), new Vector(96, 96));
        image.Render(window);
        using var bytes = new MemoryStream();
        image.Save(bytes, PngBitmapEncoderOptions.Default);
        return SKBitmap.Decode(bytes.ToArray());
    }

    static void Settle(WallpaperSurface surface)
    {
        var pending = surface.WaitForLoadAsync();
        PumpUntil(() => pending.IsCompleted);
        Assert.True(pending.IsCompletedSuccessfully, pending.Exception?.ToString());
    }

    static void PumpUntil(Func<bool> predicate)
    {
        if (predicate()) return;
        var frame = new DispatcherFrame();
        var watch = System.Diagnostics.Stopwatch.StartNew();
        using var timer = DispatcherTimer.Run(() => {
            if (!predicate() && watch.Elapsed < TimeSpan.FromSeconds(6)) return true;
            frame.Continue = false;
            return false;
        }, TimeSpan.FromMilliseconds(10));
        Dispatcher.UIThread.PushFrame(frame);
        Assert.True(predicate(), "The UI did not reach the expected state before the timeout.");
    }
}
