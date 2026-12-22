using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Input;
using Avalonia.Layout;
using Avalonia.Threading;
using TentTimer.Core;
using static TentTimer.App.Advanced.AdvancedUi;
using static TentTimer.App.Advanced.Words;

namespace TentTimer.App.Advanced;

internal sealed partial class PresetWindow
{
    sealed record Drag(IPointer Pointer, Control Handle, int Start);
    Drag? dragging;
    int landing = -1;
    IDisposable? highlight;
    internal static string StepLabel(AutomationStep step) =>
        step.Pointer is { } gesture ? Get("Pointer." + gesture.Kind) : Get("Step." + step.Kind);

    internal static string Describe(AutomationStep step)
    {
        if (step.Kind == StepKind.Delay) return Format("Adv.DelayText", step.DelayMs);
        var extra = step.Pointer is { } p ? Format("Adv.Position", Math.Round(p.X * 100, 2), Math.Round(p.Y * 100, 2)) :
            step.Arguments.Length > 0 ? step.Arguments : null;
        return extra is null ? step.Target : step.Target + "  ·  " + extra;
    }

    void RenderSteps(int reveal = -1)
    {
        CancelMove();
        Message();
        var offset = list.Offset;
        rows.Children.Clear();
        if (steps.Count == 0)
        {
            var choices = new WrapPanel { ItemSpacing = 8, LineSpacing = 8 };
            foreach (var (kind, icon) in new[]
            {
                (StepKind.Launch, "System"), (StepKind.OpenFile, "Open"), (StepKind.OpenFolder, "Folder"),
                (StepKind.Website, "Globe"), (StepKind.Delay, "Clock"), (StepKind.WaitForWindow, "History"),
                (StepKind.Focus, "Free")
            })
            {
                var add = Button("Add" + kind, Get("Step." + kind), "tonal", "Icon." + icon);
                add.Click += async (_, _) => await EditStep(null, kind);
                choices.Children.Add(add);
            }
            rows.Children.Add(Card(Column(15, Text(Get("Adv.Choose"), "section", "OnSoftBrush"), choices), pad: 20));
        }
        for (var index = 0; index < steps.Count; index++) rows.Children.Add(StepRow(index));
        list.Offset = offset;
        if ((uint)reveal < (uint)steps.Count)
        {
            var focus = rows.Children[reveal];
            Dispatcher.UIThread.Post(() => focus.BringIntoView(), DispatcherPriority.Loaded);
        }
    }

    Border StepRow(int index)
    {
        var step = steps[index];
        var prefix = "Step" + index;
        var grip = Tool(prefix + "Grip", Get("Adv.Move"), "Icon.Grip");
        grip.Cursor = new Cursor(StandardCursorType.SizeAll);
        grip.VerticalAlignment = VerticalAlignment.Center;
        var name = Text($"{index + 1:00}   {StepLabel(step)}", "label");
        var caption = Text(Describe(step), "caption");
        caption.MaxLines = 2;
        caption.TextTrimming = Avalonia.Media.TextTrimming.CharacterEllipsis;
        ToolTip.SetTip(caption, Describe(step));
        var permission = WakeAccess.Classify(step, config.Options);
        var scope = Text(Get(permission switch
        {
            SessionRequirement.Background => "WakeAuth.Background",
            SessionRequirement.Interactive => "WakeAuth.Desktop",
            _ => "WakeAuth.Grant"
        }), "caption", permission == SessionRequirement.PermissionMissing ? "WarningBrush" : "OnSoftBrush");
        scope.Name = prefix + "Access";
        var metadata = Column(4, name, caption, scope);
        var toggle = new ToggleButton { Classes = { "switch" }, IsChecked = step.Enabled, VerticalAlignment = VerticalAlignment.Center };
        AdvancedUi.Name(toggle, prefix + "Enabled", Get("Adv.Enable"));
        var header = Pair(Pair(grip, metadata, true, 6), toggle);
        var edit = Tool(prefix + "Edit", Get("Adv.EditStep"), "Icon.Edit");
        edit.Click += async (_, _) => await EditStep(index);
        var copy = Tool(prefix + "Copy", Get("Adv.Copy"), "Icon.Copy");
        copy.Click += (_, _) =>
        {
            if (steps.Count == WakePreset.StepLimit) { Message("BadCount"); return; }
            steps.Insert(index + 1, steps[index] with { });
            RenderSteps(index + 1);
        };
        var remove = Tool(prefix + "Delete", Get("Delete"), "Icon.Delete");
        remove.Classes.Add("remove");
        remove.Click += (_, _) => { steps.RemoveAt(index); RenderSteps(Math.Min(index, steps.Count - 1)); };
        var up = Tool(prefix + "Up", Get("Adv.Up"), "Icon.Up");
        var down = Tool(prefix + "Down", Get("Adv.Down"), "Icon.Down");
        up.IsEnabled = index > 0;
        down.IsEnabled = index + 1 < steps.Count;
        up.Click += (_, _) => Move(index, index - 1);
        down.Click += (_, _) => Move(index, index + 1);
        var test = Button(prefix + "Test", Get("Adv.Try"), "tonal", "Icon.Play");
        test.Click += async (_, _) => await Run(RunMode.Test, index);
        void Enabled(bool value)
        {
            metadata.Opacity = value ? 1 : .55;
            test.IsEnabled = value && config.Options.WakeEnabled;
            if (!test.IsEnabled) AutomationHelp(test, value ? Get("Adv.NeedWake") : Get("Adv.StepOff"));
            else ToolTip.SetTip(test, null);
        }
        Enabled(step.Enabled);
        toggle.Click += (_, _) =>
        {
            var value = toggle.IsChecked == true;
            steps[index] = steps[index] with { Enabled = value };
            Enabled(value);
        };
        var actions = Actions(up, down, edit, copy, remove, test);
        var box = Card(Column(8, header, actions), "SurfaceBrush", 12, 17);
        box.Bind(Border.BorderBrushProperty, box.GetResourceObservable("OutlineBrush"));
        box.BorderThickness = new Thickness(1);
        box.Name = prefix;
        void Reflow(double width)
        {
            if (box.Child is not Panel old || width == 0) return;
            var wide = width > 680;
            if (wide == (old is Grid)) return;
            old.Children.Clear();
            Grid.SetColumn(actions, 0);
            actions.VerticalAlignment = VerticalAlignment.Center;
            box.Child = wide ? Pair(header, actions) : Column(8, header, actions);
        }
        box.SizeChanged += (_, e) => Reflow(e.NewSize.Width);
        grip.AddHandler(PointerPressedEvent, (_, e) =>
        {
            if (interacting || dragging is not null || !e.GetCurrentPoint(grip).Properties.IsLeftButtonPressed) return;
            dragging = new(e.Pointer, grip, index);
            e.Pointer.Capture(grip);
            box.Opacity = .6;
            e.Handled = true;
        }, Avalonia.Interactivity.RoutingStrategies.Tunnel);
        grip.PointerMoved += (_, e) =>
        {
            if (dragging?.Pointer != e.Pointer) return;
            TrackMove(e);
            e.Handled = true;
        };
        grip.PointerReleased += (_, e) =>
        {
            if (dragging?.Pointer != e.Pointer) return;
            TrackMove(e);
            var to = landing;
            CancelMove();
            Move(index, to);
            e.Handled = true;
        };
        grip.PointerCaptureLost += (_, _) => { if (dragging?.Handle == grip) CancelMove(); };
        return box;
    }

    void Move(int from, int to)
    {
        if (to == from || (uint)to >= (uint)steps.Count || (uint)from >= (uint)steps.Count) return;
        var step = steps[from];
        steps.RemoveAt(from);
        steps.Insert(to, step);
        RenderSteps(to);
    }

    void TrackMove(PointerEventArgs e)
    {
        if (dragging is null) return;
        var position = e.GetPosition(list);
        var inside = new Rect(list.Bounds.Size).Contains(position);
        var to = -1;
        if (inside)
        {
            var dy = position.Y < 24 ? -18 : position.Y > list.Bounds.Height - 24 ? 18 : 0;
            if (dy != 0) list.Offset = list.Offset.WithY(list.Offset.Y + dy);
            var y = e.GetPosition(rows).Y;
            to = rows.Children.TakeWhile(child => y >= child.Bounds.Bottom + rows.Spacing / 2).Count();
            to = Math.Min(steps.Count - 1, to);
        }
        if (to == landing) return;
        highlight?.Dispose();
        landing = to;
        highlight = to >= 0 && rows.Children[to] is Border row
            ? row.Bind(Border.BackgroundProperty, row.GetResourceObservable("PrimarySoftBrush"))
            : null;
    }

    void CancelMove()
    {
        if (dragging is not { } move) return;
        dragging = null;
        landing = -1;
        if (move.Pointer.Captured == move.Handle) move.Pointer.Capture(null);
        highlight?.Dispose();
        highlight = null;
        if ((uint)move.Start < (uint)rows.Children.Count) rows.Children[move.Start].Opacity = 1;
    }
}

internal sealed class RunResults : Window
{
    internal RunResults(AutomationRun run, WakePreset preset)
    {
        var heading = Get("State." + run.Status);
        Prepare(this, heading, 640, 530);
        var bar = new Grid { RowDefinitions = new("Auto,*,Auto"), RowSpacing = 14, Margin = new Thickness(22) };
        var close = Button("ResultsClose", Get("Close"), "primary");
        close.Click += (_, _) => Close();
        close.HorizontalAlignment = HorizontalAlignment.Right;
        var details = new StackPanel { Spacing = 9, Margin = new Thickness(0, 0, 14, 0) };
        if (run.Mode == RunMode.Preview) details.Children.Add(Text(Get("Adv.PreviewHint"), "caption"));
        foreach (var entry in run.Events.Where(r => r.Message != "StepStarted"))
        {
            var step = entry.Number is > 0 && entry.Number <= preset.Steps.Length ? preset.Steps[entry.Number - 1] : null;
            var lines = Column(5, Text(Get(entry.Message), "caption"));
            if (step is not null)
            {
                lines.Children.Insert(0, Text(Format("Adv.Plan", entry.Number, PresetWindow.StepLabel(step)), "label"));
                lines.Children.Insert(1, Text(PresetWindow.Describe(step), "body"));
            }
            details.Children.Add(Card(lines));
        }
        var scroll = Scroll(details);
        Grid.SetRow(scroll, 1);
        Grid.SetRow(close, 2);
        bar.Children.AddRange([Text(heading, "title"), scroll, close]);
        Content = Space.SpaceEnvironment.Frame(this, bar);
    }
}
