using System.Security.AccessControl;
using System.Security.Principal;
using TentTimer.Core;

namespace TentTimer.Platform.Windows.Tests;

public sealed class SharedLaunchAccessTests
{
    const uint Modify = (uint)(FileSystemRights.Modify | FileSystemRights.Synchronize);
    static readonly SecurityIdentifier Authenticated = new(WellKnownSidType.AuthenticatedUserSid, null);
    static readonly SecurityIdentifier World = new(WellKnownSidType.WorldSid, null);
    static readonly SecurityIdentifier Extra = new("S-1-4-123-456");

    [Theory]
    [InlineData("S-1-1-0", Modify)] // Everyone
    [InlineData("S-1-5-32-545", Modify)] // Users
    [InlineData("S-1-5-21-123-123-123-1001", 2u)]
    [InlineData("S-1-5-11", Modify | 0x40000u)] // write DACL
    [InlineData("S-1-5-11", Modify | 0x80000u)] // take ownership
    [InlineData("S-1-5-11", 0x1F01FFu)] // Full control
    [InlineData("S-1-5-11", 0x10000000u)] // generic all
    public void Other_accounts_and_permission_changes_are_not_covered(string sid, uint mask)
    {
        var access = new SharedLaunchAccess();
        access.BeginObject(directory: true);
        Assert.True(access.Allow(Authenticated, Modify));
        Assert.False(access.Allow(new SecurityIdentifier(sid), mask));
    }

    [Fact]
    public void Additional_grant_must_fit_the_same_objects_authenticated_rights()
    {
        var access = new SharedLaunchAccess();
        access.BeginObject(directory: true);
        Assert.True(access.Allow(Authenticated, Modify));
        Assert.True(access.EndObject());
        var rootOnly = access.Fingerprint();
        access.BeginObject(directory: true);
        Assert.False(access.Allow(Extra, 0x110156)); // delete-child is not in Modify
        access.Deny(World, 0x40);
        Assert.True(access.Allow(Extra, 0x110156));
        Assert.False(access.EndObject()); // parent grant does not transfer
        Assert.True(access.Allow(Authenticated, Modify));
        Assert.True(access.EndObject());
        Assert.NotEqual(rootOnly, access.Fingerprint());
        access.BeginObject(directory: false);
        Assert.True(access.Allow(Extra, 0x110156));
        Assert.True(access.Allow(Authenticated, 2));
        Assert.False(access.EndObject());
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Shared_launch_requires_review_but_never_relaxes_preset_storage(bool background)
    {
        // Only a disposable directory with inert bytes. No real program, user ACL or dispatch.
        var folder = Directory.CreateDirectory(Path.Combine(
            Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), $"TT-Shared-{Guid.NewGuid():N}"));
        try
        {
            var target = Path.Combine(folder.FullName, "Fixture.exe");
            File.WriteAllText(target, "test data");
            var original = WindowsLaunchSecurity.Authorize(target);
            Assert.Null(original.SharedAccessHash);
            var step = new AutomationStep { Target = target, LaunchIdentity = original, RunInBackground = background };
            var acl = folder.GetAccessControl();
            acl.AddAccessRule(new FileSystemAccessRule(Authenticated, FileSystemRights.Modify,
                InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit, PropagationFlags.None, AccessControlType.Allow));
            folder.SetAccessControl(acl);
            Assert.Throws<InvalidDataException>(() => WindowsLaunchSecurity.PinProfile(Path.Combine(folder.FullName, "presets.dat"), false));
            Assert.Throws<StepException>(() => WindowsAutomation.DispatchLaunch(step, () => { }, _ => Assert.Fail()));
            var reviewed = WindowsLaunchSecurity.Authorize(target);
            Assert.NotNull(reviewed.SharedAccessHash);
            Assert.Equal(original.Sha256, reviewed.Sha256);
            step = step with { LaunchIdentity = reviewed };
            var calls = 0;
            WindowsAutomation.DispatchLaunch(step, () => { }, _ => calls++);
            Assert.Equal(1, calls);
            File.WriteAllText(target, "changed");
            Assert.Throws<StepException>(() => WindowsAutomation.DispatchLaunch(step, () => { }, _ => Assert.Fail()));
            acl.AddAccessRule(new FileSystemAccessRule(Authenticated, FileSystemRights.ChangePermissions, AccessControlType.Allow));
            folder.SetAccessControl(acl);
            Assert.Throws<StepException>(() => WindowsLaunchSecurity.Authorize(target));
        }
        finally { folder.Delete(true); }
    }
}
