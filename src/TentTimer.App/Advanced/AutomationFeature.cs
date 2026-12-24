using System.Security.Cryptography;
using System.Text.Json;
using Avalonia;
using Avalonia.Threading;
using TentTimer.App.ShutdownAudit;
using TentTimer.Core;
#if WINDOWS
using TentTimer.Platform.Windows;
#endif

namespace TentTimer.App.Advanced;

/// <summary>Connect the tray and --run processes through the same user-scoped, atomically replaced files.</summary>
internal sealed class AutomationFeature(Func<AppServices> getServices) : IScheduleEffects
{
    internal static bool StorageError(Exception e) => e is InvalidDataException or IOException or UnauthorizedAccessException
        or CryptographicException or JsonException or NotSupportedException;

    internal static AutomationStore Store(AppServices services)
    {
#if WINDOWS
        return new AutomationStore(services.DataDirectory, new WindowsAutomationVault(), services.AutomationAuthority);
#else
        throw new PlatformNotSupportedException();
#endif
    }

    public Action<bool>? BeforePower(Schedule schedule, RunRecord record) =>
        AuditFeature.BeforePower(getServices(), schedule, record);

    public WakeCheck ConfirmWake(Schedule schedule, RunRecord record, WakeCheck initial, Func<WakeCheck> recheck)
    {
#if WINDOWS
        var app = getServices();
        if (app.Settings.DryRun || record.Outcome != RunOutcome.Done || schedule.WakePresetId is not { } id ||
            !AutomationRequest.IsDue(schedule, record.ScheduledFor, app.Schedules.Now, TimeZoneInfo.Local)) return initial;
        var store = Store(app);
        if (!store.Exists) return initial;
        var config = store.Load();
        if (!config.Options.WakeEnabled || config.Options.WhenAlreadyAwake ||
            !config.Presets.Any(p => p.Id == id && !p.RequiresReview)) return initial;
        // Some devices publish the resume event shortly after starting the task. Record the
        // final result only once, so the history and the authorization decision agree.
        for (var i = 0; initial is not (WakeCheck.WokeOnSchedule or WakeCheck.ResumedLate) && i < 3; i++)
        {
            Thread.Sleep(1000);
            initial = recheck();
        }
#endif
        return initial;
    }

    public void AfterWake(Schedule schedule, RunRecord record, WakeCheck check)
    {
#if WINDOWS
        var app = getServices();
        if (schedule.WakePresetId is not { } id || !AutomationRequest.IsDue(schedule, record.ScheduledFor,
            app.Schedules.Now, TimeZoneInfo.Local))
        {
            app.Log.Write($"Wake automation: no eligible occurrence for {schedule.Id}");
            return;
        }
        var store = Store(app);
        if (!store.Exists) return;
        var config = store.Load();
        if (!config.Options.WakeEnabled) return;
        var simulated = record.Outcome == RunOutcome.DryRun || app.Settings.DryRun;
        var preset = config.Presets.SingleOrDefault(p => p.Id == id);
        if (preset is null)
        {
            app.Log.Write($"Wake automation: linked preset missing for {schedule.Id}");
            var now = DateTimeOffset.UtcNow;
            new AutomationJournal(app.DataDirectory).Save(new AutomationRun(Guid.NewGuid(), id, schedule.Id,
                record.ScheduledFor, now, RunMode.Scheduled, simulated)
            {
                Status = RunStatus.Skipped, Finished = now, Events = [new StepReport(0, null, "Adv.Missing", now)]
            });
            return;
        }
        if (preset.RequiresReview)
        {
            app.Log.Write($"Wake automation {schedule.Id}: preset requires approval");
            return;
        }
        var request = new AutomationRequest(preset, config.Options, RunMode.Scheduled, simulated, schedule.Id,
            record.ScheduledFor, check);
        var job = new AutomationJob(app, config.Revision, request, schedule);
        AutomationRun? result;
        if (simulated || !config.Options.WhenAlreadyAwake && check != WakeCheck.WokeOnSchedule)
            result = job.Start(null, CancellationToken.None).GetAwaiter().GetResult();
        else
        {
            // Dedicated scheduled process, with no tray, auto-update, settings-page startup or second ArmAll.
            if (Application.Current is null) Program.BuildAvaloniaApp().SetupWithoutStarting();
            var frame = new DispatcherFrame();
            var panel = new RunPanel(job);
            panel.Closed += (_, _) => frame.Continue = false;
            panel.Show();
            if (panel.IsVisible) Dispatcher.UIThread.PushFrame(frame);
            result = panel.Result;
        }
        app.Log.Write($"Wake automation {schedule.Id}: {result?.Status.ToString() ?? "Unavailable"}");
#endif
    }
}

internal sealed class AutomationJob(AppServices services, Guid revision, AutomationRequest request, Schedule? schedule = null)
{
    internal Task<AutomationRun> Start(IProgress<StepReport>? progress, CancellationToken stop)
    {
#if WINDOWS
        var options = request.Options.Normalize();
        var desktop = new WindowsAutomation(Allowed, request.IsScheduled && options.WakeAuthentication && options.AllowLaunch);
        var engine = new AutomationEngine(desktop, new AutomationJournal(services.DataDirectory), TimeProvider.System);
        return Task.Run(() => engine.RunAsync(request, Allowed, progress, stop,
            progress is null ? TimeSpan.Zero : TimeSpan.FromMilliseconds(350)));
#else
        throw new PlatformNotSupportedException();
#endif
    }

    bool Allowed()
    {
        try
        {
            // A preset or live/simulation edit while waiting for unlock invalidates the in-flight authorization.
            var settings = Path.Combine(services.DataDirectory, "settings.json");
            if (services.Settings.DryRun || AppSettings.ReadExisting(settings) is not { DryRun: false }) return false;
            var current = AutomationFeature.Store(services).Load();
            if (!current.Options.WakeEnabled || current.Revision != revision) return false;
            if (schedule is null) return true;
            if (!current.Presets.Any(p => p.Id == request.Preset.Id && !p.RequiresReview)) return false;
            var saved = services.Schedules.Find(schedule.Id);
            // Advance() has already disabled this particular one-shot.
            return saved is { Action: PowerAction.Wake } && (saved.Enabled || schedule.Recurrence.IsOnce) &&
                   saved.WakePresetId == request.Preset.Id && saved.Time == schedule.Time &&
                   saved.Recurrence.Date == schedule.Recurrence.Date &&
                   saved.Recurrence.Days.SequenceEqual(schedule.Recurrence.Days);
        }
        catch (Exception e) when (AutomationFeature.StorageError(e)) { return false; }
    }
}
