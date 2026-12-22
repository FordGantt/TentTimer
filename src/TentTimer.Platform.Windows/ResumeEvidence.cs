using System.Diagnostics.Eventing.Reader;
using System.Globalization;
using System.Xml.Linq;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>Resume facts only. A requested RTC time must never authorize an automation.</summary>
internal sealed record ResumeEvidence(DateTimeOffset Sleep, DateTimeOffset Resume, int State, int Source,
    DateTimeOffset? RequestedAc, DateTimeOffset? RequestedDc)
{
    public SleepInterval Interval => new(Sleep, Resume);
    public bool ModernStandby => State == 1;

    public override string ToString() =>
        $"sleep={Sleep:O} resume={Resume:O} powerState={State} mode={(ModernStandby ? "S0" : State == 5 ? "S4" : "sleep")} wakeSourceType={Source} " +
        $"programmedAc={RequestedAc:O} programmedDc={RequestedDc:O}";

    public string Relate(DateTimeOffset due)
    {
        if (due < Sleep || due > Resume) return "outside-last-sleep";
        bool Near(DateTimeOffset? instant) => instant is { } at && at <= due && due - at <= TimeSpan.FromMinutes(1);
        // Times alone cannot identify the owner or prove what the firmware did.
        return Near(RequestedAc) || Near(RequestedDc) ? "asleep-at-due,timer-near-due" : "asleep-at-due";
    }

    internal static ResumeEvidence? Read() => Latest(false)?.Facts;

    // Localized source text is used only inside the verifier, never persisted.
    internal sealed record Observation(ResumeEvidence? Facts, DateTimeOffset? Created, string Xml, string? Description);

    internal static Observation? Latest(bool includeSource)
    {
        // Kernel-Power 107 can have the pre-hibernation system time. Match in record order,
        // not by sorting event timestamps or treating that timestamp as the actual resume.
        const string filter = "*[System[(Provider[@Name='Microsoft-Windows-Power-Troubleshooter'] and EventID=1) or " +
            "(Provider[@Name='Microsoft-Windows-Kernel-Power'] and (EventID=107 or EventID=507))]]";
        using var reader = new EventLogReader(new EventLogQuery("System", PathType.LogName, filter) { ReverseDirection = true });
        for (var n = 0; n < 12; n++)
        {
            using var resume = reader.ReadEvent();
            if (resume is null || resume.Id == 107) return null; // newer resume still being published
            var xml = resume.ToXml();
            DateTimeOffset? created = resume.TimeCreated;
            if (resume.Id == 507)
            {
                if (ParseModern(xml, created) is { } modern) return new(modern, created, xml, null);
                continue; // display-only transition
            }
            string? description = null;
            if (includeSource)
            {
                try { description = resume.FormatDescription(); }
                catch (EventLogException) { /* Keep the structured fields. */ }
            }
            // A brief screen-off 507 is frequently interleaved between 107 and event 1.
            string? power = null;
            for (var i = 0; i < 8; i++)
            {
                using var prior = reader.ReadEvent();
                if (prior is null || prior.Id == 1) break;
                if (prior.Id == 107) { power = prior.ToXml(); break; }
                if (ParseModern(prior.ToXml(), prior.TimeCreated) is not null) break;
            }
            return new(Parse(xml, power), created, xml, description);
        }
        return null;
    }

    internal static ResumeEvidence? ParseModern(string xml, DateTimeOffset? created)
    {
        if (created is not { } at) return null;
        var data = XElement.Parse(xml);
        string? Field(string key) => data.Descendants().FirstOrDefault(e =>
            e.Name.LocalName == "Data" && (string?)e.Attribute("Name") == key)?.Value;
        // Exclude time spent with only the display off. A timer source cannot
        // be inferred from a matching timestamp or the numeric exit reason.
        if (!bool.TryParse(Field("SleepEntered"), out var entered) || !entered ||
            !long.TryParse(Field("SleepDurationInUs"), CultureInfo.InvariantCulture, out var us) ||
            us <= 0 || us > at.UtcTicks / 10 || us > at.Ticks / 10 ||
            long.TryParse(Field("DurationInUs"), CultureInfo.InvariantCulture, out var total) && us > total)
            return null;
        return new(at.AddTicks(-us * 10), at, 1, 0, null, null);
    }

    internal static ResumeEvidence? Parse(string xml, string? kernel)
    {
        static string? Field(XElement? element, string key) => element?.Descendants()
            .FirstOrDefault(e => e.Name.LocalName == "Data" && (string?)e.Attribute("Name") == key)?.Value;
        static DateTimeOffset? Instant(XElement? element, string key) =>
            DateTimeOffset.TryParse(Field(element, key), CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var at)
                && at.Year > 1900 ? at.ToLocalTime() : null;
        var data = XElement.Parse(xml);
        if (Instant(data, "SleepTime") is not { } sleep || Instant(data, "WakeTime") is not { } wake || wake <= sleep)
            return null;
        var power = kernel == null ? null : XElement.Parse(kernel);
        if (Field(data, "EffectiveState") != Field(power, "WakeFromState")) power = null;
        int.TryParse(Field(data, "EffectiveState"), out var state);
        int.TryParse(Field(data, "WakeSourceType"), out var source);
        return new(sleep, wake, state, source, Instant(power, "ProgrammedWakeTimeAc"), Instant(power, "ProgrammedWakeTimeDc"));
    }
}
