using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Layout;
using Avalonia.VisualTree;
using TentTimer.App.ShutdownAudit;
using TentTimer.App.ViewModels;
using TentTimer.Core;
using static TentTimer.App.Advanced.AdvancedUi;
using static TentTimer.App.Advanced.Words;

namespace TentTimer.App.Advanced;

/// <summary>Built on demand. Opening this page starts no timers, process enumeration or recording.</summary>
internal sealed class AdvancedPage : UserControl
{
    readonly Window owner;
    readonly MainViewModel model;
    readonly AutomationStore? store;
    readonly StackPanel sections = new() { Spacing = 18, Margin = new Thickness(1, 2, 14, 28) };
    readonly List<Action> refresh = [];
    AutomationConfig config = new();
    bool busy;
    AutomationOptions Options => config.Options;

    internal AdvancedPage(MainViewModel model, Window owner)
    {
        this.owner = owner;
        this.model = model;
        if (OperatingSystem.IsWindows()) store = AutomationFeature.Store(model.Runtime);
        Content = Scroll(sections);
        Build();
    }

    void Build()
    {
        refresh.Clear();
        sections.Children.Clear();
        if (store is null)
        {
            sections.Children.Add(Text(Get("Adv.Windows"), "caption"));
            return;
        }
        try { config = store.Load(); }
        catch (Exception e) when (AutomationFeature.StorageError(e))
        {
            if (e.Message is "UnsafeStorage" or "AuthorityUnavailable")
            {
                sections.Children.AddRange([AuditFeature.CreateSettings(model.Runtime, owner),
                    Section("Icon.Warning", Get("Adv.Presets"), Text(Get("UnsafeStorage")))]);
                return;
            }
            var reset = Button("ResetBrokenPresets", Get("Adv.Reset"), "danger");
            reset.Click += async (_, _) =>
            {
                if (!await Confirm(owner, Get("Adv.Reset"), Get("Adv.ResetAsk"), Get("Adv.Reset"), true)) return;
                if (!this.IsAttachedToVisualTree()) return;
                try { store.Save(new AutomationConfig(), reset: true); Build(); }
                catch (Exception ex) when (AutomationFeature.StorageError(ex)) { model.Error = Get("Adv.SaveFailed"); }
            };
            sections.Children.AddRange([AuditFeature.CreateSettings(model.Runtime, owner),
                Section("Icon.Warning", Get("Adv.Presets"), Text(Get("ConfigInvalid")), reset)]);
            return;
        }

        var audit = AuditFeature.CreateSettings(model.Runtime, owner);
        var count = Text("", "caption");
        var library = Button("ManagePresets", Get("Adv.Presets"), "primary", "Icon.Play");
        library.Click += async (_, _) => await Edit(false);
        var history = Button("AutomationHistory", Get("Adv.Log"), "tonal", "Icon.History");
        history.Click += async (_, _) => await new AutomationHistory(model.Runtime).ShowDialog(owner);
        var wakeHelp = Text(Get("Adv.NeedWake"), "caption");
        refresh.Add(() =>
        {
            count.Text = Format("Adv.Count", config.Presets.Length);
            var review = config.Presets.Any(p => p.RequiresReview);
            wakeHelp.IsVisible = review || !Options.WakeEnabled;
            wakeHelp.Text = Get(review ? "PresetReview" : "Adv.NeedWake");
        });

        var wake = Section("Icon.Wake", Get("Adv.Presets"),
            Switch("WakeAutomationToggle", "Adv.Automation", "Adv.AutomationTip",
                o => o.WakeEnabled, (o, v) => o with { WakeEnabled = v }),
            Column(10, Actions(library, history), count, wakeHelp),
            Switch("LaunchAppsToggle", "Adv.AllowLaunch", "Adv.LaunchTip",
                o => o.AllowLaunch, (o, v) => o with { AllowLaunch = v }, true),
            Switch("AllowAwakeToggle", "Adv.AllowAwake", "Adv.AwakeTip",
                o => o.WhenAlreadyAwake, (o, v) => o with { WhenAlreadyAwake = v }, true),
            WakeAuthenticationRow(),
            TimeoutPicker());

        var recordAction = Button("RecordPreset", Get("Interaction.Start"), "tonal", "Icon.Record");
        recordAction.Click += async (_, _) => await Edit(true);
        var recordHelp = Text("", "caption");
        refresh.Add(() =>
        {
            recordAction.IsEnabled = Options.RecordEnabled;
            recordHelp.IsVisible = !Options.RecordEnabled;
            recordHelp.Text = Get(Options.WakeEnabled ? "Adv.NeedRecord" : "Adv.NeedWake");
        });
        var recording = Section("Icon.Record", Get("Adv.Record"),
            Switch("RecordingToggle", "Adv.RecordEnable", "Adv.RecordTip",
                o => o.RecordEnabled, (o, v) => o with { RecordEnabled = v }, true),
            Switch("ReplayToggle", "Adv.Replay", "Adv.ReplayTip",
                o => o.AutoReplay, (o, v) => o with { AutoReplay = v }, true),
            Column(6, recordAction, recordHelp));

        Button Jump(string name, string key, Control target)
        {
            var jump = Button(name, Get(key), "chip");
            jump.Click += (_, _) =>
            {
                // Transfer focus before scrolling: the next pointer press must not bring a previous
                // off-screen control back under the pointer (including an accessibility invocation).
                if (Content is not ScrollViewer scroll) return;
                var first = target.GetVisualDescendants().OfType<Control>().FirstOrDefault(c =>
                    c.Focusable && c.IsEffectivelyVisible && c.IsEffectivelyEnabled);
                first?.Focus();
                if (target.TranslatePoint(default, sections) is { } p)
                    scroll.Offset = new Vector(0, Math.Max(0, p.Y - 6));
            };
            return jump;
        }
        sections.Children.Add(Actions(Jump("JumpAudit", "Audit.Preflight", audit),
            Jump("JumpWake", "Adv.Presets", wake), Jump("JumpRecord", "Adv.Record", recording)));
        if (model.Runtime.Settings.DryRun)
            sections.Children.Add(Text(Get("Adv.Dry"), "caption", "WarningBrush"));
        sections.Children.AddRange([audit, wake, recording]);
        UpdateControls();
    }

    async Task Edit(bool record)
    {
        if (record && !Options.RecordEnabled) return;
        await new PresetWindow(model, false, null, record).ShowDialog(owner);
        if (!this.IsAttachedToVisualTree() || store is null) return;
        try { config = store.Load(); UpdateControls(); }
        catch (Exception e) when (AutomationFeature.StorageError(e)) { Build(); }
    }

    void UpdateControls()
    {
        busy = true;
        try { foreach (var action in refresh) action(); }
        finally { busy = false; }
    }

    void Change(AutomationOptions options)
    {
        if (busy || store is null) return;
        try { config = store.Save(config with { Options = options }); }
        catch (Exception e) when (AutomationFeature.StorageError(e))
        {
            model.Error = Get(e.Message switch
            {
                "UnsafeStorage" or "AuthorityUnavailable" => "UnsafeStorage",
                "Changed" => "Changed",
                _ => "Adv.SaveFailed"
            });
            Build();
            return;
        }
        UpdateControls();
    }

    Control Switch(string id, string titleKey, string helpKey, Func<AutomationOptions, bool> value,
        Func<AutomationOptions, bool, AutomationOptions> assign, bool needsWake = false,
        Func<Task<bool>>? confirmEnable = null)
    {
        var title = Text(Get(titleKey), "label");
        var hint = Text(Get(helpKey), "caption");
        var toggle = new ToggleButton { Classes = { "switch" }, VerticalAlignment = VerticalAlignment.Center };
        AdvancedUi.Name(toggle, id, Get(titleKey));
        bool Available() => !needsWake || Options.WakeEnabled;
        var pending = false;
        toggle.Click += async (_, _) =>
        {
            if (pending || busy || !Available()) return;
            var desired = toggle.IsChecked == true;
            if (desired && confirmEnable is not null)
            {
                var revision = config.Revision;
                pending = true;
                toggle.IsChecked = value(Options);
                toggle.IsEnabled = false;
                try
                {
                    if (!await confirmEnable() || !toggle.IsAttachedToVisualTree() ||
                        revision != config.Revision || !Available()) return;
                }
                catch (Exception e) when (AutomationFeature.StorageError(e))
                {
                    model.Error = Get("Adv.SaveFailed");
                    return;
                }
                finally { pending = false; UpdateControls(); }
            }
            Change(assign(Options, desired));
        };
        refresh.Add(() =>
        {
            var available = Available();
            toggle.IsEnabled = !pending && available;
            toggle.IsChecked = value(Options);
            // The prerequisite appears once per section, and stays available to assistive tools on each switch.
            hint.IsVisible = available;
            AutomationProperties.SetHelpText(toggle, Get(available ? helpKey : "Adv.NeedWake"));
            title.Opacity = toggle.IsEnabled ? 1 : .7;
        });
        return SettingRow(title, hint, toggle);
    }

    static Grid SettingRow(TextBlock title, TextBlock hint, Control input)
    {
        var labels = Column(5, title, hint);
        labels.VerticalAlignment = VerticalAlignment.Center;
        return Pair(labels, input);
    }

    Control WakeAuthenticationRow()
    {
        var permissions = Text("", "caption", "OnSoftBrush");
        permissions.Name = "WakePermissionSummary";
        var summary = Card(Column(5, Text(Get("WakeAuth.Access"), "label", "OnSoftBrush"),
            permissions, Text(Get("WakeAuth.Order"), "caption")), pad: 14);
        refresh.Add(() =>
        {
            summary.IsVisible = Options.WakeEnabled;
            if (!summary.IsVisible) return;
            var steps = config.Presets.SelectMany(p => p.Steps).Where(step => step.Enabled)
                .Select(step => WakeAccess.Classify(step, Options)).ToArray();
            permissions.Text = Format("WakeAuth.Count", steps.Count(p => p == SessionRequirement.Background),
                steps.Count(p => p == SessionRequirement.Interactive), steps.Count(p => p == SessionRequirement.PermissionMissing));
        });
        return Column(12, Switch("WakeAuthenticationToggle", "WakeAuth.Title", "WakeAuth.Hint",
            o => o.WakeAuthentication, (o, v) => o with { WakeAuthentication = v }, needsWake: true,
            confirmEnable: () => Confirm(owner, Get("WakeAuth.Title"), Get("WakeAuth.Consent"), Get("WakeAuth.Allow"))),
            summary);
    }

    Control TimeoutPicker()
    {
        int[] minutes = [1, 3, 5, 10, 15, 20];
        var label = Text(Get("Adv.UnlockWait"), "label");
        var hint = Text(Get("Adv.UnlockTip"), "caption");
        var box = Pick("UnlockWait", label.Text!, minutes.Select(m => Format("Minutes", m)));
        box.MaxWidth = 165;
        box.MinWidth = 96;
        box.HorizontalAlignment = HorizontalAlignment.Left;
        box.SelectionChanged += (_, _) =>
        {
            if (!busy && box.SelectedIndex >= 0)
            {
                var seconds = minutes[box.SelectedIndex] * 60;
                if (seconds != Options.UnlockTimeoutSeconds) Change(Options with { UnlockTimeoutSeconds = seconds });
            }
        };
        refresh.Add(() =>
        {
            box.IsEnabled = Options.WakeEnabled;
            box.SelectedIndex = Array.IndexOf(minutes, Options.UnlockTimeoutSeconds / 60);
            hint.IsVisible = Options.WakeEnabled;
            AutomationProperties.SetHelpText(box, Get(Options.WakeEnabled ? "Adv.UnlockTip" : "Adv.NeedWake"));
        });
        return SettingRow(label, hint, box);
    }
}
