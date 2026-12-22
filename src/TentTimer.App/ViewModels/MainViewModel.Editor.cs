using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

public sealed partial class MainViewModel
{
    public IReadOnlyList<ActionStyle> Actions => ActionStyle.All;
    public IReadOnlyList<DayOption> Days { get; }

    [ObservableProperty, NotifyPropertyChangedFor(nameof(IsEditing), nameof(EditorTitle), nameof(SaveLabel))]
    Guid? editingId;

    [ObservableProperty] string name = "";
    [ObservableProperty] ActionStyle selectedAction = ActionStyle.All[0];
    [ObservableProperty] TimeSpan? time;
    [ObservableProperty, NotifyPropertyChangedFor(nameof(IsRepeat))] bool isOnce;
    [ObservableProperty] DateTime? date;
    [ObservableProperty] bool isActive = true;
    [ObservableProperty] string preview = "";

    public bool IsRepeat
    {
        get => !IsOnce;
        set => IsOnce = !value;
    }

    public bool IsEditing => EditingId is not null;
    public string EditorTitle => UiText.Get(IsEditing ? "EditSchedule" : "NewSchedule");
    public string SaveLabel => UiText.Get(IsEditing ? "SaveChanges" : "AddSchedule");

    [ObservableProperty, NotifyPropertyChangedFor(nameof(ShowNotification), nameof(IsBlocked))]
    bool isEditorOpen;

    // Compare only what this schedule would save. Preview text, the live clock,
    // localized labels and inactive recurrence fields are not edits.
    readonly record struct Draft(string Name, PowerAction Action, Guid? Preset, TimeSpan? Time,
        bool Enabled, bool Once, DateTime? Date, int Days);
    Draft? initialDraft;
    internal bool IsEditorClosing { get; private set; }
    internal Action? CommitDateInput { get; set; }
    internal Action<Action>? AnimateEditorClose { get; set; }
    internal bool HasEditorChanges => initialDraft is { } original && original != CaptureDraft();

    Draft CaptureDraft() => new(Name ?? "", SelectedAction.Action, IsWakeAction ? BoundPreset : null, Time,
        IsActive, IsOnce, IsOnce ? Date?.Date : null,
        IsOnce ? 0 : Days.Where(day => day.IsSelected).Sum(day => 1 << (int)day.Day));

    partial void OnIsEditorOpenChanged(bool value) => initialDraft = value ? CaptureDraft() : null;

    public bool ShowWakeWarning => SelectedAction.Action == PowerAction.Wake && HasWakeNotes;
    public string ActiveLabel => UiText.Get(IsActive ? "Active" : "Paused");
    DateTime LocalNow => services.Schedules.Now.LocalDateTime;

    partial void OnSelectedActionChanged(ActionStyle value)
    {
        if (IsEditorOpen && value.IsWake) RefreshWakeStatus();
        OnPropertyChanged(nameof(ShowWakeWarning));
        OnPropertyChanged(nameof(IsWakeAction));
        RefreshPresetCaption();
        DraftChanged();
    }
    partial void OnTimeChanged(TimeSpan? value) => DraftChanged();
    partial void OnIsOnceChanged(bool value) => DraftChanged();
    partial void OnDateChanged(DateTime? value) => DraftChanged();

    void DraftChanged()
    {
        if (IsEditorOpen) Error = null;
        UpdatePreview();
    }
    partial void OnIsActiveChanged(bool value)
    {
        OnPropertyChanged(nameof(ActiveLabel));
        UpdatePreview();
    }

    [RelayCommand]
    void NewSchedule(ActionStyle? action)
    {
        if (IsBlocked) return;
        Dismiss();
        ResetEditor();
        SelectedAction = action ?? Actions[0];
        if (IsWakeAction) RefreshWakeStatus();
        IsEditorOpen = true;
    }

    [RelayCommand]
    void Edit(EntryRow row)
    {
        if (IsBlocked || row.Entry.Schedule is not { } s) return;
        EditingId = s.Id;
        BoundPreset = s.WakePresetId;
        Name = s.UseActionName ? "" : s.Name;
        SelectedAction = ActionStyle.Of(s.Action);
        if (IsWakeAction) RefreshWakeStatus();
        Time = s.Time.ToTimeSpan();
        IsOnce = s.Recurrence.IsOnce;
        Date = s.Recurrence.Date?.ToDateTime(TimeOnly.MinValue) ?? LocalNow.Date;
        foreach (var day in Days) day.IsSelected = s.Recurrence.Days.Contains(day.Day);
        IsActive = s.Enabled || row.IsPast;
        Error = null;
        Notice = null;
        UpdatePreview();
        IsEditorOpen = true;
    }

    /// <summary>Quick picks: a one-off this many minutes from now.</summary>
    [RelayCommand]
    void In(string minutes)
    {
        var target = services.Schedules.Now.AddMinutes(int.Parse(minutes, CultureInfo.InvariantCulture));
        var at = target.ToLocalTime();
        IsOnce = true;
        Date = at.Date;
        // Schedules store wall time, so only the first occurrence of a repeated DST hour is representable.
        if (ScheduleCalculator.ToInstant(at.DateTime, TimeZoneInfo.Local).Offset != at.Offset)
        {
            Time = null;
            Error = UiText.Get("AmbiguousDelay");
            return;
        }
        Time = new TimeSpan(at.Hour, at.Minute, 0);
    }

    [RelayCommand]
    void At(string time) => Time = TimeSpan.Parse(time, CultureInfo.InvariantCulture);

    [RelayCommand]
    void PickPeriod(string period) => IsOnce = period == "once";

    [RelayCommand]
    void PickDays(string preset)
    {
        var chosen = preset switch
        {
            "weekdays" => Recurrence.Weekdays.Days,
            "weekends" => Recurrence.Weekends.Days,
            "none" => [],
            _ => Recurrence.Daily.Days,
        };
        foreach (var day in Days) day.IsSelected = chosen.Contains(day.Day);
    }

    [RelayCommand]
    void Save()
    {
        if (!IsEditorOpen || IsEditorClosing || IsDialogOpen) return;
        CommitDateInput?.Invoke();
        Notice = null;
        if (Time is not { } time)
        {
            Error = UiText.Get("PickTime");
            return;
        }
        if (IsOnce && Date is null)
        {
            Error = UiText.Get("PickDate");
            return;
        }
        var schedule = new Schedule
        {
            Id = EditingId ?? Guid.NewGuid(),
            Name = string.IsNullOrWhiteSpace(Name) ? SelectedAction.Label : Name.Trim(),
            UseActionName = string.IsNullOrWhiteSpace(Name),
            Action = SelectedAction.Action,
            WakePresetId = IsWakeAction ? BoundPreset : null,
            Time = new TimeOnly(time.Hours, time.Minutes),
            Recurrence = IsOnce
                ? Recurrence.Once(DateOnly.FromDateTime(Date!.Value))
                : Recurrence.Weekly([.. Days.Where(d => d.IsSelected).Select(d => d.Day)]),
            Enabled = IsActive,
        };

#if WINDOWS
        if (schedule.Action is PowerAction.Shutdown or PowerAction.Restart)
        {
            try
            {
                var errors = services.Schedules.Validate(schedule);
                if (errors.Count > 0) { Error = string.Join(" ", errors); return; }
                if (services.Schedules.FollowsWake(schedule))
                {
                    // This is a decision on this save, not the once-only wake timer guide.
                    // Neither dismissing the dialog nor opening an existing opt-in grants consent.
                    var draft = CaptureDraft();
                    void Choose(bool allow)
                    {
                        if (!IsEditorOpen || IsEditorClosing || draft != CaptureDraft()) return;
                        SaveDraft(schedule with { LockedRetryFor = allow ? schedule.Action : null });
                    }
                    Error = null;
                    var restart = schedule.Action == PowerAction.Restart;
                    Dialog = new(UiText.Get(restart ? "LockedRestartTitle" : "LockedShutdownTitle"),
                        UiText.Get(restart ? "LockedRestartBody" : "LockedShutdownBody"),
                        UiText.Get(restart ? "AllowLockedRestart" : "AllowLockedShutdown"), () => Choose(true))
                    {
                        SaveNormally = () => Choose(false),
                        NormalLabel = UiText.Get(restart ? "OrdinaryRestart" : "OrdinaryShutdown"),
                    };
                    return;
                }
            }
            catch (Exception e)
            {
                services.Log.Write($"Checking wake/power sequence failed: {e}");
                Error = UiText.Format("RegisterError", e.Message);
                return;
            }
        }
#endif
        SaveDraft(schedule);
    }

    void SaveDraft(Schedule schedule)
    {
        try
        {
            var errors = services.Schedules.Save(schedule);
            if (errors.Count > 0)
            {
                Error = string.Join(" ", errors);
                return;
            }
        }
        catch (Exception e)
        {
            services.Log.Write($"Saving schedule failed: {e}");
            Error = UiText.Format("RegisterError", e.Message);
            return;
        }
        var notice = UiText.Format(IsEditing ? "Saved" : "Added", schedule.Name);
        FinishEditor(() =>
        {
            Notice = notice;
            if (!IsSchedules || IsPastPage) Navigate(FilterAll);
            if (SelectedActionFilter.Action is { } action && action != schedule.Action ||
                !schedule.Name.Contains(SearchText.Trim(), StringComparison.CurrentCultureIgnoreCase))
                ClearFilters();
            Refresh();
            WakeActivated(schedule);
        });
    }

    [RelayCommand]
    void CancelEdit() => RequestExitEditor();

    internal void RequestExitEditor(Action? next = null)
    {
        if (!IsEditorOpen || IsEditorClosing || Dialog?.IsDiscardEditor == true) return;
        if (IsDialogOpen && next is null) return;
        if (IsDialogOpen) CloseDialog();
        CommitDateInput?.Invoke();
        if (!HasEditorChanges) { FinishEditor(next); return; }
        Dialog = new(UiText.Get("UnsavedTitle"), UiText.Get("DiscardScheduleBody"),
            UiText.Get("DiscardChanges"), () => FinishEditor(next)) { IsDiscardEditor = true };
    }

    void FinishEditor(Action? next)
    {
        // Keep the current fields on screen until the sheet has finished moving.
        IsEditorClosing = true;
        if (AnimateEditorClose is { } animate) animate(Complete);
        else Complete();

        void Complete()
        {
            IsEditorOpen = false;
            ResetEditor();
            Notice = null;
            IsEditorClosing = false;
            next?.Invoke();
        }
    }

    void ResetEditor()
    {
        EditingId = null;
        BoundPreset = null;
        RefreshPresetCaption();
        Name = "";
        SelectedAction = ActionStyle.All[0];
        var soon = services.Schedules.Now.AddMinutes(30).LocalDateTime;
        Time = new TimeSpan(soon.Hour, soon.Minute, 0);
        IsOnce = false;
        Date = LocalNow.Date;
        IsActive = true;
        PickDays("weekdays");
        Error = null;
        UpdatePreview();
    }

    void UpdatePreview()
    {
        if (Time is not { } time || (IsOnce && Date is null))
        {
            Preview = "";
            return;
        }
        var draft = new Schedule
        {
            Name = "preview",
            Time = new TimeOnly(time.Hours, time.Minutes),
            Recurrence = IsOnce
                ? Recurrence.Once(DateOnly.FromDateTime(Date!.Value))
                : Recurrence.Weekly([.. Days.Where(d => d.IsSelected).Select(d => d.Day)]),
        };
        var next = services.Schedules.NextRun(draft);
        Preview = !IsActive ? UiText.Get("PausedHint")
            : next is { } n ? UiText.Format("Preview", SelectedAction.Label,
                n.ToLocalTime().ToString(UiText.Get("DatePattern"), UiText.Culture),
                n.ToLocalTime().ToString("HH:mm", CultureInfo.InvariantCulture),
                EntryRow.Relative(n - services.Schedules.Now))
            : UiText.Get(IsOnce ? "PastTime" : "PickDay");
    }
}
