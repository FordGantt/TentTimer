using Avalonia;
using Avalonia.Media;
using Avalonia.Controls;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.Styling;
using Avalonia.VisualTree;
using TentTimer.App.Design;
using TentTimer.App.ViewModels;

namespace TentTimer.App.Space;

/// <summary>One coordinator per window. The personalization preview can override the app theme.</summary>
internal sealed class SpaceEnvironment
{
    readonly Window window;
    readonly StyledElement scope;
    readonly SpaceBackdrop sky;
    readonly Starlight light;
    readonly Visual? foreground;
    BitmapCache? cache;
    bool listening, covered, typing;
    Action? finishPage;

    public SpaceEnvironment(Window window, StyledElement scope, SpaceBackdrop sky, Starlight light, Visual? foreground = null)
    {
        this.window = window;
        this.scope = scope;
        this.sky = sky;
        this.light = light;
        this.foreground = foreground;
        scope.ActualThemeVariantChanged += Refresh;
        window.PropertyChanged += StateChanged;
        window.Opened += Refresh;
        window.Closed += Close;
        Update();
    }

    // These auxiliary windows share the regular Window template and the main theme.
    public static Control Frame(Window owner, Control body, double radius = 0)
    {
        var sky = new SpaceBackdrop();
        var light = new Starlight();
        _ = new SpaceEnvironment(owner, owner, sky, light, body);
        return new Grid
        {
            Classes = { "spaceFrame" },
            Children =
            {
                radius > 0 ? new Border { Child = sky, ClipToBounds = true, CornerRadius = new(radius) } : sky,
                body,
                light
            }
        };
    }

    public bool Animated { get; private set; }

    public void SetCovered(bool value)
    {
        if (covered == value) return;
        covered = value;
        Update();
    }

    public void SetTyping(bool value)
    {
        if (typing == value) return;
        typing = value;
        CacheForeground();
    }

    // The moving background must not redraw a whole tree of text, borders and shadows.
    // Avalonia refreshes this surface when descendants change or the DPI changes.
    void CacheForeground()
    {
        if (foreground is null) return;
        if (!covered && (Animated || typing) && window.IsVisible && window.WindowState != WindowState.Minimized)
        {
            if (foreground.CacheMode is null) foreground.CacheMode = cache = new BitmapCache();
        }
        else if (cache is not null)
        {
            if (foreground.CacheMode == cache) foreground.ClearValue(Visual.CacheModeProperty);
            cache = null;
        }
    }

    void Refresh(object? sender, EventArgs e) => Update();

    void StateChanged(object? sender, AvaloniaPropertyChangedEventArgs e)
    {
        if (e.Property == Visual.IsVisibleProperty || e.Property == Window.WindowStateProperty ||
            e.Property == WindowBase.IsActiveProperty) Update();
    }

    void Update()
    {
        var space = scope.ActualThemeVariant == Appearance.SpaceVariant;
        var visible = window.IsVisible && window.WindowState != WindowState.Minimized && !covered;
        var animate = (space || sky.HasResources) && Motion.IsEnabled;
        window.Classes.Set("space", space);
        window.Classes.Set("spaceMotion", space && animate);
        sky.SetState(space, visible, window.IsActive, animate);
        Animated = space && animate && visible;
        CacheForeground();
        Listen(Animated);
        if (!Animated || !window.IsActive)
        {
            light.Clear();
            finishPage?.Invoke();
        }
    }

    void Listen(bool on)
    {
        if (listening == on) return;
        listening = on;
        if (on)
        {
            window.AddHandler(InputElement.PointerPressedEvent, Press, RoutingStrategies.Tunnel);
            window.AddHandler(InputElement.PointerMovedEvent, Move, RoutingStrategies.Tunnel);
            window.PointerExited += Leave;
        }
        else
        {
            window.RemoveHandler(InputElement.PointerPressedEvent, Press);
            window.RemoveHandler(InputElement.PointerMovedEvent, Move);
            window.PointerExited -= Leave;
        }
    }

    void Press(object? sender, PointerPressedEventArgs e)
    {
        if (e.Source is not Visual source || !e.GetCurrentPoint(window).Properties.IsLeftButtonPressed) return;
        if ((source as Button ?? source.FindAncestorOfType<Button>()) is { IsEffectivelyEnabled: true } target)
            light.Press(target, e.GetPosition(light));
    }

    void Move(object? sender, PointerEventArgs e) => sky.Follow(e.GetPosition(sky));
    void Leave(object? sender, PointerEventArgs e) => sky.Center();

    public void ChangePage(Control page)
    {
        finishPage?.Invoke();
        if (!Animated || !window.IsActive) return;
        var transform = new TranslateTransform(10, 0);
        page.RenderTransform = transform;
        // Count from the first render opportunity, not from the navigation request.
        // A cold page may still need to measure, load templates and create its text runs.
        TimeSpan? start = null;
        void Finish()
        {
            if (page.RenderTransform == transform) page.ClearValue(Visual.RenderTransformProperty);
            finishPage = null;
        }
        void Tick(TimeSpan now)
        {
            if (finishPage != Finish) return;
            start ??= now;
            var t = (now - start.Value).TotalSeconds / .21;
            if (t >= 1) { Finish(); return; }
            transform.X = 10 * (1 - SpaceTiming.Out(t));
            window.RequestAnimationFrame(Tick);
        }
        finishPage = Finish;
        window.RequestAnimationFrame(Tick);
    }

    public void Complete(Control target)
    {
        if (Animated && window.IsActive) light.Celebrate(target);
    }

    void Close(object? sender, EventArgs e)
    {
        scope.ActualThemeVariantChanged -= Refresh;
        window.PropertyChanged -= StateChanged;
        window.Opened -= Refresh;
        window.Closed -= Close;
        Listen(false);
        typing = Animated = false;
        CacheForeground();
        finishPage?.Invoke();
        sky.Release();
        light.Clear();
    }
}
