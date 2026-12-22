using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Layout;
using Avalonia.Media;
using TentTimer.Core;
using static TentTimer.App.Advanced.AdvancedUi;
using static TentTimer.App.Advanced.Words;

namespace TentTimer.App.Advanced;

internal sealed class AutomationHistory : Window
{
    readonly AutomationJournal journal;
    readonly Dictionary<Guid, string> names = [];
    readonly Dictionary<Guid, string> schedules = [];
    readonly StackPanel body = new() { Spacing = 10, Margin = new Thickness(0, 4, 14, 8) };
    readonly TextBlock message = Text(Get("Adv.LogTip"), "caption");
    readonly Button clear = Button("ClearAutomationLog", Get("Adv.ClearLog"), "danger");

    internal AutomationHistory(AppServices app)
    {
        journal = new(app.DataDirectory);
        // Resolve labels in the window only. Log files keep opaque IDs even when
        // the user later renames or deletes the preset, or the schedule has already expired.
        try
        {
            foreach (var preset in AutomationFeature.Store(app).Load().Presets) names[preset.Id] = preset.Name;
            foreach (var item in app.Schedules.All()) schedules[item.Id] = item.DisplayName;
        }
        catch (Exception e) when (AutomationFeature.StorageError(e)) { /* History still works with IDs alone. */ }
        Prepare(this, Get("Adv.Log"), 680, 640);
        clear.HorizontalAlignment = HorizontalAlignment.Left;
        clear.Click += async (_, _) =>
        {
            if (!await Confirm(this, Get("Adv.ClearLog"), Get("Adv.ClearAsk"), Get("Adv.ClearLog"), true)) return;
            try
            {
                if (journal.Clear()) Render();
                else message.Text = Get("Adv.InUse");
            }
            catch (Exception e) when (AutomationFeature.StorageError(e)) { message.Text = Get("Adv.SaveFailed"); }
        };
        var main = new Grid { RowDefinitions = new("Auto,*,Auto"), Margin = new Thickness(22), RowSpacing = 14 };
        var list = Scroll(body);
        list.Focusable = true;
        Grid.SetRow(list, 1);
        Grid.SetRow(clear, 2);
        main.Children.AddRange([Column(8, Text(Get("Adv.Log"), "title"), message), list, clear]);
        Content = Space.SpaceEnvironment.Frame(this, main);
        Opened += (_, _) => list.Focus();
        KeyDown += (_, e) =>
        {
            if (e.Key != Key.Escape || e.KeyModifiers != KeyModifiers.None) return;
            e.Handled = true;
            Close();
        };
        Render();
    }

    void Render()
    {
        body.Children.Clear();
        try
        {
            var runs = journal.Read();
            clear.IsEnabled = runs.Count > 0;
            message.Text = Get("Adv.LogTip");
            if (runs.Count == 0) body.Children.Add(Text(Get("Adv.NoLog"), "label"));
            foreach (var run in runs)
            {
                var caption = $"{run.Started.ToLocalTime():g}  ·  {Get("Mode." + run.Mode)}";
                var status = Get("State." + run.Status);
                var label = names.GetValueOrDefault(run.PresetId, "#" + run.PresetId.ToString("N")[..8]);
                if (run.ScheduleId is { } id) label += " · " + schedules.GetValueOrDefault(id, "#" + id.ToString("N")[..8]);
                var summary = caption + "  ·  " + status;
                var heading = Column(5, Text(label, "label"), Text(summary, "caption"));
                // Older journals can contain retired event codes. Keep the original result
                // without displaying an error placeholder for each unavailable translation.
                var details = run.Events.Where(e => Words.Current.ContainsKey(e.Message) || UiText.Strings.ContainsKey(e.Message)).ToArray();
                var header = Pair(Icon("Icon.History"), heading, true);
                if (details.Length == 0)
                {
                    body.Children.Add(Card(header));
                    continue;
                }
                var indicator = Icon("Icon.Down", 18);
                var toggle = new Button
                {
                    Classes = { "menu" },
                    HorizontalAlignment = HorizontalAlignment.Stretch,
                    HorizontalContentAlignment = HorizontalAlignment.Stretch,
                    Content = Pair(header, indicator)
                };
                AdvancedUi.Name(toggle, "RunDetails" + run.Id.ToString("N"), label + " · " + summary);
                var events = new StackPanel { Spacing = 6, Margin = new Thickness(8), IsVisible = false };
                var built = false;
                toggle.Click += (_, _) =>
                {
                    if (!built)
                    {
                        built = true;
                        foreach (var entry in details)
                        {
                            var prefix = entry.Kind is null ? "" : Format("Adv.Plan", entry.Number, Get("Step." + entry.Kind)) + " · ";
                            events.Children.Add(Text($"{entry.At.ToLocalTime():HH:mm:ss}   {prefix}{Get(entry.Message)}", "caption"));
                        }
                    }
                    events.IsVisible = !events.IsVisible;
                    indicator.Data = Application.Current?.FindResource(events.IsVisible ? "Icon.Up" : "Icon.Down") as Geometry;
                    toggle.Classes.Set("selected", events.IsVisible);
                };
                body.Children.Add(Card(Column(4, toggle, events), pad: 8));
            }
        }
        catch (Exception e) when (AutomationFeature.StorageError(e)) { message.Text = Get("Adv.SaveFailed"); }
    }
}
