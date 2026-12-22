using System.Runtime.InteropServices;
using System.Windows.Automation;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>Windows may refuse a foreground request from a scheduled task. The
/// action is complete only after the authorized window actually has focus.</summary>
internal static class WindowFocus
{
    internal static async Task RequestAsync(Action verifyTarget, Func<bool> isForeground,
        Action requestActivation, Action requestProviderFocus, CancellationToken token)
    {
        // One native request, then at most one UI Automation request for this exact
        // window. Let Windows or the user complete activation within the step budget.
        var attempts = 0;
        while (true)
        {
            token.ThrowIfCancellationRequested();
            verifyTarget();
            if (isForeground()) return;
            if (attempts == 0) requestActivation();
            else if (attempts == 2) requestProviderFocus();
            attempts++;
            await Task.Delay(150, token).ConfigureAwait(false);
        }
    }

    internal static void AskProvider(nint window, int processId, Action verifyTarget)
    {
        // Runs on the MTA worker. Never poll editable fields or synthesize input to
        // activate an application. A provider returning success is not proof of focus.
        try
        {
            var root = AutomationElement.FromHandle(window);
            if (root is null) return;
            var current = root.Current;
            if (current.ProcessId != processId || (nint)current.NativeWindowHandle != window ||
                !current.IsEnabled || current.IsOffscreen ||
                ControlSafety.WindowRestricted(current.IsPassword, current.AutomationId ?? "", current.ClassName ?? ""))
                return;
            verifyTarget();
            if (PointerScope.Foreground != window) root.SetFocus();
        }
        catch (Exception e) when (e is ElementNotAvailableException or ElementNotEnabledException or
            COMException or InvalidOperationException or ArgumentException or NotSupportedException or
            UnauthorizedAccessException or System.Security.SecurityException or TimeoutException)
        {
            // The provider may not implement SetFocus. Keep waiting for a normal
            // foreground transition, with cancellation and identity checks intact.
        }
    }
}
