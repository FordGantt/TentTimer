namespace TentTimer.Core;

public sealed partial class ScheduleService
{
    // A pair must be consecutive in the power calendar (including across midnight).
    // A prior week or the same time of day on a different day is not a pair.
    static bool Follows(DateTimeOffset wake, DateTimeOffset target) =>
        wake < target && target - wake < TimeSpan.FromDays(1);

    /// <summary>Evaluate the draft before arming it, not the order of rows, filters or button clicks.</summary>
    public bool FollowsWake(Schedule draft)
    {
        if (draft.Action is not (PowerAction.Shutdown or PowerAction.Restart)) return false;
        var now = Now;
        var target = draft with { Enabled = true };
        var others = All().Where(s => s.Enabled && s.Id != target.Id).ToArray();
        var weekly = others.Where(s => !s.Recurrence.IsOnce).ToArray();

        // A weekly pattern repeats. A one-off can interrupt an individual occurrence,
        // but must not suppress the warning for the rest of a repeating pair.
        foreach (var source in others.Where(s => s.Action == PowerAction.Wake))
        {
            if (target.Recurrence.IsOnce)
            {
                if (Next(target, now) is not { } due) return false;
                if (Next(source, due.AddDays(-1)) is { } at && Consecutive(source, at, due, others)) return true;
                continue;
            }
            if (source.Recurrence.IsOnce)
            {
                if (Next(source, now.AddDays(-1)) is { } at && Next(target, at) is { } due &&
                    due > now && Consecutive(source, at, due, others)) return true;
                continue;
            }

            // One concrete occurrence per selected weekday, using the scheduler's own DST rules.
            foreach (var day in source.Recurrence.Days)
                if (Next(source with { Recurrence = Recurrence.Weekly(day) }, now) is { } at &&
                    Next(target, at) is { } due && Consecutive(source, at, due, weekly)) return true;
        }

        // A one-off wake disables itself before the user can add the following shutdown.
        return Next(target, now) is { } next && ConfirmedPredecessor(target, next);

        DateTimeOffset? Next(Schedule plan, DateTimeOffset after) =>
            ScheduleCalculator.NextOccurrence(plan, after, Zone);
    }

    bool Consecutive(Schedule wake, DateTimeOffset at, DateTimeOffset due, IReadOnlyList<Schedule> others, Guid? nextId = null) =>
        Follows(at, due) && !others.Any(s => s.Id != wake.Id && s.Id != nextId &&
            ScheduleCalculator.NextOccurrence(s, at.AddTicks(-1), Zone) is { } other && other <= due);

    bool ConfirmedPredecessor(Schedule target, DateTimeOffset due, Guid? currentRecord = null,
        Func<WakeSlot, WakeCheck>? verify = null)
    {
        // The stamped schedule is the permission. Missing or ambiguous run evidence can only veto it.
        // A missed slot is recorded on resume, potentially after today's successful wake.
        // Place it at its original time; a real intervening action still breaks the chain.
        var history = History().Where(r => r.Id != currentRecord &&
                !(r.ScheduleId == target.Id && r.Outcome == RunOutcome.Postponed))
            .OrderByDescending(r => r.Outcome == RunOutcome.SkippedLate ? r.ScheduledFor ?? r.RanAt : r.RanAt);
        var others = All().Where(s => s.Id != target.Id).ToArray();
        var next = due;
        var nextId = target.Id;
        foreach (var row in history)
        {
            if (row is not { Action: PowerAction.Wake, Outcome: RunOutcome.Done or RunOutcome.WakeUnconfirmed,
                ScheduledFor: { } at } ||
                !Follows(at, due) || at >= next) return false;

            // Advance disables a completed one-off before the action. Deleted plans cannot grant a retry.
            var source = others.FirstOrDefault(s => s.Id == row.ScheduleId);
            if (source is not { Action: PowerAction.Wake } || !source.Enabled && !source.Recurrence.IsOnce ||
                !OccursAt(source with { Enabled = true }, at) ||
                !Consecutive(source, at, next, others, nextId)) return false;

            var observed = verify?.Invoke(new(source.Id, at));
            if (row.Outcome == RunOutcome.WakeUnconfirmed)
            {
                // Windows can publish event 1 after the callback. Require actual source evidence.
                if (observed == WakeCheck.WokeOnSchedule) return true;
                if (observed != WakeCheck.AlreadyAwake) return false;
            }
            else if (row.Detail == ScheduledRunner.OnTimeWakeDetail)
                return observed is null or WakeCheck.WokeOnSchedule;
            // AlreadyAwake never suffices by itself. Check the preceding uninterrupted wake.
            else if (row.Detail != ScheduledRunner.AlreadyAwakeDetail ||
                     observed is not (null or WakeCheck.AlreadyAwake)) return false;
            next = at;
            nextId = source.Id;
        }
        return false;
    }

    internal bool CanRetryLockedAction(Schedule schedule, RunRecord record, IWakeVerifier verifier)
    {
        // History alone may explain the warning in the editor, but cannot authorize a live retry.
        if (verifier.CaptureLastResume() is not { } verify) return false;
        using var edit = Edit(schedule.Id);
        var expected = schedule.Recurrence.IsOnce ? schedule with { Enabled = false } : schedule;
        return schedule.AllowsLockedRetry && record.Action == schedule.Action && record.ScheduleId == schedule.Id &&
            record.ScheduledFor is { } due && Current(expected) && ConfirmedPredecessor(schedule, due, record.Id, verify);
    }
}
