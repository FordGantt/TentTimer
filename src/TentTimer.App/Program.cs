using TentTimer.Core;
using Avalonia;
using Avalonia.Controls;
using Velopack;

namespace TentTimer.App;

internal static class Program
{
    [STAThread]
    public static int Main(string[] args) => RunGuarded(() => Start(args), StartupDiagnostic.Report);

    internal static int RunGuarded(Func<int> run, Action<Exception> report)
    {
        try { return run(); }
        catch (Exception e) when (StartupDiagnostic.Expected(e))
        {
            report(e);
            return 2;
        }
    }

    internal static bool ScheduledArguments(string[] args, bool defaultProfile, bool mac, out ScheduleTrigger trigger)
    {
        trigger = default;
        if (!defaultProfile || !ScheduleTrigger.TryParse(args, out var parsed) ||
            mac != (parsed.Authorization is not null)) return false;
        trigger = parsed;
        return true;
    }

    static int Start(string[] args)
    {
        // Must run first: the installer and updater start the exe with hook arguments and expect it to exit.
        var velopack = VelopackApp.Build();
        // macOS has no uninstaller: the app is just deleted, so there is no hook to run there.
        if (OperatingSystem.IsWindows())
            velopack.OnBeforeUninstallFastCallback(_ => AppServices.Create().RemoveFromSystem());
        velopack.Run();

        var scheduled = args is ["--run", ..];
        ScheduleTrigger trigger = default;
        // Reject ambiguous arguments before reading, creating or migrating a profile.
        if (scheduled && !ScheduledArguments(args, AppPaths.UsesDefaultDirectory, OperatingSystem.IsMacOS(), out trigger))
        {
            StartupDiagnostic.Report(new InvalidDataException("Invalid scheduled invocation"));
            return 2;
        }
        using var instance = scheduled ? null : SingleInstance.TryClaim();
        if (!scheduled && instance is null) return 0;

        IDisposable? reservation = null;
        try
        {
            if (!scheduled)
            {
                reservation = SingleInstance.ReserveLegacyName();
                ProductMigration.Prepare();
            }
        }
        catch (Exception error)
        {
            reservation?.Dispose();
            return ProductMigration.ReportStartupError(error);
        }
        using var legacy = reservation;
        var services = AppServices.Create(scheduled, primary: !scheduled);
        App.Services = services;

        // The platform backend verifies OS provenance separately from argument formatting.
        if (scheduled)
        {
            try
            {
                return services.Runner.Run(trigger) ? 0 : 1;
            }
            catch (ScheduleChangedException e)
            {
                services.Log.Write(e.Message);
                return 0;
            }
            catch (Exception e)
            {
                // A failed lock cannot safely be reacquired to write a normal log.
                if (StartupDiagnostic.Expected(e)) StartupDiagnostic.Report(e);
                else services.Log.Write($"Run {trigger.ScheduleId} failed ({e.GetType().Name})");
                return 2;
            }
#if WINDOWS
            finally { services.ScheduleMonitor?.Dispose(); }
#endif
        }

        App.Instance = instance!;
        return BuildAvaloniaApp().StartWithClassicDesktopLifetime(args, ShutdownMode.OnExplicitShutdown);
    }

    // Also used by the visual designer.
    public static AppBuilder BuildAvaloniaApp() =>
        AppBuilder.Configure<App>()
            .UsePlatformDetect()
            .WithInterFont()
            .LogToTrace();
}
