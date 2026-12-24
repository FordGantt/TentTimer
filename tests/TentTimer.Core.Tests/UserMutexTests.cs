namespace TentTimer.Core.Tests;

public class UserMutexTests
{
    [Fact]
    public void Both_claims_share_the_current_user_boundary_across_sessions()
    {
        Assert.True(UserMutex.Options.CurrentUserOnly);
        Assert.False(UserMutex.Options.CurrentSessionOnly);
        string name = "TentTimer-Test-" + Guid.NewGuid().ToString("N");
        using (UserMutex.Create(name, out var first))
        {
            Assert.True(first);
            using var duplicate = UserMutex.Create(name, out var second);
            Assert.False(second);
        }
        using var reopened = UserMutex.Create(name, out var third);
        Assert.True(third);
    }

    [Fact]
    public async Task A_contended_lease_times_out_and_later_recovers()
    {
        var path = Path.Combine(Path.GetTempPath(), Guid.NewGuid().ToString("N"));
        using var release = new ManualResetEventSlim();
        var ready = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var cancel = TestContext.Current.CancellationToken;
        var owner = Task.Factory.StartNew(() =>
        {
            using var lease = new StoreLease(path);
            ready.SetResult();
            release.Wait(TimeSpan.FromSeconds(15), cancel);
        }, cancel, TaskCreationOptions.LongRunning, TaskScheduler.Default);
        try
        {
            await ready.Task.WaitAsync(TimeSpan.FromSeconds(10), cancel);
            Assert.Throws<IOException>(() => { using var lease = new StoreLease(path, timeout: TimeSpan.Zero); });
        }
        finally
        {
            release.Set();
            await owner;
        }
        using var after = new StoreLease(path);
    }
}
