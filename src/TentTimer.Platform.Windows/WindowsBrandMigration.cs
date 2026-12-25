using System.Security.Principal;
using System.Xml.Linq;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>Run once under the primary instance lock, before normal registration recovery.</summary>
public static class WindowsBrandMigration
{
    const string Old = AppPaths.LegacyProductName;
    const string Current = AppPaths.ProductName;
    static readonly XNamespace Ns = TaskXml.Ns;

    public static void Migrate(IReadOnlyList<Schedule> schedules, string exePath, ILog log)
    {
        using var identity = WindowsIdentity.GetCurrent();
        using var store = new WindowsBrandMigrationStore(identity.Name);
        var result = Migrate(schedules, exePath, identity.Name, identity.User?.Value, store);
        try { log.Write($"Windows migration complete: tasks={result.Tasks} startup={result.Startup}"); }
        catch (Exception) { } // A failed diagnostic write must not undo a completed migration.
    }

    sealed record Move(Schedule Plan, XElement Source, XElement Target, bool Enabled)
    {
        public string From => $"{Old}-{Plan.Id:N}";
        public string To => TaskXml.TaskName(Plan.Id);
        public bool PausedByUs { get; set; }
        public bool RetiredByUs { get; set; }
    }

    internal static (int Tasks, bool Startup) Migrate(IReadOnlyList<Schedule> schedules, string exePath,
        string account, string? sid, IBrandMigrationStore store)
    {
        var undo = new Stack<Action>();
        try
        {
            if (!IsExecutable(exePath, Current)) throw new InvalidOperationException("Invalid migration executable.");
            var startup = InspectStartup(store);
            var moves = new List<Move>();

            // Inspect the whole batch first. Leave missing registrations to Reconcile and
            // abort on any ambiguity so it never creates a second copy of an old timer.
            foreach (var plan in schedules)
            {
                var from = $"{Old}-{plan.Id:N}";
                var to = TaskXml.TaskName(plan.Id);
                var original = store.Read(from);
                var existing = store.Read(to);
                if (existing != null)
                {
                    if (original != null) throw new InvalidOperationException($"Both task names exist for {plan.Id:N}.");
                    Inspect(plan, existing, Current, exePath, account, sid);
                    continue;
                }
                if (original == null) continue;
                var source = Inspect(plan, original, Old, null, account, sid);
                // Clone the OS calendar, including any deferred run and Windows-side pause.
                var target = new XElement(source);
                var info = target.Element(Ns + "RegistrationInfo")!;
                info.SetElementValue(Ns + "Author", Current);
                if (info.Element(Ns + "URI") is { } uri) uri.Value = @"\" + to;
                target.Element(Ns + "Actions")!.Element(Ns + "Exec")!.SetElementValue(Ns + "Command", exePath);
                moves.Add(new(plan, source, target, original.Enabled));
            }

            // Create and read back every replacement while the old registrations are live.
            foreach (var move in moves)
            {
                CreateDisabled(move.To, move.Target);
                undo.Push(() => Restore(move));
                Check(move, current: true, enabled: false);
            }
            foreach (var move in moves)
            {
                Check(move, current: false, move.Enabled);
                if (!move.Enabled) continue;
                move.PausedByUs = true;
                store.SetEnabled(move.From, false);
                Check(move, current: false, enabled: false);
                Check(move, current: true, enabled: false);
                store.SetEnabled(move.To, true);
                Check(move, current: true, enabled: true);
            }

            if (startup is { } saved) MoveStartup(store, saved, exePath, undo);
            foreach (var move in moves)
            {
                Check(move, current: true, move.Enabled);
                Check(move, current: false, enabled: false);
                move.RetiredByUs = true;
                store.Delete(move.From);
                if (store.Read(move.From) != null) throw new InvalidOperationException($"Could not retire {move.From}.");
            }
            return (moves.Count, startup != null);
        }
        catch (Exception error)
        {
            var failures = new List<Exception> { error };
            while (undo.TryPop(out var restore))
            {
                try { restore(); }
                catch (Exception e) { failures.Add(e); }
            }
            throw new InvalidOperationException(failures.Count > 1
                ? "Windows migration and rollback failed. Inspect the task and startup entries before retrying."
                : $"Windows migration stopped: {error.Message}", failures.Count == 1 ? error : new AggregateException(failures));
        }

        void CreateDisabled(string name, XElement definition)
        {
            var xml = new XElement(definition);
            xml.Element(Ns + "Settings")!.SetElementValue(Ns + "Enabled", false);
            store.CreateDisabled(name, xml.ToString());
        }

        void Check(Move move, bool current, bool? enabled, bool verifyTriggers = true)
        {
            var name = current ? move.To : move.From;
            var expected = current ? move.Target : move.Source;
            var task = store.Read(name) ?? throw new InvalidOperationException($"Task disappeared: {name}.");
            var xml = Inspect(move.Plan, task, current ? Current : Old, current ? exePath : null, account, sid);
            if ((enabled.HasValue && enabled != task.Enabled) ||
                !XNode.DeepEquals(expected.Element(Ns + "Actions"), xml.Element(Ns + "Actions")) ||
                (verifyTriggers && !XNode.DeepEquals(expected.Element(Ns + "Triggers"), xml.Element(Ns + "Triggers"))))
                throw new InvalidOperationException($"Task changed: {name}.");
        }

        void Restore(Move move)
        {
            // Do not undo a user's concurrent pause, deletion or edit during staging.
            if (move.RetiredByUs && store.Read(move.From) == null) CreateDisabled(move.From, move.Source);
            if (move.PausedByUs || move.RetiredByUs) Check(move, current: false, enabled: null);
            var replacement = store.Read(move.To);
            if (replacement != null)
            {
                // A staged copy may have failed trigger validation. Still require exact
                // ownership, executable and arguments before removing it.
                Check(move, current: true, enabled: null, verifyTriggers: false);
                if (replacement.Enabled) store.SetEnabled(move.To, false);
                Check(move, current: true, enabled: false, verifyTriggers: false);
                store.Delete(move.To);
                if (store.Read(move.To) != null) throw new InvalidOperationException($"Could not roll back {move.To}.");
            }
            if (move.PausedByUs && store.Read(move.From)?.Enabled == false) store.SetEnabled(move.From, true);
            if (move.PausedByUs || move.RetiredByUs) Check(move, current: false, move.Enabled);
        }
    }

    static bool IsExecutable(string path, string product) => Path.IsPathFullyQualified(path) &&
        string.Equals(Path.GetFileName(path), product + ".exe", StringComparison.OrdinalIgnoreCase);

    internal static XElement Inspect(Schedule plan, RegisteredPlan task, string product, string? expectedExe,
        string account, string? sid, bool requireStamp = false)
    {
        var root = XElement.Parse(task.Xml);
        var principal = root.Element(Ns + "Principals")?.Elements().SingleOrDefault();
        var exec = root.Element(Ns + "Actions")?.Elements().SingleOrDefault();
        var cmd = exec?.Element(Ns + "Command")?.Value ?? "";
        var args = exec?.Element(Ns + "Arguments")?.Value ?? "";
        if (task.State != (task.Enabled ? 3 : 1) || !TaskSchedulerBackend.HasRegistrationOwner(root, product, account, sid) ||
            principal?.Element(Ns + "LogonType")?.Value != "InteractiveToken" ||
            principal.Element(Ns + "RunLevel")?.Value is not (null or "LeastPrivilege") ||
            exec?.Name != Ns + "Exec" || exec.Element(Ns + "WorkingDirectory") != null ||
            !IsExecutable(cmd, product) || (expectedExe != null && !string.Equals(cmd, expectedExe, StringComparison.OrdinalIgnoreCase)) ||
            !ScheduleTrigger.TryReadRegistration(args.Split(' ', StringSplitOptions.RemoveEmptyEntries), out var trigger) ||
            trigger.Authorization != null || trigger.ScheduleId != plan.Id || (trigger.Plan == null ? requireStamp : !trigger.Matches(plan)) ||
            root.Element(Ns + "Triggers") is not { HasElements: true } triggers ||
            !triggers.Elements().All(t => t.Name == Ns + "TimeTrigger" || t.Name == Ns + "CalendarTrigger"))
            throw new InvalidOperationException($"Cannot verify {product} registration for {plan.Id:N}.");
        return root;
    }

    static (string Command, byte[]? Approval)? InspectStartup(IBrandMigrationStore store)
    {
        var command = store.ReadStartup(Old, false);
        if (command == null) return null;
        if (command is not string text || text.Split('"') is not ["", var exe, " --tray"] || !IsExecutable(exe, Old) ||
            store.ReadStartup(Current, false) != null || store.ReadStartup(Current, true) != null)
            throw new InvalidOperationException("Cannot safely migrate the startup command.");
        return (text, (byte[]?)store.ReadStartup(Old, true));
    }

    static void MoveStartup(IBrandMigrationStore store, (string Command, byte[]? Approval) saved, string exePath, Stack<Action> undo)
    {
        // Publish the original StartupApproved bytes before exposing the new Run entry.
        // SetEnabled() clears the disabled marker and must not be used here.
        if (saved.Approval != null) Change(Current, true, null, saved.Approval);
        Change(Old, false, saved.Command, null);
        Change(Current, false, null, WindowsLoginItem.StartupCommand(exePath));
        if (saved.Approval != null) Change(Old, true, saved.Approval, null);

        void Change(string name, bool approval, object? before, object? after)
        {
            Verify(before);
            undo.Push(() =>
            {
                if (Matches(before)) return;
                Verify(after);
                store.WriteStartup(name, approval, before);
                Verify(before);
            });
            store.WriteStartup(name, approval, after);
            Verify(after);

            bool Matches(object? expected)
            {
                var value = store.ReadStartup(name, approval);
                return expected is byte[] bytes && value is byte[] actual ? bytes.SequenceEqual(actual) : Equals(value, expected);
            }

            void Verify(object? expected)
            {
                if (!Matches(expected)) throw new InvalidOperationException($"Startup entry changed: {name}.");
            }
        }
    }
}
