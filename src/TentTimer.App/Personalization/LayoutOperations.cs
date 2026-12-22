using System.Collections.Immutable;

namespace TentTimer.App.Personalization;

/// <summary>Layout edits only change immutable metadata, never the underlying controls or their data.</summary>
public static class LayoutOperations
{
    // Normalize gives each visible group the ID of its first child.
    static string Block(ModuleSlot item) => item.Group ?? item.Id;

    static ModuleSlot? Find(ImmutableArray<ModuleSlot> slots, string id, bool hidden = false) =>
        slots.FirstOrDefault(slot => slot.Id == id && slot.Hidden == hidden);

    public static bool CanMove(ImmutableArray<ModuleSlot> slots, string id, LayoutPage page)
    {
        if (!LayoutRegistry.CanPlace(id, page)) return false;
        var item = slots.FirstOrDefault(s => s.Id == id);
        return item is not null && (item.Group is null || slots.Where(s => s.Group == item.Group)
            .All(s => LayoutRegistry.CanPlace(s.Id, page)));
    }

    /// <summary>Move a whole block before the target block. A null target means the end of the page.</summary>
    public static ImmutableArray<ModuleSlot> Move(
        ImmutableArray<ModuleSlot> slots, string id, LayoutPage page, string? beforeId = null) =>
        Place(slots, id, page, beforeId, restore: false);

    public static ImmutableArray<ModuleSlot> Restore(
        ImmutableArray<ModuleSlot> slots, string id, LayoutPage page, string? beforeId = null) =>
        Place(slots, id, page, beforeId, restore: true);

    static ImmutableArray<ModuleSlot> Place(
        ImmutableArray<ModuleSlot> slots, string id, LayoutPage page, string? beforeId, bool restore)
    {
        slots = LayoutRegistry.Normalize(slots);
        if (Find(slots, id, restore) is not { } item || !CanMove(slots, id, page)) return slots;
        var target = beforeId is null ? null : Find(slots, beforeId);
        if (beforeId is not null && (target is null || target.Page != page || Block(item) == Block(target)))
            return slots;

        var remaining = slots.Where(s => Block(s) != Block(item)).ToList();
        var index = target is null ? remaining.Count : remaining.FindIndex(s => Block(s) == Block(target));
        remaining.InsertRange(index, slots.Where(s => Block(s) == Block(item))
            .Select(s => s with { Page = page, Hidden = false, Frame = s.Page == page ? s.Frame : null }));
        var result = LayoutRegistry.Normalize(remaining);
        // Dropping in place must not move an intervening hidden item or create an undo step.
        return result.Where(s => !s.Hidden).SequenceEqual(slots.Where(s => !s.Hidden)) ? slots : result;
    }

    /// <summary>Join two blocks at the target, preserving their reading order on the same page.</summary>
    public static ImmutableArray<ModuleSlot> Combine(
        ImmutableArray<ModuleSlot> slots, string id, string targetId)
    {
        slots = LayoutRegistry.Normalize(slots);
        if (Find(slots, id) is not { } source || Find(slots, targetId) is not { } target ||
            Block(source) == Block(target) || !CanMove(slots, id, target.Page)) return slots;

        var sourceFirst = source.Page == target.Page && slots.IndexOf(source) < slots.IndexOf(target);
        var next = slots.Where(s => Block(s) != Block(source)).ToList();
        var insert = sourceFirst
            ? next.FindIndex(s => Block(s) == Block(target))
            : next.FindLastIndex(s => Block(s) == Block(target)) + 1;
        next.InsertRange(insert, slots.Where(s => Block(s) == Block(source)));
        return LayoutRegistry.Normalize(next.Select(s =>
            Block(s) == Block(target) || Block(s) == Block(source)
                ? s with { Page = target.Page, Group = target.Id, Span = target.Span, Frame = target.Frame }
                : s));
    }

    /// <summary>Detach one child. Middle children follow the remaining contiguous group.</summary>
    public static ImmutableArray<ModuleSlot> Split(ImmutableArray<ModuleSlot> slots, string id)
    {
        slots = LayoutRegistry.Normalize(slots);
        if (Find(slots, id) is not { Group: not null } item) return slots;
        var next = slots.ToList();
        var index = next.IndexOf(item);
        var last = next.FindLastIndex(s => s.Group == item.Group);
        next.RemoveAt(index);
        next.Insert(item.Group == item.Id ? index : last, item with { Group = null });
        return LayoutRegistry.Normalize(next);
    }

    public static ImmutableArray<ModuleSlot> Hide(ImmutableArray<ModuleSlot> slots, string id)
    {
        slots = LayoutRegistry.Normalize(slots);
        if (Find(slots, id) is not { } item) return slots;
        return LayoutRegistry.Normalize(slots.Replace(item, item with { Group = null, Hidden = true }));
    }

    /// <summary>Every child shares the block width but has an independent height preference.</summary>
    public static ImmutableArray<ModuleSlot> Resize(
        ImmutableArray<ModuleSlot> slots, string id, int span, int size)
    {
        slots = LayoutRegistry.Normalize(slots);
        if (Find(slots, id) is not { } item) return slots;
        var result = LayoutRegistry.Normalize(slots.Select(s => Block(s) == Block(item)
            ? s with { Span = span, Size = s.Id == id ? size : s.Size }
            : s));
        return result.SequenceEqual(slots) ? slots : result;
    }

    /// <summary>Keyboard reordering counts adjacent visible blocks rather than individual children.</summary>
    public static ImmutableArray<ModuleSlot> Shift(ImmutableArray<ModuleSlot> slots, string id, int delta)
    {
        slots = LayoutRegistry.Normalize(slots);
        if (delta == 0 || Find(slots, id) is not { } item) return slots;
        var blocks = slots.Where(s => !s.Hidden && s.Page == item.Page).DistinctBy(Block).ToList();
        var from = blocks.FindIndex(s => Block(s) == Block(item));
        var to = (int)Math.Clamp((long)from + delta, 0, blocks.Count - 1);
        if (from == to) return slots;
        var before = to > from ? to + 1 : to;
        return Move(slots, id, item.Page, before < blocks.Count ? blocks[before].Id : null);
    }
}
