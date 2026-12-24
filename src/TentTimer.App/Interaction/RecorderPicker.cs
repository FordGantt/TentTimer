using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media;
using Avalonia.Platform.Storage;
using TentTimer.App.Advanced;
using TentTimer.Core;
using UI = TentTimer.App.Advanced.AdvancedUi;

namespace TentTimer.App.Interaction;

internal sealed record AppChoice(string Path, int ProcessId);

internal sealed class RecorderPicker : Window
{
    static readonly int[] minutes = [1, 2, 5];
    readonly StackPanel list = UI.Column(6);
    readonly ComboBox duration;
    readonly TextBlock status = UI.Text("", "caption");
    readonly TextBlock chosenFile = UI.Text("", "caption");
    readonly Button refresh = UI.Button("RefreshRecorder", T("Refresh"), "tonal", "Icon.Restart");
    readonly Button start = UI.Button("StartRecorder", T("Start"), "primary");
    readonly Button remove = UI.Tool("ForgetLaunch", T("Remove"), "Icon.Close");
    readonly Func<Task<IReadOnlyList<AppChoice>>> findApps;
    internal HashSet<int> Selected { get; } = [];
    internal LaunchIdentity? LaunchApproval { get; private set; }
    internal TimeSpan Limit => TimeSpan.FromMinutes(minutes[Math.Max(0, duration.SelectedIndex)]);
    bool loading;

    static string T(string key) => Words.Get("Interaction." + key);

    public RecorderPicker(bool allowLaunch, Func<Task<IReadOnlyList<AppChoice>>> loadApps)
    {
        findApps = loadApps;
        UI.Prepare(this, T("Title"), 610, 700);
        var title = UI.Pair(UI.Card(UI.Icon("Icon.Shield", 22), "PrimarySoftBrush", 10, 15),
            UI.Text(T("Title"), "title"), true);
        var head = UI.Column(10, title, UI.Text(T("Permission")), UI.Text(T("Privacy"), "caption"));
        var choice = UI.Pair(UI.Text(T("Choose"), "label"), refresh);
        var apps = UI.Card(list);
        var launch = UI.Column(8);
        if (allowLaunch)
        {
            var choose = UI.Button("ChooseRecorderExe", T("Browse"), "tonal", "Icon.Folder");
            choose.Click += async (_, _) =>
            {
                choose.IsEnabled = false;
                try { await SelectProgram(); }
                catch (Exception) { status.Text = T("LaunchError"); }
                finally { choose.IsEnabled = true; }
            };
            remove.Click += (_, _) => SetLaunch(null);
            SetLaunch(null);
            launch.Children.AddRange([UI.Pair(choose, remove), chosenFile, UI.Text(T("AddLaunch"), "caption")]);
        }
        else launch.Children.Add(UI.Text(T("LaunchOff"), "caption"));
        duration = UI.Pick("RecorderDuration", T("Limit"),
            minutes.Select(m => Words.Format("Interaction.Minute", m)), 1);
        duration.MinWidth = 100;
        var body = UI.Column(12, head, choice, apps, launch, new Border { Classes = { "divider" } },
            UI.Pair(UI.Text(T("Limit"), "label"), duration), UI.Text(T("CountLimit"), "caption"));
        body.Margin = new Thickness(24, 22, 16, 12);
        var cancel = UI.Button("CancelRecorder", T("Cancel"), "plain");
        cancel.IsCancel = true;
        cancel.Click += (_, _) => Close(false);
        start.Click += (_, _) => { if (start.IsEnabled) Close(true); };
        refresh.Click += async (_, _) => await RefreshList();
        Opened += async (_, _) => await RefreshList();
        var actions = UI.Actions(cancel, start);
        actions.HorizontalAlignment = HorizontalAlignment.Right;
        var footer = UI.Column(8, new Border { Classes = { "divider" } }, status, actions);
        footer.Margin = new Thickness(24, 0, 24, 16);
        var layout = new Grid { RowDefinitions = new("*,Auto") };
        Grid.SetRow(footer, 1);
        layout.Children.AddRange([UI.Scroll(body), footer]);
        Content = Space.SpaceEnvironment.Frame(this, layout);
        UpdateButtons();
    }

    async Task RefreshList()
    {
        if (loading) return;
        refresh.IsEnabled = false;
        loading = true;
        list.Children.Clear();
        Selected.Clear();
        UpdateButtons();
        try
        {
            var apps = await findApps();
            foreach (var app in apps)
            {
                var name = $"{Path.GetFileName(app.Path)}   ·   {app.ProcessId}";
                var caption = UI.Text(app.Path, "caption");
                caption.TextTrimming = TextTrimming.CharacterEllipsis;
                caption.TextWrapping = TextWrapping.NoWrap;
                caption.FlowDirection = FlowDirection.LeftToRight;
                var box = new CheckBox
                {
                    Content = UI.Column(3, UI.Text(name, "label"), caption),
                    HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch,
                    Padding = new Thickness(6, 6), MinHeight = 48
                };
                UI.Name(box, "RecorderTarget" + app.ProcessId, name);
                ToolTip.SetTip(box, app.Path);
                box.IsCheckedChanged += (_, _) =>
                {
                    if (box.IsChecked == true) Selected.Add(app.ProcessId);
                    else Selected.Remove(app.ProcessId);
                    UpdateButtons();
                };
                list.Children.Add(box);
            }
            if (apps.Count == 0) list.Children.Add(UI.Text(T("Empty"), "caption"));
        }
        catch (Exception) { list.Children.Add(UI.Text(T("Unavailable"), "caption", "WarningBrush")); }
        finally
        {
            loading = false;
            refresh.IsEnabled = true;
            UpdateButtons();
        }
    }

    async Task SelectProgram()
    {
        if (!StorageProvider.CanOpen) { status.Text = T("LaunchError"); return; }
        var files = await StorageProvider.OpenFilePickerAsync(new FilePickerOpenOptions
        {
            Title = T("Browse"), AllowMultiple = false,
            FileTypeFilter = [new FilePickerFileType("Windows · .exe") { Patterns = ["*.exe"] }]
        });
        using var file = files.FirstOrDefault();
        if (file is null) return;
        if (file.TryGetLocalPath() is not { } path ||
            new AutomationStep { Kind = StepKind.Launch, Target = path }.Validate() is not null)
        {
            SetLaunch(null);
            status.Text = T("Invalid");
            return;
        }
        SetLaunch(null);
#if WINDOWS
        try
        {
            // Bind the file selected in the picker. Pressing Start must never approve
            // a replacement that arrived while the user was choosing other apps.
            var approval = await Task.Run(() => Platform.Windows.WindowsLaunchSecurity.Authorize(path));
            if (IsVisible) SetLaunch(approval);
        }
        catch (StepException error) { status.Text = Words.Get(error.Code); }
#endif
    }

    void SetLaunch(LaunchIdentity? approval)
    {
        LaunchApproval = approval;
        chosenFile.Text = approval?.CanonicalPath;
        chosenFile.IsVisible = remove.IsVisible = approval is not null;
        UpdateButtons();
    }

    void UpdateButtons()
    {
        start.IsEnabled = !loading && (Selected.Count > 0 || LaunchApproval is not null);
        status.Text = LaunchApproval?.SharedAccessHash is not null
            ? Words.Get("SharedLaunchWarning")
            : start.IsEnabled ? "" : T("Select");
        status.IsVisible = true;
        AutomationProperties.SetHelpText(start, status.Text);
    }
}
