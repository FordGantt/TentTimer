using Avalonia.Controls;
using Avalonia.Threading;
using TentTimer.Core;

namespace TentTimer.App.Views;

/// <summary>Collects a decision only. The scheduled runner owns every actual power action.</summary>
public partial class ActivityDialog : Window
{
    readonly PowerReminder reminder;
    readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromMilliseconds(250) };
    readonly TimeProvider clock = TimeProvider.System;
    long started;
    int lastSecond = -1;

    // Explicit dismissal or an interrupted dispatcher never silently approves a power action.
    public PostponeDecision Decision { get; private set; } = PostponeDecision.Defer(DecisionSource.Dismissed);

    public ActivityDialog()
    {
        InitializeComponent();
        var card = (Control)Content!;
        Content = null;
        Content = Space.SpaceEnvironment.Frame(this, card, 26);
    }

    public ActivityDialog(Schedule schedule, PowerReminder reminder, TimeProvider? timeProvider = null, bool dryRun = false) : this()
    {
        this.reminder = reminder;
        clock = timeProvider ?? TimeProvider.System;
        SimulationNotice.IsVisible = dryRun;
        var action = UiText.ActionName(schedule.Action);
        var name = schedule.DisplayName;
        var hasName = !string.IsNullOrWhiteSpace(name) && name != action;
        var summary = hasName ? $"{name}  ·  {action}" : action;
        ProceedLabel.Text = UiText.ProceedLabel(schedule.Action);
        TenMinutesButton.Content = UiText.Format("Minutes", 10);
        ThirtyMinutesButton.Content = UiText.Format("Minutes", 30);
        OneHourButton.Content = UiText.Format("Hours", 1);
        TimeLeft.Maximum = reminder.Duration.TotalSeconds;

        void ShowPage(bool duration)
        {
            if (timer.IsEnabled && Expired) { Close(); return; }
            lastSecond = -1;
            ActionPage.IsVisible = !duration;
            DurationPage.IsVisible = duration;
            Heading.Text = duration ? UiText.Get("HowLong") : reminder.ActiveUse ? UiText.Get("UsingComputer") : action;
            Message.Text = duration || reminder.ActiveUse ? summary : name;
            Message.IsVisible = duration || reminder.ActiveUse || hasName;
            Details.ScrollToHome();
            PostponeButton.IsDefault = !duration;
            TenMinutesButton.IsDefault = duration;
            (duration ? TenMinutesButton : PostponeButton).Focus();
            RefreshCountdown();
        }

        // Navigating to the delay chooser and back never restarts the countdown.
        Opened += (_, _) =>
        {
            started = clock.GetTimestamp();
            timer.Start();
            ShowPage(false);
        };
        Closed += (_, _) => timer.Stop();
        timer.Tick += (_, _) => RefreshCountdown();
        DragArea.PointerPressed += (_, e) =>
        {
            if (e.GetCurrentPoint(this).Properties.IsLeftButtonPressed) BeginMoveDrag(e);
        };
        DismissButton.Click += (_, _) => Close();
        PostponeButton.Click += (_, _) => ShowPage(true);
        BackButton.Click += (_, _) => ShowPage(false);
        CancelTodayButton.Click += (_, _) => Finish(new(PostponeChoice.CancelledForToday));
        ProceedButton.Click += (_, _) => Finish(new(PostponeChoice.Proceed));
        TenMinutesButton.Click += (_, _) => Postpone(10);
        ThirtyMinutesButton.Click += (_, _) => Postpone(30);
        OneHourButton.Click += (_, _) => Postpone(60);
    }

    bool Expired => clock.GetElapsedTime(started) >= reminder.Duration;

    void Postpone(int minutes) => Finish(new(PostponeChoice.Postpone, TimeSpan.FromMinutes(minutes)));

    void Finish(PostponeDecision decision)
    {
        // A click queued right after the deadline may arrive before the next timer tick.
        if (!Expired) Decision = decision;
        Close();
    }

    void RefreshCountdown()
    {
        var remaining = reminder.Duration - clock.GetElapsedTime(started);
        if (remaining <= TimeSpan.Zero)
        {
            Decision = reminder.OnTimeout(DurationPage.IsVisible);
            Close();
            return;
        }
        var seconds = (int)Math.Ceiling(remaining.TotalSeconds);
        if (seconds == lastSecond) return;
        lastSecond = seconds;
        TimeLeft.Value = seconds;
        var message = reminder.AtAutomaticLimit && (DurationPage.IsVisible || reminder.ActiveUse) ? "SkipAtLimitIn" :
            DurationPage.IsVisible ? "DurationLeft" : reminder.ActiveUse ? "SecondsLeft" : "ProceedIn";
        Countdown.Text = UiText.Format(message, seconds);
    }
}
