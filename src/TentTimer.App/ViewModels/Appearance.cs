using Avalonia;
using Avalonia.Styling;

namespace TentTimer.App.ViewModels;

public enum ThemeChoice { System, Light, Dark, Custom }

internal static class Appearance
{
    public static ThemeChoice Read(string? name) =>
        Enum.TryParse<ThemeChoice>(name, true, out var theme) && Enum.IsDefined(theme)
            ? theme : ThemeChoice.System;

    public static ThemeVariant Variant(ThemeChoice choice) => choice switch
    {
        ThemeChoice.Light => ThemeVariant.Light,
        ThemeChoice.Dark => ThemeVariant.Dark,
        _ => ThemeVariant.Default,
    };

    // Keep text legible over the wallpaper. Arranged boards have their own opaque cards.
    public static double SurfaceOpacity(bool wallpaper, bool arranged) => !wallpaper ? 1 : arranged ? .25 : .86;

    public static void Apply(ThemeChoice choice)
    {
        if (Application.Current is not { } app) return;
        app.RequestedThemeVariant = Variant(choice);
    }
}
