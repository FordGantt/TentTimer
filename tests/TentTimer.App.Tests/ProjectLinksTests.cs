using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;
using Velopack;
using Velopack.Locators;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Theory]
    [InlineData("About", "zh-Hans", 920, 1.25)]
    [InlineData("Settings", "en", 420, 1.5)]
    public Task Update_panels_show_localized_retry_time_after_reopening(string page, string language, int width,
        double scale) => session.Run(folder =>
    {
        var (services, clock, backend, _) = Fixture(folder);
        var state = UpdateCheckState.After("1.0.1", clock.GetUtcNow(), UpdateResult.Limited, null,
            TimeSpan.FromMinutes(35));
        state.Save(folder);
        // Even if the cooldown regresses, this manager can only read the temporary local directory.
        var updater = new Updater(services.Log,
            () => new UpdateManager(folder, null, new TestVelopackLocator("TentTimer", "1.0.1", folder)),
            folder, clock, (_, _) => throw new InvalidOperationException("Automatic checks are off."));
        using var vm = new MainViewModel(services, updater);
        var window = new MainWindow { Width = width, Height = 620, DataContext = vm };
        try
        {
            window.Show();
            window.SetRenderScaling(scale);
            Flush(window);
            if (vm.IsDialogOpen) Click(window, window.ConfirmDialog);
            vm.NavigateCommand.Execute(page);
            Flush(window);
            vm.CheckForUpdatesCommand.Execute(null);
            vm.SelectedLanguage = UiText.Preference(language);
            Flush(window);
            var panel = window.GetVisualDescendants().OfType<UpdatePanel>().Single(p => p.IsEffectivelyVisible);
            var button = panel.GetVisualDescendants().OfType<Button>().Single(b => b.Command == vm.CheckForUpdatesCommand);
            button.BringIntoView();
            Flush(window);
            var expected = state.NextCheck(false).ToLocalTime().ToString("G", UiText.Culture);
            Assert.Contains(expected, updater.Status);
            var message = panel.GetVisualDescendants().OfType<TextBlock>().Single(t => t.Text == updater.Status);
            Assert.True(message.IsEffectivelyVisible);
            Assert.InRange(message.Bounds.Width, 1, panel.Bounds.Width);
            Assert.True(button.IsEffectivelyEnabled);
            Assert.Equal(0, backend.Calls);
            SpaceFrame(window, "update-retry-" + page);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task About_links_the_project_and_bug_report_separately_from_offline_notices() => session.Run(folder =>
    {
        var (services, _, _, _) = Fixture(folder);
        using var vm = ThemeModel(services);
        var window = new MainWindow { Width = 950, Height = 690, DataContext = vm };
        try
        {
            window.Show();
            Flush(window);
            if (vm.IsDialogOpen) Click(window, window.ConfirmDialog);
            vm.NavigateCommand.Execute("About");
            Flush(window);
            var page = window.InfoPage;
            ((ScrollViewer)page.Content!).ScrollToEnd();
            Flush(window);
            Assert.True(page.ProjectRow.IsEffectivelyVisible);
            Assert.True(page.ProjectRow.IsEffectivelyEnabled);
            Assert.Same(vm.OpenProjectCommand, page.ProjectRow.Command);
            Assert.Equal(UiText.Get("ProjectHome"), page.ProjectRow.Content);
            Assert.True(page.FeedbackRow.IsEffectivelyEnabled);
            Assert.True(page.ProjectRow.Bounds.Top < page.AttributionRow.Bounds.Top);
            Assert.Same(vm.OpenAttributionCommand, page.AttributionRow.Command);
            Assert.Same(vm.ReportBugCommand, page.FeedbackRow.Command);
            Assert.Equal(UiText.Get("ReportBug"), page.FeedbackRow.Content);
            SpaceFrame(window, "about-links");

            UiText.SetLanguage("en");
            Flush(window);
            Assert.Equal(UiText.Get("ReportBug"), page.FeedbackRow.Content);
            Assert.Equal(UiText.Get("ProjectHome"), page.ProjectRow.Content);
        }
        finally { window.Close(); }
    });
}
