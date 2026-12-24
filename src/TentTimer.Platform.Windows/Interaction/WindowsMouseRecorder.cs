using System.Diagnostics;
using System.Drawing;
using System.Runtime.InteropServices;
using TentTimer.Core;
using static TentTimer.Platform.Windows.PointerScope;

namespace TentTimer.Platform.Windows;

public enum RecorderState { Waiting, Recording, Paused, Complete, Failed }

/// <summary>
/// A short, explicit recording on the visible toolbar HWND. The UI calls Pulse only while
/// recording. Mouse packets remain with the original application. No keyboard device or
/// system input hook is registered. Losing the authorized foreground stops the subscription.
/// </summary>
public sealed class WindowsMouseRecorder : IDisposable
{
    readonly CapturedSequence sequence = new((int)GetDoubleClickTime(),
        Math.Max(3, GetSystemMetrics(68)), Math.Max(3, GetSystemMetrics(69)));
    readonly Stopwatch clock = Stopwatch.StartNew();
    readonly Stopwatch active = new();
    readonly Dictionary<int, RecorderApplication> allowed;
    readonly nint toolbar;
    readonly TimeSpan limit;
    readonly Queue<Gesture> pending = new();
    RecorderApplication? current;
    nint foreground;
    CancellationTokenSource? inspection;
    Press? press;
    bool subscribed;
    bool disposed;

    public RecorderState State { get; private set; }
    public int Skipped { get; private set; }
    public string? ApplicationName => current is null ? null : Path.GetFileName(current.Path);
    public int Count => sequence.Actions.Count;
    public TimeSpan Remaining => clock.Elapsed < limit ? limit - clock.Elapsed : TimeSpan.Zero;
    public IReadOnlyList<CapturedAction> Result => sequence.Actions.ToArray();
    public static IReadOnlyList<RecorderApplication> Applications() => PointerScope.Applications();

    public WindowsMouseRecorder(nint visibleToolbar, IEnumerable<RecorderApplication> applications,
        TimeSpan duration, LaunchIdentity? launch = null, Func<bool>? stillAllowed = null)
    {
        if (duration <= TimeSpan.Zero || duration > TimeSpan.FromMinutes(5)) throw Denied("Invalid");
        if (WindowsSession.Current != DesktopState.Ready || Pid(visibleToolbar) != Environment.ProcessId ||
            !Visible(visibleToolbar)) throw Denied("Unavailable");
        toolbar = visibleToolbar;
        limit = duration;
        allowed = applications.Where(a => a.Same(Identity(a.ProcessId))).ToDictionary(a => a.ProcessId);
        if (launch is not null)
        {
            // Called only after the user chose an executable and explicitly pressed Start.
            if (!AllowedPath(launch.CanonicalPath)) throw Denied("Invalid");
            using var approved = WindowsLaunchSecurity.Open(launch.CanonicalPath, launch);
            if (stillAllowed?.Invoke() != true || WindowsSession.Current != DesktopState.Ready)
                throw new StepException("Changed");
            using var process = approved.Start("", createNoWindow: false);
            if (Identity(process.Id) is not { } app ||
                !string.Equals(app.Path, approved.Identity.CanonicalPath, StringComparison.OrdinalIgnoreCase))
                throw Denied("LaunchError");
            allowed[app.ProcessId] = app;
            sequence.Launch(app, approved.Identity);
        }
        if (allowed.Count == 0) throw Denied("Select");
    }

    public void Pause()
    {
        if (State is RecorderState.Waiting or RecorderState.Recording)
        {
            ReleaseTarget();
            if (State != RecorderState.Failed) State = RecorderState.Paused;
        }
    }

    public void Resume()
    {
        if (State == RecorderState.Paused && !disposed)
        {
            State = RecorderState.Waiting;
            Pulse();
        }
    }

    public void Pulse()
    {
        if (disposed || State is RecorderState.Complete or RecorderState.Failed) return;
        Drain();
        if (clock.Elapsed >= limit || sequence.Full)
        {
            ReleaseTarget();
            if (State != RecorderState.Failed) State = RecorderState.Complete;
            return;
        }
        if (State == RecorderState.Paused) return;
        if (!Visible(toolbar) || WindowsSession.Current != DesktopState.Ready)
        {
            Pause();
            return;
        }
        var front = Foreground;
        if (!allowed.TryGetValue(Pid(front), out var app) || !app.Same(Identity(app.ProcessId)))
        {
            if (subscribed) ReleaseTarget();
            return;
        }
        if (front == foreground && subscribed) return;
        ReleaseTarget();
        if (State == RecorderState.Failed) return;
        if (!ChangeSubscription(enable: true))
        {
            State = RecorderState.Failed;
            return;
        }
        current = app;
        foreground = front;
        State = RecorderState.Recording;
        inspection = new CancellationTokenSource();
        sequence.Focus(app, front, Time);
        active.Start();
    }

    int Time => (int)active.ElapsedMilliseconds;

    // Called from the toolbar's own message handler. No mouse movements are stored.
    public void ReadMouse(nint packet)
    {
        if (disposed || !subscribed || current is null || inspection is null || State != RecorderState.Recording) return;
        if (Foreground != foreground || Pid(foreground) != current.ProcessId || clock.Elapsed >= limit ||
            sequence.Full || !Visible(toolbar))
        {
            ReleaseTarget();
            return;
        }
        if (!PointerCoordinates.TryMessagePoint(toolbar, out var point)) { press = null; return; }
        var hit = WindowFromPhysicalPoint(point);
        if (Pid(hit) != current.ProcessId)
        {
            press = null;
            return;
        }
        uint size = (uint)Marshal.SizeOf<MousePacket>();
        if (GetRawInputData(packet, 0x10000003, out var raw, ref size, (uint)Marshal.SizeOf<Header>()) != size ||
            raw.Header.Type != 0 || (raw.Buttons & 0x040F) == 0) return;
        if (TryWindow(current, foreground, RootOf(hit)) is not { } window ||
            !window.Bounds.Contains(point) || !window.IsCurrent())
        {
            if (press is not null) Skipped++;
            press = null;
            if (WindowsSession.Current != DesktopState.Ready) Pause();
            return;
        }
        var time = Time;
        var token = inspection.Token;
        Drain();
        if (pending.Count >= 16 || sequence.Full)
        {
            Skipped++;
            press = null;
            return;
        }
        if ((raw.Buttons & 0x0400) != 0 && raw.Wheel != 0)
        {
            var target = new Press(window, point, time, PointerKind.Wheel, Probe(window, hit, point, true, token));
            pending.Enqueue(new(target, point, time, raw.Wheel, null));
        }
        if ((raw.Buttons & 0x0005) != 0)
        {
            if (press is not null) Skipped++;
            press = new(window, point, time, (raw.Buttons & 1) != 0 ? PointerKind.LeftClick : PointerKind.RightClick,
                Probe(window, hit, point, false, token));
        }
        if ((raw.Buttons & 0x000a) != 0)
        {
            var start = press;
            press = null;
            if (start is null) return;
            if (start.Window != window || ((raw.Buttons & 2) != 0) != (start.Kind == PointerKind.LeftClick))
            {
                Skipped++;
                return;
            }
            var end = sequence.IsDrag(start.Point, point) ? Probe(window, hit, point, false, token) : null;
            pending.Enqueue(new(start, point, time, 0, end));
        }
    }

    static async Task<LocatedControl?> Probe(TargetWindow window, nint recipient, Point point, bool wheel, CancellationToken cancel)
    {
        try
        {
            var found = await ControlLocator.LocateAsync(window, point, wheel, null, cancel).ConfigureAwait(false);
            return found.Child == recipient ? found : null;
        }
        catch (Exception) { return null; } // Providers can disappear between physical press and inspection.
    }

    void Drain()
    {
        while (pending.TryPeek(out var item) && item.Down.Hit.IsCompleted && item.End is not { IsCompleted: false })
        {
            pending.Dequeue();
            if (item.Down.Hit.Result is not { } hit || item.End is { Result: null } ||
                !sequence.Record(item.Down.Window, hit.Key, item.Down.Point, item.To, item.Down.At,
                    item.At, item.Down.Kind, item.Wheel, item.End?.Result?.Key)) Skipped++;
        }
    }

    void ReleaseTarget()
    {
        active.Stop();
        if (subscribed && !ChangeSubscription(enable: false)) State = RecorderState.Failed;
        inspection?.Cancel();
        inspection?.Dispose();
        inspection = null;
        Drain();
        Skipped += pending.Count + (press is null ? 0 : 1);
        pending.Clear();
        sequence.EndFocus();
        press = null;
        current = null;
        foreground = 0;
        if (State == RecorderState.Recording) State = RecorderState.Waiting;
    }

    bool ChangeSubscription(bool enable)
    {
        uint size = (uint)Marshal.SizeOf<Device>();
        if (enable)
        {
            // Never take over an existing registration belonging to a different component.
            uint count = 0;
            if (GetRegisteredRawInputDevices(null, ref count, size) == uint.MaxValue || count > 128) return false;
            if (count > 0)
            {
                var registered = new Device[count];
                if (GetRegisteredRawInputDevices(registered, ref count, size) == uint.MaxValue ||
                    registered.Any(d => d.Page == 1 && d.Usage == 2)) return false;
            }
        }
        var device = new Device
        {
            Page = 1, Usage = 2, // Generic Desktop, Mouse only
            Flags = enable ? 0x100u : 0x1u, // INPUTSINK while authorized; REMOVE on exit
            Target = enable ? toolbar : 0
        };
        if (!RegisterRawInputDevices(ref device, 1, size)) return false;
        subscribed = enable;
        return true;
    }

    public void Dispose()
    {
        if (disposed) return;
        ReleaseTarget();
        disposed = true;
        clock.Stop();
    }

    sealed record Press(TargetWindow Window, Point Point, int At, PointerKind Kind, Task<LocatedControl?> Hit);
    sealed record Gesture(Press Down, Point To, int At, int Wheel, Task<LocatedControl?>? End);

    [StructLayout(LayoutKind.Sequential)]
    struct Device { public ushort Page, Usage; public uint Flags; public nint Target; }
    [StructLayout(LayoutKind.Sequential)]
    struct Header { public uint Type, Size; public nint Device, Param; }
    [StructLayout(LayoutKind.Sequential)]
    struct MousePacket
    {
        public Header Header;
        public uint FlagsAndPadding;
        public ushort Buttons;
        public short Wheel;
        public uint RawButtons;
        public int DeltaX, DeltaY;
        public uint Extra;
    }

    [DllImport("user32.dll")] static extern bool RegisterRawInputDevices(ref Device device, uint count, uint size);
    [DllImport("user32.dll")] static extern uint GetRegisteredRawInputDevices([Out] Device[]? devices, ref uint count, uint size);
    [DllImport("user32.dll")] static extern uint GetRawInputData(nint packet, uint command,
        out MousePacket data, ref uint size, uint headerSize);
    [DllImport("user32.dll")] static extern uint GetDoubleClickTime();
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
}
