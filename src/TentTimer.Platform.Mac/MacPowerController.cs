using TentTimer.Core;

namespace TentTimer.Platform.Mac;

public sealed class MacPowerController : IPowerController
{
    readonly ILog log;
    readonly ICommandRunner runner;

    public MacPowerController(ILog log) : this(log, ProcessCommandRunner.Instance) { }

    internal MacPowerController(ILog log, ICommandRunner runner)
    {
        this.log = log;
        this.runner = runner;
    }

    public void Shutdown() => ShutDownOrRestart("shut down");
    public void Restart() => ShutDownOrRestart("restart");

    // Macs have no Modern Standby problem: a pmset wake fires from ordinary sleep.
    public void Sleep() => SleepNow();

    // pmset decides between sleep and hibernate itself (hibernatemode, standby); there is no "hibernate now".
    public void Hibernate() => SleepNow();

    public void TurnDisplayOn()
    {
        // -u declares user activity, which turns the display on after a scheduled wake; -t ends the assertion.
        var result = runner.Run(Tools.Caffeinate, "-u", "-t", "5");
        log.Write(result.Succeeded ? "Display on requested" : $"caffeinate failed ({result.ExitCode}): {result.Text}");
    }

    void SleepNow()
    {
        log.Write("Sleeping");
        var result = runner.Run(Tools.Pmset, "sleepnow");
        if (!result.Succeeded) log.Write($"pmset sleepnow failed ({result.ExitCode}): {result.Text}");
    }

    void ShutDownOrRestart(string systemEventsCommand)
    {
        log.Write($"System Events {systemEventsCommand}");
        // Needs the Automation permission for System Events; an app with unsaved changes can still stop it.
        var result = AppleScript.Run(runner, $"tell application \"System Events\" to {systemEventsCommand}");
        if (!result.Succeeded)
            throw new InvalidOperationException($"Could not {systemEventsCommand} ({result.ExitCode}): {result.Text}");
    }
}
