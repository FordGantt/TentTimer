using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using Avalonia.Styling;
using Avalonia.Threading;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests(DesktopSession session) : IClassFixture<DesktopSession>
{
    // No desktop lifetime: no tray, login hook, update checks or real scheduler.
    sealed class TestBackend : IScheduleBackend
    {
        public int Calls { get; private set; }
        public int Registrations { get; private set; }
        public void Register(Schedule schedule, DateTimeOffset runAt)
        {
            Calls++;
            Registrations++;
        }
        public void Unregister(Guid scheduleId) => Calls++;
    }

    [Fact]
    public Task Language_changes_preserve_open_drafts_and_schedules() => session.Run(VerifyLanguages);

    [Fact]
    public Task Keyboard_pointer_and_responsive_layouts() => session.Run(VerifyDesktop);

    [Fact]
    public Task Schedule_actions_and_registration_failures() => session.Run(ScheduleWorkflow.Verify);

    [Fact]
    public Task Activity_choices() => session.Run(_ =>
    {
        UiText.SetLanguage("zh-Hans");
        VerifyPrompts();
    });

    static T OwnedDialog<T>(Window owner) where T : Window
    {
        PumpUntil(() => owner.OwnedWindows.OfType<T>().Any(w => w.IsVisible));
        var dialog = owner.OwnedWindows.OfType<T>().Single(w => w.IsVisible);
        Flush(dialog);
        return dialog;
    }

    static void VerifyLanguages(string directory)
    {
        var log = new FileLog(Path.Combine(directory, "test.log"));
        var backend = new TestBackend();
        var schedules = new ScheduleService(
            new JsonScheduleStore(Path.Combine(directory, "schedules.json")),
            new JsonHistoryStore(Path.Combine(directory, "history.json")), backend, TimeProvider.System, log);
        var settingsFile = Path.Combine(directory, "settings.json");
        File.WriteAllText(settingsFile, """{"DryRun":true,"ShutdownGraceSeconds":135,"CheckForUpdates":false}""");
        var settings = AppSettings.Load(settingsFile);
        Assert.Equal("", settings.Language);
        var services = new AppServices
        {
#if WINDOWS
            AutomationAuthority = new MemoryAuthority(),
#endif
            DataDirectory = directory,
            Settings = settings,
            Capabilities = new(true, false, true, false, false, true),
            LoginItem = null,
            Log = log,
            Power = new DryRunPowerController(log),
            Schedules = schedules,
            SleepRequests = new SleepRequestMarker(Path.Combine(directory, "sleep.txt"), TimeProvider.System),
            Runner = null!, // The test must never run system actions.
        };

        var updater = new Updater(log);
        var window = new MainWindow();
        using var vm = new MainViewModel(services, updater);
        window.DataContext = vm;
        window.Show();
        Flush(window);
        var picker = Get<ComboBox>(Get<LanguagePicker>(window, "HeaderLanguage"), "LanguageChoice");
        var editor = Get<ScheduleEditor>(window, "Editor");
        var heading = Get<TextBlock>(window, "PageName");
        Assert.True(vm.SelectedLanguage.IsSystem);
        Assert.Equal(UiText.Languages[0], picker.SelectedItem);
        var header = editor.FindControl<TextBlock>("EditorHeading")!;
        Assert.Equal(UiText.Languages.Count, picker.ItemCount);

        var wake = new Schedule { Name = "Wake", UseActionName = true, Action = PowerAction.Wake, Time = new(7, 30) };
        Assert.Empty(schedules.Save(wake));
        Assert.Empty(schedules.Save(new Schedule { Name = "Night · 晚安", Action = PowerAction.Sleep, Time = new(23, 30) }));
        schedules.Record(new RunRecord { Name = "Home", Outcome = RunOutcome.Done, Action = PowerAction.Wake,
            Detail = "Woke the computer on schedule", RanAt = DateTimeOffset.Now.AddHours(-1) });
        vm.SelectedFilter = vm.Filters[1];
        vm.SelectedActionFilter = vm.ActionFilters[1];
        vm.EditCommand.Execute(vm.Rows.Single());
        vm.Name = "新计划 · draft";
        var time = vm.Time;
        var dayFlags = vm.Days.Select(d => d.IsSelected).ToArray();
        var callCount = backend.Calls;

        foreach (var lang in UiText.Languages.Where(l => !l.IsSystem))
        {
            picker.IsDropDownOpen = true;
            picker.SelectedItem = lang;
            picker.IsDropDownOpen = false;
            Flush(window);
            Assert.Equal(lang, vm.SelectedLanguage);
            Assert.Equal(lang, UiText.Current);
            Assert.Equal(settings with { Language = lang.Code }, AppSettings.Load(settingsFile));
            Assert.Equal(UiText.Get("EditSchedule"), header.Text);
            Assert.Equal(UiText.Get("UpcomingSchedules"), heading.Text);
            Assert.Equal(UiText.Get("WakeDisabled"), vm.WakeNotes.Last());
            Assert.Equal(UiText.Get("Wake"), vm.Rows.Single().Name);
            Assert.Equal(UiText.Get("Upcoming"), vm.SelectedFilter.Label);
            Assert.Equal(PowerAction.Wake, vm.SelectedActionFilter.Action);
            Assert.Equal(wake.Id, vm.EditingId);
            Assert.Equal("新计划 · draft", vm.Name);
            Assert.Equal(dayFlags, vm.Days.Select(d => d.IsSelected));
            Assert.Equal(time, vm.Time);
            Assert.Contains(UiText.Get("Wake"), vm.Preview);
            Assert.Equal(lang.Code == "ar" ? FlowDirection.RightToLeft : FlowDirection.LeftToRight, window.FlowDirection);
            Assert.Equal(callCount, backend.Calls);

            vm.SelectedActionFilter = vm.ActionFilters[0];
            vm.SelectedFilter = vm.Filters[0];
            Assert.Contains(vm.Rows, r => r.Name == "Night · 晚安");
            Assert.Contains(vm.Rows, r => r.IsPast && r.DetailText == UiText.Get("Woke"));
            Capture(window, lang.Code);
            Assert.Equal(UiText.Get("AllSchedules"), heading.Text);
            vm.IsOnce = true;
            vm.Date = DateTime.Today.AddDays(5);
            Flush(window);
            Assert.Equal(DateTime.Today.AddDays(5), vm.Date);
            Assert.Contains(vm.Date.Value.ToString(UiText.Get("DatePattern"), UiText.Culture), vm.Preview);
            Assert.Equal(vm.Date, editor.FindControl<CalendarDatePicker>("DatePicker")!.SelectedDate);
            if (lang.Code == "zh-Hans" || lang.Code == "ar")
            {
                window.Height = 1000;
                Capture(window, lang.Code + "-date");
                var calendar = editor.FindControl<CalendarDatePicker>("DatePicker")!;
                calendar.IsDropDownOpen = true;
                Capture(window, lang.Code + "-calendar");
                calendar.IsDropDownOpen = false;
            }
            vm.IsOnce = false;
            window.Width = 900;
            window.Height = 560;
            Capture(window, lang.Code + "-small");
            var primary = editor.FindControl<Button>("SaveButton")!;
            var point = primary.TranslatePoint(default, window)!.Value;
            Assert.InRange(point.Y + primary.Bounds.Height, 1, window.Bounds.Height);
            window.Width = 1200;
            window.Height = 800;
            vm.SelectedFilter = vm.Filters[1];
            vm.SelectedActionFilter = vm.ActionFilters[1];
        }
        picker.SelectedItem = UiText.Preference("");
        Flush(window);
        Assert.Equal("", AppSettings.Load(settingsFile).Language);
        Assert.True(vm.SelectedLanguage.IsSystem);
        vm.IsOnce = true;
        vm.Date = DateTime.Today.AddDays(19);
        vm.SearchText = "a";
        foreach (var code in new[] { "en", "zh-Hans", "de", "ar", "ja" })
        {
            picker.SelectedItem = UiText.Preference(code);
            Flush(window);
            Assert.Equal("a", vm.SearchText);
            Assert.True(vm.IsOnce);
            Assert.Equal(DateTime.Today.AddDays(19), vm.Date);
            Assert.Equal(vm.Date, editor.FindControl<CalendarDatePicker>("DatePicker")!.SelectedDate);
            Assert.Equal(time, vm.Time);
            Assert.Equal(wake.Id, vm.EditingId);
        }
        vm.SearchText = "";
        picker.SelectedItem = UiText.Preference("zh-Hans");
        vm.CancelEditCommand.Execute(null);
        Assert.True(vm.Dialog?.IsDiscardEditor);
        vm.ConfirmCommand.Execute(null);
        vm.SelectedFilter = vm.Filters[0];
        vm.SelectedActionFilter = vm.ActionFilters[0];
        vm.SettingDryRun = false; // Fake controller and backend, normal visual state.
        Capture(window, "zh-new");
        picker.IsDropDownOpen = true;
        Flush(window);
        Assert.True(picker.IsDropDownOpen);
        Capture(window, "zh-picker");
        picker.IsDropDownOpen = false;
        window.RequestedThemeVariant = ThemeVariant.Dark;
        Capture(window, "zh-dark");
        window.RequestedThemeVariant = ThemeVariant.Light;
        window.Width = 900;
        window.Height = 560;
        Capture(window, "zh-small");
        foreach (var lang in UiText.Languages.Skip(1))
        {
            picker.SelectedItem = lang;
            vm.NavigateCommand.Execute("Settings");
            Capture(window, lang.Code + "-settings");
            Assert.Equal(UiText.Get("Settings"), heading.Text);
            vm.NavigateCommand.Execute(MainViewModel.FilterAll);
        }
        picker.SelectedItem = UiText.Preference("zh-Hans");
        window.Close();

        var restored = AppSettings.Load(settingsFile);
        services.Settings = restored;
        UiText.SetLanguage(restored.Language);
        var second = new MainWindow();
        using var reopened = new MainViewModel(services, updater);
        second.DataContext = reopened;
        second.Show();
        Flush(second);
        Assert.Equal(UiText.Preference("zh-Hans"), Get<ComboBox>(Get<LanguagePicker>(second, "HeaderLanguage"), "LanguageChoice").SelectedItem);
        second.Close();
        Assert.Equal("zh-Hans", reopened.SelectedLanguage.Code);
        Assert.Equal("新建计划", reopened.EditorTitle);
        Assert.Equal(callCount, backend.Calls);
    }

    static T Get<T>(Control scope, string name) where T : Control =>
        scope.FindControl<T>(name) ?? throw new InvalidOperationException($"Missing {name} on {scope}");

    static void Flush(Window window)
    {
        Dispatcher.UIThread.RunJobs();
        window.UpdateLayout();
    }

    static void Capture(Window window, string name, double scale = 1)
    {
        Flush(window);
        if (Environment.GetEnvironmentVariable("TENTTIMER_TEST_ARTIFACTS") is not { Length: > 0 } output) return;
        Directory.CreateDirectory(output);
        using var bitmap = new RenderTargetBitmap(PixelSize.FromSize(window.Bounds.Size, scale), new Vector(96 * scale, 96 * scale));
        bitmap.Render(window);
        bitmap.Save(Path.Combine(output, name + ".png"), PngBitmapEncoderOptions.Default);
    }
}
