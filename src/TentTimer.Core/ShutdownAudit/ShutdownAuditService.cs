namespace TentTimer.Core;

/// <summary>Optional observation of a power request. A failed audit cannot cancel a scheduled action.</summary>
public sealed class ShutdownAuditService(
    ShutdownArchive archive, IApplicationSnapshot capture, ILog diagnostic, TimeProvider? time = null)
{
    public Action<bool>? BeforePower(Schedule schedule, RunRecord run)
    {
        if (schedule.Action is not (PowerAction.Shutdown or PowerAction.Restart) ||
            run.Action != schedule.Action || run.ScheduleId != schedule.Id ||
            run.Outcome is not (RunOutcome.Done or RunOutcome.DryRun))
            return null;

        try
        {
            var options = archive.Options(out var damaged);
            if (damaged) WriteDiagnostic("Shutdown audit disabled: invalid options");
            if (!options.Detect) return null;

            var detected = (time ?? TimeProvider.System).GetUtcNow();
            bool simulated = run.Outcome == RunOutcome.DryRun;
            // A simulation must not inspect the user's applications.
            var programs = simulated ? new ApplicationSnapshot([]) : Scan(options);
            var record = new ShutdownLog(run.Id, schedule.Id, schedule.UseActionName ? "" : Caption(schedule.Name),
                schedule.Action, run.ScheduledFor, detected,
                simulated ? ShutdownRequest.Simulated : ShutdownRequest.Started, programs);

            var stored = archive.Begin(record);
            if (simulated || stored is null) return null;

            int completed = 0;
            return accepted =>
            {
                if (Interlocked.Exchange(ref completed, 1) != 0) return;
                try { archive.Complete(stored, accepted); }
                catch (Exception ex) { Report("completion", ex); }
            };
        }
        catch (Exception ex)
        {
            Report("record", ex);
            return null;
        }
    }

    ApplicationSnapshot Scan(ShutdownAuditOptions options)
    {
        try
        {
            var ignored = new HashSet<string>(options.Ignore, StringComparer.OrdinalIgnoreCase);
            var snapshot = capture.Capture(ignored);
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            List<RunningApplication> apps = [];
            bool incomplete = snapshot.Incomplete;
            foreach (var app in snapshot.Applications)
            {
                var process = ShutdownAuditOptions.ProcessName(app.Process);
                if (process.Length == 0 || ignored.Contains(process) || !seen.Add(process)) continue;
                if (apps.Count == ApplicationSnapshot.MaxApplications) { incomplete = true; break; }
                apps.Add(new(Caption(app.Name), process, app.Status,
                    app.IconPng is { Length: > 0 and <= ApplicationSnapshot.MaxIconBytes } ? app.IconPng : null));
            }
            return new(apps.OrderBy(a => a.Name, StringComparer.CurrentCultureIgnoreCase).ToArray(), incomplete);
        }
        catch (Exception ex)
        {
            Report("snapshot", ex);
            return new([], Incomplete: true);
        }
    }

    static string Caption(string value) => new(value.Where(c => !char.IsControl(c)).Take(256).ToArray());

    void Report(string phase, Exception error) =>
        WriteDiagnostic($"Shutdown audit {phase} failed ({error.GetType().Name})");

    void WriteDiagnostic(string text)
    {
        try { diagnostic.Write(text); }
        catch (Exception) { /* A full or read-only disk must not change the scheduled action. */ }
    }
}
