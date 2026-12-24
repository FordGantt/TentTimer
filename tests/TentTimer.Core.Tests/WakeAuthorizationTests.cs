using System.Text.Json;

namespace TentTimer.Core.Tests;

public sealed class WakeAuthorizationTests : IDisposable
{
    readonly DirectoryInfo root = Directory.CreateTempSubdirectory("TentTimer-WakeAuthorization-");
    readonly FakeDesktop desktop = new();
    AutomationJournal Journal => new(root.FullName);
    AutomationEngine Engine => new(desktop, Journal, TimeProvider.System);
    static readonly AutomationStep Start = new() { Target = @"C:\QA\Example.exe", RunInBackground = true };
    static readonly AutomationStep Page = new() { Kind = StepKind.Website, Target = "https://example.com/" };
    static readonly AutomationOptions Grant = new()
    {
        WakeEnabled = true, AllowLaunch = true, WakeAuthentication = true
    };

    static AutomationRequest Plan(params AutomationStep[] steps) => new(
        new WakePreset { Name = "Morning", Steps = steps }, Grant, RunMode.Scheduled, false, Guid.NewGuid(),
        DateTimeOffset.UtcNow, WakeCheck.WokeOnSchedule);
    Task<AutomationRun> Run(AutomationRequest request, Func<bool>? allowed = null) =>
        Engine.RunAsync(request, allowed ?? (() => true), null, TestContext.Current.CancellationToken);

    [Theory]
    [InlineData("WindowsLock", true)]
    [InlineData("PrivacyScreen", false)]
    [InlineData("UnknownMode", true)]
    public async Task Legacy_profiles_keep_their_presets_and_drop_retired_options_on_save(string method, bool authorized)
    {
        var revision = Guid.NewGuid();
        var preset = Plan(Start).Preset;
        var old = new
        {
            Version = 1, Revision = revision, Presets = new[] { preset },
            Options = new
            {
                WakeEnabled = true, AllowLaunch = true, WakeAuthentication = authorized,
                UnlockTimeoutSeconds = 95, SafetyEnabled = true, Protection = method,
                LockOnSuccess = true, LockOnFailure = true,
                Privacy = new { Style = "RetiredStyle", WindowsVerification = true }
            }
        };
        var store = new AutomationStore(root.FullName, new ClearVault(), new MemoryAuthority());
        var directory = Directory.CreateDirectory(Path.Combine(root.FullName, "automation"));
        var file = Path.Combine(directory.FullName, "presets.dat");
        var bytes = JsonSerializer.SerializeToUtf8Bytes(old, Json.Options);
        File.WriteAllBytes(file, bytes);

        var config = store.Load();
        Assert.Equal(bytes, File.ReadAllBytes(file));
        Assert.NotEqual(revision, config.Revision);
        Assert.Equal(new AutomationOptions { UnlockTimeoutSeconds = 95 }, config.Options);
        var loaded = Assert.Single(config.Presets);
        Assert.Equal(preset.Id, loaded.Id);
        Assert.True(loaded.RequiresReview);
        Assert.Equal(Start with { RunInBackground = false }, Assert.Single(loaded.Steps));

        var awaiting = await Run(Plan(Start) with { Preset = loaded });
        Assert.Equal(RunStatus.Skipped, awaiting.Status);
        Assert.Empty(desktop.Actions);
        var plan = Plan(Start) with { Preset = loaded with { Steps = [Start], RequiresReview = false } };
        var run = await Run(plan);
        Assert.Equal(RunStatus.Completed, run.Status);
        Assert.Equal(["Confirmed", "StepStarted", "StepDone"], run.Events.Select(e => e.Message));
        Assert.Equal(Start, Assert.Single(desktop.Actions));

        store.Save(config);
        using var saved = JsonDocument.Parse(File.ReadAllBytes(file));
        var options = saved.RootElement.GetProperty("Options");
        foreach (var key in new[] { "Protection", "Privacy", "SafetyEnabled", "LockOnSuccess", "LockOnFailure" })
            Assert.False(options.TryGetProperty(key, out _));
        Assert.Equal(config.Options, store.Load().Options);
        Assert.Equal("Duplicate", (await Run(plan)).Events[^1].Message);
    }

    [Fact]
    public void Legacy_history_ignores_retired_fields_without_altering_prior_results()
    {
        var now = DateTimeOffset.UtcNow;
        var run = new AutomationRun(Guid.NewGuid(), Guid.NewGuid(), Guid.NewGuid(), now, now, RunMode.Scheduled, false)
        {
            Status = RunStatus.Completed, Finished = now,
            Events = [new(1, StepKind.Launch, "StepDone", now), new(0, null, "Locked", now)]
        };
        Journal.Save(run);
        var path = Assert.Single(Directory.GetFiles(Path.Combine(root.FullName, "automation", "runs"), "*.json"));
        var legacy = JsonSerializer.SerializeToNode(run, Json.Options)!;
        legacy["BeforePrivacy"] = "UnknownOutcome";
        legacy["BeforeLock"] = "Completed";
        File.WriteAllText(path, legacy.ToJsonString());
        var result = Assert.Single(Journal.Read());
        Assert.Equal(run.Status, result.Status);
        Assert.Equal(run.Events, result.Events);
        Assert.Equal(run.Id, result.Id);
        Journal.Save(result);
        using var saved = JsonDocument.Parse(File.ReadAllBytes(path));
        Assert.False(saved.RootElement.TryGetProperty("BeforePrivacy", out _));
        Assert.False(saved.RootElement.TryGetProperty("BeforeLock", out _));
    }

    [Fact]
    public void Classification_includes_all_grants_and_does_not_treat_secure_desktop_as_locked()
    {
        Assert.Equal(SessionRequirement.Background, WakeAccess.Classify(Start, Grant));
        Assert.Equal(SessionRequirement.PermissionMissing, WakeAccess.Classify(Start, Grant with { AllowLaunch = false }));
        Assert.Equal(SessionRequirement.PermissionMissing, WakeAccess.Classify(new() { Kind = StepKind.Pointer }, Grant));
        Assert.Equal(SessionRequirement.Interactive, WakeAccess.Classify(Start, Grant with { WakeAuthentication = false }));
        Assert.Equal(SessionRequirement.Interactive, WakeAccess.Classify(Page, Grant));
        foreach (var state in new[] { DesktopState.Unavailable, DesktopState.LoggedOut })
            Assert.False(WakeAccess.CanExecute(Start, state, true));
        Assert.False(WakeAccess.CanExecute(Start, DesktopState.Locked, false));
        Assert.False(WakeAccess.CanExecute(Page, DesktopState.Locked, true));
        Assert.True(WakeAccess.CanExecute(Start, DesktopState.Locked, true));
    }

    [Fact]
    public async Task Locked_followups_distinguish_background_delay_and_every_desktop_step_then_resume_in_order()
    {
        var click = new PointerAction { Kind = PointerKind.DoubleClick, X = .4, Y = .6, AutomationId = "Open",
            ControlType = 50000, WindowClass = "Example" };
        AutomationStep[] interactive =
        [
            Start with { RunInBackground = false },
            new() { Kind = StepKind.OpenFile, Target = @"C:\QA\Notes.txt" },
            new() { Kind = StepKind.OpenFolder, Target = @"C:\QA" },
            Page,
            new() { Kind = StepKind.WaitForWindow, Target = Start.Target },
            new() { Kind = StepKind.Focus, Target = Start.Target },
            new() { Kind = StepKind.Pointer, Target = Start.Target, Pointer = click }
        ];
        var wait = new AutomationStep { Kind = StepKind.Delay, DelayMs = 2 };
        var options = Grant with { AutoReplay = true };
        desktop.Session = DesktopState.Locked;
        foreach (var step in interactive)
        {
            Assert.Equal(SessionRequirement.Interactive, WakeAccess.Classify(step, options));
            Assert.False(WakeAccess.CanExecute(step, desktop.State, true));
        }
        Assert.True(WakeAccess.CanExecute(wait, desktop.State, false));
        var request = Plan([Start, .. interactive, wait]) with { Options = options };
        var task = Run(request);
        Assert.Equal([Start], desktop.Actions);
        desktop.Session = DesktopState.Ready;
        var result = await task.WaitAsync(TimeSpan.FromSeconds(6), TestContext.Current.CancellationToken);
        Assert.Equal(RunStatus.Completed, result.Status);
        Assert.Equal([Start, .. interactive], desktop.Actions);
        Assert.Equal(9, result.Events.Count(e => e.Message == "StepDone"));
        Assert.Equal("Duplicate", (await Run(request)).Events[^1].Message);
        Assert.Equal(8, desktop.Dispatches);
    }

    [Fact]
    public async Task Scheduled_background_then_unlock_and_continue_once()
    {
        desktop.Session = DesktopState.Locked;
        var plan = Plan(Start, Page);
        var task = Run(plan);
        Assert.Equal([Start], desktop.Actions);
        Assert.Contains(Journal.Read().Single().Events, e => e.Message == "SessionLocked");
        Assert.True(Journal.HasActiveRun);
        desktop.Session = DesktopState.Ready;
        var done = await task.WaitAsync(TimeSpan.FromSeconds(6), TestContext.Current.CancellationToken);
        Assert.Equal(RunStatus.Completed, done.Status);
        Assert.Equal("StepDone", done.Events[^1].Message);
        Assert.Contains(done.Events, e => e.Message == "WakeAuth.Running");
        Assert.Contains(done.Events, e => e.Message == "SessionReady");
        Assert.False(Journal.HasActiveRun);
        Assert.Equal("Duplicate", (await Run(plan)).Events[^1].Message);
        Assert.Equal([Start, Page], desktop.Actions);
    }

    [Theory]
    [InlineData(RunMode.Play, false)]
    [InlineData(RunMode.Test, false)]
    [InlineData(RunMode.Preview, false)]
    [InlineData(RunMode.Scheduled, true)]
    public async Task Preview_manual_and_simulation_complete_with_the_expected_result(RunMode mode, bool dry)
    {
        var result = await Run(Plan(Start) with { Mode = mode, DryRun = dry });
        Assert.Equal(dry || mode == RunMode.Preview ? RunStatus.Simulated : RunStatus.Completed, result.Status);
        Assert.Equal(result.Status == RunStatus.Simulated ? "SimulatedStep" : "StepDone", result.Events[^1].Message);
    }

    [Theory]
    [InlineData(DesktopState.Locked, StepKind.Launch)]
    [InlineData(DesktopState.LoggedOut, StepKind.Launch)]
    [InlineData(DesktopState.Unavailable, StepKind.Launch)]
    [InlineData(DesktopState.Unavailable, StepKind.Delay)]
    public async Task Session_denial_stops_before_the_first_dispatch(DesktopState state, StepKind kind)
    {
        desktop.Session = state;
        var step = kind == StepKind.Launch ? Start : new AutomationStep { Kind = StepKind.Delay, DelayMs = 10 };
        var result = await Run(Plan(step with { WhenLocked = WhenLocked.Stop }) with
        {
            Options = Grant with { WakeAuthentication = false }
        });
        Assert.Equal(RunStatus.Failed, result.Status);
        Assert.Empty(desktop.Actions);
    }

    [Fact]
    public async Task No_replay_when_dispatch_is_uncertain()
    {
        desktop.Failure = new("StepTimeout", uncertain: true);
        var step = Start with { OnFailure = OnFailure.RetryOnce };
        Assert.Equal(RunStatus.TimedOut, (await Run(Plan(step))).Status);
        Assert.Equal(1, desktop.Dispatches);
    }

    [Fact]
    public async Task A_lock_at_the_last_boundary_can_resume_without_repeating_previous_actions()
    {
        desktop.RaceAt = 2;
        var result = await Run(Plan(Start, Page));
        Assert.Equal(RunStatus.Completed, result.Status);
        Assert.Equal([Start, Page], desktop.Actions);
        Assert.Equal(3, desktop.Dispatches);
        desktop.RaceAt = 4;
        var skipped = await Run(Plan(Page with { WhenLocked = WhenLocked.Skip }));
        Assert.Equal(RunStatus.Partial, skipped.Status);
    }

    [Fact]
    public async Task Consent_revocation_while_waiting_cancels_remaining_steps()
    {
        desktop.Session = DesktopState.Locked;
        var allowed = true;
        var job = Run(Plan(Start, Page), () => allowed);
        allowed = false;
        var result = await job.WaitAsync(TimeSpan.FromSeconds(4), TestContext.Current.CancellationToken);
        Assert.Equal(RunStatus.Cancelled, result.Status);
        Assert.Equal([Start], desktop.Actions);
        Assert.Equal("Changed", result.Events[^1].Message);
    }

    [Fact]
    public async Task Opted_in_wakes_serialize_within_window_and_revalidate_before_running()
    {
        var plan = Plan(Start);
        using (Journal.TryAcquire())
        {
            using var stop = new CancellationTokenSource();
            var queued = Engine.RunAsync(plan, () => true, null, stop.Token);
            stop.Cancel();
            Assert.Equal(RunStatus.Cancelled, (await queued).Status);
            Assert.Empty(desktop.Actions);
        }
        Task<AutomationRun> next;
        using (Journal.TryAcquire()) next = Run(plan);
        var result = await next.WaitAsync(TimeSpan.FromSeconds(4), TestContext.Current.CancellationToken);
        Assert.Contains(result.Events, e => e.Message == "WakeAuth.Queue");
        Assert.Equal(RunStatus.Completed, result.Status);
        Assert.Single(desktop.Actions);
    }

    [Fact]
    public void A_busy_history_list_cannot_prune_the_running_checkpoint()
    {
        var run = new AutomationRun(Guid.NewGuid(), Guid.NewGuid(), Guid.NewGuid(), DateTimeOffset.UtcNow,
            DateTimeOffset.UtcNow, RunMode.Scheduled, false);
        using var lease = Journal.TryAcquire();
        using var active = Journal.MarkRunning(run.Id);
        Journal.Save(run);
        for (var i = 1; i < 105; ++i)
            Journal.Save(run with { Id = Guid.NewGuid(), Started = run.Started.AddSeconds(i), Status = RunStatus.Completed });
        Assert.Equal(100, Journal.Read().Count);
        Assert.Single(Directory.GetFiles(Path.Combine(root.FullName, "automation", "runs"), $"*-{run.Id:N}.json"));
        Assert.False(Journal.Clear());
    }

    sealed class ClearVault : IAutomationVault
    {
        public byte[] Protect(byte[] plain) => plain.ToArray();
        public byte[] Unprotect(byte[] stored) => stored.ToArray();
    }

    sealed class FakeDesktop : IAutomationDesktop
    {
        public DesktopState Session = DesktopState.Ready;
        public DesktopState State => Session;
        public int Dispatches, RaceAt;
        public StepException? Failure;
        public readonly List<AutomationStep> Actions = [];
        public Task ExecuteAsync(AutomationStep step, CancellationToken stop)
        {
            if (++Dispatches == RaceAt) throw new StepException("SessionChanged");
            if (Failure is not null) throw Failure;
            Actions.Add(step);
            return Task.CompletedTask;
        }
    }

    public void Dispose() => root.Delete(true);
}
