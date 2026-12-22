using System.Drawing;
using System.Runtime.InteropServices;
using TentTimer.Core;
using static TentTimer.Platform.Windows.PointerScope;

namespace TentTimer.Platform.Windows;

/// <summary>
/// A step may target only the authorized foreground application. Invoke a verified UIA button
/// when supported. Otherwise send mouse messages only to the validated child HWND, never to the
/// desktop input queue. There is deliberately no fallback that moves the system cursor.
/// </summary>
public static class WindowsPointerPlayer
{
    internal static bool CanPlay(PointerAction? action) =>
        action is not null && action.IsValid() &&
        ControlSafety.ValidKey(new(action.ControlType, action.AutomationId), action.Kind == PointerKind.Wheel) &&
        (action.Kind != PointerKind.Drag || ControlSafety.ValidKey(new(action.EndControlType, action.EndAutomationId), false));

    // Resolve before dispatch. Every probe runs the same authorization, sensitive-context,
    // foreground-window, ownership and unique-control checks. Only an ordinary control miss
    // may advance the search. Never retry restricted, covered, ambiguous or timed-out targets.
    internal static async Task<LocatedControl> LocateBeforeDispatch(Rectangle bounds, Point relative,
        RecordedPoint? original, ControlKey key, Func<Point, bool, Task<LocatedControl>> probe, CancellationToken token)
    {
        async Task<LocatedControl> Check(Point point, bool relocate)
        {
            token.ThrowIfCancellationRequested();
            var result = await probe(point, relocate).ConfigureAwait(false);
            token.ThrowIfCancellationRequested();
            if (result.Key != key || !bounds.Contains(result.Point)) throw Denied("Target");
            return result;
        }
        if (key.Id.Length == 0) return await Check(relative, false).ConfigureAwait(false);
        try { return await Check(relative, true).ConfigureAwait(false); }
        catch (InvalidOperationException e) when (e.Message == "Interaction.Control") { }
        try { return await Check(relative, false).ConfigureAwait(false); }
        catch (InvalidOperationException e) when (e.Message == "Interaction.Control" && original is { InRange: true })
        {
            var physical = new Point(original.X, original.Y);
            if (physical == relative || !bounds.Contains(physical)) throw;
            return await Check(physical, false).ConfigureAwait(false);
        }
    }

    public static async Task PlayAsync(string applicationPath, PointerAction action, CancellationToken cancellationToken)
    {
        var token = cancellationToken;
        token.ThrowIfCancellationRequested();
        if (!CanPlay(action)) throw Denied("Invalid");
        if (invocations.CurrentCount == 0) throw new StepException("Interaction.Busy", uncertain: true);
        var window = Resolve(applicationPath, action.WindowClass);
        var start = window.ToPoint(action.X, action.Y);
        var end = window.ToPoint(action.EndX, action.EndY);
        var startKey = new ControlKey(action.ControlType, action.AutomationId);
        var endKey = new ControlKey(action.EndControlType, action.EndAutomationId);
        if (action.Kind == PointerKind.Drag)
        {
            var drop = await LocateBeforeDispatch(window.Bounds, end, action.OriginalEnd, endKey,
                (point, relocate) => ControlLocator.LocateAsync(window, point, false, endKey, token, relocate), token)
                .ConfigureAwait(false);
            end = drop.Point;
        }

        var located = await LocateBeforeDispatch(window.Bounds, start, action.OriginalPoint, startKey,
            (point, relocate) => ControlLocator.LocateAsync(window, point, action.Kind == PointerKind.Wheel,
                startKey, token, relocate, allowInvoke: action.Kind == PointerKind.LeftClick), token).ConfigureAwait(false);
        if (located.Command is { } command)
        {
            await InvokeOnceAsync(linked => Verify(window, located.Child, located.Point, true, linked),
                command.Invoke, token).ConfigureAwait(false);
            return;
        }

        async Task Recheck(Point at, CancellationToken cancel)
        {
            bool drag = action.Kind == PointerKind.Drag;
            var key = drag ? endKey : startKey;
            // Do not relocate an in-progress gesture onto a different point, even if its
            // original control moved. The first click may have changed the page completely.
            var verified = await ControlLocator.LocateAsync(window, at, false, key, cancel).ConfigureAwait(false);
            if (!drag && verified.Child != located.Child) throw Denied("Target");
        }

        bool attempted = false;
        try
        {
            await DispatchAsync(action, located.Point, end, message =>
            {
                Verify(window, located.Child, message.Point, message.Point == located.Point, token);
                if (!PointerCoordinates.ToReceiver(located.Child, message.Point, message.Code == Wheel, out var client))
                    throw Denied("Target");
                int packed = Pack(client);
                token.ThrowIfCancellationRequested();
                attempted = true;
                if (!Send(located.Child, message.Code, message.Flags, packed)) throw Denied("Busy");
            }, () =>
            {
                // Focus may have moved by now. Only cancel the original recipient in the
                // original process. Never synthesize a button-up on a replacement window.
                if (attempted && WindowsSession.Current == DesktopState.Ready &&
                    window.App.Same(Identity(Pid(located.Child))) && RootOf(located.Child) == window.Root &&
                    Pid(window.Root) == window.App.ProcessId)
                    Send(located.Child, 0x001F, 0, 0); // WM_CANCELMODE
            }, token, Recheck).ConfigureAwait(false);
        }
        catch (Exception error) when (attempted) { throw Uncertain(error); }
    }

    static readonly SemaphoreSlim invocations = new(1, 1);

    // A provider may still finish a call after its timeout. No retry or fallback click
    // is permitted once invocation started. Bound outstanding calls even for hung apps.
    internal static async Task InvokeOnceAsync(Action<CancellationToken> verify, Action invoke, CancellationToken token)
    {
        using var budget = CancellationTokenSource.CreateLinkedTokenSource(token);
        budget.CancelAfter(TimeSpan.FromSeconds(2));
        var linked = budget.Token;
        if (!invocations.Wait(0, token)) throw new StepException("Interaction.Busy", uncertain: true);

        int state = 0; // 0 pending, 1 issued, 2 abandoned before issue
        var pending = Task.Run(() =>
        {
            try
            {
                verify(linked);
                linked.ThrowIfCancellationRequested();
                if (Interlocked.CompareExchange(ref state, 1, 0) == 0) invoke();
                return null;
            }
            catch (Exception error) { return error; }
            finally { invocations.Release(); }
        });
        try
        {
            // A late provider failure is returned as data, so no abandoned task can fault
            // unobserved after the caller has stopped waiting.
            if (await pending.WaitAsync(linked).ConfigureAwait(false) is { } error)
                System.Runtime.ExceptionServices.ExceptionDispatchInfo.Throw(error);
        }
        catch (Exception error)
        {
            if (Interlocked.Exchange(ref state, 2) == 1) throw Uncertain(error);
            if (error is OperationCanceledException) token.ThrowIfCancellationRequested();
            if (error is InvalidOperationException && error.Message.StartsWith("Interaction.", StringComparison.Ordinal)) throw;
            throw Denied(error is TimeoutException or OperationCanceledException ? "Busy" : "Control");
        }
    }

    static StepException Uncertain(Exception error)
    {
        string reason = error switch
        {
            TimeoutException or OperationCanceledException => "Interaction.Busy",
            InvalidOperationException { Message: "Interaction.Target" or "Interaction.Restricted" or
                "Interaction.Busy" or "Interaction.Ambiguous" } => error.Message,
            _ => "Interaction.Control",
        };
        return new StepException(reason, uncertain: true);
    }

    static void Verify(TargetWindow window, nint child, Point point, bool initial, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        if (!window.IsCurrent() || !window.OwnsPoint(point, out var hit) || initial && hit != child ||
            RootOf(child) != window.Root || Pid(child) != window.App.ProcessId) throw Denied("Target");
        token.ThrowIfCancellationRequested();
    }

    internal const uint Move = 0x0200, Down = 0x0201, Up = 0x0202, DoubleDown = 0x0203,
        RightDown = 0x0204, RightUp = 0x0205, Wheel = 0x020A;

    internal readonly record struct MouseMessage(uint Code, int Flags, Point Point);

    internal static async Task DispatchAsync(PointerAction action, Point start, Point end,
        Action<MouseMessage> deliver, Action abort, CancellationToken token,
        Func<Point, CancellationToken, Task>? recheck = null)
    {
        void Deliver(uint code, int buttons, Point at)
        {
            token.ThrowIfCancellationRequested();
            deliver(new MouseMessage(code, buttons, at));
        }

        if (action.Kind == PointerKind.Wheel)
        {
            Deliver(Wheel, action.WheelDelta << 16, start);
            return;
        }
        token.ThrowIfCancellationRequested();
        // A timed-out send may already have pressed the button at the destination.
        bool pressed = true;
        try
        {
            var right = action.Kind == PointerKind.RightClick;
            Deliver(right ? RightDown : Down, right ? 2 : 1, start);
            if (action.Kind == PointerKind.Drag)
            {
                int duration = Math.Clamp(action.DurationMs, 60, 30000);
                int frames = Math.Clamp(duration / 24, 3, 400);
                for (int i = 1; i <= frames; i++)
                {
                    await Task.Delay(duration * i / frames - duration * (i - 1) / frames, token).ConfigureAwait(false);
                    var at = new Point(
                        (int)Math.Round(start.X + (end.X - start.X) * (double)i / frames),
                        (int)Math.Round(start.Y + (end.Y - start.Y) * (double)i / frames));
                    Deliver(Move, 1, at);
                }
                if (recheck is not null) await recheck(end, token).ConfigureAwait(false);
                Deliver(Up, 0, end);
            }
            else
            {
                Deliver(right ? RightUp : Up, 0, start);
                if (action.Kind == PointerKind.DoubleClick)
                {
                    pressed = false;
                    await Task.Delay(45, token).ConfigureAwait(false);
                    if (recheck is not null) await recheck(start, token).ConfigureAwait(false);
                    pressed = true;
                    Deliver(DoubleDown, 1, start);
                    Deliver(Up, 0, start);
                }
            }
            pressed = false;
        }
        finally { if (pressed) abort(); }
    }

    internal static int Pack(Point point)
    {
        if (point.X is < short.MinValue or > short.MaxValue || point.Y is < short.MinValue or > short.MaxValue)
            throw Denied("Target");
        return (ushort)point.X | (point.Y << 16);
    }

    static bool Send(nint handle, uint message, int flags, int data) =>
        SendMessageTimeoutW(handle, message, flags, data, 0x23, 500, out _) != 0;

    [DllImport("user32.dll", ExactSpelling = true)]
    static extern nint SendMessageTimeoutW(nint window, uint message, nint wParam, nint lParam,
        uint flags, uint milliseconds, out nuint answer);
}
