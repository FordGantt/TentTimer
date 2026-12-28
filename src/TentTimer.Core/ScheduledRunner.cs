namespace TentTimer.Core;

/// <summary>Runs a schedule after checking the platform's trigger and occurrence evidence.</summary>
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
    public const int MaxAutomaticPostponements = 3;
    public const string AutomaticLimitDetail = "AutomaticPostponeLimit";
    public const string ActivityChangedDetail = "PowerActivityChanged";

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
        var authority = schedules.Authority;
        if (authority is null ? trigger.Authorization is not null : !authority.Verify(schedule, trigger, consume: false))
        {
            log.Write($"Run {id}: scheduler authorization not verified");
            return false;
        }
        // The in-process API can still omit time for callers other than the CLI.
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
        var powerAction = schedule.Action is PowerAction.Shutdown or PowerAction.Restart;
        var guard = powerAction && idleTime is ISessionActivity session
            ? new PowerActivityGuard(session, pauseForActiveUse, idleThreshold, schedule, occurrence, log)
            : null;
        var automatic = 0;
        TimeSpan allowedWait = TimeSpan.Zero;
        if (!isLate && schedule.Action != PowerAction.Wake)
        {
            if (powerAction) automatic = schedules.AutomaticPostponements(schedule, occurrence);
            bool active;
            if (guard is not null)
            {
                var sample = guard.Read("start");
                if (sample.Unavailable) decision = PostponeDecision.Defer(DecisionSource.SessionUnavailable);
                active = guard.IsActive(sample);
            }
            else active = pauseForActiveUse && idleTime.IdleTime < idleThreshold;

            if (decision is null && PowerReminder.For(schedule.Action, active, reminderSeconds) is { } reminder)
            {
                // An overlapping process could have finished between our first read and the claim.
                // Recheck before showing anything. Keep the schedule editable during the prompt.
                if (!schedules.CanDispatch(schedule, occurrence)) return true;
                // Do not count the user's configured countdown as a missed trigger.
                allowedWait = reminder.Duration;
                decision = activityPrompt.Ask(schedule, scheduledFor ?? started,
                    reminder with { AtAutomaticLimit = automatic >= MaxAutomaticPostponements });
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

            // Revalidate after the prompt and spend the OS grant before any effects.
            if (authority is not null && !authority.Verify(schedule, trigger, consume: true))
            {
                log.Write($"Run {id}: scheduler authorization expired");
                return false;
            }
            if (trigger.Weekly) schedules.RecordPriorGaps(schedule, occurrence);
            // The system may have slept while a prompt was open or a file lease was busy.
            isLate |= DeadlinePassed() &&
                (decision is null || schedules.Now - started > allowedWait + PromptOverhead);
            if (!isLate && decision is { Choice: PostponeChoice.Proceed } &&
                guard?.BlockReason(decision, "after-prompt") is { } blocked)
                decision = PostponeDecision.Defer(blocked);

            if (!isLate && decision?.Choice == PostponeChoice.Postpone)
            {
                var counted = powerAction && decision.Source != DecisionSource.User;
                if (!counted || automatic < MaxAutomaticPostponements)
                {
                    Postpone(schedule, occurrence, decision, counted ? automatic + 1 : 0, record);
                    return true;
                }

                PowerActivityGuard.Write(log, $"Power skip id={id:N} action={schedule.Action} due={occurrence:O} " +
                    $"reason=AutomaticLimit source={decision.Source} automatic={automatic}");
                decision = new(PostponeChoice.CancelledForToday, Source: DecisionSource.AutomaticLimit);
            }

            // Arm before acting: shutdown may end this process. Commit the occurrence before
            // releasing this task, even for wake checks that only write their final result later.
            if (!trigger.Weekly) SafeAdvance(schedule, scheduledFor);
            schedules.Checkpoint(schedule, occurrence);
            if (decision?.Choice == PostponeChoice.CancelledForToday)
            {
                log.Write($"Cancelling '{schedule.Name}' ({schedule.Action}) for today");
                schedules.Record(record with { Outcome = RunOutcome.CancelledForToday,
                    Detail = decision.Source == DecisionSource.AutomaticLimit ? AutomaticLimitDetail : null });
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
            if (authority is not null && !authority.CanPerform(schedule, trigger))
                throw new OperationCanceledException(UiText.Get("ScheduleReview"));
            switch (schedule.Action)
            {
                case PowerAction.Shutdown:
                case PowerAction.Restart:
                    // Application auditing can take time. This occurrence is already committed, so
                    // cancel it rather than re-arming it if the desktop changed during the audit.
                    if (guard?.BlockReason(decision, "dispatch") is { } change)
                    {
                        PowerActivityGuard.Write(log, $"Power skip id={id:N} action={schedule.Action} due={occurrence:O} reason={change}");
                        CompleteRequest(false);
                        schedules.Record(record with { Outcome = RunOutcome.CancelledForToday,
                            Detail = ActivityChangedDetail }, replaceOnly: true);
                        return true;
                    }
                    RequestPowerAction(schedule, record, occurrence, allowedWait, plan is not null);
                    break;
                case PowerAction.Sleep:
                    power.Sleep();
                    break;
                case PowerAction.Wake:
                    RunWake(schedule, record, occurrence);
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

    void Postpone(Schedule schedule, DateTimeOffset occurrence, PostponeDecision decision, int count, RunRecord record)
    {
        var by = decision.PostponeBy ?? DefaultPostpone;
        var context = $"id={schedule.Id:N} action={schedule.Action} due={occurrence:O} " +
            $"source={decision.Source} automatic={count}";
        try
        {
            if (schedules.Postpone(schedule, schedules.Now + by, occurrence, count) is not { } until) return;
            PowerActivityGuard.Write(log, $"Postpone {context} next={until:O}");
            schedules.Record(record with { Outcome = RunOutcome.Postponed, Detail = $"Postponed {FormatDuration(by)}" });
        }
        catch (Exception error)
        {
            PowerActivityGuard.Write(log, $"Postpone failed {context} error={error.GetType().Name} code=0x{error.HResult:X8}");
            throw;
        }
    }

    void RequestPowerAction(Schedule schedule, RunRecord record, DateTimeOffset occurrence,
        TimeSpan allowedWait, bool hasPlan)
    {
        bool Timely() => schedules.Now >= occurrence - EarlyLimit &&
            schedules.Now - occurrence <= LateLimit + allowedWait;
        // Reading the event log or waiting on a concurrent edit may take time.
        bool MayRetry() => !dryRun() && Timely() &&
            schedules.CanRetryLockedAction(schedule, record, wakeVerifier) &&
            realPowerStillEnabled?.Invoke() == true && Timely();
        bool approved = schedule.AllowsLockedRetry && hasPlan && record.Outcome == RunOutcome.Done;
        if (schedule.Action == PowerAction.Restart)
        {
            if (approved) power.Restart(MayRetry);
            else power.Restart();
        }
        else if (approved) power.Shutdown(MayRetry);
        else power.Shutdown();
    }

    void RunWake(Schedule schedule, RunRecord record, DateTimeOffset occurrence)
    {
        var check = CheckWake(schedule, record);
        log.Write($"Wake check for '{schedule.Name}': {check}");
        if (check == WakeCheck.ResumedLate && record.Outcome != RunOutcome.DryRun)
        {
            log.Write($"Wake missed: id={schedule.Id:N} due={schedules.Local(occurrence):O} " +
                $"detected={schedules.Local(schedules.Now):O} evidence=asleep-at-due,resumed-late");
            schedules.Record(record with { Outcome = RunOutcome.SkippedLate, Detail = nameof(WakeCheck.ResumedLate) });
            return;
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
                log.Write($"Automation failed for {schedule.Id} ({error.GetType().Name})");
            }
        }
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
        catch (Exception e) when (!schedule.Recurrence.IsOnce && schedules.Authority is null)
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
