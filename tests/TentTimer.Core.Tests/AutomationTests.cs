using System.Text.Json;

namespace TentTimer.Core.Tests;

public sealed class AutomationTests : IDisposable
{
    readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("TentTimer-Automation-");
    readonly Desktop desktop = new();
    AutomationJournal Journal => new(folder.FullName);
    AutomationEngine Engine => new(desktop, Journal, TimeProvider.System);
    static readonly AutomationStep App = new() { Target = @"C:\Tools\Example.exe", Arguments = "--private-sample" };
    static readonly AutomationStep Delay = new() { Kind = StepKind.Delay, DelayMs = 2 };
    static readonly AutomationStep Site = new() { Kind = StepKind.Website, Target = "https://example.org/private" };
    static readonly AutomationOptions Allowed = new()
    {
        WakeEnabled = true, AllowLaunch = true,
        RecordEnabled = true, AutoReplay = true
    };

    static AutomationRequest Plan(params AutomationStep[] steps) => new(
        new WakePreset { Name = "Test", Steps = steps }, Allowed, RunMode.Scheduled, false,
        Guid.NewGuid(), DateTimeOffset.UtcNow, WakeCheck.WokeOnSchedule);

    Task<AutomationRun> Run(AutomationRequest request, Func<bool>? allowed = null) =>
        Engine.RunAsync(request, allowed ?? (() => true), null, TestContext.Current.CancellationToken);

    [Fact]
    public void A_sleep_listener_can_observe_active_runs_without_acquiring_the_runner_lease()
    {
        Assert.False(Journal.HasActiveRun);
        using (Journal.MarkRunning(Guid.NewGuid()))
        {
            Assert.True(Journal.HasActiveRun);
            using var lease = Journal.TryAcquire();
            Assert.NotNull(lease);
        }
        Assert.False(Journal.HasActiveRun);
    }

    [Fact]
    public void All_permissions_default_off_and_revocation_is_transitive()
    {
        var store = new AutomationStore(folder.FullName, new TestVault(), new MemoryAuthority());
        var initial = store.Load();
        Assert.Empty(initial.Presets);
        Assert.False(store.Exists);
        Assert.Empty(folder.GetFileSystemInfos());
        Assert.All(typeof(AutomationOptions).GetProperties().Where(p => p.PropertyType == typeof(bool)),
            p => Assert.False((bool)p.GetValue(initial.Options)!));
        var granted = store.Save(initial with { Options = Allowed });
        var revoked = store.Save(granted with { Options = granted.Options with { WakeEnabled = false } });
        Assert.Equal(new AutomationOptions(), revoked.Options);
        Assert.Equal(revoked.Options, store.Load().Options);
        Assert.Throws<InvalidDataException>(() => store.Save(granted));
    }

    [Fact]
    public void Persist_independent_presets_reject_invalid_targets_and_do_not_overwrite_on_failure()
    {
        var store = new AutomationStore(folder.FullName, new TestVault(), new MemoryAuthority());
        var first = Plan(App, Delay).Preset;
        var second = Plan(Site).Preset with { Name = "Browser" };
        var saved = store.Save(new() { Options = Allowed, Presets = [first, second] });
        Assert.Equal(first.Steps, store.Load().Presets[0].Steps);
        Assert.Equal(second.Steps, store.Load().Presets[1].Steps);
        Assert.Throws<InvalidDataException>(() => store.Save(saved with { Presets = [first, second with { Name = "test" }] }));
        Assert.Equal(saved.Revision, store.Load().Revision);
        var file = Path.Combine(folder.FullName, "automation", "presets.dat");
        File.WriteAllText(file, "not a profile");
        Assert.Throws<InvalidDataException>(() => store.Load());
        Assert.Throws<InvalidDataException>(() => store.Save(new()));
        Assert.False(store.Save(new(), reset: true).Options.WakeEnabled);
    }

    [Theory]
    [InlineData(StepKind.Launch, "cmd.exe")]
    [InlineData(StepKind.Launch, @"C:\Windows\System32\shutdown.exe")]
    [InlineData(StepKind.Launch, @"\\server\app.exe")]
    [InlineData(StepKind.Launch, @"C:\sample.exe:fake.exe")]
    [InlineData(StepKind.OpenFile, @"C:\Temp\shortcut.lnk")]
    [InlineData(StepKind.OpenFile, @"C:\Temp\sample.cmd")]
    [InlineData(StepKind.Website, "javascript:bad")]
    [InlineData(StepKind.Website, "file:///C:/app.exe")]
    [InlineData(StepKind.Website, "https://sample@example.org")]
    [InlineData(StepKind.OpenFolder, "my folder")]
    [InlineData(StepKind.Focus, "example.exe")]
    [InlineData(StepKind.Pointer, @"C:\Tools\Example.exe")]
    public async Task Untrusted_and_incomplete_targets_never_reach_desktop(StepKind kind, string target)
    {
        var r = await Run(Plan(new AutomationStep { Kind = kind, Target = target }));
        Assert.Equal(RunStatus.Failed, r.Status);
        Assert.Empty(desktop.Steps);
    }

    [Fact]
    public async Task Web_links_with_embedded_credentials_never_reach_desktop()
    {
        var example = new UriBuilder("https://example.org") { UserName = "demo", Password = "example" };
        var result = await Run(Plan(Site with { Target = example.Uri.AbsoluteUri }));
        Assert.Equal(RunStatus.Failed, result.Status);
        Assert.Empty(desktop.Steps);
    }

    [Fact]
    public async Task Ordering_disabled_steps_restart_and_private_journal()
    {
        var request = Plan(App, Site with { Enabled = false }, Delay, Site);
        var r = await Run(request);
        Assert.Equal(RunStatus.Completed, r.Status);
        Assert.Equal([App, Site], desktop.Steps);
        Assert.Equal("StepDone", r.Events.Last().Message);
        var read = Assert.Single(Journal.Read());
        Assert.Equal(r.Id, read.Id);
        Assert.Equal(r.Events, read.Events);
        var json = JsonSerializer.Serialize(read);
        Assert.DoesNotContain("Example.exe", json);
        Assert.DoesNotContain("private", json);
        Assert.DoesNotContain("example.org", json);
        Assert.True(Journal.Clear());
        Assert.Empty(Journal.Read());
        Assert.Equal("Duplicate", (await Run(request with { ScheduleId = Guid.NewGuid() })).Events.Last().Message);
        Assert.Equal(2, desktop.Steps.Count);
    }

    [Fact]
    public async Task Disable_dry_run_and_preview_never_touch_desktop()
    {
        var first = Plan(App, Site, Delay);
        Assert.Equal(RunStatus.Skipped, (await Run(first with { Options = new() })).Status);
        Assert.Equal(RunStatus.Simulated, (await Run(first with { DryRun = true })).Status);
        Assert.Equal(RunStatus.Simulated, (await Run(first with { Mode = RunMode.Preview, Options = new() })).Status);
        Assert.Equal(RunStatus.Skipped, (await Run(first with { Due = DateTimeOffset.UtcNow.AddHours(-1) })).Status);
        Assert.Equal(0, desktop.SessionReads);
        Assert.Empty(desktop.Steps);
    }

    [Theory]
    [InlineData(WakeCheck.AlreadyAwake)]
    [InlineData(WakeCheck.OtherWakeSource)]
    [InlineData(WakeCheck.Unknown)]
    public async Task Wake_source_requires_explicit_consent_for_other_cases(WakeCheck wake)
    {
        var request = Plan(App) with { Wake = wake };
        Assert.Equal(RunStatus.Skipped, (await Run(request)).Status);
        Assert.Empty(desktop.Steps);
        Assert.Equal(RunStatus.Completed, (await Run(request with { Options = Allowed with { WhenAlreadyAwake = true } })).Status);
        Assert.Single(desktop.Steps);
    }

    [Fact]
    public async Task Late_resume_is_not_an_already_awake_exception()
    {
        var request = Plan(App) with { Wake = WakeCheck.ResumedLate, Options = Allowed with { WhenAlreadyAwake = true } };
        Assert.Equal(RunStatus.Skipped, (await Run(request)).Status);
        Assert.Empty(desktop.Steps);
    }

    [Fact]
    public async Task Stop_continue_and_retry_policies_preserve_step_order()
    {
        desktop.Fail = 1;
        Assert.Equal(RunStatus.Failed, (await Run(Plan(App, Site))).Status);
        Assert.Single(desktop.Steps);
        desktop.Fail = 1;
        var run = await Run(Plan(App with { OnFailure = OnFailure.Continue }, Site));
        Assert.Equal(RunStatus.Partial, run.Status);
        Assert.Equal(Site, desktop.Steps.Last());
        desktop.Fail = 1;
        run = await Run(Plan(App with { OnFailure = OnFailure.RetryOnce }, Site));
        Assert.Equal(RunStatus.Completed, run.Status);
        Assert.Contains(run.Events, e => e.Message == "Retry");
        Assert.Equal("StepDone", run.Events[^1].Message);
    }

    [Fact]
    public async Task Locked_desktop_allows_only_explicit_noninteractive_launch_and_waits()
    {
        desktop.Session = DesktopState.Locked;
        var job = Plan(Site with { WhenLocked = WhenLocked.Skip }, Delay, App with { RunInBackground = true })
            with { Options = Allowed with { WakeAuthentication = true } };
        var r = await Run(job);
        Assert.Equal(RunStatus.Partial, r.Status);
        Assert.True(Assert.Single(desktop.Steps).RunInBackground);
        Assert.Equal(RunStatus.Failed, (await Run(Plan(Site with { WhenLocked = WhenLocked.Stop }))).Status);
        desktop.Session = DesktopState.LoggedOut;
        Assert.Equal(RunStatus.Failed, (await Run(Plan(App with { RunInBackground = true, WhenLocked = WhenLocked.Stop }))).Status);
        Assert.Single(desktop.Steps);
    }

    [Fact]
    public async Task Waits_for_actual_desktop_and_serializes_across_processes()
    {
        desktop.Session = DesktopState.Locked;
        var first = Run(Plan(Site));
        Assert.False(first.IsCompleted);
        var pending = Assert.Single(Journal.Read());
        Assert.Equal(RunStatus.Running, pending.Status);
        Assert.Equal("SessionLocked", pending.Events[^1].Message);
        var interrupted = new AutomationRun(Guid.NewGuid(), Guid.NewGuid(), null, null, DateTimeOffset.UtcNow,
            RunMode.Test, false);
        Journal.Save(interrupted);
        Assert.Equal(RunStatus.Interrupted, Journal.Read().Single(e => e.Id == interrupted.Id).Status);
        Assert.Equal("Busy", (await Run(Plan(App))).Events.Last().Message);
        Assert.Equal(RunStatus.Simulated, (await Run(Plan(App) with { Mode = RunMode.Preview })).Status);
        Assert.False(Journal.Clear());
        Assert.Empty(desktop.Steps);
        desktop.Session = DesktopState.Ready;
        var done = await first;
        Assert.Contains(done.Events, e => e.Message == "SessionReady");
        Assert.Equal(RunStatus.Completed, done.Status);
        Assert.Equal(done.Status, Journal.Read().Single(r => r.Id == done.Id).Status);
        Assert.Equal(Site, Assert.Single(desktop.Steps));
    }

    [Fact]
    public async Task Emergency_stop_during_panel_presentation_consumes_the_occurrence_before_any_dispatch()
    {
        using var stop = new CancellationTokenSource();
        var request = Plan(Site);
        var running = Engine.RunAsync(request, () => true, null, stop.Token, TimeSpan.FromSeconds(10));
        stop.Cancel();
        var result = await running;
        Assert.Equal(RunStatus.Cancelled, result.Status);
        Assert.Equal("UserStop", result.Events.Last().Message);
        Assert.Equal("Duplicate", (await Run(request)).Events.Last().Message);
        Assert.Empty(desktop.Steps);
    }

    [Fact]
    public async Task Stop_or_revocation_prevents_remaining_steps()
    {
        using var cancel = new CancellationTokenSource();
        var request = Plan(Delay with { DelayMs = 10_000 }, Site);
        var task = Engine.RunAsync(request, () => true, null, cancel.Token);
        cancel.Cancel();
        Assert.Equal(RunStatus.Cancelled, (await task).Status);
        Assert.Empty(desktop.Steps);
        var result = await Run(Plan(App, Site), () => desktop.Steps.Count == 0);
        Assert.Equal(RunStatus.Cancelled, result.Status);
        Assert.Single(desktop.Steps);
    }

    [Fact]
    public async Task Hung_step_is_cancelled_without_retry_or_late_side_effects()
    {
        desktop.Hang = true;
        var r = await Run(Plan(App with { TimeoutSeconds = 1, OnFailure = OnFailure.RetryOnce }, Site));
        Assert.Equal(RunStatus.TimedOut, r.Status);
        Assert.Single(desktop.Steps);
    }

    [Fact]
    public async Task Revoking_authorization_interrupts_a_wait_in_progress()
    {
        desktop.Hang = true;
        var active = Run(Plan(App, Site), () => desktop.Steps.Count == 0);
        var result = await active.WaitAsync(TimeSpan.FromSeconds(4), TestContext.Current.CancellationToken);
        Assert.Equal(RunStatus.Cancelled, result.Status);
        Assert.Equal("Changed", result.Events.Last().Message);
        Assert.Single(desktop.Steps);
    }

    [Theory]
    [InlineData(OnFailure.Continue)]
    [InlineData(OnFailure.RetryOnce)]
    public async Task An_unconfirmed_dispatch_cannot_be_repeated_or_followed_by_another_effect(OnFailure policy)
    {
        desktop.Uncertain = true;
        var result = await Run(Plan(App with { OnFailure = policy }, Site));
        Assert.Equal(RunStatus.Failed, result.Status);
        Assert.Equal("Interaction.Busy", result.Events.Last().Message);
        Assert.Single(desktop.Steps);
    }

    [Fact]
    public async Task Recorded_actions_keep_timings_identity_and_separate_launch_replay_grants()
    {
        var action = new PointerAction { Kind = PointerKind.DoubleClick, X = .3, Y = .6, AutomationId = "Open",
            ControlType = 50000, WindowClass = "SampleWindow" };
        var identity = new LaunchIdentity { CanonicalPath = App.Target, VolumeSerialNumber = 12, FileId = 34,
            Sha256 = new string('A', 64) };
        var steps = WakePreset.FromRecording([
            new(CapturedKind.Launch, App.Target, LaunchIdentity: identity), new(CapturedKind.WaitForWindow, App.Target),
            new(CapturedKind.Focus, App.Target), new(CapturedKind.Pointer, App.Target, 3, action)]).ToArray();
        Assert.Equal(identity, steps[0].LaunchIdentity);
        Assert.Equal(StepKind.Delay, steps[3].Kind);
        Assert.Equal(3, steps[3].DelayMs);
        Assert.Equal(action, steps[4].Pointer);
        var job = Plan(steps);
        Assert.Equal("LaunchOff", (await Run(job with { Options = Allowed with { AllowLaunch = false } })).Events.Last().Message);
        Assert.Empty(desktop.Steps);
        var denied = Allowed with { AutoReplay = false };
        var pending = Plan(steps) with { Options = denied };
        var blocked = await Run(pending);
        Assert.Equal("ReplayOff", blocked.Events.Last().Message);
        Assert.Equal(5, blocked.Events.Last().Number);
        Assert.Empty(desktop.Steps);
        var preview = await Run(pending with { Mode = RunMode.Preview });
        Assert.Contains(preview.Events, e => e.Message == "ReplayOff");
        var onlyPointer = Plan(steps.Last());
        Assert.Equal("ReplayOff", (await Run(onlyPointer with { Options = Allowed with { AutoReplay = false } })).Events.Last().Message);
        Assert.Empty(desktop.Steps);
        Assert.Equal(RunStatus.Completed, (await Run(Plan(steps))).Status);
        Assert.Equal([StepKind.Launch, StepKind.WaitForWindow, StepKind.Focus, StepKind.Pointer], desktop.Steps.Select(x => x.Kind));
    }

    [Fact]
    public void Scheduling_checks_due_time_and_linked_wake_only()
    {
        var due = new DateTimeOffset(2030, 1, 2, 8, 25, 0, TimeSpan.Zero);
        var s = new Schedule { Time = new(8, 25), Action = PowerAction.Wake, WakePresetId = Guid.NewGuid() };
        bool Valid(Schedule candidate) => AutomationRequest.IsDue(candidate, due, due.AddSeconds(5), TimeZoneInfo.Utc);
        Assert.True(Valid(s));
        Assert.False(Valid(s with { WakePresetId = null }));
        Assert.False(Valid(s with { Enabled = false }));
        Assert.False(Valid(s with { Action = PowerAction.Restart }));
        Assert.False(Valid(s with { Time = new(8, 27) }));
    }

    [Theory]
    [InlineData(RunMode.Scheduled, OnFailure.RetryOnce)]
    [InlineData(RunMode.Scheduled, OnFailure.Continue)]
    [InlineData(RunMode.Play, OnFailure.Continue)]
    [InlineData(RunMode.Test, OnFailure.RetryOnce)]
    public async Task Unapproved_executable_stops_before_dependent_actions(RunMode mode, OnFailure policy)
    {
        desktop.FailureCode = "LaunchReview";
        var run = await Run(Plan(App with { OnFailure = policy }, Site) with { Mode = mode });
        Assert.Equal(RunStatus.Failed, run.Status);
        Assert.Equal("LaunchReview", run.Events.Last().Message);
        Assert.Equal(StepKind.Launch, Assert.Single(desktop.Steps).Kind);
        Assert.DoesNotContain(run.Events, e => e.Message == "Retry");
    }

    sealed class TestVault : IAutomationVault
    {
        public byte[] Protect(byte[] plain) => plain.ToArray();
        public byte[] Unprotect(byte[] stored) => stored.ToArray();
    }

    sealed class Desktop : IAutomationDesktop
    {
        public readonly List<AutomationStep> Steps = [];
        public int Fail, SessionReads;
        public string? FailureCode;
        public bool Hang, Uncertain;
        public DesktopState Session = DesktopState.Ready;
        public DesktopState State { get { SessionReads++; return Session; } }
        public async Task ExecuteAsync(AutomationStep step, CancellationToken cancellation)
        {
            Steps.Add(step);
            if (FailureCode is not null) throw new StepException(FailureCode);
            if (Uncertain) throw new StepException("Interaction.Busy", uncertain: true);
            if (Hang) await Task.Delay(Timeout.Infinite, cancellation);
            if (Fail-- > 0) throw new StepException("NotFound");
        }
    }

    public void Dispose() => folder.Delete(true);
}
