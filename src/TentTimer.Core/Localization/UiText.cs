using System.Globalization;
using System.Text.Json;

namespace TentTimer.Core;

public sealed record LanguageOption(string Code, string NativeName, string CultureName)
{
    public bool IsSystem => Code.Length == 0;
}

/// <summary>Shared by the Avalonia UI and the separate scheduled process that shows native prompts.</summary>
public static class UiText
{
    static readonly string systemLanguage = CultureInfo.CurrentUICulture.Name;
    static readonly LanguageOption english = new("en", "English", "en-US");

    public static IReadOnlyList<LanguageOption> Languages { get; } =
    [
        new("", "", ""),
        new("zh-Hans", "简体中文", "zh-CN"),
        new("zh-Hant", "繁體中文", "zh-TW"),
        english,
        new("ja", "日本語", "ja-JP"),
        new("ko", "한국어", "ko-KR"),
        new("fr", "Français", "fr-FR"),
        new("de", "Deutsch", "de-DE"),
        new("es", "Español", "es-ES"),
        new("pt-BR", "Português (Brasil)", "pt-BR"),
        new("it", "Italiano", "it-IT"),
        new("ru", "Русский", "ru-RU"),
        new("tr", "Türkçe", "tr-TR"),
        new("hi", "हिन्दी", "hi-IN"),
        new("ar", "العربية", "ar-EG"),
    ];

    static readonly IReadOnlyDictionary<string, string> fallback = Load(english);
    public static IReadOnlyDictionary<string, string> Strings { get; private set; } = fallback;
    public static CultureInfo Culture { get; private set; } = CultureInfo.GetCultureInfo(english.CultureName);
    public static LanguageOption Current { get; private set; } = english;
    public static event Action? LanguageChanged;

    public static LanguageOption Preference(string? code) =>
        Languages.FirstOrDefault(x => string.Equals(x.Code, code, StringComparison.OrdinalIgnoreCase)) ?? Languages[0];

    public static LanguageOption Resolve(string? code, string systemCode)
    {
        var choice = Preference(code);
        if (!choice.IsSystem) return choice;
        var parts = systemCode.ToLowerInvariant().Replace('_', '-').Split('-');
        if (parts[0] == "zh")
        {
            var traditional = parts.Contains("hant") || parts.Contains("cht") ||
                (!parts.Contains("hans") && parts.Any(p => p is "tw" or "mo" or "hk"));
            return Preference(traditional ? "zh-Hant" : "zh-Hans");
        }
        return Languages.FirstOrDefault(x => !x.IsSystem && x.Code.Split('-')[0] == parts[0]) ?? english;
    }

    public static void SetLanguage(string? code)
    {
        var next = Resolve(code, systemLanguage);
        var strings = next == english ? fallback : Load(next);
        var culture = CultureInfo.GetCultureInfo(next.CultureName);
        Current = next;
        Strings = strings;
        Culture = culture;
        // Avalonia's built-in calendar reads the thread culture. Persistent and OS formats stay invariant.
        CultureInfo.DefaultThreadCurrentCulture = CultureInfo.CurrentCulture = culture;
        CultureInfo.DefaultThreadCurrentUICulture = CultureInfo.CurrentUICulture = culture;
        LanguageChanged?.Invoke();
    }

    internal static IReadOnlyDictionary<string, string> Load(LanguageOption language)
    {
        var name = $"TentTimer.Strings.{language.Code}.json";
        using var file = typeof(UiText).Assembly.GetManifestResourceStream(name)
            ?? throw new InvalidOperationException($"Missing language resource {name}");
        return JsonSerializer.Deserialize<Dictionary<string, string>>(file)!;
    }

    public static string Get(string key) => Strings.TryGetValue(key, out var value) ? value : fallback[key];
    public static string Format(string key, params object?[] args) => string.Format(Culture, Get(key), args);
    public static string ActionName(PowerAction action) => Get(action.ToString());

    public static string ProceedLabel(PowerAction action) => Get(action switch
    {
        PowerAction.Shutdown => "ShutdownNow",
        PowerAction.Restart => "RestartNow",
        PowerAction.Sleep => "SleepNow",
        _ => "Continue",
    });
}
