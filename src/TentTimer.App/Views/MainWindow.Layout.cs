using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Styling;
using Avalonia.Threading;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;

namespace TentTimer.App.Views;

public partial class MainWindow
{
    LayoutPage draftContent;
    LayoutPage? draftTarget;
    Dictionary<ScrollViewer, Vector>? initialScroll;

    // Use a single in-window menu. Its contents can be edited with the same
    // clipping and coordinates as a normal menu, even on a 420 DIP window.
    void WireCompactMenu()
    {
        MenuButton.Click += (_, _) =>
        {
            if (model?.IsBlocked != false) return;
            CompactMenu.IsVisible = true;
            CompactNav.NavigationScroll.ScrollToHome();
            // The first item in tab order may be far below the visible area in a
            // free layout. Do not scroll to it until the user actually presses Tab.
            NavigationCard.Focus();
        };
        WireScrim(CompactMenu, () => studio is null && CompactMenu.IsVisible, CloseCompactMenu);
        CompactNav.AddHandler(Button.ClickEvent, (_, _) => CloseCompactMenu());
        Deactivated += (_, _) => CloseCompactMenu();
    }

    // Keep the whole press/release gesture on the scrim. A drag that began
    // on a field, or was released over a panel, must not dismiss or click through.
    static void WireScrim(Grid layer, Func<bool> canDismiss, Action dismiss, Grid? inset = null)
    {
        bool Background(object? hit) => hit == layer || hit is not null && hit == inset;
        layer.PointerPressed += (_, e) =>
        {
            if (!canDismiss() || !Background(e.Source) || !e.GetCurrentPoint(layer).Properties.IsLeftButtonPressed) return;
            e.Pointer.Capture(layer);
            e.Handled = true;
        };
        layer.PointerReleased += (_, e) =>
        {
            if (e.Pointer.Captured != layer || e.InitialPressMouseButton != MouseButton.Left) return;
            e.Handled = true;
            e.Pointer.Capture(null);
            if (canDismiss() && Background(layer.InputHitTest(e.GetPosition(layer)))) dismiss();
        };
    }

    void CloseCompactMenu()
    {
        if (studio is not null || !CompactMenu.IsVisible) return;
        CompactMenu.IsVisible = false;
        if (MenuButton.IsEffectivelyVisible && model?.IsBlocked != true) MenuButton.Focus();
    }

    // The scene never changes parents or size. The studio is a transparent sibling,
    // with hit targets mapped to the controls below it after each layout pass.
    void BeginDraft()
    {
        initialScroll = ScrollPositions();
        draftContent = CurrentPage;
        SceneGuard.Guard(true);
        ActiveWallpaper.IsVisible = false;
        PreviewWallpaper.IsVisible = true;
    }

    Dictionary<ScrollViewer, Vector> ScrollPositions()
    {
        // A page can be opened and edited before its templates have had a render pass.
        // Keep the named viewports even when the template is not in the visual tree yet.
        ScrollViewer[] primary = [BoardScroll, Preferences.SettingsScroll, (ScrollViewer)InfoPage.Content!,
            SideNavigation.NavigationScroll, CompactNav.NavigationScroll, Editor.EditorScroll, Schedules.EmptyQuickActions];
        return primary.Concat(Scene.GetVisualDescendants().OfType<ScrollViewer>()
            .Where(s => s.IsEffectivelyVisible)).Distinct().ToDictionary(s => s, s => s.Offset);
    }

    void EndDraft(bool applied)
    {
        var offsets = applied ? ScrollPositions() : initialScroll;
        initialScroll = null;
        CompactMenu.IsVisible = false;
        draftTarget = null;
        SceneTheme.RequestedThemeVariant = ThemeVariant.Default;
        PreviewWallpaper.IsVisible = false;
        PreviewWallpaper.Settings = new();
        ActiveWallpaper.IsVisible = true;
        Schedules.ClearValue(DataContextProperty);
        SceneGuard.Guard(false);
        ApplyProfile();
        // The view model completes navigation after the studio closes. Restore only
        // viewports that are still mounted once that layout has settled.
        Dispatcher.UIThread.Post(() =>
        {
            if (studio is not null || offsets is null) return;
            foreach (var (scroll, offset) in offsets)
                if (scroll.IsAttachedToVisualTree()) scroll.Offset = offset;
        }, DispatcherPriority.Loaded);
    }

    internal void UpdateModal()
    {
        var peek = studio?.WallpaperAlone == true;
        Shell.IsVisible = !peek;
        if (draftTarget is not null)
            CompactMenu.IsVisible = !peek && draftTarget == LayoutPage.Navigation && Classes.Contains("phone");
        else if (model?.IsBlocked == true) CloseCompactMenu();
        var showSheet = draftTarget == LayoutPage.Editor;
        SheetHost.IsVisible = !peek && (showSheet || model?.IsEditorOpen == true);
        var blocked = model is { IsDialogOpen: true } or { IsEditorClosing: true };
        SheetHost.IsHitTestVisible = !blocked;
        KeyboardNavigation.SetTabNavigation(SheetHost,
            blocked ? KeyboardNavigationMode.None : KeyboardNavigationMode.Continue);
        ModalLayer.IsVisible = SheetHost.IsVisible || model?.IsDialogOpen == true;
        // Restore opacity/position only after the outgoing sheet has left the visible tree.
        if (model?.IsEditorOpen != true) sheetMotion.Reset(showSheet);
        TintBackground();
    }

    internal StudioSite RenderDraft(ThemeProfile profile, LayoutPage target, bool forceModules = false)
    {
        var changed = draftTarget != target;
        draftTarget = target;
        if (target is not (LayoutPage.Editor or LayoutPage.Navigation)) draftContent = target;
        if (changed)
        {
            model!.Display(draftContent);
            if (model.DisplaySchedules && draftContent != CurrentPage)
                Schedules.DataContext = model.PreviewSchedule(draftContent);
            else Schedules.ClearValue(DataContextProperty);
        }

        var navOffset = SideNavigation.NavigationScroll.Offset;
        var phoneOffset = CompactNav.NavigationScroll.Offset;
        SideNavigation.ApplyLayout(profile);
        CompactNav.ApplyLayout(profile);
        SideNavigation.NavigationScroll.Offset = navOffset;
        CompactNav.NavigationScroll.Offset = phoneOffset;
        Editor.ApplyLayout(profile);
        ApplyCreateVisibility(profile);
        ShowContent(profile, draftContent, true, forceModules && target == draftContent,
            changed && target == draftContent && draftContent != CurrentPage);
        UpdateModal();

        if (target == LayoutPage.Navigation)
        {
            var bar = CompactMenu.IsVisible ? CompactNav : SideNavigation;
            return !forceModules && profile.IsOriginal(target)
                ? new(bar, bar, bar.NavigationScroll, s => bar.Module(s.Id))
                : new(bar.NavigationItems, bar.NavigationScroll, bar.NavigationScroll,
                    s => bar.Module(s.Id), s => bar.Block(s.Id));
        }
        if (target == LayoutPage.Editor)
            return new(Editor.Fields, Editor.EditorScroll, Editor.EditorScroll, s => Editor.Field(s.Id));
        if (BoardScroll.IsVisible)
            return new(LiveBoard, BoardScroll, BoardScroll, s => LiveBoard.Find(s.Id), s => LiveBoard.Block(s));
        if (target is LayoutPage.Settings or LayoutPage.About)
        {
            UserControl view = target == LayoutPage.Settings ? Preferences : InfoPage;
            var scroll = (ScrollViewer)view.Content!;
            return new((Control)scroll.Content!, scroll, scroll, s => view.FindControl<Control>(ModuleFactory.NativeName(s)));
        }
        return new(Schedules, Schedules, null, ScheduleControl);
    }

    Control? ScheduleControl(ModuleSlot slot)
    {
        var kind = LayoutRegistry.Get(slot.Id).Kind;
        return kind switch
        {
            "clock" => Schedules.ClockModule,
            "clear" => Schedules.ClearHistoryButton,
            "filter" => Schedules.ActionFilter,
            "schedules" => Schedules.EmptyQuickActions.IsEffectivelyVisible ? Schedules.EmptySchedules : Schedules.ScheduleModule,
            _ => Schedules.QuickChoices.GetVisualDescendants().OfType<Button>()
                .FirstOrDefault(b => b.CommandParameter is ActionStyle a &&
                    kind.Equals($"quick.{a.Action}", StringComparison.OrdinalIgnoreCase))
        };
    }
}

/// <summary>The existing page, its clipping viewport and its editable controls.</summary>
internal sealed record StudioSite(Control Surface, Control Viewport, ScrollViewer? Scroll,
    Func<ModuleSlot, Control?> Find, Func<ModuleSlot, Control?>? Block = null)
{
    public double Height => Surface switch
    {
        ModuleBoard b => b.Viewport.Height,
        FieldCanvas f => f.Viewport.Height,
        _ => Viewport.Bounds.Height
    };

    public double ContentHeight(ModuleSlot slot, double width) => Surface switch
    {
        ModuleBoard b => b.ContentHeight(slot, width),
        FieldCanvas f => f.ContentHeight(slot, width),
        _ => 0
    };

    public void Project(IReadOnlyDictionary<string, Rect>? boxes, double height)
    {
        if (Surface is ModuleBoard b) b.Project(boxes, height);
        if (Surface is FieldCanvas f) f.Project(boxes, height);
    }
}
