namespace TentTimer.Core;

/// <summary>Observed low-power interval. A late callback alone is not proof of a late resume.</summary>
public readonly record struct SleepInterval(DateTimeOffset Entered, DateTimeOffset Resumed)
{
    // Allow for platform startup and timestamp jitter. The existing five-minute
    // callback deadline is separate and must not be used to infer wake success.
    public static readonly TimeSpan ResumeGrace = TimeSpan.FromMinutes(1);
    public bool Missed(DateTimeOffset due) => Entered <= due && Resumed - due > ResumeGrace;
}

// Registration, kernel evidence and the lifetime of the supplementary timer are
// separate observations. None of them means the firmware has actually woken up.
public enum TimerEvidence { Unchecked, Listed, NotListed, AccessRequired, Unavailable }
public enum ResumeRequest { Off, Accepted, Unsupported, Failed }

public sealed record WakeHealth(WakeSlot? Next, RegistrationState? Registration, TimerEvidence Evidence,
    ResumeRequest Backup, bool RepairFailed)
{
    public static readonly WakeHealth Empty = new(null, null, TimerEvidence.Unchecked, ResumeRequest.Off, false);
    public bool RegistrationProblem => RepairFailed || Registration is RegistrationState.Incorrect
        or RegistrationState.Disabled or RegistrationState.Unknown or RegistrationState.Missing;
}
