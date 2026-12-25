using TentTimer.Core;
#if WINDOWS
using TentTimer.Platform.Windows;
#else
using TentTimer.Platform.Mac;
#endif

namespace TentTimer.App;

/// <summary>Composition root: picks the platform layer and wires the shared services.</summary>
public sealed class AppServices
{
    public required AppSettings Settings { get; set; }
    public required ILog Log { get; init; }
    public required PowerCapabilities Capabilities { get; init; }
    internal ICapabilityProbe? WakeProbe { get; set; }
#if WINDOWS
    internal IAutomationAuthority AutomationAuthority { get; init; } = new WindowsAutomationAuthority();
    internal WindowsScheduleMonitor? ScheduleMonitor { get; init; }
#endif
    WakeTimerGuide? wakeGuide;
    internal WakeTimerGuide WakeGuide => wakeGuide ??= new(DataDirectory);
    public required IPowerController Power { get; init; }
    public required SleepRequestMarker SleepRequests { get; init; }
    public required ScheduleService Schedules { get; init; }
    public required ScheduledRunner Runner { get; init; }
    /// <summary>Null on an OS without a platform layer.</summary>
    public required ILoginItem? LoginItem { get; init; }
    public required string DataDirectory { get; init; }

    string SettingsPath => Path.Combine(DataDirectory, "settings.json");

    public void SaveSettings(AppSettings settings)
    {
        var modeChanged = Settings.DryRun != settings.DryRun || Settings.UseModernStandby != settings.UseModernStandby;
        settings.Save(SettingsPath);
        Settings = settings;
#if WINDOWS
        if (modeChanged) ScheduleMonitor?.Refresh();
#endif
        // A log failure must not turn a successful atomic settings write into a failed edit.
        try { Log.Write($"Settings changed (language: {settings.Language}, dry-run: {settings.DryRun}, native sleep: {settings.UseModernStandby})"); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            System.Diagnostics.Trace.WriteLine(error.Message);
        }
    }

    // The desktop window and --run are separate processes. A stale prompt must not restore a
    // deleted schedule, undo a pause, or perform a real action after dry-run has been enabled.
    internal void RecheckAfterPrompt(Schedule shown)
    {
        var current = Schedules.Find(shown.Id);
        if (current is not { Enabled: true } ||
            current with { Recurrence = shown.Recurrence } != shown ||
            current.Recurrence.Date != shown.Recurrence.Date ||
            !current.Recurrence.Days.SequenceEqual(shown.Recurrence.Days))
            throw new ScheduleChangedException(shown.Id);

        // The more restrictive choice wins for the already open prompt. Never write back this snapshot.
        if (!Settings.DryRun)
        {
            if (!File.Exists(SettingsPath)) throw new ScheduleChangedException(shown.Id);
            var fresh = AppSettings.ReadExisting(SettingsPath) ?? throw new ScheduleChangedException(shown.Id);
            Settings = Settings with { DryRun = fresh.DryRun, UseModernStandby = fresh.UseModernStandby };
        }
    }

    /// <summary>Called by the uninstaller: nothing TentTimer registered with the OS may outlive the app.</summary>
    public void RemoveFromSystem()
    {
        Schedules.UnregisterAll();
        LoginItem?.SetEnabled(false);
        Log.Write("Uninstalling: removed scheduled tasks and the login item");
    }

    public static AppServices Create(bool scheduled = false, bool primary = false)
    {
        var requireExisting = scheduled && OperatingSystem.IsMacOS();
        var dir = requireExisting ? AppPaths.DataDirectory : AppPaths.EnsureDataDirectory();
        var path = Path.Combine(dir, "settings.json");
        var settings = requireExisting
            ? AppSettings.ReadExisting(path) ?? throw new InvalidDataException("Missing schedule profile")
            : AppSettings.Load(path);
        var log = new FileLog(Path.Combine(dir, "tenttimer.log"));
        UiText.SetLanguage(settings.Language);
        var exe = Environment.ProcessPath!;
        AppServices? services = null;

#if WINDOWS
        var probe = new WindowsCapabilityProbe();
        var capabilities = probe.Probe();
        bool NativeSleep() => services!.Settings.UseModernStandby;
        IPowerController realPower = new WindowsPowerController(capabilities, log, NativeSleep);
        // Only an ordinary primary desktop/tray start may relocate an existing installation.
        // Velopack hooks, scheduled runners and alternate test profiles must not claim shell entries.
        var portable = primary && !scheduled && AppPaths.UsesDefaultDirectory
            ? PortableInstallation.Detect(exe, log) : null;
        portable?.RepairShell();
        IScheduleBackend backend = new TaskSchedulerBackend(exe, log, portable);
        IWakeVerifier verifier = new WindowsWakeVerifier(log);
        ILoginItem? loginItem = new WindowsLoginItem(exe);
        IIdleTimeProvider idleTime = new WindowsIdleTimeProvider();
        IActivityPrompt activityPrompt = new ScheduledActivityPrompt(() => services!);
#else
        PowerCapabilities capabilities;
        IPowerController realPower;
        IScheduleBackend backend;
        IWakeVerifier verifier;
        ILoginItem? loginItem;
        IIdleTimeProvider idleTime;
        IActivityPrompt activityPrompt;
        if (OperatingSystem.IsMacOS())
        {
            capabilities = new MacCapabilityProbe().Probe();
            realPower = new MacPowerController(log);
            backend = new AuthorizedMacScheduler(exe, dir, log, () => services!.Settings);
            verifier = new MacWakeVerifier(log);
            loginItem = new MacLoginItem(exe);
            idleTime = new MacIdleTimeProvider();
            activityPrompt = new ScheduledActivityPrompt(() => services!);
        }
        else
        {
            capabilities = new PowerCapabilities(false, false, false, false, false, false);
            realPower = new DryRunPowerController(log);
            backend = new UnsupportedBackend(log);
            verifier = (UnsupportedBackend)backend;
            loginItem = null;
            idleTime = new AlwaysIdleTimeProvider();
            activityPrompt = new NeverPrompts();
        }
#endif

        log.Write($"Started {AppInfo.Version} (dry-run: {settings.DryRun}) {capabilities}");
        var sleepRequests = new SleepRequestMarker(Path.Combine(dir, "sleep-request.txt"), TimeProvider.System);
        Func<bool> dryRun = () => services!.Settings.DryRun;
        IPowerController power = new MarkingPowerController(new SwitchingPowerController(dryRun, realPower, new DryRunPowerController(log)), sleepRequests);
        var schedules = new ScheduleService(
            new JsonScheduleStore(Path.Combine(dir, "schedules.json")),
            new JsonHistoryStore(Path.Combine(dir, "history.json")),
            backend, TimeProvider.System, log);
#if WINDOWS
        var monitor = new WindowsScheduleMonitor(schedules, probe,
            () => !dryRun() && AppSettings.ReadExisting(Path.Combine(dir, "settings.json")) is { DryRun: false }, exe, log, NativeSleep);
        power = new CheckedSleepController(power, () =>
        {
            if (!dryRun()) monitor.PrepareSleep();
        });
#endif

        return services = new AppServices
        {
            Settings = settings,
            Log = log,
            Capabilities = capabilities,
#if WINDOWS
            WakeProbe = probe,
            ScheduleMonitor = monitor,
#endif
            Power = power,
            SleepRequests = sleepRequests,
            Schedules = schedules,
            Runner = new ScheduledRunner(schedules, power, verifier, dryRun, log,
                idleTime, activityPrompt, settings.PauseForActiveUse, TimeSpan.FromSeconds(settings.IdleThresholdSeconds),
                new Advanced.AutomationFeature(() => services!), settings.ReminderSeconds,
                () => AppSettings.ReadExisting(services!.SettingsPath) is { DryRun: false }),
            LoginItem = loginItem,
            DataDirectory = dir,
        };
    }

#if !WINDOWS
    /// <summary>Linux has no platform layer yet: scheduling is only logged.</summary>
    sealed class UnsupportedBackend(ILog log) : IScheduleBackend, IWakeVerifier
    {
        public void Register(Schedule schedule, DateTimeOffset runAt) => log.Write($"[unsupported OS] would arm '{schedule.Name}' for {runAt}");
        public void Unregister(Guid scheduleId) { }
        public WakeCheck Check(Guid scheduleId) => WakeCheck.Unknown;
    }

    /// <summary>Linux has no idle-time API wired up yet: never asks, same as before this feature existed.</summary>
    sealed class AlwaysIdleTimeProvider : IIdleTimeProvider
    {
        public TimeSpan IdleTime => TimeSpan.MaxValue;
    }

    sealed class NeverPrompts : IActivityPrompt
    {
        public PostponeDecision Ask(Schedule schedule, DateTimeOffset scheduledFor, PowerReminder reminder) => new(PostponeChoice.Proceed);
    }
#endif
}

internal sealed class ScheduleChangedException(Guid id) : OperationCanceledException(
    $"Cancelled pending prompt for schedule {id}: it changed or is no longer available.");
