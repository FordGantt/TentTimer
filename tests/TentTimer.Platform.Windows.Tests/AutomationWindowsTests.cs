using System.Text;
using System.Text.Json;
using System.Xml.Linq;
using TentTimer.Core;

namespace TentTimer.Platform.Windows.Tests;

public sealed class AutomationWindowsTests(ITestOutputHelper output)
{
    [Fact]
    public void Session_probe_is_read_only_and_never_infers_unlock_from_sign_in()
    {
        var state = WindowsSession.Current;
        var last = WindowsSession.LastSignIn;
        output.WriteLine($"Current session: {state}, sign-in time available: {last.HasValue}");
        Assert.True(Enum.IsDefined(state));
        if (last.HasValue) Assert.True(last <= DateTimeOffset.Now);
        if (state is DesktopState.Ready or DesktopState.Locked)
            Assert.True(Environment.UserInteractive);
    }

    [Fact]
    public void Protected_preset_store_roundtrips_with_current_user_and_rejects_corruption()
    {
        var dir = Directory.CreateTempSubdirectory("TentTimer-Vault-");
        try
        {
            var approval = new MemoryAuthority();
            var store = new AutomationStore(dir.FullName, new WindowsAutomationVault(), approval);
            var entry = new WakePreset
            {
                Name = "Sample", Steps = [new()
                {
                    Target = @"C:\Tools\Sample.exe", Arguments = "--local-example",
                    LaunchIdentity = new()
                    {
                        CanonicalPath = @"C:\Tools\Sample.exe", VolumeSerialNumber = 7, FileId = 11,
                        Sha256 = new string('A', 64)
                    }
                }]
            };
            var saved = store.Save(new AutomationConfig { Presets = [entry] });
            var file = Path.Combine(dir.FullName, "automation", "presets.dat");
            var bytes = File.ReadAllBytes(file);
            Assert.DoesNotContain("local-example", Encoding.UTF8.GetString(bytes));
            var reloaded = new AutomationStore(dir.FullName, new WindowsAutomationVault(), approval).Load();
            Assert.Equal(saved.Revision, reloaded.Revision);
            Assert.Equal(entry.Steps, Assert.Single(reloaded.Presets).Steps);
            bytes[bytes.Length / 2] ^= 1;
            File.WriteAllBytes(file, bytes);
            Assert.Throws<InvalidDataException>(() => store.Load());
        }
        finally { dir.Delete(true); }
    }

    [Fact]
    public void Encrypted_legacy_preset_keeps_its_id_and_does_not_grant_new_locked_session_access()
    {
        var dir = Directory.CreateTempSubdirectory("TentTimer-Upgrade-");
        try
        {
            var vault = new WindowsAutomationVault();
            var store = new AutomationStore(dir.FullName, vault, new MemoryAuthority());
            var folder = Directory.CreateDirectory(Path.Combine(dir.FullName, "automation"));
            var file = Path.Combine(folder.FullName, "presets.dat");
            var id = Guid.NewGuid();
            var original = $$"""
                {
                  "Version": 1,
                  "Revision": "{{Guid.NewGuid()}}",
                  "Options": {
                    "WakeEnabled": true, "AllowLaunch": true, "SafetyEnabled": true, "LockOnSuccess": true
                  },
                  "Presets": [{
                    "Id": "{{id}}", "Name": "Morning",
                    "Steps": [{ "Kind": "Launch", "Target": "C:\\Tools\\Sample.exe", "RunInBackground": true }]
                  }]
                }
                """;
            File.WriteAllBytes(file, vault.Protect(Encoding.UTF8.GetBytes(original)));
            var config = store.Load();
            var preset = Assert.Single(config.Presets);
            Assert.Equal(id, preset.Id);
            Assert.True(preset.RequiresReview);
            Assert.False(config.Options.WakeEnabled);
            Assert.False(config.Options.AllowLaunch);
            Assert.False(config.Options.WakeAuthentication);
            var step = Assert.Single(preset.Steps);
            Assert.Null(step.LaunchIdentity);
            Assert.Equal(SessionRequirement.PermissionMissing, WakeAccess.Classify(step, config.Options));
            Assert.False(step.RunInBackground);
            var reviewed = config.Options with { WakeEnabled = true, AllowLaunch = true, WakeAuthentication = true };
            Assert.Equal(SessionRequirement.Interactive, WakeAccess.Classify(step, reviewed));

            store.Save(config);
            using var saved = JsonDocument.Parse(vault.Unprotect(File.ReadAllBytes(file)));
            var options = saved.RootElement.GetProperty("Options");
            Assert.False(options.TryGetProperty("SafetyEnabled", out _));
            Assert.False(options.TryGetProperty("LockOnSuccess", out _));
            Assert.Equal(id, Assert.Single(store.Load().Presets).Id);
        }
        finally { dir.Delete(true); }
    }

    [Theory]
    [InlineData(0x00000001u, false, false, false, false)] // read data
    [InlineData(0x00000002u, false, false, false, true)]  // write file data
    [InlineData(0x00000002u, true, false, false, false)]   // add sibling file
    [InlineData(0x00000040u, true, false, false, true)]    // delete child
    [InlineData(0x40000000u, true, false, false, true)]    // generic write
    [InlineData(0x00000002u, false, true, false, false)]   // inherit-only ACE
    [InlineData(0x00000002u, false, false, true, false)]   // approved owner or system principal
    public void Launch_acl_allows_reads_and_trusted_writes_but_rejects_lower_trust_mutation(
        uint mask, bool directory, bool inheritOnly, bool trusted, bool unsafeAccess)
    {
        Assert.Equal(unsafeAccess, WindowsLaunchSecurity.UnsafeAccess(mask, directory, inheritOnly, trusted));
    }

    [Fact]
    public void Launch_identity_requires_the_same_path_file_and_digest()
    {
        var approved = new LaunchIdentity
        {
            CanonicalPath = @"C:\Apps\Sample.exe", VolumeSerialNumber = 7, FileId = 11,
            Sha256 = new string('A', 64)
        };
        Assert.True(WindowsLaunchSecurity.SameIdentity(approved,
            approved with { CanonicalPath = @"c:\apps\SAMPLE.exe" }));
        Assert.False(WindowsLaunchSecurity.SameIdentity(approved, approved with { FileId = 12 }));
        Assert.False(WindowsLaunchSecurity.SameIdentity(approved, approved with { Sha256 = new string('B', 64) }));
    }

    sealed class TestWindow : System.Windows.Forms.NativeWindow
    {
        public int Pings { get; private set; }

        protected override void WndProc(ref System.Windows.Forms.Message message)
        {
            if (message.Msg == 0) Pings++;
            base.WndProc(ref message);
        }
    }

    [Fact]
    public void Readiness_checks_the_window_even_when_the_host_is_a_console_process()
    {
        if (!OperatingSystem.IsWindows()) return;
        var test = new TestWindow();
        test.CreateHandle(new System.Windows.Forms.CreateParams { Parent = -3 }); // HWND_MESSAGE, never visible
        try
        {
            var before = test.Pings;
            Assert.Equal(ApplicationStatus.Running, WindowProbe.Status(test.Handle));
            Assert.Equal(before + 1, test.Pings);
        }
        finally { test.DestroyHandle(); }
    }

    static readonly RecorderApplication sample = new(@"C:\Apps\Sample.exe", 7, 100);

    [Theory]
    [InlineData(ApplicationStatus.Running, true)]
    [InlineData(ApplicationStatus.Minimized, true)]
    [InlineData(ApplicationStatus.Unknown, false)]
    [InlineData(ApplicationStatus.Unresponsive, false)]
    public void Wait_for_window_requires_a_responsive_target(ApplicationStatus state, bool ready)
    {
        var result = WindowsAutomation.SelectReadyWindow([(1, sample)], false, 0, (_, _) => state,
            TestContext.Current.CancellationToken);
        Assert.Equal(ready ? 1 : 0, result.Window);
        Assert.Equal(ready ? sample : null, result.App);
    }

    [Fact]
    public void A_hung_window_may_be_skipped_for_readiness_but_not_to_redirect_focus()
    {
        (nint Window, RecorderApplication App)[] windows = [(5, sample), (8, sample)];
        static ApplicationStatus State(nint hwnd, RecorderApplication app) =>
            hwnd == 5 ? ApplicationStatus.Unresponsive : ApplicationStatus.Running;
        Assert.Equal(8, WindowsAutomation.SelectReadyWindow(windows, false, 5, State,
            TestContext.Current.CancellationToken).Window);
        Assert.Equal(0, WindowsAutomation.SelectReadyWindow(windows, true, 5, State,
            TestContext.Current.CancellationToken).Window);
        Assert.Equal(8, WindowsAutomation.SelectReadyWindow(windows, true, 8, State,
            TestContext.Current.CancellationToken).Window);
        var error = Assert.Throws<StepException>(() =>
            WindowsAutomation.SelectReadyWindow(windows, true, 9, State, TestContext.Current.CancellationToken));
        Assert.Equal("Interaction.Ambiguous", error.Code);
    }

    [Fact]
    public void Cancellation_during_readiness_probe_discards_the_result_and_stops_polling()
    {
        using var source = new CancellationTokenSource();
        var probes = 0;
        Assert.Throws<OperationCanceledException>(() => WindowsAutomation.SelectReadyWindow(
            [(1, sample), (2, sample)], false, 0, (_, _) =>
            {
                probes++;
                source.Cancel();
                return ApplicationStatus.Running;
            }, source.Token));
        Assert.Equal(1, probes);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Task_contains_only_schedule_reference_and_time_and_does_not_request_elevation(bool weekly)
    {
        XNamespace ns = "http://schemas.microsoft.com/windows/2004/02/mit/task";
        var due = new DateTimeOffset(2026, 12, 21, 7, 0, 0, TimeSpan.FromHours(8));
        var schedule = new Schedule { Action = PowerAction.Wake, WakePresetId = Guid.NewGuid(), Name = "Wake",
            Time = new(7, 0), Recurrence = weekly ? Recurrence.Weekdays : Recurrence.Once(new(2026, 12, 21)) };
        var xml = TaskXml.Build(schedule, due, @"C:\App\TentTimer.exe", "PC\\example");
        string Field(string key) => xml.Descendants(ns + key).Single().Value;
        Assert.Equal("InteractiveToken", Field("LogonType"));
        Assert.Equal("LeastPrivilege", Field("RunLevel"));
        Assert.Equal("IgnoreNew", Field("MultipleInstancesPolicy"));
        Assert.Equal("PT35M", Field("ExecutionTimeLimit"));
        Assert.Equal(ScheduleTrigger.Arguments(schedule, due, weekly), Field("Arguments"));
        Assert.True(ScheduleTrigger.TryParse(Field("Arguments").Split(' '), out var trigger));
        Assert.Equal(weekly, trigger.Weekly);
        Assert.True(trigger.Matches(schedule));
        Assert.False((trigger with { Weekly = !weekly }).Matches(schedule));
        Assert.DoesNotContain(schedule.WakePresetId.Value.ToString(), xml.ToString());
    }
}
