using System.Drawing;
using System.Text.Json;
using TentTimer.Core;
using static TentTimer.Platform.Windows.WindowsPointerPlayer;

namespace TentTimer.Platform.Windows.Tests;

/// <summary>All handles, apps and deliveries here are inert. Never register a device or send native input.</summary>
public class InteractionTests
{
    static readonly RecorderApplication app = new(@"C:\Apps\Canvas.exe", 45, 9200);
    static readonly RecorderApplication other = new(@"C:\Apps\Reader.exe", 51, 9500);
    static readonly TargetWindow canvas = new(app, 77, 77, "Studio", new Rectangle(-1600, 40, 1301, 801));
    static readonly ControlKey button = new(50000, "OpenProject");
    static readonly Point a = new(-950, 440);
    static readonly Point b = new(-690, 600);
    static CapturedSequence Capture() => new(500, 4, 4);

    [Fact]
    public async Task Interaction_fallback_only_after_named_and_relative_probes_on_same_control()
    {
        var buffer = Capture();
        buffer.Focus(app, 77, 0);
        Assert.True(buffer.Record(canvas, button, a, a, 20, 25, PointerKind.LeftClick));
        var original = buffer.Actions.Last().Pointer!.OriginalPoint;
        Assert.Equal(new RecordedPoint(a.X, a.Y), original);
        var probes = new List<(Point Position, bool Relocate)>();
        Task<LocatedControl> Probe(Point point, bool relocate)
        {
            probes.Add((point, relocate));
            return point == a ? Task.FromResult(new LocatedControl(button, point, 1, null))
                : throw PointerScope.Denied("Control");
        }
        var found = await LocateBeforeDispatch(canvas.Bounds, b, original, button, Probe,
            TestContext.Current.CancellationToken);
        Assert.Equal(a, found.Point);
        Assert.Equal([(b, true), (b, false), (a, false)], probes);
        probes.Clear();
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            LocateBeforeDispatch(canvas.Bounds, b, new(300, 400), button, Probe, TestContext.Current.CancellationToken));
        Assert.Equal([(b, true), (b, false)], probes);
        probes.Clear();
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            LocateBeforeDispatch(canvas.Bounds, b, original, new(button.Type, ""), Probe,
                TestContext.Current.CancellationToken));
        Assert.Equal([(b, false)], probes);
    }

    [Theory]
    [InlineData("Restricted")]
    [InlineData("Ambiguous")]
    [InlineData("Target")]
    [InlineData("Busy")]
    public async Task Interaction_never_falls_back_on_an_authorization_or_visibility_failure(string reason)
    {
        int probes = 0;
        var error = await Assert.ThrowsAsync<InvalidOperationException>(() =>
            LocateBeforeDispatch(canvas.Bounds, b, new(a.X, a.Y), button, (_, _) =>
            {
                probes++;
                throw PointerScope.Denied(reason);
            }, TestContext.Current.CancellationToken));
        Assert.Equal("Interaction." + reason, error.Message);
        Assert.Equal(1, probes);
    }

    [Fact]
    public void Interaction_recording_generates_launch_wait_switch_and_accurate_delays()
    {
        var buffer = Capture();
        var identity = new LaunchIdentity { CanonicalPath = app.Path, VolumeSerialNumber = 12, FileId = 34,
            Sha256 = new string('A', 64) };
        buffer.Launch(app, identity);
        buffer.Focus(app, 77, 1200);
        buffer.Focus(app, 77, 1300);
        Assert.True(buffer.Record(canvas, button, a, a, 2000, 2030, PointerKind.LeftClick));
        buffer.Focus(other, 78, 2032);
        Assert.False(buffer.Record(canvas, button, a, a, 2050, 2080, PointerKind.LeftClick));
        buffer.Focus(app, 77, 2232);
        var steps = WakePreset.FromRecording(buffer.Actions).ToArray();
        Assert.Equal([StepKind.Launch, StepKind.Delay, StepKind.WaitForWindow, StepKind.Focus,
            StepKind.Delay, StepKind.Pointer, StepKind.Delay, StepKind.WaitForWindow, StepKind.Focus,
            StepKind.Delay, StepKind.Focus], steps.Select(s => s.Kind));
        Assert.Equal([1200, 800, 2, 200], steps.Where(s => s.Kind == StepKind.Delay).Select(s => s.DelayMs));
        Assert.Equal(identity, steps[0].LaunchIdentity);
        Assert.All(steps, s => Assert.Null(s.Validate()));
        Assert.Equal("OpenProject", steps[5].Pointer!.AutomationId);
    }

    [Fact]
    public void Interaction_double_click_wheel_drag_and_right_click_remain_individually_editable()
    {
        var buffer = Capture();
        buffer.Focus(app, 77, 0);
        Assert.True(buffer.Record(canvas, button, a, a, 100, 148, PointerKind.LeftClick));
        Assert.True(buffer.Record(canvas, button, a, a, 170, 180, PointerKind.LeftClick));
        Assert.True(buffer.Record(canvas, button, a, a, 380, 385, PointerKind.RightClick));
        Assert.True(buffer.Record(canvas, button, a, b, 500, 619, PointerKind.LeftClick, destination: new(50007, "Destination")));
        Assert.True(buffer.Record(canvas, button, a, a, 990, 990, PointerKind.Wheel, -120));
        Assert.True(buffer.Record(canvas, button, a, a, 1020, 1020, PointerKind.Wheel, -120));
        Assert.True(buffer.Record(canvas, button, a, a, 1030, 1030, PointerKind.Wheel, 120));
        var gestures = buffer.Actions.Select(x => x.Pointer).OfType<PointerAction>().ToArray();
        Assert.Equal([PointerKind.DoubleClick, PointerKind.RightClick, PointerKind.Drag,
            PointerKind.Wheel, PointerKind.Wheel], gestures.Select(g => g.Kind));
        Assert.Equal(119, gestures[2].DurationMs);
        Assert.Equal(-240, gestures[3].WheelDelta);
        Assert.Equal(120, gestures[4].WheelDelta);
        Assert.All(gestures, g => Assert.True(g.IsValid()));
        Assert.Equal(gestures, JsonSerializer.Deserialize<PointerAction[]>(JsonSerializer.Serialize(gestures)));
    }

    [Theory]
    [InlineData(1)]
    [InlineData(1.25)]
    [InlineData(1.5)]
    [InlineData(1.75)]
    [InlineData(2)]
    public void Interaction_client_positions_scale_and_allow_negative_monitor_coordinates(double dpi)
    {
        var moved = canvas with { Bounds = new Rectangle(-135, -180, 1 + (int)(1300 * dpi), 1 + (int)(800 * dpi)) };
        Assert.Equal(a, canvas.ToPoint(canvas.X(a), canvas.Y(a)));
        Assert.Equal(new Point(-135 + (int)Math.Round(650 * dpi), -180 + (int)Math.Round(400 * dpi)),
            moved.ToPoint(canvas.X(a), canvas.Y(a)));
        Assert.Equal(moved.Bounds.Location, moved.ToPoint(0, 0));
        Assert.Equal(new Point(moved.Bounds.Right - 1, moved.Bounds.Bottom - 1), moved.ToPoint(1, 1));
        var packed = Pack(moved.Bounds.Location);
        Assert.Equal(-135, (short)packed);
        Assert.Equal(-180, (short)(packed >> 16));
        Assert.Throws<InvalidOperationException>(() => Pack(new(50000, 50)));
    }

    [Fact]
    public void Interaction_foreign_and_unsafe_or_out_of_bounds_gestures_do_not_enter_draft()
    {
        var buffer = Capture();
        Assert.False(buffer.Record(canvas, button, a, a, 5, 7, PointerKind.RightClick));
        buffer.Focus(app, 77, 0);
        Assert.False(buffer.Record(canvas, button, a, new(-20, 110), 8, 10, PointerKind.LeftClick));
        Assert.False(buffer.Record(canvas, button, a, b, 8, 10, PointerKind.RightClick));
        Assert.False(buffer.Record(canvas, new(50004, "Account"), a, a, 8, 10, PointerKind.LeftClick));
        Assert.False(buffer.Record(canvas, new(50030, "Web"), a, a, 8, 10, PointerKind.Wheel, 120));
        Assert.False(buffer.Record(canvas, button, a, b, 0, 33_000, PointerKind.LeftClick));
        Assert.False(buffer.Record(canvas, button, a, a, 20, 20, PointerKind.Wheel, 0));
        Assert.DoesNotContain(buffer.Actions, a => a.Pointer is not null);
    }

    [Fact]
    public void Interaction_authorization_rejects_reused_pids_untrusted_paths_and_sensitive_or_unknown_controls()
    {
        Assert.True(app.Same(new(@"C:\Apps\canvas.exe", 45, 9200)));
        Assert.False(app.Same(new(app.Path, 45, 9300)));
        Assert.False(app.Same(new(other.Path, 45, 9200)));
        Assert.False(app.Same(other));
        Assert.True(PointerScope.AllowedPath(app.Path));
        foreach (var bad in new[] { @"\\server\share\app.exe", @"C:\Windows\explorer.exe",
                     @"C:\Windows\System32\LogonUI.exe", @"C:\Apps\Powershell.EXE", @"C:\Apps\Bitwarden.exe",
                     @"c:\Apps\TentTimer.exe", @"..\temp\app.exe", @"C:\Apps\App.exe:data.exe", @"C:\Apps\app.lnk" })
            Assert.False(PointerScope.AllowedPath(bad), bad);
        foreach (var input in new[] { 50003, 50004, 50029, 50030 })
            Assert.True(ControlSafety.Sensitive(input, false, "", ""));
        foreach (var id in new[] { "password", "PaymentButton", "signIn", "Otp", "credentialItem", "验证码", "Checkout" })
            Assert.True(ControlSafety.Sensitive(50000, false, id, ""));
        Assert.True(ControlSafety.Sensitive(50000, true, "", ""));
        Assert.True(ControlSafety.Sensitive(50000, false, "", "PasswordBox"));
        Assert.False(ControlSafety.Sensitive(50033, false, "RootPanel", "RootPane"));
        Assert.False(ControlSafety.Supported(50033, false));
        Assert.False(ControlSafety.Supported(50025, false));
        Assert.True(ControlSafety.Supported(50011, false));
        Assert.True(ControlSafety.Supported(50008, true));
        Assert.False(ControlSafety.Supported(50008, false));
        foreach (var id in new[] { "123456", "a@domain", @"C:\path", "https://local", new string('x', 100) })
            Assert.Empty(ControlSafety.StableId(id));
    }

    [Fact]
    public void Interaction_capture_is_bounded_and_converts_to_one_valid_preset()
    {
        var buffer = Capture();
        buffer.Focus(app, 77, 0);
        for (int i = 0; i < 130; i++) buffer.Record(canvas, button, a, a, i * 1000, i * 1000 + 5, PointerKind.LeftClick);
        Assert.True(buffer.Full);
        Assert.Equal(CapturedSequence.MaxActions, buffer.Actions.Count);
        var preset = new WakePreset { Name = "Recording", Steps = WakePreset.FromRecording(buffer.Actions).ToArray() };
        Assert.InRange(preset.Steps.Length, buffer.Actions.Count, WakePreset.StepLimit);
        Assert.Null(preset.Validate());
    }

    [Fact]
    public async Task Interaction_invalid_metadata_and_cancelled_playback_fail_before_any_system_call()
    {
        var item = new PointerAction { Kind = PointerKind.LeftClick, WindowClass = "Fake", ControlType = button.Type };
        Assert.True(item.IsValid());
        foreach (var invalid in new[]
        {
            item with { X = double.NaN }, item with { Y = -1 }, item with { EndY = double.PositiveInfinity },
            item with { DurationMs = 31000 }, item with { WheelDelta = 1 }, item with { Kind = (PointerKind)88 },
            item with { WindowClass = "" }, item with { ControlType = 70002 }, item with { AutomationId = "x\nx" }
        })
        {
            Assert.False(invalid.IsValid());
            var error = await Assert.ThrowsAsync<InvalidOperationException>(() => PlayAsync(app.Path, invalid,
                TestContext.Current.CancellationToken));
            Assert.Equal("Interaction.Invalid", error.Message);
        }
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => PlayAsync(app.Path, item, new CancellationToken(true)));
    }

    [Fact]
    public async Task Interaction_delivery_emits_ordered_events_and_stops_a_drag_immediately()
    {
        var events = new List<MouseMessage>();
        int aborted = 0;
        async Task Simulate(PointerKind kind)
        {
            events.Clear();
            await DispatchAsync(new() { Kind = kind, DurationMs = 70, WheelDelta = 120 }, a, b,
                events.Add, () => aborted++, default);
        }
        await Simulate(PointerKind.LeftClick);
        Assert.Equal([Down, Up], events.Select(e => e.Code));
        await Simulate(PointerKind.DoubleClick);
        Assert.Equal([Down, Up, DoubleDown, Up], events.Select(e => e.Code));
        await Simulate(PointerKind.RightClick);
        Assert.Equal([RightDown, RightUp], events.Select(e => e.Code));
        await Simulate(PointerKind.Wheel);
        Assert.Equal(new MouseMessage(Wheel, 120 << 16, a), Assert.Single(events));
        await Simulate(PointerKind.Drag);
        Assert.Equal(a, events[0].Point);
        Assert.Equal(b, events[^1].Point);
        Assert.Contains(events, e => e.Code == Move && e.Point != a && e.Point != b);
        Assert.Equal(0, aborted);
        events.Clear();
        using var stop = new CancellationTokenSource();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() =>
            DispatchAsync(new() { Kind = PointerKind.Drag, DurationMs = 6000 }, a, b, message =>
            {
                events.Add(message);
                stop.Cancel();
            }, () => aborted++, stop.Token));
        Assert.Equal(1, aborted);
        Assert.Equal(Down, Assert.Single(events).Code);
    }

    [Fact]
    public void Interaction_rejects_sensitive_form_metadata_and_numeric_keypad_sequences()
    {
        Assert.False(ControlSafety.WindowRestricted(false, "RootPanel", "Spinner"));
        Assert.True(ControlSafety.WindowRestricted(true, "", ""));
        foreach (var id in new[] { "PIN", "Pin_Entry", "otp.input", "card-number", "Sign_In", "Two-Factor",
            "PaymentDialog", "creditCard", "SecurityKey", "验证", "認証", "ÜberweisungZahlung", "결제" })
        {
            Assert.True(ControlSafety.WindowRestricted(false, id, ""), id);
            Assert.True(ControlSafety.WindowRestricted(false, "", id), id);
        }

        var buffer = Capture();
        buffer.Focus(app, 77, 0);
        foreach (var id in new[] { "1", "0064", "btn_3", "Key4", "Digit5", "NumberButton8", "7Button", "NumPad2" })
        {
            Assert.True(ControlSafety.Sensitive(50000, false, id, "Button"), id);
            Assert.False(buffer.Record(canvas, new(50000, id), a, a, 12, 25, PointerKind.LeftClick));
        }
        Assert.Empty(ControlSafety.StableId("1234"));
        Assert.True(ControlSafety.ValidKey(button, false));
        Assert.DoesNotContain(buffer.Actions, x => x.Pointer is not null);
    }

    [Fact]
    public void Interaction_unique_control_required_even_if_id_is_empty_or_redacted()
    {
        var anonymous = new ControlKey(button.Type, "");
        var named = new ControlKey(button.Type, "Cancel");
        var track = new ControlKey(50015, "");
        Assert.Equal(1, ControlSafety.UniqueIndex([track, anonymous], anonymous));
        Assert.Equal(0, ControlSafety.UniqueIndex([button, named], button));
        Assert.Equal("Interaction.Control", Assert.Throws<InvalidOperationException>(() =>
            ControlSafety.UniqueIndex([button], anonymous)).Message);
        Assert.Equal("Interaction.Ambiguous", Assert.Throws<InvalidOperationException>(() =>
            ControlSafety.UniqueIndex([button, button], button)).Message);
        Assert.Equal("Interaction.Ambiguous", Assert.Throws<InvalidOperationException>(() =>
            ControlSafety.UniqueIndex([button, anonymous], anonymous)).Message);
        var redacted = new ControlKey(button.Type, ControlSafety.StableId("https://local"));
        Assert.Throws<InvalidOperationException>(() => ControlSafety.UniqueIndex([redacted, anonymous], anonymous));
    }

    [Fact]
    public void Interaction_crossing_an_authorization_boundary_never_merges_independent_gestures()
    {
        var buffer = Capture();
        buffer.Focus(app, 77, 0);
        Assert.True(buffer.Record(canvas, button, a, a, 100, 130, PointerKind.LeftClick));
        buffer.EndFocus();
        Assert.False(buffer.Record(canvas, button, a, a, 135, 160, PointerKind.LeftClick));
        buffer.Focus(app, 77, 140);
        Assert.True(buffer.Record(canvas, button, a, a, 150, 180, PointerKind.LeftClick));
        Assert.True(buffer.Record(canvas, button, a, a, 200, 200, PointerKind.Wheel, 120));
        buffer.EndFocus();
        buffer.Focus(app, 77, 210);
        Assert.True(buffer.Record(canvas, button, a, a, 220, 220, PointerKind.Wheel, 120));
        var gestures = buffer.Actions.Select(x => x.Pointer).OfType<PointerAction>().ToArray();
        Assert.Equal([PointerKind.LeftClick, PointerKind.LeftClick, PointerKind.Wheel, PointerKind.Wheel],
            gestures.Select(g => g.Kind));
    }

    [Fact]
    public void Interaction_drag_requires_a_verified_destination_and_stays_readable_for_legacy_presets()
    {
        var buffer = Capture();
        buffer.Focus(app, 77, 0);
        var track = new ControlKey(50015, "Volume");
        Assert.False(buffer.Record(canvas, track, a, b, 20, 100, PointerKind.LeftClick));
        Assert.False(buffer.Record(canvas, track, a, b, 20, 100, PointerKind.LeftClick, destination: new(50004, "")));
        Assert.True(buffer.Record(canvas, track, a, b, 20, 100, PointerKind.LeftClick, destination: track));
        var drag = Assert.Single(buffer.Actions.Select(x => x.Pointer).OfType<PointerAction>());
        Assert.True(CanPlay(drag));
        Assert.Equal(track.Id, drag.EndAutomationId);
        Assert.Equal(track.Type, drag.EndControlType);
        Assert.Equal(drag, JsonSerializer.Deserialize<PointerAction>(JsonSerializer.Serialize(drag)));
        Assert.Equal(new RecordedPoint(b.X, b.Y), drag.OriginalEnd);
        Assert.False((drag with { EndAutomationId = "" }).IsValid());
        var legacy = drag with { EndAutomationId = "", EndControlType = 0, OriginalPoint = null, OriginalEnd = null };
        Assert.True(legacy.IsValid());
        Assert.False(CanPlay(legacy));
        Assert.False(CanPlay(drag with { EndAutomationId = "CardNumber" }));
        Assert.False(CanPlay(drag with { EndControlType = 50004 }));
        Assert.False(CanPlay(drag with { EndAutomationId = "bad\nid" }));
        Assert.True(CanPlay(drag with { EndAutomationId = "", OriginalEnd = null }));
    }

    [Theory]
    [InlineData(PointerKind.Drag)]
    [InlineData(PointerKind.DoubleClick)]
    public async Task Interaction_rechecks_destination_before_release_and_second_click(PointerKind kind)
    {
        var sent = new List<MouseMessage>();
        int aborted = 0;
        Point? inspected = null;
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            DispatchAsync(new() { Kind = kind }, a, b, sent.Add, () => aborted++, TestContext.Current.CancellationToken,
                (point, _) =>
                {
                    inspected = point;
                    throw PointerScope.Denied("Control");
                }));
        if (kind == PointerKind.Drag)
        {
            Assert.Equal(b, inspected);
            Assert.DoesNotContain(sent, m => m.Code == Up);
            Assert.Equal(1, aborted);
        }
        else
        {
            Assert.Equal(a, inspected);
            Assert.Equal([Down, Up], sent.Select(m => m.Code));
            Assert.Equal(0, aborted);
        }
    }

    [Fact]
    public async Task Interaction_timeout_after_press_attempt_cancels_without_synthetic_release()
    {
        int aborted = 0;
        var sent = new List<MouseMessage>();
        await Assert.ThrowsAsync<TimeoutException>(() =>
            DispatchAsync(new() { Kind = PointerKind.LeftClick }, a, a, m =>
            {
                sent.Add(m);
                throw new TimeoutException();
            }, () => aborted++, TestContext.Current.CancellationToken));
        Assert.Equal(1, aborted);
        Assert.Equal(Down, Assert.Single(sent).Code);
    }

    [Fact]
    public async Task Interaction_invocation_is_never_retried_after_an_uncertain_response()
    {
        int attempts = 0;
        await Assert.ThrowsAsync<InvalidOperationException>(() =>
            InvokeOnceAsync(_ => throw PointerScope.Denied("Target"), () => attempts++,
                TestContext.Current.CancellationToken));
        Assert.Equal(0, attempts);
        var error = await Assert.ThrowsAsync<StepException>(() =>
            InvokeOnceAsync(_ => { }, () => { attempts++; throw new TimeoutException(); },
                TestContext.Current.CancellationToken));
        Assert.True(error.Uncertain);
        Assert.Equal(1, attempts);
        using var stop = new CancellationTokenSource();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() =>
            InvokeOnceAsync(_ => stop.Cancel(), () => attempts++, stop.Token));
        Assert.Equal(1, attempts);
    }
}
