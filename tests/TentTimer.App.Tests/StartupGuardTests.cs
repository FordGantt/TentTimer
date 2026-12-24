using TentTimer.Core;

namespace TentTimer.App.Tests;

public sealed class StartupGuardTests
{
    [Theory]
    [InlineData("access")]
    [InlineData("namespace")]
    [InlineData("timeout")]
    [InlineData("io")]
    [InlineData("native")]
    public void A_startup_failure_reports_once_without_echoing_user_input(string reason)
    {
        const string marker = "not-for-logs";
        Exception error = reason switch
        {
            "access" => new UnauthorizedAccessException(marker),
            "namespace" => new WaitHandleCannotBeOpenedException(marker),
            "timeout" => new TimeoutException(marker),
            "native" => new System.ComponentModel.Win32Exception(5, marker),
            _ => new IOException(marker)
        };
        var reports = new List<string>();
        Assert.Equal(2, Program.RunGuarded(() => throw error, e => reports.Add(StartupDiagnostic.Describe(e))));
        var line = Assert.Single(reports);
        Assert.DoesNotContain(marker, line);
        Assert.Contains(error.GetType().Name, line);
        Assert.InRange(line.Length, 1, 256);
        Assert.Equal(0, Program.RunGuarded(() => 0, _ => Assert.Fail()));
    }

    [Fact]
    public void Only_complete_platform_specific_arguments_on_the_default_profile_reach_dispatch()
    {
        var schedule = new Schedule();
        var command = ScheduleTrigger.Arguments(schedule, DateTimeOffset.UtcNow);
        var win = command.Split(' ');
        var mac = (command + " --authorization " + new string('C', 64)).Split(' ');
        Assert.True(Program.ScheduledArguments(win, true, false, out _));
        Assert.True(Program.ScheduledArguments(mac, true, true, out _));
        Assert.False(Program.ScheduledArguments(win, false, false, out _));
        Assert.False(Program.ScheduledArguments(mac, false, true, out _));
        Assert.False(Program.ScheduledArguments(mac, true, false, out _));
        Assert.False(Program.ScheduledArguments(win, true, true, out _));
        Assert.False(Program.ScheduledArguments(mac[..2], true, true, out _));
        Assert.False(Program.ScheduledArguments(mac[..4], true, true, out _));
        Assert.False(Program.ScheduledArguments([.. mac, "--weekly"], true, true, out _));
        Assert.False(Program.ScheduledArguments([.. mac[..7], "bad"], true, true, out _));
    }
}
