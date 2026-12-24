using TentTimer.Core;

namespace TentTimer.Platform.Mac.Tests;

/// <summary>Exercise the real editor, scheduler, JSON files and one-use state transitions.
/// All Keychain, launchd and power calls terminate at the test doubles below.</summary>
public sealed class ScheduleAuthorizationTests : IDisposable, IPowerController, IActivityPrompt, IWakeVerifier, IIdleTimeProvider
{
    readonly TempDir data = new();
    readonly FixedTime time = new(new DateTimeOffset(2026, 2, 4, 6, 0, 0, TimeSpan.Zero), TimeZoneInfo.Utc);
    readonly ListLog log = new();
    readonly Agent jobs = new();
    readonly Keychain keys = new();
    readonly Schedule plan = new() { Name = "Test", Action = PowerAction.Shutdown, Time = new(7, 0) };
    readonly List<PowerAction> requests = [];
    AppSettings settings = new() { DryRun = false, ReminderSeconds = 30 };
    AppSettings? disk;
    string profile = "/example";
    Func<PostponeDecision> answer = () => new(PostponeChoice.Proceed);
    int prompts;
    string PathName => Path.Combine(data.Path, "plans.json");
    JsonScheduleStore Store => new(PathName);

    public ScheduleAuthorizationTests() => disk = settings;
    public void Dispose() => data.Dispose();

    sealed class Keychain : IGrantStore
    {
        public readonly Dictionary<Guid, ScheduleGrant> Entries = [];
        public bool Fail;
        public ScheduleGrant? Read(Guid id) => Entries.GetValueOrDefault(id);
        public void Write(Guid id, ScheduleGrant? grant)
        {
            if (Fail) throw new IOException("Unavailable");
            if (grant is null) Entries.Remove(id);
            else Entries[id] = grant;
        }
    }

    sealed class Agent : ILaunchAgent
    {
        public bool Owner = true, Refuse;
        public ScheduleTrigger? Registered;
        public bool OwnsJob(Guid id, DateTimeOffset due) =>
            Owner && Registered?.ScheduleId == id && Registered?.Due == due;
        public void Register(Schedule schedule, DateTimeOffset due, string token)
        {
            if (Refuse) throw new InvalidOperationException("Registration refused");
            Registered = At(schedule, due, token);
        }
        public void Unregister(Guid id) => Registered = null;
    }

    static ScheduleTrigger At(Schedule schedule, DateTimeOffset due, string token)
    {
        var line = ScheduleTrigger.Arguments(schedule, due) + " --authorization " + token;
        Assert.True(ScheduleTrigger.TryParse(line.Split(' '), out var result));
        return result;
    }

    AuthorizedMacScheduler Backend() => new(jobs, keys, time, () => profile, () => settings, () => disk);
    ScheduleService Open() => new(Store, new JsonHistoryStore(Path.Combine(data.Path, "history.json")), Backend(), time, log);

    bool Run(ScheduleTrigger trigger) => new ScheduledRunner(Open(), this, this, () => settings.DryRun,
        log, this, this, settings.PauseForActiveUse, TimeSpan.FromSeconds(settings.IdleThresholdSeconds),
        reminderSeconds: settings.ReminderSeconds).Run(trigger);

    ScheduleTrigger Save(Schedule item)
    {
        Assert.Empty(Open().Save(item));
        var command = jobs.Registered!.Value;
        time.Now = command.Due!.Value;
        return command;
    }

    [Theory]
    [InlineData(PowerAction.Shutdown)]
    [InlineData(PowerAction.Restart)]
    [InlineData(PowerAction.Sleep)]
    [InlineData(PowerAction.Wake)]
    public void Approved_job_advances_once_and_old_authority_stays_spent_without_checkpoints(PowerAction action)
    {
        var first = Save(plan with { Action = action });
        Assert.True(Run(first));
        Assert.Equal([action], requests);
        var second = jobs.Registered!.Value;
        Assert.NotEqual(first.Authorization, second.Authorization);
        Assert.Equal(first.Due!.Value.AddDays(1), second.Due);
        File.Delete(Path.Combine(PathName + ".runs", $"{plan.Id:N}.json"));
        jobs.Registered = first;
        Assert.False(Run(first));
        Open().ArmAll();
        Assert.Equal(second, jobs.Registered);
        time.Now = second.Due!.Value;
        Assert.True(Run(second));
        Assert.Equal([action, action], requests);
    }

    [Theory]
    [InlineData("id")]
    [InlineData("action")]
    [InlineData("time")]
    [InlineData("profile")]
    [InlineData("settings")]
    [InlineData("token")]
    [InlineData("stamp")]
    [InlineData("launchd")]
    [InlineData("weekly")]
    [InlineData("bare")]
    [InlineData("due")]
    [InlineData("legacy")]
    [InlineData("future")]
    public void A_matching_public_stamp_alone_never_grants_a_run(string change)
    {
        var command = Save(plan);
        var edited = change switch
        {
            "action" => plan with { Action = PowerAction.Restart },
            "time" => plan with { Time = new(9, 42) },
            "id" => plan with { Id = Guid.NewGuid() },
            _ => plan
        };
        Store.Save([edited]);
        if (change == "profile") profile = "/other";
        if (change == "settings") disk = settings = settings with { ReminderSeconds = 0 };
        if (change == "launchd") jobs.Owner = false;
        if (change == "future") time.Now = time.Now.AddMinutes(-1);
        var at = command.Due!.Value;
        if (change == "due") at = at.AddSeconds(-5);
        var candidate = At(edited, at, command.Authorization!);
        jobs.Registered = candidate;
        candidate = change switch
        {
            "token" => candidate with { Authorization = new string('7', 64) },
            "stamp" => candidate with { Plan = new string('B', 64) },
            "weekly" => candidate with { Weekly = true },
            "bare" => new(plan.Id, null),
            "legacy" => candidate with { Authorization = null },
            _ => candidate
        };
        Assert.False(Run(candidate));
        Assert.Equal(0, prompts);
        Assert.Empty(requests);
        Assert.Equal(command.Authorization, keys.Entries[plan.Id].Token);
    }

    [Fact]
    public void Legacy_registration_needs_an_explicit_editor_save()
    {
        var service = Open();
        Store.Save([plan]);
        service.ArmAll();
        Assert.True(service.RequiresReview);
        Assert.Null(jobs.Registered);
        Assert.Empty(keys.Entries);
        Assert.Throws<InvalidOperationException>(() => service.SetEnabled(plan.Id, true));
        Assert.Empty(service.Save(plan));
        Assert.False(service.RequiresReview);
        var approved = jobs.Registered;
        service.ArmAll();
        Assert.Equal(approved, jobs.Registered);
        Assert.Single(keys.Entries);
    }

    [Fact]
    public void Pause_resume_and_deletion_invalidate_previous_commands()
    {
        var service = Open();
        Assert.Empty(service.Save(plan));
        var initial = jobs.Registered!.Value;
        Assert.Empty(service.SetEnabled(plan.Id, false));
        Assert.Null(jobs.Registered);
        Assert.Empty(service.SetEnabled(plan.Id, true));
        var resumed = jobs.Registered!.Value;
        time.Now = resumed.Due!.Value;
        Assert.False(Run(initial));
        service.Remove(plan.Id);
        Assert.Empty(keys.Entries);
        Store.Save([plan]);
        jobs.Registered = resumed;
        Assert.False(Run(resumed));
        Assert.Empty(requests);
    }

    [Fact]
    public void A_postponed_one_shot_survives_reopen_and_does_not_repeat()
    {
        var once = plan with { Recurrence = Recurrence.Once(DateOnly.FromDateTime(time.Now.UtcDateTime)) };
        var original = Save(once);
        time.Now = time.Now.AddSeconds(4);
        answer = () => new(PostponeChoice.Postpone, TimeSpan.FromMinutes(5));
        Assert.True(Run(original));
        var retry = jobs.Registered!.Value;
        Assert.NotEqual(original.Authorization, retry.Authorization);
        Assert.Equal(original.Due!.Value.AddMinutes(6), retry.Due);
        Assert.False(Run(original));
        Assert.Empty(requests);
        Open().ArmAll();
        Assert.Equal(retry, jobs.Registered);
        time.Now = retry.Due!.Value;
        answer = () => new(PostponeChoice.Proceed);
        Assert.True(Run(retry));
        Assert.False(Open().Find(once.Id)!.Enabled);
        Store.Save([once]);
        Assert.False(Run(retry));
        Assert.Equal([PowerAction.Shutdown], requests);
    }

    [Fact]
    public void Revocation_during_prompt_prevents_dispatch()
    {
        var trigger = Save(plan);
        answer = () => { keys.Entries.Clear(); return new(PostponeChoice.Proceed); };
        Assert.False(Run(trigger));
        Assert.Equal(1, prompts);
        Assert.Empty(requests);
    }

    [Fact]
    public void Changed_policy_during_prompt_fails_closed()
    {
        var trigger = Save(plan);
        answer = () => { disk = settings with { DryRun = true }; return new(PostponeChoice.Proceed); };
        Assert.Throws<InvalidOperationException>(() => Run(trigger));
        Assert.Empty(requests);
    }

    [Fact]
    public void Cannot_consume_without_protected_storage()
    {
        var trigger = Save(plan);
        keys.Fail = true;
        Assert.Throws<IOException>(() => Run(trigger));
        Assert.Empty(requests);
        Assert.Equal(trigger.Authorization, keys.Entries[plan.Id].Token);
    }

    [Fact]
    public void Rejected_registration_restores_the_last_authority()
    {
        var trigger = Save(plan);
        jobs.Refuse = true;
        Assert.Throws<InvalidOperationException>(() => Open().Save(plan with { Action = PowerAction.Restart }));
        Assert.Equal(plan.Action, Open().Find(plan.Id)!.Action);
        Assert.Equal(trigger.Authorization, keys.Entries[plan.Id].Token);
        jobs.Refuse = false;
        Assert.True(Run(trigger));
    }

    [Fact]
    public void Failed_persistence_restores_the_previous_job_and_grant()
    {
        Assert.Empty(Open().Save(plan));
        var first = jobs.Registered!.Value;
        var changed = plan with { Action = PowerAction.Restart };
        Assert.Throws<IOException>(() => Backend().Save(changed, plan, first.Due, true,
            () => throw new IOException("Fixture write rejected")));
        Assert.Equal(first, jobs.Registered);
        time.Now = first.Due!.Value;
        Assert.True(Run(first));
        Assert.Equal([PowerAction.Shutdown], requests);
    }

    [Fact]
    public void Late_and_cancelled_occurrences_are_spent_without_calling_power()
    {
        var initial = Save(plan);
        time.Now = time.Now.AddMinutes(10);
        Assert.True(Run(initial));
        Assert.Equal(RunOutcome.SkippedLate, Assert.Single(Open().History()).Outcome);
        var next = jobs.Registered!.Value;
        time.Now = next.Due!.Value;
        answer = () => new(PostponeChoice.CancelledForToday);
        Assert.True(Run(next));
        Assert.False(Run(next));
        Assert.Empty(requests);
        Assert.Equal(RunOutcome.CancelledForToday, Open().History().Last().Outcome);
    }

    [Fact]
    public void Startup_cannot_authorize_changes_but_cosmetic_preferences_keep_working()
    {
        Assert.Empty(Open().Save(plan));
        var issued = jobs.Registered;
        var service = Open();
        Store.Save([plan with { Action = PowerAction.Restart }]);
        service.ArmAll();
        Assert.True(service.RequiresReview);
        Assert.Equal(issued, jobs.Registered);
        Store.Save([plan]);
        settings = disk = settings with { Theme = "Dark", Language = "de" };
        service.ArmAll();
        Assert.False(service.RequiresReview);
        Assert.Equal(issued, jobs.Registered);
        Assert.False(AuthorizedMacScheduler.PolicyChanged(settings, settings with { Theme = "Light" }));
        Assert.True(AuthorizedMacScheduler.PolicyChanged(settings, settings with { DryRun = true }));
    }

    [Fact]
    public void Only_the_live_launchd_pid_counts()
    {
        Assert.True(MacScheduleBackend.HasPid("job = {\n\tpid = 132\n}", 132));
        Assert.False(MacScheduleBackend.HasPid("job = {\n\tpid = 1320\n}", 132));
        Assert.False(MacScheduleBackend.HasPid("job = {\n\t\tpid = 132\n}", 132));
        Assert.False(MacScheduleBackend.HasPid("\tpid = 132\n\tpid = 100", 132));
    }

    void IPowerController.Shutdown() => requests.Add(PowerAction.Shutdown);
    void IPowerController.Restart() => requests.Add(PowerAction.Restart);
    void IPowerController.Sleep() => requests.Add(PowerAction.Sleep);
    void IPowerController.Hibernate() => Assert.Fail();
    void IPowerController.TurnDisplayOn() => requests.Add(PowerAction.Wake);
    public WakeCheck Check(Guid id) => WakeCheck.WokeOnSchedule;
    public TimeSpan IdleTime => TimeSpan.FromHours(1);
    public PostponeDecision Ask(Schedule schedule, DateTimeOffset due, PowerReminder reminder)
    {
        prompts++;
        return answer();
    }
}
