using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Layout;
using Avalonia.Threading;
using TentTimer.App.Interaction;
using TentTimer.App.ViewModels;
using TentTimer.Core;
using static TentTimer.App.Advanced.AdvancedUi;
using static TentTimer.App.Advanced.Words;

namespace TentTimer.App.Advanced;

/// <summary>A local draft. The only implicit changes on entry are visual selections.</summary>
internal sealed partial class PresetWindow : Window
{
    readonly MainViewModel model;
    readonly AutomationStore store;
    readonly bool choose;
    readonly Guid? selected;
    readonly TextBlock error = Text("", "caption", "DangerBrush");
    readonly TextBlock title = Text("", "title");
    readonly Button back = Tool("PresetBack", Get("Adv.List"), "Icon.Back");
    readonly ContentControl page = new() { HorizontalContentAlignment = HorizontalAlignment.Stretch,
        VerticalContentAlignment = VerticalAlignment.Stretch };
    readonly ContentControl footer = new() { HorizontalContentAlignment = HorizontalAlignment.Stretch };
    readonly CancellationTokenSource lifetime = new();
    AutomationConfig config = new();
    WakePreset? initial;
    TextBox? presetName;
    readonly List<AutomationStep> steps = [];
    readonly StackPanel rows = new() { Spacing = 8, Margin = new Thickness(1, 2, 14, 8) };
    readonly ScrollViewer list;
    readonly StackPanel flow = new() { Spacing = 10 };
    bool asking, closing, interacting;

    internal static async Task<PresetChoice?> ChooseAsync(Window owner, MainViewModel vm, Guid? id)
    {
        if (!OperatingSystem.IsWindows()) return null;
        return await new PresetWindow(vm, true, id, false).ShowDialog<PresetChoice?>(owner);
    }

    internal PresetWindow(MainViewModel model, bool choose, Guid? selected, bool record)
    {
        this.model = model;
        this.choose = choose;
        this.selected = selected;
        store = AutomationFeature.Store(model.Runtime);
        Prepare(this, Get("Adv.Presets"), 850, 744);
        list = Scroll(flow);
        title.VerticalAlignment = VerticalAlignment.Center;
        back.Click += async (_, _) => { if (await CanLeave()) Library(); };
        var layout = new Grid { RowDefinitions = new("Auto,*,Auto,Auto"), Margin = new Thickness(22), RowSpacing = 12 };
        back.Margin = new Thickness(0, 0, 12, 0);
        var header = Pair(back, title, fixedLeft: true, gap: 0);
        Grid.SetRow(page, 1);
        Grid.SetRow(error, 2);
        Grid.SetRow(footer, 3);
        layout.Children.AddRange([header, page, error, footer]);
        Content = Space.SpaceEnvironment.Frame(this, layout);
        Closing += (_, e) =>
        {
            if (closing || e.CloseReason == WindowCloseReason.OSShutdown || !Dirty && !interacting) return;
            e.Cancel = true;
            if (!interacting && !asking) Dispatcher.UIThread.Post(async () =>
            {
                if (!await CanLeave()) return;
                closing = true;
                Close();
            });
        };
        Closed += (_, _) => { lifetime.Cancel(); lifetime.Dispose(); };
        Opened += async (_, _) =>
        {
            Library();
            if (record && config.Options.RecordEnabled)
            {
                StartDraft(null);
                await Capture();
            }
        };
    }

    bool Dirty => initial is not null &&
        (initial.Name != presetName?.Text || !initial.Steps.SequenceEqual(steps));

    async Task<bool> CanLeave()
    {
        if (asking || interacting) return false;
        if (!Dirty) return true;
        asking = true;
        try { return await Confirm(this, Get("Adv.Unsaved"), Get("Adv.UnsavedBody"), Get("Adv.Drop"), true); }
        finally { asking = false; }
    }

    protected override void OnKeyDown(KeyEventArgs e)
    {
        base.OnKeyDown(e);
        if (e.Handled || interacting || asking) return;
        if (e.Key == Key.Escape)
        {
            if (dragging is not null) CancelMove();
            else if (initial is null) Close();
            else back.RaiseEvent(new Avalonia.Interactivity.RoutedEventArgs(Avalonia.Controls.Button.ClickEvent));
            e.Handled = true;
        }
        else if (e.KeyModifiers == KeyModifiers.Control && e.Key == Key.S && initial is not null)
        {
            SaveDraft();
            e.Handled = true;
        }
    }

    void Message(string? code = null)
    {
        error.Text = code is null ? "" : Get(code);
        error.IsVisible = code is not null;
    }

    static Control Hint(string key) => Card(Text(Get(key), "caption", "OnSoftBrush"), "PrimarySoftBrush", 12, 15);

    void Library()
    {
        CancelMove();
        initial = null;
        presetName = null;
        steps.Clear();
        flow.Children.Clear();
        rows.Children.Clear();
        Message();
        back.IsVisible = false;
        title.Text = Get("Adv.Presets");
        var items = new StackPanel { Spacing = 12, Margin = new Thickness(0, 2, 14, 8) };
        page.Content = Scroll(items);
        footer.Content = null;
        try { config = store.Load(); }
        catch (Exception e) when (AutomationFeature.StorageError(e)) { Message("ConfigInvalid"); return; }
        if (!config.Options.WakeEnabled) items.Children.Add(Hint("Adv.DisabledPreset"));
        else if (model.Runtime.Settings.DryRun) items.Children.Add(Hint("Adv.Dry"));
        if (config.Presets.Length == 0)
            items.Children.Add(Section("Icon.Library", Get("Adv.Empty"), Text(Get("Adv.EmptyHelp"), "caption")));
        foreach (var preset in config.Presets)
        {
            var id = preset.Id.ToString("N");
            var active = preset.Id == selected;
            var edit = Tool("EditPreset" + id, Get("Adv.Edit"), "Icon.Edit");
            edit.Click += (_, _) => StartDraft(preset);
            var delete = Tool("DeletePreset" + id, Get("Delete"), "Icon.Delete");
            delete.Classes.Add("remove");
            delete.Click += async (_, _) => await Delete(preset);
            var buttons = Actions(edit, delete);
            buttons.VerticalAlignment = VerticalAlignment.Center;
            var summary = Column(4, Text(preset.Name, "label"), Text(Format("Adv.Steps", preset.Steps.Length), "caption"));
            summary.VerticalAlignment = VerticalAlignment.Center;
            if (preset.RequiresReview) summary.Children.Add(Text(Get("PresetReview"), "caption", "WarningBrush"));
            var entry = Column(12, Pair(Pair(AdvancedUi.Icon(active ? "Icon.Check" : "Icon.Play"), summary, true), buttons));
            if (choose)
            {
                var select = Button("UsePreset" + id, Get("Adv.Use"), active ? "tonal" : "primary", "Icon.Check");
                select.Click += (_, _) => Close(new PresetChoice(preset.Id));
                entry.Children.Add(select);
            }
            items.Children.Add(Card(entry, active ? "PrimarySoftBrush" : "SurfaceBrush"));
        }

        var create = Button("NewPreset", Get("Adv.New"), "primary", "Icon.Add");
        create.Click += (_, _) => StartDraft(null);
        var actions = Actions(create);
        if (choose)
        {
            var none = Button("UnbindPreset", Get("Adv.Unbound"), "plain");
            none.Click += (_, _) => Close(new PresetChoice(null));
            actions.Children.Add(none);
        }
        footer.Content = actions;
        Dispatcher.UIThread.Post(() =>
        {
            if (IsVisible && footer.Content == actions) create.Focus();
        }, DispatcherPriority.Loaded);
    }

    async Task Delete(WakePreset preset)
    {
        try
        {
            var links = model.Runtime.Schedules.All().Count(s => s.WakePresetId == preset.Id);
            if (links > 0)
            {
                error.Text = Format("Adv.Bound", links);
                error.IsVisible = true;
                return;
            }
            if (!await Confirm(this, Get("Adv.DeletePreset"), preset.Name + " · " + Get("Adv.DeleteBody"), Get("Delete"), true)) return;
            if (!IsVisible) return;
            store.Save(config with { Presets = config.Presets.Where(p => p.Id != preset.Id).ToArray() });
            Library();
        }
        catch (Exception e) when (AutomationFeature.StorageError(e)) { Message("Adv.SaveFailed"); }
    }

    void StartDraft(WakePreset? preset)
    {
        if (preset is null && config.Presets.Length >= AutomationConfig.PresetLimit) { Message("TooMany"); return; }
        Message();
        initial = preset ?? new WakePreset();
        steps.Clear();
        steps.AddRange(initial.Steps);
        title.Text = Get(preset is null ? "Adv.New" : "Adv.Edit");
        back.IsVisible = true;
        presetName = Field("PresetName", Get("Adv.Name"), initial.Name, 80);
        var add = Button("AddStep", Get("Adv.Add"), "tonal", "Icon.Add");
        add.Click += async (_, _) => await EditStep(null);
        var record = Button("CaptureActions", Get("Interaction.Start"), "tonal", "Icon.Record");
        record.IsEnabled = config.Options.RecordEnabled;
        AutomationHelp(record, Get("Adv.NeedRecord"));
        record.Click += async (_, _) => await Capture();
        var controls = Actions(add, record);
        var top = Column(8, presetName, controls);
        var hint = !config.Options.WakeEnabled ? "Adv.EnableHint" : model.Runtime.Settings.DryRun ? "Adv.Dry" : null;
        if (hint is not null) top.Children.Add(Text(Get(hint), "caption", "OnSoftBrush"));
        if (!record.IsEnabled && config.Options.WakeEnabled) top.Children.Add(Text(Get("Adv.NeedRecord"), "caption"));

        var content = new Grid { RowDefinitions = new("Auto,*") };
        if (list.Parent is Grid old) old.Children.Remove(list);
        flow.Children.Clear();
        flow.Children.Add(rows);
        Grid.SetRow(list, 1);
        content.Children.AddRange([top, list]);
        page.Content = content;
        // Keep the name and tools pinned when possible. On short displays the same controls
        // scroll with the steps. This leaves space to reach every field even with long labels.
        void FitHeader()
        {
            if (initial is null || page.Content != content || content.Bounds.Height <= 0) return;
            var pinned = content.Bounds.Height >= top.DesiredSize.Height + 176 && content.Bounds.Width >= 510;
            if (pinned != (top.Parent == content))
            {
                if (pinned) { flow.Children.Remove(top); content.Children.Add(top); }
                else { content.Children.Remove(top); flow.Children.Insert(0, top); }
            }
            content.RowSpacing = pinned ? 10 : 0;
        }
        // SizeChanged may run inside StackPanel.ArrangeOverride. Reparent only after that
        // traversal finishes, merging multiple DPI/measure notifications into one pass.
        var queued = false;
        void QueueLayout(object? sender, SizeChangedEventArgs e)
        {
            if (queued) return;
            queued = true;
            Dispatcher.UIThread.Post(() =>
            {
                queued = false;
                FitHeader();
            }, DispatcherPriority.Loaded);
        }
        content.SizeChanged += QueueLayout;
        top.SizeChanged += QueueLayout;
        var preview = Button("PreviewPreset", Get("Adv.Preview"), "tonal", "Icon.Preview");
        preview.Click += async (_, _) => await Run(RunMode.Preview);
        var play = Button("PlayPreset", Get("Adv.Play"), "tonal", "Icon.Play");
        play.IsEnabled = config.Options.WakeEnabled;
        AutomationHelp(play, Get("Adv.NeedWake"));
        play.Click += async (_, _) => await Run(RunMode.Play);
        var save = Button("SavePreset", Get("Adv.Save"), "primary", "Icon.Check");
        save.Click += (_, _) => SaveDraft();
        var buttons = Actions(save, preview, play);
        footer.Content = buttons;
        var previewLabel = preview.Content;
        var playLabel = play.Content;
        bool? compact = null;
        buttons.SizeChanged += (_, e) =>
        {
            var small = e.NewSize.Width < 565 || content.Bounds.Height < 230;
            if (small == compact) return;
            compact = small;
            preview.Content = small ? AdvancedUi.Icon("Icon.Preview") : previewLabel;
            play.Content = small ? AdvancedUi.Icon("Icon.Play") : playLabel;
            ToolTip.SetTip(preview, small ? Get("Adv.Preview") : null);
            if (play.IsEnabled) ToolTip.SetTip(play, small ? Get("Adv.Play") : null);
        };
        RenderSteps();
        list.ScrollToHome();
        Dispatcher.UIThread.Post(() => presetName?.Focus());
    }

    static void AutomationHelp(Control button, string reason)
    {
        if (button.IsEnabled) return;
        Avalonia.Automation.AutomationProperties.SetHelpText(button, reason);
        ToolTip.SetTip(button, reason);
    }

    WakePreset Draft() => initial! with { Name = presetName?.Text?.Trim() ?? "", Steps = steps.ToArray() };

    void SaveDraft()
    {
        if (initial is null || interacting) return;
        var draft = Draft() with { RequiresReview = false };
        if (draft.Steps.Any(s => s is { Enabled: true, Kind: StepKind.Launch, LaunchIdentity: null }))
        {
            Message("LaunchReview");
            return;
        }
        if (draft.Validate() is { } code) { Message(code); return; }
        var items = config.Presets.ToList();
        var index = items.FindIndex(p => p.Id == draft.Id);
        if (index < 0) items.Add(draft);
        else items[index] = draft;
        var next = config with { Presets = items.ToArray() };
        if (next.Validate() is { } reason) { Message(reason); return; }
        try
        {
            config = store.Save(next);
            if (choose) { closing = true; Close(new PresetChoice(draft.Id)); }
            else Library();
        }
        catch (Exception e) when (AutomationFeature.StorageError(e))
        {
            Message(e is InvalidDataException { Message: "Changed" } ? "Changed" : "Adv.SaveFailed");
        }
    }

    async Task Capture()
    {
        if (interacting || initial is null || !config.Options.RecordEnabled) return;
        if (steps.Count >= WakePreset.StepLimit) { Message("BadCount"); return; }
        interacting = true;
        try
        {
            var recorded = await RecorderDialog.RecordAsync(this, lifetime.Token,
                config.Options.AllowLaunch && !model.Runtime.Settings.DryRun, () =>
                {
                    var current = store.Load();
                    return current.Revision == config.Revision && current.Options.RecordEnabled &&
                        current.Options.AllowLaunch && !model.Runtime.Settings.DryRun &&
                        AppSettings.ReadExisting(Path.Combine(model.Runtime.DataDirectory, "settings.json")) is { DryRun: false };
                });
            if (recorded is null || recorded.Count == 0 || !IsVisible) return;
            var additions = WakePreset.FromRecording(recorded).ToArray();
            if (steps.Count + additions.Length > WakePreset.StepLimit) { Message("BadCount"); return; }
            if (additions.Select(s => s.Validate()).FirstOrDefault(x => x is not null) is { } issue) { Message(issue); return; }
            var first = steps.Count;
            steps.AddRange(additions);
            RenderSteps(first);
        }
        catch (OperationCanceledException) { }
        catch (Exception) { Message("Interaction.Unavailable"); }
        finally { interacting = false; }
    }

    async Task EditStep(int? index, StepKind suggested = StepKind.Launch)
    {
        if (interacting || initial is null) return;
        if (index is null && steps.Count >= WakePreset.StepLimit) { Message("BadCount"); return; }
        var step = await new StepWindow(index is { } i ? steps[i] : null, suggested, config.Options.WakeAuthentication).ShowDialog<AutomationStep?>(this);
        if (step is null || !IsVisible) return;
        if (index is { } current) steps[current] = step;
        else steps.Add(step);
        RenderSteps(index ?? steps.Count - 1);
    }

    async Task Run(RunMode mode, int? index = null)
    {
        if (interacting || initial is null) return;
        var preset = Draft();
        if (index is { } row) preset = preset with { Steps = [steps[row]] };
        if (preset.Name.Length == 0) preset = preset with { Name = Get("Adv.New") };
        if (!preset.Steps.Any(s => s.Enabled)) { Message("Adv.NeedEnabled"); return; }
        if (preset.Validate() is { } invalid) { Message(invalid); return; }
        if (mode != RunMode.Preview && preset.RequiresReview) { Message("PresetReview"); return; }
        if (mode != RunMode.Preview && !config.Options.WakeEnabled) { Message("Adv.NeedWake"); return; }
        interacting = true;
        try
        {
            var request = new AutomationRequest(preset, config.Options, mode, model.Runtime.Settings.DryRun);
            if (!request.Simulation && !await Confirm(this, Get("Adv.Check"), Get("Adv.RunAsk"), Get("Adv.YesRun"))) return;
            if (!IsVisible) return;
            var job = new AutomationJob(model.Runtime, config.Revision, request);
            AutomationRun? run;
            if (request.Simulation) run = await job.Start(null, lifetime.Token);
            else
            {
                var progress = new RunPanel(job);
                await progress.ShowDialog(this);
                run = progress.Result;
            }
            if (run is null) { Message("Adv.Stopped"); return; }
            await new RunResults(run, preset).ShowDialog(this);
        }
        catch (Exception e) when (AutomationFeature.StorageError(e)) { Message("Adv.SaveFailed"); }
        catch (OperationCanceledException) { Message("UserStop"); }
        finally { interacting = false; }
    }
}
