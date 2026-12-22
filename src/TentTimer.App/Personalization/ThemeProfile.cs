using System.Collections.Immutable;
using System.Text.Json;
using System.Text.Json.Serialization;
using TentTimer.App.ViewModels;
using TentTimer.Core;

namespace TentTimer.App.Personalization;

/// <summary>Only local visual preferences. No task, login or update settings are part of an edit.</summary>
public sealed record ThemeProfile(ThemeChoice BaseTheme, WallpaperSettings Wallpaper, ImmutableArray<ModuleSlot> Modules)
{
    // Older profiles have no geometry or snapping property and keep their automatic layout.
    public bool SnapToGrid { get; init; } = true;

    public static ThemeProfile Default { get; } = new(ThemeChoice.System, new(), LayoutRegistry.Default);

    public bool Matches(ThemeProfile other) =>
        BaseTheme == other.BaseTheme && Wallpaper == other.Wallpaper && SnapToGrid == other.SnapToGrid &&
        Modules.AsSpan().SequenceEqual(other.Modules.AsSpan());

    public bool IsOriginal(LayoutPage page) =>
        Modules.Where(m => m.Page == page).SequenceEqual(LayoutRegistry.Default.Where(m => m.Page == page));

    public ThemeProfile Normalize() => new(
        BaseTheme is ThemeChoice.Light or ThemeChoice.Dark ? BaseTheme : ThemeChoice.System,
        (Wallpaper ?? new()).Normalize(), LayoutRegistry.Normalize(Modules)) { SnapToGrid = SnapToGrid };
}

/// <summary>
/// Write a complete new revision first. The existing atomic settings swap selects the revision
/// and active theme together. A failed write never replaces the currently selected profile.
/// </summary>
public static class ThemeStore
{
    const int Schema = 1;
    const int MaxPathLength = 32767;
    const int MaxFileLength = 256 * 1024;
    sealed record Document(int Version, ThemeProfile? Profile);
    static readonly JsonSerializerOptions Json = new()
    {
        WriteIndented = true,
        MaxDepth = 12,
        Converters = { new JsonStringEnumConverter() },
    };

    public static string? ProfilePath(string directory, string? id) =>
        Guid.TryParseExact(id, "N", out var key)
            ? Path.Combine(directory, "appearance", $"theme-{key:N}.json") : null;

    public static ThemeProfile Read(string directory, AppSettings settings, out bool recovered)
    {
        var fallback = ThemeProfile.Default;
        var file = ProfilePath(directory, settings.CustomThemeId);
        recovered = settings.CustomThemeId is not null || Appearance.Read(settings.Theme) == ThemeChoice.Custom;
        if (file is null) return fallback;
        try
        {
            using var stream = File.OpenRead(file);
            if (stream.Length is 0 or > MaxFileLength) return fallback;
            var doc = JsonSerializer.Deserialize<Document>(stream, Json);
            if (doc is not { Version: Schema, Profile: { } profile } ||
                profile.Modules.IsDefaultOrEmpty || profile.Modules.Length > 512 ||
                profile.Wallpaper is null || profile.Wallpaper.Path?.Length > MaxPathLength)
                return fallback;

            var parsed = profile.Normalize();
            if (OperatingSystem.IsWindows() && AppPaths.UsesDefaultDirectory &&
                string.Equals(directory, AppPaths.DataDirectory, StringComparison.OrdinalIgnoreCase) &&
                parsed.Wallpaper.Path is { } old && !File.Exists(old) &&
                old.StartsWith(AppPaths.LegacyDirectory + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
            {
                var moved = Path.GetFullPath(Path.Combine(directory, old[(AppPaths.LegacyDirectory.Length + 1)..]));
                if (moved.StartsWith(directory + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase) && File.Exists(moved))
                    parsed = parsed with { Wallpaper = parsed.Wallpaper with { Path = moved } };
            }
            recovered = false;
            return parsed;
        }
        catch (Exception e) when (e is JsonException or IOException or UnauthorizedAccessException or NotSupportedException)
        {
            return fallback;
        }
    }

    public static void Commit(AppServices services, ThemeProfile profile)
    {
        if (profile.Wallpaper?.Path?.Length > MaxPathLength) throw new PathTooLongException();
        var previous = services.Settings;
        var oldPath = ProfilePath(services.DataDirectory, previous.CustomThemeId);
        string id = Guid.NewGuid().ToString("N");
        var path = ProfilePath(services.DataDirectory, id)!;
        var payload = JsonSerializer.SerializeToUtf8Bytes(new Document(Schema, profile.Normalize()), Json);
        if (payload.Length > MaxFileLength) throw new IOException(UiText.Get("ProfileRecovered"));
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        var created = false;
        try
        {
            using (var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                created = true;
                stream.Write(payload);
                stream.Flush(flushToDisk: true);
            }
            services.SaveSettings(previous with { Theme = nameof(ThemeChoice.Custom), CustomThemeId = id });
        }
        catch
        {
            if (created && services.Settings.CustomThemeId != id) Retire(path);
            throw;
        }
        if (oldPath is not null) Retire(oldPath);
    }

    static void Retire(string path)
    {
        try { File.Delete(path); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // An obsolete file in use cannot invalidate the already committed revision.
        }
    }
}
