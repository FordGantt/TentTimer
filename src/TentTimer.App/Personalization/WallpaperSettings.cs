namespace TentTimer.App.Personalization;

public enum WallpaperFit { Fill, Fit, Stretch, Center, Tile }

/// <summary>Immutable so a draft, undo entry and applied theme never share mutable image state.</summary>
public sealed record WallpaperSettings(
    string? Path = null,
    WallpaperFit Fit = WallpaperFit.Fill,
    double Opacity = 0.65,
    double Blur = 0,
    double Overlay = 0.25)
{
    public WallpaperSettings Normalize() => this with
    {
        Path = string.IsNullOrWhiteSpace(Path) ? null : Path,
        Fit = Enum.IsDefined(Fit) ? Fit : WallpaperFit.Fill,
        Opacity = double.IsFinite(Opacity) ? Math.Clamp(Opacity, 0, 1) : 0.65,
        Blur = double.IsFinite(Blur) ? Math.Clamp(Blur, 0, 32) : 0,
        Overlay = double.IsFinite(Overlay) ? Math.Clamp(Overlay, 0, 1) : 0.25,
    };
}
