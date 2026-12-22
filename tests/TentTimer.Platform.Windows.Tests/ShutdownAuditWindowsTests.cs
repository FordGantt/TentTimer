namespace TentTimer.Platform.Windows.Tests;

public class ShutdownAuditWindowsTests
{
    [Fact]
    public void Shell_services_background_tools_and_ignored_apps_are_not_recorded()
    {
        var hidden = new HashSet<string>(["IgnoreMe.exe"], StringComparer.OrdinalIgnoreCase);
        Assert.False(WindowsApplicationSnapshot.Include("TentTimer.exe", hidden));
        Assert.False(WindowsApplicationSnapshot.Include("ignoreme.EXE", hidden));
        Assert.False(WindowsApplicationSnapshot.Include("svchost.exe", hidden));
        Assert.False(WindowsApplicationSnapshot.Include("ShellExperienceHost.exe", hidden));
        Assert.True(WindowsApplicationSnapshot.Include("ExampleEditor.exe", hidden));
        Assert.True(WindowsApplicationSnapshot.Include("explorer.exe", hidden));
        Assert.True(WindowsApplicationSnapshot.EligibleStyle(0, false));
        Assert.True(WindowsApplicationSnapshot.EligibleStyle(0x40000, true));
        Assert.False(WindowsApplicationSnapshot.EligibleStyle(0, true));
        Assert.False(WindowsApplicationSnapshot.EligibleStyle(0x80, false));
    }

    [Fact]
    public void Executable_icon_can_be_read_without_starting_a_process()
    {
        if (!OperatingSystem.IsWindows()) return;
        var file = Path.Combine(Environment.SystemDirectory, "notepad.exe");
        if (!File.Exists(file)) return;
        var icon = WindowsApplicationSnapshot.ReadIcon(file);
        Assert.NotNull(icon);
        Assert.True(icon.AsSpan().StartsWith(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }));
        Assert.InRange(icon.Length, 32, Core.ApplicationSnapshot.MaxIconBytes);
    }
}
