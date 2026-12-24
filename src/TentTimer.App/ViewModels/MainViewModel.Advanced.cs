using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using TentTimer.App.Advanced;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

public sealed partial class MainViewModel
{
    internal AppServices Runtime => services;
    internal Func<Guid?, Task<PresetChoice?>>? ChoosePreset { get; set; }

    [ObservableProperty]
    Guid? boundPreset;

    [ObservableProperty] string presetCaption = "";
    public bool IsWakeAction => SelectedAction.Action == PowerAction.Wake;

    [RelayCommand]
    void OpenAdvanced()
    {
        if (IsBlocked) return;
        Dismiss();
        Page = "Advanced";
    }

    [RelayCommand]
    async Task SelectWakePreset()
    {
        bool EditingWake() => IsEditorOpen && IsWakeAction && !IsCustomizing && !IsEditorClosing && !IsDialogOpen;
        if (!EditingWake() || ChoosePreset is not { } choose) return;
        var choice = await choose(BoundPreset);
        if (!EditingWake() || ChoosePreset != choose) return;
        if (choice is not null) BoundPreset = choice.Id;
        RefreshPresetCaption();
    }

    partial void OnBoundPresetChanged(Guid? value) => RefreshPresetCaption();

    internal void RefreshPresetCaption()
    {
        if (BoundPreset is not { } id) { PresetCaption = Words.Get("Adv.Unbound"); return; }
        try
        {
            var config = AutomationFeature.Store(services).Load();
            var selected = config.Presets.FirstOrDefault(p => p.Id == id);
            PresetCaption = selected is null ? Words.Get("Adv.Missing") :
                selected.RequiresReview ? Words.Get("PresetReview") :
                config.Options.WakeEnabled ? selected.Name : selected.Name + " · " + Words.Get("Adv.DisabledPreset");
        }
        catch (Exception e) when (AutomationFeature.StorageError(e)) { PresetCaption = Words.Get("ConfigInvalid"); }
    }
}

internal sealed record PresetChoice(Guid? Id);
