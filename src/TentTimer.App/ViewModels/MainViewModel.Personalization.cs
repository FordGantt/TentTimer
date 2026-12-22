using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using TentTimer.App.Personalization;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

public sealed partial class MainViewModel
{
    Action? afterStudio;
    public ThemeProfile SavedTheme { get; private set; }
    public ThemeProfile ActiveProfile => IsCustomTheme ? SavedTheme : ThemeProfile.Default;
    public bool IsCustomTheme => SelectedTheme == ThemeChoice.Custom;
    public bool IsCustomizing => Studio is not null;
    // Display-only state. Previewing another page must not change the live filter or settings.
    string? studioPage;
    public bool DisplayHome => (studioPage ?? Page) == FilterAll;
    public bool DisplayUpcoming => (studioPage ?? Page) == FilterUpcoming;
    public bool DisplayHistory => (studioPage ?? Page) == FilterPast;
    public bool DisplaySettings => (studioPage ?? Page) == "Settings";
    public bool DisplayAbout => (studioPage ?? Page) == "About";
    public bool DisplayAdvanced => (studioPage ?? Page) == "Advanced";
    public bool DisplaySchedules => !DisplaySettings && !DisplayAbout && !DisplayAdvanced;
    public bool DisplaySystem => !IsCustomizing && IsSystemTheme;
    public bool DisplayLight => !IsCustomizing && IsLightTheme;
    public bool DisplayDark => !IsCustomizing && IsDarkTheme;
    public bool DisplayCustom => IsCustomizing || IsCustomTheme;
    public bool DisplaySpace => !IsCustomizing && IsSpaceTheme;
    public string DisplayTitle => UiText.Get((studioPage ?? Page) switch
    {
        FilterAll => "AllSchedules", FilterUpcoming => "UpcomingSchedules", FilterPast => "History",
        var name => name
    });

    internal void Display(LayoutPage? target)
    {
        studioPage = target switch
        {
            LayoutPage.Home => FilterAll, LayoutPage.Upcoming => FilterUpcoming,
            LayoutPage.History => FilterPast, LayoutPage.Settings => "Settings", LayoutPage.About => "About",
            _ => null
        };
        NotifyDisplay();
    }

    void NotifyDisplay()
    {
        OnPropertyChanged(nameof(DisplayTitle));
        OnPropertyChanged(nameof(DisplaySchedules));
        OnPropertyChanged(nameof(DisplaySettings));
        OnPropertyChanged(nameof(ShowWakeSettingsFallback));
        OnPropertyChanged(nameof(DisplayAbout));
        OnPropertyChanged(nameof(DisplayAdvanced));
        OnPropertyChanged(nameof(DisplayHome));
        OnPropertyChanged(nameof(DisplayUpcoming));
        OnPropertyChanged(nameof(DisplayHistory));
    }

    void NotifyAppearance()
    {
        OnPropertyChanged(nameof(DisplaySystem));
        OnPropertyChanged(nameof(DisplayLight));
        OnPropertyChanged(nameof(DisplayDark));
        OnPropertyChanged(nameof(DisplayCustom));
        OnPropertyChanged(nameof(DisplaySpace));
    }

    partial void OnStudioChanged(EditSession? value)
    {
        if (value is null) Display(null);
        NotifyAppearance();
    }

    [ObservableProperty, NotifyPropertyChangedFor(nameof(IsCustomizing),
        nameof(IsBlocked), nameof(ShowNotification))]
    EditSession? studio;
    [ObservableProperty] bool showUnsaved;
    [ObservableProperty] string? studioError;

    [RelayCommand]
    void Customize()
    {
        if (IsBlocked) return;
        // Advanced settings have no editable layout. Open the nearest editable page.
        if (IsAdvanced) Navigate("Settings");
        Dismiss();
        StudioError = null;
        var start = services.Settings.CustomThemeId is null && !IsCustomTheme
            ? ThemeProfile.Default with { BaseTheme = IsSpaceTheme ? ThemeChoice.Dark : SelectedTheme } : SavedTheme;
        Studio = new EditSession(start);
    }

    public void RequestExitStudio(Action? next = null)
    {
        if (Studio is null) { next?.Invoke(); return; }
        if (ShowUnsaved) return;
        Studio.FlushPending();
        afterStudio = next;
        if (Studio.Dirty) ShowUnsaved = true;
        else FinishStudio();
    }

    [RelayCommand]
    void CancelStudio() => RequestExitStudio();

    [RelayCommand]
    void KeepEditing()
    {
        afterStudio = null;
        ShowUnsaved = false;
    }

    [RelayCommand]
    void DiscardStudio() => FinishStudio();

    [RelayCommand]
    void ApplyStudio()
    {
        if (Studio is not { } session) return;
        session.FlushPending();
        var profile = session.Draft.Normalize();
        try { ThemeStore.Commit(services, profile); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or
            System.Text.Json.JsonException or NotSupportedException)
        {
            KeepEditing();
            StudioError = UiText.Format("SettingsError", ex.Message);
            return;
        }

        // Both the active theme and its revision have been persisted in the same settings update.
        SavedTheme = profile;
        if (IsCustomTheme)
        {
            Appearance.Apply(profile.BaseTheme);
            OnPropertyChanged(nameof(ActiveProfile));
        }
        else
            RestoreSettings(() => SelectedTheme = ThemeChoice.Custom);
        session.Applied = true;
        var target = afterStudio is null ? studioPage : null;
        Notice = UiText.Get("ThemeApplied");
        FinishStudio();
        if (target is not null && Page != target) Navigate(target);
    }

    void FinishStudio()
    {
        var next = afterStudio;
        afterStudio = null;
        ShowUnsaved = false;
        StudioError = null;
        Studio = null;
        next?.Invoke();
    }
}
