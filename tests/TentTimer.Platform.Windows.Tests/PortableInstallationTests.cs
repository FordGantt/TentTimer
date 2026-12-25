using System.Xml.Linq;
using TentTimer.Core;
using TentTimer.Platform.Windows;

namespace TentTimer.Platform.Windows.Tests;

// Real Windows Shell links in a private directory. No live Run key, scheduler, desktop or power actions.
public sealed class PortableInstallationTests : IDisposable, ILog
{
    const string Product = "TentTimer";
    const string User = @"TestPC\Owner";
    const string Manifest = """
        <package xmlns="urn:test"><metadata><id>TentTimer</id>
        <shortcutAumid>velopack.TentTimer</shortcutAumid></metadata></package>
        """;
    readonly DirectoryInfo sandbox = Directory.CreateTempSubdirectory("tt-move-");
    readonly List<string> log = [];
    string Old => Path.Combine(sandbox.FullName, "Old Portable");
    string Current => Path.Combine(sandbox.FullName, "移动后 Portable");
    string Links => Path.Combine(sandbox.FullName, "Links");
    static string Launcher(string dir) => Path.Combine(dir, Product + ".exe");
    static string Resources(string dir) => Path.Combine(dir, "Resources");
    static string Host(string dir) => Launcher(Path.Combine(Resources(dir), "current"));
    static string Link(string dir) => Path.Combine(dir, Product + ".lnk");
    void ILog.Write(string message) => log.Add(message);
    public void Dispose() => sandbox.Delete(true);

    public PortableInstallationTests()
    {
        Directory.CreateDirectory(Links);
        Directory.CreateDirectory(Path.GetDirectoryName(Host(Old))!);
        foreach (var file in new[] { Host(Old), Launcher(Old), Path.Combine(Resources(Old), ".portable"),
            Path.Combine(Resources(Old), "Update.exe") }) File.WriteAllText(file, "");
        File.WriteAllText(Path.Combine(Resources(Old), "current", "sq.version"), Manifest);
    }

    PortableInstallation Move()
    {
        Directory.Move(Old, Current);
        return Assert.IsType<PortableInstallation>(PortableInstallation.Detect(Host(Current), this));
    }

    [Theory]
    [InlineData("Update.exe")]
    [InlineData(".portable")]
    [InlineData(@"current\sq.version")]
    [InlineData(@"current\TentTimer.exe")]
    [InlineData(@"..\TentTimer.exe")]
    public void Rejects_installed_or_incomplete_layouts(string missing)
    {
        File.Delete(Path.GetFullPath(Path.Combine(Resources(Old), missing)));
        Assert.Null(PortableInstallation.Detect(Host(Old), this));
    }

    [Theory]
    [InlineData("<incomplete>")]
    [InlineData("<package><metadata><id>Other</id></metadata></package>")]
    [InlineData("<package><metadata><id>TentTimer</id><shortcutAumid>Other</shortcutAumid></metadata></package>")]
    public void Rejects_foreign_or_damaged_manifest(string xml)
    {
        File.WriteAllText(Path.Combine(Resources(Old), "current", "sq.version"), xml);
        Assert.Null(PortableInstallation.Detect(Host(Old), this));
    }

    [Fact]
    public void Supports_the_original_portable_layout()
    {
        File.Move(Launcher(Old), Launcher(Resources(Old)));
        Directory.Move(Resources(Old), Current);
        var app = PortableInstallation.Detect(Launcher(Path.Combine(Current, "current")), this);
        Assert.Equal(Launcher(Current), app?.Launcher);
    }

    [Theory]
    [InlineData(true, "")]
    [InlineData(false, "")]
    [InlineData(true, "--tray")]
    public void Repairs_real_shortcut_after_move_then_leaves_it_byte_identical(bool innerHost, string arguments)
    {
        var path = Link(Links);
        var before = new PortableShortcut.Entry(innerHost ? Host(Old) : Launcher(Old), Old, Host(Old), 1, arguments,
            innerHost ? PortableInstallation.AppId : "");
        using (var shell = new PortableShortcut()) shell.Save(path, before);
        var app = Move();
        app.RepairShortcuts([Links, Links]);
        Assert.Equal(["Portable: repaired shortcut"], log);
        using (var shell = new PortableShortcut())
            Assert.Equal(new(Launcher(Current), Current, Launcher(Current), 0, arguments, PortableInstallation.AppId),
                shell.Load(path));
        var bytes = File.ReadAllBytes(path);
        var written = File.GetLastWriteTimeUtc(path);
        app.RepairShortcuts([Links]);
        Assert.Single(log);
        Assert.Equal(bytes, File.ReadAllBytes(path));
        Assert.Equal(written, File.GetLastWriteTimeUtc(path));
        Assert.Single(Directory.GetFiles(Links));
    }

    [Fact]
    public void Fixes_blank_icon_and_app_id_even_when_windows_already_retargeted_the_link()
    {
        var app = Move();
        using (var shell = new PortableShortcut())
            shell.Save(Link(Links), new(Launcher(Current), Old, "", 0, "", ""));
        app.RepairShortcuts([Links]);
        Assert.Equal(["Portable: repaired shortcut"], log);
        using var check = new PortableShortcut();
        Assert.Equal(new(Launcher(Current), Current, Launcher(Current), 0, "", PortableInstallation.AppId),
            check.Load(Link(Links)));
    }

    [Fact]
    public void Skips_deleted_corrupt_foreign_custom_and_other_live_installations()
    {
        var app = Move();
        app.RepairShortcuts([Links]);
        Assert.Empty(Directory.GetFiles(Links));
        Directory.CreateDirectory(Old);
        File.WriteAllText(Launcher(Old), "");
        File.WriteAllText(Link(Links), new string('?', 200));
        var other = new PortableShortcut.Entry(Launcher(Old), Old, Launcher(Old), 0, "", "");
        var entries = new[] { other, other with { Target = Host(Old), AppId = "Foreign" },
            other with { Target = Host(Old), Arguments = "--run unexpected" },
            other with { Target = Path.Combine(Old, "Other.exe") } };
        for (var i = 0; i < entries.Length; ++i)
        {
            using var shell = new PortableShortcut();
            shell.Save(Path.Combine(Links, $"TentTimer ({i}).lnk"), entries[i]);
        }
        var before = Directory.GetFiles(Links).ToDictionary(name => name, File.ReadAllBytes);
        app.RepairShortcuts([Links]);
        Assert.Equal(before.Count, Directory.GetFiles(Links).Length);
        foreach (var pair in before) Assert.Equal(pair.Value, File.ReadAllBytes(pair.Key));
    }

    [Fact]
    public void Repairs_only_the_existing_tray_command_without_enabling_or_recreating_it()
    {
        var app = Move();
        var command = WindowsLoginItem.StartupCommand(Host(Old));
        var writes = 0;
        void Save(string value) { command = value; writes++; }
        app.RepairStartup(() => command, Save);
        Assert.Equal(WindowsLoginItem.StartupCommand(Host(Current)), command);
        app.RepairStartup(() => command, Save);
        app.RepairStartup(() => null, Save);
        app.RepairStartup(() => $"\"{Host(Old)}\" --other", Save);
        app.RepairStartup(() => WindowsLoginItem.StartupCommand(@"\\server\share\TentTimer.exe"), Save);
        app.RepairStartup(() => WindowsLoginItem.StartupCommand(@"relative\TentTimer.exe"), Save);
        var reads = 0;
        app.RepairStartup(() => ++reads == 1 ? WindowsLoginItem.StartupCommand(Host(Old)) : null, Save);
        Directory.CreateDirectory(Old);
        File.WriteAllText(Launcher(Old), "");
        app.RepairStartup(() => WindowsLoginItem.StartupCommand(Launcher(Old)), Save);
        Assert.Equal(1, writes);
    }

    static readonly XNamespace Ns = TaskXml.Ns;
    static readonly DateTimeOffset At = new(2026, 12, 28, 7, 0, 0, TimeSpan.FromHours(8));

    [Fact]
    public void Does_not_take_over_a_live_installation_or_accept_an_unsaved_task_update()
    {
        var plan = new Schedule { Name = "Wake", Action = PowerAction.Wake, Time = new(7, 0), Recurrence = Recurrence.Weekdays };
        var xml = TaskXml.Build(plan, At, Host(Old), User);
        var task = new RegisteredPlan(xml.ToString(), 3, true);
        var app = Move();
        Directory.CreateDirectory(Path.GetDirectoryName(Host(Old))!);
        File.WriteAllText(Host(Old), "");
        var writes = 0;
        bool Attempt() => TaskSchedulerBackend.TryRelocateTask(plan, task, app, User, null, _ => task, (_, _, _) => writes++);
        Assert.False(Attempt());
        Assert.Equal(0, writes);
        File.Delete(Host(Old));
        Assert.Throws<InvalidOperationException>(() => Attempt());
        Assert.Equal(1, writes);
    }

    [Theory]
    [InlineData(PowerAction.Wake, true, false)]
    [InlineData(PowerAction.Sleep, true, true)]
    [InlineData(PowerAction.Restart, false, true)]
    [InlineData(PowerAction.Shutdown, false, false)]
    public void Changes_only_the_command_preserving_deferred_and_paused_plans(PowerAction action, bool enabled, bool once)
    {
        var plan = new Schedule { Name = "Morning", Action = action, Time = new(7, 0),
            Recurrence = once ? Recurrence.Once(new(2026, 12, 28)) : Recurrence.Weekdays,
            WakePresetId = action == PowerAction.Wake ? Guid.NewGuid() : null };
        var xml = TaskXml.Build(plan, At, Host(Old), User, once ? null : At.AddDays(1));
        if (!enabled) xml.Root!.Element(Ns + "Settings")!.SetElementValue(Ns + "Enabled", false);
        var saved = new RegisteredPlan(xml.ToString(), enabled ? 3 : 1, enabled);
        var app = Move();
        var writes = 0;
        Assert.True(TaskSchedulerBackend.TryRelocateTask(plan, saved, app, User, null, _ => saved, (name, value, active) =>
        {
            Assert.Equal(TaskXml.TaskName(plan.Id), name);
            Assert.Equal(enabled, active);
            saved = saved with { Xml = value };
            writes++;
        }));
        Assert.False(TaskSchedulerBackend.TryRelocateTask(plan, saved, app, User, null, _ => saved, (_, _, _) => writes++));
        Assert.Equal(1, writes);
        xml.Descendants(Ns + "Command").Single().Value = app.Host;
        Assert.Equal(xml.ToString(), saved.Xml);
        var check = TaskSchedulerBackend.ReadRegistration(plan, saved.Xml, app.Host, User, null, saved.State, At, 0);
        Assert.Equal(enabled ? RegistrationState.Ready : RegistrationState.Disabled, check.State);
    }

    [Theory]
    [InlineData("running")]
    [InlineData("changed")]
    [InlineData("owner")]
    [InlineData("action")]
    [InlineData("arguments")]
    [InlineData("elevated")]
    public void Does_not_retarget_running_changed_or_unverifiable_tasks(string reason)
    {
        var plan = new Schedule { Name = "Plan", Time = new(7, 0), Action = PowerAction.Sleep, Recurrence = Recurrence.Weekdays };
        var xml = TaskXml.Build(plan, At, Host(Old), reason == "owner" ? "other" : User);
        if (reason == "arguments") xml.Descendants(Ns + "Arguments").Single().Value = $"--run {plan.Id:D}";
        if (reason == "elevated") xml.Descendants(Ns + "RunLevel").Single().Value = "HighestAvailable";
        if (reason == "action") plan = plan with { Action = PowerAction.Restart };
        var task = new RegisteredPlan(xml.ToString(), reason == "running" ? 4 : 3, true);
        var app = Move();
        var writes = 0;
        Assert.ThrowsAny<Exception>(() => TaskSchedulerBackend.TryRelocateTask(plan, task, app, User, null,
            _ => reason == "changed" ? null : task, (_, _, _) => writes++));
        Assert.Equal(0, writes);
    }
}
