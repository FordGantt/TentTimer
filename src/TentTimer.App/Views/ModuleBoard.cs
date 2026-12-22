using System.Collections.Immutable;
using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Layout;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;

namespace TentTimer.App.Views;

/// <summary>
/// The live page, used unchanged while positioning modules. All coordinates are logical Avalonia units.
/// Automatic pages flow in tracks. Free pages share the persisted canvas geometry.
/// </summary>
internal sealed partial class ModuleBoard : Panel
{
    internal const double Gap = 12;
    const int TrackMinimum = 216;
    readonly Dictionary<string, ModuleTile> tiles = [];
    readonly List<(Border Box, ModuleSlot Slot)> blocks = [];
    readonly Dictionary<string, (Control Body, int Size)> content = [];
    LayoutPage page;
    bool previewing;
    MainViewModel? presenter;
    ModuleSlot[] visibleSlots = [];

    internal Border? Block(ModuleSlot slot) =>
        blocks.FirstOrDefault(b => b.Slot.Id == CanvasLayout.Block(slot)).Box;

    public IEnumerable<ModuleTile> Tiles => tiles.Values;
    public IEnumerable<(ModuleSlot Slot, Rect Bounds)> Placements => blocks.Select(b => (b.Slot, b.Box.Bounds));
    public ModuleTile? Find(string? id) => id is null ? null : tiles.GetValueOrDefault(id);

    public void Present(ImmutableArray<ModuleSlot> slots, LayoutPage target, MainViewModel vm, bool preview = false)
    {
        bool useFree = CanvasLayout.IsFree(slots, target);
        var visible = slots.Where(m => m.Page == target && !m.Hidden).ToArray();
        if (Free != useFree || page != target || previewing != preview || presenter != vm) content.Clear();
        else if (visibleSlots.SequenceEqual(visible))
        {
            // Opening, folding or closing the overlay does not need a fresh set of
            // templates. Keep scroll positions and the current state of nested controls.
            if (projected is not null) Project(null);
            return;
        }
        visibleSlots = visible;
        presenter = vm;
        previewing = preview;
        Free = useFree;
        page = target;
        projected = null;
        // A card can be reparented when crossing a group boundary. Avoid recreating its input controls on every pointer move.
        var factory = new ModuleFactory(vm, preview ? page : null);
        foreach (var tile in tiles.Values) tile.ReleaseBody();
        tiles.Clear();
        blocks.Clear();
        Children.Clear();
        foreach (var old in content.Keys.Except(visible.Select(m => m.Id)).ToArray())
            content.Remove(old);
        foreach (var group in visible.GroupBy(s => s.Group ?? s.Id))
        {
            var first = group.First();
            var joined = first.Group is not null;
            Panel stack = Free && !joined ? new Grid() : new StackPanel { Spacing = 4 };
            var box = new Border { Classes = { "module" }, Child = stack };
            box.Classes.Set("joined", joined);
            blocks.Add((box, first));
            Children.Add(box);
            foreach (var slot in group)
            {
                var variable = LayoutRegistry.Get(slot.Id).Kind is "clock" or "schedules";
                if (!content.TryGetValue(slot.Id, out var cached) || variable && cached.Size != slot.Size)
                    content[slot.Id] = cached = (factory.Create(slot), slot.Size);
                var tile = new ModuleTile(slot, cached.Body, Free);
                tiles[slot.Id] = tile;
                stack.Children.Add(tile);
            }
        }
        InvalidateMeasure();
        InvalidateVisual();
    }

    internal static int Columns(double width) =>
        Math.Clamp((int)((width + Gap) / (TrackMinimum + Gap)), 1, 3);

    protected override Size MeasureOverride(Size availableSize)
    {
        var width = double.IsFinite(availableSize.Width) ? availableSize.Width : 760;
        return new Size(width, Free ? MeasureFree(width) : Position(width, measure: true));
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        if (Free) ArrangeFree(finalSize.Width);
        else Position(finalSize.Width, measure: false);
        return finalSize;
    }

    double Position(double width, bool measure)
    {
        var count = Columns(width);
        double step = (width + Gap) / count;
        int column = 0;
        double top = 0, rowHeight = 0;
        foreach (var (card, slot) in blocks)
        {
            int span = Math.Min(slot.Span, count);
            if (column + span > count)
            {
                top += rowHeight + Gap;
                column = 0;
                rowHeight = 0;
            }
            var cardWidth = Math.Max(0, step * span - Gap);
            if (measure) card.Measure(new Size(cardWidth, double.PositiveInfinity));
            else card.Arrange(new Rect(step * column, top, cardWidth, card.DesiredSize.Height));
            rowHeight = Math.Max(rowHeight, card.DesiredSize.Height);
            column += span;
        }
        return top + rowHeight;
    }
}

internal sealed class ModuleTile : Border
{
    protected override Type StyleKeyOverride => typeof(Border);
    readonly Border frame;
    public ModuleSlot Slot { get; }

    public double VerticalPadding => frame.Padding.Top + frame.Padding.Bottom;

    public ModuleTile(ModuleSlot slot, Control body, bool free)
    {
        Slot = slot;
        var definition = LayoutRegistry.Get(slot.Id);
        AutomationProperties.SetAutomationId(this, "module." + slot.Id);
        Classes.Add("moduleChild");
        Classes.Set("joined", slot.Group is not null);
        if (free && definition.Kind.StartsWith("quick.", StringComparison.Ordinal))
            body.VerticalAlignment = VerticalAlignment.Stretch;

        if (definition.Kind == "clock" && body is SchedulePage clock)
            clock.FlexibleClock = free && slot.Group is null;
        if (free && definition.Kind == "schedules")
            body.MaxHeight = slot.Group is null ? double.PositiveInfinity : SchedulePage.ListLimit(slot.Size);

        var tight = definition.Kind is "clock" or "version" || definition.Kind.StartsWith("quick.", StringComparison.Ordinal);
        var pad = tight ? 0 : slot.Size == 1 ? 10 : 16;
        var vertical = slot.Size switch { 1 => tight ? 0 : 4, 3 => tight ? 16 : 26, _ => tight ? 2 : 12 };
        frame = new Border();
        frame.Child = body;
        frame.Padding = new Thickness(pad, vertical, pad, vertical);
        frame.ClipToBounds = true;
        Child = frame;
    }

    public void ReleaseBody() => frame.Child = null;
}
