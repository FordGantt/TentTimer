using TentTimer.Core;
using Avalonia;
using Avalonia.Controls;
using Velopack;

namespace TentTimer.App;

internal static class Program
{
    [STAThread]
    public static int Main(string[] args)
    {
        // Must run first: the installer and updater start the exe with hook arguments and expect it to exit.
        var velopack = VelopackApp.Build();
        // macOS has no uninstaller: the app is just deleted, so there is no hook to run there.
        if (OperatingSystem.IsWindows())
            velopack.OnBeforeUninstallFastCallback(_ => AppServices.Create().RemoveFromSystem());
        velopack.Run();

        var scheduled = args is ["--run", ..];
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
        var services = AppServices.Create();
        App.Services = services;

        // New Windows tasks include the plan stamp. Older tasks and launchd use the original arguments.
        if (scheduled)
        {
            if (!ScheduleTrigger.TryParse(args, out var trigger))
            {
                services.Log.Write("Invalid scheduled run arguments");
                return 2;
            }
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
                services.Log.Write($"Run {trigger.ScheduleId} failed ({e.GetType().Name})");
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
