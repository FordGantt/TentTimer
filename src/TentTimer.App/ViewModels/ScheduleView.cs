using CommunityToolkit.Mvvm.Input;
using TentTimer.App.Personalization;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

/// <summary>Shared view contract for live pages and non-interactive studio snapshots.</summary>
public interface IScheduleView
{
    bool IsPastPage { get; }
    string ClockLabel { get; }
    string ClockText { get; }
    string ClockDetail { get; }
    TimeSpan ClockTime { get; }
    IReadOnlyList<FilterOption> ActionFilters { get; }
    FilterOption SelectedActionFilter { get; set; }
    IReadOnlyList<EntryRow> Rows { get; }
    IReadOnlyList<ActionStyle> Actions { get; }
    bool ShowListTools { get; }
    bool CanClearHistory { get; }
    bool IsEmpty { get; }
    bool IsFiltered { get; }
    bool ShowQuickCreate { get; }
    string EmptyText { get; }
    IRelayCommand ClearPastCommand { get; }
    IRelayCommand ClearFiltersCommand { get; }
}

public sealed partial class MainViewModel : IScheduleView
{
    sealed record ScheduleSelection(EntryRow[] Rows, bool Filtered, bool History, int Total, int Past)
    {
        public bool Empty => Rows.Length == 0;
        public bool Quick => Empty && !History && !Filtered;
        public bool Tools => !Quick && (!History || Past > 0 || Filtered);
        public bool Clearable => History && Past > 0;
        public string EmptyLabel => UiText.Get(Filtered ? "NoMatches" : History ? "NoHistory" :
            Total > 0 ? "NoUpcoming" : "StartHint");
    }

    ScheduleSelection SelectSchedules(string key)
    {
        string search = (SearchText ?? "").Trim();
        var action = SelectedActionFilter?.Action;
        return new([.. allRows.Where(row => row.Matches(key, action, search))],
            action is not null || search.Length > 0, key == FilterPast, TotalCount, PastCount);
    }

    // The studio can inspect another page without navigating, mutating the live filter or touching the scheduler.
    internal IScheduleView PreviewSchedule(LayoutPage target) => new SchedulePreview(this, SelectSchedules(target switch
    {
        LayoutPage.Upcoming => FilterUpcoming,
        LayoutPage.History => FilterPast,
        _ => FilterAll,
    }));

    sealed class SchedulePreview(MainViewModel live, ScheduleSelection selection) : IScheduleView
    {
        static readonly IRelayCommand Inert = new RelayCommand(() => { });
        public bool IsPastPage => selection.History;
        public string ClockLabel => live.ClockLabel;
        public string ClockText => live.ClockText;
        public string ClockDetail => live.ClockDetail;
        public TimeSpan ClockTime => live.ClockTime;
        public IReadOnlyList<FilterOption> ActionFilters => live.ActionFilters;
        public FilterOption SelectedActionFilter { get; set; } = live.SelectedActionFilter;
        public IReadOnlyList<EntryRow> Rows => selection.Rows;
        public IReadOnlyList<ActionStyle> Actions => live.Actions;
        public bool ShowListTools => selection.Tools;
        public bool CanClearHistory => selection.Clearable;
        public bool IsEmpty => selection.Empty;
        public bool IsFiltered => selection.Filtered;
        public bool ShowQuickCreate => selection.Quick;
        public string EmptyText => selection.EmptyLabel;
        public IRelayCommand ClearPastCommand => Inert;
        public IRelayCommand ClearFiltersCommand => Inert;
    }
}
