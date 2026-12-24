using System.Drawing;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>Turns inspected gestures into editable steps. All time input excludes manual pauses.</summary>
internal sealed class CapturedSequence(int doubleClickMs, int dragWidth, int dragHeight)
{
    internal const int MaxActions = 90;
    readonly List<CapturedAction> actions = [];
    readonly HashSet<string> seen = new(StringComparer.OrdinalIgnoreCase);
    nint lastWindow;
    int lastTime;

    public IReadOnlyList<CapturedAction> Actions => actions;
    public bool Full => actions.Count >= MaxActions;

    public void Launch(RecorderApplication app, LaunchIdentity identity) =>
        Add(CapturedKind.Launch, app.Path, 0, identity: identity);

    public void Focus(RecorderApplication app, nint foreground, int at)
    {
        if (foreground == lastWindow || Full) return;
        if (seen.Add(app.Path)) Add(CapturedKind.WaitForWindow, app.Path, at);
        Add(CapturedKind.Focus, app.Path, at);
        lastWindow = foreground;
    }

    // Never merge gestures across a pause, an obscured toolbar or another foreground app.
    public void EndFocus() => lastWindow = 0;

    public bool IsDrag(Point from, Point to) =>
        Math.Abs(from.X - to.X) >= dragWidth || Math.Abs(from.Y - to.Y) >= dragHeight;

    public bool Record(TargetWindow window, ControlKey key, Point start, Point end,
        int down, int up, PointerKind kind, int wheel = 0, ControlKey? destination = null)
    {
        if (Full || window.Foreground != lastWindow || !window.Bounds.Contains(start) ||
            !window.Bounds.Contains(end) || down < 0 || up < down || up - down > 30000 ||
            !ControlSafety.ValidKey(key, kind == PointerKind.Wheel)) return false;
        if (IsDrag(start, end))
        {
            if (kind != PointerKind.LeftClick || destination is not { } drop || !ControlSafety.ValidKey(drop, false))
                return false;
            kind = PointerKind.Drag;
        }

        else if (destination is not null || kind is not (PointerKind.LeftClick or PointerKind.RightClick or PointerKind.Wheel))
            return false;

        var pointer = new PointerAction
        {
            Kind = kind, X = window.X(start), Y = window.Y(start),
            EndX = window.X(end), EndY = window.Y(end),
            WheelDelta = wheel, DurationMs = up - down, AutomationId = key.Id,
            ControlType = key.Type, WindowClass = window.Class,
            EndControlType = destination?.Type ?? 0, EndAutomationId = destination?.Id ?? "",
            OriginalPoint = key.Id.Length > 0 ? new RecordedPoint(start.X, start.Y) : null,
            OriginalEnd = destination is { Id.Length: > 0 } ? new RecordedPoint(end.X, end.Y) : null,
        };
        if (!pointer.IsValid()) return false;
        if (actions.LastOrDefault() is { Pointer: { } previous } last && last.ApplicationPath == window.App.Path &&
            previous.Kind == kind && previous.ControlType == key.Type && previous.AutomationId == key.Id &&
            previous.WindowClass == window.Class && !IsDrag(window.ToPoint(previous.X, previous.Y), start) &&
            down >= lastTime)
        {
            if (kind == PointerKind.LeftClick && down - lastTime + previous.DurationMs <= doubleClickMs)
            {
                actions[^1] = last with { Pointer = previous with { Kind = PointerKind.DoubleClick } };
                lastTime = up;
                return true;
            }
            if (kind == PointerKind.Wheel && down - lastTime < 150 && Math.Sign(wheel) == Math.Sign(previous.WheelDelta)
                && Math.Abs(previous.WheelDelta + wheel) <= 12000)
            {
                actions[^1] = last with { Pointer = previous with { WheelDelta = previous.WheelDelta + wheel } };
                lastTime = up;
                return true;
            }
        }
        Add(CapturedKind.Pointer, window.App.Path, down, pointer);
        lastTime = up;
        return true;
    }

    void Add(CapturedKind kind, string path, int time, PointerAction? pointer = null, LaunchIdentity? identity = null)
    {
        if (Full) return;
        actions.Add(new(kind, path, Math.Clamp(time - lastTime, 0, 300000), pointer, identity));
        lastTime = time;
    }
}
