namespace TentTimer.Core;

/// <summary>What the hardware and Windows power settings allow.</summary>
public sealed record PowerCapabilities(
    bool ModernStandby,
    bool S3Sleep,
    bool Hibernate,
    bool WakeTimersOnAc,
    bool WakeTimersOnBattery,
    bool OnAcPower)
{
    public bool WakeTimersKnown { get; init; } = true;

    // The active supply can be restricted to important system timers even though
    // the other supply permits all scheduled timers.
    public bool ImportantTimersOnly { get; init; }

    public bool SleepSupportKnown { get; init; } = true;
    public bool SupplyKnown { get; init; } = true;
    /// <summary>Null when firmware did not report a usable RTC wake depth. S5 is never assumed.</summary>
    public bool? RtcFromHibernate { get; init; }
    public bool TimersEnabled => WakeTimersKnown && (WakeTimersOnAc || WakeTimersOnBattery);
}

public sealed record WakeAssessment(bool CanWake, IReadOnlyList<string> Guidance, IReadOnlyList<string> Warnings)
{
    public IReadOnlyList<string> Notes => [.. Guidance, .. Warnings];
}

public static class WakeAdvisor
{
    public static WakeAssessment Assess(PowerCapabilities caps, bool useModernStandby = false)
    {
        var guidance = new List<string>();
        var warnings = new List<string>();
        if (!caps.WakeTimersKnown || !caps.SleepSupportKnown || !caps.SupplyKnown)
            warnings.Add(UiText.Get("WakeCheckUnavailable"));
        var importantOnly = caps.WakeTimersKnown && caps.SupplyKnown && caps.ImportantTimersOnly;
        if (importantOnly) warnings.Add(UiText.Get("WakeImportantOnly"));
        else if (caps.WakeTimersKnown && caps.SupplyKnown && !caps.TimersEnabled) warnings.Add(UiText.Get("WakeDisabled"));
        if (caps.SleepSupportKnown && !caps.S3Sleep)
        {
            if (useModernStandby && SleepPolicy.SupportsModernStandby(caps))
                guidance.Add(UiText.Get("ModernStandbyOn"));
            else if (!caps.Hibernate) warnings.Add(UiText.Get("NoHibernate"));
            else if (caps.RtcFromHibernate == false) warnings.Add(UiText.Get("WakeNoRtc"));
            else guidance.Add(UiText.Get("UseHibernate"));
        }

        if (caps.TimersEnabled && !caps.WakeTimersOnBattery)
        {
            var unplugged = caps.SupplyKnown && !caps.OnAcPower;
            (unplugged ? warnings : guidance).Add(UiText.Get("NeedPower"));
            if (unplugged && !importantOnly) warnings.Add(UiText.Get("OnBattery"));
        }
        else if (caps.TimersEnabled && !caps.WakeTimersOnAc)
        {
            (caps.SupplyKnown && caps.OnAcPower ? warnings : guidance).Add(UiText.Get("BatteryOnly"));
        }

        return new(warnings.Count == 0, guidance, warnings);
    }
}

public static class SleepPolicy
{
    public static bool SupportsModernStandby(PowerCapabilities caps) =>
        caps is { SleepSupportKnown: true, ModernStandby: true, S3Sleep: false };

    /// <summary>True when an enabled wake schedule is still to come, so sleep must be wake-capable.</summary>
    public static bool HasPendingWake(IEnumerable<Schedule> schedules, DateTimeOffset now, TimeZoneInfo zone) =>
        schedules.Any(s => s.Action == PowerAction.Wake && ScheduleCalculator.NextOccurrence(s, now, zone) is not null);
}
