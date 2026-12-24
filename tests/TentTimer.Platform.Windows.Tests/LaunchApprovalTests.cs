using TentTimer.Core;

namespace TentTimer.Platform.Windows.Tests;

// Read only. Production file/ACL verification runs, process creation is replaced by a counter.
public sealed class LaunchApprovalTests
{
    static string ProgramPath => Path.Combine(Environment.SystemDirectory, "whoami.exe");

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void Exact_identity_reaches_dispatch_only_after_revocation_check(bool background)
    {
        var approved = WindowsLaunchSecurity.Authorize(ProgramPath);
        var step = new AutomationStep { Target = ProgramPath, LaunchIdentity = approved, RunInBackground = background };
        var events = new List<string>();
        WindowsAutomation.DispatchLaunch(step, () => events.Add("checked"), file =>
        {
            Assert.Equal(approved, file.Identity);
            events.Add("dispatched");
        });
        Assert.Equal(["checked", "dispatched"], events);
        Assert.Throws<OperationCanceledException>(() => WindowsAutomation.DispatchLaunch(step,
            () => throw new OperationCanceledException(), _ => Assert.Fail("Revoked during verification")));
    }

    [Theory]
    [InlineData("missing")]
    [InlineData("file")]
    [InlineData("volume")]
    [InlineData("hash")]
    [InlineData("path")]
    public void Stale_approvals_never_dispatch(string change)
    {
        var original = WindowsLaunchSecurity.Authorize(ProgramPath);
        var stale = change switch
        {
            "file" => original with { FileId = original.FileId + 1 },
            "volume" => original with { VolumeSerialNumber = original.VolumeSerialNumber ^ 1 },
            "hash" => original with { Sha256 = new string('A', 64) },
            "path" => original with { CanonicalPath = Path.Combine(Environment.SystemDirectory, "notepad.exe") },
            _ => null
        };
        var step = new AutomationStep { Target = ProgramPath, LaunchIdentity = stale };
        var error = Assert.Throws<StepException>(() =>
            WindowsAutomation.DispatchLaunch(step, () => Assert.Fail("Invalid approval"), _ => Assert.Fail("Dispatched")));
        Assert.Equal("LaunchReview", error.Code);
    }

    [Fact]
    public void Reapproval_is_required_after_content_change_at_the_same_path()
    {
        // Shared temp directories can legitimately fail the ancestor ACL checks.
        // Create a fresh, per-user scratch folder and remove it even on assertion failure.
        var folder = Directory.CreateDirectory(Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
            $"TT-Approval-{Guid.NewGuid():N}"));
        try
        {
            // Dummy bytes deliberately contain no executable code.
            var target = Path.Combine(folder.FullName, "Fixture.exe");
            File.WriteAllText(target, "first revision");
            var first = WindowsLaunchSecurity.Authorize(target);
            File.WriteAllText(target, "second revision");
            var step = new AutomationStep { Target = target, LaunchIdentity = first };
            Assert.Throws<StepException>(() => WindowsAutomation.DispatchLaunch(step, () => { }, _ => Assert.Fail()));
            var updated = WindowsLaunchSecurity.Authorize(target);
            Assert.NotEqual(first.Sha256, updated.Sha256);
            var called = false;
            WindowsAutomation.DispatchLaunch(step with { LaunchIdentity = updated }, () => { }, _ => called = true);
            Assert.True(called);
            using var pin = WindowsLaunchSecurity.PinProfile(Path.Combine(folder.FullName, "presets.dat"), false);
        }
        finally { folder.Delete(true); }
    }

    [Fact]
    public void Adjacent_write_rights_are_unsafe_even_when_delete_is_denied()
    {
        Assert.True(WindowsLaunchSecurity.UnsafeAccess(2, true, false, false, directParent: true));
        Assert.False(WindowsLaunchSecurity.UnsafeAccess(2, true, false, true, directParent: true));
    }

    [Fact]
    public void Real_protection_and_fake_authority_refuse_an_old_encrypted_revision()
    {
        var folder = Directory.CreateTempSubdirectory("TT-Protected-");
        try
        {
            var authority = new MemoryAuthority();
            var store = new AutomationStore(folder.FullName, new WindowsAutomationVault(), authority);
            var saved = store.Save(new() { Options = new() { WakeEnabled = true, AllowLaunch = true } });
            var file = Path.Combine(folder.FullName, "automation", "presets.dat");
            var bytes = File.ReadAllBytes(file);
            store.Save(saved with { Options = new() });
            File.WriteAllBytes(file, bytes);
            var reopened = new AutomationStore(folder.FullName, new WindowsAutomationVault(), authority);
            Assert.Throws<InvalidDataException>(() => reopened.Load());
            reopened.Save(new(), reset: true);
            Assert.False(reopened.Load().Options.AllowLaunch);
        }
        finally { folder.Delete(true); }
    }
}
