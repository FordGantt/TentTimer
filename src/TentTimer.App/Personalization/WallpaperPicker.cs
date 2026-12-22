using Avalonia.Controls;
using Avalonia.Platform.Storage;

namespace TentTimer.App.Personalization;

public static class WallpaperPicker
{
    static readonly FilePickerFileType Supported = new("PNG, JPEG, WebP")
    {
        Patterns = ["*.png", "*.jpg", "*.jpeg", "*.webp"],
        MimeTypes = ["image/png", "image/jpeg", "image/webp"],
        AppleUniformTypeIdentifiers = ["public.png", "public.jpeg", "org.webmproject.webp"],
    };

    public static async Task<string?> PickAsync(TopLevel owner)
    {
        if (!owner.StorageProvider.CanOpen) return null;
        var files = await owner.StorageProvider.OpenFilePickerAsync(new FilePickerOpenOptions
        {
            AllowMultiple = false,
            FileTypeFilter = [Supported],
        });
        using var selected = files.FirstOrDefault();
        var path = selected?.TryGetLocalPath();
        return WallpaperDecoder.IsLocalImage(path) ? path : null;
    }
}
