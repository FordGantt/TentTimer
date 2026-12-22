using System.Xml.Linq;
using TentTimer.Core;
using TentTimer.Platform.Windows;

namespace TentTimer.Platform.Windows.Tests;

public class TimerRecoveryTests
{
    static readonly DateTimeOffset At = new(2026, 12, 21, 7, 40, 0, TimeSpan.FromHours(8));
    static readonly XNamespace Ns = "http://schemas.microsoft.com/windows/2004/02/mit/task";
    const string Exe = @"C:\Apps\TentTimer.exe";
    const string Owner = @"PC\Tester";
    readonly Schedule item = new() { Name = "Plan", Time = new(7, 40), Recurrence = Recurrence.Weekdays };

    static ScheduleRegistration Inspect(XDocument doc, Schedule plan, DateTimeOffset? due, int state = 3) =>
        TaskSchedulerBackend.ReadRegistration(plan, doc.ToString(), Exe, Owner, null, state, due, 0);

    [Theory]
    [InlineData(PowerAction.Shutdown, "/s")]
    [InlineData(PowerAction.Restart, "/r")]
    public void Only_the_app_counts_down_and_the_task_outlives_the_longest_reminder(PowerAction action, string mode)
    {
        // Inspect arguments only. Never start the power command in a test.
        var start = WindowsPowerController.PowerRequest(action == PowerAction.Restart);
        Assert.Equal(new[] { mode, "/t", "0" }, start.ArgumentList);
        Assert.False(start.UseShellExecute);
        Assert.True(start.CreateNoWindow);
        var plan = item with { Action = action };
        var xml = TaskXml.Build(plan, At, Exe, Owner);
        var duration = Assert.Single(xml.Descendants(Ns + "ExecutionTimeLimit"));
        Assert.True(System.Xml.XmlConvert.ToTimeSpan(duration.Value).TotalSeconds > PowerReminder.MaxSeconds);
        Assert.Equal(RegistrationState.Ready, Inspect(xml, plan, At).State);
        duration.Value = "PT10M";
        Assert.Equal(RegistrationState.Incorrect, Inspect(xml, plan, At).State);
        Assert.Equal(RegistrationState.Running, Inspect(xml, plan, At, 4).State);
    }

    [Fact]
    public void Native_weekly_calendar_has_no_end_date_and_no_dependency_on_a_previous_run()
    {
        var task = TaskXml.Build(item, At, Exe, Owner);
        var calendar = Assert.Single(task.Descendants(Ns + "CalendarTrigger"));
        Assert.Equal("2026-12-21T07:40:00", calendar.Element(Ns + "StartBoundary")!.Value);
        Assert.Empty(task.Descendants(Ns + "TimeTrigger"));
        Assert.Empty(task.Descendants(Ns + "EndBoundary"));
        Assert.Equal(["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"],
            Assert.Single(calendar.Descendants(Ns + "DaysOfWeek")).Elements().Select(e => e.Name.LocalName));
        Assert.Equal("false", Assert.Single(task.Descendants(Ns + "StartWhenAvailable")).Value);
        Assert.True(Inspect(task, item, At.AddDays(1)).Covers(item, At.AddDays(1)));
        Assert.False(Inspect(task, item, null).Covers(item, At.AddDays(1)));
    }

    [Fact]
    public void Spring_gap_runs_once_at_the_adjusted_instant_then_returns_to_wall_time()
    {
        var zone = TimeZoneInfo.FindSystemTimeZoneById("Eastern Standard Time");
        var plan = item with { Time = new(2, 30), Recurrence = new Recurrence { Days = [DayOfWeek.Sunday] } };
        var adjusted = ScheduleCalculator.ToInstant(new DateTime(2026, 3, 8, 2, 30, 0), zone);
        var task = TaskXml.BuildForZone(plan, adjusted, Exe, Owner, null, zone);
        Assert.Equal("2026-03-08T03:30:00-04:00", task.Descendants(Ns + "TimeTrigger").Single().Element(Ns + "StartBoundary")!.Value);
        Assert.Equal("2026-03-15T02:30:00", task.Descendants(Ns + "CalendarTrigger").Single().Element(Ns + "StartBoundary")!.Value);
        Assert.True(Inspect(task, plan, adjusted).Covers(plan, adjusted));
    }

    [Fact]
    public void Postponement_leaves_the_next_normal_weekday_untouched()
    {
        var retry = At.AddMinutes(30);
        var task = TaskXml.Build(item, retry, Exe, Owner, At.AddDays(1));
        Assert.Equal("2026-12-21T08:10:00+08:00", task.Descendants(Ns + "TimeTrigger").Single().Element(Ns + "StartBoundary")!.Value);
        Assert.Equal("2026-12-22T07:40:00", task.Descendants(Ns + "CalendarTrigger").Single().Element(Ns + "StartBoundary")!.Value);
        Assert.True(Inspect(task, item, retry).Covers(item, retry));
        Assert.True(Inspect(task, item, At.AddDays(1)).Covers(item, At.AddDays(1)));
    }

    [Fact]
    public void Inspection_handles_Windows_omitting_default_values_but_detects_a_missing_wake_flag()
    {
        var plan = item with { Action = PowerAction.Wake, Recurrence = Recurrence.Once(new(2026,12,21)) };
        var task = TaskXml.Build(plan, At, Exe, Owner);
        task.Descendants(Ns + "Enabled").Remove();
        task.Descendants(Ns + "StartWhenAvailable").Remove();
        Assert.True(Inspect(task, plan, At).Covers(plan, At));
        task.Descendants(Ns + "WakeToRun").Remove();
        Assert.Equal(RegistrationState.Incorrect, Inspect(task, plan, At).State);
    }

    [Theory]
    [InlineData("Command", @"D:\old.exe")]
    [InlineData("Arguments", "--run invalid")]
    [InlineData("StartWhenAvailable", "true")]
    [InlineData("WeeksInterval", "2")]
    [InlineData("DisallowStartIfOnBatteries", "true")]
    [InlineData("WakeToRun", "true")]
    public void Invalid_conditions_are_not_verified_as_ready(string field, string value)
    {
        var task = TaskXml.Build(item, At, Exe, Owner);
        task.Descendants(Ns + field).Single().Value = value;
        Assert.Equal(RegistrationState.Incorrect, Inspect(task, item, At).State);
    }

    [Fact]
    public void Another_account_and_a_disabled_registration_are_never_replaced()
    {
        var task = TaskXml.Build(item, At, Exe, Owner);
        Assert.Equal(RegistrationState.Disabled, Inspect(task, item, At, 1).State);
        Assert.Equal(RegistrationState.Running, Inspect(task, item, At, 2).State);
        task.Descendants(Ns + "UserId").Single().Value = "PC\\Other";
        Assert.Equal(RegistrationState.Unknown, Inspect(task, item, At).State);
    }

    [Fact]
    public void Timer_evidence_requires_exact_task_identity_and_success()
    {
        var id = item.Id;
        var task = TaskXml.TaskName(id);
        Assert.Equal(TimerEvidence.Listed, WindowsWakeTimers.Classify(id, 0, $@"计时器 'NT TASK\{task}'。"));
        Assert.Equal(TimerEvidence.NotListed, WindowsWakeTimers.Classify(id, 0, $@"NT TASK\{task}-copy"));
        Assert.Equal(TimerEvidence.NotListed, WindowsWakeTimers.Classify(id, 0, $@"NT TASK\Other\{task}"));
        Assert.Equal(TimerEvidence.Unavailable, WindowsWakeTimers.Classify(id, 5, task));
        Assert.Equal(TimerEvidence.Unavailable, WindowsWakeTimers.Classify(id, 0, ""));
        Assert.Equal(ResumeRequest.Unsupported, WindowsWakeTimers.Interpret(true, 50));
        Assert.Equal(ResumeRequest.Failed, WindowsWakeTimers.Interpret(false, 5));
        Assert.Equal(ResumeRequest.Accepted, WindowsWakeTimers.Interpret(true, 0));
    }

    [Fact]
    public void Distinguishes_programmed_time_from_observed_resume_even_when_source_is_unknown()
    {
        const string resumed = """
            <Event><EventData><Data Name="SleepTime">2026-12-20T16:50:38Z</Data>
            <Data Name="WakeTime">2026-12-21T01:17:25Z</Data><Data Name="EffectiveState">5</Data>
            <Data Name="WakeSourceType">0</Data><Data Name="WakeSourceText">private device</Data></EventData></Event>
            """;
        const string kernel = """
            <Event><EventData><Data Name="WakeFromState">5</Data>
            <Data Name="ProgrammedWakeTimeAc">2026-12-20T22:59:30Z</Data></EventData></Event>
            """;
        var facts = ResumeEvidence.Parse(resumed, kernel)!;
        Assert.Equal(At.AddMinutes(-40).AddSeconds(-30), facts.RequestedAc);
        Assert.Equal(At.AddMinutes(97).AddSeconds(25), facts.Resume);
        Assert.Equal("asleep-at-due,timer-near-due", facts.Relate(At.AddMinutes(-40)));
        Assert.Equal("asleep-at-due", facts.Relate(At));
        Assert.Equal("outside-last-sleep", facts.Relate(At.AddDays(-1)));
        Assert.DoesNotContain("private", facts.ToString());
        Assert.Null(ResumeEvidence.Parse(resumed, null)!.RequestedAc);
        Assert.Null(ResumeEvidence.Parse(resumed, kernel.Replace(">5<", ">4<"))!.RequestedAc);
    }

    [Theory]
    [InlineData(5, true)]
    [InlineData(4, false)]
    [InlineData(0, null)]
    [InlineData(99, null)]
    public void Rtc_depth_is_not_the_same_as_hibernation_support(int depth, bool? advertised)
    {
        var data = new byte[128];
        data[6] = data[8] = 1;
        data[64] = (byte)depth;
        Assert.Equal(advertised, WindowsCapabilityProbe.DecodeRtcWake(true, data));
        Assert.Null(WindowsCapabilityProbe.DecodeRtcWake(false, data));
    }
}
