namespace TentTimer.Core;

/// <summary>Observe the initiating desktop without granting permission to force a power request.</summary>
internal sealed class PowerActivityGuard(ISessionActivity activity, bool protectInput, TimeSpan threshold,
    Schedule schedule, DateTimeOffset due, ILog log)
{
    DesktopState previous;

    internal readonly record struct Sample(DesktopState State, TimeSpan? Idle)
    {
        public bool Unavailable => State is not (DesktopState.Locked or DesktopState.Ready);
    }

    public bool IsActive(Sample sample) =>
        protectInput && sample.State == DesktopState.Ready && (sample.Idle is null || sample.Idle < threshold);

    public Sample Read(string phase, bool explicitProceed = false)
    {
        var state = DesktopState.Unavailable;
        TimeSpan? idle = null;
        var input = "skipped";
        string? failure = null;
        try
        {
            state = activity.Session;
            // In particular, never let synthetic input or a failed idle query veto a confirmed lock.
            if (state == DesktopState.Ready && protectInput && !explicitProceed)
            {
                input = "unavailable";
                idle = activity.ReadIdleTime();
                if (idle is { } value) input = ((long)value.TotalSeconds).ToString();
            }
        }
        catch (Exception error)
        {
            // An inaccessible session and a failed input sample both require a conservative decision.
            failure = error.GetType().Name;
        }

        var sample = new Sample(state, idle);
        previous = state;
        Write(log, $"Power check id={schedule.Id:N} action={schedule.Action} due={due:O} phase={phase} " +
            $"session={state} protection={protectInput} idleSeconds={input} thresholdSeconds={(long)threshold.TotalSeconds}" +
            (failure is null ? "" : $" error={failure}"));
        return sample;
    }

    // A timeout may not approve a newly unlocked or newly active desktop. An explicit "now"
    // click is itself input and must not be mistaken for an automatic deferral.
    public DecisionSource? BlockReason(PostponeDecision? decision, string phase)
    {
        var wasLocked = previous == DesktopState.Locked;
        var explicitProceed = decision is { Choice: PostponeChoice.Proceed, Source: DecisionSource.User };
        var current = Read(phase, explicitProceed);
        if (current.Unavailable) return DecisionSource.SessionUnavailable;
        if (explicitProceed || current.State == DesktopState.Locked) return null;
        if (wasLocked) return DecisionSource.Unlocked;
        if (!IsActive(current)) return null;
        return current.Idle is null ? DecisionSource.IdleUnavailable : DecisionSource.InputResumed;
    }

    internal static void Write(ILog log, string message)
    {
        try { log.Write(message); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            System.Diagnostics.Trace.WriteLine(error.GetType().Name);
        }
    }
}
