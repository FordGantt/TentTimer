using System.Net;
using System.Text.Json;
using Avalonia.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using TentTimer.App.Updates;
using TentTimer.Core;
using Velopack;
using Velopack.Exceptions;

namespace TentTimer.App;

/// <summary>
/// Looks for a newer release on GitHub, downloads it in the background and installs it on restart (or on quit).
/// Installed and portable releases have a Velopack manifest. Developer builds do not.
/// </summary>
public sealed class Updater : ObservableObject
{
    readonly ILog log;
    readonly Lazy<UpdateManager> updates;
    readonly string directory;
    readonly TimeProvider clock;
    readonly Func<Action, TimeSpan, IDisposable> schedule;
    IDisposable? timer;
    CancellationTokenSource? backgroundDownload;
    UpdateCheckState? state;
    bool automatic;
    int requestId;

    public Updater(ILog log) : this(log, () => new UpdateManager(new GitHubReleaseSource()),
        AppPaths.DataDirectory, TimeProvider.System, (callback, delay) => DispatcherTimer.RunOnce(callback, delay)) { }

    internal Updater(ILog log, Func<UpdateManager> create, string directory, TimeProvider clock,
        Func<Action, TimeSpan, IDisposable> schedule)
    {
        this.log = log;
        updates = new(create);
        this.directory = directory;
        this.clock = clock;
        this.schedule = schedule;
    }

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
    public bool IsChecking { get => checking; private set => SetProperty(ref checking, value); }
    public bool IsUpdateReady => ready is not null;
    public string ReadyVersion => ready?.TargetFullRelease.Version.ToString() ?? "";

    internal Task SetAutomaticAsync(bool value)
    {
        timer?.Dispose();
        timer = null;
        automatic = value && IsInstalled;
        if (!automatic) backgroundDownload?.Cancel();
        return automatic ? CheckAsync(manual: false) : Task.CompletedTask;
    }

    public Task CheckAsync() => CheckAsync(manual: true);

    async Task CheckAsync(bool manual)
    {
        if ((!manual && !automatic) || IsChecking || IsUpdateReady) return;
        if (!IsInstalled)
        {
            SetStatus("UpdateDev");
            return;
        }
        timer?.Dispose();
        timer = null;
        IsChecking = true;
        var id = ++requestId;
        var version = Manager.CurrentVersion?.ToString() ?? AppInfo.Version;
        var stage = "manifest";
        try
        {
            var now = clock.GetUtcNow();
            if (state is null)
            {
                try { state = UpdateCheckState.Load(directory, version, now); }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException)
                {
                    WriteLog($"Update timing cache unavailable ({e.GetType().Name}).");
                }
            }
            if (state is not null && now < state.NextCheck(automatic: !manual))
            {
                ShowResult(state);
                return;
            }

            SetStatus("Checking");
            var info = await Manager.CheckForUpdatesAsync();
            if (info is null)
            {
                Complete(UpdateResult.Current);
                return;
            }

            var target = info.TargetFullRelease.Version.ToString();
            if (!manual && !automatic)
            {
                SetStatus("UpdateAvailable", target);
                return;
            }
            stage = "package";
            WriteLog($"Update {target} found, downloading");
            using var download = manual ? null : new CancellationTokenSource();
            backgroundDownload = download;
            try
            {
                await Manager.DownloadUpdatesAsync(info, percent =>
                    Dispatcher.UIThread.Post(() =>
                    {
                        // A queued progress message must not replace the result of this or a later request.
                        if (requestId == id && IsChecking && ready is null) SetStatus("Downloading", target, percent);
                    }), download?.Token ?? CancellationToken.None);
            }
            catch (OperationCanceledException) when (download?.IsCancellationRequested == true)
            {
                SetStatus("UpdateAvailable", target);
                return;
            }
            finally { backgroundDownload = null; }

            ready = info;
            OnPropertyChanged(nameof(ReadyVersion));
            OnPropertyChanged(nameof(IsUpdateReady));
            SetStatus("UpdateReady", target);
            WriteLog($"Update {target} verified and ready to install.");
        }
        catch (Exception e)
        {
            var result = e switch
            {
                GitHubBackoff { StatusCode: HttpStatusCode.ServiceUnavailable } => UpdateResult.Busy,
                GitHubBackoff or HttpRequestException { StatusCode: HttpStatusCode.TooManyRequests } => UpdateResult.Limited,
                HttpRequestException { StatusCode: HttpStatusCode.Forbidden } => UpdateResult.Denied,
                HttpRequestException { StatusCode: HttpStatusCode.NotFound } => UpdateResult.Unavailable,
                HttpRequestException { HttpRequestError: HttpRequestError.ConfigurationLimitExceeded } => UpdateResult.Invalid,
                InvalidDataException or JsonException or FormatException or ChecksumFailedException => UpdateResult.Invalid,
                _ => UpdateResult.NetworkError
            };
            Complete(result, e);
        }
        finally
        {
            IsChecking = false;
            if (automatic && !IsUpdateReady)
            {
                // A quick off/on toggle can re-enable checks before cancellation completes.
                var remaining = state?.NextCheck(automatic: true) - clock.GetUtcNow() ?? TimeSpan.FromSeconds(30);
                timer = schedule(() => _ = CheckAsync(manual: false),
                    remaining > TimeSpan.Zero ? remaining : TimeSpan.FromSeconds(1));
            }
        }

        void Complete(UpdateResult result, Exception? error = null)
        {
            state = UpdateCheckState.After(version, clock.GetUtcNow(), result, state,
                (error as GitHubBackoff)?.Delay ?? default);
            ShowResult(state);
            var reason = error is HttpRequestException { StatusCode: { } status }
                ? $" http={(int)status}" : error is null ? "" : $" error={error.GetType().Name}";
            var nextAuto = automatic ? state.NextCheck(true).ToString("O") : "off";
            WriteLog($"Update check: source=GitHubReleases stage={stage} mode={(manual ? "manual" : "auto")} " +
                $"result={result}{reason} nextAuto={nextAuto} nextManual={state.NextCheck(false):O}");
            try { state.Save(directory); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                WriteLog($"Update timing cache not saved ({e.GetType().Name}).");
            }
        }
    }

    void ShowResult(UpdateCheckState result)
    {
        switch (result.Result)
        {
            case UpdateResult.Current:
                SetStatus("UpToDate", result.CheckedAt.ToLocalTime().ToString("HH:mm"));
                break;
            case UpdateResult.Limited:
            case UpdateResult.Busy:
                SetStatus(result.Result == UpdateResult.Limited ? "UpdateLimited" : "UpdateBusy",
                    result.NextCheck(automatic: false).ToLocalTime());
                break;
            case UpdateResult.Denied: SetStatus("UpdateDenied"); break;
            case UpdateResult.Unavailable: SetStatus("UpdateUnavailable"); break;
            case UpdateResult.Invalid: SetStatus("UpdateInvalid"); break;
            default: SetStatus("UpdateError"); break;
        }
    }

    void WriteLog(string text)
    {
        try { log.Write(text); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    public void RestartNow()
    {
        if (ready is null) return;
        WriteLog($"Restarting to install {ReadyVersion}");
        Manager.ApplyUpdatesAndRestart(ready.TargetFullRelease);
    }

    /// <summary>Installs a downloaded update after the app quits, without starting it again.</summary>
    public void ApplyOnExit()
    {
        _ = SetAutomaticAsync(false);
        if (ready is null) return;
        WriteLog($"Installing {ReadyVersion} after exit");
        Manager.WaitExitThenApplyUpdates(ready.TargetFullRelease, silent: true, restart: false);
    }
}
