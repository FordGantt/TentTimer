using System.Text.Json;
using TentTimer.App.Interaction;
using TentTimer.App.ShutdownAudit;
using TentTimer.Core;

namespace TentTimer.App.Advanced;

internal static class Words
{
    static readonly IReadOnlyDictionary<string, (string Zh, string En)> baseText =
        FeatureWords.Entries.Concat(AuditWords.Entries).Concat(InteractionWords.Entries)
            .Concat(GuideWords.Entries).ToDictionary(StringComparer.Ordinal);

    static readonly System.Collections.Concurrent.ConcurrentDictionary<string, IReadOnlyDictionary<string, string>> catalogs = new();
    internal static IReadOnlyDictionary<string, string> Current => For(UiText.Current.Code);

    internal static IReadOnlyDictionary<string, string> For(string code) => catalogs.GetOrAdd(code, id =>
    {
        var text = baseText.ToDictionary(p => p.Key, p => id is "zh-Hans" or "zh-Hant" ? p.Value.Zh : p.Value.En);
        using var file = typeof(Words).Assembly.GetManifestResourceStream($"TentTimer.Advanced.{id}.json");
        if (file is not null)
        {
            foreach (var (key, value) in JsonSerializer.Deserialize<Dictionary<string, string>>(file)!)
                if (text.ContainsKey(key) && !string.IsNullOrWhiteSpace(value)) text[key] = value;
        }
        return text;
    });

    internal static string Get(string key) => Current.TryGetValue(key, out var value) ? value :
        UiText.Strings.TryGetValue(key, out value) ? value : Current["Unknown"];
    internal static string Format(string key, params object?[] args) => string.Format(UiText.Culture, Get(key), args);
}
