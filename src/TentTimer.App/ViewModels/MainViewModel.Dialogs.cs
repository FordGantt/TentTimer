using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

public sealed partial class MainViewModel
{
    [ObservableProperty, NotifyPropertyChangedFor(nameof(IsDialogOpen), nameof(IsBlocked), nameof(ShowDialogWakeAlert),
        nameof(ShowWakeDiagnostics), nameof(ShowStandbyInGuide))]
    Confirmation? dialog;

    public bool IsDialogOpen => Dialog is not null;
    public bool IsBlocked => IsDialogOpen || IsEditorOpen || IsCustomizing;

    [RelayCommand]
    void CloseDialog() => Dialog = null;

    [RelayCommand]
    void ShowDryInfo() => Dialog = new(UiText.Get("DryHeading"), UiText.Get("DryBanner"), UiText.Get("GotIt"));

    [RelayCommand]
    void Delete(EntryRow row)
    {
        if (IsBlocked) return;
        Dialog = new(UiText.Get(row.IsPast ? "DeleteHistoryTitle" : "DeleteTitle"),
            UiText.Format("DeleteHint", row.Name), UiText.Get("Delete"), () =>
            {
                if (row.IsPast) services.Schedules.RemovePast(row.Entry);
                else if (row.Entry.Schedule is { } s) services.Schedules.Remove(s.Id);
                Notice = UiText.Format("Deleted", row.Name);
            });
    }

    [RelayCommand]
    void ClearPast()
    {
        if (IsBlocked || PastCount == 0) return;
        Dialog = new(UiText.Get("ClearHistoryTitle"), UiText.Get("ClearHistoryHint"), UiText.Get("ClearPast"), () =>
        {
            services.Schedules.ClearPast();
            Notice = UiText.Get("PastCleared");
        });
    }

    [RelayCommand]
    void SaveOrdinaryAction()
    {
        if (Dialog?.SaveNormally is not { } save) return;
        CloseDialog();
        save();
    }

    [RelayCommand]
    void Confirm()
    {
        var prompt = Dialog;
        CloseDialog();
        if (prompt?.IsWakeGuide == true)
        {
            AcknowledgeWakeGuide();
            return;
        }
        if (prompt?.Accept is not { } action) return;
        if (prompt.IsDiscardEditor || prompt.IsPowerChoice) { action(); return; }
        Dismiss();
        try
        {
            action();
        }
        catch (Exception e)
        {
            services.Log.Write($"Delete failed: {e}");
            Error = UiText.Format("DeleteError", e.Message);
        }
        Refresh();
    }
}

public sealed record Confirmation(string Title, string Message, string Label, Action? Accept = null)
{
    public Action? SaveNormally { get; init; }
    public string? NormalLabel { get; init; }
    public bool IsPowerChoice => SaveNormally is not null;
    public bool IsWakeGuide { get; init; }
    public bool IsDiscardEditor { get; init; }
    public string DismissLabel => UiText.Get(IsDiscardEditor ? "KeepEditing" : "Cancel");
    public bool IsDestructive => Accept is not null;
}
