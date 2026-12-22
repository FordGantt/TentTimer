namespace TentTimer.Core;

public enum PowerAction
{
    Shutdown,
    Restart,
    /// <summary>Sleep using the device policy. On Modern Standby PCs the user can opt into native sleep.</summary>
    Sleep,
    /// <summary>Wake the PC and turn the screen on.</summary>
    Wake,
}

/// <summary>When a schedule repeats: once on a date, or on chosen days of the week.</summary>
public sealed record Recurrence
{
    public DateOnly? Date { get; init; }
    public DayOfWeek[] Days { get; init; } = [];

    public bool IsOnce => Date is not null;

    public static Recurrence Once(DateOnly date) => new() { Date = date };

    public static Recurrence Weekly(params DayOfWeek[] days) => new() { Days = days.Distinct().Order().ToArray() };

    public static Recurrence Daily => Weekly(Enum.GetValues<DayOfWeek>());

    public static Recurrence Weekdays =>
        Weekly(DayOfWeek.Monday, DayOfWeek.Tuesday, DayOfWeek.Wednesday, DayOfWeek.Thursday, DayOfWeek.Friday);

    public static Recurrence Weekends => Weekly(DayOfWeek.Saturday, DayOfWeek.Sunday);

    public override string ToString()
    {
        if (Date is { } date) return $"Once on {date:yyyy-MM-dd}";
        if (Days.Length == 7) return "Every day";
        if (Days.SequenceEqual(Weekdays.Days)) return "Weekdays";
        if (Days.SequenceEqual(Weekends.Days)) return "Weekends";
        return string.Join(", ", Days.Select(d => d.ToString()[..3]));
    }
}

public sealed record Schedule
{
    public Guid Id { get; init; } = Guid.NewGuid();
    public string Name { get; init; } = "";
    /// <summary>Only automatically generated names follow language changes. Never infer this from user text.</summary>
    public bool UseActionName { get; init; }
    public PowerAction Action { get; init; }
    public TimeOnly Time { get; init; }
    public Recurrence Recurrence { get; init; } = Recurrence.Daily;
    public bool Enabled { get; init; } = true;

    /// <summary>Only a wake task may reference an automation. The steps stay in a separate user-protected file.</summary>
    [System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)]
    public Guid? WakePresetId { get; init; }

    /// <summary>The exact action approved on the last save. Consent never follows an action change.</summary>
    [System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)]
    public PowerAction? LockedRetryFor { get; init; }

    [System.Text.Json.Serialization.JsonIgnore]
    public bool AllowsLockedRetry => Action is PowerAction.Shutdown or PowerAction.Restart && LockedRetryFor == Action;

    [System.Text.Json.Serialization.JsonIgnore]
    public string DisplayName => UseActionName ? UiText.ActionName(Action) : Name;
}

public enum RunOutcome
{
    Done,
    /// <summary>Dry-run was on, so the action was only logged.</summary>
    DryRun,
    /// <summary>The OS started the run too late (the PC was off or asleep), so it was not carried out.</summary>
    SkippedLate,
    /// <summary>The user was active; the action will be tried again after a delay they chose.</summary>
    Postponed,
    /// <summary>The user was active and chose to skip today's run.</summary>
    CancelledForToday,
    Failed,
    /// <summary>The callback ran, but there was no proof of the wake source.</summary>
    WakeUnconfirmed,
}

/// <summary>One past run of a schedule, kept so the app can show what happened.</summary>
public sealed record RunRecord
{
    public Guid Id { get; init; } = Guid.NewGuid();
    public Guid ScheduleId { get; init; }
    public string Name { get; init; } = "";
    /// <summary>Only automatically generated names follow language changes. Never infer this from user text.</summary>
    public bool UseActionName { get; init; }
    public PowerAction Action { get; init; }
    public DateTimeOffset? ScheduledFor { get; init; }
    public DateTimeOffset RanAt { get; init; }
    public RunOutcome Outcome { get; init; }
    public string? Detail { get; init; }

    // Preserve the original observation when correcting an earlier ambiguous
    // history item. Neither this field nor history is used to authorize a run.
    [System.Text.Json.Serialization.JsonIgnore(Condition = System.Text.Json.Serialization.JsonIgnoreCondition.WhenWritingNull)]
    public string? InitialWakeDetail { get; init; }
}
