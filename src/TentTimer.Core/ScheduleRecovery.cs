namespace TentTimer.Core;

/// <summary>Distinguish an absent task from an inaccessible scheduler and an explicit OS pause.</summary>
public enum RegistrationState { Ready, Missing, Incorrect, Running, Disabled, Unknown }

public sealed record ScheduleRegistration(RegistrationState State, ScheduleTrigger? Trigger = null,
    DateTimeOffset? Next = null, int? LastResult = null, string? Problem = null)
{
    public bool Covers(Schedule plan, DateTimeOffset due) =>
        State == RegistrationState.Ready && Trigger is { } command && command.Matches(plan) &&
        command.Weekly == !plan.Recurrence.IsOnce && command.Due <= due &&
        Next?.ToUnixTimeSeconds() == due.ToUnixTimeSeconds();
}

public interface IScheduleInspector
{
    ScheduleRegistration Inspect(Schedule schedule);
    // Called under the plan edit lease. A normal readback never changes the registration.
    ScheduleRegistration InspectForRecovery(Schedule schedule) => Inspect(schedule);
}

public readonly record struct WakeSlot(Guid Id, DateTimeOffset Due);

public sealed class RecoveryReport
{
    public int Checked { get; internal set; }
    public int Repaired { get; internal set; }
    public int Missed { get; internal set; }
    public int MissedWakes { get; internal set; }
    public int Failed { get; internal set; }
    public DateTimeOffset? ReviewAt { get; private set; }
    public WakeSlot? NextWake { get; internal set; }
    public RegistrationState? WakeState { get; internal set; }
    public DateTimeOffset? LastMissedWake { get; internal set; }

    internal void Review(DateTimeOffset at)
    {
        if (ReviewAt is null || at < ReviewAt) ReviewAt = at;
    }
}

public sealed partial class ScheduleService
{
    public event Action? Changed;
    internal static readonly TimeSpan DispatchGrace = TimeSpan.FromSeconds(25);

    // Reconcile an already recorded callback only when Windows proves that the
    // user session was asleep at its due time. Never reinsert a cleared row.
    public int CorrectLateWakeHistory(SleepInterval interval)
    {
        if (interval.Resumed <= interval.Entered || interval.Resumed > Now ||
            Now - interval.Resumed >= TimeSpan.FromHours(24)) return 0;
        using var write = StoreLease.Enter(history);
        var records = history.Load().ToArray();
        var count = 0;
        for (var i = 0; i < records.Length; i++)
        {
            var row = records[i];
            if (row is not { Action: PowerAction.Wake, Outcome: RunOutcome.Done or RunOutcome.WakeUnconfirmed,
                    ScheduledFor: { } due, Detail: "The computer was already awake" or
                        "Something else woke the computer" or "Could not confirm what woke the computer" } ||
                !interval.Missed(due) || row.RanAt < interval.Resumed - ScheduledRunner.EarlyLimit ||
                row.RanAt - due > ScheduledRunner.LateLimit || row.RanAt > Now) continue;
            records[i] = row with { Outcome = RunOutcome.SkippedLate, Detail = nameof(WakeCheck.ResumedLate),
                InitialWakeDetail = row.Detail };
            count++;
        }
        if (count > 0)
        {
            history.Save(records);
            Diagnostic($"wake history corrected={count} resume={Local(interval.Resumed):O} evidence=asleep-at-due,resumed-late");
        }
        return count;
    }

    public bool IsNextWake(WakeSlot target)
    {
        var now = Now;
        var zone = Zone;
        var found = false;
        foreach (var plan in store.Load())
        {
            if (plan.Action != PowerAction.Wake ||
                ScheduleCalculator.NextOccurrence(plan, now, zone) is not { } next) continue;
            if (next < target.Due) return false;
            if (plan.Id == target.Id && next == target.Due) found = true;
        }
        return found;
    }

    internal DateTimeOffset? ResolveWeekly(Schedule schedule, ScheduleTrigger trigger)
    {
        var due = trigger.LatestDue(schedule, Now + ScheduledRunner.EarlyLimit, Zone);
        if (due is not { } at) return null;
        var state = checkpoints.Read(schedule);
        if (ExpectedSlot(schedule, state) is { } next && at.ToUnixTimeSeconds() < next.ToUnixTimeSeconds()) return null;
        // A command may include an off-calendar retry. Only a matching saved retry authorizes it.
        return OccursAt(schedule, at) || state?.PostponedTo?.ToUnixTimeSeconds() == at.ToUnixTimeSeconds() ? at : null;
    }

    // Saved dates follow the user's wall clock after a time-zone change. A snooze
    // is an explicit duration, so its absolute instant must not move with the zone.
    DateTimeOffset? ExpectedSlot(Schedule plan, ScheduleCheckpoint? state)
    {
        if (state?.PostponedTo is { } retry) return retry;
        if (plan.Recurrence.Date is { } date)
            return ScheduleCalculator.ToInstant(date.ToDateTime(plan.Time), Zone);
        if (state?.Expected is { } first)
            return ScheduleCalculator.ToInstant(DateOnly.FromDateTime(first.DateTime).ToDateTime(plan.Time), Zone);
        return state is { LastDue: > 0 }
            ? ScheduleCalculator.NextOccurrence(plan, DateTimeOffset.FromUnixTimeSeconds(state.LastDue), Zone)
            : null;
    }

    // A native calendar may fire on Tuesday even when Monday was missed and the
    // tray never ran. The caller owns the schedule lease. Only use saved evidence,
    // never infer earlier misses from the command's original registration date.
    internal void RecordPriorGaps(Schedule plan, DateTimeOffset current)
    {
        var state = checkpoints.Read(plan);
        if (ExpectedSlot(plan, state) is not { } first || first >= current) return;
        var now = Now;
        var at = first < now.AddDays(-31)
            ? ScheduleCalculator.NextOccurrence(plan, now.AddDays(-31), Zone) : first;
        while (at is { } missed && missed < current && now - missed > ScheduledRunner.LateLimit)
        {
            if (!Consumed(plan, missed))
            {
                RecordMiss(plan, missed, now);
                Diagnostic($"missed due={Local(missed):O} detected={Local(now):O} " +
                    $"lateSeconds={(long)(now - missed).TotalSeconds} reason=calendar id={plan.Id:N} action={plan.Action}");
            }
            at = ScheduleCalculator.NextOccurrence(plan, missed, Zone);
        }
    }

    void RememberExpected(Schedule plan, DateTimeOffset next)
    {
        // A new schedule must not inherit a missed run from before its creation.
        // A diagnostic checkpoint error must not roll back a successfully saved task.
        try { checkpoints.Save(plan, DateTimeOffset.UnixEpoch, null, next); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            Diagnostic($"checkpoint failed id={plan.Id:N} error={error.GetType().Name}");
        }
    }

    void Diagnostic(string summary)
    {
        try { log.Write("Recovery: " + summary); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        { System.Diagnostics.Trace.WriteLine(e.GetType().Name); }
    }

    /// <summary>
    /// Reconcile existing registrations, never blindly replace an in-flight trigger. The optional
    /// callback may only submit a wake to the normal stamped runner. No power action runs here.
    /// </summary>
    public RecoveryReport Reconcile(string reason, Action<Schedule, DateTimeOffset>? retryWake = null,
        bool wakeOnly = false, Func<SleepInterval?>? lastSleep = null)
    {
        var report = new RecoveryReport();
        if (backend is not IScheduleInspector inspector) return report;
        foreach (var snapshot in store.Load())
        {
            if (!snapshot.Enabled || wakeOnly && snapshot.Action != PowerAction.Wake) continue;
            try
            {
                using var lease = Edit(snapshot.Id);
                if (!Current(snapshot)) continue;
                report.Checked++;
                var observed = inspector.InspectForRecovery(snapshot);
                if (!Current(snapshot)) continue;
                ReconcileOne(snapshot, observed, inspector, report, reason, retryWake, lastSleep);
            }
            catch (Exception error)
            {
                report.Failed++;
                report.Review(Now.AddMinutes(1));
                Diagnostic($"reason={reason} id={snapshot.Id:N} action={snapshot.Action} error={error.GetType().Name} code=0x{error.HResult:X8}");
            }
        }
        return report;
    }

    void ReconcileOne(Schedule plan, ScheduleRegistration os, IScheduleInspector inspector, RecoveryReport report,
        string reason, Action<Schedule, DateTimeOffset>? retryWake, Func<SleepInterval?>? lastSleep)
    {
        var state = checkpoints.Read(plan);
        var now = Now;
        var code = os.LastResult is { } result ? $"0x{result:X8}" : "-";
        var details = $"reason={reason} id={plan.Id:N} action={plan.Action} state={os.State} " +
            $"next={os.Next:O} result={code} issue={os.Problem ?? "-"}";
        if (os.State is RegistrationState.Unknown or RegistrationState.Disabled)
        {
            // Never treat denied access or a Windows-side pause as permission to recreate a task.
            report.Failed++;
            report.Review(now.AddMinutes(5));
            Diagnostic($"unverified {details}");
            NoteWake(plan, NextRun(plan), os.State, report);
            return;
        }
        if (os.State == RegistrationState.Running)
        {
            report.Review(now.AddMinutes(1));
            return;
        }

        // A matching registered command is the migration anchor for pre-checkpoint installations.
        // Never infer that a newly saved plan should already have run earlier today.
        DateTimeOffset? expected = ExpectedSlot(plan, state);
        if (expected is null && os.Trigger is { } command && command.Matches(plan))
            expected = command.Due;

        if (expected is { } first && first <= now && (state is null || state.LastDue < first.ToUnixTimeSeconds()))
        {
            // In a long absence, cover every missed slot in the last month, bounded by history size.
            var at = first;
            if (!plan.Recurrence.IsOnce && at < now.AddDays(-31))
            {
                Diagnostic($"extended gap from={Local(at):O} {details}");
                at = ScheduleCalculator.NextOccurrence(plan, now.AddDays(-31), Zone) ?? first;
            }
            while (at <= now)
            {
                // A delayed callback can still be useful if the PC was running. If it was
                // asleep past the deadline, consume the missed slot without starting a helper.
                var resumedLate = plan.Action == PowerAction.Wake && now - at > SleepInterval.ResumeGrace &&
                    lastSleep?.Invoke() is { } interval && interval.Resumed <= now && interval.Missed(at);
                if (!resumedLate && now - at <= ScheduledRunner.LateLimit)
                {
                    // Let Windows dispatch first. Only a verified, enabled wake can be retried.
                    var probeAt = at + DispatchGrace;
                    if (retryWake is not null && plan.Action == PowerAction.Wake && now >= probeAt &&
                        os.State == RegistrationState.Ready && os.Trigger is { } issued && issued.Matches(plan) &&
                        issued.Due <= at && OccursAt(plan, at) && state?.WakeRetry != at.ToUnixTimeSeconds() &&
                        CanDispatch(plan, at))
                    {
                        // Persist before starting the helper. A delayed original and a retry still
                        // compete for the same lease/checkpoint in ScheduledRunner.
                        checkpoints.Save(plan, DateTimeOffset.FromUnixTimeSeconds(state?.LastDue ?? 0), null,
                            Local(at), at.ToUnixTimeSeconds());
                        Diagnostic($"wake retry due={Local(at):O} {details}");
                        retryWake(plan, at);
                    }
                    report.Review(now < probeAt ? probeAt : at + ScheduledRunner.LateLimit + TimeSpan.FromSeconds(1));
                    return;
                }

                if (!Consumed(plan, at))
                {
                    RecordMiss(plan, at, now, resumedLate);
                    report.Missed++;
                    if (plan.Action == PowerAction.Wake)
                    {
                        report.MissedWakes++;
                        if (report.LastMissedWake is null || report.LastMissedWake < at) report.LastMissedWake = at;
                    }
                    Diagnostic($"missed due={Local(at):O} detected={Local(now):O} lateSeconds={(long)(now - at).TotalSeconds} {details}");
                    if (plan.Recurrence.IsOnce) return;
                }
                if (ScheduleCalculator.NextOccurrence(plan, at, Zone) is not { } next || next <= at) break;
                at = next;
                state = checkpoints.Read(plan);
            }
        }

        var pending = state?.PostponedTo is { } postponed && postponed > now;
        var after = state?.LastDue is { } last && last > now.ToUnixTimeSeconds()
            ? DateTimeOffset.FromUnixTimeSeconds(last) : now;
        var due = pending ? state!.PostponedTo : ScheduleCalculator.NextOccurrence(plan, after, Zone);
        if (due is not { } future) return;
        report.Review(future + DispatchGrace);
        if (!os.Covers(plan, future))
        {
            // Do not replace a trigger on the edge of firing. Re-read a registration after
            // repair, since successful task creation alone proves nothing about the next run.
            if (future - Now <= ScheduledRunner.EarlyLimit && os.State != RegistrationState.Missing)
            {
                report.Review(now.AddSeconds(30));
                NoteWake(plan, future, RegistrationState.Incorrect, report);
                return;
            }
            if (pending) RegisterRetry(plan, future);
            else backend.Register(plan, future);
            var check = inspector.Inspect(plan);
            if (!check.Covers(plan, future))
            {
                report.Failed++;
                report.Review(now.AddMinutes(1));
                NoteWake(plan, future, RegistrationState.Incorrect, report);
                Diagnostic($"verification failed expected={future:O} readback={check.State} actual={check.Next:O} {details}");
                return;
            }
            report.Repaired++;
            Diagnostic($"repaired expected={future:O} {details}");
        }
        if (!pending && state is null) RememberExpected(plan, future);
        NoteWake(plan, future, RegistrationState.Ready, report);
    }

    static void NoteWake(Schedule plan, DateTimeOffset? due, RegistrationState state, RecoveryReport report)
    {
        if (plan.Action != PowerAction.Wake || due is not { } at ||
            report.NextWake is { } current && current.Due <= at) return;
        report.NextWake = new WakeSlot(plan.Id, at);
        report.WakeState = state;
    }

    void RecordMiss(Schedule plan, DateTimeOffset at, DateTimeOffset detected, bool resumedLate = false)
    {
        // If a prior process ended between writing history and checkpointing, don't append twice.
        using (StoreLease.Enter(history))
        {
            if (!history.Load().Any(r => r.ScheduleId == plan.Id && r.ScheduledFor == at))
                Record(new RunRecord
                {
                    ScheduleId = plan.Id, Name = plan.Name, UseActionName = plan.UseActionName,
                    Action = plan.Action, ScheduledFor = at, RanAt = detected,
                    Outcome = RunOutcome.SkippedLate, Detail = resumedLate ? nameof(WakeCheck.ResumedLate) : "MissedTrigger"
                });
        }
        if (plan.Recurrence.IsOnce) Replace(plan with { Enabled = false });
        Checkpoint(plan, at);
    }
}
