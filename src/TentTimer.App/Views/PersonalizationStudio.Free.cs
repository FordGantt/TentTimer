using System.Collections.Immutable;
using System.Globalization;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.Core;

namespace TentTimer.App.Views;

public partial class PersonalizationStudio
{
    bool FreePage => connected && CanvasLayout.IsFree(session.Draft.Modules, page);
    bool writingCoordinates;
    string? coordinateTarget;
    Rect? lastCoordinates;
    TextBox[] Coordinates => [LeftValue, TopValue, WidthValue, HeightValue];

    void WireFreeLayout()
    {
        SnapInterval.Text = $"{CanvasLayout.GridStep} px";
        FreeButton.Click += (_, _) =>
        {
            if (!connected || preview) return;
            AbortDrag();
            if (tab != 0) ShowTab(0);
            session.SetModules(FreePage
                ? CanvasLayout.ClearPage(session.Draft.Modules, page)
                : BeginFree());
            RefreshMode();
        };
        SnapGrid.Click += (_, _) =>
        {
            if (!connected || !FreePage) return;
            AbortDrag();
            session.Change(session.Draft with { SnapToGrid = SnapGrid.IsChecked == true });
        };
        Board.PointerMoved += (_, e) =>
        {
            if (drag is null && !preview) Board.UpdateCursor(e.GetPosition(Board));
        };
        foreach (var field in Coordinates)
        {
            field.GotFocus += (_, _) =>
            {
                coordinateTarget = selected;
                field.SelectAll();
            };
            field.LostFocus += (_, _) => CommitCoordinate(field);
            field.KeyDown += (_, e) =>
            {
                if (e.Key is not (Key.Escape or Key.Enter)) return;
                if (e.Key == Key.Enter) CommitCoordinate(field);
                coordinateTarget = null;
                RefreshCoordinates(true);
                Board.Find(selected)?.Focus();
                e.Handled = true;
            };
        }
    }

    void CommitPendingCoordinate()
    {
        if (coordinateTarget is not null && Coordinates.FirstOrDefault(f => f.IsFocused) is { } active)
            CommitCoordinate(active);
    }

    void RefreshMode()
    {
        if (!connected) return;
        var free = FreePage;
        FreeButton.IsChecked = free;
        FreeButton.IsVisible = !preview && !wallpaperOnly;
        FreeButton.IsEnabled = Active.Any(s => !PinnedInHeader(s.Id)) || free;
        FreeIcon.Data = Icon(free ? "Icon.Check" : "Icon.Free");
        Avalonia.Automation.AutomationProperties.SetHelpText(FreeButton, UiText.Get(free ? "CanvasAuto" : "FreeLayoutTip"));
        CanvasHint.Text = UiText.Get(preview ? "LockedHint" : free ? "FreeLayoutHint" : "LayoutHint");
        SnapRow.IsVisible = FreeHints.IsVisible = free;
        FreeFields.IsVisible = free && !PinnedInHeader(selected);
        OrderTools.IsVisible = !free;
        SnapGrid.IsChecked = session.Draft.SnapToGrid;
        Board.ShowGrid(session.Draft.SnapToGrid);
        if (!free) lastCoordinates = null;
    }

    static string Digits(double value) => Math.Round(value).ToString(CultureInfo.InvariantCulture);

    void RefreshCoordinates(bool force = false)
    {
        if (!connected || !Board.Free || preview || !FreeFields.IsEffectivelyVisible ||
            Board.Find(selected) is not { } item || Board.BoundsOf(item.Slot) is not { } bounds ||
            (!force && bounds == lastCoordinates)) return;
        lastCoordinates = bounds;
        writingCoordinates = true;
        try
        {
            Write(LeftValue, bounds.X);
            Write(TopValue, bounds.Y);
            Write(WidthValue, bounds.Width);
            Write(HeightValue, bounds.Height);
        }
        finally { writingCoordinates = false; }

        void Write(TextBox field, double value)
        {
            if (force || !field.IsFocused || drag is not null) field.Text = Digits(value);
        }
    }

    void CommitCoordinate(TextBox field)
    {
        if (writingCoordinates || !connected || coordinateTarget is null || coordinateTarget != selected ||
            model.ShowUnsaved || drag is not null || preview || !Board.Free ||
            Current is not { } slot || Board.BoundsOf(slot) is not { } bounds) return;
        coordinateTarget = null;
        var edge = field == WidthValue ? CanvasEdge.Right : field == HeightValue ? CanvasEdge.Bottom : CanvasEdge.None;
        var x = field == LeftValue || field == WidthValue;
        var previous = field == LeftValue ? bounds.X : field == TopValue ? bounds.Y :
            field == WidthValue ? bounds.Width : bounds.Height;
        if (int.TryParse(field.Text, NumberStyles.Integer, CultureInfo.InvariantCulture, out var n) &&
            n != Math.Round(previous))
        {
            var amount = n - previous;
            Transform(slot, edge, x ? new Vector(amount, 0) : new Vector(0, amount));
        }
        RefreshCoordinates(true);
    }

    CanvasGesture CreateGesture(ModuleSlot slot, CanvasEdge edge)
    {
        var baseline = Board.Snapshot();
        var key = CanvasLayout.Block(slot);
        return new CanvasGesture(key, baseline[key], baseline, Board.Bounds.Size, Board.MinimumWidth(slot),
            width => Board.ContentHeight(slot, width), edge, session.Draft.SnapToGrid);
    }

    static bool SameRect(Rect a, Rect b) =>
        Math.Abs(a.X - b.X) < .01 && Math.Abs(a.Y - b.Y) < .01 &&
        Math.Abs(a.Width - b.Width) < .01 && Math.Abs(a.Height - b.Height) < .01;

    ImmutableArray<ModuleSlot> SavePositions(ImmutableArray<ModuleSlot> original, ModuleSlot item,
        Rect initial, IReadOnlyDictionary<string, Rect> boxes)
    {
        var key = CanvasLayout.Block(item);
        if (boxes.TryGetValue(key, out var result) && SameRect(result, initial)) return original;
        return CanvasLayout.Store(original, page, boxes, Board.Bounds.Width);
    }

    void Transform(ModuleSlot slot, CanvasEdge edge, Vector delta)
    {
        var change = CreateGesture(slot, edge);
        var next = change.Resolve(delta);
        if (next is null) return;
        var focus = Board.Find(slot.Id)?.IsFocused == true;
        session.SetModules(SavePositions(session.Draft.Modules, slot, change.Original, next));
        if (focus) Board.Find(slot.Id)?.Focus();
        RevealSelected();
    }

    bool HandleFreeKey(KeyEventArgs e)
    {
        if (drag is not null || !Board.Free || !Board.IsKeyboardFocusWithin || Current is not { } slot ||
            e.KeyModifiers is not (KeyModifiers.None or KeyModifiers.Shift)) return false;
        var step = session.Draft.SnapToGrid ? CanvasLayout.GridStep : 1;
        var dx = FlowDirection == Avalonia.Media.FlowDirection.RightToLeft ? -step : step;
        Vector change = e.Key switch
        {
            Key.Left => new(-dx, 0), Key.Right => new(dx, 0),
            Key.Up => new(0, -step), Key.Down => new(0, step), _ => default
        };
        if (change == default) return false;
        var edge = e.KeyModifiers == KeyModifiers.Shift
            ? change.X == 0 ? CanvasEdge.Bottom : CanvasEdge.Right : CanvasEdge.None;
        Transform(slot, edge, change);
        return true;
    }
}
