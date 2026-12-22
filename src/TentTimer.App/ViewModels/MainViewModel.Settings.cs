using System.Diagnostics;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

public sealed partial class MainViewModel
{
    [ObservableProperty, NotifyPropertyChangedFor(nameof(IsSystemTheme), nameof(IsLightTheme), nameof(IsDarkTheme), nameof(IsCustomTheme),
        nameof(ActiveProfile), nameof(ShowWakeSettingsFallback))]
    ThemeChoice selectedTheme;

    public bool IsSystemTheme => SelectedTheme == ThemeChoice.System;
    public bool IsLightTheme => SelectedTheme == ThemeChoice.Light;
    public bool IsDarkTheme => SelectedTheme == ThemeChoice.Dark;

    [RelayCommand]
    void ChooseTheme(string theme)
    {
        var choice = Appearance.Read(theme);
        if (choice == ThemeChoice.Custom) Customize();
        else RequestExitStudio(() => SelectedTheme = choice);
    }

    partial void OnSelectedThemeChanged(ThemeChoice value)
    {
        NotifyAppearance();
        Appearance.Apply(value == ThemeChoice.Custom ? SavedTheme.BaseTheme : value);
        SaveSetting(services.Settings with { Theme = value.ToString() });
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
            loadingSettings = true;
            try { SettingModernStandby = services.Settings.UseModernStandby; }
            finally { loadingSettings = false; }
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

    void LoadSettings()
    {
        loadingSettings = true;
        SettingDryRun = services.Settings.DryRun;
        SettingModernStandby = services.Settings.UseModernStandby;
        SettingReminderSeconds = services.Settings.ReminderSeconds;
        SettingCheckForUpdates = services.Settings.CheckForUpdates;
        SettingStartAtLogin = services.LoginItem?.IsEnabled == true;
        // A zero threshold in an older JSON file disables prompts even if its flag is true.
        SettingPauseForActiveUse = services.Settings.PauseForActiveUse && services.Settings.IdleThresholdSeconds > 0;
        SettingIdleSeconds = services.Settings.IdleThresholdSeconds > 0
            ? services.Settings.IdleThresholdSeconds : new AppSettings().IdleThresholdSeconds;
        loadingSettings = false;
    }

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
        if (value && SettingCheckForUpdates && !loadingSettings) _ = Updater.CheckAsync();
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
            loadingSettings = true;
            SettingStartAtLogin = !value;
            loadingSettings = false;
            Error = UiText.Format("LoginError", e.Message);
        }
    }

    // Persist one setting at a time. Changing appearance must never rewrite unrelated power choices.
    void SaveSetting(AppSettings next)
    {
        if (loadingSettings || TrySave(next)) return;
        LoadSettings();
        loadingSettings = true;
        SelectedTheme = Appearance.Read(services.Settings.Theme);
        loadingSettings = false;
    }

    bool TrySave(AppSettings settings)
    {
        try
        {
            services.SaveSettings(settings);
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
