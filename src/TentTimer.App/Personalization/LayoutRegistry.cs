using System.Collections.Immutable;

namespace TentTimer.App.Personalization;

public enum LayoutPage { Home, Settings, About, Navigation, Editor, Upcoming, History }

public sealed record ModuleDefinition(
    string Id, string LabelKey, string IconKey, LayoutPage Page, int DefaultSpan = 3, int MinSpan = 1,
    string? Template = null)
{
    public string Kind => Template ?? Id;
}

/// <summary>Only placement is persisted. A hidden module still exists in the component library.</summary>
public sealed record ModuleSlot(
    string Id, LayoutPage Page, int Span = 3, int Size = 2, string? Group = null, bool Hidden = false,
    CanvasBox? Frame = null);

public static class LayoutRegistry
{
    public static ImmutableArray<LayoutPage> Pages { get; } =
        [LayoutPage.Home, LayoutPage.Upcoming, LayoutPage.History, LayoutPage.Settings,
         LayoutPage.About, LayoutPage.Navigation, LayoutPage.Editor];

    public static string PageLabel(LayoutPage page) => page switch
    {
        LayoutPage.Home => "HomePage",
        LayoutPage.Upcoming => "UpcomingSchedules",
        LayoutPage.History => "History",
        LayoutPage.Settings => "Settings",
        LayoutPage.About => "About",
        LayoutPage.Navigation => "Navigation",
        LayoutPage.Editor => "EditorPage",
        _ => throw new ArgumentOutOfRangeException(nameof(page)),
    };

    // IDs are stable across translations and releases. The settings entrance is pinned outside this list.
    public static IReadOnlyList<ModuleDefinition> All { get; } =
    [
        new("clock", "ClockModule", "Icon.Clock", LayoutPage.Home),
        new("quick.wake", "Wake", "Icon.Wake", LayoutPage.Home, 1),
        new("quick.sleep", "Sleep", "Icon.Sleep", LayoutPage.Home, 1),
        new("quick.restart", "Restart", "Icon.Restart", LayoutPage.Home, 1),
        new("quick.shutdown", "Shutdown", "Icon.Shutdown", LayoutPage.Home, 1),
        new("filter", "AllActions", "Icon.Filter", LayoutPage.Home, 2),
        new("schedules", "Schedules", "Icon.Calendar", LayoutPage.Home, 3, 2),

        new("language", "Language", "Icon.Globe", LayoutPage.Settings, 1),
        new("theme", "Theme", "Icon.System", LayoutPage.Settings, 2),
        new("simulation", "DryMode", "Icon.Info", LayoutPage.Settings),
        new("warning", "WarningSeconds", "Icon.Clock", LayoutPage.Settings, 2),
        new("active", "ActiveProtection", "Icon.Shield", LayoutPage.Settings, 2),
        new("idle", "IdleThreshold", "Icon.Clock", LayoutPage.Settings, 1),
        new("wakeInfo", "WakeInfo", "Icon.Wake", LayoutPage.Settings),
        new("advanced", "Advanced", "Icon.Tune", LayoutPage.Settings),
        new("startup", "Startup", "Icon.Settings", LayoutPage.Settings, 2),
        new("updates", "Updates", "Icon.Restart", LayoutPage.Settings, 1),

        new("version", "About", "Icon.Info", LayoutPage.About),
        new("about.guide", "Guide", "Icon.Guide", LayoutPage.About, 3, 2),
        new("about.updates", "Updates", "Icon.Restart", LayoutPage.About, Template: "updates"),
        new("about.project", "ProjectHome", "Icon.Globe", LayoutPage.About, 1),
        new("website", "Attribution", "Icon.Open", LayoutPage.About, 1),
        new("feedback", "ReportBug", "Icon.Open", LayoutPage.About, 1),
        new("data", "OpenData", "Icon.Folder", LayoutPage.About, 1),

        new("nav.create", "NewShort", "Icon.Add", LayoutPage.Navigation, 3, 3),
        new("nav.all", "AllSchedules", "Icon.Calendar", LayoutPage.Navigation, 3, 3),
        new("nav.upcoming", "UpcomingSchedules", "Icon.Clock", LayoutPage.Navigation, 3, 3),
        new("nav.past", "History", "Icon.History", LayoutPage.Navigation, 3, 3),
        new("nav.about", "About", "Icon.Info", LayoutPage.Navigation, 3, 3),

        new("edit.action", "Action", "Icon.Edit", LayoutPage.Editor, 3, 3),
        new("edit.name", "Name", "Icon.Edit", LayoutPage.Editor, 3, 3),
        new("edit.time", "Time", "Icon.Clock", LayoutPage.Editor, 3, 3),
        new("edit.quick", "QuickTime", "Icon.Clock", LayoutPage.Editor, 3, 3),
        new("edit.when", "When", "Icon.Calendar", LayoutPage.Editor, 3, 3),

        // These views share controls with the dashboard, but keep independent positions and visibility.
        new("upcoming.clock", "ClockModule", "Icon.Clock", LayoutPage.Upcoming, Template: "clock"),
        new("upcoming.wake", "Wake", "Icon.Wake", LayoutPage.Upcoming, 1, Template: "quick.wake"),
        new("upcoming.sleep", "Sleep", "Icon.Sleep", LayoutPage.Upcoming, 1, Template: "quick.sleep"),
        new("upcoming.restart", "Restart", "Icon.Restart", LayoutPage.Upcoming, 1, Template: "quick.restart"),
        new("upcoming.shutdown", "Shutdown", "Icon.Shutdown", LayoutPage.Upcoming, 1, Template: "quick.shutdown"),
        new("upcoming.filter", "AllActions", "Icon.Filter", LayoutPage.Upcoming, 2, Template: "filter"),
        new("upcoming.schedules", "UpcomingSchedules", "Icon.Clock", LayoutPage.Upcoming, 3, 2, "schedules"),

        new("history.filter", "AllActions", "Icon.Filter", LayoutPage.History, 2, Template: "filter"),
        new("history.clear", "ClearPast", "Icon.Delete", LayoutPage.History, 1, Template: "clear"),
        new("history.list", "History", "Icon.History", LayoutPage.History, 3, 2, "schedules"),
    ];

    static readonly Dictionary<string, ModuleDefinition> byId = All.ToDictionary(d => d.Id, StringComparer.Ordinal);

    public static ImmutableArray<ModuleSlot> Default { get; } =
        [.. All.Select(d => new ModuleSlot(d.Id, d.Page, d.DefaultSpan))];

    public static ModuleDefinition Get(string id) => byId[id];

    static bool IsContent(LayoutPage page) => page is LayoutPage.Home or LayoutPage.Settings or LayoutPage.About;

    public static bool CanPlace(string id, LayoutPage page)
    {
        if (id is null || !byId.TryGetValue(id, out var d)) return false;
        if (d.Page == page) return true;
        if (!IsContent(d.Page)) return false;
        if (IsContent(page)) return true;
        // A filtered view owns its list, filter and quick actions. Independent preferences may accompany them.
        return page is LayoutPage.Upcoming or LayoutPage.History &&
            d.Page is LayoutPage.Settings or LayoutPage.About;
    }

    /// <summary>Repair persisted layouts without losing valid order, visibility or future additions.</summary>
    public static ImmutableArray<ModuleSlot> Normalize(IEnumerable<ModuleSlot>? slots)
    {
        if (slots is null or ImmutableArray<ModuleSlot> { IsDefaultOrEmpty: true }) return Default;

        var seen = new HashSet<string>(StringComparer.Ordinal);
        var accepted = new List<ModuleSlot>(All.Count);
        foreach (var originalSlot in slots)
        {
            if (originalSlot?.Id is null) continue;
            // Older layouts kept the Advanced settings shortcut under its original ID.
            var slot = originalSlot.Id == "parental" ? originalSlot with { Id = "advanced" } : originalSlot;
            if (!byId.TryGetValue(slot.Id, out var d) || !seen.Add(slot.Id)) continue;
            var validPage = CanPlace(slot.Id, slot.Page);
            accepted.Add(slot with
            {
                Page = validPage ? slot.Page : d.Page,
                Span = Math.Clamp(slot.Span, d.MinSpan, 3),
                Size = Math.Clamp(slot.Size, 1, 3),
                Frame = validPage ? slot.Frame?.Sanitize() : null,
                Group = slot.Hidden || string.IsNullOrWhiteSpace(slot.Group) ? null : slot.Group,
            });
        }
        // An untouched older About page keeps its native layout when new rows appear.
        // On customized pages append missing rows without moving groups or hidden items.
        if (seen.Count < All.Count)
        {
            var about = Default.Where(s => s.Page == LayoutPage.About).ToArray();
            if (accepted.Where(s => s.Page == LayoutPage.About).SequenceEqual(about.Where(s => seen.Contains(s.Id))))
            {
                accepted.RemoveAll(s => s.Page == LayoutPage.About);
                accepted.AddRange(about);
                foreach (var row in about) seen.Add(row.Id);
            }
            accepted.AddRange(Default.Where(s => !seen.Contains(s.Id)));
        }

        // Preserve the exact position of hidden items so they can be restored in place.
        var result = accepted.OrderBy(s => s.Page).ToArray();
        for (var start = 0; start < result.Length; start++)
        {
            var first = result[start];
            if (first.Group is null) continue;

            // One run, one width. Re-key by the first child so disjoint or cross-page groups cannot collide.
            var span = first.Span;
            var last = start;
            for (var i = start + 1; i < result.Length && result[i].Page == first.Page; i++)
            {
                if (result[i].Hidden) continue;
                if (result[i].Group != first.Group) break;
                span = Math.Max(span, Get(result[i].Id).MinSpan);
                last = i;
            }
            var group = last > start ? first.Id : null;
            for (var i = start; i <= last; i++)
                if (!result[i].Hidden) result[i] = result[i] with { Group = group, Span = span, Frame = first.Frame };
            start = last;
        }

        if (slots is ImmutableArray<ModuleSlot> original && original.AsSpan().SequenceEqual(result)) return original;
        return Default.AsSpan().SequenceEqual(result) ? Default : [.. result];
    }
}
