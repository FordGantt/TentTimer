using TentTimer.Core;

namespace TentTimer.Core.Tests;

public sealed class ShutdownAuditTests : IDisposable
{
    sealed class FakeClock : TimeProvider
    {
        public DateTimeOffset Now = new(2026, 12, 20, 12, 0, 0, TimeSpan.Zero);
        public override DateTimeOffset GetUtcNow() => Now;
    }

    sealed class FakeCapture : IApplicationSnapshot
    {
        internal int Calls;
        internal bool Throw;
        internal Action? DuringScan;
        public ApplicationSnapshot Capture(IReadOnlySet<string> ignored)
        {
            Calls++;
            DuringScan?.Invoke();
            if (Throw) throw new IOException("sensitive file path");
            return new([
                new("Example App", "Editor", ApplicationStatus.Running, [1, 2, 3]),
                new("Same app", "editor.EXE", ApplicationStatus.Minimized),
                new("Hidden", "ignored.exe", ApplicationStatus.Unresponsive),
                new("Other App", "Helper.exe", ApplicationStatus.Unknown),
            ]);
        }
    }

    sealed class Diagnostic : ILog
    {
        public readonly List<string> Entries = [];
        public void Write(string message) => Entries.Add(message);
    }

    readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("TentTimer-Audit-");
    readonly FakeClock clock = new();
    readonly FakeCapture source = new();
    readonly Diagnostic log = new();
    readonly ShutdownArchive archive;
    readonly ShutdownAuditService service;
    readonly Schedule plan = new() { Name = "Night 1", Action = PowerAction.Restart };

    public ShutdownAuditTests()
    {
        archive = new(folder.FullName, clock);
        service = new(archive, source, log, clock);
    }

    public void Dispose() => folder.Delete(recursive: true);

    void Enable() => archive.SaveOptions(new()
    {
        Detect = true, RemindAtSignIn = true, RemindAfterResume = true, Ignore = ["IgNoReD"],
    });

    Action<bool>? Begin(Schedule? schedule = null, RunOutcome outcome = RunOutcome.Done)
    {
        var item = schedule ?? plan;
        return service.BeforePower(item, new RunRecord
        {
            ScheduleId = item.Id, Action = item.Action, Outcome = outcome, ScheduledFor = clock.Now.AddSeconds(-5)
        });
    }

    [Fact]
    public void Off_has_no_storage_no_scan_and_dependents_are_inactive()
    {
        Assert.False(archive.Options().Detect);
        Assert.Null(Begin());
        Assert.Empty(folder.EnumerateFileSystemInfos());
        Enable();
        var previous = archive.Options();
        archive.SaveOptions(previous with { Detect = false });
        Assert.False(archive.Options().RemindAtSignIn);
        Assert.False(archive.Options().RemindAfterResume);
        Assert.Null(Begin());
        Assert.Equal(0, source.Calls);
    }

    [Fact]
    public void Only_real_power_requests_can_enumerate_anything()
    {
        Enable();
        Assert.Null(Begin(plan with { Action = PowerAction.Wake }));
        Assert.Null(Begin(plan with { Action = PowerAction.Sleep }));
        Assert.Null(Begin(outcome: RunOutcome.CancelledForToday));
        Assert.Null(Begin(outcome: RunOutcome.Postponed));
        Assert.Null(Begin(outcome: RunOutcome.SkippedLate));
        Assert.Empty(archive.History());
        Assert.Null(Begin(outcome: RunOutcome.DryRun));
        Assert.Equal(0, source.Calls);
        var simulation = Assert.Single(archive.History());
        Assert.Equal(ShutdownRequest.Simulated, simulation.Result);
        Assert.Empty(simulation.Snapshot.Applications);
        Assert.Null(archive.ForReminder(ShutdownReminder.Resume));
    }

    [Fact]
    public void Concurrent_exclusions_or_disabling_take_effect_before_persistence()
    {
        Enable();
        source.DuringScan = () => archive.SaveOptions(archive.Options() with { Ignore = ["ignored", "Editor.exe"] });
        var complete = Begin();
        Assert.Equal("Helper.exe", Assert.Single(Assert.Single(archive.History()).Snapshot.Applications).Process);
        complete!(true);
        Assert.Equal("Helper.exe", Assert.Single(Assert.Single(archive.History()).Snapshot.Applications).Process);
        source.DuringScan = () => archive.SaveOptions(archive.Options() with { Detect = false });
        Assert.Null(Begin());
        Assert.Single(archive.History());
    }

    [Fact]
    public void Before_and_after_request_are_distinct_and_duplicate_completion_is_inert()
    {
        Enable();
        var complete = Begin();
        Assert.NotNull(complete);
        var started = Assert.Single(archive.History());
        Assert.Equal(ShutdownRequest.Started, started.Result);
        Assert.Equal(clock.Now, started.DetectedAt);
        Assert.Equal(clock.Now.AddSeconds(-5), started.ScheduledFor);
        Assert.Equal(plan.Id, started.ScheduleId);
        Assert.Equal(plan.Action, started.Action);
        Assert.Equal(plan.Name, started.TaskName);
        Assert.Collection(started.Snapshot.Applications,
            editor =>
            {
                Assert.Equal("Editor.exe", editor.Process);
                Assert.Equal(ApplicationStatus.Running, editor.Status);
                Assert.Equal(new byte[] { 1, 2, 3 }, editor.IconPng);
            },
            helper => Assert.Equal("Helper.exe", helper.Process));
        complete(true);
        complete(false);
        var persisted = new ShutdownArchive(folder.FullName, clock);
        Assert.Equal(ShutdownRequest.Accepted, Assert.Single(persisted.History()).Result);
        Assert.Equal(1, source.Calls);
    }

    [Fact]
    public void Denied_snapshot_or_power_request_is_reported_without_leaking_errors()
    {
        Enable();
        source.Throw = true;
        Begin(plan with { Action = PowerAction.Shutdown })!(false);
        var denied = Assert.Single(archive.History());
        Assert.True(denied.Snapshot.Incomplete);
        Assert.Equal(PowerAction.Shutdown, denied.Action);
        Assert.Equal(ShutdownRequest.Failed, denied.Result);
        Assert.DoesNotContain("sensitive", Assert.Single(log.Entries));
        Assert.Null(archive.ForReminder(ShutdownReminder.Resume));
    }

    [Fact]
    public void No_repeat_after_same_session_restart_unlock_or_second_signal()
    {
        Enable();
        Begin()!(true);
        Assert.Null(archive.ForReminder(ShutdownReminder.SignIn, clock.Now.AddMinutes(-1)));
        Assert.Null(archive.ForReminder(ShutdownReminder.SignIn));
        var candidate = archive.ForReminder(ShutdownReminder.SignIn, clock.Now.AddMinutes(1));
        Assert.NotNull(candidate);
        archive.MarkPresented(candidate);
        Assert.Null(archive.ForReminder(ShutdownReminder.SignIn, clock.Now.AddDays(1)));
        Assert.Null(new ShutdownArchive(folder.FullName, clock).ForReminder(ShutdownReminder.Resume));

        clock.Now = clock.Now.AddDays(1);
        Begin()!(true);
        var next = archive.ForReminder(ShutdownReminder.Resume);
        Assert.NotNull(next);
        Assert.NotEqual(candidate.Id, next.Id);
        archive.MarkPresented(next);
        archive.Delete(next);
        Assert.Null(archive.ForReminder(ShutdownReminder.Resume));
    }

    [Fact]
    public void The_two_signals_can_be_enabled_independently()
    {
        Enable();
        Begin()!(true);
        var later = clock.Now.AddHours(1);
        var options = archive.Options();
        archive.SaveOptions(options with { RemindAtSignIn = false });
        Assert.NotNull(archive.ForReminder(ShutdownReminder.Resume));
        Assert.Null(archive.ForReminder(ShutdownReminder.SignIn, later));
        archive.SaveOptions(options with { RemindAfterResume = false });
        Assert.Null(archive.ForReminder(ShutdownReminder.Resume));
        Assert.NotNull(archive.ForReminder(ShutdownReminder.SignIn, later));
    }

    [Fact]
    public void Filters_use_local_date_and_app_or_process_and_retention_trims_disk()
    {
        Enable();
        Begin()!(true);
        var day = DateOnly.FromDateTime(clock.Now.LocalDateTime);
        clock.Now = clock.Now.AddDays(2);
        Begin()!(true);
        Assert.Single(archive.History(day, "EXAMPLE"));
        Assert.Single(archive.History(day, "eDiTor.EXE"));
        Assert.Empty(archive.History(day, "ignored"));
        Assert.Equal(2, archive.History().Count());
        archive.SaveOptions(archive.Options() with { RetentionDays = 1 });
        Assert.Single(archive.History());
        Assert.Empty(archive.History(day));
        Assert.Single(folder.EnumerateFiles("entry-*.json", SearchOption.AllDirectories));
        clock.Now = clock.Now.AddHours(25);
        archive.Prune();
        Assert.Empty(folder.EnumerateFiles("entry-*.json", SearchOption.AllDirectories));
    }

    [Fact]
    public void Delete_and_clear_never_recreate_records_or_modify_preferences()
    {
        Enable();
        var done = Begin();
        var a = Assert.Single(archive.History());
        archive.Delete(a);
        done!(true);
        Assert.Empty(archive.History());
        Begin()!(true);
        clock.Now = clock.Now.AddMinutes(5);
        var pending = Begin();
        archive.Clear();
        pending!(false);
        Assert.Empty(archive.History());
        Assert.True(archive.Options().Detect);
        Assert.Empty(folder.EnumerateFiles("*.tmp", SearchOption.AllDirectories));
    }

    [Fact]
    public void Options_exclude_paths_ignore_case_bound_values_and_fail_closed_if_corrupted()
    {
        Assert.True(ShutdownAuditOptions.TryParseIgnore(@"  ""C:\Work\Allowed App.exe""；ALLOWED APP, runner;foo.exe，RUNNER.exe", out var ignored));
        Assert.False(ShutdownAuditOptions.TryParseIgnore("odd*.exe", out _));
        Assert.Equal(["Allowed App.exe", "runner.exe", "foo.exe"], ignored);
        archive.SaveOptions(new() { Detect = true, Ignore = ignored, RetentionDays = int.MaxValue });
        Assert.Equal(365, archive.Options().RetentionDays);
        var file = Assert.Single(folder.EnumerateFiles("options.json", SearchOption.AllDirectories));
        Assert.DoesNotContain("Work", File.ReadAllText(file.FullName));
        File.WriteAllText(file.FullName, "{\"Detect\":true,");
        Assert.False(archive.Options(out var damaged).Detect);
        Assert.True(damaged);
        Assert.Null(Begin());
        Assert.Equal(0, source.Calls);
    }

    [Fact]
    public void Corrupted_options_dont_expire_longer_retention_and_clear_covers_interrupted_writes()
    {
        Enable();
        archive.SaveOptions(archive.Options() with { RetentionDays = 120 });
        Begin()!(true);
        clock.Now = clock.Now.AddDays(90);
        var file = Assert.Single(folder.EnumerateFiles("options.json", SearchOption.AllDirectories));
        var record = Assert.Single(folder.EnumerateFiles("entry-*.json", SearchOption.AllDirectories));
        File.WriteAllText(file.FullName, "damaged");
        File.Copy(record.FullName, record.FullName + ".tmp");
        var unrelated = Path.Combine(file.DirectoryName!, "entry-manual.json.tmp");
        File.WriteAllText(unrelated, "unrelated");
        archive.Prune();
        Assert.Single(archive.History());
        archive.Clear();
        Assert.False(File.Exists(record.FullName + ".tmp"));
        Assert.True(File.Exists(unrelated));
        Assert.True(File.Exists(file.FullName));
        Assert.Empty(archive.History());
    }

    [Fact]
    public void Corrupted_records_are_skipped_and_missing_disk_access_cannot_block_power()
    {
        Enable();
        Begin()!(true);
        var file = Assert.Single(folder.EnumerateFiles("entry-*.json", SearchOption.AllDirectories));
        File.WriteAllText(file.FullName, "{\"Snapshot\":null}");
        clock.Now = clock.Now.AddMinutes(1);
        Begin()!(true);
        Assert.Single(archive.History());
        File.WriteAllText(file.FullName, "invalid");
        Assert.Single(archive.History());

        var gate = Assert.Single(folder.EnumerateFiles("write.lock", SearchOption.AllDirectories));
        using var lockFile = gate.Open(FileMode.Open, FileAccess.ReadWrite, FileShare.None);
        Assert.Null(Begin());
        Assert.Contains("failed", Assert.Single(log.Entries));
    }
}
