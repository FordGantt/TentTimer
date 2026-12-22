using System.ComponentModel;
using TentTimer.Core;

namespace TentTimer.Platform.Windows.Tests;

public sealed class PowerSleepChecks
{
    static readonly PowerCapabilities Modern = new(true, false, true, true, true, true);

    [Fact]
    public void Wake_timer_policy_retains_important_only_and_rejects_unsupported_or_failed_reads()
    {
        Assert.Equal(WindowsCapabilityProbe.TimerSetting.Disabled, WindowsCapabilityProbe.DecodeTimerSetting(0, 0));
        Assert.Equal(WindowsCapabilityProbe.TimerSetting.Enabled, WindowsCapabilityProbe.DecodeTimerSetting(0, 1));
        Assert.Equal(WindowsCapabilityProbe.TimerSetting.ImportantOnly, WindowsCapabilityProbe.DecodeTimerSetting(0, 2));
        Assert.Null(WindowsCapabilityProbe.DecodeTimerSetting(0, 3));
        Assert.Null(WindowsCapabilityProbe.DecodeTimerSetting(5, 2));
    }

    [Fact]
    public void Sleep_conversion_only_applies_to_confirmed_modern_standby_with_hibernate()
    {
        Assert.True(SleepCatcher.ShouldMonitor(Modern));
        Assert.False(SleepCatcher.ShouldMonitor(Modern with { SleepSupportKnown = false }));
        Assert.False(SleepCatcher.ShouldMonitor(Modern with { ModernStandby = false }));
        Assert.False(SleepCatcher.ShouldMonitor(Modern with { S3Sleep = true }));
        Assert.False(SleepCatcher.ShouldMonitor(Modern with { Hibernate = false }));
    }

    [Theory]
    [InlineData(0, 50)]
    [InlineData(5, 5)]
    [InlineData(1314, 1314)]
    public void Rejected_suspend_cannot_be_reported_as_a_completed_schedule(int lastError, int expected)
    {
        WindowsPowerController.CheckSuspendResult(true, lastError);
        var failure = Assert.Throws<InvalidOperationException>(() =>
            WindowsPowerController.CheckSuspendResult(false, lastError));
        Assert.Equal(expected, Assert.IsType<Win32Exception>(failure.InnerException).NativeErrorCode);
    }
}
