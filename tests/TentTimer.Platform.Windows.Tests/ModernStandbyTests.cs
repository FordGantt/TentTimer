using TentTimer.Core;
using TentTimer.Platform.Windows;

namespace TentTimer.Platform.Windows.Tests;

// Every controller in this fixture has an injected recorder. No system suspend calls.
public sealed class ModernStandbyTests
{
    static readonly PowerCapabilities Laptop = new(true, false, true, true, true, true);
    static readonly Guid TaskId = Guid.NewGuid();
    static readonly DateTimeOffset Due = new(2026, 12, 21, 16, 13, 0, TimeSpan.FromHours(8));

    sealed class Log : ILog
    {
        public readonly List<string> Entries = [];
        public void Write(string message) => Entries.Add(message);
    }

    [Fact]
    public void Tray_or_scheduled_sleep_uses_live_mode_while_explicit_hibernate_remains_S4()
    {
        bool modern = false;
        var requests = new List<bool>();
        var log = new Log();
        var controller = new WindowsPowerController(Laptop, log, () => modern)
        {
            RequestSuspend = hibernate => { requests.Add(hibernate); return (true, 0); }
        };
        controller.Sleep();
        modern = true;
        controller.Sleep();
        controller.Hibernate();
        modern = false;
        controller.Sleep();
        Assert.Equal([true, false, true, true], requests);
        Assert.Single(log.Entries, s => s.Contains("Native sleep requested"));
    }

    [Fact]
    public void A_refused_native_sleep_is_not_retried_as_hibernation()
    {
        var requests = new List<bool>();
        var controller = new WindowsPowerController(Laptop, new Log(), () => true)
        {
            RequestSuspend = hibernate => { requests.Add(hibernate); return (false, 50); }
        };
        var rejection = Assert.Throws<InvalidOperationException>(controller.Sleep);
        Assert.Contains("(50)", rejection.Message);
        Assert.Equal([false], requests);
    }

    [Fact]
    public void No_unintended_hibernate_from_screen_off_or_a_worker_that_lost_its_permission()
    {
        Assert.False(SleepCatcher.ShouldConvert(true, false, () => throw new Exception("unexpected plan read")));
        Assert.False(SleepCatcher.ShouldConvert(false, true, () => throw new Exception("unexpected plan read")));
        Assert.False(SleepCatcher.ShouldConvert(false, false, () => false));
        bool native = false;
        var requested = false;
        var controller = new WindowsPowerController(Laptop, new Log(), () => native)
        {
            RequestSuspend = _ => { requested = true; return (true, 0); }
        };
        var guarded = new CheckedSleepController(controller, () => native = true);
        guarded.HibernateIf(() => SleepCatcher.ShouldConvert(native, false, () => true));
        Assert.True(native);
        Assert.False(requested);
    }

    [Fact]
    public void Modern_standby_capability_and_policy_are_independent_from_S4()
    {
        var modernOnly = Laptop with { Hibernate = false, RtcFromHibernate = false };
        Assert.True(SleepPolicy.SupportsModernStandby(modernOnly));
        Assert.True(WindowsScheduleMonitor.Permitted(modernOnly, true));
        Assert.True(WakeAdvisor.Assess(modernOnly, true).CanWake);
        Assert.False(WindowsScheduleMonitor.Permitted(modernOnly));
        Assert.False(WakeAdvisor.Assess(modernOnly).CanWake);
        Assert.False(WindowsScheduleMonitor.Permitted(modernOnly with { ImportantTimersOnly = true }, true));
        Assert.False(WindowsScheduleMonitor.Permitted(modernOnly with { WakeTimersOnAc = false }, true));
        Assert.False(SleepPolicy.SupportsModernStandby(Laptop with { ModernStandby = false }));
        Assert.False(SleepPolicy.SupportsModernStandby(Laptop with { S3Sleep = true }));
        Assert.False(SleepPolicy.SupportsModernStandby(Laptop with { SleepSupportKnown = false }));
    }

    [Theory]
    [InlineData("2026-12-21T16:02:52.2436377+08:00", "2026-12-21T16:04:00+08:00", "2026-12-21T16:05:18.7936669+08:00")]
    [InlineData("2026-12-21T16:06:51.3934493+08:00", "2026-12-21T16:13:00+08:00", "2026-12-21T16:16:33.7662610+08:00")]
    public void Manual_resume_cannot_be_reported_as_an_already_awake_PC(string sleep, string target, string wake)
    {
        var due = DateTimeOffset.Parse(target);
        var resumed = DateTimeOffset.Parse(wake);
        var xml = $"""
            <Event><EventData>
            <Data Name="SleepTime">{sleep}</Data><Data Name="WakeTime">{wake}</Data>
            <Data Name="EffectiveState">5</Data><Data Name="WakeSourceType">0</Data>
            <Data Name="WakeTimerContext"></Data><Data Name="WakeSourceText"></Data>
            </EventData></Event>
            """;
        Assert.Equal(WakeCheck.ResumedLate, WindowsWakeVerifier.Classify(TaskId, due, resumed, xml, () => "unknown"));
        var attempts = 0;
        var status = WindowsWakeVerifier.Observe(TaskId, due, resumed.AddSeconds(2), () => ++attempts switch
        {
            1 => null,
            2 => new(null, due.AddMinutes(-3), "<Event/>", null),
            _ => new(ResumeEvidence.Parse(xml, null), resumed, xml, null)
        }, _ => { });
        Assert.Equal(3, attempts);
        Assert.Equal(WakeCheck.ResumedLate, status);
    }

    [Fact]
    public void No_event_does_not_prove_the_desktop_was_awake_and_the_wait_is_bounded()
    {
        int waited = 0;
        Assert.Equal(WakeCheck.Unknown,
            WindowsWakeVerifier.Observe(TaskId, Due, Due.AddMinutes(2), () => null, n => waited += n));
        Assert.Equal(2100, waited);
        Assert.Equal(WakeCheck.Unknown,
            WindowsWakeVerifier.Observe(TaskId, Due, Due, () => null, _ => throw new Exception("on-time wait")));
        const string empty = "<Event><Data Name=\"WakeSourceType\">0</Data></Event>";
        Assert.Equal(WakeCheck.Unknown, WindowsWakeVerifier.Classify(TaskId, Due, Due, empty, () => "unknown"));
    }

    [Theory]
    [InlineData("false", "0", "772163")]
    [InlineData("false", "1000000", "1000000")]
    [InlineData("true", "0", "1000000")]
    [InlineData("true", "2000000", "1000000")]
    [InlineData("true", "9223372036854775807", "9223372036854775807")]
    public void A_display_transition_and_corrupt_durations_are_not_sleep(string entered, string sleep, string duration)
    {
        Assert.Null(ResumeEvidence.ParseModern(Modern(entered, sleep, duration), Due));
    }

    static string Modern(string entered = "true", string sleep = "120000000", string duration = "122000000") => $"""
        <Event><EventData>
          <Data Name="SleepEntered">{entered}</Data>
          <Data Name="SleepDurationInUs">{sleep}</Data>
          <Data Name="DurationInUs">{duration}</Data>
        </EventData></Event>
        """;

    [Fact]
    public void Real_modern_standby_intervals_do_not_by_themselves_authorize_presets()
    {
        var xml = Modern();
        WakeCheck Verify(int delay)
        {
            var at = Due.AddSeconds(delay);
            var facts = ResumeEvidence.ParseModern(xml, at)!;
            Assert.True(facts.ModernStandby);
            Assert.Equal(at.AddMinutes(-2), facts.Sleep);
            return WindowsWakeVerifier.Observe(TaskId, Due, at, () => new(facts, at, xml, null), _ => { });
        }
        Assert.Equal(WakeCheck.Unknown, Verify(0));
        Assert.Equal(WakeCheck.Unknown, Verify(60));
        Assert.Equal(WakeCheck.ResumedLate, Verify(61));
    }
}
