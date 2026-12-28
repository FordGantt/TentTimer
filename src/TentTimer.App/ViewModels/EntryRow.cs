using CommunityToolkit.Mvvm.ComponentModel;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

/// <summary>One row of the schedule list, with everything the template shows already formatted.</summary>
public sealed class EntryRow(ScheduleEntry entry, DateTimeOffset now) : ObservableObject
{
    public ScheduleEntry Entry => entry;

    internal void Refresh(ScheduleEntry value, DateTimeOffset current)
    {
        entry = value;
        now = current;
        OnPropertyChanged(string.Empty);
    }
    public ActionStyle Style => ActionStyle.Of(entry.Action);

    public bool IsPast => entry.Kind == EntryKind.Past;
    public bool IsPaused => entry.Kind == EntryKind.Paused;
    public bool IsUpcoming => entry.Kind == EntryKind.Upcoming;

    public string Name => (entry.Run?.UseActionName ?? entry.Schedule?.UseActionName) == true ? Style.Label : entry.Name;

    public string KindLabel => UiText.Get(entry.Kind.ToString());

    public string WhenText => entry.When is { } when
        ? when.ToLocalTime().ToString(UiText.Get("RowDatePattern") + " · HH:mm", UiText.Culture) : "";

    public string TimeText => entry.When?.LocalDateTime.ToString("HH:mm", System.Globalization.CultureInfo.InvariantCulture) ?? "";
    public string DateLabel
    {
        get
        {
            if (entry.When is not { } moment) return "";
            var date = moment.LocalDateTime.Date;
            var day = (date - now.LocalDateTime.Date).Days;
            return day is 0 or 1
                ? UiText.Get(day == 0 ? "Today" : "Tomorrow") + " " + date.ToString("M", UiText.Culture)
                : date.ToString(UiText.Get(date.Year == now.LocalDateTime.Year ? "DatePattern" : "RowDatePattern"), UiText.Culture);
        }
    }
    public string RepeatLabel => IsPast || entry.IsPostponed ? DateLabel : DetailText;
    public string StatusText => IsPaused ? KindLabel : IsPast || entry.IsPostponed ? DetailText : DateLabel;
    string PlanIndicator => (IsPast ? null : entry.Schedule) switch
    {
        { Action: PowerAction.Wake, WakePresetId: not null } => "  ·  " + Advanced.Words.Get("Adv.Presets"),
        { AllowsLockedRetry: true } => "  ·  " + UiText.Get(entry.Action == PowerAction.Restart
            ? "LockedRestartTag" : "LockedShutdownTag"),
        _ => "",
    };
    public string Description => $"{Style.Label}  ·  {StatusText}{PlanIndicator}";
    public string Summary => $"{Name} · {Style.Label} · {WhenText} · {RelativeText} · {DetailText}{PlanIndicator}";

    public string RelativeText => entry.When is { } when ? Relative(when - now) : "";

    public string DetailText => IsPast ? OutcomeText(entry.Run)
        : entry.IsPostponed ? UiText.Get("Postponed") : RepeatText(entry.Schedule?.Recurrence);

    static string RepeatText(Recurrence? repeat)
    {
        if (repeat is null) return "";
        if (repeat.Date is { } date) return UiText.Format("OnceDate", date.ToString("d", UiText.Culture));
        if (repeat.Days.Length == 7) return UiText.Get("EveryDay");
        if (repeat.Days.SequenceEqual(Recurrence.Weekdays.Days)) return UiText.Get("Weekdays");
        if (repeat.Days.SequenceEqual(Recurrence.Weekends.Days)) return UiText.Get("Weekends");
        return string.Join(UiText.Culture.TextInfo.ListSeparator + " ",
            repeat.Days.OrderBy(d => ((int)d + 6) % 7).Select(UiText.Culture.DateTimeFormat.GetAbbreviatedDayName));
    }

    // The original history format stores wake results and postponement durations in English.
    // Interpret only those known details. User content and OS diagnostics pass through unchanged.
    static string OutcomeText(RunRecord? run) => run?.Outcome switch
    {
        null => UiText.Get("NotRun"),
        RunOutcome.DryRun => UiText.Get("Logged"),
        RunOutcome.WakeUnconfirmed => UiText.Get("UnknownWake"),
        RunOutcome.SkippedLate when run.Detail == nameof(WakeCheck.ResumedLate) => UiText.Get("WakeResumedLate"),
        RunOutcome.SkippedLate when run.Action == PowerAction.Wake => UiText.Get("WakeMissed"),
        RunOutcome.SkippedLate when run.Detail == "MissedTrigger" => UiText.Get("MissedTrigger"),
        RunOutcome.SkippedLate => UiText.Get("Skipped"),
        RunOutcome.Failed when run.Detail == "Windows rejected the power request (1271)" &&
            run.Action is PowerAction.Shutdown or PowerAction.Restart => UiText.Format("Failed",
                UiText.Get(run.Action == PowerAction.Restart ? "LockedRestartFailed" : "LockedShutdownFailed")),
        RunOutcome.Failed => UiText.Format("Failed", run.Detail),
        RunOutcome.CancelledForToday when run.Detail == ScheduledRunner.AutomaticLimitDetail => UiText.Get("SkipAtLimit"),
        RunOutcome.CancelledForToday when run.Detail == ScheduledRunner.ActivityChangedDetail => UiText.Get("SkipActivityChanged"),
        RunOutcome.CancelledForToday => UiText.Get("CancelledActive"),
        RunOutcome.Postponed => PostponedText(run.Detail),
        _ => run.Detail switch
        {
            null => UiText.Get("Done"),
            ScheduledRunner.OnTimeWakeDetail => UiText.Get("Woke"),
            ScheduledRunner.AlreadyAwakeDetail => UiText.Get("Awake"),
            "Something else woke the computer" => UiText.Get("OtherWake"),
            "Could not confirm what woke the computer" => UiText.Get("UnknownWake"),
            _ => run.Detail,
        },
    };

    static string PostponedText(string? detail)
    {
        const string prefix = "Postponed ", oldSuffix = ": you were active";
        if (detail is null || !detail.StartsWith(prefix, StringComparison.Ordinal)) return UiText.Get("Postponed");
        var duration = detail[prefix.Length..];
        if (duration.EndsWith(oldSuffix, StringComparison.Ordinal)) duration = duration[..^oldSuffix.Length];
        if (duration.Length < 2 || duration[^1] is not ('h' or 'm')) return UiText.Get("Postponed");
        return UiText.Format("PostponedBy", UiText.Format(duration[^1] == 'h' ? "Hours" : "Minutes", duration[..^1]));
    }

    public bool CanEdit => entry.Schedule is not null;
    public bool CanToggle => !IsPast;
    public string ToggleLabel => UiText.Get(IsPaused ? "Resume" : "Pause");

    public bool Matches(string filter, PowerAction? action, string search) =>
        (filter == "All" || (filter == "Upcoming" ? !IsPast : IsPast))
        && (action is null || entry.Action == action)
        && (search.Length == 0 || Name.Contains(search, StringComparison.CurrentCultureIgnoreCase));

    internal static string Relative(TimeSpan span)
    {
        var future = span >= TimeSpan.Zero;
        var d = span.Duration();
        var text = d.TotalMinutes < 1 ? UiText.Get("LessMinute")
            : d.TotalHours < 1 ? UiText.Format("Minutes", (int)d.TotalMinutes)
            : d.TotalDays < 1 && d.Minutes == 0 ? UiText.Format("Hours", (int)d.TotalHours)
            : d.TotalDays < 1 ? UiText.Format("HourMinute", (int)d.TotalHours, d.Minutes)
            : d.TotalDays < 2 ? UiText.Format("DayHour", d.Hours)
            : UiText.Format("Days", (int)d.TotalDays);
        return UiText.Format(future ? "Future" : "Ago", text);
    }
}
