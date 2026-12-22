using TentTimer.Core;

namespace TentTimer.Platform.Windows.Tests;

public sealed class WindowsWakeVerifierTests
{
    static readonly Guid Id = Guid.Parse("43105ba1-3dc5-4e2b-9156-3c4ad659b38c");
    static readonly string Name = TaskXml.TaskName(Id);
    static readonly DateTimeOffset Due = new(2026, 12, 20, 8, 0, 0, TimeSpan.Zero);

    static string Event(string context, DateTimeOffset wake, string source = "") => $"""
        <Event xmlns="http://schemas.microsoft.com/win/2004/08/events/event">
          <EventData>
            <Data Name="WakeTime">{wake:O}</Data>
            <Data Name="WakeSourceText">{source}</Data>
            <Data Name="WakeTimerContext">{context}</Data>
          </EventData>
        </Event>
        """;

    static string NoDescription() => throw new InvalidOperationException("Description should not be needed");

    [Fact]
    public void Structured_timer_context_works_without_a_localized_provider()
    {
        var xml = Event($@"计划任务“NT TASK\{Name.ToUpperInvariant()}”", Due.AddSeconds(-15));
        Assert.Equal(WakeCheck.WokeOnSchedule, WindowsWakeVerifier.Classify(Id, Due, Due, xml, NoDescription));
        var alt = Event("", Due.AddSeconds(-10), $@"NT TASK\{Name}");
        Assert.Equal(WakeCheck.WokeOnSchedule, WindowsWakeVerifier.Classify(Id, Due, Due, alt, NoDescription));
    }

    [Fact]
    public void System_events_broker_identifies_the_scheduled_task_in_the_source()
    {
        // Power-Troubleshooter 1 on Windows 10 LTSC, reproduced in the i440FX guest.
        var xml = Event("SystemEventsBroker", Due.AddSeconds(-28.2290119),
            $@"Windows will execute 'NT TASK\{Name}' scheduled task that requested waking the computer.");
        Assert.Equal(WakeCheck.WokeOnSchedule, WindowsWakeVerifier.Classify(Id, Due, Due, xml, NoDescription));
        Assert.Equal(WakeCheck.OtherWakeSource, WindowsWakeVerifier.Classify(Guid.NewGuid(), Due, Due, xml, NoDescription));
        Assert.Equal(WakeCheck.AlreadyAwake, WindowsWakeVerifier.Classify(Id, Due.AddMinutes(2), Due, xml, NoDescription));
    }

    [Fact]
    public void Broker_requires_a_matching_source_and_cannot_override_another_timer()
    {
        var valid = $@"NT TASK\{Name}";
        Assert.Equal(WakeCheck.Unknown, WindowsWakeVerifier.Classify(Id, Due, Due,
            Event("SystemEventsBroker", Due), () => valid));
        foreach (var source in new[] { $@"NT TASK\Other\{Name}", valid + "-copy", "USB", "SystemEventsBroker" })
            Assert.Equal(WakeCheck.OtherWakeSource, WindowsWakeVerifier.Classify(Id, Due, Due,
                Event("SystemEventsBroker", Due, source), () => valid));
        foreach (var other in new[] { "SystemEventsBrokerCopy", $@"NT TASK\{TaskXml.TaskName(Guid.NewGuid())}" })
            Assert.Equal(WakeCheck.OtherWakeSource, WindowsWakeVerifier.Classify(Id, Due, Due,
                Event(other, Due, valid), () => valid));
    }

    [Theory]
    [InlineData(-480, WakeCheck.AlreadyAwake)]
    [InlineData(-31, WakeCheck.AlreadyAwake)]
    [InlineData(-30, WakeCheck.WokeOnSchedule)]
    [InlineData(0, WakeCheck.WokeOnSchedule)]
    [InlineData(10, WakeCheck.WokeOnSchedule)]
    [InlineData(360, WakeCheck.Unknown)]
    public void Reused_task_name_does_not_confirm_an_unrelated_occurrence(int offset, WakeCheck expected)
    {
        // A delayed log write must not turn an earlier wake into evidence for this occurrence.
        var xml = Event(Name, Due.AddSeconds(offset).ToOffset(TimeSpan.FromHours(8)));
        Assert.Equal(expected, WindowsWakeVerifier.Classify(Id, Due, Due, xml, NoDescription));
    }

    [Fact]
    public void Exact_name_and_structured_timer_win_over_unrelated_description_text()
    {
        foreach (var value in new[] { "Prefix" + Name, Name + "-copy", Name + ".bak", Name + "0",
                     Name + @"\Other", @"NT TASK\Other\" + Name, TaskXml.TaskName(Guid.NewGuid()) })
            Assert.Equal(WakeCheck.OtherWakeSource, WindowsWakeVerifier.Classify(Id, Due, Due, Event(value, Due), () => Name));
    }

    [Fact]
    public void Description_is_only_a_fallback_and_missing_evidence_never_confirms_a_timer()
    {
        string Description() => $@"Execute 'NT TASK\{Name}' scheduled task";
        Assert.Equal(WakeCheck.WokeOnSchedule, WindowsWakeVerifier.Classify(Id, Due, Due, "<broken", Description));
        Assert.Equal(WakeCheck.AlreadyAwake, WindowsWakeVerifier.Classify(Id, Due, Due.AddMinutes(-2), null, NoDescription));
        Assert.Equal(WakeCheck.Unknown, WindowsWakeVerifier.Classify(Id, Due, null, null, Description));
        Assert.Equal(WakeCheck.Unknown, WindowsWakeVerifier.Classify(Id, Due, Due, null, () => null));
        Assert.Equal(WakeCheck.OtherWakeSource, WindowsWakeVerifier.Classify(Id, Due, Due, null, () => "USB device"));
        Assert.Equal(WakeCheck.WokeOnSchedule, WindowsWakeVerifier.Classify(Id, null, Due, null, Description));
    }
}
