using System.Diagnostics;
using Avalonia;
using Avalonia.Controls;

namespace TentTimer.App.Space;

/// <summary>A non-interactive layer behind the real controls. No renderer or ticking clock in other themes.</summary>
internal sealed class SpaceBackdrop : Decorator
{
    readonly SpaceFrames frames;
    StarBand? band;
    bool desired, moving, active;
    double fadeFrom, elapsed;
    long stamp, fadeStart;
    Vector aim, position;
    bool fading;

    public SpaceBackdrop()
    {
        IsHitTestVisible = false;
        frames = new(this, Tick);
        IsVisible = false;
    }

    internal bool IsTicking => frames.Running;
    internal bool HasResources => band is not null;
    internal TimeSpan Interval => frames.Interval;

    internal void SetState(bool enabled, bool visible, bool focused, bool animate, bool transition = true)
    {
        var next = enabled && visible;
        moving = animate;
        active = focused;
        if (!active) aim = default;
        if (next != desired)
        {
            desired = next;
            fadeFrom = IsVisible ? Opacity : 0;
            fadeStart = stamp = Stopwatch.GetTimestamp();
            fading = transition && visible && animate && focused;
            if (next)
            {
                if (band is null) Child = band = new StarBand();
                Opacity = fading ? fadeFrom : 1;
                IsVisible = true;
            }
        }

        if (!visible || !animate || !focused)
        {
            fading = false;
            Opacity = desired ? 1 : 0;
        }
        if (!desired && !fading)
        {
            Release();
            return;
        }
        if (!animate)
        {
            frames.Stop();
            position = aim = default;
            band?.Sample(0, default);
            return;
        }

        AdjustCadence();
        stamp = Stopwatch.GetTimestamp();
    }

    void AdjustCadence()
    {
        var fast = fading || (aim - position).Length > .015;
        frames.Schedule(SpaceTiming.Cadence(active, fast));
    }

    internal void Follow(Point cursor)
    {
        if (!desired || !active || !moving) return;
        var target = SpaceTiming.Pointer(cursor, Bounds.Size);
        if (target == aim) return;
        if (frames.Interval.TotalMilliseconds != SpaceTiming.ActiveMs) stamp = Stopwatch.GetTimestamp();
        aim = target;
        AdjustCadence();
    }

    internal void Center()
    {
        aim = default;
        if (desired && moving) AdjustCadence();
    }

    void Tick()
    {
        if (band is null) return;
        var now = Stopwatch.GetTimestamp();
        var dt = Math.Min(active ? .2 : .55, Stopwatch.GetElapsedTime(stamp, now).TotalSeconds);
        stamp = now;
        elapsed += dt;
        position += (aim - position) * (1 - Math.Exp(-5.5 * dt));
        if (fading)
        {
            var t = SpaceTiming.Ease(Stopwatch.GetElapsedTime(fadeStart, now).TotalSeconds / .34);
            Opacity = fadeFrom + ((desired ? 1 : 0) - fadeFrom) * t;
            if (t >= 1)
            {
                fading = false;
                if (!desired) { Release(); return; }
            }
        }
        band.Sample(elapsed, position);
        AdjustCadence();
    }

    internal void Release()
    {
        frames.Stop();
        fading = desired = false;
        IsVisible = false;
        Child = band = null;
        position = aim = default;
    }

    // A decorative layer must never enlarge a size-to-content dialog.
    protected override Size MeasureOverride(Size availableSize)
    {
        Child?.Measure(availableSize);
        return default;
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        var height = Math.Min(finalSize.Height, Math.Clamp(finalSize.Height * .255, 112, 215));
        Child?.Arrange(new Rect(0, 0, finalSize.Width, height));
        return finalSize;
    }
}
