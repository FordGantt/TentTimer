using System.Text.Json;

namespace TentTimer.Core;

public enum RunStatus { Running, Completed, Partial, Failed, Cancelled, Simulated, Skipped, TimedOut, Interrupted }
public sealed record StepReport(int Number, StepKind? Kind, string Message, DateTimeOffset At);

/// <summary>Never include arguments, target paths, control text, URLs or input data in the execution log.</summary>
public sealed record AutomationRun(Guid Id, Guid PresetId, Guid? ScheduleId, DateTimeOffset? Due,
    DateTimeOffset Started, RunMode Mode, bool Simulation)
{
    public RunStatus Status { get; init; } = RunStatus.Running;
    public DateTimeOffset? Finished { get; init; }
    public StepReport[] Events { get; init; } = [];
}

/// <summary>One interactive automation at a time. Persist the claim before the first side effect.
/// Records and claims are separate, so clearing visible history cannot replay an occurrence.</summary>
public sealed class AutomationJournal(string dataDirectory)
{
    readonly string folder = Path.Combine(dataDirectory, "automation", "runs");
    string GatePath => Path.Combine(folder, "active.lock");
    const int Limit = 100;

    public FileStream? TryAcquire()
    {
        Directory.CreateDirectory(folder);
        try { return new FileStream(GatePath, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None); }
        catch (IOException e) when ((e.HResult & 0xffff) is 32 or 33 or 11) { return null; }
    }

    // Readers never acquire the runner lease. A long/slow history view must not suppress an alarm.
    // The OS removes this per-run liveness marker on both normal exit and abrupt process termination.
    string ActivePath(Guid id) => Path.Combine(folder, $"{id:N}.active");

    /// <summary>Observe the marker without competing with an actual runner for its lease.</summary>
    public bool HasActiveRun => Directory.Exists(folder) && Directory.EnumerateFiles(folder, "*.active").Any();

    bool IsRunning(Guid id) => File.Exists(ActivePath(id));

    internal FileStream MarkRunning(Guid id)
    {
        Directory.CreateDirectory(folder);
        return new(ActivePath(id), FileMode.CreateNew, FileAccess.Write,
            FileShare.Read | FileShare.Delete, 1, FileOptions.DeleteOnClose);
    }

    // Called under the file lease. A hard process termination leaves this claim in place.
    public bool Claim(Guid preset, DateTimeOffset due, DateTimeOffset now)
    {
        var name = Path.Combine(folder, $"{preset:N}-{due.ToUnixTimeSeconds()}.claim");
        if (File.Exists(name)) return false;
        using (var claim = new FileStream(name, FileMode.CreateNew, FileAccess.Write, FileShare.None))
        {
            claim.WriteByte(1);
            claim.Flush(true);
        }
        foreach (var old in Directory.EnumerateFiles(folder, "*.claim"))
            if (File.GetLastWriteTimeUtc(old) < now.UtcDateTime.AddDays(-2) && old != name)
                TryDelete(old);
        return true;
    }

    public void Save(AutomationRun run)
    {
        Directory.CreateDirectory(folder);
        var path = Path.Combine(folder, $"{run.Started.UtcTicks:D19}-{run.Id:N}.json");
        AutomationStore.AtomicWrite(path, JsonSerializer.SerializeToUtf8Bytes(run, Json.Options));
        if (run.Status == RunStatus.Running) return;
        foreach (var file in Paths().Skip(Limit))
        {
            if (Guid.TryParseExact(Path.GetFileNameWithoutExtension(file).AsSpan(20), "N", out var id) && IsRunning(id))
                continue;
            TryDelete(file);
        }
    }

    IEnumerable<string> Paths() => Directory.EnumerateFiles(folder, "*.json")
        .Where(p => Path.GetFileName(p).Length == 57).OrderDescending(StringComparer.Ordinal);

    public IReadOnlyList<AutomationRun> Read() => !Directory.Exists(folder) ? []
        : Paths().Take(Limit).Select(ReadFile).OfType<AutomationRun>().ToArray();

    AutomationRun? ReadFile(string file)
    {
        try
        {
            using var stream = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
            if (stream.Length > 512 * 1024) return null;
            var r = JsonSerializer.Deserialize<AutomationRun>(stream, Json.Options);
            if (r is null || !Enum.IsDefined(r.Status) || !Enum.IsDefined(r.Mode) ||
                r.Events is null || r.Events.Any(e => e is null || string.IsNullOrEmpty(e.Message))) return null;
            return r.Status == RunStatus.Running && !IsRunning(r.Id) ? r with { Status = RunStatus.Interrupted } : r;
        }
        catch (Exception e) when (e is IOException or JsonException or UnauthorizedAccessException) { return null; }
    }

    public bool Clear()
    {
        if (!Directory.Exists(folder)) return true;
        using var idle = TryAcquire();
        if (idle is null) return false;
        foreach (var file in Paths()) File.Delete(file);
        return true;
    }

    static void TryDelete(string path)
    {
        try { File.Delete(path); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }
}
