using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Data;
using Avalonia.Layout;
using Avalonia.Media;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.Core;

namespace TentTimer.App.Views;

/// <summary>Composes the original controls so moved rows retain commands, bindings and validation.</summary>
internal sealed class ModuleFactory(MainViewModel model, LayoutPage? previewPage)
{
    IScheduleView? preview;
    SettingsPage? settings;
    AboutPage? about;

    public Control Create(ModuleSlot slot)
    {
        var definition = LayoutRegistry.Get(slot.Id);
        var id = definition.Kind;
        return id switch
        {
            "clock" or "filter" or "schedules" or "clear" => SchedulePart(id, slot.Size),
            "quick.wake" => Quick(PowerAction.Wake),
            "quick.sleep" => Quick(PowerAction.Sleep),
            "quick.restart" => Quick(PowerAction.Restart),
            "quick.shutdown" => Quick(PowerAction.Shutdown),
            _ when definition.Page == LayoutPage.Settings => Setting(NativeName(slot)),
            _ when definition.Page == LayoutPage.About => Info(NativeName(slot)),
            _ => throw new ArgumentOutOfRangeException(nameof(slot), id, "Unregistered module")
        };
    }

    internal static string NativeName(ModuleSlot slot) => slot.Id switch
    {
        "language" => "LanguageRow", "theme" => "ThemeRow", "simulation" => "SimulationRow",
        "warning" => "WarningRow", "active" => "ActiveRow", "idle" => "IdleRow",
        "wakeInfo" => "WakeRow", "advanced" => "AdvancedRow", "startup" => "StartupRow",
        "updates" => "UpdateRow", "about.updates" => "AboutUpdates", "version" => "VersionRow",
        "about.guide" => "GuideRow", "about.project" => "ProjectRow", "website" => "AttributionRow",
        "feedback" => "FeedbackRow", "data" => "DataRow",
        _ => throw new ArgumentOutOfRangeException(nameof(slot))
    };

    Control SchedulePart(string id, int size)
    {
        var part = new SchedulePage().AsModule(id, size);
        if (id != "clock" && previewPage is { } page) part.DataContext = preview ??= model.PreviewSchedule(page);
        return part;
    }

    Control Setting(string name)
    {
        var control = Take(settings ??= new SettingsPage(), name);
        if (control is Grid row && name is "LanguageRow" or "WarningRow" or "IdleRow")
        {
            // Reflow the field under its label in a narrow column. No hit-test transforms.
            row.RowDefinitions = new RowDefinitions("Auto,Auto");
            row.RowSpacing = 8;
            var field = row.Children[1];
            row.SizeChanged += (_, args) =>
            {
                var stack = args.NewSize.Width < 340;
                Grid.SetColumnSpan(row.Children[0], stack ? 2 : 1);
                Grid.SetColumn(field, stack ? 0 : 1);
                Grid.SetRow(field, stack ? 1 : 0);
                Grid.SetColumnSpan(field, stack ? 2 : 1);
                field.HorizontalAlignment = stack ? HorizontalAlignment.Left : HorizontalAlignment.Right;
            };
        }
        return control;
    }

    Control Info(string name)
    {
        var control = Take(about ??= new AboutPage(), name);
        if (control is Border { Child: Grid grid } version)
        {
            version.Padding = new Thickness(14);
            var logo = grid.Children[0];
            version.SizeChanged += (_, e) => logo.IsVisible = e.NewSize.Width >= 270;
        }
        return control;
    }

    static Control Take(UserControl view, string name)
    {
        var part = view.FindControl<Control>(name)!;
        ((Panel)part.Parent!).Children.Remove(part);
        return part;
    }

    Control Quick(PowerAction action)
    {
        var item = ActionStyle.Of(action);
        var panel = new Grid { ColumnDefinitions = new ColumnDefinitions("Auto,*,Auto"), ColumnSpacing = 12 };
        panel.Children.Add(new ActionBadge { DataContext = item, Width = 40, Height = 40 });
        var label = new TextBlock { Classes = { "label" } };
        label.Bind(TextBlock.TextProperty, new Binding(nameof(ActionStyle.Label)) { Source = item });
        Grid.SetColumn(label, 1);
        panel.Children.Add(label);
        var add = Symbol("Icon.Add", 14);
        Grid.SetColumn(add, 2);
        panel.Children.Add(add);
        var button = new Button
        {
            Classes = { "tile" }, Command = model.NewScheduleCommand, CommandParameter = item,
            HorizontalContentAlignment = HorizontalAlignment.Stretch, Content = panel, Padding = new Thickness(12)
        };
        // Reserve room for the action name in very small custom frames. The action badge
        // and the whole button remain functional even when the redundant plus is hidden.
        button.SizeChanged += (_, change) =>
        {
            var tight = change.NewSize.Width < 168;
            add.IsVisible = !tight;
            panel.ColumnSpacing = tight ? 6 : 12;
            button.Padding = tight ? new Thickness(8, 10) : new Thickness(12);
        };
        button.Bind(AutomationProperties.NameProperty, new Binding(nameof(ActionStyle.Label)) { Source = item });
        return button;
    }

    internal static PathIcon Symbol(string key, double size = 18) => new()
    {
        Data = Application.Current?.FindResource(key) as Geometry,
        Width = size, Height = size, VerticalAlignment = VerticalAlignment.Center
    };
}
