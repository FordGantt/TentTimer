using System.Text;
using Avalonia.Controls;
using TentTimer.App.Views;
using TentTimer.Core;
using Velopack.Logging;
using Velopack.Sources;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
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

public class ReleaseSourceTests
{
    [Fact]
    public async Task Only_stable_releases_from_our_windows_channel_are_selected()
    {
        var downloader = new RecordedResponses();
        var source = Updater.ReleaseSource(downloader);
        var feed = await source.GetReleaseFeed(NullVelopackLogger.Instance, "TentTimer", "win-x64", null, null);
        Assert.Equal("https://api.github.com/repos/FordGantt/TentTimer/releases", downloader.Requests[0].GetLeftPart(UriPartial.Path));
        Assert.Equal("/stable/releases.win-x64.json", downloader.Requests[1].AbsolutePath);
        Assert.Equal("TentTimer-1.0.1-win-x64-full.nupkg", Assert.Single(feed.Assets).FileName);
    }

    // Drive the real GitHub source without contacting GitHub or applying an update.
    sealed class RecordedResponses : IFileDownloader
    {
        public List<Uri> Requests { get; } = [];

        public Task<string> DownloadString(string url, IDictionary<string, string>? headers, double timeout)
        {
            Requests.Add(new Uri(url));
            return Task.FromResult(Requests.Count == 1 ? """
                [
                  {"prerelease":true,"tag_name":"v2.0.0-beta","assets":[
                    {"name":"releases.win-x64.json","browser_download_url":"https://example.org/beta/releases.win-x64.json"}]},
                  {"prerelease":false,"tag_name":"v1.0.1","assets":[
                    {"name":"releases.win-x64.json","browser_download_url":"https://example.org/stable/releases.win-x64.json"},
                    {"name":"TentTimer-1.0.1-win-x64-full.nupkg","browser_download_url":"https://example.org/stable/package"}]}
                ]
                """ : """
                {"Assets":[{"PackageId":"TentTimer","Version":"1.0.1","Type":"Full","FileName":"TentTimer-1.0.1-win-x64-full.nupkg"}]}
                """);
        }

        public async Task<byte[]> DownloadBytes(string url, IDictionary<string, string>? headers, double timeout) =>
            Encoding.UTF8.GetBytes(await DownloadString(url, headers, timeout));

        public Task DownloadFile(string url, string targetFile, Action<int> progress, IDictionary<string, string>? headers,
            double timeout, CancellationToken cancelToken) => throw new InvalidOperationException("Unexpected package download.");
    }
}
