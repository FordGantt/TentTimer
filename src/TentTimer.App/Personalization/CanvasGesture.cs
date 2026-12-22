using Avalonia;

namespace TentTimer.App.Personalization;

/// <summary>One immutable drag baseline. A gesture may yield many previews but commits only once.</summary>
internal sealed class CanvasGesture
{
    readonly Dictionary<string, Rect> others;
    readonly string key;
    readonly Size extent;
    readonly double minimumWidth;
    readonly Func<double, double> minimumHeight;
    readonly bool snap;
    public Rect Original { get; }
    public CanvasEdge Edge { get; }

    public CanvasGesture(string key, Rect start, IEnumerable<KeyValuePair<string, Rect>> cells,
        Size extent, double minimumWidth, Func<double, double> minimumHeight, CanvasEdge edge, bool snap)
    {
        this.key = key;
        Original = start;
        others = cells.Where(pair => pair.Key != key).ToDictionary();
        this.extent = extent;
        this.minimumWidth = Math.Min(extent.Width, minimumWidth);
        this.minimumHeight = minimumHeight;
        Edge = edge;
        this.snap = snap;
    }

    double Align(double value) => snap ? Math.Round(value / CanvasLayout.GridStep) * CanvasLayout.GridStep : Math.Round(value);

    public IReadOnlyDictionary<string, Rect>? Resolve(Vector delta)
    {
        var before = Original;
        if (Math.Abs(delta.X) < .01 && Math.Abs(delta.Y) < .01)
            return Place(before);
        if (Edge == CanvasEdge.None)
        {
            var x = Math.Abs(delta.X) < .01 ? before.X : Align(before.X + delta.X);
            var y = Math.Abs(delta.Y) < .01 ? before.Y : Align(before.Y + delta.Y);
            return Place(new Rect(x, y, before.Width, before.Height));
        }

        var left = before.Left;
        var right = before.Right;
        var top = before.Top;
        var bottom = before.Bottom;
        if (Edge.HasFlag(CanvasEdge.Left))
            left = Math.Clamp(Align(left + delta.X), 0, Math.Max(0, right - minimumWidth));
        if (Edge.HasFlag(CanvasEdge.Right))
            right = Math.Clamp(Align(right + delta.X), Math.Min(extent.Width, left + minimumWidth), extent.Width);
        var minH = Math.Max(1, minimumHeight(right - left));
        if (minH > extent.Height) return null;
        if (Edge.HasFlag(CanvasEdge.Top))
            top = Math.Clamp(Align(top + delta.Y), 0, Math.Max(0, bottom - minH));
        if (Edge.HasFlag(CanvasEdge.Bottom))
            bottom = Math.Clamp(Align(bottom + delta.Y), Math.Min(top + minH, extent.Height), extent.Height);
        bottom = Math.Max(bottom, top + minH);
        if (bottom > extent.Height + .01) return null;
        var wanted = new Rect(left, top, right - left, bottom - top);
        return Resize(wanted);
    }

    public IReadOnlyDictionary<string, Rect>? Place(Rect wanted)
    {
        if (wanted.Width > extent.Width + .01 || wanted.Height > extent.Height + .01) return null;
        var candidate = new Rect(Math.Clamp(wanted.X, 0, Math.Max(0, extent.Width - wanted.Width)),
            Math.Clamp(wanted.Y, 0, Math.Max(0, extent.Height - wanted.Height)), wanted.Width, wanted.Height);
        if (CanvasLayout.Clear(candidate, others.Values)) return Result(candidate);
        var pushed = Displace(candidate);
        if (pushed is not null) return pushed;
        // A packed canvas can slide along an obstacle without overlapping or growing the page.
        var nearest = CanvasLayout.Nearest(candidate, others.Values, extent.Width, extent.Height);
        return nearest is { } legal ? Result(legal) : null;
    }

    public IReadOnlyDictionary<string, Rect>? Resize(Rect candidate)
    {
        if (CanvasLayout.Clear(candidate, others.Values)) return Result(candidate);
        if (Displace(candidate) is { } pushed) return pushed;
        // Keep the opposite edge stationary when there is no room to displace a neighbour.
        double left = candidate.Left, top = candidate.Top, right = candidate.Right, bottom = candidate.Bottom;
        foreach (var r in others.Values)
        {
            if (r.Right + CanvasLayout.Gap <= left || right + CanvasLayout.Gap <= r.Left ||
                r.Bottom + CanvasLayout.Gap <= top || bottom + CanvasLayout.Gap <= r.Top) continue;
            if (r.Left >= Original.Right) right = Math.Min(right, r.Left - CanvasLayout.Gap);
            else if (r.Right <= Original.Left) left = Math.Max(left, r.Right + CanvasLayout.Gap);
            else if (r.Top >= Original.Bottom) bottom = Math.Min(bottom, r.Top - CanvasLayout.Gap);
            else if (r.Bottom <= Original.Top) top = Math.Max(top, r.Bottom + CanvasLayout.Gap);
        }
        if (right - left < minimumWidth - .01 || bottom - top < minimumHeight(right - left) - .01) return null;
        var limited = new Rect(left, top, right - left, bottom - top);
        return CanvasLayout.Clear(limited, others.Values) ? Result(limited) : null;
    }

    Dictionary<string, Rect> Result(Rect rect) => new(others) { [key] = rect };

    Dictionary<string, Rect>? Displace(Rect candidate)
    {
        var output = new Dictionary<string, Rect> { [key] = candidate };
        var displaced = new List<KeyValuePair<string, Rect>>();
        foreach (var pair in others)
        {
            if (CanvasLayout.Clear(pair.Value, output.Values)) output.Add(pair.Key, pair.Value);
            else displaced.Add(pair);
        }
        foreach (var (id, old) in displaced.OrderByDescending(p => p.Value.Width * p.Value.Height))
        {
            var next = CanvasLayout.Nearest(old, output.Values, extent.Width, extent.Height);
            if (next is null) return null;
            output.Add(id, next.Value);
        }
        return output;
    }
}
