using System.Collections.Immutable;

namespace TentTimer.App.Personalization;

/// <summary>Immutable snapshots make undo, discard and dirty checks independent of the active UI.</summary>
public sealed class EditSession(ThemeProfile original)
{
    const int Limit = 80;
    readonly List<ThemeProfile> undo = [];
    readonly List<ThemeProfile> redo = [];
    ThemeProfile? start;
    public ThemeProfile Draft { get; private set; } = original with { };
    internal bool Applied { get; set; }
    public bool Dirty => !Draft.Matches(original);
    public bool CanUndo => undo.Count > 0 || start is not null && !start.Matches(Draft);
    public bool CanRedo => redo.Count > 0 && start is null;
    public event Action? Changed;

    // A focused value editor may still own text when the OS or the tray requests exit.
    internal event Action? FlushRequested;
    internal void FlushPending() => FlushRequested?.Invoke();

    public void Change(ThemeProfile next)
    {
        next = next.Normalize();
        if (Draft.Matches(next)) return;
        if (start is null) Record(Draft);
        Draft = next;
        Changed?.Invoke();
    }

    public void SetModules(ImmutableArray<ModuleSlot> next) => Change(Draft with { Modules = next });
    public void SetWallpaper(WallpaperSettings next) => Change(Draft with { Wallpaper = next });
    public void ResetLayout() => Change(Draft with { Modules = LayoutRegistry.Default, SnapToGrid = true });
    public void Reset() => Change(ThemeProfile.Default);

    // A continuous slider, resize or drag operation is one undo step regardless of pointer samples.
    public void BeginGesture() => start ??= Draft;

    public void EndGesture(bool cancel = false)
    {
        if (start is not { } before) return;
        start = null;
        if (cancel) Draft = before;
        else if (!Draft.Matches(before)) Record(before);
        Changed?.Invoke();
    }

    void Record(ThemeProfile item)
    {
        if (undo.Count == Limit) undo.RemoveAt(0);
        undo.Add(item);
        redo.Clear();
    }

    public void Undo() => Restore(undo, redo);
    public void Redo() => Restore(redo, undo);

    void Restore(List<ThemeProfile> source, List<ThemeProfile> target)
    {
        EndGesture();
        if (source.Count == 0) return;
        target.Add(Draft);
        Draft = source[^1];
        source.RemoveAt(source.Count - 1);
        Changed?.Invoke();
    }
}
