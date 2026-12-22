using CommunityToolkit.Mvvm.Input;
using TentTimer.App.Personalization;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

public sealed partial class MainViewModel
{
    PowerCapabilities wakeCapabilities;
    bool checkedExistingWake;
    WakeHealth diagnosis = WakeHealth.Empty;
#if WINDOWS
    bool stopUpdates;
#endif
    string? wakeHistoryWarning;

    // Persistent warnings describe current restrictions only. Routine advice is always
    // available from the guide regardless of whether its introduction was acknowledged.
    WakeAssessment WakeStatus => WakeAdvisor.Assess(wakeCapabilities, ShowModernStandby && SettingModernStandby);
    public bool ShowStandbyInGuide => Dialog?.IsWakeGuide == true && ShowModernStandby && ShowWakeSettingsFallback;
    public IReadOnlyList<string> WakeNotes
    {
        get
        {
            var notes = WakeStatus.Warnings.ToList();
            if (wakeHistoryWarning is not null) notes.Add(UiText.Get(wakeHistoryWarning));
            if (diagnosis.RegistrationProblem) notes.Add(UiText.Get("WakeRepairFailed"));
            if (diagnosis.Backup is ResumeRequest.Failed or ResumeRequest.Unsupported)
                notes.Add(UiText.Get("WakeBackupFailed"));
            if (diagnosis.Evidence == TimerEvidence.NotListed) notes.Add(UiText.Get("WakeUnlisted"));
            return notes;
        }
    }

    public bool ShowWakeDiagnostics => Dialog?.IsWakeGuide == true && diagnosis.Next.HasValue;
    public string WakeScheduleLabel => diagnosis.Next is { } slot
        ? UiText.Format("WakePlanned", slot.Due.ToLocalTime().ToString("g", UiText.Culture)) : "";
    public string WakeDiagnostics
    {
        get
        {
            var lines = new List<string>();
            if (diagnosis.Registration == RegistrationState.Ready) lines.Add(UiText.Get("WakeRegistered"));
            if (diagnosis.Evidence == TimerEvidence.Listed) lines.Add(UiText.Get("WakeListed"));
            if (diagnosis.Evidence == TimerEvidence.AccessRequired) lines.Add(UiText.Get("WakeAccess"));
            if (diagnosis.Evidence == TimerEvidence.Unavailable) lines.Add(UiText.Get("WakeCheckUnavailable"));
            if (diagnosis.Backup == ResumeRequest.Accepted) lines.Add(UiText.Get("WakeBackup"));
            return string.Join(Environment.NewLine, lines);
        }
    }

    internal void SetWakeHealth(WakeHealth health)
    {
        if (diagnosis == health) return;
        diagnosis = health;
        NotifyWakeStatus();
    }

#if WINDOWS
    void OnWakeHealthChanged() => Avalonia.Threading.Dispatcher.UIThread.Post(() =>
    {
        if (stopUpdates || services.ScheduleMonitor is not { } monitor) return;
        SetWakeHealth(monitor.Health);
        RefreshWakeStatus();
        if (!IsCustomizing) Refresh();
    });
#endif
    public bool HasWakeNotes => WakeNotes.Count > 0;
    public string WakeMessage => string.Join(Environment.NewLine, WakeNotes);
    public string WakeTitle => UiText.Get(WakeNotes.Count switch
    {
        0 => "WakeInfo",
        1 when wakeHistoryWarning is not null => "LastWake",
        _ => "WakeLimited",
    });
    public bool ShowWakeSettingsFallback => DisplaySettings &&
        !ActiveProfile.Modules.Any(s => s.Id == "wakeInfo" && s.Page == LayoutPage.Settings && !s.Hidden);
    public bool ShowDialogWakeAlert => Dialog?.IsWakeGuide == true && HasWakeNotes;

    internal void WakeWindowActivated()
    {
        if (!OperatingSystem.IsWindows() || IsCustomizing) return;
        RefreshWakeStatus();
        var guide = services.WakeGuide;
        if (guide.Acknowledged || guide.Offered || !wakeCapabilities.TimersEnabled || IsBlocked) return;

        // Existing installations with an upcoming wake should get the same introduction.
        // An empty first launch with timers already on provides no evidence of user intent.
        var checkPlans = !checkedExistingWake;
        checkedExistingWake = true;
        if (guide.PreviouslyDisabled || checkPlans && services.Schedules.HasPendingWake) OfferWakeGuide();
    }

    void RefreshWakeStatus()
    {
        if (!OperatingSystem.IsWindows() || IsCustomizing) return;
        PowerCapabilities updated;
        try { updated = services.WakeProbe?.Probe() ?? services.Capabilities; }
        catch (Exception e) when (e is UnauthorizedAccessException or IOException or System.ComponentModel.Win32Exception
            or System.Security.SecurityException)
        {
            updated = wakeCapabilities with { WakeTimersKnown = false, SleepSupportKnown = false, SupplyKnown = false };
        }
        if (updated.WakeTimersKnown && !updated.TimersEnabled) services.WakeGuide.ObserveDisabled();
        if (updated == wakeCapabilities) return;
        wakeCapabilities = updated;
        NotifyWakeStatus();
    }

    void NotifyWakeStatus()
    {
        OnPropertyChanged(nameof(ShowModernStandby));
        OnPropertyChanged(nameof(ModernStandbyExplanation));
        OnPropertyChanged(nameof(ShowStandbyInGuide));
        OnPropertyChanged(nameof(ShowWakeDiagnostics));
        OnPropertyChanged(nameof(WakeScheduleLabel));
        OnPropertyChanged(nameof(WakeDiagnostics));
        OnPropertyChanged(nameof(WakeNotes));
        OnPropertyChanged(nameof(HasWakeNotes));
        OnPropertyChanged(nameof(WakeMessage));
        OnPropertyChanged(nameof(WakeTitle));
        OnPropertyChanged(nameof(ShowWakeWarning));
        OnPropertyChanged(nameof(ShowDialogWakeAlert));
    }

    void WakeActivated(Schedule schedule)
    {
        if (!OperatingSystem.IsWindows() || schedule is not { Action: PowerAction.Wake, Enabled: true }) return;
        RefreshWakeStatus();
        OfferWakeGuide();
    }

    void OfferWakeGuide()
    {
        var guide = services.WakeGuide;
        if (guide.Acknowledged || guide.Offered || IsBlocked) return;
        guide.Offer(wakeCapabilities.TimersEnabled);
        OpenWakeGuide();
    }

    [RelayCommand]
    void ShowWakeInfo()
    {
        if (IsCustomizing || IsDialogOpen) return;
        RefreshWakeStatus();
        OpenWakeGuide();
    }

    void OpenWakeGuide()
    {
        List<string> notes = [UiText.Get("WakeScope")];
        if (OperatingSystem.IsWindows()) notes.Add(UiText.Get("WakeTimerHelp"));
        notes.AddRange(WakeStatus.Guidance);
        Dialog = new(UiText.Get("WakeTimers"), string.Join(Environment.NewLine + Environment.NewLine, notes),
            UiText.Get("GotIt")) { IsWakeGuide = true };
    }

    [RelayCommand]
    void ShowWakeAlert()
    {
        if (!IsBlocked && HasWakeNotes) Dialog = new(WakeTitle, WakeMessage, UiText.Get("GotIt"));
    }

    void AcknowledgeWakeGuide()
    {
        try { services.WakeGuide.Acknowledge(); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            Error = UiText.Format("SettingsError", e.Message);
        }
    }
}
