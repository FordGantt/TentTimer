using System.Diagnostics;
using System.Globalization;
using Avalonia.Threading;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using TentTimer.Core;
using TentTimer.App.Personalization;

namespace TentTimer.App.ViewModels;

public sealed partial class DayOption(DayOfWeek day) : ObservableObject
{
    public DayOfWeek Day => day;
    public string Label
    {
        get
        {
            var names = UiText.Culture.DateTimeFormat;
            var label = names.GetAbbreviatedDayName(day).TrimEnd('.');
            return label.Length <= 3 ? label : names.GetShortestDayName(day);
        }
    }
    public string FullName => UiText.Culture.DateTimeFormat.GetDayName(day);
    public void RefreshLanguage()
    {
        OnPropertyChanged(nameof(Label));
        OnPropertyChanged(nameof(FullName));
    }
    [ObservableProperty] bool isSelected;
}

public sealed class FilterOption(string key, PowerAction? action = null) : ObservableObject
{
    public string Key => key;
    public PowerAction? Action => action;
    public string Label => UiText.Get(key);
    public void RefreshLanguage() => OnPropertyChanged(nameof(Label));
}

public sealed partial class MainViewModel : ObservableObject, IDisposable
{
    public const string FilterAll = "All", FilterUpcoming = "Upcoming", FilterPast = "Past";

    readonly AppServices services;
    readonly DispatcherTimer clock;
    readonly DispatcherTimer noticeTimer = new() { Interval = TimeSpan.FromSeconds(5) };
    bool loadingSettings;

    public MainViewModel(AppServices services, Updater updater)
    {
        this.services = services;
        wakeCapabilities = services.Capabilities;
#if WINDOWS
        if (services.ScheduleMonitor is { } monitor)
        {
            monitor.Updated += OnWakeHealthChanged;
            diagnosis = monitor.Health;
        }
#endif
        Updater = updater;

        selectedLanguage = UiText.Preference(services.Settings.Language);
        SavedTheme = ThemeStore.Read(services.DataDirectory, services.Settings, out var recovered);
        selectedTheme = Appearance.Read(services.Settings.Theme);
        if (recovered && IsCustomTheme)
        {
            selectedTheme = ThemeChoice.System;
            Notice = UiText.Get("ProfileRecovered");
        }
        Appearance.Apply(IsCustomTheme ? SavedTheme.BaseTheme : selectedTheme);
        selectedFilter = Filters[0];
        selectedActionFilter = ActionFilters[0];
        updater.PropertyChanged += OnUpdaterChanged;

        // Monday first, as on most calendars outside the US.
        Days = [.. Enumerable.Range(1, 7).Select(i => new DayOption((DayOfWeek)(i % 7)))];
        foreach (var day in Days) day.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName == nameof(DayOption.IsSelected)) DraftChanged();
        };
        ResetEditor();
        LoadSettings();

        // Relative times ("in 5 min") and runs made by the scheduler while the window is open.
        clock = new DispatcherTimer { Interval = NextRefresh() };
        clock.Tick += (_, _) => { Refresh(); clock.Interval = NextRefresh(); };
        noticeTimer.Tick += (_, _) => Notice = null;
        clock.Start();
        Refresh();
    }

    TimeSpan NextRefresh() => TimeSpan.FromSeconds(Math.Min(20, 60 - services.Schedules.Now.Second));

    public Updater Updater { get; }
    public string ReleaseNumber => Version;
    public string Copyright => AppInfo.Copyright;
    public string Author => $"Author: {AppInfo.Author}";
    public string Version => UiText.Format("Version", AppInfo.Version);
    public string DataDirectory => UiText.Format("DataPath", services.DataDirectory);
    public string UpdateLabel => UiText.Format("UpdateVersion", Updater.ReadyVersion);

    void OnUpdaterChanged(object? sender, System.ComponentModel.PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(Updater.ReadyVersion)) OnPropertyChanged(nameof(UpdateLabel));
    }

    public IReadOnlyList<LanguageOption> Languages => UiText.Languages;
    public string LanguageName => SelectedLanguage.IsSystem ? UiText.Get("SystemLanguage") : SelectedLanguage.NativeName;
    public string ShortDateFormat => UiText.Culture.DateTimeFormat.ShortDatePattern;
    public DayOfWeek WeekStart => UiText.Culture.DateTimeFormat.FirstDayOfWeek;
    public string In5 => UiText.Format("Minutes", 5);
    public string In15 => UiText.Format("Minutes", 15);
    public string In30 => UiText.Format("Minutes", 30);
    public string In60 => UiText.Format("Hours", 1);
    public string In120 => UiText.Format("Hours", 2);

    [ObservableProperty] LanguageOption selectedLanguage;
    [ObservableProperty] bool languageSaveFailed;

    partial void OnSelectedLanguageChanged(LanguageOption value)
    {
        if (value is null) return;
        UiText.SetLanguage(value.Code);
        try
        {
            services.SaveSettings(services.Settings with { Language = value.Code });
            LanguageSaveFailed = false;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            Trace.WriteLine($"Could not save language preference: {e.Message}");
            services.Settings = services.Settings with { Language = value.Code };
            LanguageSaveFailed = true;
        }

        foreach (var day in Days) day.RefreshLanguage();
        foreach (var action in Actions) action.RefreshLanguage();
        foreach (var option in Filters.Concat(ActionFilters)) option.RefreshLanguage();
        Updater.RefreshLanguage();
        // Keep the draft and selections intact. Discard obsolete transient notices in the old language.
        Dismiss();
        OnPropertyChanged(string.Empty);
        Refresh();
    }

    [ObservableProperty, NotifyPropertyChangedFor(nameof(HasError), nameof(ShowNotification))]
    string? error;
    [ObservableProperty, NotifyPropertyChangedFor(nameof(HasNotice), nameof(ShowNotification))]
    string? notice;

    public bool HasError => Error is not null;
    public bool HasNotice => Notice is not null;
    public bool ShowNotification => !IsCustomizing && !IsEditorOpen && (HasError || HasNotice);

    partial void OnNoticeChanged(string? value)
    {
        noticeTimer.Stop();
        if (value is not null) noticeTimer.Start();
    }

    [RelayCommand]
    void Dismiss() => Error = Notice = null;

    public void Dispose()
    {
#if WINDOWS
        stopUpdates = true;
        if (services.ScheduleMonitor is { } monitor) monitor.Updated -= OnWakeHealthChanged;
#endif
        Updater.PropertyChanged -= OnUpdaterChanged;
        clock.Stop();
        noticeTimer.Stop();
    }
}
