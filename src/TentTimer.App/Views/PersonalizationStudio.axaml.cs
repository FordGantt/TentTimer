using System.Collections.Immutable;
using System.ComponentModel;
using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Platform;
using Avalonia.Styling;
using Avalonia.Threading;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.Core;

namespace TentTimer.App.Views;

public partial class PersonalizationStudio : UserControl
{
    static ImmutableArray<LayoutPage> Pages => LayoutRegistry.Pages;
    static string Title(LayoutPage p) => UiText.Get(LayoutRegistry.PageLabel(p));
    static Geometry? Icon(string key) => Application.Current?.FindResource(key) as Geometry;

    MainViewModel model = null!;
    EditSession session = null!;
    ImmutableArray<ModuleSlot> rendered;
    LayoutPage page;
    LayoutPage[] destinations = [];
    string? selected;
    bool connected, refreshing, preview, collapsed, wallpaperOnly, restoreTools;
    MainWindow owner = null!;
    StudioSite? site;
    internal bool Applied => session.Applied;
    internal bool WallpaperAlone => wallpaperOnly;
    bool EditingNavigation => page == LayoutPage.Navigation;
    bool PinnedInHeader(string? id) => id == "nav.create" && owner.Classes.Contains("phone");
    int tab;
    ModuleSlot? Current => Active.FirstOrDefault(s => s.Id == selected);
    IEnumerable<ModuleSlot> Active => session.Draft.Modules.Where(s => s.Page == page && !s.Hidden);

    public PersonalizationStudio()
    {
        InitializeComponent();
        WirePanel();
        LeaveButton.Flyout!.Opened += (_, _) => LeaveMenu.ScrollToHome();
        LeaveItems.AddHandler(Button.ClickEvent, (_, _) => Dispatcher.UIThread.Post(() => LeaveButton.Flyout?.Hide()));
        WallpaperOnlyButton.Click += (_, _) => Peek(!wallpaperOnly);
        CollapseButton.Click += (_, _) => CollapseTools(!collapsed);
        WireScrolling();
        PageChoice.ItemsSource = Pages.Select(Title).ToArray();
        PageChoice.SelectionChanged += (_, _) =>
        {
            if (!connected || refreshing || PageChoice.SelectedIndex < 0) return;
            ChangePage(Pages[PageChoice.SelectedIndex]);
        };
        Destination.SelectionChanged += (_, _) =>
        {
            if (!connected || refreshing || Current is not { } slot || Destination.SelectedIndex < 0) return;
            if (Destination.SelectedIndex >= destinations.Length) return;
            var to = destinations[Destination.SelectedIndex];
            if (to == page) return;
            var moved = LayoutOperations.Move(session.Draft.Modules, slot.Id, to);
            page = to;
            session.SetModules(moved);
            RevealSelected();
        };
        UndoButton.Click += (_, _) => Undo();
        RedoButton.Click += (_, _) => Redo();
        ResetButton.Click += (_, _) => { session.Reset(); site?.Scroll?.ScrollToHome(); };
        ResetLayoutButton.Click += (_, _) => { session.ResetLayout(); site?.Scroll?.ScrollToHome(); };
        PreviewButton.Click += (_, _) => TogglePreview();
        LayoutTab.Click += (_, _) => ShowTab(0);
        ComponentsTab.Click += (_, _) => ShowTab(1);
        WallpaperTab.Click += (_, _) => ShowTab(2);
        ShowLibraryButton.Click += (_, _) => { CollapseTools(false); ShowTab(1); };
        WireSizes([NarrowButton, MediumButton, WideButton], width: true);
        WireSizes([CompactButton, StandardButton, SpaciousButton], width: false);
        HideButton.Click += (_, _) => HideSelection();
        MoveBeforeButton.Click += (_, _) => Shift(-1);
        MoveAfterButton.Click += (_, _) => Shift(1);
        JoinButton.Click += (_, _) =>
        {
            if (Current is { } slot && NextBlock(slot) is { } next)
                session.SetModules(LayoutOperations.Combine(session.Draft.Modules, slot.Id, next.Id));
        };
        SplitButton.Click += (_, _) =>
        {
            if (Current is { } slot) session.SetModules(LayoutOperations.Split(session.Draft.Modules, slot.Id));
        };
        WireDrag();
        WireFreeLayout();
    }

    internal void Connect(MainViewModel vm, MainWindow window)
    {
        owner = window;
        model = vm;
        page = owner.CurrentPage;
        owner.PreviewWallpaper.StateChanged += WallpaperChanged;
        WallpaperTools.RetryRequested += owner.PreviewWallpaper.Reload;
        LayoutUpdated += Synchronize;
        session = model.Studio!;
        model.PropertyChanged += ObserveExit;
        session.Changed += Refresh;
        session.FlushRequested += CommitPendingCoordinate;
        WallpaperTools.Attach(session);
        connected = true;
        CollapseTools(false);
        ShowTab(0);
        Refresh();
    }

    internal void Disconnect()
    {
        if (!connected) return;
        connected = false;
        LayoutUpdated -= Synchronize;
        owner.PreviewWallpaper.StateChanged -= WallpaperChanged;
        WallpaperTools.RetryRequested -= owner.PreviewWallpaper.Reload;
        ReleasePanel();
        ReleaseScroll();
        AbortDrag();
        session.Changed -= Refresh;
        session.FlushRequested -= CommitPendingCoordinate;
        model.PropertyChanged -= ObserveExit;
        LeaveButton.Flyout?.Hide();
    }

    void ObserveExit(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName != nameof(MainViewModel.ShowUnsaved)) return;
        ReleasePanel();
        ReleaseScroll();
        AbortDrag();
        LeaveButton.Flyout?.Hide();
        Dispatcher.UIThread.Post(FocusEntry, DispatcherPriority.Loaded);
    }

    internal void FocusEntry()
    {
        if (!connected) return;
        if (model.ShowUnsaved) KeepButton.Focus();
        else StudioBack.Focus();
    }

    void WallpaperChanged(object? sender, EventArgs e)
    {
        var image = owner.PreviewWallpaper;
        WallpaperTools.Refresh(image.LoadFailed);
        WallpaperOnlyButton.IsVisible = image.HasImage;
        Actions.Spacing = image.HasImage ? 4 : 10;
        if (wallpaperOnly && !image.HasImage) Peek(false);
    }

    void Peek(bool show)
    {
        wallpaperOnly = show && owner.PreviewWallpaper.HasImage;
        UpdateHandles();
        owner.UpdateModal();
        WallpaperOnlyIcon.Data = Icon(wallpaperOnly ? "Icon.Layout" : "Icon.Image");
        var hint = UiText.Get(wallpaperOnly ? "ShowLayout" : "WallpaperOnly");
        ToolTip.SetTip(WallpaperOnlyButton, hint);
        AutomationProperties.SetName(WallpaperOnlyButton, hint);
    }

    void UpdateHandles()
    {
        var edit = !preview && !wallpaperOnly;
        FreeButton.IsVisible = edit;
        LayoutTools.IsEnabled = Library.IsEnabled = edit;
        Board.IsHitTestVisible = EditingLayer.IsHitTestVisible = edit;
        EditingLayer.IsVisible = edit;
        KeyboardNavigation.SetTabNavigation(EditingLayer, edit ? KeyboardNavigationMode.Continue : KeyboardNavigationMode.None);
        ShowLibraryButton.IsVisible = edit;
    }

    void ChangePage(LayoutPage target)
    {
        AbortDrag();
        Peek(false);
        page = target;
        selected = null;
        RefreshCanvas();
        RefreshInspector();
        site?.Scroll?.ScrollToHome();
        InspectorScroll.ScrollToHome();
    }

    void ShowTab(int index)
    {
        if (index != 2) Peek(false);
        tab = index;
        LayoutTab.Classes.Set("selected", LayoutTools.IsVisible = index == 0);
        ComponentsTab.Classes.Set("selected", Library.IsVisible = index == 1);
        WallpaperTab.Classes.Set("selected", WallpaperTools.IsVisible = index == 2);
        if (preview && index != 2) TogglePreview();
        if (index == 1) BuildLibrary();
        if (index == 0) RefreshCoordinates(true);
        InspectorScroll.ScrollToHome();
    }

    void TogglePreview()
    {
        AbortDrag();
        Peek(false);
        preview = !preview;
        var text = UiText.Get(preview ? "EditMode" : "PreviewMode");
        PreviewButton.Classes.Set("selected", preview);
        ToolTip.SetTip(PreviewButton, text);
        AutomationProperties.SetName(PreviewButton, text);
        PreviewIcon.Data = Icon(preview ? "Icon.Edit" : "Icon.Preview");
        if (preview)
        {
            restoreTools = !collapsed && tab != 2;
            if (restoreTools) CollapseTools(true);
        }
        else if (restoreTools) CollapseTools(false);
        UpdateHandles();
        RefreshMode();
    }

    void Refresh()
    {
        if (!connected) return;
        var draft = session.Draft;
        owner.SceneTheme.RequestedThemeVariant = draft.BaseTheme == ThemeChoice.System
            ? Application.Current?.PlatformSettings?.GetColorValues().ThemeVariant == PlatformThemeVariant.Dark
                ? ThemeVariant.Dark : ThemeVariant.Light
            : Appearance.Variant(draft.BaseTheme);
        owner.PreviewWallpaper.Settings = draft.Wallpaper;
        WallpaperChanged(this, EventArgs.Empty);
        DirtyDot.IsVisible = session.Dirty;
        UndoButton.IsEnabled = session.CanUndo;
        RedoButton.IsEnabled = session.CanRedo;
        ResetButton.IsEnabled = !draft.Matches(ThemeProfile.Default);
        ResetLayoutButton.IsEnabled = !draft.SnapToGrid || !draft.Modules.SequenceEqual(LayoutRegistry.Default);
        SnapGrid.IsChecked = draft.SnapToGrid;
        Board.ShowGrid(draft.SnapToGrid);
        if (rendered != draft.Modules)
        {
            RefreshCanvas();
            RefreshInspector();
            if (tab == 1) BuildLibrary();
        }
    }

    void RefreshCanvas()
    {
        var draft = session.Draft;
        rendered = draft.Modules;
        if (Current is null) selected = (Active.FirstOrDefault(s => !PinnedInHeader(s.Id)) ?? Active.FirstOrDefault())?.Id;
        refreshing = true;
        PageChoice.SelectedIndex = Pages.IndexOf(page);
        refreshing = false;

        RenderLayout(rendered);
        UpdateHandles();
        RefreshMode();
        PositionPanel();
    }

    void RefreshInspector()
    {
        FootHint.IsVisible = !FreePage || EditingNavigation;
        FootHint.Text = UiText.Get(page == LayoutPage.Navigation ? "PinnedSettings" : "LayoutSavedHint");
        SizeHeading.Text = UiText.Get(FreePage ? "FreeDensity" : "ModuleSize");
        var slot = Current;
        ModuleOptions.IsVisible = slot is not null;
        SelectionCaption.Text = UiText.Get(slot is null ? "OnThisPage" : slot.Group is not null ? "Grouped" : "ModuleSelected");
        if (slot is null)
        {
            SelectedLabel.Text = UiText.Get("EmptyBoard");
            SelectionIcon.Data = Icon("Icon.Library");
            return;
        }
        var definition = LayoutRegistry.Get(slot.Id);
        SelectedLabel.Text = UiText.Get(definition.LabelKey);
        SelectionIcon.Data = Icon(definition.IconKey);
        var minSpan = Active.Where(s => (s.Group ?? s.Id) == (slot.Group ?? slot.Id))
            .Max(s => LayoutRegistry.Get(s.Id).MinSpan);
        WidthFields.IsVisible = !FreePage && minSpan < 3;
        FreeFields.IsVisible = FreePage && !PinnedInHeader(slot.Id);
        RefreshCoordinates(true);
        NarrowButton.IsEnabled = minSpan == 1;
        MarkSize([NarrowButton, MediumButton, WideButton], slot.Span);
        MarkSize([CompactButton, StandardButton, SpaciousButton], slot.Size);
        MoveBeforeButton.IsEnabled = Active.First().Id != (slot.Group ?? slot.Id);
        JoinButton.IsEnabled = MoveAfterButton.IsEnabled = NextBlock(slot) is not null;
        SplitButton.IsVisible = slot.Group is not null;
        refreshing = true;
        var targets = Pages.Where(p => LayoutOperations.CanMove(session.Draft.Modules, slot.Id, p)).ToArray();
        if (!destinations.SequenceEqual(targets))
        {
            destinations = targets;
            Destination.ItemsSource = destinations.Select(Title).ToArray();
        }
        Transfer.IsVisible = destinations.Length > 1;
        Destination.SelectedIndex = Array.IndexOf(destinations, page);
        refreshing = false;
    }

    void Select(string id)
    {
        selected = id;
        Board.Mark(selected);
        RefreshInspector();
        if (tab != 0) ShowTab(0);
    }

    void WireSizes(Button[] choices, bool width)
    {
        for (int i = 0; i < choices.Length; i++)
        {
            var value = i + 1;
            choices[i].Click += (_, _) =>
            {
                if (Current is not { } slot) return;
                session.SetModules(LayoutOperations.Resize(session.Draft.Modules, slot.Id,
                    width ? value : slot.Span, width ? slot.Size : value));
                RevealSelected();
            };
        }
    }

    static void MarkSize(Button[] choices, int value)
    {
        for (int i = 0; i < choices.Length; i++)
            choices[i].Classes.Set("selected", i + 1 == value);
    }

    ModuleSlot? NextBlock(ModuleSlot slot) => Active.SkipWhile(s => s.Id != slot.Id)
        .FirstOrDefault(s => (s.Group ?? s.Id) != (slot.Group ?? slot.Id));

    void Shift(int delta)
    {
        if (Current is not { } slot) return;
        session.SetModules(LayoutOperations.Shift(session.Draft.Modules, slot.Id, delta));
        RevealSelected();
    }

    void HideSelection()
    {
        if (Current is not { } slot) return;
        selected = Active.SkipWhile(s => s != slot).Skip(1).FirstOrDefault()?.Id ??
                   Active.TakeWhile(s => s != slot).LastOrDefault()?.Id;
        session.SetModules(LayoutOperations.Hide(session.Draft.Modules, slot.Id));
        RevealSelected();
    }

    void Undo() { AbortDrag(); session.Undo(); RevealSelected(); }
    void Redo() { AbortDrag(); session.Redo(); RevealSelected(); }

    void RevealSelected() => Dispatcher.UIThread.Post(() =>
    {
        if (connected && drag is null) Board.Find(selected)?.Target?.BringIntoView();
    }, DispatcherPriority.Loaded);

    internal void HandleShortcut(KeyEventArgs e)
    {
        if (!connected) return;
        if (e.Key == Key.Escape)
        {
            if (model.ShowUnsaved) model.KeepEditingCommand.Execute(null);
            else if (scrolling is not null) ReleaseScroll();
            else if (panelMove is not null) ReleasePanel(cancel: true);
            else if (drag is not null) AbortDrag();
            else if (wallpaperOnly) Peek(false);
            else if (preview) TogglePreview();
            else model.CancelStudioCommand.Execute(null);
        }
        else if (model.ShowUnsaved) return;
        else if (e.Key == Key.F4 && e.KeyModifiers == KeyModifiers.None) CollapseTools(!collapsed);
        else if (e.KeyModifiers == (KeyModifiers.Control | KeyModifiers.Shift) && e.Key == Key.Z) Redo();
        else if (e.KeyModifiers == KeyModifiers.Control)
        {
            if (e.Key == Key.S && drag is null) model.ApplyStudioCommand.Execute(null);
            else if (e.Key == Key.Z) Undo();
            else if (e.Key == Key.Y) Redo();
            else return;
        }
        else if (preview || wallpaperOnly) return;
        else if (HandleFreeKey(e)) { e.Handled = true; return; }
        else if (!Board.Free && e.KeyModifiers == KeyModifiers.Alt && e.Key is Key.Up or Key.Down)
            Shift(e.Key == Key.Up ? -1 : 1);
        else if (e.Key == Key.Delete && tab == 0 && !FreeFields.IsKeyboardFocusWithin) HideSelection();
        else return;
        e.Handled = true;
    }
}
