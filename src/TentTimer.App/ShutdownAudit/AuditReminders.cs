#if WINDOWS
using Avalonia.Controls;
using Avalonia.Threading;
using TentTimer.Core;
using TentTimer.Platform.Windows;

namespace TentTimer.App.ShutdownAudit;

/// <summary>
/// Lives with the tray process, independently of the main window. Wait for real desktop
/// availability and collapse repeated resume and unlock signals into one notification.
/// </summary>
internal sealed class AuditReminders : IDisposable
{
    readonly AppServices services;
    readonly AuditPreferences preferences;
    readonly Func<DesktopState> desktop;
    readonly Func<DateTimeOffset?> lastSignIn;
    readonly Func<bool, Action, Action, IDisposable> subscribe;
    readonly Func<ShutdownLog, Window> createWindow;
    readonly TimeSpan delay;
    IDisposable? listener;
    CancellationTokenSource? settling;
    ShutdownReminder? pending;
    bool wakeEnabled;
    bool disposed;
    Window? visible;
    ShutdownReminder? presentedFor;
    Guid? lastShown;

    internal AuditReminders(AppServices services, AuditPreferences preferences,
        Func<DesktopState>? desktop = null, Func<DateTimeOffset?>? lastSignIn = null,
        Func<bool, Action, Action, IDisposable>? subscribe = null, Func<ShutdownLog, Window>? createWindow = null,
        TimeSpan? settlingDelay = null)
    {
        this.services = services;
        this.preferences = preferences;
        this.desktop = desktop ?? (() => WindowsSession.Current);
        this.lastSignIn = lastSignIn ?? (() => WindowsSession.LastSignIn);
        this.subscribe = subscribe ?? ((wake, resumed, ready) => new WindowsAuditSignals(wake, resumed, ready));
        this.createWindow = createWindow ?? CreateWindow;
        delay = settlingDelay ?? TimeSpan.FromMilliseconds(900);

        preferences.Changed += Changed;
        try
        {
            var options = preferences.Archive.Options();
            Configure(options, startup: true);
            if (options.Detect) _ = Task.Run(Prune);
        }
        catch (Exception ex) { Log(ex); }
    }

    Window CreateWindow(ShutdownLog record) =>
        new AuditReminderWindow(preferences.Archive, record);

    void Prune()
    {
        try { preferences.Archive.Prune(); }
        catch (Exception ex) { Log(ex); }
    }

    void Changed(ShutdownAuditOptions options)
    {
        if (disposed) return;
        try { Configure(options, startup: false); }
        catch (Exception ex) { Log(ex); }
    }

    void Configure(ShutdownAuditOptions options, bool startup)
    {
        if (presentedFor == ShutdownReminder.SignIn && !options.RemindAtSignIn ||
            presentedFor == ShutdownReminder.Resume && !options.RemindAfterResume)
            visible?.Close();
        if (!startup && options.RemindAfterResume == wakeEnabled && pending is null) return;
        settling?.Cancel();
        listener?.Dispose();
        listener = null;
        wakeEnabled = options.RemindAfterResume;
        if (startup && options.RemindAtSignIn) pending = ShutdownReminder.SignIn;
        if (!options.RemindAtSignIn && pending == ShutdownReminder.SignIn ||
            !wakeEnabled && pending == ShutdownReminder.Resume) pending = null;
        if (!wakeEnabled && pending is null) return;

        listener = subscribe(wakeEnabled, () => Dispatcher.UIThread.Post(OnResume),
            () => Dispatcher.UIThread.Post(CheckPending));
        CheckPending();
    }

    void OnResume()
    {
        if (!wakeEnabled || disposed) return;
        pending = ShutdownReminder.Resume;
        CheckPending();
    }

    async void CheckPending()
    {
        if (disposed || pending is not { } trigger) return;
        settling?.Cancel();
        using var check = new CancellationTokenSource();
        settling = check;
        try
        {
            // Resume may arrive before Windows has repainted the selected session.
            // If locked, stop immediately and let a session-switch notification wake us.
            for (int attempt = 0; attempt < 4; ++attempt)
            {
                if (delay > TimeSpan.Zero) await Task.Delay(delay * (attempt + 1), check.Token);
                if (check.IsCancellationRequested) return;
                var state = desktop();
                if (state is DesktopState.Locked or DesktopState.LoggedOut) return;
                if (state != DesktopState.Ready) continue;
                var signIn = trigger == ShutdownReminder.SignIn ? lastSignIn() : null;
                if (trigger == ShutdownReminder.SignIn && signIn is null) continue;

                var record = await Task.Run(() => preferences.Archive.ForReminder(trigger, signIn), check.Token);
                if (check.IsCancellationRequested || disposed || desktop() != DesktopState.Ready) return;
                pending = null;
                if (!wakeEnabled)
                {
                    listener?.Dispose();
                    listener = null;
                }
                if (record is null || lastShown == record.Id) return;
                visible?.Close();
                var popup = createWindow(record);
                visible = popup;
                presentedFor = trigger;
                popup.Closed += (_, _) =>
                {
                    if (visible != popup) return;
                    visible = null;
                    presentedFor = null;
                };
                popup.Show();
                lastShown = record.Id;
                preferences.Archive.MarkPresented(record);
                return;
            }
        }
        catch (OperationCanceledException) when (check.IsCancellationRequested) { }
        catch (Exception ex) { Log(ex); }
        finally
        {
            if (ReferenceEquals(settling, check)) settling = null;
        }
    }

    void Log(Exception error)
    {
        try { services.Log.Write($"Shutdown reminder unavailable ({error.GetType().Name})"); }
        catch (Exception) { /* Keep the tray usable if its data directory is unavailable. */ }
    }

    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        preferences.Changed -= Changed;
        settling?.Cancel();
        listener?.Dispose();
        visible?.Close();
    }
}
#endif
