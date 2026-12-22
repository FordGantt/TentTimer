using Avalonia.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using TentTimer.Core;
using Velopack;
using Velopack.Sources;

namespace TentTimer.App;

/// <summary>
/// Looks for a newer release on GitHub, downloads it in the background and installs it on restart (or on quit).
/// Installed and portable releases have a Velopack manifest. Developer builds do not.
/// </summary>
public sealed class Updater(ILog log) : ObservableObject
{
    // Defer platform discovery until the application needs the installation state.
    readonly Lazy<UpdateManager> updates = new(() => new UpdateManager(ReleaseSource()));
    internal static GithubSource ReleaseSource(IFileDownloader? downloader = null) =>
        new(AppInfo.ReleaseRepository, accessToken: null, prerelease: false, downloader);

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
        statusArgs = args;
        OnPropertyChanged(nameof(HasStatus));
        RefreshLanguage();
    }

    public void RefreshLanguage() => OnPropertyChanged(nameof(Status));

    public bool IsInstalled => Manager.IsInstalled;
    public bool IsUpdateReady => ready is not null;
    public string ReadyVersion => ready?.TargetFullRelease.Version.ToString() ?? "";

    public async Task CheckAsync()
    {
        if (!IsInstalled)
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
                Dispatcher.UIThread.Post(() =>
                {
                    // The last queued progress message may arrive after the download finishes.
                    if (checking && ready is null) SetStatus("Downloading", version, percent);
                }));

            ready = info;
            OnPropertyChanged(nameof(ReadyVersion));
            OnPropertyChanged(nameof(IsUpdateReady));
            SetStatus("UpdateReady", version);
        }
        catch (HttpRequestException e) when (e.StatusCode == System.Net.HttpStatusCode.NotFound)
        {
            log.Write("No public release feed found on GitHub.");
            SetStatus("UpdateUnavailable");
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
