using Avalonia.Controls;
using Avalonia.Media;
using static TentTimer.App.Space.SpaceTiming;

namespace TentTimer.App.Space;

/// <summary>Let the full rotation finish before revealing the starry theme picker.</summary>
internal partial class SpaceInvitation : UserControl, IDisposable
{
    internal const double Ready = .74;
    readonly TranslateTransform headlineShift = new(), actionShift = new();

    public SpaceInvitation()
    {
        InitializeComponent();
        Headline.RenderTransform = headlineShift;
        Actions.RenderTransform = actionShift;
        IsHitTestVisible = false;
        Focusable = true;
        PointerMoved += (_, e) => Universe.Follow(e.GetPosition(Universe));
        PointerExited += (_, _) => Universe.Center();
    }

    public void Sample(double seconds, bool animate)
    {
        if (!animate) seconds = Ready;
        Opacity = Ease((seconds - AboutReaction.Spin) / .29);
        var copy = Ease((seconds - .28) / .31);
        var buttons = Ease((seconds - .41) / .30);
        Headline.Opacity = copy;
        headlineShift.Y = 14 * (1 - copy);
        Actions.Opacity = buttons;
        actionShift.Y = 11 * (1 - buttons);
    }

    public void Dispose() => Universe.Release();
}
