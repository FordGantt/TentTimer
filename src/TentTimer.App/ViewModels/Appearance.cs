using Avalonia;
using Avalonia.Styling;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

public enum ThemeChoice { System, Light, Dark, Custom, Space }

public static class Appearance
{
    public static ThemeVariant SpaceVariant { get; } = new("Space", ThemeVariant.Dark);

    public static ThemeChoice Read(string? name) =>
        Enum.TryParse<ThemeChoice>(name, true, out var theme) && Enum.IsDefined(theme)
            ? theme : ThemeChoice.System;

    public static ThemeChoice FromSettings(AppSettings? settings)
    {
        var choice = Read(settings?.Theme);
        return choice == ThemeChoice.Space && settings?.SpaceUnlocked != true ? ThemeChoice.System : choice;
    }

    public static ThemeVariant Variant(ThemeChoice choice) => choice switch
    {
        ThemeChoice.Light => ThemeVariant.Light,
        ThemeChoice.Dark => ThemeVariant.Dark,
        ThemeChoice.Space => SpaceVariant,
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
