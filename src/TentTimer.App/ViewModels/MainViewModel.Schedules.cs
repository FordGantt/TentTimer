using Avalonia.Collections;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

public sealed partial class MainViewModel
{
    IReadOnlyList<EntryRow> allRows = [];
    [ObservableProperty] IReadOnlyList<EntryRow> rows = [];
    public IReadOnlyList<FilterOption> Filters { get; } = [new(FilterAll), new(FilterUpcoming), new(FilterPast)];
    public IReadOnlyList<FilterOption> ActionFilters { get; } =
        [new("AllActions"), .. ActionStyle.All.Select(s => new FilterOption(s.Action.ToString(), s.Action))];

    [ObservableProperty] FilterOption selectedFilter;
    [ObservableProperty] FilterOption selectedActionFilter;
    [ObservableProperty, NotifyPropertyChangedFor(nameof(HasSearch))] string searchText = "";
    [ObservableProperty, NotifyPropertyChangedFor(nameof(Counts), nameof(TotalCount))] int upcomingCount;
    [ObservableProperty, NotifyPropertyChangedFor(nameof(Counts), nameof(TotalCount))] int pastCount;
    [ObservableProperty] string emptyText = "";
    [ObservableProperty] bool isEmpty;
    [ObservableProperty] bool isFiltered;
    [ObservableProperty] bool showQuickCreate;
    [ObservableProperty] bool showListTools;
    [ObservableProperty] bool canClearHistory;
    [ObservableProperty] string page = FilterAll;

    public bool HasSearch => !string.IsNullOrEmpty(SearchText);
    public string Counts => UiText.Format("Counts", UpcomingCount, PastCount);
    public int TotalCount => UpcomingCount + PastCount;
    public bool IsAll => Page == FilterAll;
    public bool IsUpcomingPage => Page == FilterUpcoming;
    public bool IsPastPage => Page == FilterPast;
    public bool IsSettings => Page == "Settings";
    public bool IsAbout => Page == "About";
    public bool IsAdvanced => Page == "Advanced";
    public bool IsSchedules => !IsSettings && !IsAbout && !IsAdvanced;
    public string PageTitle => UiText.Get(Page switch
    {
        FilterAll => "AllSchedules",
        FilterUpcoming => "UpcomingSchedules",
        FilterPast => "History",
        _ => Page,
    });

    [ObservableProperty] string clockLabel = "";
    [ObservableProperty] string clockText = "";
    [ObservableProperty] TimeSpan clockTime;
    [ObservableProperty] string clockDetail = "";

    partial void OnSelectedFilterChanged(FilterOption value)
    {
        if (value is not null) Page = value.Key;
    }

    partial void OnPageChanged(string value)
    {
        OnPropertyChanged(nameof(IsAll));
        OnPropertyChanged(nameof(IsUpcomingPage));
        OnPropertyChanged(nameof(IsPastPage));
        OnPropertyChanged(nameof(IsSchedules));
        OnPropertyChanged(nameof(IsSettings));
        OnPropertyChanged(nameof(IsAbout));
        OnPropertyChanged(nameof(IsAdvanced));
        OnPropertyChanged(nameof(PageTitle));
        NotifyDisplay();
        Refresh();
    }

    partial void OnSelectedActionFilterChanged(FilterOption value) => ApplyFilters();
    partial void OnSearchTextChanged(string value)
    {
        if (!IsSchedules && !string.IsNullOrWhiteSpace(value)) Navigate(FilterAll);
        else ApplyFilters();
    }

    [RelayCommand]
    void Navigate(string page)
    {
        if (IsCustomizing) { RequestExitStudio(() => Navigate(page)); return; }
        if (IsBlocked) return;
        if (page == "Advanced") { OpenAdvancedCommand.Execute(null); return; }
        if (Filters.FirstOrDefault(filter => filter.Key == page) is { } selected)
            SelectedFilter = selected;
        Page = page;
    }

    [RelayCommand]
    void ClearFilters()
    {
        SearchText = "";
        SelectedActionFilter = ActionFilters[0];
    }

    [RelayCommand]
    void ClearSearch() => SearchText = "";

    [RelayCommand]
    void Toggle(EntryRow row)
    {
        if (IsBlocked || !row.CanToggle || row.Entry.Schedule is not { } s) return;
        Dismiss();
        var enable = row.IsPaused;
        try
        {
            var errors = services.Schedules.SetEnabled(s.Id, enable);
            Error = errors.Count > 0 ? string.Join(" ", errors) : null;
        }
        catch (Exception e)
        {
            services.Log.Write($"Pause/resume failed: {e}");
            Error = UiText.Format("ChangeError", e.Message);
        }
        Refresh(HasError ? null : row);
        if (enable && !HasError) WakeActivated(s with { Enabled = true });
    }

    internal event Action? ScheduleCompleted;
    internal event Action<EntryRow>? ScheduleReordering;

    void Refresh(EntryRow? toggled = null)
    {
        var now = services.Schedules.Now;
        // Preserve focus and scroll position while the clock or a background run updates the list.
        static (bool Run, Guid? Id) Key(ScheduleEntry entry) =>
            (entry.Run is not null, entry.Run?.Id ?? entry.Schedule?.Id);
        var previous = allRows.ToDictionary(row => Key(row.Entry));
        allRows = [.. services.Schedules.Overview().Select(entry =>
        {
            if (!previous.TryGetValue(Key(entry), out var row)) return new EntryRow(entry, now);
            row.Refresh(entry, now);
            return row;
        })];
        UpcomingCount = allRows.Count(r => !r.IsPast);
        PastCount = allRows.Count - UpcomingCount;
        // A UI flourish observes only new successful runs. Refreshing filters must never replay it.
        if (ScheduleCompleted is not null && previous.Count > 0 &&
            allRows.Any(row => row.Entry.Run is { Outcome: RunOutcome.Done or RunOutcome.DryRun } run &&
                !previous.ContainsKey((true, run.Id)) && (now - run.RanAt).Duration() < TimeSpan.FromMinutes(2)))
            ScheduleCompleted.Invoke();
        var lastWake = allRows.FirstOrDefault(r => r.IsPast && r.Entry is { Action: PowerAction.Wake, Run: not null })?.Entry.Run;
        var warning = lastWake is null || now - lastWake.RanAt >= TimeSpan.FromHours(24) ? null : lastWake switch
        {
            { Outcome: RunOutcome.SkippedLate, Detail: nameof(WakeCheck.ResumedLate) } => "WakeResumedLate",
            { Outcome: RunOutcome.SkippedLate } => "WakeMissed",
            { Outcome: RunOutcome.WakeUnconfirmed } => "UnknownWake",
            _ => null,
        };
        if (wakeHistoryWarning != warning) { wakeHistoryWarning = warning; NotifyWakeStatus(); }
        var next = allRows.FirstOrDefault(r => r.IsUpcoming);
        var display = (next?.Entry.When ?? now).LocalDateTime;
        ClockTime = display.TimeOfDay;
        ClockText = display.ToString("HH:mm", System.Globalization.CultureInfo.InvariantCulture);
        ClockLabel = UiText.Get(next is null ? "LocalTime" : "NextEvent");
        ClockDetail = next is null ? display.ToString("D", UiText.Culture) :
            $"{next.Name}  ·  {next.DateLabel}  ·  {next.RelativeText}";
        ApplyFilters(toggled);
        UpdatePreview();
    }

    // Typing in the search box only filters this snapshot. No disk reads per keystroke.
    void ApplyFilters(EntryRow? toggled = null)
    {
        var selection = SelectSchedules(IsSchedules ? SelectedFilter?.Key ?? FilterAll : FilterAll);
        if (!Rows.SequenceEqual(selection.Rows) && !MoveToggledRow(toggled, selection.Rows))
            Rows = new AvaloniaList<EntryRow>(selection.Rows);
        IsEmpty = selection.Empty;
        IsFiltered = selection.Filtered;
        ShowQuickCreate = selection.Quick;
        ShowListTools = selection.Tools;
        CanClearHistory = selection.Clearable;
        EmptyText = selection.EmptyLabel;
    }

    bool MoveToggledRow(EntryRow? row, EntryRow[] next)
    {
        if (row is null || Rows is not AvaloniaList<EntryRow> visible || visible.Count != next.Length) return false;
        var from = visible.IndexOf(row);
        var to = Array.IndexOf(next, row);
        if (from < 0 || to < 0 || from == to ||
            !visible.Where(r => r != row).SequenceEqual(next.Where(r => r != row))) return false;

        // Moving the neighbours keeps the clicked switch alive, including focus and
        // its thumb animation. A reset would recycle it before the next hit test.
        ScheduleReordering?.Invoke(row);
        if (from < to) visible.MoveRange(from + 1, to - from, from);
        else visible.MoveRange(to, from - to, from);
        return true;
    }
}
