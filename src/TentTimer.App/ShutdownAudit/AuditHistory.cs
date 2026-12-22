using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Layout;
using TentTimer.Core;
using U = TentTimer.App.Advanced.AdvancedUi;
using W = TentTimer.App.Advanced.Words;

namespace TentTimer.App.ShutdownAudit;

/// <summary>Filters are local to this window. Only one page of icon payloads is retained at a time.</summary>
internal sealed class AuditHistory : Window
{
    const int PageSize = 8;
    readonly ShutdownArchive archive;
    readonly TextBox find = U.Field("AuditFind", W.Get("Audit.Find"), "", 256);
    readonly CalendarDatePicker day = new()
    {
        Classes = { "field" }, PlaceholderText = W.Get("Audit.Date"),
        FirstDayOfWeek = UiText.Culture.DateTimeFormat.FirstDayOfWeek, SelectedDateFormat = CalendarDatePickerFormat.Short,
        Width = 198
    };
    readonly StackPanel results = new() { Spacing = 12, Margin = new Thickness(0, 4, 10, 14) };
    readonly TextBlock error = U.Text(W.Get("Audit.Error"), "caption", "DangerBrush");
    readonly Button clear = U.Button("AuditClear", W.Get("Audit.ClearAll"), "danger");
    readonly Button previous = U.Button("AuditPrevious", W.Get("Audit.Previous"));
    readonly Button next = U.Button("AuditNext", W.Get("Audit.Next"));
    readonly TextBlock count = U.Text("", "label");
    readonly ScrollViewer scroll;
    CancellationTokenSource? loading;
    Guid? focus;
    (DateTime? Day, string Name) filtersApplied = (null, "");
    int page;
    bool closing;

    internal AuditHistory(ShutdownArchive archive, Guid? focus = null)
    {
        this.archive = archive;
        this.focus = focus;
        var title = W.Get("Audit.History");
        U.Prepare(this, title, 730, 660);
        var reset = U.Button("AuditReset", W.Get("Audit.Reset"), "plain");
        reset.Click += (_, _) =>
        {
            day.SelectedDate = null;
            find.Text = "";
            this.focus = null;
            LoadPage(0);
        };
        U.Name(day, "AuditDate", W.Get("Audit.Date"));
        day.SelectedDateChanged += (_, _) => FilterChanged();
        find.TextChanged += (_, _) => FilterChanged();

        var filters = U.Pair(find, day);
        filters.RowDefinitions = new("Auto,Auto");
        filters.RowSpacing = 8;
        var actions = U.Actions(reset, clear);
        Grid.SetRow(actions, 1);
        Grid.SetColumnSpan(actions, 2);
        filters.Children.Add(actions);
        var resetLabel = reset.Content;
        var clearLabel = clear.Content;
        var compact = false;
        filters.SizeChanged += (_, change) =>
        {
            // Keep both filter fields and a useful results viewport even when translated
            // commands would otherwise wrap onto multiple rows at the minimum window size.
            if (compact == (change.NewSize.Width < 520)) return;
            compact = !compact;
            Grid.SetColumnSpan(find, compact ? 2 : 1);
            Grid.SetRow(day, compact ? 1 : 0);
            Grid.SetColumn(day, compact ? 0 : 1);
            Grid.SetColumn(actions, compact ? 1 : 0);
            Grid.SetColumnSpan(actions, compact ? 1 : 2);
            day.Width = compact ? double.NaN : 198;
            day.HorizontalAlignment = HorizontalAlignment.Stretch;
            reset.Content = compact ? U.Icon("Icon.Undo", 18) : resetLabel;
            clear.Content = compact ? U.Icon("Icon.Delete", 18) : clearLabel;
            foreach (var action in new[] { reset, clear })
            {
                if (compact) action.Padding = new Thickness(11);
                else action.ClearValue(Button.PaddingProperty);
            }
            ToolTip.SetTip(reset, compact ? W.Get("Audit.Reset") : null);
            ToolTip.SetTip(clear, compact ? W.Get("Audit.ClearAll") : null);
        };

        clear.Click += async (_, _) => await Remove(null);
        previous.Click += (_, _) => LoadPage(page - 1);
        next.Click += (_, _) => LoadPage(page + 1);
        previous.IsEnabled = next.IsEnabled = false;
        error.IsVisible = false;
        var top = U.Column(10, U.Text(title, "title"), filters, error);
        scroll = U.Scroll(results);
        Grid.SetRow(scroll, 1);
        var paging = U.Actions(previous, count, next);
        paging.HorizontalAlignment = HorizontalAlignment.Center;
        Grid.SetRow(paging, 2);
        var grid = new Grid { Margin = new Thickness(20, 16), RowDefinitions = new("Auto,*,Auto"), RowSpacing = 10 };
        grid.Children.AddRange([top, scroll, paging]);
        Content = Space.SpaceEnvironment.Frame(this, grid);
        Opened += (_, _) =>
        {
            find.Focus();
            LoadPage(0, prune: true);
        };
        KeyDown += (_, e) =>
        {
            if (e.Key != Key.Escape || e.KeyModifiers != KeyModifiers.None || day.IsDropDownOpen) return;
            e.Handled = true;
            Close();
        };
        Closed += (_, _) =>
        {
            closing = true;
            loading?.Cancel();
        };
    }

    void FilterChanged()
    {
        // Avalonia sends a delayed TextChanged for the initial empty value. It must not
        // replace the selected notification with a different (for example simulated) request.
        var current = (day.SelectedDate, find.Text ?? "");
        if (!IsVisible || current == filtersApplied) return;
        filtersApplied = current;
        focus = null;
        LoadPage(0, debounce: true);
    }

    async void LoadPage(int index, bool debounce = false, bool prune = false)
    {
        if (closing) return;
        loading?.Cancel();
        using var read = new CancellationTokenSource();
        loading = read;
        var selected = focus;
        DateOnly? date = day.SelectedDate is { } value ? DateOnly.FromDateTime(value) : null;
        var query = find.Text;
        var target = Math.Max(0, index);
        try
        {
            if (debounce) await Task.Delay(200, read.Token);
            if (read.IsCancellationRequested) return;
            previous.IsEnabled = next.IsEnabled = false;
            var entries = await Task.Run(() =>
            {
                if (prune) archive.Prune();
                var subset = archive.History(date, query)
                    .TakeWhile(_ => !read.IsCancellationRequested)
                    .Where(x => selected is null || x.Id == selected)
                    .Skip(target * PageSize).Take(PageSize + 1);
                return subset.ToArray();
            }, read.Token);
            if (closing || read.IsCancellationRequested) return;
            if (entries.Length == 0 && target > 0) { LoadPage(target - 1); return; }
            error.IsVisible = false;
            results.Children.Clear();
            page = target;
            previous.IsEnabled = page > 0;
            next.IsEnabled = entries.Length > PageSize;
            count.Text = (page + 1).ToString(UiText.Culture);
            clear.IsEnabled = entries.Length > 0;
            if (entries.Length == 0) results.Children.Add(U.Card(U.Text(W.Get("Audit.Empty"), "caption")));
            foreach (var item in entries.Take(PageSize)) results.Children.Add(RecordCard(item, results.Children.Count == 0));
            scroll.ScrollToHome();
        }
        catch (OperationCanceledException) when (read.IsCancellationRequested) { }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            if (!closing && !read.IsCancellationRequested) error.IsVisible = true;
        }
        finally
        {
            if (ReferenceEquals(loading, read)) loading = null;
        }
    }

    Control RecordCard(ShutdownLog record, bool expanded)
    {
        var remove = U.Tool("AuditDelete" + record.Id.ToString("N"), W.Get("Delete"), "Icon.Delete");
        remove.Classes.Add("remove");
        remove.Click += async (_, _) => await Remove(record);
        var disclosure = U.Tool("AuditExpand" + record.Id.ToString("N"), W.Get("Audit.View"),
            expanded ? "Icon.Up" : "Icon.Down");
        var heading = U.Pair(AuditControls.Summary(record), U.Actions(disclosure, remove));
        var more = new ContentControl { IsVisible = expanded, HorizontalContentAlignment = HorizontalAlignment.Stretch };
        if (expanded) more.Content = AuditControls.Details(record);
        disclosure.Click += (_, _) =>
        {
            more.IsVisible = !more.IsVisible;
            more.Content = more.IsVisible ? AuditControls.Details(record) : null;
            disclosure.Content = U.Icon(more.IsVisible ? "Icon.Up" : "Icon.Down", 18);
        };
        return U.Card(U.Column(12, heading, more));
    }

    async Task Remove(ShutdownLog? entry)
    {
        if (closing) return;
        var all = entry is null;
        var title = W.Get(all ? "Audit.ClearAll" : "DeleteHistoryTitle");
        var prompt = entry is null
            ? W.Get("Audit.AllWarning")
            : W.Format("DeleteHint", UiText.ActionName(entry.Action) + " · " + AuditControls.Local(entry.DetectedAt));
        if (!await U.Confirm(this, title, prompt, W.Get(all ? "Clear" : "Delete"), danger: true) ||
            closing) return;
        try
        {
            loading?.Cancel();
            IsEnabled = false;
            await Task.Run(() =>
            {
                if (entry is null) archive.Clear();
                else archive.Delete(entry);
            });
            if (closing) return;
            focus = null;
            LoadPage(all ? 0 : page);
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            if (!closing) error.IsVisible = true;
        }
        finally { if (!closing) IsEnabled = true; }
    }
}
