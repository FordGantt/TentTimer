using TentTimer.Core;
using TentTimer.Platform.Windows;

namespace TentTimer.Platform.Windows.Tests;

public class WindowFocusTests
{
    [Fact]
    public async Task Foreground_target_needs_no_activation()
    {
        await WindowFocus.RequestAsync(() => { }, () => true,
            () => Assert.Fail("Already focused"), () => Assert.Fail("Already focused"),
                TestContext.Current.CancellationToken);
    }

    [Fact]
    public async Task Provider_success_is_not_assumed_and_a_delayed_switch_is_accepted()
    {
        int native = 0, provider = 0, checks = 0;
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(8));
        await WindowFocus.RequestAsync(() => checks++, () => checks >= 8,
            () => native++, () => provider++, timeout.Token);
        Assert.Equal((1, 1, 8), (native, provider, checks));
    }

    [Fact]
    public async Task A_replaced_window_cannot_receive_a_second_request_or_complete_a_step()
    {
        bool stale = false;
        var error = await Assert.ThrowsAsync<StepException>(() => WindowFocus.RequestAsync(
            () => { if (stale) throw new StepException("FocusDenied"); }, () => stale,
            () => stale = true, () => Assert.Fail("Wrong window"), TestContext.Current.CancellationToken));
        Assert.Equal("FocusDenied", error.Code);
    }

    [Fact]
    public async Task Stop_interrupts_pending_focus_and_prevents_provider_fallback()
    {
        using var stop = new CancellationTokenSource();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() =>
            WindowFocus.RequestAsync(() => { }, () => false, stop.Cancel,
                () => Assert.Fail("Cancelled"), stop.Token));
    }
}
