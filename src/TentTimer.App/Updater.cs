using System.Reflection;
using Avalonia.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using TentTimer.Core;
using Velopack;
using Velopack.Sources;

namespace TentTimer.App;

public static class AppInfo
{
    // Attribution is local. An update feed must be explicitly provided when compiling.
    public static string AttributionPath => Path.Combine(AppContext.BaseDirectory, "NOTICE.txt");
    public static string? ReleaseRepository { get; } = ValidateRepository(typeof(AppInfo).Assembly
        .GetCustomAttributes<AssemblyMetadataAttribute>().FirstOrDefault(a => a.Key == "ReleaseRepository")?.Value);
    public static string BugReportUrl => ReleaseRepository is { } repo
        ? repo + "/issues/new?template=bug_report.yml"
        : Path.Combine(AppContext.BaseDirectory, "SUPPORT.txt");
    public static string Copyright { get; } =
        typeof(AppInfo).Assembly.GetCustomAttribute<AssemblyCopyrightAttribute>()!.Copyright;
    public static string Author { get; } =
        typeof(AppInfo).Assembly.GetCustomAttribute<AssemblyCompanyAttribute>()!.Company;

    internal static string? ValidateRepository(string? url) =>
        url is not null && System.Text.RegularExpressions.Regex.IsMatch(url,
            @"\Ahttps://github\.com/[a-zA-Z0-9-]+/TentTimer/?\z", System.Text.RegularExpressions.RegexOptions.IgnoreCase |
            System.Text.RegularExpressions.RegexOptions.CultureInvariant) ? url.TrimEnd('/') : null;

    /// <summary>The release version without the "+commit" suffix the SDK appends.</summary>
    public static string Version { get; } =
        (typeof(AppInfo).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion ?? "0.0.0")
        .Split('+')[0];
}

/// <summary>
/// Looks for a newer release on GitHub, downloads it in the background and installs it on restart (or on quit).
/// Only an installed copy can update itself; `dotnet run` builds just say so.
/// </summary>
public sealed partial class Updater(ILog log) : ObservableObject
{
    // A window can be rendered in isolation, without bootstrapping the installer.
    readonly Lazy<UpdateManager> updates = new(() => new UpdateManager(AppInfo.ReleaseRepository is { } repo
        ? (IUpdateSource)new GithubSource(repo, null, false)
        : new SimpleFileSource(new DirectoryInfo(AppContext.BaseDirectory))));
    UpdateManager Manager => updates.Value;
    UpdateInfo? ready;
    bool checking;

    string? statusKey;
    object[] statusArgs = [];
    public bool HasStatus => statusKey is not null;
    public string Status => statusKey is null ? "" : UiText.Format(statusKey, statusArgs);

    void SetStatus(string key, params object[] args)
    {
        statusKey = key;
        OnPropertyChanged(nameof(HasStatus));
        statusArgs = args;
        RefreshLanguage();
    }

    public void RefreshLanguage() => OnPropertyChanged(nameof(Status));

    [ObservableProperty] bool isUpdateReady;
    [ObservableProperty] string readyVersion = "";

    public bool IsInstalled => Manager.IsInstalled;

    public async Task CheckAsync()
    {
        if (AppInfo.ReleaseRepository is null)
        {
            SetStatus("UpdateLocal");
            return;
        }
        if (!Manager.IsInstalled)
        {
            SetStatus("UpdateDev");
            return;
        }
        if (checking || ready is not null) return;
        checking = true;
        try
        {
            SetStatus("Checking");
            var info = await Manager.CheckForUpdatesAsync();
            if (info is null)
            {
                SetStatus("UpToDate", DateTime.Now.ToString("HH:mm"));
                return;
            }

            var version = info.TargetFullRelease.Version.ToString();
            log.Write($"Update {version} found, downloading");
            await Manager.DownloadUpdatesAsync(info, percent =>
                Dispatcher.UIThread.Post(() => SetStatus("Downloading", version, percent)));

            ready = info;
            ReadyVersion = version;
            IsUpdateReady = true;
            SetStatus("UpdateReady", version);
        }
        catch (Exception e)
        {
            log.Write($"Update check failed: {e.Message}");
            SetStatus("UpdateError");
        }
        finally
        {
            checking = false;
        }
    }

    public void RestartNow()
    {
        if (ready is null) return;
        log.Write($"Restarting to install {ReadyVersion}");
        Manager.ApplyUpdatesAndRestart(ready.TargetFullRelease);
    }

    /// <summary>Installs a downloaded update after the app quits, without starting it again.</summary>
    public void ApplyOnExit()
    {
        if (ready is null) return;
        log.Write($"Installing {ReadyVersion} after exit");
        Manager.WaitExitThenApplyUpdates(ready.TargetFullRelease, silent: true, restart: false);
    }
}
