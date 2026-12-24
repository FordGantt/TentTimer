namespace TentTimer.Core.Tests;

public sealed class AutomationAuthorityTests : IDisposable
{
    sealed class Vault : IAutomationVault
    {
        public byte[] Protect(byte[] plain) => plain.ToArray();
        public byte[] Unprotect(byte[] stored) => stored.ToArray();
    }

    readonly DirectoryInfo root = Directory.CreateTempSubdirectory("TentTimer-Grant-");
    readonly MemoryAuthority authority = new();
    AutomationStore Store => new(root.FullName, new Vault(), authority);
    string FileName => Path.Combine(root.FullName, "automation", "presets.dat");
    public void Dispose() => root.Delete(true);

    AutomationConfig Enable() => Store.Save(new()
    {
        Options = new()
        {
            WakeEnabled = true, AllowLaunch = true, WhenAlreadyAwake = true, AutoReplay = true,
            WakeAuthentication = true, RecordEnabled = true
        },
        Presets = [new() { Name = "Morning", Steps = [new()
        {
            Target = @"C:\Example\App.exe", RunInBackground = true,
            LaunchIdentity = new() { CanonicalPath = @"C:\Example\App.exe", FileId = 8, Sha256 = new string('B', 64) }
        }] }]
    });

    [Theory]
    [InlineData("delete")]
    [InlineData("reset")]
    [InlineData("disable")]
    [InlineData("launch")]
    [InlineData("replay")]
    [InlineData("background")]
    public void Approval_does_not_follow_an_older_profile_after_revocation(string change)
    {
        var before = Enable();
        var original = File.ReadAllBytes(FileName);
        var reduced = change switch
        {
            "delete" => before with { Presets = [] },
            "disable" => before with { Options = before.Options with { WakeEnabled = false } },
            "launch" => before with { Options = before.Options with { AllowLaunch = false } },
            "replay" => before with { Options = before.Options with { AutoReplay = false } },
            _ => before with { Options = before.Options with { WakeAuthentication = false } }
        };
        var saved = Store.Save(reduced, reset: change == "reset");
        Assert.Equal(saved.Revision, Store.Load().Revision);
        Assert.Throws<InvalidDataException>(() => Store.Save(before));
        File.WriteAllBytes(FileName, original);
        Assert.Throws<InvalidDataException>(() => Store.Load());
        Assert.Throws<InvalidDataException>(() => Store.Save(before));
        Assert.Empty(Store.Save(before, reset: true).Presets);
        Assert.False(Store.Load().Options.WakeEnabled);
    }

    [Fact]
    public void Another_profile_only_imports_drafts_without_launch_or_background_trust()
    {
        var original = Enable();
        var other = Directory.CreateDirectory(Path.Combine(root.FullName, "other"));
        var directory = Directory.CreateDirectory(Path.Combine(other.FullName, "automation"));
        File.Copy(FileName, Path.Combine(directory.FullName, "presets.dat"));
        var store = new AutomationStore(other.FullName, new Vault(), authority);
        var copy = store.Load();
        var preset = Assert.Single(copy.Presets);
        Assert.Equal(original.Presets[0].Id, preset.Id);
        Assert.True(preset.RequiresReview);
        Assert.Null(preset.Steps[0].LaunchIdentity);
        Assert.False(preset.Steps[0].RunInBackground);
        Assert.False(copy.Options.WakeEnabled);
        store.Save(copy with { Options = original.Options });
        Assert.True(store.Load().Presets[0].RequiresReview);
        Assert.Equal(original.Revision, Store.Load().Revision);
    }

    [Fact]
    public void Missing_authority_invalidates_an_already_open_editor()
    {
        var before = Enable();
        authority.Forget();
        Assert.Throws<InvalidDataException>(() => Store.Save(before));
        Assert.False(Store.Load().Options.WakeEnabled);
    }

    [Fact]
    public void Publication_interrupted_after_commit_can_only_finish_the_exact_revision()
    {
        var current = Enable();
        authority.InterruptPublication = true;
        Assert.Throws<IOException>(() => Store.Save(current with { Presets = [] }));
        Assert.True(File.Exists(FileName + ".pending"));
        File.WriteAllBytes(FileName, []);
        Assert.Empty(Store.Load().Presets);
        Assert.False(File.Exists(FileName + ".pending"));
        Assert.Throws<IOException>(() => Store.Save(new(), reset: true));
        File.WriteAllText(FileName + ".pending", "incomplete");
        Assert.Throws<InvalidDataException>(() => Store.Load());
    }

    [Fact]
    public void Rejected_marker_write_preserves_last_committed_state()
    {
        var current = Enable();
        authority.Unavailable = true;
        Assert.Throws<IOException>(() => Store.Save(new(), reset: true));
        Assert.Throws<IOException>(() => Store.Load());
        authority.Unavailable = false;
        Assert.Equal(current.Revision, Store.Load().Revision);
        Assert.True(File.Exists(FileName + ".pending"));
        Store.Save(new(), reset: true);
        Assert.False(Store.Load().Options.WakeEnabled);
    }

    [Fact]
    public void Unsafe_storage_and_missing_authorized_files_do_not_fall_back_to_a_fresh_profile()
    {
        Enable();
        authority.UnsafeLocation = true;
        Assert.Throws<UnauthorizedAccessException>(() => Store.Load());
        Assert.Throws<UnauthorizedAccessException>(() => Store.Save(new(), reset: true));
        authority.UnsafeLocation = false;
        File.Delete(FileName);
        Directory.Delete(Path.GetDirectoryName(FileName)!);
        Assert.Throws<InvalidDataException>(() => Store.Load());
        Assert.Throws<InvalidDataException>(() => Store.Save(new()));
    }
}
