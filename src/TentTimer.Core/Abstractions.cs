namespace TentTimer.Core;

public interface ILog
{
    void Write(string message);
}

public interface IPowerController
{
    void Shutdown();
    /// <summary>Request normal shutdown first. Only a platform that can verify a locked desktop may retry.</summary>
    void Shutdown(Func<bool> allowLockedRetry) => Shutdown();
    void Restart();
    void Restart(Func<bool> allowLockedRetry) => Restart();
    /// <summary>Request sleep according to the current device capabilities and the user's sleep policy.</summary>
    void Sleep();
    void Hibernate();
    void TurnDisplayOn();
}

/// <summary>Arms the OS scheduler so a schedule runs even when the app is closed.</summary>
public interface IScheduleBackend
{
    void Register(Schedule schedule, DateTimeOffset runAt);
    // A platform with native recurrence can retain the calendar beside the one-off retry.
    void RegisterRetry(Schedule schedule, DateTimeOffset retry, DateTimeOffset? following) => Register(schedule, retry);
    void Unregister(Guid scheduleId);
}

/// <summary>For schedulers whose job definitions are writable by the interactive user.
/// Save is the only origin of trust. Restore, repeat and postpone must retain that scope.</summary>
public interface IAuthorizedScheduleBackend : IScheduleBackend
{
    void Save(Schedule schedule, Schedule? previous, DateTimeOffset? next, bool approvedEdit, Action persist);
    void Restore(Schedule schedule);
    bool Verify(Schedule schedule, ScheduleTrigger trigger, bool consume);
    bool CanPerform(Schedule schedule, ScheduleTrigger trigger);
}

public interface ICapabilityProbe
{
    PowerCapabilities Probe();
}

public interface IScheduleStore
{
    IReadOnlyList<Schedule> Load();
    void Save(IReadOnlyList<Schedule> schedules);
}

public interface IHistoryStore
{
    IReadOnlyList<RunRecord> Load();
    void Save(IReadOnlyList<RunRecord> records);
}

public enum WakeCheck
{
    WokeOnSchedule,
    AlreadyAwake,
    OtherWakeSource,
    Unknown,
    /// <summary>Windows reports that the machine was still asleep past the scheduled wake.</summary>
    ResumedLate,
}

/// <summary>Optional local features. Invoked after the activity prompt, with the original schedule snapshot.</summary>
public interface IScheduleEffects
{
    Action<bool>? BeforePower(Schedule schedule, RunRecord record);
    /// <summary>Allow an opted-in preset to wait for delayed wake evidence before history is recorded.</summary>
    WakeCheck ConfirmWake(Schedule schedule, RunRecord record, WakeCheck initial, Func<WakeCheck> recheck) => initial;
    void AfterWake(Schedule schedule, RunRecord record, WakeCheck check);
}

/// <summary>Confirms after a wake run that the PC was actually woken by its timer.</summary>
public interface IWakeVerifier
{
    WakeCheck Check(Guid scheduleId);
    WakeCheck Check(Guid scheduleId, DateTimeOffset? scheduledFor) => Check(scheduleId);

    /// <summary>Optional snapshot for a later power action. Never starts a wake or a preset.</summary>
    Func<WakeSlot, WakeCheck>? CaptureLastResume() => null;
}

/// <summary>Starts the tray app (<c>--tray</c>) when the user signs in, so wake handling and update checks keep running.</summary>
public interface ILoginItem
{
    bool IsEnabled { get; }
    bool HasExistingChoice => IsEnabled;
    void SetEnabled(bool enabled);
}

/// <summary>How long the user has gone without touching the keyboard or mouse.</summary>
public interface IIdleTimeProvider
{
    TimeSpan IdleTime { get; }
}

/// <summary>Session-aware input sampling for shutdown and restart. A failed read is not proof of inactivity.</summary>
public interface ISessionActivity : IIdleTimeProvider
{
    DesktopState Session { get; }
    TimeSpan? ReadIdleTime();
}

public enum PostponeChoice
{
    /// <summary>Go ahead with the scheduled action now.</summary>
    Proceed,
    /// <summary>Check again after <see cref="PostponeDecision.PostponeBy"/>.</summary>
    Postpone,
    /// <summary>Skip today's run; the schedule still fires at its next normal occurrence.</summary>
    CancelledForToday,
}

public enum DecisionSource
{
    User, Timeout, DurationTimeout, Dismissed, PromptFailure, SessionUnavailable, Unlocked, InputResumed,
    IdleUnavailable, AutomaticLimit
}

public sealed record PostponeDecision(PostponeChoice Choice, TimeSpan? PostponeBy = null,
    DecisionSource Source = DecisionSource.User)
{
    public static PostponeDecision Defer(DecisionSource reason) =>
        new(PostponeChoice.Postpone, ScheduledRunner.DefaultPostpone, reason);
}

/// <summary>One deadline per occurrence. Only an unattended power warning may time out to Proceed.</summary>
public readonly record struct PowerReminder(TimeSpan Duration, bool ActiveUse)
{
    public bool AtAutomaticLimit { get; init; }
    public const int MaxSeconds = 600;
    public static PowerReminder? For(PowerAction action, bool active, int seconds)
    {
        if (action == PowerAction.Wake) return null;
        if (action is PowerAction.Shutdown or PowerAction.Restart && seconds > 0)
            return new(TimeSpan.FromSeconds(Math.Min(seconds, MaxSeconds)), active);

        // Zero turns off the ordinary warning. The separate active-use check still protects ongoing work.
        return active ? new(TimeSpan.FromMinutes(2), true) : null;
    }

    public PostponeDecision OnTimeout(bool choosingDuration) =>
        choosingDuration ? PostponeDecision.Defer(DecisionSource.DurationTimeout) :
        ActiveUse ? PostponeDecision.Defer(DecisionSource.Timeout) :
        new(PostponeChoice.Proceed, Source: DecisionSource.Timeout);
}

public interface IActivityPrompt
{
    PostponeDecision Ask(Schedule schedule, DateTimeOffset scheduledFor, PowerReminder reminder);
}
