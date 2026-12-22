using System.Text.Json;
using System.Text.RegularExpressions;
using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Advanced;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    static void AssertNativeWindowClose(Window window, string titleKey)
    {
        Flush(window);
        Assert.Equal(WindowDecorations.Full, window.WindowDecorations);
        Assert.Equal("TentTimer · " + Words.Get(titleKey), window.Title);
        Assert.DoesNotContain(window.GetVisualDescendants().OfType<Button>(), button =>
            button.Content is PathIcon && AutomationProperties.GetName(button) == Words.Get("Close"));
    }

#if WINDOWS
    static void CompleteAdvanced(Task command)
    {
        PumpUntil(() => command.IsCompleted);
        Assert.True(command.IsCompletedSuccessfully, command.Exception?.ToString());
    }

    static T Feature<T>(Window owner, string name) where T : Control
    {
        Flush(owner);
        return owner.GetVisualDescendants().OfType<T>().Single(c => c.Name == name && c.IsEffectivelyVisible);
    }

    static void HitFeature(Window owner, string name)
    {
        var button = Feature<Button>(owner, name);
        Assert.True(button.IsEffectivelyEnabled, name);
        button.BringIntoView();
        Flush(owner);
        AvaloniaHeadlessPlatform.ForceRenderTimerTick(1);
        Flush(owner);
        var point = Centre(owner, button);
        owner.MouseMove(point);
        Flush(owner);
        var hit = owner.InputHitTest(point) as Visual;
        Assert.True(hit == button || hit?.GetVisualAncestors().Contains(button) == true,
            $"Hit test failed for {name} {point}: {hit} " +
            string.Join(" > ", hit?.GetVisualAncestors().OfType<Control>().Take(8).Select(c => c.GetType().Name + c.Name + c.Bounds) ?? []));
        Click(owner, button);
    }

    [Theory]
    [InlineData(1200, 800, 1.25, "zh-Hans", "Light")]
    [InlineData(960, 680, 1.0, "zh-Hant", "Dark")]
    [InlineData(710, 610, 1.5, "de", "Dark")]
    [InlineData(490, 540, 1.75, "ar", "Light")]
    [InlineData(420, 480, 2.0, "ru", "Dark")]
    public Task Advanced_prerequisites_revoke_subordinate_grants_and_do_not_arm_tasks(int width,
        int height, double scale, string language, string theme) => session.Run(folder =>
    {
        var (services, _, backend, login) = Fixture(folder);
        services.Settings = services.Settings with { Theme = theme, Language = language };
        UiText.SetLanguage(language);
        var window = new MainWindow { Width = width, Height = height };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        window.SetRenderScaling(scale);
        try
        {
            Flush(window);
            if (width > 950) HitFeature(window, "NavAdvanced");
            else vm.OpenAdvancedCommand.Execute(null);
            Flush(window);
            Assert.True(vm.DisplayAdvanced);
            var store = AutomationFeature.Store(services);
            Assert.False(store.Exists);
            ToggleButton Toggle(string name) => Feature<ToggleButton>(window, name + "Toggle");
            var page = Assert.IsType<AdvancedPage>(window.AdvancedHost.Content);
            var jumps = page.GetVisualDescendants().OfType<Button>().Where(b => b.Name?.StartsWith("Jump") == true);
            Assert.Equal(new[] { "JumpAudit", "JumpWake", "JumpRecord" }, jumps.Select(b => b.Name));
            string[] children = ["LaunchApps", "AllowAwake", "Recording", "Replay", "WakeAuthentication"];
            Assert.False(Toggle("WakeAutomation").IsChecked);
            Assert.All(children, n =>
            {
                Assert.False(Toggle(n).IsEnabled);
                Assert.False(Toggle(n).IsChecked);
                Assert.Equal(Words.Get("Adv.NeedWake"), AutomationProperties.GetHelpText(Toggle(n)));
            });
            int WakeHints() => page.GetVisualDescendants().OfType<TextBlock>()
                .Count(t => t.IsEffectivelyVisible && t.Text == Words.Get("Adv.NeedWake"));
            Assert.Equal(2, WakeHints()); // One per affected section.
            HitFeature(window, "JumpWake");
            Capture(window, "advanced-disabled-" + language, scale);
            HitFeature(window, "WakeAutomationToggle");
            Assert.True(store.Load().Options.WakeEnabled);
            Assert.Equal(0, WakeHints());
            Assert.True(Toggle("WakeAuthentication").IsEnabled);
            foreach (var name in children.Where(n => n != "WakeAuthentication")) HitFeature(window, name + "Toggle");
            Assert.True(Feature<Button>(window, "RecordPreset").IsEnabled);
            HitFeature(window, "JumpRecord");
            Capture(window, "advanced-record-" + language, scale);
            HitFeature(window, "WakeAutomationToggle");
            Assert.Equal(new AutomationOptions(), store.Load().Options);
            Assert.False(Feature<Button>(window, "RecordPreset").IsEnabled);
            Assert.False(login.IsEnabled);
            Assert.Equal(0, backend.Calls);
            Assert.Empty(services.Schedules.All());
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task Advanced_guide_search_filters_and_expands_content_without_private_settings() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 1200, Height = 800 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        try
        {
            HitFeature(window, "NavAbout");
            var field = Feature<TextBox>(window, "GuideSearch");
            var guide = field.FindAncestorOfType<UsageGuide>()!;
            int Visible() => guide.GetVisualDescendants().OfType<Button>().Count(c => c.IsEffectivelyVisible);
            Assert.Equal(8, Visible());
            field.Text = "网格";
            Flush(window);
            Assert.Equal(1, Visible());
            Assert.Contains("selected", Feature<Button>(window, "GuideLayout").Classes);
            HitFeature(window, "GuideLayout");
            Assert.DoesNotContain("selected", Feature<Button>(window, "GuideLayout").Classes);
            field.Text = "唤醒身份验证";
            Flush(window);
            Assert.Equal(1, Visible());
            Assert.Contains("selected", Feature<Button>(window, "GuidePresets").Classes);
            field.Text = "安全模式";
            Flush(window);
            Assert.Equal(0, Visible());
            field.Text = "";
            Flush(window);
            Assert.Equal(8, Visible());
            Capture(window, "advanced-guide");
            Assert.False(AutomationFeature.Store(services).Exists);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task Advanced_editor_creates_edits_drags_previews_binds_and_round_trips_only_the_selected_wake() => session.Run(folder =>
    {
        var (services, _, backend, login) = Fixture(folder);
        var window = new MainWindow { Width = 1220, Height = 850 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        window.SetRenderScaling(1.25);
        try
        {
            HitFeature(window, "NavAdvanced");
            HitFeature(window, "WakeAutomationToggle");
            HitFeature(window, "LaunchAppsToggle");
            HitFeature(window, "ManagePresets");
            var presets = OwnedDialog<PresetWindow>(window);
            HitFeature(presets, "NewPreset");
            Feature<TextBox>(presets, "PresetName").Text = "晨间浏览";
            HitFeature(presets, "AddDelay");
            var pause = OwnedDialog<StepWindow>(presets);
            Feature<NumericUpDown>(pause, "DelayMs").Value = 5000;
            HitFeature(pause, "SaveStep");
            HitFeature(presets, "AddStep");
            var website = OwnedDialog<StepWindow>(presets);
            var picker = Feature<ComboBox>(website, "StepKind");
            foreach (var kind in Enum.GetValues<StepKind>().Where(k => k != StepKind.Pointer))
            {
                picker.SelectedIndex = (int)kind;
                Flush(website);
                Assert.Equal((int)kind, Feature<ComboBox>(website, "StepKind").SelectedIndex);
            }
            picker.SelectedIndex = (int)StepKind.Website;
            Feature<TextBox>(website, "StepTarget").Text = "file:///C:/not-a-website";
            HitFeature(website, "SaveStep");
            Assert.True(website.IsVisible);
            Feature<TextBox>(website, "StepTarget").Text = "https://example.org/";
            HitFeature(website, "SaveStep");
            HitFeature(presets, "Step1Copy");
            HitFeature(presets, "Step2Enabled");
            HitFeature(presets, "Step1Up");
            var start = Centre(presets, Feature<Button>(presets, "Step0Grip"));
            var end = Centre(presets, Feature<Button>(presets, "Step1Grip"));
            DragBetween(presets, start, end);
            HitFeature(presets, "PreviewPreset");
            HitFeature(OwnedDialog<RunResults>(presets), "ResultsClose");
            var store = AutomationFeature.Store(services);
            Assert.Empty(store.Load().Presets);
            var run = Assert.Single(new AutomationJournal(services.DataDirectory).Read());
            Assert.Equal(RunStatus.Simulated, run.Status);
            Assert.Equal(new[] { "SimulatedStep", "SimulatedStep", "StepDisabled" }, run.Events.Select(e => e.Message));
            HitFeature(presets, "SavePreset");
            var saved = Assert.Single(store.Load().Presets);
            Assert.Equal("晨间浏览", saved.Name);
            Assert.Collection(saved.Steps, s => Assert.Equal(5000, s.DelayMs),
                s => Assert.Equal(StepKind.Website, s.Kind), s => Assert.False(s.Enabled));
            Assert.Equal(StepKind.Delay, saved.Steps[0].Kind);
            presets.Close();
            Assert.False(presets.IsVisible);
            Assert.Equal(0, backend.Calls);
            vm.NavigateCommand.Execute("All");
            vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Wake));
            HitFeature(window, "WakePresetButton");
            HitFeature(OwnedDialog<PresetWindow>(window), "UsePreset" + saved.Id.ToString("N"));
            PumpUntil(() => vm.BoundPreset == saved.Id);
            Assert.Equal(saved.Name, vm.PresetCaption);
            vm.Time = new TimeSpan(22, 30, 0);
            vm.PickPeriodCommand.Execute("repeat");
            vm.PickDaysCommand.Execute("all");
            vm.SaveCommand.Execute(null);
            PumpUntil(() => !vm.IsEditorOpen);
            Assert.Null(vm.Error);
            Assert.Equal(1, backend.Registrations);
            var persisted = Assert.Single(services.Schedules.All());
            Assert.Equal(saved.Id, persisted.WakePresetId);
            var summary = vm.Rows.Single(r => r.Entry.Schedule?.Id == persisted.Id).Description;
            Assert.Contains(Words.Get("Adv.Presets"), summary);
            Assert.DoesNotContain(saved.Name, summary);
            var reopened = new JsonScheduleStore(Path.Combine(services.DataDirectory, "schedules.json"));
            Assert.Equal(saved.Id, Assert.Single(reopened.Load()).WakePresetId);
            Assert.True(vm.Dialog?.IsWakeGuide);
            HitFeature(window, "ConfirmDialog");
            Assert.False(vm.IsDialogOpen);
            vm.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Sleep));
            Assert.Null(vm.BoundPreset);
            Assert.False(vm.IsWakeAction);
            Assert.False(login.IsEnabled);
        }
        finally { window.Close(); }
    });

    [Theory]
    [InlineData(410, 395, 2.0, "ar")]
    [InlineData(410, 420, 1.75, "ru")]
    [InlineData(480, 450, 1.5, "fr")]
    [InlineData(600, 490, 1.25, "de")]
    [InlineData(740, 645, 1.0, "zh-Hans")]
    public Task Advanced_compact_editor_keeps_the_steps_save_and_preview_reachable(int width, int height,
        double scale, string language) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        UiText.SetLanguage(language);
        services.Settings = services.Settings with { Language = language };
        var owner = new Window { Width = 780, Height = 650 };
        using var model = new MainViewModel(services, new Updater(services.Log));
        var store = AutomationFeature.Store(services);
        store.Save(new() { Options = new() { WakeEnabled = true } });
        owner.Show();
        var editor = new PresetWindow(model, false, null, false);
        editor.Show(owner);
        editor.SetRenderScaling(scale);
        editor.Width = width;
        editor.Height = height;
        try
        {
            HitFeature(editor, "NewPreset");
            Feature<TextBox>(editor, "PresetName").Text = "Morning";
            Capture(editor, "advanced-empty-" + language, scale);
            HitFeature(editor, "AddDelay");
            var dialog = OwnedDialog<StepWindow>(editor);
            dialog.SetRenderScaling(scale);
            dialog.Width = width;
            dialog.Height = height;
            HitFeature(dialog, "SaveStep");
            HitFeature(editor, "Step0Copy");
            HitFeature(editor, "Step1Enabled");
            Capture(editor, "advanced-list-" + language, scale);
            editor.Width = 850;
            editor.Height = 744;
            Flush(editor);
            Assert.Equal("Morning", Feature<TextBox>(editor, "PresetName").Text);
            editor.Width = width;
            editor.Height = height;
            Flush(editor);
            HitFeature(editor, "Step0Test");
            HitFeature(OwnedDialog<RunResults>(editor), "ResultsClose");
            HitFeature(editor, "PreviewPreset");
            HitFeature(OwnedDialog<RunResults>(editor), "ResultsClose");
            HitFeature(editor, "PlayPreset");
            HitFeature(OwnedDialog<RunResults>(editor), "ResultsClose");
            HitFeature(editor, "SavePreset");
            Assert.Equal(2, Assert.Single(store.Load().Presets).Steps.Length);
            editor.Close();
            Assert.False(editor.IsVisible);
            var journal = new AutomationJournal(services.DataDirectory).Read();
            Assert.Equal(3, journal.Count);
            Assert.All(journal, entry => Assert.Equal(RunStatus.Simulated, entry.Status));
            Assert.Equal(0, backend.Calls);
        }
        finally { owner.Close(); }
    });

    [Fact]
    public Task Advanced_native_close_protects_drafts_and_preserves_preset_navigation() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var owner = new Window { Width = 780, Height = 650 };
        using var model = new MainViewModel(services, new Updater(services.Log));
        owner.Show();
        try
        {
            var picker = new PresetWindow(model, true, null, false);
            var choice = picker.ShowDialog<PresetChoice?>(owner);
            AssertNativeWindowClose(picker, "Adv.Presets");
            Assert.True(Feature<Button>(picker, "NewPreset").IsFocused);
            Press(picker, PhysicalKey.Escape);
            CompleteAdvanced(choice);
            Assert.Null(choice.GetAwaiter().GetResult());
            Assert.True(owner.IsEnabled);

            var editor = new PresetWindow(model, false, null, false);
            var closed = editor.ShowDialog(owner);
            editor.Width = 410;
            editor.Height = 420;
            editor.SetRenderScaling(2);
            AssertNativeWindowClose(editor, "Adv.Presets");
            HitFeature(editor, "NewPreset");
            Assert.True(Feature<Button>(editor, "PresetBack").IsVisible);
            Press(editor, PhysicalKey.Escape);
            Assert.True(Feature<Button>(editor, "NewPreset").IsFocused);
            HitFeature(editor, "NewPreset");
            var name = Feature<TextBox>(editor, "PresetName");
            Assert.True(name.IsKeyboardFocusWithin);
            name.Text = "Unsaved";
            Capture(editor, "native-close-draft", 2);
            editor.Close();
            var confirm = OwnedDialog<Window>(editor);
            Assert.Equal("TentTimer · " + Words.Get("Adv.Unsaved"), confirm.Title);
            Assert.True(Feature<Button>(confirm, "CancelAction").IsFocused);
            HitFeature(confirm, "CancelAction");
            Assert.True(editor.IsVisible);
            Assert.Equal("Unsaved", Feature<TextBox>(editor, "PresetName").Text);
            editor.Close();
            HitFeature(OwnedDialog<Window>(editor), "ConfirmAction");
            CompleteAdvanced(closed);
            Assert.True(owner.IsEnabled);
            Assert.False(AutomationFeature.Store(services).Exists);
            Assert.Equal(0, backend.Calls);
        }
        finally { owner.Close(); }
    });

    [Fact]
    public Task Advanced_native_close_automation_history_focuses_list_and_supports_escape() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var history = new AutomationHistory(services);
        history.Show();
        history.SetRenderScaling(1.5);
        try
        {
            AssertNativeWindowClose(history, "Adv.Log");
            Assert.Contains(history.GetVisualDescendants().OfType<ScrollViewer>(), list => list.IsFocused);
            Assert.False(Feature<Button>(history, "ClearAutomationLog").IsEnabled);
            Capture(history, "native-close-automation-history", 1.5);
            Press(history, PhysicalKey.Escape);
            Assert.False(history.IsVisible);
            Assert.Equal(0, backend.Calls);
        }
        finally { if (history.IsVisible) history.Close(); }
    });

    [Fact]
    public Task Advanced_history_resolves_names_but_keeps_private_targets_out_of_the_files() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var journal = new AutomationJournal(services.DataDirectory);
        var preset = new WakePreset
        {
            Name = "Morning desk", Steps = [new() { Kind = StepKind.Website, Target = "https://example.org/private" }]
        };
        AutomationFeature.Store(services).Save(new() { Options = new() { WakeEnabled = true }, Presets = [preset] });
        var at = services.Schedules.Now;
        var schedule = new Schedule
        {
            Name = "Daily", Action = PowerAction.Wake, Time = TimeOnly.FromDateTime(at.LocalDateTime),
            WakePresetId = Guid.NewGuid(), Recurrence = Recurrence.Once(DateOnly.FromDateTime(at.LocalDateTime))
        };
        var probe = new AutomationFeature(() => services);
        probe.AfterWake(schedule, new() { Outcome = RunOutcome.DryRun, ScheduledFor = at }, WakeCheck.AlreadyAwake);
        var missing = Assert.Single(journal.Read());
        Assert.Equal(RunStatus.Skipped, missing.Status);
        Assert.Equal("Adv.Missing", Assert.Single(missing.Events).Message);
        var run = new AutomationRun(Guid.NewGuid(), preset.Id, null, null, DateTimeOffset.UtcNow, RunMode.Preview, true)
        {
            Status = RunStatus.Simulated, Events = [new(1, StepKind.Website, "SimulatedStep", DateTimeOffset.UtcNow)]
        };
        journal.Save(run);
        var history = new AutomationHistory(services);
        history.Show();
        try
        {
            var header = Feature<Button>(history, "RunDetails" + run.Id.ToString("N"));
            Assert.Contains(header.GetVisualDescendants().OfType<TextBlock>(), t => t.Text == preset.Name);
            HitFeature(history, header.Name!);
            Assert.Contains("selected", header.Classes);
            Assert.Contains(history.GetVisualDescendants().OfType<TextBlock>(), t =>
                t.IsEffectivelyVisible && t.Text?.Contains(Words.Get("SimulatedStep")) == true);
            foreach (var file in Directory.EnumerateFiles(Path.Combine(services.DataDirectory, "automation", "runs"), "*.json"))
            {
                var text = File.ReadAllText(file);
                Assert.DoesNotContain("Morning desk", text);
                Assert.DoesNotContain("example.org", text);
            }
            HitFeature(history, "ClearAutomationLog");
            var question = OwnedDialog<Window>(history);
            HitFeature(question, "CancelAction");
            Assert.Equal(2, journal.Read().Count);
            HitFeature(history, "ClearAutomationLog");
            HitFeature(OwnedDialog<Window>(history), "ConfirmAction");
            Assert.Empty(journal.Read());
            Assert.Single(AutomationFeature.Store(services).Load().Presets);
            Assert.Equal(0, backend.Calls);
        }
        finally { history.Close(); }
    });

    [Fact]
    public Task Advanced_hidden_navigation_and_wake_picker_open_directly_with_legacy_settings() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var file = Path.Combine(services.DataDirectory, "settings.json");
        File.WriteAllText(file, """
            {"ParentalModeEnabled":true,"ParentalModePasswordHash":"legacy","DryRun":true,"Language":"zh-Hans","CheckForUpdates":false}
            """);
        services.Settings = AppSettings.Load(file);
        var layout = LayoutRegistry.Default;
        foreach (var item in LayoutRegistry.Default.Where(s => s.Page == LayoutPage.Navigation))
            layout = LayoutOperations.Hide(layout, item.Id);
        ThemeStore.Commit(services, ThemeProfile.Default with { Modules = layout, BaseTheme = ThemeChoice.Dark });
        var window = new MainWindow { Width = 420, Height = 480 };
        using var model = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = model;
        window.Show();
        window.SetRenderScaling(2);
        try
        {
            Assert.True(model.IsCustomTheme);
            HitFeature(window, "MenuButton");
            HitFeature(window, "NavAdvanced");
            Flush(window);
            Assert.True(model.IsAdvanced);
            Assert.Empty(window.OwnedWindows);
            Assert.False(window.CompactMenu.IsVisible);
            var page = Assert.IsType<AdvancedPage>(window.AdvancedHost.Content);
            Capture(window, "advanced-custom", 2);
            model.SelectedLanguage = UiText.Preference("en");
            Flush(window);
            Assert.NotSame(page, window.AdvancedHost.Content);
            Assert.Equal("Advanced settings", model.PageTitle, ignoreCase: true);
            model.NavigateCommand.Execute(MainViewModel.FilterAll);
            Assert.Null(window.AdvancedHost.Content);
            model.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Wake));
            HitFeature(window, "WakePresetButton");
            var picker = OwnedDialog<PresetWindow>(window);
            Press(picker, PhysicalKey.Escape);
            PumpUntil(() => window.IsEnabled && !picker.IsVisible);
            Assert.True(model.IsEditorOpen);
            Assert.Null(model.BoundPreset);
            Assert.Equal(Words.Get("Adv.Unbound"), model.PresetCaption);
            Assert.False(AutomationFeature.Store(services).Exists);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task Advanced_wake_picker_ignores_late_or_repeated_input_while_the_drawer_closes() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        using var model = new MainViewModel(services, new Updater(services.Log));
        model.NewScheduleCommand.Execute(ActionStyle.Of(PowerAction.Wake));
        var picker = new TaskCompletionSource<PresetChoice?>();
        var requests = 0;
        model.ChoosePreset = _ => { requests++; return picker.Task; };
        Action? finish = null;
        model.AnimateEditorClose = complete => finish = complete;
        var selection = model.SelectWakePresetCommand.ExecuteAsync(null);
        model.CancelEditCommand.Execute(null);
        Assert.True(model.IsEditorClosing);
        picker.SetResult(new PresetChoice(Guid.NewGuid()));
        CompleteAdvanced(selection);
        Assert.Null(model.BoundPreset);
        CompleteAdvanced(model.SelectWakePresetCommand.ExecuteAsync(null));
        Assert.Equal(1, requests);
        Assert.NotNull(finish);
        finish();
        Assert.False(model.IsEditorOpen);
        Assert.Equal(0, backend.Calls);
    });

    [Fact]
    public Task Advanced_pointer_edit_preserves_identity_and_invalidates_only_the_edited_position() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var owner = new Window { Width = 740, Height = 680 };
        owner.Show();
        try
        {
            var gesture = new PointerAction
            {
                Kind = PointerKind.Drag, AutomationId = "Track", ControlType = 50015, X = .234567, Y = .25,
                EndAutomationId = "Track", EndControlType = 50015, EndX = .775, EndY = .25, WindowClass = "Window",
                OriginalPoint = new(-250, 200), OriginalEnd = new(-110, 200), DurationMs = 270
            };
            var original = new AutomationStep { Kind = StepKind.Pointer, Target = @"C:\Samples\Canvas.exe", Pointer = gesture };
            var dialog = new StepWindow(original);
            var result = dialog.ShowDialog<AutomationStep?>(owner);
            Flush(dialog);
            Feature<NumericUpDown>(dialog, "PointerY").Value = 24;
            HitFeature(dialog, "SaveStep");
            PumpUntil(() => result.IsCompleted);
            var changed = Assert.IsType<AutomationStep>(result.GetAwaiter().GetResult());
            Assert.Equal(gesture with { Y = .24, OriginalPoint = null }, changed.Pointer);
            Assert.Equal(original.Target, changed.Target);
            Assert.Equal(0, backend.Calls);
        }
        finally { owner.Close(); }
    });

    [Fact]
    public Task Advanced_emergency_stop_before_first_step_prevents_the_run() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var p = new WakePreset { Name = "Preview", Steps = [new() { Kind = StepKind.Delay, DelayMs = 1 }] };
        var request = new AutomationRequest(p, new AutomationOptions { WakeEnabled = true }, RunMode.Test, true);
        var panel = new RunPanel(new AutomationJob(services, Guid.Empty, request));
        panel.Show();
        panel.SetRenderScaling(1.5);
        try
        {
            HitFeature(panel, "EmergencyStop");
            Assert.False(Feature<Button>(panel, "EmergencyStop").IsEnabled);
            PumpUntil(() => !panel.IsVisible);
            Assert.Equal(RunStatus.Cancelled, panel.Result?.Status);
            var entry = Assert.Single(new AutomationJournal(services.DataDirectory).Read());
            Assert.Equal(RunStatus.Cancelled, entry.Status);
            Assert.Equal("UserStop", Assert.Single(entry.Events).Message);
            Assert.Equal(0, backend.Calls);
        }
        finally { panel.Close(); }
    });
#endif

    [Fact]
    public void Advanced_localized_features_supply_complete_text_and_matching_parameters()
    {
        var reference = Words.For("en");
        Assert.DoesNotContain(reference.Keys, k => k.StartsWith("Privacy.") || k.StartsWith("Security.") ||
            k.StartsWith("Guide.Safety") || k.StartsWith("Adv.Safety") || k.StartsWith("Adv.Lock"));
        foreach (var key in new[] { "WakeAuth.Consent", "WakeAuth.Running", "SessionLocked", "WhenLocked.Wait",
            "Guide.PresetsBody", "Audit.Accepted", "Interaction.Privacy", "Interaction.Start", "Adv.Replay" })
            Assert.Contains(key, reference.Keys);
        static string[] Parameters(string value) => Regex.Matches(value, @"\{\d+\}").Select(m => m.Value).Order().ToArray();
        foreach (var language in UiText.Languages.Where(l => !l.IsSystem && l.Code != "en").Select(l => l.Code))
        {
            var localized = Words.For(language);
            if (language != "zh-Hans")
            {
                using var stream = typeof(Words).Assembly.GetManifestResourceStream($"TentTimer.Advanced.{language}.json");
                Assert.NotNull(stream);
                using var serialized = JsonDocument.Parse(stream);
                Assert.Equal(reference.Keys.Order(), serialized.RootElement.EnumerateObject().Select(p => p.Name).Order());
            }
            foreach (var (key, en) in reference)
            {
                Assert.False(string.IsNullOrWhiteSpace(localized[key]));
                Assert.Equal(Parameters(en), Parameters(localized[key]));
                Assert.Equal(en.Count(c => c == '\n'), localized[key].Count(c => c == '\n'));
            }
        }
    }
}
