using Avalonia.Controls;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Theory]
    [InlineData(false, false, PostponeChoice.Proceed)]
    [InlineData(true, false, PostponeChoice.Postpone)]
    [InlineData(false, true, PostponeChoice.Postpone)]
    public Task Delay_chooser_shares_one_countdown_and_respects_the_timeout_policy(
        bool active, bool leaveChooserOpen, PostponeChoice expected) => session.Run(_ =>
    {
        UiText.SetLanguage("zh-Hans");
        var clock = new DemoTime();
        var plan = new Schedule { Action = PowerAction.Restart, Name = "工作日维护" };
        var dialog = new ActivityDialog(plan, new PowerReminder(TimeSpan.FromSeconds(75), active), clock, dryRun: true);
        dialog.Show();
        try
        {
            Flush(dialog);
            var bar = Get<ProgressBar>(dialog, "TimeLeft");
            var countdown = Get<TextBlock>(dialog, "Countdown");
            Assert.Equal(active ? "工作日维护  ·  重启" : "工作日维护", Get<TextBlock>(dialog, "Message").Text);
            Assert.Equal(75, bar.Maximum);
            Assert.Equal(75, bar.Value);
            Assert.Equal(UiText.Format(active ? "SecondsLeft" : "ProceedIn", 75), countdown.Text);
            Assert.True(Get<TextBlock>(dialog, "SimulationNotice").IsEffectivelyVisible);
            clock.Elapsed = TimeSpan.FromSeconds(15);
            Click(dialog, Get<Button>(dialog, "PostponeButton"));
            Assert.Equal(60, bar.Value);
            Assert.Equal(UiText.Format("DurationLeft", 60), countdown.Text);
            if (!leaveChooserOpen)
            {
                clock.Elapsed = TimeSpan.FromSeconds(25);
                Click(dialog, Get<Button>(dialog, "BackButton"));
                Assert.Equal(50, bar.Value);
                Assert.Equal(UiText.Format(active ? "SecondsLeft" : "ProceedIn", 50), countdown.Text);
            }
            Capture(dialog, leaveChooserOpen ? "reminder-delay" : active ? "reminder-active" : "reminder-idle");
            clock.Elapsed = TimeSpan.FromSeconds(75);
            PumpUntil(() => !dialog.IsVisible);
            Assert.Equal(expected, dialog.Decision.Choice);
            if (expected == PostponeChoice.Postpone)
                Assert.Equal(ScheduledRunner.DefaultPostpone, dialog.Decision.PostponeBy);
        }
        finally { if (dialog.IsVisible) dialog.Close(); }
    });

    static void VerifyPrompts()
    {
        var timing = new PowerReminder(TimeSpan.FromMinutes(2), true);
        var time = new DemoTime();
        var schedule = new Schedule { Name = "工作结束", Action = PowerAction.Shutdown };
        var prompt = new ActivityDialog(schedule, timing, time);
        prompt.Show();
        Flush(prompt);
        Capture(prompt, "activity");
        Click(prompt, Get<Button>(prompt, "PostponeButton"));
        Capture(prompt, "duration");
        Click(prompt, Get<Button>(prompt, "ThirtyMinutesButton"));
        Assert.Equal(PostponeChoice.Postpone, prompt.Decision.Choice);
        Assert.Equal(TimeSpan.FromMinutes(30), prompt.Decision.PostponeBy);
        foreach (var (button, decision) in new[] {
                     ("CancelTodayButton", PostponeChoice.CancelledForToday),
                     ("ProceedButton", PostponeChoice.Proceed),
                     ("DismissButton", PostponeChoice.Postpone) })
        {
            var dialog = new ActivityDialog(schedule with { Action = PowerAction.Restart }, timing, time);
            dialog.Show();
            Click(dialog, Get<Button>(dialog, button));
            Assert.Equal(decision, dialog.Decision.Choice);
            Assert.False(dialog.IsVisible);
        }

        var late = new ActivityDialog(schedule, timing, time);
        late.Show();
        Flush(late);
        time.Elapsed = TimeSpan.FromMinutes(2);
        Click(late, Get<Button>(late, "ProceedButton"));
        Assert.Equal(PostponeChoice.Postpone, late.Decision.Choice);
        Assert.Equal(ScheduledRunner.DefaultPostpone, late.Decision.PostponeBy);
    }
}
