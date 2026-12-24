using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Media;
using Avalonia.Styling;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    sealed class DemoTime : TimeProvider
    {
        readonly DateTimeOffset epoch = new(new DateTime(2026, 12, 19, 19, 0, 0, DateTimeKind.Local));
        public TimeSpan Elapsed { get; set; }
        public override long TimestampFrequency => TimeSpan.TicksPerSecond;
        public override long GetTimestamp() => Elapsed.Ticks;
        public override DateTimeOffset GetUtcNow() => epoch.ToUniversalTime() + Elapsed;
    }

    sealed class FakeLogin : ILoginItem
    {
        public bool IsEnabled { get; private set; }
        public void SetEnabled(bool enabled) => IsEnabled = enabled;
    }

    static (AppServices services, DemoTime time, TestBackend backend, FakeLogin login) Fixture(string folder, PowerCapabilities? capabilities = null)
    {
        var dir = Directory.CreateDirectory(Path.Combine(folder, "desktop")).FullName;
        var time = new DemoTime();
        var backend = new TestBackend();
        var log = new FileLog(Path.Combine(dir, "test.log"));
        var login = new FakeLogin();
        var service = new ScheduleService(
            new JsonScheduleStore(Path.Combine(dir, "schedules.json")),
            new JsonHistoryStore(Path.Combine(dir, "history.json")), backend, time, log);
        var services = new AppServices
        {
#if WINDOWS
            AutomationAuthority = new MemoryAuthority(),
#endif
            DataDirectory = dir, Log = log, Settings = new()
            {
                Theme = "Light", Language = "zh-Hans", CheckForUpdates = false, DryRun = true,
                StartAtSignInDefaultApplied = true,
            },
            Capabilities = capabilities ?? new(true, false, true, false, false, true),
            Power = new DryRunPowerController(log),
            LoginItem = login, Schedules = service, Runner = null!,
            SleepRequests = new SleepRequestMarker(Path.Combine(dir, "sleep.txt"), time),
        };

        UiText.SetLanguage("zh-Hans");
        return (services, time, backend, login);
    }

    static void VerifyDesktop(string folder)
    {
        var (services, time, backend, login) = Fixture(folder);
        var service = services.Schedules;
        var log = services.Log;
        var window = new MainWindow { Width = 1200, Height = 800 };
        using var vm = new MainViewModel(services, new Updater(log));
        window.DataContext = vm;
        window.Show();
        Flush(window);
        var sidebar = Get<Sidebar>(window, "SideNavigation");
        var plans = Get<SchedulePage>(window, "Schedules");
        var editor = Get<ScheduleEditor>(window, "Editor");
        var fields = Get<TimeInput>(editor, "TimeField");
        var name = Get<TextBox>(editor, "ScheduleName");
        var hour = Get<TextBox>(fields, "HoursBox");
        var minute = Get<TextBox>(fields, "MinutesBox");
        var list = Get<ListBox>(plans, "ScheduleList");
        var header = Get<ComboBox>(Get<LanguagePicker>(window, "HeaderLanguage"), "LanguageChoice");

        Assert.Equal("19:00", vm.ClockText);
        Assert.True(vm.ShowQuickCreate);
        Capture(window, "empty");
        Click(window, Get<Button>(window, "WakeBadge"));
        Assert.True(vm.IsDialogOpen);
        Assert.Contains(UiText.Get("WakeDisabled"), vm.Dialog!.Message);
        Capture(window, "wake");
        Click(window, Get<Button>(window, "ConfirmDialog"));
        Assert.False(vm.IsDialogOpen);

        var quick = Get<ItemsControl>(plans, "QuickChoices").GetVisualDescendants().OfType<Button>().ToList();
        Assert.Equal(4, quick.Count);
        foreach (var tile in quick)
        {
            Click(window, tile);
            Assert.True(vm.IsEditorOpen);
            Assert.Equal(tile.DataContext, vm.SelectedAction);
            Press(window, PhysicalKey.Escape);
            Assert.False(vm.IsEditorOpen);
        }
        Assert.Equal(0, backend.Calls);

        vm.SettingDryRun = false; // This isolated window only has a logging controller and an in-memory scheduler.
        Assert.Empty(service.Save(new Schedule { Name = "晨间唤醒", Action = PowerAction.Wake, Time = new(7, 30) }));
        Assert.Empty(service.Save(new Schedule { Name = "午休", Action = PowerAction.Sleep, Time = new(12, 0),
            Recurrence = Recurrence.Weekdays }));
        Assert.Empty(service.Save(new Schedule { Name = "每周重启", Action = PowerAction.Restart, Time = new(21, 0),
            Recurrence = Recurrence.Weekends, Enabled = false }));
        service.Record(new RunRecord { Name = "工作结束", Action = PowerAction.Shutdown, Outcome = RunOutcome.Done,
            RanAt = time.GetUtcNow().AddHours(-19.5) });
        Click(window, Get<Button>(sidebar, "NavUpcoming"));
        Assert.Equal(3, vm.Rows.Count);
        Click(window, Get<Button>(sidebar, "NavAll"));
        Assert.Equal(4, vm.Rows.Count);
        Assert.Equal("07:30", vm.ClockText);
        Assert.Equal(new TimeSpan(7, 30, 0), vm.ClockTime);
        Assert.True(vm.Rows[2].IsPaused);
        Assert.True(vm.Rows[3].IsPast);
        Capture(window, "dashboard");
        Capture(window, "dashboard-125", 1.25);
        Capture(window, "dashboard-200", 2);
        var edit = list.GetVisualDescendants().OfType<Button>().First(b => b.Classes.Contains("edit"));
        var row = vm.Rows[0];
        window.MouseMove(Centre(window, edit));
        Flush(window);
        Assert.True(edit.IsPointerOver);
        Capture(window, "hover");
        Click(window, edit);
        Assert.True(vm.IsEditing);
        Assert.Equal(row.Name, name.Text);
        Assert.Equal("07", hour.Text);
        Assert.Equal("30", minute.Text);
        Capture(window, "editor");
        Click(window, Get<Button>(fields, "MinutesUp"));
        Assert.Equal(new TimeSpan(7, 31, 0), vm.Time);
        hour.Text = "24";
        Flush(window);
        Assert.Null(vm.Time);
        Click(window, Get<Button>(editor, "SaveButton"));
        Assert.Equal(UiText.Get("PickTime"), vm.Error);
        Capture(window, "time-error");
        Click(window, Get<Button>(fields, "MinutesUp"));
        Assert.Equal("24", hour.Text);
        Assert.Equal("32", minute.Text);
        Assert.Null(vm.Time);
        hour.Text = "23";
        minute.Text = "59";
        Click(window, Get<Button>(fields, "MinutesUp"));
        Assert.Equal(TimeSpan.Zero, vm.Time);
        Click(window, Get<Button>(fields, "HoursDown"));
        Assert.Equal(new TimeSpan(23, 0, 0), vm.Time);
        vm.AtCommand.Execute("08:00");
        Click(window, Get<Button>(editor, "OnceButton"));
        Assert.True(vm.IsOnce);
        vm.Date = time.GetLocalNow().Date.AddDays(1);
        Capture(window, "once");
        vm.CancelEditCommand.Execute(null);
        Assert.True(vm.Dialog?.IsDiscardEditor);
        Click(window, window.ConfirmDialog);
        Assert.False(vm.IsEditorOpen || vm.IsDialogOpen);
        Assert.Equal("07:30", vm.ClockText);
        Assert.Same(row, vm.Rows[0]);

        Click(window, list.GetVisualDescendants().OfType<Button>().First(b => b.Classes.Contains("remove")));
        Assert.True(vm.IsDialogOpen);
        Capture(window, "delete");
        Click(window, Get<Button>(window, "DismissDialog"));
        Assert.Equal(4, vm.Rows.Count);
        Click(window, Get<Button>(sidebar, "NavPast"));
        Assert.Single(vm.Rows);
        Capture(window, "history");
        Click(window, Get<Button>(plans, "ClearHistoryButton"));
        Assert.True(vm.IsDialogOpen);
        Capture(window, "clear-history");
        Press(window, PhysicalKey.Escape);
        Click(window, Get<Button>(sidebar, "NavAll"));
        Press(window, PhysicalKey.K, RawInputModifiers.Control);
        var search = Get<TextBox>(window, "SearchBox");
        Assert.True(search.IsFocused);
        search.Text = "午休";
        Flush(window);
        Assert.Equal("午休", Assert.Single(vm.Rows).Name);
        search.Text = "does not exist";
        Flush(window);
        Assert.True(vm.IsEmpty);
        Capture(window, "no-results");
        Press(window, PhysicalKey.Escape);
        Assert.Equal("", vm.SearchText);
        Assert.Equal(4, vm.Rows.Count);

        VerifyMenus(window, vm);
        VerifySettings(window, sidebar, vm, services, login);
        vm.NavigateCommand.Execute(MainViewModel.FilterAll);
        vm.SelectedTheme = ThemeChoice.Dark;
        Flush(window);
        Assert.Equal(ThemeVariant.Dark, window.ActualThemeVariant);
        Capture(window, "dashboard-dark");
        vm.SelectedTheme = ThemeChoice.Light;
        VerifySizes(window, vm, editor, header);
        Assert.Equal(3, backend.Calls);
        window.Close();
    }


    [Fact]
    public Task New_schedule_can_be_saved_paused_then_enabled_from_the_list() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 420, Height = 480 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        Flush(window);
        Press(window, PhysicalKey.N, RawInputModifiers.Control);
        vm.SelectedAction = ActionStyle.Of(PowerAction.Shutdown);
        vm.Name = "稍后启用";
        var editor = Get<ScheduleEditor>(window, "Editor");
        Click(window, Get<ToggleButton>(editor, "EnabledSwitch"));
        Assert.False(vm.IsActive);
        Assert.Equal(UiText.Get("PausedHint"), vm.Preview);
        Capture(window, "new-paused");
        Click(window, Get<Button>(editor, "SaveButton"));
        Assert.False(vm.IsEditorOpen);
        Assert.False(Assert.Single(services.Schedules.All()).Enabled);
        Assert.True(Assert.Single(vm.Rows).IsPaused);
        Assert.Equal(0, backend.Registrations);
        Assert.Equal(UiText.Get("LocalTime"), vm.ClockLabel);

        var list = Get<ListBox>(Get<SchedulePage>(window, "Schedules"), "ScheduleList");
        var toggle = list.GetVisualDescendants().OfType<Button>().Single(b => b.Classes.Contains("switch"));
        Click(window, toggle);
        Assert.True(Assert.Single(services.Schedules.All()).Enabled);
        Assert.True(Assert.Single(vm.Rows).IsUpcoming);
        Assert.Equal(1, backend.Registrations);
        Assert.Equal(UiText.Get("NextEvent"), vm.ClockLabel);
        window.Close();
    });

    [Fact]
    public Task Editing_preferences_preserves_legacy_power_settings() => session.Run(folder =>
    {
        var (services, clock, backend, _) = Fixture(folder);
        services.Settings = services.Settings with
        {
            ReminderSeconds = 900, IdleThresholdSeconds = 0, PauseForActiveUse = true, Theme = "unsupported",
        };
        var window = new MainWindow();
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        Flush(window);
        Assert.Equal(ThemeChoice.System, vm.SelectedTheme);
        Assert.False(vm.SettingPauseForActiveUse);
        vm.SelectedTheme = ThemeChoice.Dark;
        vm.SelectedLanguage = UiText.Preference("fr");
        Assert.Equal(900, services.Settings.ReminderSeconds);
        Assert.Equal(0, services.Settings.IdleThresholdSeconds);
        vm.SettingPauseForActiveUse = true;
        Assert.True(services.Settings.PauseForActiveUse);
        Assert.True(services.Settings.IdleThresholdSeconds > 0);

        vm.NavigateCommand.Execute("Settings");
        Get<TextBox>(window, "SearchBox").Focus();
        Assert.True(vm.IsSettings);
        Press(window, PhysicalKey.K, RawInputModifiers.Control);
        Assert.True(vm.IsAll);
        clock.Elapsed = TimeSpan.FromHours(4) + TimeSpan.FromMinutes(55);
        vm.NewScheduleCommand.Execute(null);
        vm.InCommand.Execute("15");
        Assert.True(vm.IsOnce);
        Assert.Equal(new DateTime(2026, 12, 20), vm.Date);
        Assert.Equal(new TimeSpan(0, 10, 0), vm.Time);
        Assert.Equal(0, backend.Calls);
        vm.CancelEditCommand.Execute(null);
        Assert.True(vm.Dialog?.IsDiscardEditor);
        vm.ConfirmCommand.Execute(null);
        window.Close();
    });

    static Point Centre(Window window, Control control)
    {
        Assert.True(control.IsEffectivelyVisible, $"{control.Name} not visible");
        var point = control.TranslatePoint(new Point(control.Bounds.Width / 2, control.Bounds.Height / 2), window)!.Value;
        Assert.True(window.Bounds.Contains(point), $"{control.Name} {point} outside {window.Bounds}");
        return point;
    }

    static void Click(Window window, Control control)
    {
        Flush(window);
        if (control.FindAncestorOfType<ScrollViewer>() is { Name: "InspectorScroll" })
        {
            control.BringIntoView();
            Flush(window);
        }
        var point = Centre(window, control);
        window.MouseMove(point);
        window.MouseDown(point, MouseButton.Left);
        window.MouseUp(point, MouseButton.Left);
        Flush(window);
    }

    static void Press(Window window, PhysicalKey key, RawInputModifiers modifiers = RawInputModifiers.None)
    {
        window.KeyPressQwerty(key, modifiers);
        if (window.IsVisible) window.KeyReleaseQwerty(key, modifiers);
        Flush(window);
    }


    static void VerifyMenus(MainWindow window, MainViewModel vm)
    {
        var theme = Get<Button>(window, "ThemeButton");
        Click(window, theme);
        Assert.True(theme.Flyout!.IsOpen);
        var menu = Get<ThemeOptions>(window, "ThemeMenu");
        Capture(window, "theme-menu");
        Click(window, Get<Button>(menu, "DarkButton"));
        Assert.Equal(ThemeChoice.Dark, vm.SelectedTheme);
        Assert.False(theme.Flyout.IsOpen);
        Click(window, theme);
        Click(window, Get<Button>(menu, "LightButton"));
        Assert.Equal(ThemeChoice.Light, vm.SelectedTheme);
        var filter = Get<ComboBox>(Get<SchedulePage>(window, "Schedules"), "ActionFilter");
        Click(window, filter);
        Assert.True(filter.IsDropDownOpen);
        Capture(window, "action-menu");
        filter.SelectedIndex = 2;
        filter.IsDropDownOpen = false;
        Flush(window);
        Assert.Equal(PowerAction.Sleep, Assert.Single(vm.Rows).Entry.Action);
        filter.SelectedIndex = 0;

        window.Width = 420;
        window.Height = 480;
        Flush(window);
        var menuButton = Get<Button>(window, "MenuButton");
        Click(window, menuButton);
        Assert.True(window.CompactMenu.IsEffectivelyVisible);
        Capture(window, "compact-menu");
        var nav = Get<Sidebar>(window, "CompactNav");
        Click(window, Get<Button>(nav, "NavSettings"));
        Assert.True(vm.IsSettings);
        Assert.False(window.CompactMenu.IsVisible);
        Capture(window, "settings-compact");
        Click(window, menuButton);
        Click(window, Get<Button>(nav, "NavAll"));
        Assert.True(vm.IsAll);
        window.Width = 1200;
        window.Height = 800;
        Flush(window);
    }

    static void VerifySettings(MainWindow window, Sidebar sidebar, MainViewModel vm, AppServices services, FakeLogin login)
    {
        var preferences = Get<SettingsPage>(window, "Preferences");
        Click(window, Get<Button>(sidebar, "NavSettings"));
        Assert.True(vm.IsSettings);
        Capture(window, "settings");
        var light = Get<Button>(preferences, "ChooseLight");
        Click(window, Get<Button>(preferences, "ChooseDark"));
        Assert.Equal(ThemeChoice.Dark, vm.SelectedTheme);
        Assert.Equal("Dark", AppSettings.Load(Path.Combine(services.DataDirectory, "settings.json")).Theme);
        Capture(window, "settings-dark");
        Click(window, Get<Button>(preferences, "ChooseSystem"));
        Assert.Equal(ThemeVariant.Default, Application.Current!.RequestedThemeVariant);
        Click(window, light);
        Assert.Equal(ThemeVariant.Light, window.ActualThemeVariant);

        var scroll = Get<ScrollViewer>(preferences, "SettingsScroll");
        Get<NumericUpDown>(preferences, "SettingReminderSecondsField").Value = 95;
        Get<NumericUpDown>(preferences, "SettingIdleSecondsField").Value = 75;
        Assert.Equal(95, services.Settings.ReminderSeconds);
        Assert.Equal(75, services.Settings.IdleThresholdSeconds);
        var simulation = Get<ToggleButton>(preferences, "SettingDryRunSwitch");
        var explanation = Get<TextBlock>(preferences, "ModeExplanation");
        Assert.Equal(UiText.Get("DryMode"), AutomationProperties.GetName(simulation));
        Assert.Equal(UiText.Get("DryOff"), explanation.Text);
        Click(window, simulation);
        Assert.True(services.Settings.DryRun);
        Assert.Equal(UiText.Get("DryMode"), AutomationProperties.GetName(simulation));
        Assert.Equal(UiText.Get("DryHelp"), explanation.Text);
        var protect = Get<ToggleButton>(preferences, "SettingPauseForActiveUseSwitch");
        protect.BringIntoView();
        Flush(window);
        Click(window, protect);
        Assert.False(services.Settings.PauseForActiveUse);
        Assert.False(Get<NumericUpDown>(preferences, "SettingIdleSecondsField").IsEffectivelyEnabled);
        Capture(window, "settings-power");
        Click(window, protect);
        Assert.True(services.Settings.PauseForActiveUse);
        scroll.ScrollToEnd();
        Flush(window);
        Capture(window, "settings-more");
        Click(window, Get<ToggleButton>(preferences, "SettingStartAtLoginSwitch"));
        Assert.True(login.IsEnabled);
        vm.SettingDryRun = false;
        Click(window, Get<Button>(sidebar, "NavAbout"));
        Assert.True(vm.IsAbout);
        Capture(window, "about");
        var page = Get<AboutPage>(window, "InfoPage");
        var credit = Get<TextBlock>(page, "ProductCredit");
        credit.BringIntoView();
        Flush(window);
        Assert.Equal("TentTimer © 2026 FordGantt · MIT", credit.Text);
        Assert.DoesNotContain(page.GetVisualDescendants().OfType<TextBlock>(),
            block => block.Text?.Contains(AppPaths.LegacyProductName, StringComparison.OrdinalIgnoreCase) == true);
        Capture(window, "about-footer");
    }

    static void VerifySizes(MainWindow window, MainViewModel vm, ScheduleEditor editor, ComboBox language)
    {
        foreach (var (width, height) in new[] { (1024, 660), (900, 560), (680, 510), (520, 720), (420, 480) })
        {
            window.Width = width;
            window.Height = height;
            Flush(window);
            Assert.Equal(width, window.Bounds.Width);
            Assert.Equal(height, window.Bounds.Height);
            Capture(window, $"dashboard-{width}");
            if (width == 900) Capture(window, "dashboard-150", 1.5);
            foreach (var lang in new[] { "zh-Hans", "en", "de", "fr", "pt-BR", "ar" })
            {
                language.SelectedItem = UiText.Preference(lang);
                Flush(window);
                Assert.Equal(lang, UiText.Current.Code);
                Centre(window, Get<Button>(window, "ThemeButton"));
                Centre(window, Get<ComboBox>(Get<SchedulePage>(window, "Schedules"), "ActionFilter"));
                Assert.True(Get<TextBox>(window, "SearchBox").Bounds.Width > 35);
                if (width == 420) Capture(window, lang + "-narrow");
                Press(window, PhysicalKey.N, RawInputModifiers.Control);
                Assert.True(vm.IsEditorOpen);
                var save = Get<Button>(editor, "SaveButton");
                var centre = Centre(window, save);
                Assert.InRange(centre.Y + save.Bounds.Height / 2, 0, window.Bounds.Height);
                Assert.InRange(centre.X + save.Bounds.Width / 2, 0, window.Bounds.Width);
                if (width == 420)
                {
                    Capture(window, lang + "-narrow-editor");
                    Get<ScrollViewer>(editor, "EditorScroll").ScrollToEnd();
                    Capture(window, lang + "-narrow-days");
                }
                Press(window, PhysicalKey.Escape);
                Assert.False(vm.IsEditorOpen);
            }
            language.SelectedItem = UiText.Preference("zh-Hans");
        }
        window.Width = 1200;
        window.Height = 800;
        Flush(window);
    }
}
