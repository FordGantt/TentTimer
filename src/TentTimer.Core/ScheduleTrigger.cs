using System.Globalization;
using System.Security.Cryptography;
using System.Text;

namespace TentTimer.Core;

/// <summary>Calendar stamps detect edits. A platform may additionally require a protected one-use grant.</summary>
public readonly record struct ScheduleTrigger(Guid ScheduleId, DateTimeOffset? Due, string? Plan = null)
{
    /// <summary>The stamp identifies a specific schedule snapshot. It is not an authorization credential.</summary>
    public static string Arguments(Schedule schedule, DateTimeOffset runAt, bool weekly = false) =>
        FormattableString.Invariant($"--run {schedule.Id:D} --at {runAt.ToUnixTimeSeconds()} --plan {Stamp(schedule, runAt, weekly)}")
        + (weekly ? " --weekly" : "");

    // A weekly trigger keeps one static command line. Due is its first possible
    // instant (or an explicit retry), never the time the process happened to start.
    public bool Weekly { get; init; }
    public string? Authorization { get; init; }

    // Changing retry consent invalidates the OS command, never an already consumed or postponed occurrence.
    internal static string CalendarStamp(Schedule schedule) =>
        Stamp(schedule.LockedRetryFor is null ? schedule : schedule with { LockedRetryFor = null }, DateTimeOffset.UnixEpoch);

    internal static string Stamp(Schedule schedule, DateTimeOffset runAt, bool weekly = false)
    {
        // Bind the actual timer (including a postponement), action, calendar and preset without
        // exposing the preset ID or user text in the task arguments. A rename does not change a plan.
        int days = schedule.Recurrence.Days.Aggregate(0, (mask, day) => mask | (1 << (int)day));
        var data = FormattableString.Invariant(
            $"v1|{schedule.Id:N}|{(int)schedule.Action}|{schedule.Time.Ticks}|{schedule.Recurrence.Date?.DayNumber}|{days}|{schedule.WakePresetId:N}|{runAt.ToUnixTimeSeconds()}");
        // A stale registration must not acquire a new permission. All pre-existing stamps stay valid.
        if (schedule.AllowsLockedRetry) data += "|locked-retry";
        return Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(weekly ? "weekly|" + data : data)));
    }

    public bool Matches(Schedule schedule) => ScheduleId == schedule.Id && Due is { } at &&
        (!Weekly || !schedule.Recurrence.IsOnce) &&
        string.Equals(Plan, Stamp(schedule, at, Weekly), StringComparison.OrdinalIgnoreCase);

    internal DateTimeOffset? LatestDue(Schedule schedule, DateTimeOffset through, TimeZoneInfo zone)
    {
        if (!Matches(schedule) || Due is not { } first || first > through) return null;
        if (!Weekly) return first;
        var last = ScheduleCalculator.LatestOccurrence(schedule, through, zone);
        return last > first ? last : first;
    }

    // Only registration inspection/migration may recognize legacy forms. Never execute them.
    public static bool TryParse(string[] args, out ScheduleTrigger trigger)
    {
        if (TryReadRegistration(args, out trigger) && trigger.Plan is not null) return true;
        trigger = default;
        return false;
    }

    public static bool TryReadRegistration(string[] args, out ScheduleTrigger trigger)
    {
        trigger = default;
        if (args is not ["--run", var raw, ..] || !Guid.TryParse(raw, out var id) || id == Guid.Empty) return false;
        if (args.Length == 2)
        {
            trigger = new(id, null);
            return true;
        }
        var weekly = args is [_, _, _, _, _, _, "--weekly"];
        var authorized = args is [_, _, _, _, _, _, "--authorization", { Length: 64 } token] &&
            token.All(char.IsAsciiHexDigit);
        if (args is not [_, _, "--at", var at, ..] || (!weekly && !authorized && args.Length is not (4 or 6)) ||
            !long.TryParse(at, NumberStyles.None, CultureInfo.InvariantCulture, out var seconds) ||
            seconds > DateTimeOffset.MaxValue.ToUnixTimeSeconds()) return false;
        string? plan = null;
        if (args.Length >= 6)
        {
            if (args[4] != "--plan" || args[5].Length != 64 || !args[5].All(char.IsAsciiHexDigit)) return false;
            plan = args[5];
        }
        trigger = new(id, DateTimeOffset.FromUnixTimeSeconds(seconds), plan)
        {
            Weekly = weekly, Authorization = authorized ? args[7] : null
        };
        return true;
    }
}
