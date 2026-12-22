using Avalonia;
using Avalonia.Media.Imaging;
using Avalonia.Platform;
using SkiaSharp;

namespace TentTimer.App.Personalization;

/// <summary>Local file decoding on a worker. Never give the UI a file stream or a partially decoded image.</summary>
internal static class WallpaperDecoder
{
    const int MaxBytes = 64 * 1024 * 1024;
    const int MaxSide = 32_768;
    const long MaxPixels = 36_000_000;
    const int DisplaySide = 4096;

    public static bool IsLocalImage(string? path)
    {
        if (string.IsNullOrWhiteSpace(path) || path.Length > 32_767 || path.Contains('\0') ||
            path.StartsWith(@"\\", StringComparison.Ordinal) || path.StartsWith("//", StringComparison.Ordinal) ||
            !Path.IsPathFullyQualified(path)) return false;
        if (OperatingSystem.IsWindows() && path.AsSpan(2).Contains(':')) return false;
        return Path.GetExtension(path).ToLowerInvariant() is ".png" or ".jpg" or ".jpeg" or ".webp";
    }

    // A high-resolution preview and the committed layout may load at the same time.
    // Limit native decode buffers to one in flight, even after a quick succession of file picks.
    static readonly SemaphoreSlim Gate = new(1, 1);

    public static async Task<Bitmap?> LoadAsync(string path, CancellationToken cancellation)
    {
        await Gate.WaitAsync(cancellation).ConfigureAwait(false);
        try { return await Task.Run(() => Decode(path, cancellation), cancellation).ConfigureAwait(false); }
        finally { Gate.Release(); }
    }

    static Bitmap? Decode(string path, CancellationToken cancellation)
    {
        if (!IsLocalImage(path) || (OperatingSystem.IsWindows() && new DriveInfo(path).DriveType == DriveType.Network))
            return null;

        using var stream = File.Open(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
        if (stream.Length is <= 0 or > MaxBytes) return null;
        using var codec = SKCodec.Create(stream);
        if (codec is null || codec.EncodedFormat is not
                (SKEncodedImageFormat.Png or SKEncodedImageFormat.Jpeg or SKEncodedImageFormat.Webp))
            return null;

        var (w, h) = (codec.Info.Width, codec.Info.Height);
        if (w is <= 0 or > MaxSide || h is <= 0 or > MaxSide) return null;
        // JPEG and WebP can usually be sampled during decoding. Some PNGs require the
        // entire source, so check the dimensions returned by the codec before allocating.
        var scale = Math.Min(1, DisplaySide / (float)Math.Max(w, h));
        var size = codec.GetScaledDimensions(scale);
        if (size.Width <= 0 || size.Height <= 0 || (long)size.Width * size.Height > MaxPixels) return null;
        cancellation.ThrowIfCancellationRequested();
        var info = new SKImageInfo(size.Width, size.Height, SKColorType.Bgra8888, SKAlphaType.Premul);
        using var pixels = new SKBitmap(info);
        if (codec.GetPixels(info, pixels.GetPixels()) != SKCodecResult.Success) return null;
        cancellation.ThrowIfCancellationRequested();

        // Respect phone camera orientation. Preserve natural dimensions for Center and Tile
        // even when the stored preview is downsampled.
        var origin = codec.EncodedOrigin;
        var swap = origin is SKEncodedOrigin.LeftTop or SKEncodedOrigin.RightTop or
            SKEncodedOrigin.RightBottom or SKEncodedOrigin.LeftBottom;
        var width = Math.Max(1, (int)Math.Round(w * scale));
        var height = Math.Max(1, (int)Math.Round(h * scale));
        if (origin == SKEncodedOrigin.TopLeft && pixels.Width == width && pixels.Height == height)
            return Copy(pixels, w, h);

        using var oriented = new SKBitmap(swap ? height : width, swap ? width : height, SKColorType.Bgra8888, SKAlphaType.Premul);
        using var target = new SKCanvas(oriented);
        float x = width / (float)pixels.Width, y = height / (float)pixels.Height;
        SKMatrix transform = origin switch
        {
            SKEncodedOrigin.TopRight    => new(-x, 0, width, 0, y, 0, 0, 0, 1),
            SKEncodedOrigin.BottomRight => new(-x, 0, width, 0, -y, height, 0, 0, 1),
            SKEncodedOrigin.BottomLeft  => new(x, 0, 0, 0, -y, height, 0, 0, 1),
            SKEncodedOrigin.LeftTop     => new(0, y, 0, x, 0, 0, 0, 0, 1),
            SKEncodedOrigin.RightTop    => new(0, -y, height, x, 0, 0, 0, 0, 1),
            SKEncodedOrigin.RightBottom => new(0, -y, height, -x, 0, width, 0, 0, 1),
            SKEncodedOrigin.LeftBottom  => new(0, y, 0, -x, 0, width, 0, 0, 1),
            _ => new(x, 0, 0, 0, y, 0, 0, 0, 1),
        };
        target.SetMatrix(in transform);
        using var image = SKImage.FromBitmap(pixels);
        target.DrawImage(image, 0, 0, new SKSamplingOptions(SKFilterMode.Linear));
        cancellation.ThrowIfCancellationRequested();
        return swap ? Copy(oriented, h, w) : Copy(oriented, w, h);
    }

    static Bitmap Copy(SKBitmap pixels, int naturalWidth, int naturalHeight) =>
        new(PixelFormat.Bgra8888, AlphaFormat.Premul, pixels.GetPixels(), new PixelSize(pixels.Width, pixels.Height),
            new Vector(96d * pixels.Width / naturalWidth, 96d * pixels.Height / naturalHeight), pixels.RowBytes);
}
