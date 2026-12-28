namespace TentTimer.Core;

public sealed partial class ScheduleService(IScheduleStore store, IHistoryStore history, IScheduleBackend backend, TimeProvider time, ILog log)
{
    /// <summary>Oldest records are dropped beyond this, so the history file stays small.</summary>
    public const int HistoryLimit = 500;
    readonly ScheduleCheckpoints checkpoints = new(store);
    internal IAuthorizedScheduleBackend? Authority => backend as IAuthorizedScheduleBackend;
    readonly HashSet<Guid> review = [];
    public bool RequiresReview => review.Count != 0;

    // Acquire the task first, then only the file being changed. Never wait for the OS
    // backend, an activity dialog or a power action with a list transaction open.
    internal IDisposable Edit(Guid id) => StoreLease.Enter(store, id);

    // Opening a named handle elects one presenter even across two --run processes or
    // nested dispatcher frames. No ownership wait, no persistent claim after a crash.
    // This is separate from Edit so pausing, deleting and editing always remain possible.
    internal IDisposable? TryClaimPowerRun(Guid id, DateTimeOffset occurrence)
    {
        var storeKey = store is JsonScheduleStore disk
            ? StoreLease.Key(disk.FileName)
            : $"{Environment.ProcessId}-{System.Runtime.CompilerServices.RuntimeHelpers.GetHashCode(store)}";
        var handle = UserMutex.Create($"TentTimer-Power-{storeKey}-{id:N}-{occurrence.ToUnixTimeSeconds():X}", out var first);
        if (first) return handle;
        handle.Dispose();
        return null;
    }

    bool Current(Schedule expected) =>
        Find(expected.Id) is { } current && current with { Recurrence = expected.Recurrence } == expected &&
        current.Recurrence.Date == expected.Recurrence.Date &&
        current.Recurrence.Days.SequenceEqual(expected.Recurrence.Days);

    internal bool Consumed(Schedule schedule, DateTimeOffset due) =>
        checkpoints.Read(schedule)?.LastDue >= due.ToUnixTimeSeconds();

    internal bool CanDispatch(Schedule schedule, DateTimeOffset due) =>
        Current(schedule) && !Consumed(schedule, due) && !Superseded(schedule, due);

    bool Superseded(Schedule schedule, DateTimeOffset due) =>
        backend is IScheduleInspector && ExpectedSlot(schedule, checkpoints.Read(schedule)) is { } next &&
        due.ToUnixTimeSeconds() < next.ToUnixTimeSeconds();

    internal DateTimeOffset Local(DateTimeOffset instant) => TimeZoneInfo.ConvertTime(instant, Zone);

    internal void Checkpoint(Schedule schedule, DateTimeOffset due)
    {
        // A completed one-off is already disabled on disk.
        if (schedule.Recurrence.IsOnce) checkpoints.Remove(schedule.Id);
        else checkpoints.Save(schedule, due, null, ScheduleCalculator.NextOccurrence(schedule, due, Zone));
    }

    public DateTimeOffset Now => time.GetUtcNow();
    TimeZoneInfo Zone => time.LocalTimeZone;

    public IReadOnlyList<Schedule> All() => store.Load();

    public IReadOnlyList<RunRecord> History() => history.Load();

    public Schedule? Find(Guid id) => store.Load().FirstOrDefault(s => s.Id == id);

    public DateTimeOffset? NextRun(Schedule schedule) => ScheduleCalculator.NextOccurrence(schedule, Now, Zone);

    // Arguments are expressed in whole Unix seconds, independent of the displayed time zone.
    bool OccursAt(Schedule schedule, DateTimeOffset due) =>
        ScheduleCalculator.NextOccurrence(schedule, due.AddSeconds(-1), Zone)?.ToUnixTimeSeconds() == due.ToUnixTimeSeconds();

    internal bool MatchesWakeOccurrence(Schedule schedule, DateTimeOffset? scheduledFor) =>
        schedule.Action != PowerAction.Wake || scheduledFor is not { } due || OccursAt(schedule, due);

    internal bool MatchesTrigger(Schedule schedule, DateTimeOffset? scheduledFor, string? plan, bool simulation)
    {
        if (scheduledFor is not { } due) return plan is null; // in-process callers only
        if (plan is not null && !string.Equals(plan, ScheduleTrigger.Stamp(schedule, due), StringComparison.OrdinalIgnoreCase))
            return false;
        if (plan is not null && Superseded(schedule, due)) return false;

        var early = due - Now;
        if (schedule.Action == PowerAction.Wake)
        {
            // Never consume a future wake just because Task Scheduler's "Run" was pressed.
            return early <= ScheduledRunner.EarlyLimit &&
                   (plan is null && simulation && !schedule.Recurrence.IsOnce || MatchesWakeOccurrence(schedule, due));
        }

        // Windows also stamps the specific instant chosen in an activity prompt. That instant
        // need not be on the original calendar. Retain time-injected legacy dry-run scenarios.
        if (plan is not null || simulation || OccursAt(schedule, due)) return early <= ScheduledRunner.EarlyLimit;

        // Only the in-process compatibility API can omit the stamp. It must still
        // follow a recorded chain of postponements from this calendar.
        if (early >= TimeSpan.FromMinutes(1)) return false;
        if (checkpoints.Read(schedule)?.PostponedTo?.ToUnixTimeSeconds() == due.ToUnixTimeSeconds()) return true;
        foreach (var prior in history.Load().Where(r => r.ScheduleId == schedule.Id).OrderByDescending(r => r.RanAt))
        {
            if (prior.Outcome != RunOutcome.Postponed || prior.Action != schedule.Action ||
                due <= prior.RanAt || due - prior.RanAt > TimeSpan.FromHours(1) + ScheduledRunner.LateLimit) return false;
            if (prior.ScheduledFor is not { } original || OccursAt(schedule, original)) return true;
            due = original;
        }
        return false;
    }

    public bool HasPendingWake => SleepPolicy.HasPendingWake(store.Load(), Now, Zone);

    public IReadOnlyList<ScheduleEntry> Overview()
    {
        // Only the list follows a pending retry. An editor preview always uses the draft calendar.
        DateTimeOffset? Retry(Schedule schedule)
        {
            if (schedule.Action == PowerAction.Wake) return null;
            try { return checkpoints.Read(schedule)?.PostponedTo; }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or System.Text.Json.JsonException)
            {
                // A damaged checkpoint must not prevent opening the list to edit or remove a schedule.
                return null;
            }
        }
        return ScheduleOverview.Build(store.Load(), history.Load(), Now, Zone, Retry);
    }

    public IReadOnlyList<string> Validate(Schedule schedule) => ScheduleValidator.Validate(schedule, Now, Zone);

    /// <summary>Adds or replaces a schedule and arms its next run. Returns validation errors; nothing is saved if there are any.</summary>
    public IReadOnlyList<string> Save(Schedule schedule)
    {
        using var edit = Edit(schedule.Id);
        return SaveCurrent(schedule, approvedEdit: true);
    }

    IReadOnlyList<string> SaveCurrent(Schedule schedule, bool approvedEdit = false)
    {
        var errors = Validate(schedule);
        if (errors.Count > 0) return errors;

        var previous = Find(schedule.Id);
        if (Authority is { } authority)
        {
            authority.Save(schedule, previous, NextRun(schedule), approvedEdit, () => Replace(schedule));
            review.Remove(schedule.Id);
            if (approvedEdit) checkpoints.Remove(schedule.Id);
            Changed?.Invoke();
            return [];
        }

        // Arm first: if the OS refuses (e.g. the user cancels the admin prompt on macOS) nothing is saved.
        var keep = schedule.Enabled && previous is { Enabled: true } && checkpoints.Read(schedule) is not null;
        DateTimeOffset? first = null;
        if (keep) ArmCurrent(schedule);
        else first = Arm(schedule);
        SaveOrRestore(schedule.Id, previous, () => Replace(schedule));
        if (!keep)
        {
            checkpoints.Remove(schedule.Id);
            // Registration can finish after the requested minute. Keep the exact instant
            // handed to Windows, even if a fresh NextRun would already be tomorrow.
            if (backend is IScheduleInspector && first is { } registered)
                RememberExpected(schedule, registered);
        }
        Changed?.Invoke();
        return [];
    }

    public IReadOnlyList<string> SetEnabled(Guid id, bool enabled)
    {
        using var edit = Edit(id);
        if (Find(id) is not { } schedule) return [UiText.Get("MissingSchedule")];
        var changed = schedule with { Enabled = enabled };
        // The original date has passed, but the outstanding one-off is still actionable.
        // Pause unregisters it, keeping the retry so a timely resume can re-arm it.
        if (schedule.Recurrence.IsOnce && checkpoints.Read(schedule)?.PostponedTo is { } retry &&
            (retry > Now || !enabled && retry >= Now - ScheduledRunner.LateLimit))
        {
            if (Authority is { } authority)
                authority.Save(changed, schedule, null, approvedEdit: false, () => Replace(changed));
            else
            {
                ArmCurrent(changed);
                SaveOrRestore(id, schedule, () => Replace(changed));
            }
            Changed?.Invoke();
            return [];
        }
        return SaveCurrent(changed);
    }

    // Registration precedes persistence so a rejected registration cannot change the plan.
    // If the file swap then fails, reconcile that one registration while its edit lock is held.
    void SaveOrRestore(Guid id, Schedule? previous, Action save)
    {
        try { save(); }
        catch (Exception failure)
        {
            try
            {
                if (previous is null) backend.Unregister(id);
                else ArmCurrent(previous);
            }
            catch (Exception restore) { throw new AggregateException(failure, restore); }
            throw;
        }
    }

    public void Remove(Guid id)
    {
        using var edit = Edit(id);
        var previous = Find(id);
        backend.Unregister(id);
        SaveOrRestore(id, previous, () =>
        {
            using var write = StoreLease.Enter(store);
            store.Save(store.Load().Where(s => s.Id != id).ToList());
        });
        checkpoints.Remove(id);
        review.Remove(id);
        log.Write($"Removed schedule {id}");
        Changed?.Invoke();
    }

    /// <summary>Deletes a past entry. A finished one-off schedule goes with its last record, since nothing else shows it.</summary>
    public void RemovePast(ScheduleEntry entry)
    {
        if (entry.Kind != EntryKind.Past || (entry.Run?.ScheduleId ?? entry.Schedule?.Id) is not { } id) return;
        using var edit = Edit(id);
        if (entry.Run is { } run)
        {
            using var write = StoreLease.Enter(history);
            var records = history.Load();
            if (!records.Any(r => r.Id == run.Id && r.ScheduleId == id)) return;
            history.Save(records.Where(r => r.Id != run.Id).ToList());
        }
        else if (entry.Schedule is { } snapshot && !Current(snapshot)) return;
        RemoveFinished(id);
    }

    void RemoveFinished(Guid id)
    {
        if (Find(id) is not { } current || !IsFinishedOnce(current) ||
            checkpoints.Read(current)?.PostponedTo >= (current.Enabled ? Now - ScheduledRunner.LateLimit : Now) ||
            history.Load().Any(r => r.ScheduleId == id)) return;
        Remove(id);
    }

    public void ClearPast()
    {
        var finished = store.Load().Where(IsFinishedOnce).ToList();
        using (StoreLease.Enter(history)) history.Save([]);
        foreach (var snapshot in finished)
        {
            using var edit = Edit(snapshot.Id);
            if (Current(snapshot)) RemoveFinished(snapshot.Id);
        }
    }

    /// <summary>Adds or replaces a run record without losing concurrent writes from another scheduler process.</summary>
    public void Record(RunRecord record) => Record(record, replaceOnly: false);

    internal void Record(RunRecord record, bool replaceOnly)
    {
        using var edit = Edit(record.ScheduleId);
        using var write = StoreLease.Enter(history);
        var saved = history.Load();
        if (replaceOnly && !saved.Any(r => r.Id == record.Id)) return;
        var records = saved.Where(r => r.Id != record.Id).Append(record).OrderBy(r => r.RanAt).ToList();
        history.Save(records.Skip(Math.Max(0, records.Count - HistoryLimit)).ToList());
    }

    /// <summary>Re-registers every schedule, e.g. at app start, so the OS scheduler matches the saved list.</summary>
    public void ArmAll()
    {
        foreach (var schedule in store.Load())
        {
            try
            {
                using var edit = Edit(schedule.Id);
                if (Find(schedule.Id) is { } current) ArmCurrent(current);
            }
            catch (Exception e)
            {
                if (Authority is not null && schedule.Enabled) review.Add(schedule.Id);
                // One schedule the OS refuses must not stop the others from being armed.
                log.Write($"Arming '{schedule.Name}' failed: {e.Message}");
            }
        }
    }

    public void UnregisterAll()
    {
        foreach (var schedule in store.Load())
        {
            using var edit = Edit(schedule.Id);
            backend.Unregister(schedule.Id);
        }
    }

    /// <summary>After a run: one-off schedules are disabled, recurring ones are armed for their next occurrence.</summary>
    internal void Advance(Schedule schedule, DateTimeOffset? scheduledFor)
    {
        if (schedule.Recurrence.IsOnce)
        {
            // The one-time trigger cannot fire again, so the task is left alone while it is still running.
            Replace(schedule with { Enabled = false });
            return;
        }
        // If the scheduler launched slightly early, do not re-arm the same occurrence.
        var now = Now;
        Arm(schedule, scheduledFor is { } due && due > now ? due : now);
    }

    bool IsFinishedOnce(Schedule schedule) =>
        schedule.Recurrence.IsOnce && ScheduleCalculator.NextOccurrence(schedule with { Enabled = true }, Now, Zone) is null;

    void Replace(Schedule schedule)
    {
        using var write = StoreLease.Enter(store);
        store.Save(store.Load().Where(s => s.Id != schedule.Id).Append(schedule).ToList());
    }

    /// <summary>
    /// Schedule one retry without disturbing the normal recurrence. Re-evaluate the reminder at the new time.
    /// </summary>
    public void Postpone(Schedule schedule, DateTimeOffset until) => Postpone(schedule, until, Now);

    // Each Windows callback runs in a new process. Only the exact pending retry inherits the count.
    internal int AutomaticPostponements(Schedule schedule, DateTimeOffset due)
    {
        var state = checkpoints.Read(schedule);
        return state?.PostponedTo?.ToUnixTimeSeconds() == due.ToUnixTimeSeconds()
            ? Math.Clamp(state.AutomaticPostponements, 0, ScheduledRunner.MaxAutomaticPostponements)
            : 0;
    }

    internal DateTimeOffset? Postpone(Schedule schedule, DateTimeOffset until, DateTimeOffset scheduledFor,
        int automaticPostponements = 0)
    {
        using var edit = Edit(schedule.Id);
        if (!CanDispatch(schedule, scheduledFor)) return null;
        // launchd has minute resolution. Never schedule before the promised postponement.
        if (Authority is not null)
            until = DateTimeOffset.FromUnixTimeSeconds((until.ToUnixTimeSeconds() + 59) / 60 * 60);
        RegisterRetry(schedule, until);
        checkpoints.Save(schedule, scheduledFor, until, automaticPostponements: automaticPostponements);
        return until;
    }

    void ArmCurrent(Schedule schedule)
    {
        if (Authority is { } authority)
        {
            authority.Restore(schedule);
            review.Remove(schedule.Id);
            return;
        }
        var state = schedule.Enabled ? checkpoints.Read(schedule) : null;
        if (state?.PostponedTo is { } retry && retry >= Now - ScheduledRunner.LateLimit)
        {
            // Leave a due or just-started trigger alone. Rearming a future retry preserves the user's choice.
            if (retry > Now) RegisterRetry(schedule, retry);
            return;
        }
        // A slightly early invocation has already consumed this occurrence.
        var now = Now;
        Arm(schedule, state?.LastDue is { } last && last > now.ToUnixTimeSeconds()
            ? DateTimeOffset.FromUnixTimeSeconds(last) : now);
    }

    void RegisterRetry(Schedule schedule, DateTimeOffset retry) =>
        backend.RegisterRetry(schedule, retry, ScheduleCalculator.NextOccurrence(schedule, retry, Zone));

    DateTimeOffset? Arm(Schedule schedule, DateTimeOffset? after = null)
    {
        if (ScheduleCalculator.NextOccurrence(schedule, after ?? Now, Zone) is { } next)
        {
            backend.Register(schedule, next);
            log.Write($"Armed '{schedule.Name}' ({schedule.Action}) for {next:yyyy-MM-dd HH:mm zzz}");
            return next;
        }
        else
        {
            backend.Unregister(schedule.Id);
            return null;
        }
    }
}
