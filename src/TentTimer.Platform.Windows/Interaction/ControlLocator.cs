using System.Drawing;
using System.Runtime.InteropServices;
using System.Windows.Automation;
using static TentTimer.Platform.Windows.PointerScope;
using UiaPoint = System.Windows.Point;

namespace TentTimer.Platform.Windows;

internal readonly record struct ControlKey(int Type, string Id);
internal readonly record struct LocatedControl(ControlKey Key, Point Point, nint Child, InvokePattern? Command);

internal static class ControlLocator
{
    // A broken UIA provider must not block the recorder window or an emergency stop.
    // Abandoned probes can only read metadata, never send a mouse action.
    static readonly SemaphoreSlim probes = new(2, 2);

    public static async Task<LocatedControl> LocateAsync(TargetWindow window, Point point, bool wheel,
        ControlKey? expected, CancellationToken cancel, bool relocate = false, bool allowInvoke = false)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        timeout.CancelAfter(TimeSpan.FromSeconds(2));
        var token = timeout.Token;
        try
        {
            await probes.WaitAsync(token).ConfigureAwait(false);
            var pending = Task.Run(() =>
            {
                try { return Locate(window, point, wheel, expected, token, relocate, allowInvoke); }
                finally { probes.Release(); }
            });
            return await pending.WaitAsync(token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested) { throw Denied("Busy"); }
        catch (InvalidOperationException error) when (error.Message.StartsWith("Interaction.", StringComparison.Ordinal)) { throw; }
        catch (Exception error) when (error is ElementNotAvailableException or ElementNotEnabledException
            or COMException or ArgumentException or InvalidOperationException or NotSupportedException
            or UnauthorizedAccessException or TimeoutException or System.Security.SecurityException or OverflowException)
        { throw Denied("Control"); }
    }

    static (AutomationElementCollection Elements, ControlKey[] Keys) Inspect(AutomationElement root, CancellationToken token)
    {
        token.ThrowIfCancellationRequested();
        var top = root.Current;
        if (ControlSafety.WindowRestricted(top.IsPassword, top.AutomationId ?? "", top.ClassName ?? ""))
            throw Denied("Restricted");

        // Batch structural properties in one cross-process request. Do not request names,
        // values, help text or other data that might contain private application content.
        var cache = new CacheRequest { TreeScope = TreeScope.Element };
        cache.Add(AutomationElement.IsPasswordProperty);
        cache.Add(AutomationElement.AutomationIdProperty);
        cache.Add(AutomationElement.ClassNameProperty);
        cache.Add(AutomationElement.ControlTypeProperty);
        AutomationElementCollection elements;
        using (cache.Activate())
            elements = root.FindAll(TreeScope.Descendants, new PropertyCondition(AutomationElement.IsOffscreenProperty, false));
        token.ThrowIfCancellationRequested();
        if (elements.Count > 2048) throw Denied("Busy");
        var keys = new ControlKey[elements.Count];
        for (int i = 0; i < elements.Count; i++)
        {
            token.ThrowIfCancellationRequested();
            var item = elements[i].Cached;
            string id = item.AutomationId ?? "";
            if (ControlSafety.WindowRestricted(item.IsPassword, id, item.ClassName ?? "")) throw Denied("Restricted");
            keys[i] = new(item.ControlType.Id, ControlSafety.StableId(id));
        }
        return (elements, keys);
    }

    static LocatedControl Locate(TargetWindow window, Point point, bool wheel, ControlKey? expected,
        CancellationToken token, bool relocate, bool allowInvoke)
    {
        token.ThrowIfCancellationRequested();
        if (!window.IsCurrent()) throw Denied("Target");
        var root = AutomationElement.FromHandle(window.Root);
        if (root is null || root.Current.ProcessId != window.App.ProcessId) throw Denied("Target");

        // Popup menus may be separate roots. Also reject a sensitive foreground owner.
        if (window.Root != window.Foreground)
        {
            var owner = AutomationElement.FromHandle(window.Foreground);
            if (owner is null || owner.Current.ProcessId != window.App.ProcessId) throw Denied("Target");
            Inspect(owner, token);
        }
        var (elements, keys) = Inspect(root, token);
        if (expected is { } target && !ControlSafety.ValidKey(target, wheel)) throw Denied("Invalid");
        if (relocate && expected is { Id.Length: > 0 } identified)
        {
            var match = elements[ControlSafety.UniqueIndex(keys, identified)];
            var box = match.Current.BoundingRectangle;
            if (box.IsEmpty || box.Width < 1 || box.Height < 1) throw Denied("Control");
            if (!box.Contains(new UiaPoint(point.X, point.Y)))
                point = new(checked((int)(box.Left + box.Width / 2)), checked((int)(box.Top + box.Height / 2)));
        }

        token.ThrowIfCancellationRequested();
        if (!window.OwnsPoint(point, out var child) || !window.IsCurrent()) throw Denied("Target");
        var node = AutomationElement.FromPoint(new UiaPoint(point.X, point.Y));
        ControlKey? selected = null;
        AutomationElement? chosen = null;
        bool reachedRoot = false;
        for (int depth = 0; node is not null && depth < 24; depth++)
        {
            token.ThrowIfCancellationRequested();
            var meta = node.Current;
            if (meta.ProcessId != window.App.ProcessId) throw Denied("Target");
            if (meta.IsPassword) throw Denied("Restricted");
            int type = meta.ControlType.Id;
            string id = meta.AutomationId ?? "";
            if (ControlSafety.Sensitive(type, false, id, meta.ClassName ?? "")) throw Denied("Restricted");
            // Treat a slider/scrollbar thumb as part of its track. It moves during a
            // drag, but the track is the same verifiable control at both ends.
            bool track = selected is { Type: 50027 } && type is 50014 or 50015;
            if ((selected is null || track) && ControlSafety.Supported(type, wheel) && meta.IsEnabled && !meta.IsOffscreen)
            {
                selected = new(type, ControlSafety.StableId(id));
                chosen = node;
            }
            if (meta.NativeWindowHandle == window.Root || Automation.Compare(node, root))
            {
                reachedRoot = true;
                break;
            }
            node = TreeWalker.RawViewWalker.GetParent(node);
        }
        token.ThrowIfCancellationRequested();
        if (!reachedRoot || selected is not { } key) throw Denied("Restricted");
        if (expected is not null && expected != key) throw Denied("Control");
        var index = ControlSafety.UniqueIndex(keys, key);
        if (chosen is null || !Automation.Compare(chosen, elements[index])) throw Denied("Control");
        if (!window.IsCurrent() || !window.OwnsPoint(point, out var current) || child != current) throw Denied("Target");
        InvokePattern? command = null;
        if (allowInvoke && expected is { Id.Length: > 0 } &&
            chosen.TryGetCurrentPattern(InvokePattern.Pattern, out var pattern)) command = pattern as InvokePattern;
        return new(key, point, child, command);
    }
}
