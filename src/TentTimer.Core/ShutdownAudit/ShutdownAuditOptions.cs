namespace TentTimer.Core;

/// <summary>Independent of settings.json. Missing options leave both collection and notification inactive.</summary>
public sealed record ShutdownAuditOptions
{
    public bool Detect { get; init; }
    public bool RemindAtSignIn { get; init; }
    public bool RemindAfterResume { get; init; }
    public int RetentionDays { get; init; } = 30;
    public string[] Ignore { get; init; } = [];

    public const int MaxRetentionDays = 365;
    public const int MaxIgnored = 200;

    public ShutdownAuditOptions Normalize() => this with
    {
        RemindAtSignIn = Detect && RemindAtSignIn,
        RemindAfterResume = Detect && RemindAfterResume,
        RetentionDays = Math.Clamp(RetentionDays, 1, MaxRetentionDays),
        Ignore = (Ignore ?? []).Select(ProcessName).Where(s => s.Length != 0)
            .Distinct(StringComparer.OrdinalIgnoreCase).Take(MaxIgnored).ToArray(),
    };

    public static bool TryParseIgnore(string text, out string[] values)
    {
        values = text.Split([',', ';', '，', '；', '\r', '\n'], StringSplitOptions.TrimEntries | StringSplitOptions.RemoveEmptyEntries)
            .Select(ProcessName).Distinct(StringComparer.OrdinalIgnoreCase).ToArray();
        return values.Length <= MaxIgnored && !values.Contains("");
    }

    /// <summary>Accept a pasted path but persist only the executable's file name.</summary>
    public static string ProcessName(string? value)
    {
        if (string.IsNullOrWhiteSpace(value)) return "";
        var name = value.Trim().Trim('"');
        name = name[(Math.Max(name.LastIndexOf('/'), name.LastIndexOf('\\')) + 1)..].Trim();
        if (name.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) name = name[..^4].Trim();
        if (name.Length is < 1 or > 251 || name is "." or ".." ||
            name.Any(c => char.IsControl(c) || c is '*' or '?' or '<' or '>' or '|' or '"' or ':')) return "";
        return name + ".exe";
    }
}

public enum ApplicationStatus { Running, Minimized, Unresponsive, Unknown }

/// <summary>No document title, input, command line, file path or process ID is kept.</summary>
public sealed record RunningApplication(string Name, string Process, ApplicationStatus Status, byte[]? IconPng = null);

public sealed record ApplicationSnapshot(RunningApplication[] Applications, bool Incomplete = false)
{
    public const int MaxApplications = 128;
    public const int MaxIconBytes = 12 * 1024;
}

public interface IApplicationSnapshot
{
    ApplicationSnapshot Capture(IReadOnlySet<string> ignored);
}

/// <summary>Windows may still let the user cancel a request after it has been accepted.</summary>
public enum ShutdownRequest { Started, Accepted, Failed, Simulated }
public enum ShutdownReminder { SignIn, Resume }

public sealed record ShutdownLog(
    Guid Id,
    Guid ScheduleId,
    string TaskName,
    PowerAction Action,
    DateTimeOffset? ScheduledFor,
    DateTimeOffset DetectedAt,
    ShutdownRequest Result,
    ApplicationSnapshot Snapshot)
{
    public bool Matches(DateOnly? day, string? query)
    {
        if (day is not null && day != DateOnly.FromDateTime(DetectedAt.LocalDateTime)) return false;
        if (string.IsNullOrWhiteSpace(query)) return true;
        var term = query.Trim();
        return Snapshot.Applications.Any(app => app.Name.Contains(term, StringComparison.OrdinalIgnoreCase) ||
            app.Process.Contains(term, StringComparison.OrdinalIgnoreCase));
    }
}
