using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using TentTimer.Core;

namespace TentTimer.App.Views;

public partial class PersonalizationStudio
{
    const double PanelInset = 10;
    Point? panelLocation;
    PanelMove? panelMove;

    sealed record PanelMove(IPointer Pointer, Point Press, Point Origin, Point? Previous);

    void WirePanel()
    {
        SizeChanged += (_, _) => PositionPanel();
        PanelGrip.Click += (_, _) => CollapseTools(!collapsed);
        PanelGrip.AddHandler(PointerPressedEvent, (_, e) =>
        {
            if (!connected || model.ShowUnsaved || drag is not null || panelMove is not null ||
                !e.GetCurrentPoint(PanelGrip).Properties.IsLeftButtonPressed) return;
            e.Handled = true;
            if (e.ClickCount == 2)
            {
                CollapseTools(!collapsed);
                return;
            }
            panelMove = new(e.Pointer, e.GetPosition(ToolsLayer), Workbench.Bounds.Position, panelLocation);
            e.Pointer.Capture(PanelGrip);
        }, RoutingStrategies.Tunnel);
        PanelGrip.KeyDown += (_, e) =>
        {
            if (e.KeyModifiers != KeyModifiers.None || drag is not null || panelMove is not null) return;
            var step = FlowDirection == Avalonia.Media.FlowDirection.RightToLeft ? -16 : 16;
            var change = e.Key switch
            {
                Key.Left => new Vector(-step, 0), Key.Right => new Vector(step, 0),
                Key.Up => new Vector(0, -16), Key.Down => new Vector(0, 16), _ => default
            };
            if (change == default) return;
            panelLocation = Workbench.Bounds.Position + change;
            PositionPanel();
            e.Handled = true;
        };
        PanelGrip.PointerMoved += (_, e) =>
        {
            if (panelMove is not { } move || move.Pointer != e.Pointer) return;
            MovePanel(move, e.GetPosition(ToolsLayer));
            e.Handled = true;
        };
        PanelGrip.PointerReleased += (_, e) =>
        {
            if (panelMove is not { } move || move.Pointer != e.Pointer) return;
            MovePanel(move, e.GetPosition(ToolsLayer));
            ReleasePanel();
            e.Handled = true;
        };
        PanelGrip.PointerCaptureLost += (_, _) => panelMove = null;
    }

    void MovePanel(PanelMove move, Point pointer)
    {
        if (Point.Distance(pointer, move.Press) < 2 && panelLocation == move.Previous) return;
        panelLocation = move.Origin + (pointer - move.Press);
        PositionPanel();
    }

    void ReleasePanel(bool cancel = false)
    {
        if (panelMove is not { } move) return;
        panelMove = null;
        if (cancel) panelLocation = move.Previous;
        if (move.Pointer.Captured == PanelGrip) move.Pointer.Capture(null);
        PositionPanel();
    }

    void PositionPanel()
    {
        var size = Bounds.Size;
        if (size.Width <= 0 || size.Height <= 0) return;
        var shortWindow = size.Height < 625;
        Classes.Set("short", shortWindow);
        LeaveMenu.MaxHeight = Math.Clamp(size.Height - 112, 260, 510);
        // Never reserve a column or a row in the underlying application window.
        // At normal desktop widths the entire panel fits over the navigation rail.
        double width = collapsed ? 210 : 250;
        double height = collapsed ? 54 : Math.Min(754, size.Height - 2 * PanelInset);
        Workbench.Width = width;
        Workbench.Height = height;
        double right = Math.Max(PanelInset, size.Width - width - PanelInset);
        double bottom = Math.Max(PanelInset, size.Height - height - PanelInset);
        var basis = panelLocation ?? new Point(EditingNavigation ? right : PanelInset, PanelInset);
        var location = new Point(Math.Clamp(basis.X, PanelInset, right), Math.Clamp(basis.Y, PanelInset, bottom));
        Canvas.SetLeft(Workbench, location.X);
        Canvas.SetTop(Workbench, location.Y);
        if (panelLocation.HasValue) panelLocation = location;
    }

    void CollapseTools(bool value)
    {
        collapsed = value;
        // Keep the same preview command in reach in both shapes of the panel.
        if (value && PreviewButton.Parent == Actions)
        {
            Actions.Children.Remove(PreviewButton);
            TopTools.Children.Insert(1, PreviewButton);
        }
        else if (!value && PreviewButton.Parent == TopTools)
        {
            TopTools.Children.Remove(PreviewButton);
            Actions.Children.Insert(3, PreviewButton);
        }
        ToolChoices.IsVisible = InspectorScroll.IsVisible = InspectorFooter.IsVisible = !value;
        StudioHeading.IsVisible = !value;
        QuickSave.IsVisible = value;
        Workbench.CornerRadius = new CornerRadius(value ? 27 : 24);
        CollapseIcon.Data = Icon(value ? "Icon.Down" : "Icon.Up");
        var hint = UiText.Get(value ? "ExpandTools" : "CollapseTools");
        ToolTip.SetTip(CollapseButton, hint);
        AutomationProperties.SetName(CollapseButton, hint);
        PositionPanel();
        if (!value) RefreshCoordinates(true);
    }
}
