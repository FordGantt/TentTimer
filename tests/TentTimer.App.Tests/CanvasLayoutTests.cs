using System.Text.Json;
using Avalonia;
using TentTimer.App.Personalization;

namespace TentTimer.App.Tests;

public sealed class CanvasLayoutTests
{
    [Fact]
    public void Legacy_documents_remain_automatic_and_faulty_frames_are_sanitized_in_isolation()
    {
        const string old = """
            {"BaseTheme":0,"Wallpaper":{},"Modules":[{"Id":"quick.wake","Page":0,"Span":2,"Size":1}]}
            """;
        var read = JsonSerializer.Deserialize<ThemeProfile>(old)!.Normalize();
        Assert.True(read.SnapToGrid);
        Assert.False(CanvasLayout.IsFree(read.Modules, LayoutPage.Home));
        var oldSlot = read.Modules.Single(s => s.Id == "quick.wake");
        Assert.Equal(2, oldSlot.Span);
        Assert.Equal(1, oldSlot.Size);
        var changed = read with
        {
            SnapToGrid = false,
            Modules = [.. read.Modules.Select(s => s.Id switch
            {
                "quick.wake" => s with { Frame = new CanvasBox(double.NaN, 0, 5, 5, 600) },
                "quick.sleep" => s with { Frame = new CanvasBox(2000, 18000, 750, 96, 600) },
                "quick.restart" => s with { Frame = new CanvasBox(0, 0, 100, 60, -1) },
                "clock" => s with { Frame = new CanvasBox(1, 2, 400, 124, 600) },
                _ => s
            })]
        };
        var clean = changed.Normalize();
        Assert.False(clean.SnapToGrid);
        Assert.True(CanvasLayout.IsFree(clean.Modules, LayoutPage.Home));
        Assert.False(CanvasLayout.IsFree(clean.Modules, LayoutPage.About));
        Assert.Null(clean.Modules.Single(s => s.Id == "quick.wake").Frame);
        Assert.Null(clean.Modules.Single(s => s.Id == "quick.restart").Frame);
        Assert.Equal(new CanvasBox(0, CanvasLayout.MaxHeight - 96, 600, 96, 600),
            clean.Modules.Single(s => s.Id == "quick.sleep").Frame);
        Assert.True(clean.Matches(JsonSerializer.Deserialize<ThemeProfile>(JsonSerializer.Serialize(clean))!.Normalize()));
        var moved = LayoutOperations.Move(clean.Modules, "clock", LayoutPage.Settings);
        Assert.Null(moved.Single(s => s.Id == "clock").Frame);
        Assert.True(CanvasLayout.IsFree(moved, LayoutPage.Home));
        Assert.False(CanvasLayout.IsFree(moved, LayoutPage.Settings));
    }

    [Fact]
    public void Four_cards_can_share_a_row_and_return_to_their_positions_after_narrowing()
    {
        var slots = LayoutRegistry.Default.Where(s => s.Id.StartsWith("quick.", StringComparison.Ordinal))
            .Select((s, i) => s with { Frame = new CanvasBox(i * 210 + 7, 17, 190, 78, 840) }).ToArray();
        Assert.Equal(4, slots.Length);
        IReadOnlyDictionary<string, Rect> Layout(double width) => CanvasLayout.Arrange(width, slots, (_, _) => 62);
        var normal = Layout(840);
        Assert.All(normal.Values, r => Assert.Equal(17, r.Top));
        Assert.Equal(4, normal.Values.Select(r => r.X).Distinct().Count());
        foreach (var width in new[] { 1260, 840, 741, 523, 420, 300, 200, 126 })
        {
            var boxes = Layout(width);
            Assert.Equal(slots.Length, boxes.Count);
            Check(boxes, new Size(width, 1000));
        }
        Assert.Equal(normal, Layout(840));
    }

    [Fact]
    public void Displaced_cards_can_slide_aside_and_packed_cards_have_hard_stops()
    {
        var first = new Rect(0, 0, 140, 90);
        var last = new Rect(146, 0, 140, 90);
        var cells = new Dictionary<string, Rect> { ["one"] = first, ["two"] = last };
        CanvasGesture Gesture(CanvasEdge edge, int h = 90) =>
            new("one", first, cells, new Size(286, h), 130, _ => 64, edge, false);
        var swap = Gesture(CanvasEdge.None).Resolve(new Vector(146, 0))!;
        Assert.Equal(first, swap["two"]);
        Assert.Equal(last, swap["one"]);
        var blocked = Gesture(CanvasEdge.Right).Resolve(new Vector(86, 0))!;
        Assert.Equal(first, blocked["one"]);
        Assert.Equal(last, blocked["two"]);
        var expanded = Gesture(CanvasEdge.Right, 186).Resolve(new Vector(86, 0))!;
        Assert.Equal(226, expanded["one"].Width);
        Assert.Equal(96, expanded["two"].Top);
        var add = new CanvasGesture("new", first, cells, new Size(286, 90), 116, _ => 54, CanvasEdge.None, false);
        Assert.Null(add.Resolve(default));
        var end = new Vector(-700, 40);
        var timeline = Gesture(CanvasEdge.None, 186);
        var early = timeline.Resolve(end);
        timeline.Resolve(new Vector(95, 23));
        Assert.Equal(early, timeline.Resolve(end));
    }

    [Fact]
    public void Repeated_moves_and_resizes_keep_all_modules_in_bounds_without_intersections()
    {
        var rand = new Random(1573);
        var actions = new[] { CanvasEdge.None, CanvasEdge.Left, CanvasEdge.Top, CanvasEdge.Bottom, CanvasEdge.Right,
            CanvasEdge.Left | CanvasEdge.Top, CanvasEdge.Left | CanvasEdge.Bottom,
            CanvasEdge.Right | CanvasEdge.Top, CanvasEdge.Right | CanvasEdge.Bottom };
        foreach (var scale in new[] { 1, 1.25, 1.5, 1.75, 2 })
        {
            var area = new Size(900 / scale, 1250 / scale);
            IReadOnlyDictionary<string, Rect> boxes = Enumerable.Range(0, 6)
                .ToDictionary(n => n.ToString(), n => new Rect(n % 3 * 148, n / 3 * 110, 142, 104));
            for (int n = 0; n < 350; n++)
            {
                var key = rand.Next(6).ToString();
                var change = new CanvasGesture(key, boxes[key], boxes, area, 110, w => w < 154 ? 84 : 65,
                    actions[n % actions.Length], n % 2 == 0);
                var delta = new Vector(rand.Next(-970, 970) / scale, rand.Next(-1200, 1200) / scale);
                var result = change.Resolve(delta);
                if (result is null) continue;
                Assert.Equal(6, result.Count);
                Check(result, area);
                Assert.True(result[key].Width >= 110);
                Assert.True(result[key].Height >= (result[key].Width < 154 ? 84 : 65));
                boxes = result;
            }
        }
    }

    static void Check(IReadOnlyDictionary<string, Rect> boxes, Size extent)
    {
        foreach (var (id, rect) in boxes)
        {
            Assert.True(rect.X >= 0 && rect.Y >= 0 && rect.Width > 0 && rect.Height > 0);
            Assert.True(rect.Right <= extent.Width + .001 && rect.Bottom <= extent.Height + .001);
            foreach (var (other, b) in boxes)
            {
                if (other == id) continue;
                Assert.True(rect.Right + 5.99 <= b.X || b.Right + 5.99 <= rect.X ||
                    rect.Bottom + 5.99 <= b.Y || b.Bottom + 5.99 <= rect.Y,
                    $"Insufficient spacing between {id} {rect} and {other} {b}.");
            }
        }
    }
}
