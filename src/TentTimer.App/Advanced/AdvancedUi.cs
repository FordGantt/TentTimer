using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Styling;
using TentTimer.Core;

namespace TentTimer.App.Advanced;

internal static class AdvancedUi
{
    internal static TextBlock Text(string value, string style = "body", string? brush = null)
    {
        var text = new TextBlock { Text = value, Classes = { style }, TextWrapping = TextWrapping.Wrap };
        if (brush is not null) text.Bind(TextBlock.ForegroundProperty, text.GetResourceObservable(brush));
        return text;
    }

    internal static StackPanel Column(double gap, params Control[] controls)
    {
        var result = new StackPanel { Spacing = gap };
        result.Children.AddRange(controls);
        return result;
    }

    internal static WrapPanel Actions(params Control[] buttons)
    {
        var result = new WrapPanel { ItemSpacing = 8, LineSpacing = 8 };
        result.Children.AddRange(buttons);
        return result;
    }

    internal static Grid Pair(Control left, Control right, bool fixedLeft = false, double gap = 12)
    {
        var grid = new Grid { ColumnDefinitions = new(fixedLeft ? "Auto,*" : "*,Auto"), ColumnSpacing = gap };
        Grid.SetColumn(right, 1);
        grid.Children.AddRange([left, right]);
        return grid;
    }

    internal static PathIcon Icon(string key, double size = 20)
    {
        return new PathIcon { Data = Application.Current?.FindResource(key) as Geometry, Width = size, Height = size };
    }

    internal static Border Card(Control content, string brush = "SurfaceBrush", double pad = 16, double radius = 20)
    {
        var card = new Border { Child = content, Padding = new Thickness(pad), CornerRadius = new CornerRadius(radius) };
        if (content is not PathIcon) card.Classes.Add("panelCard");
        // A temporary drag target can override the fill without losing the theme binding.
        card.Bind(Border.BackgroundProperty, card.GetResourceObservable(brush), Avalonia.Data.BindingPriority.Style);
        return card;
    }

    internal static Border Section(string iconKey, string title, params Control[] rows)
    {
        var icon = Icon(iconKey);
        icon.Bind(PathIcon.ForegroundProperty, icon.GetResourceObservable("OnSoftBrush"));
        var label = Text(title, "section", "OnSoftBrush");
        label.VerticalAlignment = VerticalAlignment.Center;
        var box = Column(14, Pair(Card(icon, "PrimarySoftBrush", 9, 14), label, true));
        for (var i = 0; i < rows.Length; i++)
        {
            if (i > 0) box.Children.Add(new Border { Classes = { "divider" } });
            box.Children.Add(rows[i]);
        }
        var section = Card(box, "SubtleBrush", 18, 22);
        AutomationProperties.SetName(section, title);
        return section;
    }

    internal static Button Button(string name, string title, string style = "tonal", string? icon = null)
    {
        var label = new TextBlock
        {
            Text = title, FontWeight = FontWeight.Medium, VerticalAlignment = VerticalAlignment.Center,
            TextWrapping = TextWrapping.Wrap, TextAlignment = TextAlignment.Center
        };
        var result = new Button
        {
            Classes = { style }, Content = icon is null ? label : Pair(Icon(icon, 18), label, true, 8),
            HorizontalContentAlignment = HorizontalAlignment.Center
        };
        Name(result, name, title);
        return result;
    }

    internal static Button Tool(string name, string title, string icon)
    {
        var control = new Button { Classes = { "icon" }, Content = Icon(icon, 18) };
        Name(control, name, title);
        ToolTip.SetTip(control, title);
        return control;
    }

    internal static void Name(Control control, string name, string title)
    {
        if (name.Length > 0)
        {
            control.Name = name;
            AutomationProperties.SetAutomationId(control, name);
        }
        AutomationProperties.SetName(control, title);
    }

    internal static TextBox Field(string name, string title, string value, int max = 2048)
    {
        var box = new TextBox { Classes = { "field" }, PlaceholderText = title, Text = value, MaxLength = max, MinWidth = 0 };
        Name(box, name, title);
        return box;
    }

    internal static ComboBox Pick(string name, string title, IEnumerable<string> entries, int index = 0)
    {
        var box = new ComboBox
        {
            Classes = { "picker" }, HorizontalContentAlignment = HorizontalAlignment.Stretch,
            ItemsSource = entries.ToArray(), SelectedIndex = index, MinWidth = 0,
            CornerRadius = new CornerRadius(14), BorderThickness = new Thickness(1), Padding = new Thickness(12, 8)
        };
        box.Bind(TemplatedControl.BackgroundProperty, box.GetResourceObservable("SurfaceBrush"));
        box.Bind(TemplatedControl.BorderBrushProperty, box.GetResourceObservable("OutlineBrush"));
        Name(box, name, title);
        return box;
    }

    internal static ScrollViewer Scroll(Control content)
    {
        return new ScrollViewer
        {
            Content = content, Classes = { "gutter" }, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto, BringIntoViewOnFocusChange = true
        };
    }

    internal static void Prepare(Window window, string title, double width, double height)
    {
        window.Title = "TentTimer · " + title;
        window.WindowStartupLocation = WindowStartupLocation.CenterOwner;
        window.ShowInTaskbar = false;
        window.FlowDirection = UiText.Culture.TextInfo.IsRightToLeft ? FlowDirection.RightToLeft : FlowDirection.LeftToRight;
        window.MinWidth = Math.Min(width, 410);
        window.MinHeight = Math.Min(height, 395);
        window.Width = width;
        window.Height = height;
        window.Opened += (_, _) =>
        {
            if (window.Screens.ScreenFromWindow(window) is not { } screen) return;
            var area = screen.WorkingArea.Size.ToSize(screen.Scaling);
            window.Width = Math.Min(width, Math.Max(window.MinWidth, area.Width - 32));
            window.Height = Math.Min(height, Math.Max(window.MinHeight, area.Height - 62));
        };
    }

    internal static Task<bool> Confirm(Window owner, string title, string description, string accept, bool danger = false)
    {
        var dialog = new Window { CanResize = false, SizeToContent = SizeToContent.Height };
        Prepare(dialog, title, 466, 292);
        dialog.MinHeight = 170;
        var cancel = Button("CancelAction", UiText.Get("Cancel"), "plain");
        var ok = Button("ConfirmAction", accept, danger ? "danger" : "primary");
        cancel.Click += (_, _) => dialog.Close(false);
        ok.Click += (_, _) => dialog.Close(true);
        var actions = Actions(cancel, ok);
        actions.HorizontalAlignment = HorizontalAlignment.Right;
        var panel = Column(16, Text(title, "title"), Text(description, "body"), actions);
        panel.Margin = new Thickness(24);
        dialog.Content = Space.SpaceEnvironment.Frame(dialog, Scroll(panel));
        dialog.Opened += (_, _) => cancel.Focus();
        return dialog.ShowDialog<bool>(owner);
    }
}
