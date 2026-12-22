#if WINDOWS
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.VisualTree;
using TentTimer.App.Advanced;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Theory]
    [InlineData(1200, 830, 1.0, "zh-Hans", false)]
    [InlineData(920, 720, 1.25, "en", true)]
    [InlineData(710, 610, 1.5, "de", true)]
    [InlineData(490, 540, 1.75, "ar", false)]
    [InlineData(420, 480, 2.0, "ru", true)]
    public Task Wake_consent_clicks_persist_without_enabling_system_tasks(
        int width, int height, double scale, string language, bool dark) => session.Run(folder =>
    {
        var (services, _, backend, login) = Fixture(folder);
        services.Settings = services.Settings with { Language = language, Theme = dark ? "Dark" : "Light" };
        UiText.SetLanguage(language);
        var window = new MainWindow { Width = width, Height = height };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        window.SetRenderScaling(scale);
        try
        {
            vm.OpenAdvancedCommand.Execute(null);
            Flush(window);
            ToggleButton Toggle(string name) => Feature<ToggleButton>(window, name + "Toggle");
            AutomationOptions Read() => AutomationFeature.Store(services).Load().Options;
            Assert.False(Toggle("WakeAuthentication").IsEnabled);
            HitFeature(window, "WakeAutomationToggle");
            HitFeature(window, "WakeAuthenticationToggle");
            var review = OwnedDialog<Window>(window);
            Assert.False(Read().WakeAuthentication);
            if (language == "zh-Hans") Capture(review, "wake-consent");
            review.Close();
            Flush(window);
            Assert.False(Read().WakeAuthentication);
            HitFeature(window, "WakeAuthenticationToggle");
            HitFeature(OwnedDialog<Window>(window), "ConfirmAction");
            PumpUntil(() => Read().WakeAuthentication);
            HitFeature(window, "JumpWake");
            Capture(window, "wake-auth-" + language, scale);
            HitFeature(window, "WakeAutomationToggle");
            Assert.False(Read().WakeAuthentication);
            Assert.False(Toggle("WakeAuthentication").IsEnabled);
            Assert.Equal(0, backend.Calls);
            Assert.False(login.IsEnabled);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task Changing_a_launch_target_arguments_or_step_kind_revokes_background_permission() => session.Run(folder =>
    {
        var editor = new StepWindow(new() { Kind = StepKind.Launch, RunInBackground = true, Target = @"C:\QA\Sample.exe" });
        editor.Show();
        try
        {
            var toggle = Feature<ToggleButton>(editor, "BackgroundLaunch");
            Assert.True(toggle.IsChecked);
            Feature<TextBox>(editor, "StepTarget").Text = @"C:\QA\Other.exe";
            Assert.False(toggle.IsChecked);
            HitFeature(editor, "BackgroundLaunch");
            Feature<TextBox>(editor, "StepArguments").Text = "--modified";
            Assert.False(toggle.IsChecked);
            HitFeature(editor, "BackgroundLaunch");
            Feature<ComboBox>(editor, "StepKind").SelectedIndex = (int)StepKind.Website;
            Assert.False(toggle.IsChecked);
        }
        finally { editor.Close(); }
    });

    [Fact]
    public Task Legacy_history_only_shows_supported_events_and_does_not_change_the_file() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var at = DateTimeOffset.UtcNow;
        var run = new AutomationRun(Guid.NewGuid(), Guid.NewGuid(), null, null, at, RunMode.Scheduled, false)
        {
            Status = RunStatus.Completed, Finished = at,
            Events = [
                new(1, StepKind.Launch, "SessionLocked", at),
                new(1, StepKind.Launch, "SessionReady", at),
                new(1, StepKind.Launch, "StepDone", at),
                new(0, null, "LockRequested", at),
                new(0, null, "Locked", at),
                new(0, null, "Privacy.Requested", at),
                new(0, null, "Privacy.Shown", at)
            ]
        };
        var journal = new AutomationJournal(services.DataDirectory);
        journal.Save(run);
        var old = run with { Id = Guid.NewGuid(), Events = [new(0, null, "Privacy.Shown", at)] };
        journal.Save(old);
        var files = Directory.GetFiles(Path.Combine(services.DataDirectory, "automation", "runs"), "*.json")
            .ToDictionary(path => path, File.ReadAllBytes);
        var history = new AutomationHistory(services);
        history.Show();
        try
        {
            HitFeature(history, "RunDetails" + run.Id.ToString("N"));
            Assert.DoesNotContain(history.GetVisualDescendants().OfType<Button>(),
                b => b.Name == "RunDetails" + old.Id.ToString("N"));
            var labels = history.GetVisualDescendants().OfType<TextBlock>()
                .Where(t => t.IsEffectivelyVisible && t.Text is not null).Select(t => t.Text!).ToArray();
            foreach (var key in new[] { "SessionLocked", "SessionReady", "StepDone" })
                Assert.Contains(labels, label => label.Contains(Words.Get(key)));
            Assert.DoesNotContain(labels, label => label.Contains(Words.Get("Unknown")));
            Assert.Equal(2, journal.Read().Count);
            foreach (var (file, bytes) in files) Assert.Equal(bytes, File.ReadAllBytes(file));
            Assert.Equal(0, backend.Calls);
        }
        finally { history.Close(); }
    });
}
#endif
