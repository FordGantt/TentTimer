using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Layout;
using Avalonia.Media;
using TentTimer.App.Personalization;
using TentTimer.Core;

namespace TentTimer.App.Views;

public partial class PersonalizationStudio
{
    void BuildLibrary()
    {
        Catalogue.Children.Clear();
        var available = session.Draft.Modules.Where(s => LayoutOperations.CanMove(session.Draft.Modules, s.Id, page)).ToArray();
        AddSection(UiText.Get("Hidden"), available.Where(s => s.Hidden));
        foreach (var source in Pages.Where(p => p != page))
            AddSection(Title(source), available.Where(s => s.Page == source && !s.Hidden));
        AddSection(UiText.Get("OnThisPage"), available.Where(s => s.Page == page && !s.Hidden));
    }

    void AddSection(string name, IEnumerable<ModuleSlot> slots)
    {
        if (!slots.Any()) return;
        Catalogue.Children.Add(new TextBlock
        {
            Classes = { "label" }, Text = name, Margin = new Thickness(6, 12, 4, 4)
        });
        foreach (var slot in slots)
        {
            var definition = LayoutRegistry.Get(slot.Id);
            bool local = slot.Page == page && !slot.Hidden;
            var label = UiText.Get(definition.LabelKey);
            var grid = new Grid { ColumnDefinitions = new ColumnDefinitions("Auto,*,Auto"), ColumnSpacing = 10 };
            grid.Children.Add(ModuleFactory.Symbol(definition.IconKey));
            var title = new TextBlock { Text = label, TextWrapping = TextWrapping.Wrap, VerticalAlignment = VerticalAlignment.Center };
            Grid.SetColumn(title, 1);
            grid.Children.Add(title);
            var action = ModuleFactory.Symbol(local ? "Icon.Check" : "Icon.Add", 15);
            Grid.SetColumn(action, 2);
            grid.Children.Add(action);
            var item = new Button { Tag = slot, Classes = { "menu", "library" }, Content = grid };
            string hint = UiText.Get(slot.Hidden ? "RestoreModule" : local ? "MoveHint" :
                slot.Group is not null ? "Grouped" : "MoveToPage");
            ToolTip.SetTip(item, hint);
            AutomationProperties.SetAutomationId(item, "library." + slot.Id);
            AutomationProperties.SetName(item, label + " · " + hint);
            item.Click += (_, _) => AddFromLibrary(slot);
            Catalogue.Children.Add(item);
        }
    }

    void AddFromLibrary(ModuleSlot slot)
    {
        selected = slot.Id;
        var current = session.Draft.Modules;
        if (slot.Hidden) session.SetModules(LayoutOperations.Restore(current, slot.Id, page));
        else if (slot.Page != page) session.SetModules(LayoutOperations.Move(current, slot.Id, page));
        Select(slot.Id);
        RevealSelected();
    }
}
