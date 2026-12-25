using System.Diagnostics;
using System.Globalization;
using System.Text;
using System.Xml.Linq;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>One task per plan. Windows retains the whole calendar even if a callback is missed.</summary>
public static class TaskXml
{
    internal static readonly XNamespace Ns = "http://schemas.microsoft.com/windows/2004/02/mit/task";

    public static string TaskName(Guid scheduleId) => $"{AppPaths.ProductName}-{scheduleId:N}";

    public static XDocument Build(Schedule schedule, DateTimeOffset runAt, string exePath, string userId,
        DateTimeOffset? followingRetry = null) =>
        BuildForZone(schedule, runAt, exePath, userId, followingRetry, TimeZoneInfo.Local);

    internal static XDocument BuildForZone(Schedule schedule, DateTimeOffset runAt, string exePath, string userId,
        DateTimeOffset? followingRetry, TimeZoneInfo zone)
    {
        XElement El(string name, params object[] content) => new(Ns + name, content);
        var weekly = !schedule.Recurrence.IsOnce;
        // A calendar anchored at a non-existent local time can lose its first
        // occurrence. Use the calculator's adjusted instant once, then the usual time.
        if (weekly && !followingRetry.HasValue &&
            zone.IsInvalidTime(DateOnly.FromDateTime(runAt.DateTime).ToDateTime(schedule.Time)))
            followingRetry = ScheduleCalculator.NextOccurrence(schedule, runAt, zone);
        var triggers = El("Triggers");
        if (!weekly || followingRetry.HasValue)
            triggers.Add(El("TimeTrigger",
                El("StartBoundary", runAt.ToString("yyyy-MM-dd'T'HH:mm:sszzz", CultureInfo.InvariantCulture)),
                El("Enabled", "true")));
        if (weekly)
        {
            // No offset: keep the local wall clock across daylight saving changes.
            var first = followingRetry ?? runAt;
            var boundary = DateOnly.FromDateTime(first.DateTime).ToDateTime(schedule.Time);
            triggers.Add(El("CalendarTrigger",
                El("StartBoundary", boundary.ToString("yyyy-MM-dd'T'HH:mm:ss", CultureInfo.InvariantCulture)),
                El("Enabled", "true"),
                El("ScheduleByWeek",
                    El("WeeksInterval", "1"),
                    El("DaysOfWeek", schedule.Recurrence.Days.Distinct().Order().Select(d => El(d.ToString()))))));
        }

        return new XDocument(
            new XDeclaration("1.0", "UTF-16", null),
            El("Task", new XAttribute("version", "1.2"),
                El("RegistrationInfo",
                    El("Author", AppPaths.ProductName),
                    El("Description", $"{schedule.Action}: {schedule.Name}")),
                triggers,
                El("Principals",
                    El("Principal", new XAttribute("id", "Author"),
                        El("UserId", userId),
                        El("LogonType", "InteractiveToken"),
                        El("RunLevel", "LeastPrivilege"))),
                El("Settings",
                    El("MultipleInstancesPolicy", "IgnoreNew"),
                    El("DisallowStartIfOnBatteries", "false"),
                    El("StopIfGoingOnBatteries", "false"),
                    // A missed shutdown must not fire later when the user is back at the PC.
                    El("StartWhenAvailable", "false"),
                    El("WakeToRun", schedule.Action == PowerAction.Wake ? "true" : "false"),
                    // Allow the longest in-app countdown plus startup, audit and registration time.
                    El("ExecutionTimeLimit", schedule.Action switch
                    {
                        PowerAction.Wake when schedule.WakePresetId is not null => "PT35M",
                        PowerAction.Shutdown or PowerAction.Restart => "PT15M",
                        _ => "PT10M"
                    }),
                    El("Enabled", "true")),
                El("Actions", new XAttribute("Context", "Author"),
                    El("Exec",
                        El("Command", exePath),
                        El("Arguments", ScheduleTrigger.Arguments(schedule, runAt, weekly))))));
    }
}

public sealed partial class TaskSchedulerBackend(string exePath, ILog log, PortableInstallation? portable = null)
    : IScheduleBackend, IScheduleInspector
{
    public void Register(Schedule schedule, DateTimeOffset runAt) => RegisterRetry(schedule, runAt, null);

    public void RegisterRetry(Schedule schedule, DateTimeOffset runAt, DateTimeOffset? following)
    {
        using var identity = System.Security.Principal.WindowsIdentity.GetCurrent();
        var xml = TaskXml.Build(schedule, runAt, exePath, identity.Name, following);
        var file = Path.Combine(Path.GetTempPath(), $"{TaskXml.TaskName(schedule.Id)}-{Guid.NewGuid():N}.xml");
        File.WriteAllText(file, xml.Declaration + Environment.NewLine + xml, Encoding.Unicode);
        try
        {
            var (exit, output) = Schtasks("/Create", "/TN", TaskXml.TaskName(schedule.Id), "/XML", file, "/F");
            if (exit != 0) throw new InvalidOperationException($"schtasks /Create failed ({exit}): {output}");
        }
        finally
        {
            File.Delete(file);
        }
    }

    public void Unregister(Guid scheduleId)
    {
        var (exit, output) = Schtasks("/Delete", "/TN", TaskXml.TaskName(scheduleId), "/F");
        if (exit != 0) log.Write($"schtasks /Delete {TaskXml.TaskName(scheduleId)} returned {exit} (fine if it did not exist): {output.Trim()}");
    }

    static (int ExitCode, string Output) Schtasks(params string[] args)
    {
        var start = new ProcessStartInfo(Path.Combine(Environment.SystemDirectory, "schtasks.exe"))
        {
            CreateNoWindow = true,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        foreach (var arg in args) start.ArgumentList.Add(arg);

        using var process = Process.Start(start)!;
        var stdout = process.StandardOutput.ReadToEndAsync();
        var stderr = process.StandardError.ReadToEndAsync();
        if (!process.WaitForExit(12_000))
        {
            try { process.Kill(); } catch (InvalidOperationException) { }
            throw new TimeoutException("Task Scheduler did not respond.");
        }
        var output = stdout.GetAwaiter().GetResult() + stderr.GetAwaiter().GetResult();
        return (process.ExitCode, output);
    }
}
