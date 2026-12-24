using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Layout;
using Avalonia.Platform.Storage;
using TentTimer.Core;
#if WINDOWS
using TentTimer.Platform.Windows;
#endif
using static TentTimer.App.Advanced.AdvancedUi;
using static TentTimer.App.Advanced.Words;

namespace TentTimer.App.Advanced;

/// <summary>Recordings keep their verified target identity. Manual steps cannot fabricate a pointer target.</summary>
internal sealed class StepWindow : Window
{
    static readonly StepKind[] manual = Enum.GetValues<StepKind>().Where(k => k != StepKind.Pointer).ToArray();
    readonly AutomationStep initial;
    readonly ComboBox kind, failure, locked;
    readonly TextBox target, arguments;
    readonly StackPanel fields = new() { Spacing = 14, Margin = new Thickness(1, 4, 12, 8) };
    readonly TextBlock error = Text("", "caption", "DangerBrush");
    readonly TextBlock review = Text("", "caption", "WarningBrush");
    readonly bool wakeAuthentication;
    readonly ToggleButton background = new() { Classes = { "switch" }, VerticalAlignment = VerticalAlignment.Center };
    readonly NumericUpDown wait, timeout;
    readonly NumericUpDown? x, y, ex, ey, dragTime, wheel;
    StepKind Kind => initial.Pointer is null ? manual[Math.Max(0, kind.SelectedIndex)] : StepKind.Pointer;

    internal StepWindow(AutomationStep? original, StepKind suggested = StepKind.Launch, bool wakeAuthentication = false)
    {
        initial = original ?? new AutomationStep { Kind = suggested };
        var heading = Get(original is null ? "Adv.Add" : "Adv.EditStep");
        Prepare(this, heading, 570, 690);
        var content = new Grid { RowDefinitions = new("Auto,*,Auto,Auto"), RowSpacing = 12, Margin = new Thickness(22) };
        error.IsVisible = review.IsVisible = false;
        var form = new StackPanel { Spacing = 14, Margin = fields.Margin };
        fields.Margin = default;
        var scroll = Scroll(form);
        var save = Button("SaveStep", Get("Adv.SaveStep"), "primary", "Icon.Check");
        save.Click += (_, _) => Accept();
        var cancel = Button("CancelStep", Get("Cancel"), "plain");
        cancel.Click += (_, _) => Close();
        var buttons = Actions(cancel, save);
        buttons.HorizontalAlignment = HorizontalAlignment.Right;
        Grid.SetRow(scroll, 1);
        Grid.SetRow(error, 2);
        Grid.SetRow(review, 2);
        Grid.SetRow(buttons, 3);
        content.Children.AddRange([Text(heading, "title"), scroll, error, review, buttons]);
        Content = Space.SpaceEnvironment.Frame(this, content);

        kind = Pick("StepKind", Get("Adv.Choose"), manual.Select(k => Get("Step." + k)),
            Math.Max(0, Array.IndexOf(manual, initial.Kind)));
        target = Field("StepTarget", Get("Adv.Target"), initial.Target);
        arguments = Field("StepArguments", Get("Adv.Arguments"), initial.Arguments);
        arguments.PlaceholderText = null;
        this.wakeAuthentication = wakeAuthentication;
        background.IsChecked = initial.RunInBackground;
        // Authorization belongs to this executable and its exact arguments, not the row.
        void RevokeOnEdit(object? sender, AvaloniaPropertyChangedEventArgs e)
        {
            if (e.Property != TextBox.TextProperty) return;
            background.IsChecked = false;
            error.IsVisible = review.IsVisible = false;
#if WINDOWS
            reviewedReplacement = null;
#endif
        }
        target.PropertyChanged += RevokeOnEdit;
        arguments.PropertyChanged += RevokeOnEdit;
        AdvancedUi.Name(background, "BackgroundLaunch", Get("Adv.NonInteractive"));
        wait = Number("DelayMs", Get("Adv.Delay"), initial.DelayMs, 1, 300000, 100);
        timeout = Number("StepTimeout", Get("Adv.Timeout"), initial.TimeoutSeconds, 1, 300, 1);
        failure = Pick("StepFailure", Get("Adv.OnFail"), Enum.GetValues<OnFailure>().Select(v => Get("OnFailure." + v)),
            (int)initial.OnFailure);
        locked = Pick("StepLocked", Get("Adv.WhenLocked"), Enum.GetValues<WhenLocked>().Select(v => Get("WhenLocked." + v)),
            (int)initial.WhenLocked);
        if (initial.Pointer is { } gesture)
        {
            x = Coordinate("X", gesture.X);
            y = Coordinate("Y", gesture.Y);
            ex = Coordinate("EndX", gesture.EndX);
            ey = Coordinate("EndY", gesture.EndY);
            wheel = Number("WheelDelta", Get("Adv.Wheel"), gesture.WheelDelta, -12000, 12000, 120);
            dragTime = Number("DragDuration", Get("Adv.DragTime"), gesture.DurationMs, 0, 30000, 100);
        }
        // Keep the open picker attached and focused while replacing fields below it.
        if (initial.Pointer is null) form.Children.Add(Labeled(Get("Adv.Choose"), kind));
        form.Children.Add(fields);
        kind.SelectionChanged += (_, _) =>
        {
            if (kind.SelectedIndex < 0) return;
            background.IsChecked = false;
            Rebuild();
            scroll.ScrollToHome();
        };
        Rebuild();
    }

    static NumericUpDown Number(string name, string label, decimal value, decimal min, decimal max, decimal increment)
    {
        var field = new NumericUpDown
        {
            Classes = { "field" }, Minimum = min, Maximum = max, Increment = increment, Value = value,
            FormatString = "0.##", MinWidth = 125, HorizontalAlignment = HorizontalAlignment.Left
        };
        AdvancedUi.Name(field, name, label);
        return field;
    }

    static NumericUpDown Coordinate(string label, double value) =>
        Number("Pointer" + label, label + " %", Math.Round((decimal)value * 100, 2), 0, 100, .25m);
    static StackPanel Labeled(string title, Control body) => Column(6, Text(title, "label"), body);

    void Rebuild()
    {
        error.IsVisible = review.IsVisible = false;
#if WINDOWS
        reviewedReplacement = null;
#endif
        // Clear temporary containers as well as their contents before reusing inputs.
        foreach (var panel in fields.Children.OfType<Panel>().ToArray())
        {
            foreach (var sub in panel.Children.OfType<Panel>()) sub.Children.Clear();
            panel.Children.Clear();
        }
        fields.Children.Clear();
        if (Kind == StepKind.Delay)
        {
            fields.Children.Add(Labeled(Get("Adv.Delay"), wait));
            return;
        }
        if (initial.Pointer is { } p)
        {
            fields.Children.Add(Column(6, Text(PresetWindow.StepLabel(initial), "label"), Text(initial.Target, "caption"),
                Text(Get("Adv.PointerHelp"), "caption"), Text(Get("Adv.Coordinates"), "label")));
            static Grid Position(NumericUpDown left, NumericUpDown right)
            {
                var grid = new Grid { ColumnDefinitions = new("*,*"), ColumnSpacing = 10 };
                var rhs = Labeled("Y", right);
                Grid.SetColumn(rhs, 1);
                grid.Children.AddRange([Labeled("X", left), rhs]);
                return grid;
            }
            if (p.Kind == PointerKind.Drag) fields.Children.Add(Text(Get("Adv.From"), "label"));
            fields.Children.Add(Position(x!, y!));
            if (p.Kind == PointerKind.Drag)
                fields.Children.AddRange([Text(Get("Adv.To"), "label"), Position(ex!, ey!), Labeled(Get("Adv.DragTime"), dragTime!)]);
            if (p.Kind == PointerKind.Wheel) fields.Children.Add(Labeled(Get("Adv.Wheel"), wheel!));
        }
        else
        {
            var label = Get(Kind switch
            {
                StepKind.OpenFile => "Adv.File", StepKind.OpenFolder => "Adv.Folder",
                StepKind.Website => "Adv.Url", _ => "Adv.Exe"
            });
            target.PlaceholderText = label;
            Control input = target;
            if (Kind != StepKind.Website)
            {
                var choose = Tool("BrowseStep", label, "Icon.Folder");
                choose.Click += async (_, _) => await Browse();
                input = Pair(target, choose);
            }
            fields.Children.Add(Labeled(Get("Adv.Target"), input));
        }
        if (Kind == StepKind.Launch)
        {
            fields.Children.Add(Labeled(Get("Adv.Arguments"), arguments));
            fields.Children.Add(Text(Get("Adv.ArgTip"), "caption"));
            fields.Children.Add(Pair(Column(5, Text(Get("Adv.NonInteractive"), "label"),
                Text(Get("Adv.NonInteractiveTip") + (wakeAuthentication ? "" : " " + Get("WakeAuth.Off")), "caption")), background));
        }
        fields.Children.AddRange([Labeled(Get("Adv.Timeout"), timeout), Labeled(Get("Adv.OnFail"), failure),
            Labeled(Get("Adv.WhenLocked"), locked)]);
    }

    async Task Browse()
    {
        try
        {
            var selected = Kind;
            string? path;
            if (selected == StepKind.OpenFolder)
            {
                var folders = await StorageProvider.OpenFolderPickerAsync(new() { AllowMultiple = false, Title = Get("Adv.Folder") });
                path = folders.FirstOrDefault()?.TryGetLocalPath();
            }
            else
            {
                var app = selected != StepKind.OpenFile;
                var files = await StorageProvider.OpenFilePickerAsync(new()
                {
                    Title = Get(app ? "Adv.Exe" : "Adv.File"), AllowMultiple = false,
                    FileTypeFilter = app ? [new FilePickerFileType(".exe") { Patterns = ["*.exe"] }] : [FilePickerFileTypes.All]
                });
                path = files.FirstOrDefault()?.TryGetLocalPath();
            }
            if (path is not null && selected == Kind) target.Text = path;
        }
        catch (Exception) { Fail("BadTarget"); }
    }

    void Fail(string reason)
    {
        review.IsVisible = false;
        error.Text = Get(reason);
        error.IsVisible = true;
    }

#if WINDOWS
    LaunchIdentity? reviewedReplacement;
#endif

    void Accept()
    {
        if (Kind == StepKind.Delay && wait.Value is null || Kind != StepKind.Delay && timeout.Value is null ||
            initial.Pointer is not null && new[] { x, y, ex, ey, dragTime, wheel }.Any(n => n?.Value is null))
        {
            Fail("InvalidStep");
            return;
        }
        var pointer = initial.Pointer;
        if (pointer is not null)
        {
            // Preserve sub-pixel precision if only the timeout changed. A manual edit of a
            // point invalidates the recorded physical fallback for that point.
            static double Updated(NumericUpDown input, double original) =>
                input.Value == Math.Round((decimal)original * 100, 2) ? original : (double)input.Value!.Value / 100;
            var startX = Updated(x!, pointer.X);
            var startY = Updated(y!, pointer.Y);
            var endX = Updated(ex!, pointer.EndX);
            var endY = Updated(ey!, pointer.EndY);
            pointer = pointer with
            {
                OriginalPoint = startX == pointer.X && startY == pointer.Y ? pointer.OriginalPoint : null,
                OriginalEnd = endX == pointer.EndX && endY == pointer.EndY ? pointer.OriginalEnd : null,
                X = startX, Y = startY, EndX = endX, EndY = endY,
                DurationMs = (int)dragTime!.Value!.Value, WheelDelta = (int)wheel!.Value!.Value
            };
        }
        var value = initial with
        {
            Kind = Kind, Target = Kind == StepKind.Delay ? "" : target.Text?.Trim() ?? "",
            Arguments = Kind == StepKind.Launch ? arguments.Text?.Trim() ?? "" : "",
            DelayMs = (int)(wait.Value ?? 2000), TimeoutSeconds = (int)(timeout.Value ?? 30),
            WhenLocked = (WhenLocked)locked.SelectedIndex, OnFailure = (OnFailure)failure.SelectedIndex,
            RunInBackground = Kind == StepKind.Launch && background.IsChecked == true, Pointer = pointer,
            LaunchIdentity = null
        };
        if (value.Validate() is { } issue) { Fail(issue); return; }
        if (value.Kind == StepKind.Launch)
        {
#if WINDOWS
            try
            {
                var identity = WindowsLaunchSecurity.Authorize(value.Target);
                var replacement = initial.Kind == StepKind.Launch && initial.Target.Length > 0;
                if ((replacement || identity.SharedAccessHash is not null) &&
                    initial.LaunchIdentity != identity && reviewedReplacement != identity)
                {
                    // Review the exact file and grants again on the confirming click.
                    reviewedReplacement = identity;
                    // Editing the target already revoked the previous permission. Keep
                    // an explicit opt-in the user made after selecting the new target.
                    if (string.Equals(initial.Target, value.Target, StringComparison.OrdinalIgnoreCase))
                        background.IsChecked = false;
                    error.IsVisible = false;
                    review.Text = identity.SharedAccessHash is null ? Get("LaunchReview")
                        : Get("SharedLaunchWarning") + " " + Get("LaunchReview");
                    review.IsVisible = true;
                    return;
                }
                value = value with { LaunchIdentity = identity };
            }
            catch (StepException e) { Fail(e.Code); return; }
#else
            Fail("BadProgram");
            return;
#endif
        }
        Close(value);
    }
}
