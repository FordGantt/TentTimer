using TentTimer.Core;

namespace TentTimer.Core.Tests;

public class UpdateCheckStateTests
{
    static readonly DateTimeOffset Now = new(2026, 1, 1, 20, 0, 0, TimeSpan.FromHours(8));

    [Theory]
    [InlineData(UpdateResult.Limited, 1)]
    [InlineData(UpdateResult.Busy, 1)]
    [InlineData(UpdateResult.NetworkError, 5)]
    public void Delays_increase_then_fall_back_to_normal_interval_and_success_resets_failures(UpdateResult result, int minutes)
    {
        UpdateCheckState? state = null;
        var time = Now;
        foreach (var expected in new[] { minutes, 2 * minutes, 4 * minutes, 8 * minutes, 360, 360 })
        {
            state = UpdateCheckState.After("1", time, result, state);
            var next = time.AddMinutes(expected);
            Assert.Equal(next, state.NextCheck(true));
            Assert.Equal(result == UpdateResult.NetworkError ? time.AddSeconds(30) : next, state.NextCheck(false));
            time = next;
        }
        state = UpdateCheckState.After("1", time, UpdateResult.Current, state);
        Assert.Equal(0, state.Failures);
        Assert.Equal(time.AddHours(6), state.NextCheck(true));
        Assert.Equal(time.AddSeconds(30), state.NextCheck(false));
        Assert.Equal(1, UpdateCheckState.After("1", time, result, state).Failures);
    }

    [Fact]
    public void Server_delay_has_a_minimum_and_cannot_overflow_a_timer()
    {
        var expired = UpdateCheckState.After("1", Now, UpdateResult.Limited, null, TimeSpan.FromSeconds(-9));
        Assert.Equal(Now.AddMinutes(1), expired.NextCheck(false));
        var extreme = UpdateCheckState.After("1", Now, UpdateResult.Limited, null, TimeSpan.MaxValue);
        Assert.Equal(Now.AddDays(7), extreme.NextCheck(true));
    }

    [Fact]
    public void Ignore_wrong_version_future_expired_or_damaged_cache_without_touching_settings()
    {
        var folder = Directory.CreateTempSubdirectory("TentTimer-update-time-");
        try
        {
            string root = folder.FullName;
            var state = UpdateCheckState.After("1", Now, UpdateResult.Limited, null, TimeSpan.FromHours(1));
            state.Save(root);
            Assert.Equal(state, UpdateCheckState.Load(root, "1", Now.ToUniversalTime()));
            Assert.Null(UpdateCheckState.Load(root, "2", Now));
            Assert.Null(UpdateCheckState.Load(root, "1", Now.AddSeconds(-1)));
            Assert.Null(UpdateCheckState.Load(root, "1", Now.AddDays(8)));
            var cache = Assert.Single(folder.GetFiles());
            Assert.Equal("update-check.json", cache.Name);
            foreach (var damaged in new[] { "", "{bad", "null", "{}", new string('x', 4097) })
            {
                File.WriteAllText(cache.FullName, damaged);
                Assert.Null(UpdateCheckState.Load(root, "1", Now));
            }
            state.Save(root);
            Assert.Equal(state, UpdateCheckState.Load(root, "1", Now));
        }
        finally { folder.Delete(recursive: true); }
    }
}
