using Avalonia;
using TentTimer.App.Personalization;
using TentTimer.Core;

namespace TentTimer.App.Views;

public partial class PersonalizationStudio
{
    void PreviewFree(DragState state, bool inside, Point local, double y, double height)
    {
        LandingEdge.IsVisible = false;
        state.Valid = false;
        if (inside && !state.Resize) UpdateAutoScroll(y, height);
        else scrollTimer.Stop();

        if (inside && state.Gesture is null) PrepareLibraryCard(state);
        if (!inside || state.Gesture is not { } gesture)
        {
            Invalid();
            return;
        }

        var item = state.Working.First(s => s.Id == state.Item.Id);
        var key = CanvasLayout.Block(item);
        if (state.Shift && !state.Resize)
        {
            var target = state.Snapshot.FirstOrDefault(b => b.Slot.Id != key && b.Bounds.Contains(local)).Slot;
            if (target is not null)
            {
                state.Candidate = LayoutOperations.Combine(state.Working, item.Id, target.Id);
                state.Valid = !state.Candidate.SequenceEqual(state.Original);
                Board.Project(null);
                Board.Mark(item.Id, item.Id, target.Id);
                ShowGhost(state, UiText.Get("DropGroup"));
                return;
            }
        }

        var from = state.Library ? gesture.Original.Center : state.LocalStart;
        var projected = gesture.Resolve(local - from);
        if (projected is null || !projected.TryGetValue(key, out var rect))
        {
            Invalid();
            return;
        }
        state.Valid = true;
        state.Candidate = state.Added
            ? CanvasLayout.Store(state.Working, page, projected, state.Extent.Width)
            : SavePositions(state.Original, item, gesture.Original, projected);
        Board.Project(projected, state.Extent.Height);
        Board.Mark(item.Id, item.Id);
        ShowGhost(state, state.Resize
            ? $"{Digits(rect.Width)} × {Digits(rect.Height)}"
            : $"X {Digits(rect.X)}   Y {Digits(rect.Y)}");

        void Invalid()
        {
            state.Candidate = state.Original;
            Board.Project(null);
            if (state.Added)
            {
                state.Added = false;
                state.Gesture = null;
                state.Working = state.Original;
                RefreshCanvas();
            }
            Board.Mark(selected);
            ShowGhost(state, UiText.Get("NotAllowed"));
        }
    }

    // A library item has no hit surface on the current page. Create it once in the inert
    // board to obtain its real minimum size. The draft remains unchanged until release.
    void PrepareLibraryCard(DragState state)
    {
        if (!state.Library) return;
        var slot = state.Item;
        state.Working = slot.Hidden ? LayoutOperations.Restore(state.Original, slot.Id, page) :
            LayoutOperations.Move(state.Original, slot.Id, page);
        var item = state.Working.FirstOrDefault(s => s.Id == slot.Id && !s.Hidden && s.Page == page);
        if (item is null) return;
        state.Added = true;
        RenderLayout(state.Working);
        BlankBoard.IsVisible = false;
        owner.UpdateLayout();
        var min = Board.MinimumWidth(item);
        var w = CanvasLayout.ResolveWidth(item, state.Extent.Width, min);
        var h = Math.Max(Board.ContentHeight(item, w), Math.Min(item.Frame?.Height ?? 0, state.Extent.Height));
        var rect = new Rect(0, 0, w, h);
        var cells = state.Snapshot.ToDictionary(b => b.Slot.Id, b => b.Bounds);
        state.Gesture = new CanvasGesture(CanvasLayout.Block(item), rect, cells, state.Extent,
            min, width => Board.ContentHeight(item, width), CanvasEdge.None, session.Draft.SnapToGrid);
    }
}
