using System.ComponentModel;
using System.Security;
using System.Text.Json;
using TentTimer.Core;

namespace TentTimer.App;

/// <summary>One bounded diagnostic, independent of the profile and its file locks.</summary>
internal static class StartupDiagnostic
{
    internal static bool Expected(Exception e) => e is IOException or UnauthorizedAccessException or
        WaitHandleCannotBeOpenedException or TimeoutException or SecurityException or Win32Exception or
        JsonException or InvalidDataException;

    internal static string Describe(Exception error) =>
        $"{AppPaths.ProductName} startup/dispatch stopped ({error.GetType().Name}, 0x{error.HResult:X8}). " +
        "Check the scheduled command, profile access and other running instances.";

    internal static void Report(Exception error)
    {
        var line = Describe(error);
        try { Console.Error.WriteLine(line); }
        catch (IOException) { }
        if (!OperatingSystem.IsWindows()) return;
        try
        {
            // WinExe has no console. Keep only the last error and never include arguments or file contents.
            var root = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            if (string.IsNullOrEmpty(root)) return;
            var dir = Directory.CreateDirectory(Path.Combine(root, AppPaths.ProductName));
            if (dir.Attributes.HasFlag(FileAttributes.ReparsePoint)) return;
            var path = Path.Combine(dir.FullName, "startup-error.log");
            if (File.Exists(path) && File.GetAttributes(path).HasFlag(FileAttributes.ReparsePoint)) return;
            File.WriteAllText(path, $"{DateTimeOffset.UtcNow:O} {line}{Environment.NewLine}");
        }
        catch (Exception e) when (Expected(e)) { System.Diagnostics.Trace.WriteLine(line); }
    }
}
