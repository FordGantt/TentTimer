namespace TentTimer.Core;

public interface IAutomationDesktop
{
    DesktopState State { get; }
    Task ExecuteAsync(AutomationStep step, CancellationToken cancellation);
}

public sealed class StepException(string code, bool uncertain = false) : Exception(code)
{
    // The target may already have acted. Neither retry nor continue is safe in that case.
    public bool Uncertain { get; } = uncertain;
    public string Code { get; } = code;
}

public sealed record AutomationRequest(WakePreset Preset, AutomationOptions Options, RunMode Mode, bool DryRun,
    Guid? ScheduleId = null, DateTimeOffset? Due = null, WakeCheck? Wake = null)
{
    public bool IsScheduled => Mode == RunMode.Scheduled;
    public bool Simulation => DryRun || Mode == RunMode.Preview;

    public static bool IsDue(Schedule schedule, DateTimeOffset? due, DateTimeOffset now, TimeZoneInfo zone) =>
        schedule is { Enabled: true, Action: PowerAction.Wake, WakePresetId: not null } &&
        due is { } at && at <= now + ScheduledRunner.EarlyLimit && at >= now - ScheduledRunner.LateLimit &&
        ScheduleCalculator.NextOccurrence(schedule, at.AddSeconds(-1), zone) == at;
}

/// <summary>All desktop effects, even a single-step test, go through the same validation and cancellation path.</summary>
public sealed class AutomationEngine(IAutomationDesktop desktop, AutomationJournal journal, TimeProvider time)
{
    public static readonly TimeSpan Budget = TimeSpan.FromMinutes(30);

    public async Task<AutomationRun> RunAsync(AutomationRequest request, Func<bool> stillAllowed,
        IProgress<StepReport>? progress, CancellationToken stop, TimeSpan presentationDelay = default)
    {
        var options = request.Options.Normalize();
        var preset = request.Preset;
        var run = new AutomationRun(Guid.NewGuid(), preset.Id, request.ScheduleId, request.Due, time.GetUtcNow(),
            request.Mode, request.Simulation);
        var reports = new List<StepReport>();
        var number = 0;
        AutomationStep? step = null;
        var partial = false;

        void Report(string code)
        {
            var item = new StepReport(number, step?.Kind, code, time.GetUtcNow());
            reports.Add(item);
            progress?.Report(item);
        }

        AutomationRun Finish(RunStatus status, string? reason = null)
        {
            if (reason is not null) Report(reason);
            var done = run with { Status = status, Events = reports.ToArray(), Finished = time.GetUtcNow() };
            journal.Save(done);
            return done;
        }

        if (preset.RequiresReview && !request.Simulation) return Finish(RunStatus.Skipped, "PresetReview");

        // Read-only previews cannot compete with a timer for the desktop or its occurrence.
        var requiresLease = request.IsScheduled || !request.Simulation;
        var candidate = requiresLease ? journal.TryAcquire() : null;
        if (requiresLease && candidate is null && request.IsScheduled && !request.Simulation &&
            options.WakeEnabled && options.WakeAuthentication && request.Due is { } due)
        {
            // An overlapping, independently authorized wake may follow a short run. Never
            // take another process's lease or start a stale/mutated plan after waiting.
            Report("WakeAuth.Queue");
            var queued = time.GetTimestamp();
            while (candidate is null && time.GetElapsedTime(queued) < TimeSpan.FromMinutes(2) &&
                due >= time.GetUtcNow() - ScheduledRunner.LateLimit)
            {
                if (stop.IsCancellationRequested) return Finish(RunStatus.Cancelled, "UserStop");
                if (!stillAllowed()) return Finish(RunStatus.Cancelled, "Changed");
                try { await Task.Delay(TimeSpan.FromMilliseconds(500), time, stop).ConfigureAwait(false); }
                catch (OperationCanceledException) { return Finish(RunStatus.Cancelled, "UserStop"); }
                candidate = journal.TryAcquire();
            }
        }
        using var lease = candidate;
        if (requiresLease && lease is null) return Finish(RunStatus.Skipped, "Busy");
        if (request.Mode != RunMode.Preview && !options.WakeEnabled) return Finish(RunStatus.Skipped, "Disabled");
        if (preset.Validate() is { } error) return Finish(RunStatus.Failed, error);
        if (!preset.Steps.Any(s => s.Enabled)) return Finish(RunStatus.Skipped, "EmptySteps");
        if (request.IsScheduled)
        {
            if (request.Wake == WakeCheck.ResumedLate || request.Due is not { } at || request.ScheduleId is not { } sid || sid == Guid.Empty ||
                at < time.GetUtcNow() - ScheduledRunner.LateLimit || at > time.GetUtcNow() + ScheduledRunner.EarlyLimit)
                return Finish(RunStatus.Skipped, "NotDue");
            Report(request.Wake switch
            {
                WakeCheck.WokeOnSchedule => "Confirmed",
                WakeCheck.AlreadyAwake => "AlreadyAwake",
                WakeCheck.OtherWakeSource => "OtherWake",
                _ => "Unconfirmed"
            });
            if (!request.Simulation && request.Wake != WakeCheck.WokeOnSchedule && !options.WhenAlreadyAwake)
                return Finish(RunStatus.Skipped, "WakeOnly");
            if (!journal.Claim(preset.Id, at, time.GetUtcNow())) return Finish(RunStatus.Skipped, "Duplicate");
        }

        // Check all grants before the first side effect. A later disallowed click should not
        // leave applications started by an earlier step.
        string? Permission(AutomationStep item) => item.OpensTarget && !options.AllowLaunch ? "LaunchOff" :
            item.Kind == StepKind.Pointer && (request.IsScheduled || request.Mode == RunMode.Preview) &&
                !options.AutoReplay ? "ReplayOff" : null;
        if (!request.Simulation)
        {
            for (var i = 0; i < preset.Steps.Length; ++i)
            {
                var planned = preset.Steps[i];
                if (!planned.Enabled || Permission(planned) is not { } blocked) continue;
                number = i + 1;
                step = planned;
                return Finish(RunStatus.Failed, blocked);
            }
        }
        using var active = journal.MarkRunning(run.Id);
        journal.Save(run with { Events = reports.ToArray() });
        using var deadline = new CancellationTokenSource(Budget, time);
        using var cancellation = CancellationTokenSource.CreateLinkedTokenSource(stop, deadline.Token);
        var token = cancellation.Token;
        void Check()
        {
            token.ThrowIfCancellationRequested();
            if (!request.Simulation && !stillAllowed()) throw new StepException("Changed");
        }

        long? waitingSince = null;
        TimeSpan waited = default;
        DesktopState permitted = DesktopState.Unavailable;
        var allowLocked = request.IsScheduled && options.WakeAuthentication && options.AllowLaunch;

        async Task<bool> CheckSession(AutomationStep current)
        {
            DesktopState? last = null;
            while (true)
            {
                Check();
                var state = desktop.State;
                if (waitingSince is { } start &&
                    (waited + time.GetElapsedTime(start)).TotalSeconds >= options.UnlockTimeoutSeconds)
                    throw new StepException("UnlockTimeout");
                if (WakeAccess.CanExecute(current, state, allowLocked))
                {
                    if (waitingSince is { } resumed) waited += time.GetElapsedTime(resumed);
                    waitingSince = null;
                    permitted = state;
                    if (last.HasValue) Report("SessionReady");
                    return true;
                }
                waitingSince ??= time.GetTimestamp();
                if (last != state)
                {
                    Report(state switch
                    {
                        DesktopState.Locked => "SessionLocked",
                        DesktopState.LoggedOut => "NoSession",
                        _ => "Unavailable"
                    });
                    // A waiting task can remain locked for several minutes or be
                    // interrupted before the first action. Persist transitions only.
                    journal.Save(run with { Events = reports.ToArray() });
                    last = state;
                }
                if (current.WhenLocked == WhenLocked.Skip) return false;
                if (current.WhenLocked == WhenLocked.Stop) throw new StepException("SessionStop");
                await Task.Delay(TimeSpan.FromSeconds(1), time, token).ConfigureAwait(false);
            }
        }

        async Task Execute(AutomationStep current)
        {
            if (current.Kind == StepKind.Delay)
            {
                var remaining = current.DelayMs;
                while (remaining > 0)
                {
                    Check();
                    var ms = Math.Min(remaining, 1000);
                    await Task.Delay(TimeSpan.FromMilliseconds(ms), time, token).ConfigureAwait(false);
                    remaining -= ms;
                }
                return;
            }
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(current.TimeoutSeconds), time);
            using var both = CancellationTokenSource.CreateLinkedTokenSource(token, timeout.Token);
            try
            {
                Check();
                var operation = desktop.ExecuteAsync(current, both.Token);
                try
                {
                    // Also revoke a running drag or a long wait for a foreground window. Cancelling
                    // the wait alone would leave the platform worker free to act after revocation.
                    while (!operation.IsCompleted)
                    {
                        var tick = Task.Delay(TimeSpan.FromMilliseconds(250), time, both.Token);
                        if (await Task.WhenAny(operation, tick).ConfigureAwait(false) == operation) break;
                        both.Token.ThrowIfCancellationRequested();
                        Check();
                    }
                    await operation.ConfigureAwait(false);
                }
                finally
                {
                    if (!operation.IsCompleted)
                    {
                        await both.CancelAsync().ConfigureAwait(false);
                        _ = operation.ContinueWith(t => _ = t.Exception, CancellationToken.None,
                            TaskContinuationOptions.OnlyOnFaulted, TaskScheduler.Default);
                    }
                }
            }
            catch (OperationCanceledException) when (!token.IsCancellationRequested && timeout.IsCancellationRequested)
            {
                throw new StepException("StepTimeout", uncertain: current.Kind != StepKind.WaitForWindow);
            }
        }

        async Task<RunStatus> Perform()
        {
            Check();
            // The panel must be visible before dispatch. Acquire the occurrence and log
            // the run first, so an immediate emergency stop also prevents later replay.
            if (presentationDelay > TimeSpan.Zero)
                await Task.Delay(presentationDelay, time, token).ConfigureAwait(false);
            foreach (var current in preset.Steps)
            {
                step = current;
                number++;
                Check();
                if (!current.Enabled) { Report("StepDisabled"); continue; }
                if (request.Simulation)
                {
                    Report(Permission(current) ?? "SimulatedStep");
                    continue;
                }
                waitingSince = null;
                waited = default;
                var retries = current.OnFailure == OnFailure.RetryOnce ? 1 : 0;
                while (true)
                {
                    if (!await CheckSession(current).ConfigureAwait(false))
                    {
                        partial = true;
                        Report("SessionSkipped");
                        break;
                    }
                    try
                    {
                        Report("StepStarted");
                        // Preserve the last operation that might have reached another application
                        // if Windows kills this process mid-run. Never store target content.
                        if (current.OpensTarget || current.Kind is StepKind.Focus or StepKind.Pointer ||
                            current.Kind == StepKind.Delay && current.DelayMs >= 5000)
                            journal.Save(run with { Events = reports.ToArray() });
                        await Execute(current).ConfigureAwait(false);
                        Check();
                        if (current.Kind == StepKind.Launch && allowLocked && current.RunInBackground &&
                            permitted == DesktopState.Locked)
                            Report("WakeAuth.Running");
                        Report("StepDone");
                        break;
                    }
                    catch (StepException e) when (!e.Uncertain && e.Code == "SessionChanged")
                    {
                        // The native boundary reports this only before any effect. Do not
                        // consume an ordinary retry, restart earlier steps or extend the wait.
                        waitingSince ??= time.GetTimestamp();
                        if (current.WhenLocked == WhenLocked.Skip) { partial = true; Report("SessionSkipped"); break; }
                        if (current.WhenLocked == WhenLocked.Stop) throw new StepException("SessionStop");
                        await Task.Delay(TimeSpan.FromMilliseconds(250), time, token).ConfigureAwait(false);
                    }
                    catch (StepException e) when (!e.Uncertain && e.Code is not ("Changed" or "LaunchReview" or "UnsafeProgram"))
                    {
                        if (retries-- > 0)
                        {
                            Report(e.Code);
                            Report("Retry");
                            await Task.Delay(TimeSpan.FromSeconds(1), time, token).ConfigureAwait(false);
                            continue;
                        }
                        if (current.OnFailure != OnFailure.Continue) throw;
                        partial = true;
                        Report(e.Code);
                        break;
                    }
                }
            }
            Check();
            return request.Simulation ? RunStatus.Simulated : partial ? RunStatus.Partial : RunStatus.Completed;
        }

        RunStatus status;
        try { status = await Perform().ConfigureAwait(false); }
        catch (OperationCanceledException)
        {
            status = stop.IsCancellationRequested ? RunStatus.Cancelled : RunStatus.TimedOut;
            Report(status == RunStatus.Cancelled ? "UserStop" : "RunTimeout");
        }
        catch (StepException e)
        {
            Report(e.Code);
            status = e.Code switch
            {
                "UnlockTimeout" or "StepTimeout" => RunStatus.TimedOut,
                "Changed" => RunStatus.Cancelled,
                _ => RunStatus.Failed
            };
        }
        catch (Exception) { Report("StepFailed"); status = RunStatus.Failed; }

        return Finish(status);
    }
}
