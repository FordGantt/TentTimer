using System.Diagnostics.Eventing.Reader;
using System.Globalization;
using System.Xml;
using System.Xml.Linq;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>
/// Correlate the most recent resume event with the specific timer occurrence. Do not
/// inspect older events after an unrelated wake or log the event's device/context data.
/// </summary>
public sealed class WindowsWakeVerifier(ILog log) : IWakeVerifier
{
    static readonly TimeSpan Lookback = TimeSpan.FromMinutes(10);
    // docs/WAKE-FINDINGS.md observed a 10–15 second lead while Windows prepared the timer.
    static readonly TimeSpan EarlyWake = TimeSpan.FromSeconds(30);

    public WakeCheck Check(Guid scheduleId) => Check(scheduleId, null);

    public WakeCheck Check(Guid scheduleId, DateTimeOffset? scheduledFor)
    {
        try
        {
            return Observe(scheduleId, scheduledFor, DateTimeOffset.UtcNow, () => ResumeEvidence.Latest(true),
                Thread.Sleep);
        }
        catch (Exception e) when (e is EventLogException or UnauthorizedAccessException or System.Security.SecurityException
            or InvalidOperationException or System.ComponentModel.Win32Exception or IOException or FormatException or XmlException)
        {
            log.Write($"Wake check unavailable ({e.GetType().Name})");
            return WakeCheck.Unknown;
        }
    }

    // At shutdown the wake may be older than the live ten-minute observation window.
    // Read one immutable snapshot for the whole chain. Compare the actual resume time
    // with each original due time, never with the time of the shutdown request.
    public Func<WakeSlot, WakeCheck>? CaptureLastResume()
    {
        var signIn = WindowsSession.LastSignIn;
        try
        {
            var sample = ResumeEvidence.Latest(true);
            return slot => CheckPriorWake(slot, sample, signIn);
        }
        catch (Exception e) when (e is EventLogException or UnauthorizedAccessException or System.Security.SecurityException
            or InvalidOperationException or System.ComponentModel.Win32Exception or IOException or FormatException or XmlException)
        {
            log.Write($"Locked-session wake verification unavailable ({e.GetType().Name})");
            return _ => WakeCheck.Unknown;
        }
    }

    internal static WakeCheck CheckPriorWake(WakeSlot slot, ResumeEvidence.Observation? sample, DateTimeOffset? signIn)
    {
        if (signIn is null || signIn > slot.Due || sample?.Facts is not { ModernStandby: false } facts) return WakeCheck.Unknown;
        if (facts.Interval.Missed(slot.Due)) return WakeCheck.ResumedLate;
        if (facts.Resume < slot.Due - EarlyWake) return WakeCheck.AlreadyAwake;
        if (facts.Resume > slot.Due + SleepInterval.ResumeGrace) return WakeCheck.Unknown;
        return Classify(slot.Id, slot.Due, facts.Resume, sample.Xml, () => sample.Description);
    }

    internal static WakeCheck Observe(Guid id, DateTimeOffset? due, DateTimeOffset now,
        Func<ResumeEvidence.Observation?> read, Action<int> wait)
    {
        // The runner can start before Power-Troubleshooter has published its
        // event. A missing or old event does not mean the PC was already awake.
        var delayed = due is { } at && now - at > SleepInterval.ResumeGrace;
        for (var attempt = 0; ; attempt++)
        {
            var sample = read();
            var observedAt = sample?.Facts?.Resume ?? sample?.Created;
            if (sample is not null && observedAt is { } seen && now - seen <= Lookback &&
                seen <= now.AddSeconds(5) && (!delayed || due is null || seen >= due - EarlyWake))
            {
                if (sample.Facts is { } facts && due is { } scheduled && facts.Interval.Missed(scheduled))
                    return WakeCheck.ResumedLate;
                if (sample.Facts is { ModernStandby: true })
                    return due.HasValue && seen < due - EarlyWake ? WakeCheck.AlreadyAwake : WakeCheck.Unknown;
                return Classify(id, due, sample.Created, sample.Xml, () => sample.Description);
            }
            if (!delayed || attempt >= 3) return WakeCheck.Unknown;
            wait(350 * (attempt + 1));
        }
    }

    internal static WakeCheck Classify(Guid scheduleId, DateTimeOffset? due, DateTimeOffset? created,
        string? xml, Func<string?> description)
    {
        var at = created;
        string? context = null, source = null;
        bool unknownSource = false;
        if (!string.IsNullOrWhiteSpace(xml))
        {
            try
            {
                var fields = XElement.Parse(xml).Descendants().Where(e => e.Name.LocalName == "Data").ToArray();
                string? Field(string name) => fields.FirstOrDefault(e => e.Attribute("Name")?.Value == name)?.Value;
                if (DateTimeOffset.TryParse(Field("WakeTime"), CultureInfo.InvariantCulture,
                        DateTimeStyles.AssumeUniversal, out var actual)) at = actual;
                if (due is { } scheduled && at is { } resumed && DateTimeOffset.TryParse(Field("SleepTime"),
                    CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var slept) &&
                    slept.Year > 1900 && new SleepInterval(slept, resumed).Missed(scheduled))
                    return WakeCheck.ResumedLate;
                unknownSource = Field("WakeSourceType") == "0";
                context = Field("WakeTimerContext");
                source = Field("WakeSourceText");
            }
            catch (XmlException) { /* Fall back to the event timestamp and rendered description. */ }
        }

        if (due is { } expected)
        {
            if (at is null) return WakeCheck.Unknown;
            var offset = at.Value - expected;
            if (offset < -EarlyWake) return WakeCheck.AlreadyAwake;
            if (offset > ScheduledRunner.LateLimit) return WakeCheck.Unknown;
        }
        var task = TaskXml.TaskName(scheduleId);
        // On LTSC the context can name the timer broker, not the scheduled task.
        // Only trust the structured wake source in this case. Never let the rendered
        // description override a missing source or an explicit, different timer.
        if (string.Equals(context?.Trim(), "SystemEventsBroker", StringComparison.OrdinalIgnoreCase))
            return string.IsNullOrWhiteSpace(source) ? WakeCheck.Unknown : Match(source, task);
        if (!string.IsNullOrWhiteSpace(context)) return Match(context, task);
        if (!string.IsNullOrWhiteSpace(source) && Match(source, task) == WakeCheck.WokeOnSchedule)
            return WakeCheck.WokeOnSchedule;
        if (unknownSource && string.IsNullOrWhiteSpace(source)) return WakeCheck.Unknown;
        var text = description();
        if (!string.IsNullOrWhiteSpace(text)) return Match(text, task);
        return string.IsNullOrWhiteSpace(source) ? WakeCheck.Unknown : WakeCheck.OtherWakeSource;
    }

    internal static WakeCheck Match(string text, string task)
    {
        // Require the entire name rather than a prefix shared by a different task.
        static bool Part(char c) => char.IsLetterOrDigit(c) || c is '-' or '_' or '.';
        var start = text.IndexOf(task, StringComparison.OrdinalIgnoreCase);
        if (start < 0 || start > 0 && (Part(text[start - 1]) || text[start - 1] == '/')) return WakeCheck.OtherWakeSource;
        // TaskXml registers at the root. A task in a different scheduler folder can have
        // the same leaf name. Accept "\Name" and "NT TASK\Name", not "\Folder\Name".
        if (start >= 2 && text[start - 1] == '\\' && Part(text[start - 2]) &&
            !text.AsSpan(0, start).EndsWith(@"NT TASK\", StringComparison.OrdinalIgnoreCase))
            return WakeCheck.OtherWakeSource;
        var end = start + task.Length;
        return end < text.Length && (Part(text[end]) || text[end] is '\\' or '/')
            ? WakeCheck.OtherWakeSource : WakeCheck.WokeOnSchedule;
    }
}
