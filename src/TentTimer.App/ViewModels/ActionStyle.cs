using CommunityToolkit.Mvvm.ComponentModel;
using TentTimer.Core;

namespace TentTimer.App.ViewModels;

/// <summary>The picker and schedule rows share a stable selection when the language changes.</summary>
public sealed class ActionStyle(PowerAction action) : ObservableObject
{
    public PowerAction Action => action;
    public string Label => UiText.ActionName(Action);
    public bool IsWake => Action == PowerAction.Wake;
    public bool IsSleep => Action == PowerAction.Sleep;
    public bool IsRestart => Action == PowerAction.Restart;
    public bool IsShutdown => Action == PowerAction.Shutdown;
    public void RefreshLanguage() => OnPropertyChanged(nameof(Label));

    public static readonly IReadOnlyList<ActionStyle> All =
        [new(PowerAction.Wake), new(PowerAction.Sleep), new(PowerAction.Restart), new(PowerAction.Shutdown)];

    public static ActionStyle Of(PowerAction action) => All.First(style => style.Action == action);
}
