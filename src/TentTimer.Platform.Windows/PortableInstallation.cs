using System.Xml.Linq;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>A verified portable layout. Only references to this copy or a missing TT binary are eligible.</summary>
public sealed class PortableInstallation
{
    const string Product = AppPaths.ProductName;
    const string FileName = Product + ".exe";
    internal const string AppId = "velopack." + Product;
    internal string Host { get; }
    internal string Launcher { get; }
    internal string Root => Path.GetDirectoryName(Launcher)!;
    readonly ILog log;

    PortableInstallation(string host, string launcher, ILog log) =>
        (Host, Launcher, this.log) = (host, launcher, log);

    public static PortableInstallation? Detect(string exe, ILog log)
    {
        try
        {
            if (!LocalExecutable(exe)) return null;
            var current = Directory.GetParent(exe)!;
            var resources = current.Parent;
            if (resources == null || !Same(current.Name, "current") ||
                !File.Exists(Path.Combine(resources.FullName, ".portable"))) return null;

            // Pre-Resources ZIPs have a Velopack launcher next to .portable. In a modern
            // layout the updater may also leave a stub there; always prefer the outer launcher.
            var root = Same(resources.Name, "Resources") ? resources.Parent : resources;
            if (root == null) return null;
            var launcher = Path.Combine(root.FullName, FileName);
            var manifest = Path.Combine(current.FullName, "sq.version");
            if (!File.Exists(exe) || !File.Exists(launcher) || !File.Exists(manifest) ||
                !File.Exists(Path.Combine(resources.FullName, "Update.exe"))) return null;
            var metadata = XElement.Load(manifest).Descendants().Where(e => e.Name.LocalName == "metadata").Single();
            string? Field(string name) => metadata.Elements().SingleOrDefault(e => e.Name.LocalName == name)?.Value;
            if (Field("id") != Product || Field("shortcutAumid") is { Length: > 0 } id && id != AppId) return null;
            return new(exe, launcher, log);
        }
        catch (Exception error)
        {
            Report(log, "layout", error);
            return null;
        }
    }

    internal static bool Same(string? a, string? b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);

    // Never resolve a shortcut, expand variables or probe UNC locations while the app starts.
    static bool LocalExecutable(string path) => path.Length > 3 && char.IsAsciiLetter(path[0]) &&
        path[1] == ':' && path[2] == '\\' && Same(Path.GetFileName(path), FileName) &&
        Same(Path.GetFullPath(path), path) && new DriveInfo(path[..3]).DriveType != DriveType.Network;

    internal bool CanRedirect(string path)
    {
        if (Same(path, Host) || Same(path, Launcher) ||
            Same(path, Path.Combine(Directory.GetParent(Host)!.Parent!.FullName, FileName))) return true;
        if (!LocalExecutable(path)) return false;
        try { _ = File.GetAttributes(path); }
        catch (FileNotFoundException) { return true; }
        catch (DirectoryNotFoundException) { return true; }
        // Access denied, an offline volume and a second live copy are not evidence of a move.
        return false;
    }

    public void RepairShell()
    {
        try
        {
            using var store = new WindowsBrandMigrationStore(Environment.UserName);
            RepairStartup(() => store.ReadStartup(Product, false), value => store.WriteStartup(Product, false, value));
        }
        catch (Exception error) { Report(log, "startup", error); }

        try
        {
            var programs = Environment.GetFolderPath(Environment.SpecialFolder.Programs);
            var roaming = Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);
            RepairShortcuts([
                Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory), programs,
                Path.Combine(programs, Product), Environment.GetFolderPath(Environment.SpecialFolder.Startup),
                Path.Combine(roaming, @"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")
            ]);
        }
        catch (Exception error) { Report(log, "shell", error); }
    }

    internal void RepairStartup(Func<object?> read, Action<string> write)
    {
        // Do not use SetEnabled: doing so clears the user's StartupApproved (Task Manager) choice.
        if (read() is not string original || original.Split('"') is not ["", var exe, " --tray"] ||
            Same(exe, Host) || !CanRedirect(exe) || !Equals(read(), original)) return;
        var command = WindowsLoginItem.StartupCommand(Host);
        write(command);
        if (!Equals(read(), command)) throw new IOException("Startup readback failed.");
        Report(log, "startup");
    }

    internal void RepairShortcuts(IEnumerable<string> directories)
    {
        foreach (var directory in directories.Distinct(StringComparer.OrdinalIgnoreCase))
        {
            try
            {
                if (!Path.IsPathFullyQualified(directory) || directory.StartsWith(@"\\", StringComparison.Ordinal) ||
                    !Directory.Exists(directory)) continue;
                foreach (var path in Directory.EnumerateFiles(directory, Product + "*.lnk"))
                {
                    try
                    {
                        if (PortableShortcut.Repair(path, this)) Report(log, "shortcut");
                    }
                    catch (Exception error) { Report(log, "shortcut", error); }
                }
            }
            catch (Exception error) { Report(log, "folder", error); }
        }
    }

    internal static void Report(ILog log, string kind, Exception? error = null)
    {
        try
        {
            log.Write(error is null ? $"Portable: repaired {kind}" :
                $"Portable: skipped {kind} ({error.GetType().Name}/0x{error.HResult:X8})");
        }
        catch (Exception) { /* Optional shell maintenance must never prevent startup. */ }
    }
}
