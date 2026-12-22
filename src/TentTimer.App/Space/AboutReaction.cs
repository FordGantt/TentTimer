using Avalonia;
using Avalonia.Animation.Easings;
using Avalonia.Input;
using Avalonia.Media;
using static TentTimer.App.Space.SpaceTiming;

namespace TentTimer.App.Space;

/// <summary>Move the page as one surface without changing the layout, scroll offset or keyboard focus.</summary>
internal sealed class AboutReaction(Visual shell)
{
    public const double Tap = .10, Spin = .20, Shake = .19;
    static readonly SplineEasing Curve = new(.25, .1, .25, 1);
    readonly MatrixTransform transform = new();
    Pose origin;
    Key key;
    double since, duration;

    readonly record struct Pose(double X = 0, double Y = 0, double Shrink = 0, double Angle = 0)
    {
        public Pose From(Pose previous, double t) => new(
            previous.X + (X - previous.X) * t, previous.Y + (Y - previous.Y) * t,
            previous.Shrink + (Shrink - previous.Shrink) * t, previous.Angle + (Angle - previous.Angle) * t);
    }

    public void Begin(Key input, double seconds)
    {
        // Repeated taps may arrive before the last push has returned to centre.
        origin = shell.RenderTransform == transform ? At(seconds) : default;
        key = input;
        since = seconds;
        duration = input switch { Key.Enter => Spin, Key.None => Shake, _ => Tap };
        shell.RenderTransform = transform;
    }

    Pose At(double seconds)
    {
        var t = Unit((seconds - since) / duration);
        if (key == Key.Enter)
            return new Pose().From(origin, Ease(t * 5)) with { Angle = Math.Tau * Curve.Ease(t) };
        if (key == Key.None)
            return new Pose(X: 9 * Math.Sin(t * Math.Tau * 2) * (1 - t)).From(origin, Ease(t * 5));

        // Up / down / left / right are pure translations. Both letters compress and rebound.
        var peak = key switch
        {
            Key.Up    => new Pose(Y: -50),
            Key.Down  => new Pose(Y:  50),
            Key.Left  => new Pose(X: -50),
            Key.Right => new Pose(X:  50),
            Key.B or Key.A => new Pose(Shrink: .30),
            _ => default
        };
        return t < .5 ? peak.From(origin, Curve.Ease(t * 2)) : new Pose().From(peak, Curve.Ease(t * 2 - 1));
    }

    public bool Sample(double seconds)
    {
        if (shell.RenderTransform != transform) return false;
        if (seconds - since >= duration)
        {
            Reset();
            return false;
        }

        var pose = At(seconds);
        var distance = Math.Min(1, Math.Min(shell.Bounds.Width / 620, shell.Bounds.Height / 750));
        transform.Matrix = Matrix.CreateScale(1 - pose.Shrink, 1 - pose.Shrink) *
            Matrix.CreateRotation(pose.Angle) * Matrix.CreateTranslation(distance * pose.X, distance * pose.Y);
        return true;
    }

    public void Reset()
    {
        if (shell.RenderTransform == transform) shell.ClearValue(Visual.RenderTransformProperty);
        transform.Matrix = Matrix.Identity;
        origin = default;
    }
}
