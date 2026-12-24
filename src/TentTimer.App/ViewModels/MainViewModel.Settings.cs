using System.Diagnostics;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

public sealed partial class MainViewModel
{
    ThemeChoice selectedTheme;
    public ThemeChoice SelectedTheme
    {
        get => selectedTheme;
        set
        {
            if (value == selectedTheme || value == ThemeChoice.Space && !IsSpaceUnlocked) return;
            if (!loadingSettings && !TrySave(services.Settings with { Theme = value.ToString() })) return;
            SetProperty(ref selectedTheme, value);
            NotifyAppearance();
            Appearance.Apply(value == ThemeChoice.Custom ? SavedTheme.BaseTheme : value);
            OnPropertyChanged(nameof(IsSystemTheme));
            OnPropertyChanged(nameof(IsLightTheme));
            OnPropertyChanged(nameof(IsDarkTheme));
            OnPropertyChanged(nameof(IsCustomTheme));
            OnPropertyChanged(nameof(IsSpaceTheme));
            OnPropertyChanged(nameof(ActiveProfile));
            OnPropertyChanged(nameof(ShowWakeSettingsFallback));
        }
    }

    public bool IsSystemTheme => SelectedTheme == ThemeChoice.System;
    public bool IsLightTheme => SelectedTheme == ThemeChoice.Light;
    public bool IsDarkTheme => SelectedTheme == ThemeChoice.Dark;
    public bool IsSpaceTheme => SelectedTheme == ThemeChoice.Space;
    public bool IsSpaceUnlocked => services.Settings.SpaceUnlocked;

    internal bool UnlockSpace()
    {
        if (IsSpaceUnlocked) return true;
        if (!IsAbout || IsBlocked) return false;
        // A previously rejected "Space" preference must not activate itself on the next launch.
        if (!TrySave(services.Settings with { SpaceUnlocked = true, Theme = SelectedTheme.ToString() })) return false;
        OnPropertyChanged(nameof(IsSpaceUnlocked));
        return true;
    }

    [RelayCommand]
    void ChooseTheme(string theme)
    {
        var choice = Appearance.Read(theme);
        if (choice == ThemeChoice.Space && !IsSpaceUnlocked) return;
        if (choice == ThemeChoice.Custom) Customize();
        else RequestExitStudio(() => SelectedTheme = choice);
    }

    public bool CanStartAtLogin => services.LoginItem is not null;

    [ObservableProperty, NotifyPropertyChangedFor(nameof(ModeExplanation))]
    bool settingDryRun;
    public string ModeExplanation => UiText.Get(SettingDryRun ? "DryHelp" : "DryOff");
    [ObservableProperty] bool settingPauseForActiveUse;
    [ObservableProperty, NotifyPropertyChangedFor(nameof(ModernStandbyExplanation))]
    bool settingModernStandby;

    public bool ShowModernStandby => OperatingSystem.IsWindows() && SleepPolicy.SupportsModernStandby(wakeCapabilities);
    public string ModernStandbyExplanation => UiText.Get(SettingModernStandby ? "ModernStandbyOn" :
        wakeCapabilities.Hibernate ? "ModernStandbyOff" : "NoHibernate");

    partial void OnSettingModernStandbyChanged(bool value)
    {
        if (loadingSettings) return;
        if (!ShowModernStandby || IsCustomizing)
        {
            RestoreSettings(() => SettingModernStandby = services.Settings.UseModernStandby);
            return;
        }
        SaveSetting(services.Settings with { UseModernStandby = value });
        NotifyWakeStatus();
        if (Dialog?.IsWakeGuide == true) OpenWakeGuide();
    }

    [ObservableProperty] decimal settingIdleSeconds;
    public static decimal MaxReminderSeconds => PowerReminder.MaxSeconds;
    [ObservableProperty] decimal settingReminderSeconds;
    [ObservableProperty] bool settingCheckForUpdates;
    [ObservableProperty] bool settingStartAtLogin;

    // Restoring saved values must not write them back, even if another binding fires.
    void RestoreSettings(Action restore)
    {
        var loading = loadingSettings;
        loadingSettings = true;
        try { restore(); }
        finally { loadingSettings = loading; }
    }

    void LoadSettings() => RestoreSettings(() =>
    {
        var settings = services.Settings;
        SettingDryRun = settings.DryRun;
        SettingModernStandby = settings.UseModernStandby;
        SettingReminderSeconds = settings.ReminderSeconds;
        SettingCheckForUpdates = settings.CheckForUpdates;
        SettingStartAtLogin = services.LoginItem?.IsEnabled == true;
        // A zero threshold in an older JSON file disables prompts even if its flag is true.
        SettingPauseForActiveUse = settings.PauseForActiveUse && settings.IdleThresholdSeconds > 0;
        SettingIdleSeconds = settings.IdleThresholdSeconds > 0
            ? settings.IdleThresholdSeconds : new AppSettings().IdleThresholdSeconds;
    });

    partial void OnSettingDryRunChanged(bool value) =>
        SaveSetting(services.Settings with { DryRun = value });

    partial void OnSettingPauseForActiveUseChanged(bool value) =>
        SaveSetting(services.Settings with
        {
            PauseForActiveUse = value,
            IdleThresholdSeconds = (int)Math.Clamp(SettingIdleSeconds, 1, int.MaxValue),
        });

    partial void OnSettingIdleSecondsChanged(decimal value) =>
        SaveSetting(services.Settings with { IdleThresholdSeconds = (int)Math.Clamp(value, 1, int.MaxValue) });

    partial void OnSettingReminderSecondsChanged(decimal value) =>
        SaveSetting(services.Settings with { ReminderSeconds = (int)Math.Clamp(value, 0, PowerReminder.MaxSeconds) });

    partial void OnSettingCheckForUpdatesChanged(bool value)
    {
        SaveSetting(services.Settings with { CheckForUpdates = value });
        if (!loadingSettings && value == SettingCheckForUpdates) _ = Updater.SetAutomaticAsync(value);
    }

    partial void OnSettingStartAtLoginChanged(bool value)
    {
        if (loadingSettings) return;
        try
        {
            services.LoginItem?.SetEnabled(value);
        }
        catch (Exception e)
        {
            services.Log.Write($"Start at sign-in failed: {e}");
            RestoreSettings(() => SettingStartAtLogin = !value);
            Error = UiText.Format("LoginError", e.Message);
        }
    }

    // Persist one setting at a time. Changing appearance must never rewrite unrelated power choices.
    void SaveSetting(AppSettings next)
    {
        if (loadingSettings || TrySave(next)) return;
        LoadSettings();
        RestoreSettings(() => SelectedTheme = Appearance.FromSettings(services.Settings));
    }

    bool TrySave(AppSettings settings)
    {
        try
        {
#if !WINDOWS
            bool review = OperatingSystem.IsMacOS() &&
                Platform.Mac.AuthorizedMacScheduler.PolicyChanged(services.Settings, settings) &&
                services.Schedules.All().Any(s => s.Enabled);
#endif
            services.SaveSettings(settings);
#if !WINDOWS
            if (review) Error = UiText.Get("ScheduleReview");
#endif
            return true;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            Error = UiText.Format("SettingsError", error.Message);
            return false;
        }
    }

    [RelayCommand]
    Task CheckForUpdates() => Updater.CheckAsync();

    [RelayCommand]
    void RestartToUpdate() => RequestExitStudio(Updater.RestartNow);

    [RelayCommand]
    void OpenDataFolder() => Open(services.DataDirectory);

    [RelayCommand]
    void OpenProject() => Open(AppInfo.ReleaseRepository);

    [RelayCommand]
    void OpenAttribution() => Open(AppInfo.AttributionPath);

    [RelayCommand]
    void ReportBug() => Open(AppInfo.BugReportUrl);

    void Open(string target)
    {
        try { Process.Start(new ProcessStartInfo(target) { UseShellExecute = true }); }
        catch (Exception error) when (error is System.ComponentModel.Win32Exception or InvalidOperationException or IOException)
        {
            Error = UiText.Format("OpenError", error.Message);
        }
    }
}
