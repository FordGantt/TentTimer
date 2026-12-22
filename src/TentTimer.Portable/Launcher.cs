using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Windows.Forms;

namespace TentTimer.Portable;

// The whole Velopack installation lives in Resources. This entry point stays
// outside the directory the updater replaces, and never owns the tray icon.
internal static class Launcher
{
    [STAThread]
    static int Main(string[] args)
    {
        var scheduled = args.Length != 0 && args[0] == "--run";
        try
        {
            var resources = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "Resources");
            var current = Path.Combine(resources, "current");
            var app = Path.Combine(current, "TentTimer.exe");
            if (!File.Exists(app) || !File.Exists(Path.Combine(current, "sq.version")) ||
                !File.Exists(Path.Combine(resources, ".portable")) || !File.Exists(Path.Combine(resources, "Update.exe")))
                throw new FileNotFoundException();

            using var child = Process.Start(new ProcessStartInfo(app, ArgumentTail(Environment.CommandLine))
            {
                UseShellExecute = false,
                WorkingDirectory = current
            });
            if (child == null) return 2;
            if (!scheduled) return 0;
            child.WaitForExit();
            return child.ExitCode;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or Win32Exception or InvalidOperationException)
        {
            // A scheduled task or sign-in must never wait for a dialog.
            if (args.Length == 0 && Environment.UserInteractive)
                MessageBox.Show(CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "zh"
                    ? "无法启动 TentTimer。请将压缩包完整解压到可写目录，并保留同级的 Resources 文件夹。"
                    : "Cannot start TentTimer. Extract the full ZIP into a writable folder and keep Resources beside the launcher.",
                    "TentTimer", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 2;
        }
    }

    // Only parse argv[0]. Forward the remaining Windows arguments verbatim,
    // including quoted paths, empty arguments and trailing backslashes.
    internal static string ArgumentTail(string commandLine)
    {
        bool quoted = false;
        for (int i = 0; i < commandLine.Length; i++)
        {
            if (commandLine[i] == '"') quoted = !quoted;
            else if (!quoted && commandLine[i] is ' ' or '\t')
                return commandLine.Substring(i).TrimStart(' ', '\t');
        }
        return "";
    }
}
