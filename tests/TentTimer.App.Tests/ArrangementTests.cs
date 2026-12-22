using System.Collections.Immutable;
using System.Text.Json;
using TentTimer.App.Personalization;
using static TentTimer.App.Personalization.LayoutOperations;
using static TentTimer.App.Personalization.LayoutPage;
using static TentTimer.App.Personalization.LayoutRegistry;

namespace TentTimer.App.Tests;

public class ArrangementTests
{
    static ModuleSlot Item(ImmutableArray<ModuleSlot> slots, string id) => slots.Single(s => s.Id == id);

    static string[] Visible(ImmutableArray<ModuleSlot> slots, LayoutPage page) =>
        [.. slots.Where(s => s.Page == page && !s.Hidden).Select(s => s.Id)];

    [Fact]
    public void Registry_is_complete_and_normalization_is_repeatable()
    {
        Assert.Equal(All.Count, Default.Length);
        Assert.Equal(Default, Normalize(null));
        Assert.Equal(Default, Normalize(default(ImmutableArray<ModuleSlot>)));
        Assert.Equal(Default, Normalize(Default));
        Assert.All(Default, s =>
        {
            var definition = Get(s.Id);
            Assert.True(CanPlace(s.Id, s.Page));
            Assert.Equal(definition.Page, s.Page);
            Assert.InRange(s.Span, definition.MinSpan, 3);
            Assert.False(s.Hidden);
            Assert.Null(s.Group);
            Assert.False(string.IsNullOrEmpty(definition.LabelKey));
            Assert.StartsWith("Icon.", definition.IconKey);
        });
    }

    [Fact]
    public void Group_transfer_checks_every_member_and_preserves_page_specific_commands()
    {
        var group = Combine(Move(Default, "language", History, "history.clear"), "language", "history.clear");
        Assert.True(CanPlace("language", Home));
        Assert.False(CanPlace("history.clear", Home));
        Assert.False(CanMove(group, "language", Home));
        Assert.Equal(group, Move(group, "language", Home));
        Assert.Equal(group, Combine(group, "language", "clock"));
        var split = Split(group, "language");
        Assert.True(CanMove(split, "language", Home));
        Assert.Equal(Home, Item(Move(split, "language", Home), "language").Page);
        Assert.Equal(History, Item(split, "history.clear").Page);
    }

    [Fact]
    public void Recover_missing_unknown_duplicate_and_incompatible_entries()
    {
        var recovered = Normalize([
            null!, new(null!, Home), new("obsolete", Settings), new("language", About, -8, 9),
            new("language", Home), new("schedules", Home, 1), new("nav.all", About, 1),
            new("edit.name", Navigation, 1), new("warning", (LayoutPage)999, 5, 0),
            new("clock", Home, Group: "bad", Hidden: true),
        ]);
        Assert.Equal(Default.Select(s => s.Id).Order(), recovered.Select(s => s.Id).Order());
        Assert.Equal(new ModuleSlot("language", About, 1, 3), Item(recovered, "language"));
        Assert.Equal(new ModuleSlot("warning", Settings, 3, 1), Item(recovered, "warning"));
        Assert.Equal(2, Item(recovered, "schedules").Span);
        Assert.Equal(new ModuleSlot("nav.all", Navigation), Item(recovered, "nav.all"));
        Assert.Equal(new ModuleSlot("edit.name", Editor), Item(recovered, "edit.name"));
        Assert.Equal(new ModuleSlot("clock", Home, Hidden: true), Item(recovered, "clock"));
        Assert.Equal(recovered, Normalize(recovered));
        Assert.False(CanPlace("missing", Home));
        Assert.False(CanPlace("clock", (LayoutPage)(-1)));
    }

    [Fact]
    public void Split_damaged_groups_at_page_and_visible_module_boundaries()
    {
        var result = Normalize([
            new("clock", Home, 1, Group: "same"), new("schedules", Home, Group: "same"),
            new("filter", Home, Group: "  "),
            new("quick.sleep", Home, Group: "same"), new("quick.restart", Home, Group: "same"),
            new("language", Settings, Group: "same"),
        ]);
        Assert.Equal(2, Item(result, "clock").Span);
        Assert.Equal("clock", Item(result, "schedules").Group);
        Assert.Null(Item(result, "filter").Group);
        Assert.Equal("quick.sleep", Item(result, "quick.restart").Group);
        Assert.Null(Item(result, "language").Group);
        Assert.Equal(result, Normalize(result));
    }

    [Fact]
    public void Whole_groups_move_across_boards_and_drop_before_the_first_child()
    {
        var a = Combine(Default, "quick.wake", "quick.sleep");
        var b = Combine(a, "simulation", "warning");
        var moved = Move(b, "quick.sleep", Settings, "warning");
        Assert.Equal(["language", "theme", "quick.wake", "quick.sleep", "simulation", "warning"],
            Visible(moved, Settings).Take(6));
        Assert.DoesNotContain("quick.sleep", Visible(moved, Home));
        Assert.Equal(Home, Item(a, "quick.sleep").Page);
        Assert.Equal(moved, Move(moved, "quick.wake", Settings, "quick.sleep"));
        Assert.Equal(moved, Combine(moved, "quick.wake", "quick.sleep"));
        Assert.Equal(moved, Move(moved, "quick.wake", Settings, "simulation"));
        Assert.Equal(moved, Move(moved, "quick.wake", Settings, "feedback"));
        Assert.Equal(moved, Move(moved, "missing", Settings));
        Assert.Equal(moved, Move(moved, "quick.wake", Navigation));
        Assert.Equal(moved, Combine(moved, "nav.all", "clock"));
        Assert.Equal(moved, Move(moved, "edit.quick", Home));
    }

    [Fact]
    public void Merging_groups_keeps_reading_order_and_honors_every_childs_minimum_width()
    {
        var source = Combine(Default, "clock", "schedules");
        var target = Combine(source, "language", "idle");
        var grouped = Combine(target, "schedules", "idle");
        var children = grouped.Where(s => s.Group == "language").ToArray();
        Assert.Equal(["language", "idle", "clock", "schedules"], children.Select(s => s.Id));
        Assert.All(children, s =>
        {
            Assert.Equal(Settings, s.Page);
            Assert.Equal(2, s.Span);
        });

        var resized = Resize(grouped, "clock", 1, int.MaxValue);
        Assert.All(resized.Where(s => s.Group == "language"), s =>
        {
            Assert.Equal(2, s.Span);
            Assert.Equal(s.Id == "clock" ? 3 : 2, s.Size);
        });
        Assert.Equal(resized, Resize(resized, "clock", 1, 3));
        var detached = Split(resized, "idle");
        Assert.Equal(["language", "clock", "schedules", "idle"],
            Visible(detached, Settings).SkipWhile(id => id != "language").Take(4));
        Assert.Null(Item(detached, "idle").Group);
        Assert.Equal("language", Item(detached, "clock").Group);
        detached = Split(detached, "language");
        Assert.Equal("clock", Item(detached, "schedules").Group);
        Assert.Null(Item(Split(detached, "schedules"), "clock").Group);
    }

    [Fact]
    public void New_about_rows_keep_legacy_pages_native_and_preserve_custom_groups()
    {
        Assert.Equal(Default, LayoutRegistry.Normalize(Default.Where(s => s.Id != "about.project")));
        Assert.Equal(Default, LayoutRegistry.Normalize(Default.Where(s => s.Id is not ("about.project" or "about.guide"))));
        var custom = Hide(Default, "website");
        var upgraded = LayoutRegistry.Normalize(custom.Where(s => s.Id != "about.project"));
        Assert.Equal(custom.Where(s => s.Id != "about.project"), upgraded.Where(s => s.Id != "about.project"));
        Assert.Single(upgraded, s => s.Id == "about.project");
        var old = Default.Where(s => s.Id != "about.guide");
        Assert.Equal(Default, LayoutRegistry.Normalize(old));
        var grouped = Combine(Default, "website", "feedback");
        var migrated = LayoutRegistry.Normalize(grouped.Where(s => s.Id != "about.guide"));
        Assert.Equal(grouped.Where(s => s.Id != "about.guide"), migrated.Where(s => s.Id != "about.guide"));
        Assert.Equal("about.guide", Visible(migrated, About).Last());
    }

    [Fact]
    public void Hiding_one_child_does_not_drop_the_parent_group_or_data()
    {
        var grouped = Combine(Combine(Default, "quick.wake", "quick.sleep"), "quick.restart", "quick.wake");
        var hidden = Hide(grouped, "quick.sleep");
        Assert.Equal(grouped.Select(s => s.Id), hidden.Select(s => s.Id));
        Assert.Equal(Item(grouped, "quick.sleep") with { Group = null, Hidden = true }, Item(hidden, "quick.sleep"));
        Assert.Equal("quick.wake", Item(hidden, "quick.restart").Group);
        Assert.Equal(hidden, Hide(hidden, "quick.sleep"));
        Assert.Equal(hidden, Move(hidden, "quick.sleep", Home));
        Assert.Equal(hidden, Move(hidden, "filter", Home, "quick.sleep"));
        Assert.Equal(hidden, Restore(hidden, "quick.sleep", Editor));
        var restored = Restore(hidden, "quick.sleep", About, "feedback");
        Assert.Equal(["version", "about.guide", "about.updates", "about.project", "website", "quick.sleep", "feedback", "data"], Visible(restored, About));
        Assert.False(Item(restored, "quick.sleep").Hidden);
        Assert.Equal(restored, Restore(restored, "quick.sleep", Home));
        Assert.Equal(Default, Restore(Hide(Default, "quick.wake"), "quick.wake", Home, "quick.sleep"));
    }

    [Fact]
    public void Keyboard_moves_count_only_visible_blocks_and_stop_at_edges()
    {
        var layout = Hide(Combine(Default, "quick.wake", "quick.sleep"), "quick.restart");
        var moved = Shift(layout, "quick.sleep", 1);
        Assert.Equal(["clock", "quick.shutdown", "quick.wake", "quick.sleep", "filter", "schedules"], Visible(moved, Home));
        var first = Shift(moved, "quick.wake", int.MinValue);
        Assert.Equal(["quick.wake", "quick.sleep"], Visible(first, Home).Take(2));
        Assert.Equal(first, Shift(first, "quick.sleep", -1));
        var last = Shift(first, "quick.wake", int.MaxValue);
        Assert.Equal(["quick.wake", "quick.sleep"], Visible(last, Home).TakeLast(2));
        Assert.Equal(last, Shift(last, "quick.sleep", 1));
        Assert.Equal(LayoutPage.Editor, Item(Shift(last, "edit.name", 1), "edit.name").Page);
    }

    [Fact]
    public void Hidden_layout_round_trips_and_can_be_restored_from_an_empty_board()
    {
        var layout = Default;
        foreach (var item in Default) layout = Hide(layout, item.Id);
        var loaded = Normalize(JsonSerializer.Deserialize<ImmutableArray<ModuleSlot>>(JsonSerializer.Serialize(layout)));
        Assert.Equal(Default.Length, loaded.Length);
        Assert.All(loaded, item => Assert.True(item.Hidden));
        var restored = Restore(loaded, "theme", Settings);
        Assert.Equal("theme", Assert.Single(Visible(restored, Settings)));
        Assert.Empty(Visible(restored, Home));
        Assert.All(Default, item => Assert.False(item.Hidden));
    }
}
