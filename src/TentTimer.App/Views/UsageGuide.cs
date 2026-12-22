using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using TentTimer.App.Advanced;
using TentTimer.Core;
using static TentTimer.App.Advanced.AdvancedUi;

namespace TentTimer.App.Views;

/// <summary>Uses the same searchable topics in the standard About view and as a free-layout module.</summary>
public sealed class UsageGuide : UserControl
{
    static readonly (string Key, string Symbol)[] Topics =
    [
        ("Basic", "Info"), ("Schedules", "Calendar"), ("Wake", "Wake"), ("Layout", "Palette"),
        ("Audit", "History"), ("Presets", "Play"), ("Record", "Record"), ("Support", "Settings")
    ];
    string? language;
    TextBox? search;

    public UsageGuide()
    {
        AttachedToVisualTree += (_, _) =>
        {
            UiText.LanguageChanged += Build;
            Build();
        };
        DetachedFromVisualTree += (_, _) => UiText.LanguageChanged -= Build;
    }

    void Build()
    {
        if (language == UiText.Current.Code) return;
        language = UiText.Current.Code;
        var list = new StackPanel { Spacing = 5 };
        search = Field("GuideSearch", Words.Get("Guide.Find"), search?.Text ?? "", 120);
        var find = search;
        var empty = Text(Words.Get("Guide.No"), "caption");
        var rows = new List<(Control Row, string Title, string Body, Action<bool> Expand)>();
        foreach (var (key, icon) in Topics)
        {
            var title = Words.Get("Guide." + key);
            var body = Words.Get("Guide." + key + "Body");
            var detail = Text(body, "body", "MutedBrush");
            detail.Margin = new Thickness(14, 2, 12, 14);
            detail.IsVisible = false;
            var chevron = Icon("Icon.Down", 16);
            var label = Text(title, "label");
            label.VerticalAlignment = VerticalAlignment.Center;
            var toggle = new Button { Classes = { "menu" }, Content = Pair(Pair(Icon("Icon." + icon, 18), label, true), chevron) };
            AdvancedUi.Name(toggle, "Guide" + key, title);
            void Expand(bool open)
            {
                detail.IsVisible = open;
                toggle.Classes.Set("selected", open);
                chevron.Data = Application.Current?.FindResource(open ? "Icon.Up" : "Icon.Down") as Geometry;
                AutomationProperties.SetHelpText(toggle, open ? body : title);
            }
            toggle.Click += (_, _) => Expand(!detail.IsVisible);
            var row = Column(8, toggle, detail);
            rows.Add((row, title, body, Expand));
            list.Children.Add(row);
        }
        void Filter()
        {
            var query = find.Text?.Trim() ?? "";
            var found = 0;
            foreach (var (row, title, body, expand) in rows)
            {
                var match = title.Contains(query, StringComparison.CurrentCultureIgnoreCase) ||
                            body.Contains(query, StringComparison.CurrentCultureIgnoreCase);
                row.IsVisible = match;
                expand(match && query.Length > 0);
                if (match) found++;
            }
            empty.IsVisible = found == 0;
        }
        find.TextChanged += (_, _) => Filter();
        Filter();
        Content = Section("Icon.Guide", UiText.Get("Guide"), Column(8, find, list, empty));
    }
}
