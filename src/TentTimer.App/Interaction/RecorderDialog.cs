using Avalonia.Controls;
using Avalonia.Threading;
using TentTimer.Core;
#if WINDOWS
using TentTimer.Platform.Windows;
#endif

namespace TentTimer.App.Interaction;

/// <summary>Each recording requires a fresh selection and an explicit Start.</summary>
public static class RecorderDialog
{
    public static Task<IReadOnlyList<CapturedAction>?> RecordAsync(Window owner,
        CancellationToken cancellationToken = default, bool allowLaunch = false, Func<bool>? stillAllowed = null)
    {
#if WINDOWS
        return RecordWindowsAsync(owner, cancellationToken, allowLaunch && stillAllowed is not null, stillAllowed);
#else
        return Task.FromException<IReadOnlyList<CapturedAction>?>(new PlatformNotSupportedException());
#endif
    }

#if WINDOWS
    static async Task<IReadOnlyList<CapturedAction>?> RecordWindowsAsync(Window owner, CancellationToken cancel,
        bool allowLaunch, Func<bool>? stillAllowed)
    {
        cancel.ThrowIfCancellationRequested();
        IReadOnlyList<RecorderApplication> snapshot = [];
        var picker = new RecorderPicker(allowLaunch, async () =>
        {
            snapshot = await Task.Run(WindowsMouseRecorder.Applications, cancel);
            return snapshot.Select(app => new AppChoice(app.Path, app.ProcessId)).ToArray();
        });
        using var cancelPicker = CloseWith(picker, cancel);
        if (!await picker.ShowDialog<bool>(owner) || cancel.IsCancellationRequested) return null;

        var selection = snapshot.Where(app => picker.Selected.Contains(app.ProcessId)).ToList();
        var approval = allowLaunch ? picker.LaunchApproval : null;
        if (selection.Count == 0 && approval is null) return null;
        var toolbar = new RecorderToolbar();
        using var cancelToolbar = CloseWith(toolbar, cancel);
        toolbar.Attach(handle => new WindowsMouseRecorder(handle, selection, picker.Limit, approval,
            () => !cancel.IsCancellationRequested && stillAllowed?.Invoke() == true), cancel);
        return await toolbar.ShowDialog<IReadOnlyList<CapturedAction>?>(owner);
    }

    static CancellationTokenRegistration CloseWith(Window window, CancellationToken cancel) =>
        cancel.Register(() => Dispatcher.UIThread.Post(() =>
        {
            if (window.IsVisible) window.Close();
        }));
#endif
}
