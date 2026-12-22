using System.ComponentModel;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Threading;
using TentTimer.App.Personalization;
using TentTimer.App.Advanced;
using TentTimer.App.ViewModels;

namespace TentTimer.App.Views;

public partial class MainWindow : Window
{
    MainViewModel? model;
    IInputElement? lastFocus;
    IInputElement? editorFocus;
    PersonalizationStudio? studio;
    bool leavingStudio;
    readonly Design.SheetMotion sheetMotion;
    readonly Space.SpaceEnvironment windowSpace;
    internal Space.SpaceDiscovery Discovery { get; }

    public MainWindow() : this(Design.Motion.IsEnabled) { }

    internal MainWindow(bool animateSheet, TimeProvider? clock = null)
    {
        InitializeComponent();
        windowSpace = new(this, SceneTheme, StarField, FeedbackLight, Shell);
        Discovery = new(this, windowSpace, animateSheet, clock ?? TimeProvider.System);
        sheetMotion = new(this, EditorSheet, ModalLayer, animateSheet);
        // Hidden/minimized windows may not receive another animation frame.
        PropertyChanged += (_, e) =>
        {
            if (e.Property == IsVisibleProperty && !IsVisible ||
                e.Property == WindowStateProperty && WindowState == WindowState.Minimized)
                sheetMotion.Finish();
        };
        if (Screens.Primary is { } screen)
        {
            var area = screen.WorkingArea.Size.ToSize(screen.Scaling);
            Width = Math.Clamp(area.Width - 48, MinWidth, Width);
            Height = Math.Clamp(area.Height - 72, MinHeight, Height);
        }
        LiveBoard.Viewport.Observe(BoardScroll, LiveBoard);
        ActiveWallpaper.StateChanged += (_, _) => TintBackground();
        PreviewWallpaper.StateChanged += (_, _) => TintBackground();
        Adapt(new Size(Width, Height));
        SizeChanged += (_, e) => Adapt(e.NewSize);
        // Button raises Click before executing the command. Keep the flyout's bindings alive through dispatch.
        ThemeMenu.AddHandler(Button.ClickEvent, (_, _) => Dispatcher.UIThread.Post(() => ThemeButton.Flyout?.Hide()));
        WireCompactMenu();
        WireScrim(ModalLayer, () => model is { IsEditorOpen: true, IsDialogOpen: false, IsEditorClosing: false },
            () => model?.CancelEditCommand.Execute(null), SheetHost);
        Activated += (_, _) => model?.WakeWindowActivated();
        DataContextChanged += (_, _) =>
        {
            if (model is not null)
            {
                sheetMotion.Finish();
                model.PropertyChanged -= OnStateChanged;
                model.ScheduleCompleted -= ShowCompletion;
                model.ChoosePreset = null;
                model.CommitDateInput = null;
                model.AnimateEditorClose = null;
            }
            Discovery.Clear(false);
            model = DataContext as MainViewModel;
            Discovery.Sync();
            if (model is not null)
            {
                model.PropertyChanged += OnStateChanged;
                model.ScheduleCompleted += ShowCompletion;
                model.ChoosePreset = id => PresetWindow.ChooseAsync(this, model, id);
                model.CommitDateInput = CommitDateInput;
                model.AnimateEditorClose = AnimateEditorClose;
                ApplyProfile();
                MountStudio();
            }
        };
        Closed += (_, _) =>
        {
            if (model is null) return;
            studio?.Disconnect();
            model.ScheduleCompleted -= ShowCompletion;
            model.PropertyChanged -= OnStateChanged;
            model.ChoosePreset = null;
            model.CommitDateInput = null;
            model.AnimateEditorClose = null;
            AdvancedHost.Content = null;
            model.Dispose();
        };
    }

    void ShowCompletion()
    {
        if (model is { IsBlocked: false }) windowSpace.Complete(Schedules.ClockModule);
    }

    void Adapt(Size size)
    {
        var phone = size.Width < 680;
        var rail = size.Width < 1010;
        var compact = size.Width < 890;
        var smallHeight = size.Height < 670;
        Classes.Set("phone", phone);
        Classes.Set("rail", rail);
        Classes.Set("compact", compact);
        Classes.Set("short", smallHeight);
        if (!phone) CloseCompactMenu();
        SideNavigation.IsVisible = !phone;
        SideNavigation.Classes.Set("rail", rail);
        SideNavigation.Classes.Set("short", size.Height < 560);
        HeaderLanguage.Classes.Set("compact", phone);
        Schedules.Classes.Set("dense", smallHeight);
        if (studio is not null) studio.OnHostResized();
    }

    void ApplyProfile()
    {
        if (model is null || studio is not null) return;
        var profile = model.ActiveProfile;
        ApplySurfaces(profile);
        ShowPage();
        UpdateModal();
    }

    void ApplySurfaces(ThemeProfile profile)
    {
        SideNavigation.ApplyLayout(profile);
        CompactNav.ApplyLayout(profile);
        Editor.ApplyLayout(profile);
        ApplyCreateVisibility(profile);
    }

    void ApplyCreateVisibility(ThemeProfile profile)
    {
        if (profile.Modules.Any(m => m.Id == "nav.create" && m.Hidden)) NewCompact.IsVisible = false;
        else NewCompact.ClearValue(IsVisibleProperty);
    }

    internal LayoutPage CurrentPage => model?.Page switch
    {
        "Settings" => LayoutPage.Settings,
        "About" => LayoutPage.About,
        MainViewModel.FilterPast => LayoutPage.History,
        MainViewModel.FilterUpcoming => LayoutPage.Upcoming,
        _ => LayoutPage.Home,
    };

    void ShowPage()
    {
        if (model is null || studio is not null) return;
        if (model.IsAdvanced)
        {
            OriginalPages.IsVisible = true;
            BoardScroll.IsVisible = false;
            AdvancedHost.Content ??= new AdvancedPage(model, this);
            TintBackground();
            return;
        }
        AdvancedHost.Content = null;
        ShowContent(model.ActiveProfile, CurrentPage, false);
    }

    void ShowContent(ThemeProfile profile, LayoutPage page, bool draft, bool forceModules = false, bool resetScroll = true)
    {
        if (model is null) return;
        // A search must still find schedules when their list has moved or been hidden.
        bool useBoard = forceModules || !profile.IsOriginal(page) && !(model.DisplaySchedules && model.HasSearch &&
            !profile.Modules.Any(m => m.Page == page && LayoutRegistry.Get(m.Id).Kind == "schedules" && !m.Hidden));
        OriginalPages.IsVisible = !useBoard;
        BoardScroll.IsVisible = useBoard;
        LiveBoard.Present(useBoard ? profile.Modules : [], page, model, draft && page != CurrentPage);
        Vacant.IsVisible = !LiveBoard.Tiles.Any();
        if (resetScroll) BoardScroll.ScrollToHome();
        TintBackground();
    }

    void TintBackground()
    {
        var hasImage = studio is null ? ActiveWallpaper.HasImage : PreviewWallpaper.HasImage;
        if (studio?.WallpaperAlone == true) hasImage = false;
        PageSurface.IsVisible = !hasImage;
        ReadabilityLayer.IsVisible = hasImage;
        ReadabilityLayer.Opacity = Appearance.SurfaceOpacity(hasImage, BoardScroll.IsVisible);
        // Arranged boards use a lighter mask behind opaque tiles. Only the unboxed text needs extra contrast.
        NavigationTint.IsVisible = HeaderTint.IsVisible = TitleTint.IsVisible = hasImage && BoardScroll.IsVisible;
    }

    void MountStudio()
    {
        var previous = studio;
        var applied = previous?.Applied == true;
        studio?.Disconnect();
        StudioHost.Children.Clear();
        studio = null;
        if (previous is not null)
        {
            leavingStudio = true;
            EndDraft(applied);
        }
        if (model?.Studio is null) return;
        ThemeButton.Flyout?.Hide();
        CloseCompactMenu();
        studio = new PersonalizationStudio();
        StudioHost.Children.Add(studio);
        BeginDraft();
        studio.Connect(model, this);
    }

    // CalendarDatePicker only commits typed text on focus loss. Keyboard
    // shortcuts, tray actions and the title bar can bypass that focus change.
    void CommitDateInput()
    {
        if (Editor.DatePicker.IsKeyboardFocusWithin) ModalLayer.Focus();
    }

    void AnimateEditorClose(Action complete)
    {
        if (!SheetHost.IsEffectivelyVisible || !sheetMotion.Presented)
        {
            complete();
            return;
        }
        UpdateModal();
        ModalLayer.Focus();
        sheetMotion.Exit(complete);
    }

    protected override void OnClosing(WindowClosingEventArgs e)
    {
        base.OnClosing(e);
        if (!e.Cancel && e.CloseReason != WindowCloseReason.OSShutdown &&
            model is { IsEditorOpen: true, IsEditorClosing: false })
        {
            CommitDateInput();
            if (!model.HasEditorChanges) return;
            e.Cancel = true;
            model.RequestExitEditor(() => Dispatcher.UIThread.Post(Close));
            return;
        }
        if (e.Cancel || model?.Studio is not { } session) return;
        session.FlushPending();
        if (!session.Dirty) return;
        e.Cancel = true;
        model.RequestExitStudio(() => Dispatcher.UIThread.Post(Close));
    }

    void OnStateChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (model is null) return;
        switch (args.PropertyName)
        {
            case nameof(MainViewModel.ActiveProfile): ApplyProfile(); return;
            case nameof(MainViewModel.Page):
                Discovery.Sync();
                ShowPage();
                windowSpace.ChangePage(PageContent);
                return;
            case "":
                model.RefreshPresetCaption();
                if (model.IsAdvanced) AdvancedHost.Content = new AdvancedPage(model, this);
                return;
            case nameof(MainViewModel.HasSearch) when model.IsSchedules && model.IsCustomTheme: ShowPage(); return;
            case nameof(MainViewModel.Studio): MountStudio(); return;
            case nameof(MainViewModel.IsBlocked): Discovery.Sync(); break;
            default: return;
        }
        if (model.IsEditorOpen && model.IsDialogOpen)
            editorFocus = SheetHost.IsKeyboardFocusWithin ? FocusManager?.GetFocusedElement() : null;
        else if (model.IsBlocked && !(model.IsEditorOpen && sheetMotion.Presented))
            lastFocus = FocusManager?.GetFocusedElement();
        UpdateModal();
        if (!model.IsEditorOpen && studio is null) editorFocus = null;
        Dispatcher.UIThread.Post(() =>
        {
            if (model is null || model.IsEditorClosing || !IsVisible) return;
            if (model.IsCustomizing) studio?.FocusEntry();
            else if (model.IsDialogOpen)
            {
                DialogScroll.ScrollToHome();
                (model.Dialog!.IsDestructive ? DismissDialog : ConfirmDialog).Focus();
            }
            else if (model.IsEditorOpen)
            {
                if (sheetMotion.Presented)
                {
                    if (editorFocus?.Focus() != true) Editor.EnabledSwitch.Focus();
                    editorFocus = null;
                }
                else
                {
                    // Start the slide after the editor's first layout, including font and calendar setup.
                    Editor.BeginEditing();
                    sheetMotion.Enter();
                }
            }
            else if (lastFocus?.Focus() != true && !leavingStudio) SearchBox.Focus();
            leavingStudio = false;
        }, DispatcherPriority.Loaded);
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        if (e.Handled || model is null || Discovery.Showing) return;
        if (studio is not null)
        {
            studio.HandleShortcut(e);
            return;
        }
        if (e.Key == Key.Escape)
        {
            if (CompactMenu.IsVisible) CloseCompactMenu();
            else if (model.IsDialogOpen) model.CloseDialogCommand.Execute(null);
            else if (model.IsEditorOpen) model.CancelEditCommand.Execute(null);
            else if (model.HasSearch) model.ClearSearchCommand.Execute(null);
            else model.DismissCommand.Execute(null);
        }
        else if (e.KeyModifiers == KeyModifiers.Control)
        {
            if (e.Key == Key.N && !model.IsBlocked) model.NewScheduleCommand.Execute(null);
            else if (e.Key == Key.K && !model.IsBlocked)
            {
                if (!model.IsSchedules) model.NavigateCommand.Execute(MainViewModel.FilterAll);
                SearchBox.Focus();
                SearchBox.SelectAll();
            }
            else if (e.Key == Key.S && model.IsEditorOpen && !model.IsDialogOpen && model.SaveCommand.CanExecute(null))
                model.SaveCommand.Execute(null);
            else return;
        }
        else return;
        e.Handled = true;
    }
}
