using System.Globalization;
using System.Runtime.InteropServices;
using TentTimer.Core;
#if WINDOWS
using TentTimer.Platform.Windows;
#endif

namespace TentTimer.App;

/// <summary>First desktop startup only. Move the whole profile, including sealed presets, claim files
/// and run checkpoints, before the scheduler reads it. No migration from scheduled or test processes.</summary>
internal static class ProductMigration
{
    internal const string Pending = ".tenttimer-migration-pending";
    const string LegacyLog = "nappilot.log";
    const string CurrentLog = "tenttimer.log";

    public static void Prepare()
    {
#if WINDOWS
        if (AppPaths.UsesDefaultDirectory)
            Migrate(AppPaths.LegacyDirectory, AppPaths.DataDirectory, (plans, log) =>
                WindowsBrandMigration.Migrate(plans, Environment.ProcessPath!, log));
#endif
    }

    internal static void Migrate(string source, string destination, Action<IReadOnlyList<Schedule>, ILog> registrations)
    {
        var pending = Path.Combine(destination, Pending);
        var moved = false;
        if (!File.Exists(pending))
        {
            if (!Directory.Exists(source)) return;
            if (Directory.Exists(destination))
            {
                // An old launcher may have re-created just a log. Never merge two independent profiles.
                if (File.Exists(Path.Combine(source, "schedules.json")))
                    throw new IOException("Found two schedule profiles. No files were overwritten.");
                return;
            }
            if ((File.GetAttributes(source) & FileAttributes.ReparsePoint) != 0)
                throw new IOException("Cannot migrate a redirected profile automatically.");
            File.WriteAllText(Path.Combine(source, Pending), AppPaths.ProductName);
            Directory.Move(source, destination);
            moved = true;
        }
        var legacyLog = Path.Combine(destination, LegacyLog);
        var currentLog = Path.Combine(destination, CurrentLog);
        var renamedLog = false;
        var settingsPath = Path.Combine(destination, "settings.json");
        bool markStartup;
        try
        {
            if (File.Exists(legacyLog) && !File.Exists(currentLog))
            {
                File.Move(legacyLog, currentLog);
                renamedLog = true;
            }
            var plans = new JsonScheduleStore(Path.Combine(destination, "schedules.json")).Load();
            // Validate before changing registrations. A missing Run value may be a deliberate choice.
            markStartup = AppSettings.ReadExisting(settingsPath)?.StartAtSignInDefaultApplied != true;
            registrations(plans, new FileLog(currentLog));
        }
        catch
        {
            // The Windows registration transaction rolls back before returning an error.
            if (moved && !Directory.Exists(source))
            {
                if (renamedLog && !File.Exists(legacyLog)) File.Move(currentLog, legacyLog);
                Directory.Move(destination, source);
                File.Delete(Path.Combine(source, Pending));
            }
            throw;
        }
        // A crash here leaves a marker. The next desktop launch rechecks existing registrations,
        // then removes the marker without re-arming or duplicating the original tasks.
        if (markStartup) AppSettings.MarkMigratedProfile(settingsPath);
        File.Delete(pending);
    }

    public static int ReportStartupError(Exception error)
    {
        var hint = CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "zh"
            ? "无法接管旧版配置。请先退出旧版，核对计划和数据目录后再启动。"
            : "Cannot migrate the previous profile. Close the old app and check the schedules and data directories before retrying.";
        var message = hint + Environment.NewLine + error.GetBaseException().Message;
        if (OperatingSystem.IsWindows()) MessageBox(0, message, AppPaths.ProductName, 0x10);
        else Console.Error.WriteLine(message);
        return 2;
    }

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int MessageBox(nint owner, string message, string title, uint flags);
}
