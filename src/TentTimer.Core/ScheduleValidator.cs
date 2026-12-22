namespace TentTimer.Core;

public static class ScheduleValidator
{
    public static IReadOnlyList<string> Validate(Schedule schedule, DateTimeOffset now, TimeZoneInfo zone)
    {
        var errors = new List<string>();
        if (string.IsNullOrWhiteSpace(schedule.Name))
            errors.Add(UiText.Get("GiveName"));

        if (!schedule.Recurrence.IsOnce && schedule.Recurrence.Days.Length == 0)
            errors.Add(UiText.Get("PickDay"));
        else if (schedule.Recurrence.IsOnce && ScheduleCalculator.NextOccurrence(schedule with { Enabled = true }, now, zone) is null)
            errors.Add(UiText.Get("PastTime"));

        return errors;
    }
}
