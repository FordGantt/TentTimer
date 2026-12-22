using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Input;
using Avalonia.Interactivity;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;

namespace TentTimer.App.Space;

/// <summary>The About page owns the routed key handlers. No keyboard hooks, saved key history or polling.</summary>
internal sealed class SpaceDiscovery
{
    readonly MainWindow window;
    readonly Grid host;
    readonly SpaceEnvironment environment;
    readonly SpaceSequence sequence = new();
    readonly TimeProvider clock;
    readonly long start;
    readonly SpaceFrames frames;
    readonly AboutReaction reaction;
    TimeSpan retryUntil;
    readonly bool animate;
    SpaceInvitation? invitation;
    IInputElement? returnFocus;
    TimeSpan? phaseStart;
    bool listening, ready, enterHeld;
    enum Stage { None, Input, Leaving, Unlock, Closing }
    Stage stage;

    public SpaceDiscovery(MainWindow owner, SpaceEnvironment environment, bool animate, TimeProvider clock)
    {
        this.clock = clock;
        start = clock.GetTimestamp();
        this.environment = environment;
        this.animate = animate;
        window = owner;
        host = window.DiscoveryHost;
        host.Background = Avalonia.Media.Brushes.Transparent;
        frames = new(owner, UpdateFrame);
        reaction = new(owner.Shell);
        window.Activated += Update;
        window.Deactivated += Update;
        window.Opened += Update;
        window.PropertyChanged += WindowChanged;
        window.CompactMenu.PropertyChanged += MenuChanged;
        window.Closed += Close;
    }

    public bool Showing => invitation is not null;
    internal bool Listening => listening;
    internal int Progress => sequence.Count;
    internal bool Ticking => frames.Running;
    TimeSpan Now => clock.GetElapsedTime(start);
    bool Visible => window.IsVisible && window.WindowState != WindowState.Minimized;
    bool Eligible => window.DataContext is MainViewModel { IsAbout: true, IsBlocked: false } &&
        !window.CompactMenu.IsVisible;

    void MenuChanged(object? sender, AvaloniaPropertyChangedEventArgs e)
    {
        if (e.Property == Visual.IsVisibleProperty) Sync();
    }

    void WindowChanged(object? sender, AvaloniaPropertyChangedEventArgs e)
    {
        if (e.Property == Visual.IsVisibleProperty || e.Property == Window.WindowStateProperty ||
            e.Property == WindowBase.IsActiveProperty) Sync();
    }

    void Update(object? sender, EventArgs e) => Sync();

    public void Sync()
    {
        var canListen = Visible && window.IsActive && Eligible;
        Listen(canListen);
        if (!canListen)
        {
            sequence.Reset();
            retryUntil = default;
            enterHeld = false;
            if (!Eligible || !Showing || stage == Stage.Closing)
            {
                Clear(false);
                return;
            }
        }
        if (invitation is not null)
        {
            invitation.Universe.SetState(true, Visible, window.IsActive, animate, transition: false);
            UpdateFrame();
        }
    }

    void Listen(bool enabled)
    {
        if (listening == enabled) return;
        listening = enabled;
        if (enabled)
        {
            window.AddHandler(InputElement.KeyDownEvent, Press, RoutingStrategies.Tunnel);
            window.AddHandler(InputElement.PointerPressedEvent, PointerPressed, RoutingStrategies.Tunnel);
            window.AddHandler(InputElement.KeyUpEvent, Release, RoutingStrategies.Tunnel, true);
        }
        else
        {
            window.RemoveHandler(InputElement.KeyDownEvent, Press);
            window.RemoveHandler(InputElement.PointerPressedEvent, PointerPressed);
            window.RemoveHandler(InputElement.KeyUpEvent, Release);
        }
    }

    void PointerPressed(object? sender, PointerPressedEventArgs e)
    {
        if (!Showing && (retryUntil != default || sequence.Count > 0)) Clear(false);
    }

    void Press(object? sender, KeyEventArgs e)
    {
        if (e.Handled || !Visible || !window.IsActive || !Eligible) return;
        if (Showing)
        {
            if (e.Key == Key.Escape)
            {
                e.Handled = true;
                Dismiss(false);
            }
            else if (!ready || (enterHeld && e.Key == Key.Enter))
                e.Handled = true;
            return;
        }
        // Preserve arrow navigation, selection and text entry in both search boxes and popup lists.
        var source = e.Source as Visual;
        if (source is TextBox or ComboBox or Popup || source?.FindAncestorOfType<TextBox>() is not null ||
            source?.FindAncestorOfType<ComboBox>() is not null ||
            window.ThemeButton.Flyout?.IsOpen == true)
        {
            Clear(false);
            return;
        }
        var now = Now;
        if (sequence.Expire(now)) EndAttempt(false, now);
        var result = sequence.Press(e.Key, e.KeyModifiers, now);
        // A mistyped sequence often has several keys still to come. Keep its tail out of
        // directional focus navigation and buttons, without swallowing shortcuts or Tab.
        bool plain = (e.KeyModifiers & ~KeyModifiers.Shift) == 0;
        bool controlKey = SpaceSequence.Code.Contains(e.Key) || e.Key is Key.Space or Key.Escape;
        if (e.Key == Key.Tab || !plain) retryUntil = default;
        switch (result)
        {
            case SequenceResult.Accepted:
                e.Handled = true;
                retryUntil = default;
                if (animate)
                {
                    environment.SetTyping(true);
                    reaction.Begin(e.Key, now.TotalSeconds);
                }
                stage = Stage.Input;
                UpdateFrame();
                break;
            case SequenceResult.Mistake:
                e.Handled = plain && controlKey;
                EndAttempt(true, now);
                if (!plain || e.Key == Key.Tab) retryUntil = default;
                break;
            case SequenceResult.Ignore:
                if (now < retryUntil && controlKey && plain) e.Handled = true;
                break;
            case SequenceResult.Repeated:
                e.Handled = sequence.Count > 0 || stage == Stage.Leaving || (now < retryUntil && plain);
                break;
            case SequenceResult.Confirmed:
                e.Handled = true;
                if (window.DataContext is MainViewModel model && model.UnlockSpace() && Eligible)
                    Unlock();
                else Clear(false);
                break;
        }
    }

    void Release(object? sender, KeyEventArgs e)
    {
        sequence.Release(e.Key);
        if (e.Key == Key.Enter && enterHeld)
        {
            enterHeld = false;
            e.Handled = true;
        }
    }

    void EndAttempt(bool mistake, TimeSpan now)
    {
        // A timeout has no trailing keystrokes. Give standard navigation back immediately.
        retryUntil = mistake ? now + SpaceSequence.Limit : default;
        if (!mistake || !animate) { Clear(false, false); return; }
        reaction.Begin(Key.None, now.TotalSeconds);
        stage = Stage.Leaving;
        frames.Schedule(SpaceTiming.ActiveMs);
    }

    void Unlock()
    {
        returnFocus = window.FocusManager?.GetFocusedElement();
        enterHeld = true;
        ready = false;
        stage = Stage.Unlock;
        invitation = new SpaceInvitation();
        invitation.Universe.SetState(true, Visible, window.IsActive, animate, transition: false);
        invitation.EnableSpace.Click += Enable;
        invitation.UseLater.Click += Later;
        host.Children.Add(invitation);
        host.IsVisible = true;
        host.IsHitTestVisible = true;
        window.SceneGuard.Guard(true);
        invitation.Focus();
        phaseStart = Now;
        if (animate) reaction.Begin(Key.Enter, phaseStart.Value.TotalSeconds);
        UpdateFrame();
    }

    void Enable(object? sender, RoutedEventArgs args) => Dismiss(true);
    void Later(object? sender, RoutedEventArgs args) => Dismiss(false);

    void CoverPage(bool covered)
    {
        // Once the invitation is opaque the entire page can be culled. Keep it attached
        // so focus, scroll offsets and the custom layout survive a replay.
        if (covered) environment.SetTyping(false);
        window.SceneGuard.Opacity = covered ? 0 : 1;
        environment.SetCovered(covered);
    }

    void Dismiss(bool enable)
    {
        if (stage != Stage.Unlock || invitation is null) return;
        if (enable && window.DataContext is MainViewModel vm) vm.ChooseThemeCommand.Execute("Space");
        if (!animate || !ready)
        {
            Clear(true);
            return;
        }
        stage = Stage.Closing;
        ready = false;
        invitation.IsHitTestVisible = false;
        CoverPage(false);
        // Applying a new palette can remeasure text and controls. Keep the invitation
        // opaque until the first frame of that page, then play the entire transition.
        phaseStart = enable ? null : Now;
        frames.Schedule(SpaceTiming.ActiveMs);
    }

    internal void UpdateFrame()
    {
        if (!Visible) { frames.Stop(); return; }
        var now = Now;
        phaseStart ??= now;
        var age = (now - phaseStart.Value).TotalSeconds;
        var inMotion = animate && reaction.Sample(now.TotalSeconds);
        switch (stage)
        {
            case Stage.Input:
                if (sequence.Expire(now)) { EndAttempt(false, now); return; }
                // Once the impulse has settled, wait for the deadline without polling.
                frames.Schedule(inMotion ? SpaceTiming.ActiveMs :
                    (sequence.LastPress + SpaceSequence.Limit - now).TotalMilliseconds);
                break;
            case Stage.Leaving:
                if (!inMotion) Clear(false, false);
                else frames.Schedule(SpaceTiming.ActiveMs);
                break;
            case Stage.Unlock when invitation is not null:
                if (ready) { frames.Stop(); return; }
                invitation.Sample(age, animate);
                if (invitation.Opacity >= 1 && window.SceneGuard.Opacity != 0) CoverPage(true);
                if (!animate || age >= SpaceInvitation.Ready)
                {
                    ready = true;
                    invitation.IsHitTestVisible = true;
                    if (window.IsActive) invitation.EnableSpace.Focus();
                    frames.Stop();
                }
                else frames.Schedule(window.IsActive ? SpaceTiming.ActiveMs : SpaceTiming.IdleMs);
                break;
            case Stage.Closing when invitation is not null:
                if (age >= .32) Clear(true);
                else
                {
                    invitation.Opacity = 1 - SpaceTiming.Ease(age / .32);
                    frames.Schedule(SpaceTiming.ActiveMs);
                }
                break;
            default: frames.Stop(); break;
        }
    }

    public void Clear(bool restoreFocus, bool resetKeys = true)
    {
        if (resetKeys)
        {
            sequence.Reset();
            retryUntil = default;
        }
        frames.Stop();
        reaction.Reset();
        environment.SetTyping(false);
        if (stage == Stage.None) return;
        stage = Stage.None;
        ready = enterHeld = false;
        if (invitation is not null)
        {
            invitation.EnableSpace.Click -= Enable;
            invitation.UseLater.Click -= Later;
            CoverPage(false);
            host.Children.Remove(invitation);
            invitation.Dispose();
            invitation = null;
            if (window.DataContext is not MainViewModel { IsCustomizing: true }) window.SceneGuard.Guard(false);
        }
        host.IsVisible = host.IsHitTestVisible = false;
        if (restoreFocus && window.IsActive) returnFocus?.Focus();
        returnFocus = null;
    }

    void Close(object? sender, EventArgs e)
    {
        Listen(false);
        Clear(false);
        window.Activated -= Update;
        window.Deactivated -= Update;
        window.Opened -= Update;
        window.PropertyChanged -= WindowChanged;
        window.CompactMenu.PropertyChanged -= MenuChanged;
        window.Closed -= Close;
    }
}
