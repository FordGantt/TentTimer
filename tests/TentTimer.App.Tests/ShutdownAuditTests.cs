using System.Diagnostics;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Media.Imaging;
using Avalonia.Platform;
using Avalonia.Threading;
using Avalonia.VisualTree;
using TentTimer.App.Advanced;
using TentTimer.App.ShutdownAudit;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    sealed class SamplePrograms : IApplicationSnapshot
    {
        public ApplicationSnapshot Capture(IReadOnlySet<string> ignored)
        {
            using var asset = AssetLoader.Open(new Uri("avares://TentTimer/Assets/tenttimer.png"));
            using var source = new Bitmap(asset);
            using var icon = source.CreateScaledBitmap(new PixelSize(32, 32));
            using var png = new MemoryStream();
            icon.Save(png, PngBitmapEncoderOptions.Default);
            return new([new("Example Editor", "Demo.exe", ApplicationStatus.Running, png.ToArray()),
                new("Test Calculator", "Calc.exe", ApplicationStatus.Minimized)]);
        }
    }

    sealed class AuditTime(DateTimeOffset when) : TimeProvider
    {
        public override DateTimeOffset GetUtcNow() => when;
    }

    static ShutdownLog ExampleLog(ShutdownArchive archive, ILog log, int daysAgo = 0, bool simulated = false)
    {
        var service = new ShutdownAuditService(archive, new SamplePrograms(), log,
            new AuditTime(DateTimeOffset.UtcNow.AddDays(-daysAgo)));
        var plan = new Schedule { Name = "Example night", Action = PowerAction.Restart };
        var run = new RunRecord
        {
            ScheduleId = plan.Id, Action = plan.Action, Outcome = simulated ? RunOutcome.DryRun : RunOutcome.Done
        };
        service.BeforePower(plan, run)?.Invoke(true);
        return archive.History().Single(r => r.Id == run.Id);
    }

    static T AuditControl<T>(Window window, string name) where T : Control =>
        window.GetVisualDescendants().OfType<T>().Single(c => c.Name == name);

    static void WaitForAudit(Window host, Func<bool> condition)
    {
        var timer = Stopwatch.StartNew();
        do
        {
            Dispatcher.UIThread.RunJobs();
            host.UpdateLayout();
            if (condition()) return;
            Thread.Sleep(10);
        } while (timer.ElapsedMilliseconds < 5000);
        Assert.True(condition(), "Timed out waiting for an audit UI update.");
    }

#if WINDOWS
    [Theory]
    [InlineData(830, 775, 1.0)]
    [InlineData(640, 550, 1.25)]
    [InlineData(420, 480, 2.0)]
    public Task ShutdownAudit_controls_follow_viewport_scaling_and_save_only_their_preferences(
        int width, int height, double scaling) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var original = services.Settings;
        var archive = new ShutdownArchive(folder);
        var preferences = new AuditPreferences(archive);
        var window = new Window { Width = width, Height = height };
        window.Content = AdvancedUi.Scroll(new AuditSettings(preferences, window) { Margin = new Thickness(14) });
        window.Show();
        window.SetRenderScaling(scaling);
        Flush(window);
        var detect = AuditControl<ToggleButton>(window, "AuditDetect");
        var start = AuditControl<ToggleButton>(window, "AuditSignIn");
        var resume = AuditControl<ToggleButton>(window, "AuditResume");
        var ignores = AuditControl<TextBox>(window, "AuditIgnoredApps");
        var save = AuditControl<Button>(window, "AuditSaveIgnore");
        var days = AuditControl<NumericUpDown>(window, "AuditDays");
        var saveDays = AuditControl<Button>(window, "AuditSaveRetention");
        Assert.False(detect.IsChecked);
        Assert.False(start.IsEnabled);
        Assert.False(resume.IsEnabled);
        Assert.False(ignores.IsEnabled);
        Assert.False(Directory.Exists(Path.Combine(folder, "shutdown-audit")));
        void Tap(Control control)
        {
            control.BringIntoView();
            Flush(window);
            Click(window, control);
        }

        Tap(detect);
        Assert.True(archive.Options().Detect);
        Assert.True(ignores.IsEnabled);
        Assert.False(save.IsEnabled);
        ignores.Text = "Example.exe， note, NOTE.exe";
        Flush(window);
        Tap(save);
        Assert.Equal(["Example.exe", "note.exe"], archive.Options().Ignore);
        Tap(start);
        Assert.True(archive.Options().RemindAtSignIn);
        Assert.False(archive.Options().RemindAfterResume);
        Tap(resume);
        Assert.True(archive.Options().RemindAfterResume);
        days.Value = 85;
        Flush(window);
        Tap(saveDays);
        Assert.Equal(85, archive.Options().RetentionDays);
        Capture(window, "audit-options-" + width);
        Tap(detect);
        Assert.False(archive.Options().RemindAtSignIn);
        Assert.False(archive.Options().RemindAfterResume);
        Assert.False(resume.IsEnabled);
        Assert.Equal(original, services.Settings);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    sealed class StopListening(Action stopped) : IDisposable
    {
        public void Dispose() => stopped();
    }

    [Fact]
    public Task ShutdownAudit_waits_for_unlock_suppresses_repeat_and_unsubscribes_when_disabled() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var archive = new ShutdownArchive(folder);
        var preferences = new AuditPreferences(archive);
        var desktop = DesktopState.Locked;
        int subscriptions = 0, windows = 0;
        Action? resumed = null, unlocked = null;
        Window? display = null;
        using var alerts = new AuditReminders(services, preferences,
            () => desktop, () => DateTimeOffset.UtcNow,
            (watchResume, resume, unlock) =>
            {
                Assert.True(watchResume);
                subscriptions++;
                resumed = resume;
                unlocked = unlock;
                return new StopListening(() => subscriptions--);
            },
            record => { windows++; return display = new Window(); }, TimeSpan.Zero);
        Assert.Equal(0, subscriptions);
        preferences.Update(new() { Detect = true });
        Assert.Equal(0, subscriptions);
        preferences.Update(new() { Detect = true, RemindAfterResume = true });
        Assert.Equal(1, subscriptions);
        ExampleLog(archive, services.Log);
        var hidden = new Window();
        resumed!();
        Dispatcher.UIThread.RunJobs();
        Assert.Null(display);
        desktop = DesktopState.Ready;
        unlocked!();
        WaitForAudit(hidden, () => display?.IsVisible == true);
        Assert.Equal(1, windows);
        Assert.Null(archive.ForReminder(ShutdownReminder.Resume));
        resumed();
        unlocked();
        Dispatcher.UIThread.RunJobs();
        preferences.Update(new());
        Assert.Equal(0, subscriptions);
        Assert.False(display!.IsVisible);
        Assert.Equal(1, windows);
        Assert.Equal(0, backend.Calls);
        hidden.Close();
    });

    [Fact]
    public Task ShutdownAudit_new_sign_in_waits_for_a_ready_desktop_then_releases_the_listener() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var archive = new ShutdownArchive(folder);
        archive.SaveOptions(new() { Detect = true, RemindAtSignIn = true });
        var entry = ExampleLog(archive, services.Log, daysAgo: 1);
        var desktop = DesktopState.LoggedOut;
        int subscriptions = 0;
        Action? unlocked = null;
        bool? watchingResume = null;
        Window? display = null;
        using var alerts = new AuditReminders(services, new AuditPreferences(archive),
            () => desktop, () => DateTimeOffset.UtcNow,
            (watchResume, _, unlock) =>
            {
                watchingResume = watchResume;
                subscriptions++;
                unlocked = unlock;
                return new StopListening(() => subscriptions--);
            },
            record => display = new Window { Title = record.Id.ToString() }, TimeSpan.Zero);
        Assert.False(watchingResume);
        Assert.Equal(1, subscriptions);
        Assert.Null(display);
        desktop = DesktopState.Locked;
        unlocked!();
        Dispatcher.UIThread.RunJobs();
        Assert.Null(display);
        desktop = DesktopState.Ready;
        unlocked();
        var host = new Window();
        WaitForAudit(host, () => display?.IsVisible == true);
        Assert.Equal(entry.Id.ToString(), display!.Title);
        Assert.Equal(0, subscriptions);
        Assert.Null(archive.ForReminder(ShutdownReminder.SignIn, DateTimeOffset.UtcNow));
        Assert.Equal(0, backend.Calls);
        host.Close();
    });
#endif

    [Fact]
    public Task ShutdownAudit_native_close_history_focuses_filter_and_cancels_pending_search() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var history = new AuditHistory(new ShutdownArchive(folder));
        history.Show();
        history.Width = 410;
        history.Height = 395;
        history.SetRenderScaling(1.75);
        try
        {
            AssertNativeWindowClose(history, "Audit.History");
            var find = AuditControl<TextBox>(history, "AuditFind");
            Assert.True(find.IsKeyboardFocusWithin);
            find.Text = "Search";
            Flush(history);
            Press(history, PhysicalKey.Escape);
            Assert.False(history.IsVisible);
            Assert.Equal(0, backend.Calls);
        }
        finally { if (history.IsVisible) history.Close(); }
    });

    [Fact]
    public Task ShutdownAudit_history_filters_and_notification_opens_its_own_record() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var archive = new ShutdownArchive(folder);
        archive.SaveOptions(new() { Detect = true, RemindAtSignIn = true });
        var real = ExampleLog(archive, services.Log, 1);
        var dry = ExampleLog(archive, services.Log, 0, true);
        var history = new AuditHistory(archive);
        history.Show();
        history.Width = 420;
        history.Height = 480;
        history.SetRenderScaling(1.5);
        bool HasEntry(ShutdownLog entry) => history.GetVisualDescendants().OfType<Button>()
            .Any(b => b.Name == "AuditDelete" + entry.Id.ToString("N"));
        WaitForAudit(history, () => HasEntry(real) && HasEntry(dry));
        var find = AuditControl<TextBox>(history, "AuditFind");
        find.Text = "demo.EXE";
        WaitForAudit(history, () => HasEntry(real) && !HasEntry(dry));
        Capture(history, "audit-history-narrow");
        var reset = AuditControl<Button>(history, "AuditReset");
        Assert.IsType<PathIcon>(reset.Content);
        history.Width = 730;
        Flush(history);
        Assert.IsType<TextBlock>(reset.Content);
        Capture(history, "audit-history-wide");
        history.Width = 420;
        Flush(history);
        Assert.IsType<PathIcon>(reset.Content);
        var date = AuditControl<CalendarDatePicker>(history, "AuditDate");
        date.SelectedDate = dry.DetectedAt.LocalDateTime.Date;
        WaitForAudit(history, () => !HasEntry(real));
        find.Text = "";
        WaitForAudit(history, () => !HasEntry(real) && HasEntry(dry));
        Click(history, AuditControl<Button>(history, "AuditReset"));
        WaitForAudit(history, () => HasEntry(real) && HasEntry(dry));
        history.Close();

        var visible = new AuditReminderWindow(archive, real);
        visible.Show();
        Flush(visible);
        Assert.Contains(visible.GetVisualDescendants().OfType<TextBlock>(), t => t.Text == "Example Editor");
        Assert.Contains(visible.GetVisualDescendants().OfType<Image>(), item => item.Source is not null);
        Assert.True(visible.Bounds.Height < 500);
        Capture(visible, "audit-reminder");
        Click(visible, AuditControl<Button>(visible, "AuditOpenDetails"));
        var details = OwnedDialog<AuditHistory>(visible);
        WaitForAudit(details, () => details.GetVisualDescendants().OfType<Button>()
            .Any(b => b.Name == "AuditDelete" + real.Id.ToString("N")));
        Assert.DoesNotContain(details.GetVisualDescendants().OfType<Button>(),
            b => b.Name == "AuditDelete" + dry.Id.ToString("N"));
        details.Close();
        PumpUntil(() => !visible.IsVisible);
        Assert.Equal(0, backend.Calls);
    });

    [Theory]
    [InlineData("ar", 1.25)]
    [InlineData("hi", 1.5)]
    [InlineData("ru", 1.75)]
    [InlineData("tr", 2.0)]
    public Task ShutdownAudit_narrow_history_honors_the_selected_record_and_confirms_each_removal(
        string language, double scale) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        UiText.SetLanguage(language);
        var archive = new ShutdownArchive(folder);
        archive.SaveOptions(new() { Detect = true });
        var previous = ExampleLog(archive, services.Log, 2);
        var latest = ExampleLog(archive, services.Log, 1, true);

        var history = new AuditHistory(archive, previous.Id);
        history.Show();
        history.Width = 410;
        history.Height = 395;
        history.SetRenderScaling(scale);
        var target = "AuditDelete" + previous.Id.ToString("N");
        bool Has(string name) => history.GetVisualDescendants().OfType<Button>().Any(b => b.Name == name);
        WaitForAudit(history, () => Has(target));
        Assert.False(Has("AuditDelete" + latest.Id.ToString("N")));
        var delete = AuditControl<Button>(history, target);
        Capture(history, "audit-history-" + language);
        var viewport = delete.FindAncestorOfType<ScrollViewer>()!.Viewport;
        Assert.True(viewport.Height >= 90, $"{language} viewport {viewport}");

        void Answer(Button action, bool accept)
        {
            action.BringIntoView();
            Flush(history);
            Click(history, action);
            WaitForAudit(history, () => history.OwnedWindows.Any(w => w.IsVisible));
            var dialog = history.OwnedWindows.Single(w => w.IsVisible);
            Flush(dialog);
            Click(dialog, AuditControl<Button>(dialog, accept ? "ConfirmAction" : "CancelAction"));
            WaitForAudit(history, () => history.IsEnabled && history.OwnedWindows.All(w => !w.IsVisible));
        }

        Answer(delete, false);
        Assert.Equal(2, archive.History().Count());
        Answer(delete, true);
        WaitForAudit(history, () => !Has(target));
        Assert.Equal(latest.Id, Assert.Single(archive.History()).Id);
        Answer(AuditControl<Button>(history, "AuditClear"), true);
        WaitForAudit(history, () => !Has("AuditDelete" + latest.Id.ToString("N")));
        Assert.Empty(archive.History());
        Assert.Equal(0, backend.Calls);
        history.Close();
    });
}
