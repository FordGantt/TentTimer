using System.Globalization;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Xml.Linq;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

public sealed partial class TaskSchedulerBackend
{
    // Read only the known root task. No localized schtasks /Query output, credential
    // prompt or enumeration of other applications' scheduled commands is necessary.
    public ScheduleRegistration Inspect(Schedule schedule) => Inspect(schedule, relocate: false);

    ScheduleRegistration IScheduleInspector.InspectForRecovery(Schedule schedule) =>
        Inspect(schedule, relocate: portable != null);

    ScheduleRegistration Inspect(Schedule schedule, bool relocate)
    {
        object? service = null, folder = null, task = null;
        try
        {
            service = Activator.CreateInstance(Type.GetTypeFromProgID("Schedule.Service", throwOnError: true)!)!;
            ((dynamic)service).Connect();
            folder = ((dynamic)service).GetFolder(@"\");
            try { task = ((dynamic)folder).GetTask(TaskXml.TaskName(schedule.Id)); }
            catch (Exception e) when (e.HResult == unchecked((int)0x80070002))
            { return new(RegistrationState.Missing); }

            dynamic registration = task!;
            int state = registration.State;
            int result = registration.LastTaskResult;
            DateTime next = registration.NextRunTime;
            using var user = WindowsIdentity.GetCurrent();
            string xml = registration.Xml;
            var root = XElement.Parse(xml);
            if (portable != null && state is 1 or 3)
            {
                var command = root.Element(TaskXml.Ns + "Actions")?
                    .Element(TaskXml.Ns + "Exec")?.Element(TaskXml.Ns + "Command")?.Value;
                if (command != null && !PortableInstallation.Same(command, exePath))
                {
                    // A second working installation, uncertainty or a failed update must not fall
                    // through to normal calendar recreation (which would overwrite that task).
                    using var store = new WindowsBrandMigrationStore(user.Name);
                    if (!relocate || !TryRelocateTask(schedule, new(xml, state, (bool)registration.Enabled),
                        portable, user.Name, user.User?.Value, store.Read, store.Update))
                        return new(RegistrationState.Unknown, Problem: "different-installation");
                    PortableInstallation.Report(log, "task");
                    return Inspect(schedule);
                }
            }
            return ReadRegistration(schedule, root, exePath, user.Name, user.User?.Value,
                state, next.Year > 1900 ? new DateTimeOffset(DateTime.SpecifyKind(next, DateTimeKind.Local)) : null, result);
        }
        catch (Exception error)
        {
            return new(RegistrationState.Unknown, Problem: $"{error.GetType().Name}/0x{error.HResult:X8}");
        }
        finally
        {
            if (task != null) Marshal.ReleaseComObject(task);
            if (folder != null) Marshal.ReleaseComObject(folder);
            if (service != null) Marshal.ReleaseComObject(service);
        }
    }

    internal static bool TryRelocateTask(Schedule schedule, RegisteredPlan original, PortableInstallation installation,
        string account, string? sid, Func<string, RegisteredPlan?> read, Action<string, string, bool> update)
    {
        var name = TaskXml.TaskName(schedule.Id);
        var ns = TaskXml.Ns;
        var xml = WindowsBrandMigration.Inspect(schedule, original, AppPaths.ProductName, null, account, sid, requireStamp: true);
        var command = xml.Element(ns + "Actions")!.Element(ns + "Exec")!.Element(ns + "Command")!;
        if (PortableInstallation.Same(command.Value, installation.Host) || !installation.CanRedirect(command.Value)) return false;
        command.Value = installation.Host;
        if (read(name) != original) throw new IOException("Task changed during relocation.");
        update(name, xml.ToString(), original.Enabled);
        var saved = read(name) ?? throw new IOException("Missing task after relocation.");
        var verified = WindowsBrandMigration.Inspect(schedule, saved, AppPaths.ProductName, installation.Host, account, sid);
        if (saved.Enabled != original.Enabled || !XNode.DeepEquals(xml.Element(ns + "Actions"), verified.Element(ns + "Actions")) ||
            !XNode.DeepEquals(xml.Element(ns + "Triggers"), verified.Element(ns + "Triggers")))
            throw new IOException("Task relocation readback failed.");
        return true;
    }

    internal static bool HasRegistrationOwner(XElement root, string author, string account, string? sid)
    {
        var ns = TaskXml.Ns;
        var owner = root.Element(ns + "Principals")?.Element(ns + "Principal")?.Element(ns + "UserId")?.Value;
        return root.Element(ns + "RegistrationInfo")?.Element(ns + "Author")?.Value == author &&
            !string.IsNullOrEmpty(owner) && (string.Equals(owner, account, StringComparison.OrdinalIgnoreCase) || owner == sid);
    }

    internal static ScheduleRegistration ReadRegistration(Schedule schedule, string xml, string exe, string account,
        string? sid, int state, DateTimeOffset? next, int result) =>
        ReadRegistration(schedule, XElement.Parse(xml), exe, account, sid, state, next, result);

    static ScheduleRegistration ReadRegistration(Schedule schedule, XElement root, string exe, string account,
        string? sid, int state, DateTimeOffset? next, int result)
    {
        var ns = TaskXml.Ns;
        var user = root.Element(ns + "Principals")?.Element(ns + "Principal");
        if (!HasRegistrationOwner(root, AppPaths.ProductName, account, sid))
            return new(RegistrationState.Unknown, Problem: "ownership");

        var actions = root.Element(ns + "Actions");
        var exec = actions?.Element(ns + "Exec");
        ScheduleTrigger? trigger = ScheduleTrigger.TryReadRegistration(
            (exec?.Element(ns + "Arguments")?.Value ?? "").Split(' ', StringSplitOptions.RemoveEmptyEntries), out var parsed)
            && parsed.ScheduleId == schedule.Id && parsed.Authorization is null ? parsed : null;
        ScheduleRegistration Report(RegistrationState status, string? problem = null) =>
            new(status, trigger, next, result, problem);

        var settings = root.Element(ns + "Settings");
        var triggers = root.Element(ns + "Triggers")?.Elements().ToArray() ?? [];
        // Task Scheduler omits default-valued elements when serializing its XML.
        bool Flag(string name, bool fallback = false) => (bool?)settings?.Element(ns + name) ?? fallback;
        if (state == 1 || !Flag("Enabled", true) || triggers.Any(t => (bool?)t.Element(ns + "Enabled") == false))
            return Report(RegistrationState.Disabled, "paused");
        if (state is 2 or 4) return Report(RegistrationState.Running);
        if (state != 3) return Report(RegistrationState.Unknown, "state");
        if (actions?.Elements().Count() != 1 || user?.Element(ns + "LogonType")?.Value != "InteractiveToken" ||
            !string.Equals(exec?.Element(ns + "Command")?.Value, exe, StringComparison.OrdinalIgnoreCase) ||
            trigger is not { } command || !command.Matches(schedule))
            return Report(RegistrationState.Incorrect, "action");
        if (Flag("WakeToRun") != (schedule.Action == PowerAction.Wake) || Flag("StartWhenAvailable") ||
            Flag("DisallowStartIfOnBatteries", true) || Flag("StopIfGoingOnBatteries", true) ||
            Flag("RunOnlyIfIdle") || Flag("RunOnlyIfNetworkAvailable"))
            return Report(RegistrationState.Incorrect, "conditions");

        if (schedule.Action is PowerAction.Shutdown or PowerAction.Restart &&
            settings?.Element(ns + "ExecutionTimeLimit")?.Value is { } limit)
        {
            var budget = System.Xml.XmlConvert.ToTimeSpan(limit);
            if (budget > TimeSpan.Zero && budget <= TimeSpan.FromSeconds(PowerReminder.MaxSeconds))
                return Report(RegistrationState.Incorrect, "reminder-timeout");
        }

        var singles = triggers.Where(t => t.Name == ns + "TimeTrigger").ToArray();
        var weekly = triggers.Where(t => t.Name == ns + "CalendarTrigger").ToArray();
        if (singles.Length + weekly.Length != triggers.Length || singles.Length > 1 ||
            triggers.Any(t => t.Element(ns + "Repetition") != null || t.Element(ns + "EndBoundary") != null) ||
            (singles.Length == 1 && (!DateTimeOffset.TryParse(singles[0].Element(ns + "StartBoundary")?.Value,
                CultureInfo.InvariantCulture, DateTimeStyles.None, out var instant) || instant != command.Due)))
            return Report(RegistrationState.Incorrect, "trigger");
        if (!command.Weekly)
            return singles.Length == 1 && weekly.Length == 0
                ? Report(RegistrationState.Ready) : Report(RegistrationState.Incorrect, "one-shot");

        if (weekly.Length != 1) return Report(RegistrationState.Incorrect, "calendar");
        var rule = weekly[0].Element(ns + "ScheduleByWeek");
        var days = rule?.Element(ns + "DaysOfWeek")?.Elements().Select(x => x.Name.LocalName).Order().ToArray() ?? [];
        if (((int?)rule?.Element(ns + "WeeksInterval") ?? 1) != 1 ||
            !days.SequenceEqual(schedule.Recurrence.Days.Select(day => day.ToString()).Distinct().Order()) ||
            !DateTime.TryParseExact(weekly[0].Element(ns + "StartBoundary")?.Value, "yyyy-MM-dd'T'HH:mm:ss",
                CultureInfo.InvariantCulture, DateTimeStyles.None, out var start) ||
            TimeOnly.FromDateTime(start) != schedule.Time)
            return Report(RegistrationState.Incorrect, "weekdays");
        return Report(RegistrationState.Ready);
    }
}
