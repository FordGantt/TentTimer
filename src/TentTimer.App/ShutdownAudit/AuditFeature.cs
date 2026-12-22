using System.Runtime.CompilerServices;
using Avalonia.Controls;
using TentTimer.Core;
#if WINDOWS
using TentTimer.Platform.Windows;
#endif

namespace TentTimer.App.ShutdownAudit;

/// <summary>The scheduled process and the UI share files, never a stale settings snapshot.</summary>
internal static class AuditFeature
{
    static readonly ConditionalWeakTable<AppServices, AuditPreferences> profiles = new();

    static AuditPreferences Preferences(AppServices services) =>
        profiles.GetValue(services, s => new AuditPreferences(new ShutdownArchive(s.DataDirectory)));

    internal static Action<bool>? BeforePower(AppServices services, Schedule schedule, RunRecord record)
    {
#if WINDOWS
        // Re-read preferences at the point of execution, after any activity prompt.
        if (services.Settings.DryRun && record.Outcome == RunOutcome.Done) record = record with { Outcome = RunOutcome.DryRun };
        return new ShutdownAuditService(Preferences(services).Archive, new WindowsApplicationSnapshot(), services.Log)
            .BeforePower(schedule, record);
#else
        return null;
#endif
    }

    internal static IDisposable Attach(AppServices services)
    {
#if WINDOWS
        return new AuditReminders(services, Preferences(services));
#else
        return NoSubscription.Instance;
#endif
    }

#if !WINDOWS
    sealed class NoSubscription : IDisposable
    {
        internal static readonly NoSubscription Instance = new();
        public void Dispose() { }
    }
#endif

    internal static Control CreateSettings(AppServices services, Window owner) =>
        new AuditSettings(Preferences(services), owner);
}

internal sealed class AuditPreferences(ShutdownArchive archive)
{
    internal ShutdownArchive Archive { get; } = archive;
    internal event Action<ShutdownAuditOptions>? Changed;

    internal void Update(ShutdownAuditOptions next)
    {
        next = next.Normalize();
        try { Archive.SaveOptions(next); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            // Retention cleanup can fail after preferences were committed. Match the tray
            // listener to what was persisted, even if the page must report this failure.
            Changed?.Invoke(Archive.Options());
            throw;
        }
        Changed?.Invoke(next);
    }
}
