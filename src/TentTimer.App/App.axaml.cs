using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.ApplicationLifetimes;
using Avalonia.Markup.Xaml;
using Avalonia.Media;
using Avalonia.Platform;
using Avalonia.Threading;
using TentTimer.App.ViewModels;
using TentTimer.App.Personalization;
using TentTimer.App.Views;
using TentTimer.Core;
#if WINDOWS
using TentTimer.Platform.Windows;
#endif

namespace TentTimer.App;

public partial class App : Application
{
    static readonly TimeSpan UpdateInterval = TimeSpan.FromHours(6);

    public static AppServices Services { get; set; } = null!;
    public static SingleInstance Instance { get; set; } = null!;

    MainWindow? window;
    NativeMenuItem? sleepItem;
#if WINDOWS
    IDisposable? sleepCatcher;
#endif
    Updater updater = null!;

    public override void Initialize()
    {
        AvaloniaXamlLoader.Load(this);
        if (Design.Motion.IsEnabled) Styles.Add(Design.Motion.Styles());
        var choice = Appearance.Read(Services?.Settings.Theme);
        if (choice == ThemeChoice.Custom && Services is { } services)
            choice = ThemeStore.Read(services.DataDirectory, services.Settings, out _).BaseTheme;
        Appearance.Apply(choice);
        ApplyLanguage();
        UiText.LanguageChanged += ApplyLanguage;
    }

    ResourceDictionary? languageResources;

    void ApplyLanguage()
    {
        var font = UiText.Current.Code switch
        {
            "zh-Hans" => "SimplifiedFont",
            "zh-Hant" => "TraditionalFont",
            _ => "AppFont",
        };
        var translations = new ResourceDictionary
        {
            ["UiTypeface"] = this.FindResource(font),
            ["UiFlow"] = UiText.Culture.TextInfo.IsRightToLeft ? FlowDirection.RightToLeft : FlowDirection.LeftToRight,
        };
        foreach (var (key, value) in UiText.Strings) translations["Loc." + key] = value;
        foreach (var (key, value) in Advanced.Words.Current)
            if (!UiText.Strings.ContainsKey(key)) translations["Loc." + key] = value;
        if (languageResources is null)
            Resources.MergedDictionaries.Add(translations);
        else
            Resources.MergedDictionaries[Resources.MergedDictionaries.IndexOf(languageResources)] = translations;
        languageResources = translations;
    }

    public override void OnFrameworkInitializationCompleted()
    {
        if (ApplicationLifetime is IClassicDesktopStyleApplicationLifetime desktop)
        {
#if WINDOWS
            Services.ScheduleMonitor?.Start();
            if (SleepCatcher.ShouldMonitor(Services.Capabilities) && Services.Power is CheckedSleepController guarded)
            {
                var journal = new AutomationJournal(Services.DataDirectory);
                var catcher = new SleepCatcher(
                    () => SleepCatcher.ShouldConvert(Services.Settings.UseModernStandby, Services.Settings.DryRun,
                        () => Services.Schedules.HasPendingWake && !journal.HasActiveRun),
                    Services.SleepRequests.IsRecent,
                    guarded.HibernateIf,
                    TimeProvider.System,
                    Services.Log);
                catcher.Start();
                sleepCatcher = catcher;
            }
#else
            Services.Schedules.ArmAll();
#endif
            updater = new Updater(Services.Log);
            // Only installed copies: a dev build would register its bin folder to start at sign-in.
            if (updater.IsInstalled) ApplyStartAtSignInDefault();
            CreateTrayIcon(desktop);
            var audit = ShutdownAudit.AuditFeature.Attach(Services);
            Instance.ShowRequested += () => Dispatcher.UIThread.Post(ShowWindow);
            desktop.Exit += (_, _) =>
            {
#if WINDOWS
                sleepCatcher?.Dispose();
                Services.ScheduleMonitor?.Dispose();
#endif
                audit.Dispose();
                updater.ApplyOnExit();
            };

            if (desktop.Args?.Contains("--tray") != true) ShowWindow();
            StartUpdateChecks();
        }
        base.OnFrameworkInitializationCompleted();
    }

    static void ApplyStartAtSignInDefault()
    {
        if (Services.LoginItem is not { } loginItem) return;
        try
        {
            var settings = StartAtSignIn.ApplyDefault(Services.Settings, loginItem, Services.Log);
            if (settings != Services.Settings) Services.SaveSettings(settings);
        }
        catch (Exception e)
        {
            Services.Log.Write($"Turning on start at sign-in failed: {e.Message}");
        }
    }

    void StartUpdateChecks()
    {
        if (AppInfo.ReleaseRepository is null) return;
        async void Check()
        {
            if (Services.Settings.CheckForUpdates) await updater.CheckAsync();
        }
        Check();
        new DispatcherTimer(UpdateInterval, DispatcherPriority.Background, (_, _) => Check()).Start();
    }

    void CreateTrayIcon(IClassicDesktopStyleApplicationLifetime desktop)
    {
        var open = new NativeMenuItem();
        open.Click += (_, _) => ShowWindow();
        var sleep = sleepItem = new NativeMenuItem();
        sleep.Click += async (_, _) =>
        {
            if (IsPersonalizing || !sleep.IsEnabled) return;
            sleep.IsEnabled = false;
            try { await Task.Run(Services.Power.Sleep); }
            catch (Exception e)
            {
                Services.Log.Write($"Tray sleep cancelled ({e.GetType().Name})");
                ShowWindow();
                if (window?.DataContext is MainViewModel model) model.Error = e.Message;
            }
            finally { sleep.IsEnabled = true; }
        };
        void ExitOrAsk(Action exit)
        {
            if (window?.DataContext is MainViewModel { IsCustomizing: true } vm)
            {
                ShowWindow();
                vm.RequestExitStudio(exit);
            }
            else if (window?.DataContext is MainViewModel { IsEditorOpen: true } editing)
            {
                ShowWindow();
                editing.RequestExitEditor(exit);
            }
            else exit();
        }
        var quit = new NativeMenuItem();
        quit.Click += (_, _) => ExitOrAsk(() => desktop.Shutdown());

        var tray = new TrayIcon
        {
            Icon = new WindowIcon(AssetLoader.Open(new Uri("avares://TentTimer/Assets/tenttimer.ico"))),
            ToolTipText = "TentTimer",
            Menu = new NativeMenu { Items = { open, sleep, new NativeMenuItemSeparator(), quit } },
        };

        NativeMenuItem? update = null;
        void TranslateMenu()
        {
            open.Header = UiText.Get("OpenApp");
            sleep.Header = UiText.Get("SleepNow");
            quit.Header = UiText.Get("QuitApp");
            if (update is null) return;
            update.Header = UiText.Format("UpdateVersion", updater.ReadyVersion);
            tray.ToolTipText = UiText.Format("UpdateTip", updater.ReadyVersion);
        }
        TranslateMenu();
        UiText.LanguageChanged += TranslateMenu;
        desktop.Exit += (_, _) =>
        {
            UiText.LanguageChanged -= TranslateMenu;
            UiText.LanguageChanged -= ApplyLanguage;
        };

        // Most of the time TentTimer only lives in the tray, so a downloaded update is offered there too.
        updater.PropertyChanged += (_, e) =>
        {
            if (e.PropertyName != nameof(Updater.IsUpdateReady) || !updater.IsUpdateReady) return;
            update = new NativeMenuItem();
            update.Click += (_, _) => ExitOrAsk(updater.RestartNow);
            tray.Menu!.Items.Insert(0, update);
            tray.Menu.Items.Insert(1, new NativeMenuItemSeparator());
            TranslateMenu();
        };
        tray.Clicked += (_, _) => ShowWindow();
        TrayIcon.SetIcons(this, [tray]);
    }

    bool IsPersonalizing => window?.DataContext is MainViewModel { IsCustomizing: true };

    void ShowWindow()
    {
        if (window is null)
        {
            window = new MainWindow();
            var model = new MainViewModel(Services, updater);
            window.DataContext = model;
            model.PropertyChanged += (_, e) =>
            {
                if (e.PropertyName == nameof(MainViewModel.IsCustomizing) && sleepItem is not null)
                    sleepItem.IsEnabled = !model.IsCustomizing;
            };
            window.Closed += (_, _) =>
            {
                if (sleepItem is not null) sleepItem.IsEnabled = true;
                window = null;
            };
        }
        window.Show();
        if (window.WindowState == WindowState.Minimized) window.WindowState = WindowState.Normal;
        window.Activate();
    }
}
