using Avalonia.Automation.Peers;
using Avalonia.Controls;
using Avalonia.Input;

namespace TentTimer.App.Views;

/// <summary>Keep the real controls at their natural size and colour, but expose only
/// the editing handles to pointers, focus navigation and automation during editing.</summary>
internal sealed class SceneGuard : Decorator
{
    internal bool Guarded { get; private set; }

    internal void Guard(bool active)
    {
        Guarded = active;
        IsHitTestVisible = !active;
        KeyboardNavigation.SetTabNavigation(this, active ? KeyboardNavigationMode.None : KeyboardNavigationMode.Continue);
        if (ControlAutomationPeer.FromElement(this) is Peer peer) peer.Refresh();
    }

    protected override AutomationPeer OnCreateAutomationPeer() => new Peer(this);

    sealed class Peer(SceneGuard owner) : ControlAutomationPeer(owner)
    {
        protected override IReadOnlyList<AutomationPeer> GetChildrenCore() =>
            owner.Guarded ? [] : base.GetChildrenCore() ?? [];
        internal void Refresh() => InvalidateChildren();
    }
}
