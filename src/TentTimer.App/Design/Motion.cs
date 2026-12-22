using System.Diagnostics;
using System.Runtime.InteropServices;
using Avalonia;
using Avalonia.Animation.Easings;
using Avalonia.Controls;
using Avalonia.Markup.Xaml.Styling;
using Avalonia.Media;

namespace TentTimer.App.Design;

internal static class Motion
{
    // SPI_GETCLIENTAREAANIMATION only reads the Windows accessibility preference.
    const uint GetClientAreaAnimation = 0x1042;

    [DllImport("user32.dll", SetLastError = true)]
    static extern bool SystemParametersInfoW(uint action, uint param, out int enabled, uint flags);

    public static bool IsEnabled =>
        Environment.GetEnvironmentVariable("TENTTIMER_REDUCED_MOTION") != "1" &&
        (!OperatingSystem.IsWindows() ||
            (SystemParametersInfoW(GetClientAreaAnimation, 0, out var enabled, 0) && enabled != 0));

    public static StyleInclude Styles()
    {
        var uri = new Uri("avares://TentTimer/Design/Motion.axaml");
        return new StyleInclude(uri) { Source = uri };
    }
}

// One frame clock owns both directions. A transient animation setter would release its value
// before the async continuation hides the sheet, briefly exposing the original position.
internal sealed class SheetMotion(Window window, Visual sheet, Visual layer, bool enabled)
{
    const double Travel = 28;
    readonly TranslateTransform offset = new();
    Action? finish;

    public bool Presented { get; private set; }

    public void Reset(bool preview)
    {
        finish = null;
        Presented = false;
        offset.X = 0;
        sheet.Opacity = preview ? 1 : 0;
        layer.Opacity = 1;
    }

    public void Enter()
    {
        Presented = true;
        sheet.RenderTransform = offset;
        Run(220, new CubicEaseOut(), progress =>
        {
            offset.X = Travel * (1 - progress);
            sheet.Opacity = 1 - 0.18 * (1 - progress);
        });
    }

    public void Exit(Action complete)
    {
        // Reverse from the displayed frame even when the opening slide is still running.
        var start = offset.X;
        Run(160, new CubicEaseIn(), progress =>
        {
            offset.X = start + (Travel - start) * progress;
            layer.Opacity = 1 - progress;
        }, complete);
    }

    public void Finish() => finish?.Invoke();

    void Run(int milliseconds, Easing easing, Action<double> render, Action? complete = null)
    {
        void End()
        {
            finish = null;
            render(1);
            complete?.Invoke();
        }

        finish = End;
        if (!enabled || !window.IsVisible || window.WindowState == WindowState.Minimized)
        {
            End();
            return;
        }

        var start = Stopwatch.GetTimestamp();
        void Tick(TimeSpan _)
        {
            if (finish != End) return; // A newer transition owns these visuals.
            var progress = Stopwatch.GetElapsedTime(start).TotalMilliseconds / milliseconds;
            if (progress >= 1) { End(); return; }
            render(easing.Ease(progress));
            window.RequestAnimationFrame(Tick);
        }

        render(0);
        window.RequestAnimationFrame(Tick);
    }
}
