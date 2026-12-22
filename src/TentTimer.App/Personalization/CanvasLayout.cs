using System.Collections.Immutable;
using Avalonia;

namespace TentTimer.App.Personalization;

/// <summary>Coordinates in logical units at the width where the user positioned a block.</summary>
public sealed record CanvasBox(double X, double Y, double Width, double Height, double ReferenceWidth)
{
    // Remove floating point noise from repeated DPI conversions without losing subpixel edges.
    public static CanvasBox From(Rect rect, double width) =>
        new(Math.Round(rect.X, 6), Math.Round(rect.Y, 6), Math.Round(rect.Width, 6), Math.Round(rect.Height, 6), width);

    public CanvasBox? Sanitize()
    {
        if (!double.IsFinite(X) || !double.IsFinite(Y) || !double.IsFinite(Width) ||
            !double.IsFinite(Height) || !double.IsFinite(ReferenceWidth) ||
            ReferenceWidth is < 1 or > 32768 || Width <= 0 || Height <= 0)
            return null;
        var w = Math.Min(Width, ReferenceWidth);
        var h = Math.Min(Height, CanvasLayout.MaxHeight);
        return new CanvasBox(Math.Clamp(X, 0, ReferenceWidth - w), Math.Clamp(Y, 0, CanvasLayout.MaxHeight - h),
            w, h, ReferenceWidth);
    }
}

[Flags]
internal enum CanvasEdge { None = 0, Left = 1, Top = 2, Right = 4, Bottom = 8 }

/// <summary>Geometry shared by the editor, preview, regular pages, sidebar and schedule sheet.
/// All edits are resolved against the pre-gesture rectangles, never against the last pointer sample.</summary>
internal static class CanvasLayout
{
    public const double GridStep = 8;
    public const double Gap = 6;
    public const double MaxHeight = 16384;
    const double Tolerance = .001;

    public static string Block(ModuleSlot slot) => slot.Group ?? slot.Id;

    public static bool IsFree(IEnumerable<ModuleSlot> slots, LayoutPage page) =>
        slots.Any(s => s.Page == page && s.Frame is not null);

    public static double MinimumWidth(ModuleSlot slot) => LayoutRegistry.Get(slot.Id).Kind switch
    {
        "schedules" => 296,
        "filter" => 216,
        "theme" or "language" or "warning" or "idle" => 198,
        "clock" or "updates" or "version" or "advanced" => 184,
        "edit.action" or "edit.time" or "edit.when" => 274,
        "edit.quick" => 210,
        "edit.name" => 140,
        _ when slot.Page == LayoutPage.Navigation => 128,
        _ when LayoutRegistry.Get(slot.Id).Kind.StartsWith("quick.", StringComparison.Ordinal) => 128,
        _ => 158,
    };

    // Resolve a saved width in the current viewport, including when dragging a hidden
    // tile out of the library. A span is only an initial size for a new, unplaced card.
    internal static double ResolveWidth(ModuleSlot slot, double width, double minimum)
    {
        var frame = slot.Frame?.Sanitize();
        var portion = frame is null ? slot.Span / 3d : (frame.Width + Gap) / (frame.ReferenceWidth + Gap);
        return Math.Clamp((width + Gap) * portion - Gap, Math.Min(width, minimum), width);
    }

    // Scale both horizontal edges from the same reference, preserving the space between
    // adjacent cards. Vertical units stay readable and grow only to contain wrapped text.
    public static IReadOnlyDictionary<string, Rect> Arrange(double width, IReadOnlyList<ModuleSlot> slots,
        Func<ModuleSlot, double, double> measureHeight, double viewportHeight = double.PositiveInfinity)
    {
        width = Math.Max(1, width);
        if (viewportHeight <= 0 || !double.IsFinite(viewportHeight)) viewportHeight = double.PositiveInfinity;
        var desired = new List<(string Id, Rect Bounds)>();
        var unplaced = new List<(string Id, Rect Bounds)>();
        foreach (var group in slots.Where(s => !s.Hidden).GroupBy(Block))
        {
            var first = group.First();
            var frame = first.Frame?.Sanitize();
            var minWidth = Math.Min(width, group.Max(MinimumWidth));
            var scale = frame is null ? 1 : (width + Gap) / (frame.ReferenceWidth + Gap);
            var w = ResolveWidth(first, width, minWidth);
            var h = Math.Max(Math.Min(frame?.Height ?? 0, viewportHeight), Math.Max(1, measureHeight(first, w)));
            var x = Math.Clamp((frame?.X ?? 0) * scale, 0, width - w);
            var rect = new Rect(x, frame?.Y ?? 0, w, h);
            if (frame is null) unplaced.Add((group.Key, rect));
            else desired.Add((group.Key, rect));
        }

        // Keep a small layout inside a resized window. A long page can still scroll when
        // minimum content sizes make a complete fit impossible. Saved frames never change.
        if (double.IsFinite(viewportHeight) && desired.Any(x => x.Bounds.Bottom > viewportHeight) &&
            desired.Sum(x => x.Bounds.Width * x.Bounds.Height) <= width * viewportHeight &&
            TryPlace(viewportHeight) is { } fitted) return fitted;
        var result = TryPlace(double.PositiveInfinity)!;
        if (result.Count != 0 && result.Values.Min(r => r.Y) >= viewportHeight)
        {
            var offset = new Vector(0, -result.Values.Min(r => r.Y));
            return result.ToDictionary(pair => pair.Key, pair => pair.Value.Translate(offset));
        }
        return result;

        Dictionary<string, Rect>? TryPlace(double height)
        {
            // Keep valid saved slots in place before looking for space for a displaced or new card.
            var placed = new Dictionary<string, Rect>();
            var displaced = new List<(string Id, Rect Bounds)>();
            foreach (var item in desired)
            {
                if (item.Bounds.Bottom <= height && Clear(item.Bounds, placed.Values)) placed.Add(item.Id, item.Bounds);
                else displaced.Add(item);
            }
            foreach (var (id, rect) in displaced.Concat(unplaced))
            {
                var free = Nearest(rect, placed.Values, width, height);
                if (free is null) return null;
                placed[id] = free.Value;
            }
            return placed;
        }
    }

    internal static bool Clear(Rect rect, ICollection<Rect> others)
    {
        foreach (var r in others)
            if (r.Right + Gap > rect.Left + Tolerance && rect.Right + Gap > r.Left + Tolerance &&
                r.Bottom + Gap > rect.Top + Tolerance && rect.Bottom + Gap > r.Top + Tolerance)
                return false;
        return true;
    }

    // The closest legal axis-aligned placement lies on the requested axis, a canvas
    // edge, or an edge of an occupied block. Search those coordinates, not a column grid.
    internal static Rect? Nearest(Rect desired, ICollection<Rect> others, double width, double height)
    {
        var maxX = width - desired.Width;
        var maxY = height - desired.Height;
        if (maxX < -Tolerance || maxY < -Tolerance) return null;
        maxX = Math.Max(0, maxX);
        maxY = Math.Max(0, maxY);
        var origin = new Rect(Math.Clamp(desired.X, 0, maxX), Math.Clamp(desired.Y, 0, maxY), desired.Width, desired.Height);
        if (Clear(origin, others)) return origin;
        var xs = new List<double> { origin.X, 0, maxX };
        var ys = new List<double> { origin.Y, 0 };
        if (double.IsFinite(maxY)) ys.Add(maxY);
        foreach (var r in others)
        {
            xs.Add(r.Right + Gap);
            xs.Add(r.Left - desired.Width - Gap);
            ys.Add(r.Bottom + Gap);
            ys.Add(r.Top - desired.Height - Gap);
        }
        Rect? best = null;
        double distance = double.PositiveInfinity;
        foreach (var y in ys)
        foreach (var x in xs)
        {
            if (x < 0 || x > maxX || y < 0 || y > maxY) continue;
            var dx = x - origin.X;
            var dy = y - origin.Y;
            var score = dx * dx + dy * dy;
            if (score >= distance) continue;
            var rect = new Rect(x, y, desired.Width, desired.Height);
            if (!Clear(rect, others)) continue;
            distance = score;
            best = rect;
        }
        return best;
    }

    public static ImmutableArray<ModuleSlot> Store(ImmutableArray<ModuleSlot> slots, LayoutPage page,
        IReadOnlyDictionary<string, Rect> boxes, double width) =>
        [.. slots.Select(s => s.Page == page && !s.Hidden && boxes.TryGetValue(Block(s), out var rect)
            ? s with { Frame = CanvasBox.From(rect, width) } : s)];

    public static ImmutableArray<ModuleSlot> ClearPage(ImmutableArray<ModuleSlot> slots, LayoutPage page) =>
        [.. slots.Select(s => s.Page == page ? s with { Frame = null } : s)];
}
