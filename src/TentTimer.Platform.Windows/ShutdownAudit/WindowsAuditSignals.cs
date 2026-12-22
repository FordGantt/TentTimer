using Microsoft.Win32;

namespace TentTimer.Platform.Windows;

/// <summary>Event-driven tray notifications, subscribed only when a reminder needs them.</summary>
public sealed class WindowsAuditSignals : IDisposable
{
    readonly Action resume;
    readonly Action unlock;

    public WindowsAuditSignals(bool watchResume, Action resumed, Action desktopAvailable)
    {
        resume = resumed;
        unlock = desktopAvailable;
        try
        {
            if (watchResume) SystemEvents.PowerModeChanged += OnPowerModeChanged;
            SystemEvents.SessionSwitch += OnSessionSwitch;
        }
        catch
        {
            Dispose();
            throw;
        }
    }

    void OnPowerModeChanged(object sender, PowerModeChangedEventArgs e)
    {
        if (e.Mode == PowerModes.Resume) resume();
    }

    void OnSessionSwitch(object sender, SessionSwitchEventArgs e)
    {
        if (e.Reason is SessionSwitchReason.SessionUnlock or SessionSwitchReason.SessionLogon
            or SessionSwitchReason.ConsoleConnect or SessionSwitchReason.RemoteConnect) unlock();
    }

    public void Dispose()
    {
        SystemEvents.PowerModeChanged -= OnPowerModeChanged;
        SystemEvents.SessionSwitch -= OnSessionSwitch;
    }
}
