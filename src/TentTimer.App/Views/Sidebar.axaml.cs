using Avalonia.Controls;
using Avalonia.Layout;
using TentTimer.App.Personalization;

namespace TentTimer.App.Views;

public partial class Sidebar : UserControl
{
    ModuleSlot[] applied = [];

    public Sidebar()
    {
        InitializeComponent();
        NavigationItems.Viewport.Observe(NavigationScroll, NavigationItems);
        foreach (var slot in LayoutRegistry.Default.Where(s => s.Page == LayoutPage.Navigation))
        {
            var button = Module(slot.Id);
            button.SizeChanged += (_, e) =>
            {
                button.Classes.Set("narrowSlot", e.NewSize.Width < 176);
                button.Classes.Set("iconSlot", e.NewSize.Width < 104);
            };
        }
    }

    internal Button Module(string id) => id switch
    {
        "nav.create" => NewButton,
        "nav.all" => NavAll,
        "nav.upcoming" => NavUpcoming,
        "nav.past" => NavPast,
        "nav.about" => NavAbout,
        _ => throw new ArgumentOutOfRangeException(nameof(id)),
    };

    static void Detach(Control item)
    {
        if (item.Parent is Panel host) host.Children.Remove(item);
    }

    internal void ApplyLayout(ThemeProfile profile)
    {
        var original = profile.IsOriginal(LayoutPage.Navigation);
        if (original && !Classes.Contains("arranged")) return;
        var slots = profile.Modules.Where(s => s.Page == LayoutPage.Navigation).ToArray();
        if (applied.SequenceEqual(slots)) return;
        applied = slots;
        Classes.Set("arranged", !original);
        var free = CanvasLayout.IsFree(slots, LayoutPage.Navigation);
        foreach (var slot in slots)
        {
            var button = Module(slot.Id);
            Detach(button);
            button.Classes.Set("compactSlot", slot.Size == 1);
            button.Classes.Set("largeSlot", slot.Size == 3);
            button.Classes.Set("hiddenSlot", slot.Hidden);
            button.Classes.Set("freeSlot", free);
        }
        NavigationItems.Children.Clear();
        SecondaryItems.Children.Clear();
        if (original)
        {
            NavigationGrid.Children.Insert(1, NewButton);
            NavigationItems.Children.AddRange([NavAll, NavUpcoming, NavPast, NavigationDivider, NavSettings, NavAdvanced]);
            SecondaryItems.Children.Add(NavAbout);
        }
        else
        {
            // Reserve a fixed footer even when every configurable button is hidden or scrolled away.
            SecondaryItems.Children.AddRange([NavigationDivider, NavSettings, NavAdvanced]);
            string? current = null;
            StackPanel host = NavigationItems;
            foreach (var slot in slots)
            {
                if (slot.Hidden)
                {
                    NavigationItems.Children.Add(Module(slot.Id));
                    continue;
                }
                if (current != slot.Group)
                {
                    current = slot.Group;
                    host = NavigationItems;
                    if (current is not null)
                    {
                        host = new StackPanel { Spacing = 2, VerticalAlignment = VerticalAlignment.Center };
                        var group = new Border { Classes = { "navGroup" }, Child = host };
                        if (free) group.Margin = default;
                        NavigationItems.Children.Add(group);
                    }
                }
                host.Children.Add(Module(slot.Id));
            }
        }
        // On phones the create button lives in the header, outside the compact navigation flyout.
        var popup = Classes.Contains("popup");
        NavigationItems.SetFrames(free
            ? slots.Where(s => !s.Hidden && !(popup && s.Id == "nav.create")).ToArray()
            : [], Block);
        NavigationScroll.ScrollToHome();
    }

    internal Control Block(string id)
    {
        var button = Module(id);
        return button.Parent is StackPanel { Parent: Border group } ? group : button;
    }
}
