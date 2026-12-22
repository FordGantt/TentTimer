namespace TentTimer.Core;

public sealed partial class ScheduleService(IScheduleStore store, IHistoryStore history, IScheduleBackend backend, TimeProvider time, ILog log)
{
    /// <summary>Oldest records are dropped beyond this, so the history file stays small.</summary>
    public const int HistoryLimit = 500;
    readonly ScheduleCheckpoints checkpoints = new(store);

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
        var handle = new Mutex(false, $"TentTimer-Power-{storeKey}-{id:N}-{occurrence.ToUnixTimeSeconds():X}",
            new NamedWaitHandleOptions { CurrentUserOnly = false, CurrentSessionOnly = false }, out var first);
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
        if (scheduledFor is not { } due) return plan is null; // legacy --run <id>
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

        // Before stamps (and on launchd), a delayed check and an obsolete trigger share the
        // same syntax. Accept only a recorded chain of postponements from this calendar.
        // launchd fires at the start of the minute even when a postponement includes seconds.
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
        return SaveCurrent(schedule);
    }

    IReadOnlyList<string> SaveCurrent(Schedule schedule)
    {
        var errors = Validate(schedule);
        if (errors.Count > 0) return errors;

        // Arm first: if the OS refuses (e.g. the user cancels the admin prompt on macOS) nothing is saved.
        var previous = Find(schedule.Id);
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
            ArmCurrent(changed);
            SaveOrRestore(id, schedule, () => Replace(changed));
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

    internal void Postpone(Schedule schedule, DateTimeOffset until, DateTimeOffset scheduledFor)
    {
        using var edit = Edit(schedule.Id);
        if (!CanDispatch(schedule, scheduledFor)) return;
        RegisterRetry(schedule, until);
        checkpoints.Save(schedule, scheduledFor, until);
        log.Write($"Postponing '{schedule.Name}' ({schedule.Action}) until {TimeZoneInfo.ConvertTime(until, Zone):yyyy-MM-dd HH:mm zzz}");
    }

    void ArmCurrent(Schedule schedule)
    {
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

/// <summary>Runs a schedule when the OS scheduler starts the app with <c>--run &lt;id&gt; [--at &lt;unix seconds&gt; [--plan &lt;stamp&gt;]]</c>.</summary>
public sealed class ScheduledRunner(
    ScheduleService schedules, IPowerController power, IWakeVerifier wakeVerifier, Func<bool> dryRun, ILog log,
    IIdleTimeProvider idleTime, IActivityPrompt activityPrompt, bool pauseForActiveUse, TimeSpan idleThreshold,
    IScheduleEffects? effects = null, int reminderSeconds = 0, Func<bool>? realPowerStillEnabled = null)
{
    /// <summary>
    /// launchd may deliver missed jobs on resume. Windows can also dispatch a wake
    /// trigger after manual recovery from S4, even with StartWhenAvailable off.
    /// Enforce the time budget here for power actions and in AutomationEngine for presets.
    /// </summary>
    public static readonly TimeSpan LateLimit = TimeSpan.FromMinutes(5);
    public static readonly TimeSpan EarlyLimit = TimeSpan.FromSeconds(2);

    // Includes dialog startup, dispatcher tick latency and the final settings recheck.
    static readonly TimeSpan PromptOverhead = TimeSpan.FromSeconds(5);

    /// <summary>Used when the user is active but the prompt gets no answer in time: never silently go ahead.</summary>
    public static readonly TimeSpan DefaultPostpone = TimeSpan.FromMinutes(10);

    public bool Run(Guid id, DateTimeOffset? scheduledFor = null, string? plan = null) =>
        Run(new ScheduleTrigger(id, scheduledFor, plan));

    public bool Run(ScheduleTrigger trigger)
    {
        var (id, scheduledFor, plan) = trigger;
        var schedule = schedules.Find(id);
        if (schedule is not { Enabled: true })
        {
            log.Write($"Run {id}: no enabled schedule with that id");
            return false;
        }
        // Only legacy --run lacks a timestamp. Deduplicate those by their launch minute,
        // keeping the original null in history and in the verifier's wake evidence.
        var started = schedules.Now;
        if (trigger.Weekly)
        {
            if (schedules.ResolveWeekly(schedule, trigger) is not { } slot)
            {
                log.Write($"Run {id}: ignoring invalid, early or superseded calendar");
                return true;
            }
            scheduledFor = slot;
            plan = ScheduleTrigger.Stamp(schedule, slot);
        }
        var occurrence = scheduledFor ?? DateTimeOffset.FromUnixTimeSeconds(started.ToUnixTimeSeconds() / 60 * 60);
        if (!schedules.MatchesTrigger(schedule, scheduledFor, plan, dryRun()) || schedules.Consumed(schedule, occurrence))
        {
            log.Write($"Run {id}: ignoring early, repeated or obsolete trigger");
            return true;
        }

        // The edit/checkpoint lock below protects dispatch, but it is too late to deduplicate UI.
        using var claim = schedule.Action == PowerAction.Wake ? null : schedules.TryClaimPowerRun(id, occurrence);
        if (schedule.Action != PowerAction.Wake && claim is null)
        {
            log.Write($"Run {id}: occurrence already in progress");
            return true;
        }

        var record = new RunRecord
        {
            ScheduleId = schedule.Id,
            Name = schedule.Name,
            UseActionName = schedule.UseActionName,
            Action = schedule.Action,
            ScheduledFor = scheduledFor,
            RanAt = started,
        };

        // Older launchd/unstamped wake commands retain their original display-only behaviour.
        bool DeadlinePassed() => (schedule.Action != PowerAction.Wake || plan is not null) &&
            scheduledFor is { } due && schedules.Now - due > LateLimit;
        var isLate = DeadlinePassed();

        PostponeDecision? decision = null;
        TimeSpan allowedWait = TimeSpan.Zero;
        if (!isLate && schedule.Action != PowerAction.Wake)
        {
            var active = pauseForActiveUse && idleTime.IdleTime < idleThreshold;
            if (PowerReminder.For(schedule.Action, active, reminderSeconds) is { } reminder)
            {
                // An overlapping process could have finished between our first read and the claim.
                // Recheck before showing anything. Keep the schedule editable during the prompt.
                if (!schedules.CanDispatch(schedule, occurrence)) return true;
                // Do not count the user's configured countdown as a missed trigger.
                allowedWait = reminder.Duration;
                decision = activityPrompt.Ask(schedule, scheduledFor ?? started, reminder);
            }
        }

        using (schedules.Edit(id))
        {
            // A second --run can pass the initial check concurrently. Only one may consume the occurrence.
            if (!schedules.CanDispatch(schedule, occurrence))
            {
                log.Write($"Run {id}: schedule changed or already handled");
                return true;
            }

            if (trigger.Weekly) schedules.RecordPriorGaps(schedule, occurrence);
            // The system may have slept while a prompt was open or a file lease was busy.
            isLate |= DeadlinePassed() &&
                (decision is null || schedules.Now - started > allowedWait + PromptOverhead);
            if (!isLate && decision?.Choice == PostponeChoice.Postpone)
            {
                var by = decision.PostponeBy ?? DefaultPostpone;
                schedules.Postpone(schedule, schedules.Now + by, occurrence);
                schedules.Record(record with { Outcome = RunOutcome.Postponed, Detail = $"Postponed {FormatDuration(by)}" });
                return true;
            }

            // Arm before acting: shutdown may end this process. Commit the occurrence before
            // releasing this task, even for wake checks that only write their final result later.
            if (!trigger.Weekly) SafeAdvance(schedule, scheduledFor);
            schedules.Checkpoint(schedule, occurrence);
            if (decision?.Choice == PostponeChoice.CancelledForToday)
            {
                log.Write($"Cancelling '{schedule.Name}' ({schedule.Action}) for today");
                schedules.Record(record with { Outcome = RunOutcome.CancelledForToday });
                return true;
            }
            if (isLate)
            {
                var detected = schedules.Now;
                log.Write($"Skipping {id:N} ({schedule.Action}): due={schedules.Local(occurrence):O} " +
                    $"detected={schedules.Local(detected):O} lateSeconds={(long)(detected - occurrence).TotalSeconds}");
                schedules.Record(record with { Outcome = RunOutcome.SkippedLate });
                return true;
            }

            log.Write($"Running '{schedule.Name}' ({schedule.Action})");
            record = record with { Outcome = dryRun() ? RunOutcome.DryRun : RunOutcome.Done };
            if (schedule.Action != PowerAction.Wake) schedules.Record(record);
        }
        Action<bool>? onRequest = null;
        if (effects is not null && schedule.Action is PowerAction.Shutdown or PowerAction.Restart)
        {
            try { onRequest = effects.BeforePower(schedule, record); }
            catch (Exception error) { log.Write($"Application audit unavailable ({error.GetType().Name})"); }
        }

        void CompleteRequest(bool accepted)
        {
            try { onRequest?.Invoke(accepted); }
            catch (Exception error) { log.Write($"Application audit result unavailable ({error.GetType().Name})"); }
        }

        try
        {
            switch (schedule.Action)
            {
                case PowerAction.Shutdown:
                case PowerAction.Restart:
                    bool Timely() => schedules.Now >= occurrence - EarlyLimit &&
                        schedules.Now - occurrence <= LateLimit + allowedWait;
                    // Reading the event log or waiting on a concurrent edit may take time.
                    bool MayRetry() => !dryRun() && Timely() &&
                        schedules.CanRetryLockedAction(schedule, record, wakeVerifier) &&
                        realPowerStillEnabled?.Invoke() == true && Timely();
                    bool approved = schedule.AllowsLockedRetry && plan is not null && record.Outcome == RunOutcome.Done;
                    if (schedule.Action == PowerAction.Restart)
                    {
                        if (approved) power.Restart(MayRetry);
                        else power.Restart();
                    }
                    else if (approved) power.Shutdown(MayRetry);
                    else power.Shutdown();
                    break;
                case PowerAction.Sleep: power.Sleep(); break;
                case PowerAction.Wake:
                    var check = CheckWake(schedule, record);
                    log.Write($"Wake check for '{schedule.Name}': {check}");
                    if (check == WakeCheck.ResumedLate && record.Outcome != RunOutcome.DryRun)
                    {
                        log.Write($"Wake missed: id={schedule.Id:N} due={schedules.Local(occurrence):O} " +
                            $"detected={schedules.Local(schedules.Now):O} evidence=asleep-at-due,resumed-late");
                        schedules.Record(record with { Outcome = RunOutcome.SkippedLate, Detail = nameof(WakeCheck.ResumedLate) });
                        return true;
                    }
                    power.TurnDisplayOn();
                    if (check == WakeCheck.Unknown && record.Outcome == RunOutcome.Done)
                        record = record with { Outcome = RunOutcome.WakeUnconfirmed };
                    schedules.Record(record with { Detail = Describe(check) });
                    if (schedule.WakePresetId is not null && effects is not null)
                    {
                        try { effects.AfterWake(schedule, record, check); }
                        catch (Exception error)
                        {
                            // A preset failure must not retroactively mark the wake mechanism as failed.
                            log.Write($"Automation failed for {id} ({error.GetType().Name})");
                        }
                    }
                    break;
            }
        }
        catch (Exception e)
        {
            CompleteRequest(false);
            schedules.Record(record with { Outcome = RunOutcome.Failed, Detail = e.Message },
                replaceOnly: schedule.Action != PowerAction.Wake);
            throw;
        }
        CompleteRequest(true);
        return true;
    }

    WakeCheck CheckWake(Schedule schedule, RunRecord record)
    {
        WakeCheck Read() => wakeVerifier.Check(schedule.Id, record.ScheduledFor);
        var initial = Read();
        if (initial is WakeCheck.WokeOnSchedule or WakeCheck.ResumedLate || effects is null || schedule.WakePresetId is null ||
            record.Outcome == RunOutcome.DryRun || record.ScheduledFor is null) return initial;

        try { return effects.ConfirmWake(schedule, record, initial, Read); }
        catch (Exception error)
        {
            // A broken optional preset must not replace the real wake observation with a failed power action.
            log.Write($"Wake confirmation unavailable ({error.GetType().Name})");
            return initial;
        }
    }

    void SafeAdvance(Schedule schedule, DateTimeOffset? scheduledFor)
    {
        try
        {
            schedules.Advance(schedule, scheduledFor);
        }
        catch (Exception e) when (!schedule.Recurrence.IsOnce)
        {
            log.Write($"Re-arming '{schedule.Name}' failed, running it anyway: {e.Message}");
        }
    }

    public const string OnTimeWakeDetail = "Woke the computer on schedule";
    public const string AlreadyAwakeDetail = "The computer was already awake";

    static string Describe(WakeCheck check) => check switch
    {
        WakeCheck.WokeOnSchedule => OnTimeWakeDetail,
        WakeCheck.AlreadyAwake => AlreadyAwakeDetail,
        WakeCheck.OtherWakeSource => "Something else woke the computer",
        _ => "Could not confirm what woke the computer",
    };

    static string FormatDuration(TimeSpan span) => span.TotalHours >= 1 ? $"{span.TotalHours:0.#}h" : $"{(int)span.TotalMinutes}m";
}
