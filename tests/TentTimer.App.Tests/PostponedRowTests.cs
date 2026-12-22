using Avalonia.Controls;
using TentTimer.App.ViewModels;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Postponed_clock_and_row_follow_the_retry_while_editing_uses_the_calendar() => session.Run(folder =>
    {
        var (services, clock, _, _) = Fixture(folder);
        var schedules = services.Schedules;
        var first = schedules.Now.LocalDateTime.AddMinutes(1);
        var item = new Schedule
        {
            Name = "Test", Time = TimeOnly.FromDateTime(first),
            Recurrence = Recurrence.Once(DateOnly.FromDateTime(first))
        };
        Assert.Empty(schedules.Save(item));
        clock.Elapsed = TimeSpan.FromMinutes(1);
        schedules.Postpone(item, schedules.Now.AddMinutes(10));
        schedules.ClearPast();
        using var vm = new MainViewModel(services, new Updater(services.Log));
        var row = Assert.Single(vm.Rows);
        Assert.True(row.IsUpcoming);
        Assert.Equal("19:11", vm.ClockText);
        Assert.Equal(vm.ClockText, row.TimeText);
        Assert.Equal(row.DateLabel, row.RepeatLabel);
        Assert.Contains(UiText.Get("Postponed"), row.Description);
        Assert.DoesNotContain(UiText.Get("NotRun"), row.Summary);
        vm.EditCommand.Execute(row);
        Assert.Equal(item.Time.ToTimeSpan(), vm.Time);
        vm.Time = new TimeSpan(20, 30, 0);
        Assert.Contains("20:30", vm.Preview);
        Assert.DoesNotContain(vm.ClockText, vm.Preview);
    });
}
