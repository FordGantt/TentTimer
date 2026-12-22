using System.Xml.Linq;
using TentTimer.Core;
using TentTimer.Platform.Windows;

namespace TentTimer.Platform.Windows.Tests;

public class BrandMigrationTests
{
    const string Old = "NapPilot";
    const string Current = "TentTimer";
    const string Source = @"D:\Old release\NapPilot.exe";
    const string Target = @"C:\Apps\Portable\current\TentTimer.exe";
    const string Account = @"TesterPC\Tester";
    const string Sid = "S-1-5-21-100-200-300-1001";
    static readonly DateTimeOffset At = new(2026, 12, 21, 7, 40, 0, TimeSpan.FromHours(8));
    static readonly XNamespace Ns = "http://schemas.microsoft.com/windows/2004/02/mit/task";

    readonly Schedule weekly = new() { Name = "Wake", Action = PowerAction.Wake, Time = new(7, 40),
        WakePresetId = Guid.NewGuid(), Recurrence = Recurrence.Weekdays };
    readonly Schedule once = new() { Name = "Power", Action = PowerAction.Shutdown, Time = new(7, 40),
        Recurrence = Recurrence.Once(new DateOnly(2026, 12, 21)) };
    readonly FakeStore store = new();

    static string Name(Schedule plan) => $"{Old}-{plan.Id:N}";

    XElement Add(Schedule plan, bool enabled = true, string owner = Account, Action<XElement>? edit = null)
    {
        var xml = (plan.Recurrence.IsOnce
            ? TaskXml.Build(plan, At, Source, owner)
            : TaskXml.Build(plan, At.AddMinutes(30), Source, owner, At.AddDays(1))).Root!;
        var info = xml.Element(Ns + "RegistrationInfo")!;
        info.SetElementValue(Ns + "Author", Old);
        info.SetElementValue(Ns + "URI", @"\" + Name(plan));
        xml.Element(Ns + "Settings")!.SetElementValue(Ns + "Enabled", enabled ? null : false);
        edit?.Invoke(xml);
        store.Tasks.Add(Name(plan), new(xml.ToString(), enabled ? 3 : 1, enabled));
        return xml;
    }

    (int Tasks, bool Startup) Run() => WindowsBrandMigration.Migrate([weekly, once], Target, Account, Sid, store);

    [Fact]
    public void Keeps_weekly_retry_preset_one_shot_and_windows_disabled_state_without_creating_a_login_item()
    {
        var first = Add(weekly, owner: Sid);
        var second = Add(once, enabled: false);
        var unrelated = Add(weekly with { Id = Guid.NewGuid() });
        Assert.Equal((2, false), Run());
        Assert.Empty(store.Startup);
        Assert.Equal(3, store.Tasks.Count);
        Assert.Contains(store.Tasks.Values, t => t.Xml == unrelated.ToString());
        foreach (var (plan, source) in new[] { (weekly, first), (once, second) })
        {
            var key = TaskXml.TaskName(plan.Id);
            var task = store.Tasks[key];
            var xml = XElement.Parse(task.Xml);
            Assert.Equal(Current, xml.Descendants(Ns + "Author").Single().Value);
            Assert.Equal(@"\" + key, xml.Descendants(Ns + "URI").Single().Value);
            Assert.Equal(Target, xml.Descendants(Ns + "Command").Single().Value);
            Assert.Equal(source.Descendants(Ns + "Arguments").Single().Value, xml.Descendants(Ns + "Arguments").Single().Value);
            Assert.True(XNode.DeepEquals(source.Element(Ns + "Triggers"), xml.Element(Ns + "Triggers")));
            Assert.Equal(plan == weekly, task.Enabled);
            var report = TaskSchedulerBackend.ReadRegistration(plan, task.Xml, Target, Account, Sid,
                task.State, At.AddMinutes(30), 0);
            Assert.Equal(plan == weekly ? RegistrationState.Ready : RegistrationState.Disabled, report.State);
        }
        Assert.False(store.Overlap);
        var writes = store.Writes;
        Assert.Equal((0, false), Run());
        Assert.Equal(writes, store.Writes);
    }

    [Theory]
    [InlineData(2)]
    [InlineData(3)]
    [InlineData(6)]
    [InlineData(7)]
    [InlineData(null)]
    public void Restores_exact_startup_approval_before_publishing_run_command(int? marker)
    {
        var bytes = marker.HasValue ? new byte[] { (byte)marker, 0, 0, 0, 9, 7, 6, 5, 4, 3, 2, 1 } : null;
        store.Login(bytes);
        Assert.Equal((0, true), Run());
        Assert.Equal($"\"{Target}\" --tray", store.ReadStartup(Current, false));
        Assert.Equal(bytes, (byte[]?)store.ReadStartup(Current, true));
        Assert.Null(store.ReadStartup(Old, false));
        Assert.Null(store.ReadStartup(Old, true));
        Assert.False(store.Overlap);
        Assert.False(store.LostApproval);
        Assert.Equal((0, false), Run());
    }

    [Theory]
    [InlineData("UserId", "Other")]
    [InlineData("Author", "Unrelated")]
    [InlineData("Command", @"D:\Old release\OtherNapPilot.exe")]
    [InlineData("Command", "NapPilot.exe")]
    [InlineData("Arguments", "--run f6531651-b5d4-4376-9bf6-56991de83a11")]
    [InlineData("Arguments", "--run invalid")]
    [InlineData("RunLevel", "HighestAvailable")]
    [InlineData("LogonType", "Password")]
    public void Rejects_foreign_or_changed_registrations_before_any_writes(string field, string value)
    {
        Add(weekly);
        Add(once, edit: x => x.Descendants(Ns + field).Single().Value = value);
        Assert.Throws<InvalidOperationException>(() => Run());
        Assert.Equal(0, store.Writes);
    }

    [Theory]
    [InlineData("action")]
    [InlineData("stamp")]
    [InlineData("running")]
    [InlineData("conflict")]
    [InlineData("login")]
    [InlineData("approval")]
    [InlineData("command")]
    public void Does_not_replace_busy_or_ambiguous_tasks_or_startup_entries(string issue)
    {
        store.Login([3, 0, 0, 0]);
        Add(weekly);
        Add(once, edit: xml =>
        {
            if (issue == "action") xml.Element(Ns + "Actions")!.Add(new XElement(Ns + "Exec"));
            if (issue == "stamp") xml.Descendants(Ns + "Arguments").Single().Value = ScheduleTrigger.Arguments(once with { Time = new(9, 0) }, At);
        });
        if (issue == "running") store.Tasks[Name(once)] = store.Tasks[Name(once)] with { State = 4 };
        if (issue == "conflict") store.Tasks[TaskXml.TaskName(once.Id)] = store.Tasks[Name(once)];
        if (issue == "login") store.Startup[(Current, false)] = "Other.exe";
        if (issue == "approval") store.Startup[(Current, true)] = new byte[] { 7 };
        if (issue == "command") store.Startup[(Old, false)] = "\"C:\\other.exe\" --tray";
        Assert.Throws<InvalidOperationException>(() => Run());
        Assert.Equal(0, store.Writes);
    }

    [Theory]
    [InlineData("paused")]
    [InlineData("removed")]
    [InlineData("running")]
    public void Rollback_does_not_revert_a_concurrent_pause_deletion_or_run(string state)
    {
        Add(weekly);
        var old = Name(weekly);
        store.AfterStaging = () =>
        {
            if (state == "removed") store.Tasks.Remove(old);
            if (state == "paused") store.SetEnabled(old, false);
            if (state == "running") store.Tasks[old] = store.Tasks[old] with { State = 4 };
        };
        Assert.Throws<InvalidOperationException>(() => Run());
        Assert.Null(store.Read(TaskXml.TaskName(weekly.Id)));
        if (state == "removed") Assert.Null(store.Read(old));
        else Assert.Equal(state == "paused" ? 1 : 4, store.Tasks[old].State);
    }

    [Fact]
    public void Preserves_legacy_run_form_for_the_regular_reconciler_to_upgrade()
    {
        Add(once, edit: x => x.Descendants(Ns + "Arguments").Single().Value = $"--run {once.Id}");
        Assert.Equal((1, false), Run());
        var xml = XElement.Parse(store.Tasks[TaskXml.TaskName(once.Id)].Xml);
        Assert.Equal($"--run {once.Id}", xml.Descendants(Ns + "Arguments").Single().Value);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void Failure_at_each_write_restores_all_preexisting_registrations_and_disabled_login(bool afterWrite)
    {
        Add(weekly);
        Add(once);
        byte[] approval = [3, 0, 0, 0, 97];
        store.Login(approval);
        var original = store.Tasks.ToDictionary();
        // Two creations, four state changes, four startup writes and two deletions.
        store.FailAfterWrite = afterWrite;
        // A create-only call that reports a conflict never confers ownership of the target.
        for (var fail = afterWrite ? 3 : 1; fail <= 12; fail++)
        {
            store.FailAt = store.Writes + fail;
            Assert.Throws<InvalidOperationException>(() => Run());
            Assert.Equal(original.Count, store.Tasks.Count);
            foreach (var (name, task) in original) Assert.Equal(task, store.Tasks[name]);
            Assert.Equal(2, store.Startup.Count);
            Assert.Equal($"\"{Source}\" --tray", store.ReadStartup(Old, false));
            Assert.Equal(approval, (byte[]?)store.ReadStartup(Old, true));
            Assert.False(store.Overlap);
            Assert.False(store.LostApproval);
        }
    }

    sealed class FakeStore : IBrandMigrationStore
    {
        public Dictionary<string, RegisteredPlan> Tasks { get; } = [];
        public Dictionary<(string Name, bool Approval), object> Startup { get; } = [];
        public int FailAt { get; set; }
        public bool FailAfterWrite { get; set; }
        public Action? AfterStaging { get; set; }
        public int Writes { get; private set; }
        public bool Overlap { get; private set; }
        public bool LostApproval { get; private set; }
        byte[]? approvalBytes;

        public void Login(byte[]? approval)
        {
            Startup[(Old, false)] = $"\"{Source}\" --tray";
            if (approval != null) Startup[(Old, true)] = approvalBytes = approval;
        }

        void Write(Action write)
        {
            var fail = ++Writes == FailAt;
            if (fail && !FailAfterWrite) throw new IOException("Injected write failure");
            write();
            Overlap |= Startup.ContainsKey((Old, false)) && Startup.ContainsKey((Current, false));
            Overlap |= Tasks.Any(t => t.Key.StartsWith(Old + "-", StringComparison.Ordinal) && t.Value.Enabled &&
                Read(Current + t.Key[Old.Length..])?.Enabled == true);
            if (approvalBytes != null)
                foreach (var name in new[] { Old, Current })
                    LostApproval |= Startup.ContainsKey((name, false)) &&
                        !(ReadStartup(name, true) is byte[] actual && approvalBytes.SequenceEqual(actual));
            if (fail) throw new IOException("Injected readback failure");
        }

        public RegisteredPlan? Read(string name) => Tasks.GetValueOrDefault(name);

        public void CreateDisabled(string name, string xml)
        {
            Assert.Equal("false", XElement.Parse(xml).Element(Ns + "Settings")!.Element(Ns + "Enabled")!.Value);
            Write(() => Tasks.Add(name, new(xml, 1, false)));
            AfterStaging?.Invoke();
        }
        public void SetEnabled(string name, bool enabled) => Write(() =>
        {
            var xml = XElement.Parse(Tasks[name].Xml);
            xml.Element(Ns + "Settings")!.SetElementValue(Ns + "Enabled", enabled ? null : false);
            Tasks[name] = new(xml.ToString(), enabled ? 3 : 1, enabled);
        });
        public void Delete(string name) => Write(() => Tasks.Remove(name));
        public object? ReadStartup(string name, bool approval) => Startup.GetValueOrDefault((name, approval));
        public void WriteStartup(string name, bool approval, object? value) => Write(() =>
        {
            if (value == null) Startup.Remove((name, approval));
            else Startup[(name, approval)] = value;
        });
    }
}
