using System.Text.Json;

namespace TentTimer.Core;

public enum UpdateResult { Current, Limited, Busy, NetworkError, Unavailable, Denied, Invalid }

/// <summary>Per-installation-version timing only. Never persist a feed, target URL or download authorization.</summary>
public sealed record UpdateCheckState(string Version, DateTimeOffset CheckedAt, UpdateResult Result, int Failures,
    TimeSpan ServerDelay)
{
    static readonly TimeSpan Interval = TimeSpan.FromHours(6);
    static readonly TimeSpan MaxServerDelay = TimeSpan.FromDays(7);
    const int RetryLimit = 4;

    public static UpdateCheckState After(string version, DateTimeOffset now, UpdateResult result,
        UpdateCheckState? previous, TimeSpan delay = default)
    {
        var failures = result == UpdateResult.Current ? 0 :
            previous?.Result == result ? Math.Min(previous.Failures + 1, RetryLimit + 1) : 1;
        return new(version, now, result, failures,
            TimeSpan.FromTicks(Math.Clamp(delay.Ticks, 0, MaxServerDelay.Ticks)));
    }

    public DateTimeOffset NextCheck(bool automatic)
    {
        // A manual request may skip the normal interval but never a server cooldown.
        var limited = Result is UpdateResult.Limited or UpdateResult.Busy;
        var wait = (automatic || limited) ? Interval : TimeSpan.FromSeconds(30);
        if (Failures is > 0 and <= RetryLimit)
        {
            if (limited) wait = TimeSpan.FromMinutes(1 << (Failures - 1));
            else if (automatic && Result == UpdateResult.NetworkError)
                wait = TimeSpan.FromMinutes(5 << (Failures - 1));
        }
        return CheckedAt + (wait > ServerDelay ? wait : ServerDelay);
    }

    const string FileName = "update-check.json";

    public void Save(string directory) => Json.Save(Path.Combine(directory, FileName), this);

    public static UpdateCheckState? Load(string directory, string version, DateTimeOffset now)
    {
        var path = Path.Combine(directory, FileName);
        if (new FileInfo(path) is not { Exists: true, Length: > 0 and <= 4096 }) return null;
        UpdateCheckState? state;
        try { state = Json.Read<UpdateCheckState>(path); }
        catch (JsonException) { return null; }
        if (state is null || !Enum.IsDefined(state.Result) || state.Version != version ||
            state.CheckedAt > now || now - state.CheckedAt > MaxServerDelay ||
            state.ServerDelay < TimeSpan.Zero || state.ServerDelay > MaxServerDelay ||
            state.Failures is < 0 or > RetryLimit + 1) return null;
        return state;
    }
}
