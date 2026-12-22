using Avalonia;
using Avalonia.Controls;
using Avalonia.Threading;

namespace TentTimer.App.Space;

/// <summary>One pending request per animation. Use the compositor for motion and sleep between slow updates.</summary>
internal sealed class SpaceFrames
{
    readonly Visual owner;
    readonly Action paint;
    readonly Action<TimeSpan> callback;
    readonly DispatcherTimer wake = new(DispatcherPriority.Background);
    bool pending, rendering;

    public SpaceFrames(Visual owner, Action paint)
    {
        this.owner = owner;
        this.paint = paint;
        callback = Frame;
        wake.Tick += (_, _) => paint();
    }

    public bool Running => rendering || wake.IsEnabled;
    public TimeSpan Interval => rendering ? TimeSpan.FromMilliseconds(SpaceTiming.ActiveMs) : wake.Interval;

    public void Schedule(double milliseconds)
    {
        if (milliseconds == SpaceTiming.ActiveMs)
        {
            if (pending && rendering) return;
            if (TopLevel.GetTopLevel(owner) is { } root)
            {
                if (wake.IsEnabled) wake.Stop();
                rendering = true;
                if (!pending)
                {
                    pending = true;
                    root.RequestAnimationFrame(callback);
                }
                return;
            }
        }

        rendering = false;
        // Restarting an existing timer on every pointer sample would defer its tick indefinitely.
        var interval = TimeSpan.FromMilliseconds(Math.Max(1, milliseconds));
        if (wake.Interval != interval) wake.Interval = interval;
        if (!wake.IsEnabled) wake.Start();
    }

    void Frame(TimeSpan _)
    {
        pending = false;
        if (!rendering) return;
        paint();
    }

    public void Stop()
    {
        rendering = false;
        wake.Stop();
    }
}
