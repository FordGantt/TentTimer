using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Layout;
using Avalonia.Media;
using TentTimer.Core;
using U = TentTimer.App.Advanced.AdvancedUi;
using W = TentTimer.App.Advanced.Words;

namespace TentTimer.App.ShutdownAudit;

/// <summary>Two sections placed in the advanced page's own scrolling viewport.</summary>
internal sealed class AuditSettings : StackPanel
{
    readonly AuditPreferences preferences;
    ShutdownAuditOptions current = new();
    readonly ToggleButton detect = Switch("AuditDetect", "Audit.Detect");
    readonly ToggleButton start = Switch("AuditSignIn", "Audit.SignIn");
    readonly ToggleButton wake = Switch("AuditResume", "Audit.Resume");
    readonly TextBlock ignoresHint = U.Text("", "caption");
    readonly TextBlock signInHint = U.Text("", "caption");
    readonly TextBlock resumeHint = U.Text("", "caption");
    readonly TextBlock message = U.Text("", "caption", "DangerBrush");
    readonly TextBlock saved = U.Text(W.Get("Audit.Saved"), "caption", "OnSoftBrush");
    readonly TextBox ignores = U.Field("AuditIgnoredApps", "chrome.exe, Code.exe", "", 52_000);
    readonly Button saveIgnore = U.Button("AuditSaveIgnore", W.Get("Save"), "tonal");
    readonly NumericUpDown days = new()
    {
        Minimum = 1, Maximum = ShutdownAuditOptions.MaxRetentionDays, FormatString = "0",
        ClipValueToMinMax = true, Increment = 1, Classes = { "field" },
    };
    readonly Button saveDays = U.Button("AuditSaveRetention", W.Get("Save"), "tonal");

    internal AuditSettings(AuditPreferences preferences, Window owner)
    {
        this.preferences = preferences;
        Spacing = 20;
        message.IsVisible = saved.IsVisible = false;
        ReadPreferences();
        ignores.Text = IgnoreText;
        ignores.TextWrapping = TextWrapping.Wrap;
        ignores.MaxHeight = 124;
        AutomationProperties.SetName(ignores, W.Get("Audit.Ignore"));
        U.Name(days, "AuditDays", W.Get("Audit.Retention"));
        days.Value = current.RetentionDays;
        var history = U.Button("AuditHistory", W.Get("Audit.View"), "tonal", "Icon.History");
        history.Click += async (_, _) => await new AuditHistory(preferences.Archive).ShowDialog(owner);

        detect.Click += (_, _) => Save(current with { Detect = detect.IsChecked == true });
        start.Click += (_, _) => Save(current with { RemindAtSignIn = start.IsChecked == true });
        wake.Click += (_, _) => Save(current with { RemindAfterResume = wake.IsChecked == true });
        ignores.TextChanged += (_, _) =>
        {
            saveIgnore.IsEnabled = current.Detect && ignores.Text != IgnoreText;
            if (saveIgnore.IsEnabled) saved.IsVisible = false;
        };
        saveIgnore.Click += (_, _) =>
        {
            var raw = ignores.Text ?? "";
            if (!ShutdownAuditOptions.TryParseIgnore(raw, out var values))
            {
                Error(W.Format("Audit.IgnoreError", ShutdownAuditOptions.MaxIgnored));
                ignores.Focus();
                return;
            }
            if (!Save(current with { Ignore = values })) return;
            ignores.Text = IgnoreText;
            saveIgnore.IsEnabled = false;
            saved.IsVisible = true;
        };
        days.ValueChanged += (_, _) => saveDays.IsEnabled = days.Value is not null && days.Value != current.RetentionDays;
        saveDays.Click += async (_, _) =>
        {
            if (days.Value is not { } value) return;
            if (value < current.RetentionDays && !await U.Confirm(owner, W.Get("Audit.Retention"),
                    W.Get("Audit.Expire"), W.Get("Save"), danger: true))
            {
                days.Value = current.RetentionDays;
                return;
            }
            if (!Save(current with { RetentionDays = (int)value })) days.Value = current.RetentionDays;
        };

        var scope = U.Text(W.Get(OperatingSystem.IsWindows() ? "Audit.Scope" : "Audit.Windows"), "caption");
        var ignoreActions = U.Actions(saveIgnore, saved);
        Children.Add(U.Section("Icon.System", W.Get("Audit.Preflight"),
            ToggleRow(detect, "Audit.Detect", scope),
            U.Column(8, U.Text(W.Get("Audit.Ignore"), "label"), ignoresHint, ignores, ignoreActions, message)));
        Children.Add(U.Section("Icon.History", W.Get("Audit.Logs"),
            ToggleRow(start, "Audit.SignIn", signInHint),
            ToggleRow(wake, "Audit.Resume", resumeHint),
            U.Column(8, U.Text(W.Get("Audit.Retention"), "label"), U.Text(W.Get("Audit.Expire"), "caption"),
                U.Actions(days, saveDays)),
            history));
        Refresh();
    }

    string IgnoreText => string.Join(", ", current.Ignore);

    static ToggleButton Switch(string id, string key)
    {
        var toggle = new ToggleButton { Classes = { "switch" } };
        U.Name(toggle, id, W.Get(key));
        return toggle;
    }

    static Grid ToggleRow(ToggleButton toggle, string title, TextBlock hint)
    {
        var text = U.Column(5, U.Text(W.Get(title), "label"), hint);
        text.VerticalAlignment = VerticalAlignment.Center;
        return U.Pair(text, toggle);
    }

    void ReadPreferences()
    {
        try
        {
            current = preferences.Archive.Options(out var damaged);
            if (damaged) Error(W.Get("Audit.Damaged"));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Error(W.Get("Audit.Error"));
        }
    }

    void Refresh()
    {
        var supported = OperatingSystem.IsWindows();
        detect.IsEnabled = supported;
        bool available = supported && current.Detect;
        detect.IsChecked = current.Detect;
        start.IsChecked = current.RemindAtSignIn;
        wake.IsChecked = current.RemindAfterResume;
        start.IsEnabled = wake.IsEnabled = ignores.IsEnabled = available;
        saveIgnore.IsEnabled = available && ignores.Text != IgnoreText;
        saveDays.IsEnabled = days.Value is not null && days.Value != current.RetentionDays;
        var needed = supported ? "Audit.EnableFirst" : "Audit.Windows";
        ignoresHint.Text = W.Get(available ? "Audit.IgnoreHint" : needed);
        signInHint.Text = W.Get(available ? "Audit.SignInHelp" : needed);
        resumeHint.Text = W.Get(available ? "Audit.ResumeHelp" : needed);
        resumeHint.IsVisible = available;
        AutomationProperties.SetHelpText(ignores, ignoresHint.Text!);
        AutomationProperties.SetHelpText(start, signInHint.Text!);
        AutomationProperties.SetHelpText(wake, resumeHint.Text!);
    }

    void Error(string text)
    {
        message.Text = text;
        message.IsVisible = true;
        saved.IsVisible = false;
    }

    bool Save(ShutdownAuditOptions next)
    {
        message.IsVisible = saved.IsVisible = false;
        try
        {
            preferences.Update(next);
            current = next.Normalize();
            return true;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            ReadPreferences();
            Error(W.Get("Audit.Error"));
            return false;
        }
        finally { Refresh(); }
    }
}
