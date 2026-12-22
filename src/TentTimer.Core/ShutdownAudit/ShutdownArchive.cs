using System.Globalization;
using System.Text.Json;

namespace TentTimer.Core;

/// <summary>
/// The GUI and the scheduled process share one small file per shutdown. A request does not
/// rewrite earlier logs or icons, and deleting an entry also removes its icons.
/// </summary>
public sealed class ShutdownArchive(string dataDirectory, TimeProvider? time = null)
{
    const int MaxRecords = 500;
    const int MaxRecordBytes = 4 * 1024 * 1024;
    readonly string root = Path.Combine(dataDirectory, "shutdown-audit");
    readonly TimeProvider clock = time ?? TimeProvider.System;

    string Preferences => Path.Combine(root, "options.json");
    string Watermark => Path.Combine(root, "presented.json");
    sealed record Presented(long Ticks);
    readonly record struct Entry(string File, long Ticks, Guid Id);

    public ShutdownAuditOptions Options() => Options(out _);

    public ShutdownAuditOptions Options(out bool damaged)
    {
        damaged = false;
        if (!File.Exists(Preferences)) return new();
        var settings = Read<ShutdownAuditOptions>(Preferences, 512 * 1024);
        damaged = settings is null;
        return settings?.Normalize() ?? new();
    }

    public void SaveOptions(ShutdownAuditOptions options)
    {
        var normalized = options.Normalize();
        using var lease = Acquire();
        Write(Preferences, normalized);
        Trim(normalized);
    }

    /// <summary>Run on demand. Never delete records using guessed defaults after a preferences error.</summary>
    public void Prune()
    {
        if (!Directory.Exists(root)) return;
        using var lease = Acquire();
        var options = Options(out var damaged);
        if (!damaged) Trim(options);
    }

    internal ShutdownLog? Begin(ShutdownLog record)
    {
        using var lease = Acquire();
        var options = Options();
        if (!options.Detect) return null;
        // A tray user may have added an exclusion while the scheduled process was scanning.
        // Complete must also receive this sanitized record so it cannot reintroduce an app.
        if (options.Ignore.Length > 0)
        {
            var ignored = new HashSet<string>(options.Ignore, StringComparer.OrdinalIgnoreCase);
            var kept = record.Snapshot.Applications.Where(app => !ignored.Contains(app.Process)).ToArray();
            record = record with { Snapshot = record.Snapshot with { Applications = kept } };
        }
        Write(FileFor(record), record);
        Trim(options);
        return record;
    }

    internal void Complete(ShutdownLog record, bool accepted)
    {
        using var lease = Acquire();
        var path = FileFor(record);
        // The user can clear the history between the request and its completion.
        if (File.Exists(path))
            Write(path, record with { Result = accepted ? ShutdownRequest.Accepted : ShutdownRequest.Failed });
    }

    public void Delete(ShutdownLog record)
    {
        using var lease = Acquire();
        File.Delete(FileFor(record));
    }

    public void Clear()
    {
        using var lease = Acquire();
        RemoveInterruptedWrites();
        foreach (var entry in Entries()) File.Delete(entry.File);
        File.Delete(Watermark);
    }

    /// <summary>Newest first. Callers can stop after filling a page without decoding all icons.</summary>
    public IEnumerable<ShutdownLog> History(DateOnly? day = null, string? app = null)
    {
        var options = Options(out var damaged);
        var cutoff = damaged ? 0 : Cutoff(options);
        foreach (var entry in Entries().Take(MaxRecords))
        {
            if (entry.Ticks < cutoff) yield break;
            if (day is not null && DateOnly.FromDateTime(new DateTimeOffset(entry.Ticks, TimeSpan.Zero).LocalDateTime) != day)
                continue;
            var log = Read<ShutdownLog>(entry.File, MaxRecordBytes);
            if (log is null || log.Id != entry.Id || log.DetectedAt.UtcTicks != entry.Ticks ||
                log.Action is not (PowerAction.Shutdown or PowerAction.Restart) || !Enum.IsDefined(log.Result) ||
                log.TaskName is null or { Length: > 256 } ||
                log.Snapshot?.Applications is not { Length: <= ApplicationSnapshot.MaxApplications } apps ||
                apps.Any(a => a?.Name is null or { Length: > 256 } || a.Process is null or { Length: > 255 } ||
                    a.IconPng?.Length > ApplicationSnapshot.MaxIconBytes || !Enum.IsDefined(a.Status))) continue;
            if (log.Matches(day, app)) yield return log;
        }
    }

    /// <summary>Only the latest actual request can produce one alert, even if both signals fire.</summary>
    public ShutdownLog? ForReminder(ShutdownReminder trigger, DateTimeOffset? signedInAt = null)
    {
        var options = Options();
        if (!options.Detect || (trigger == ShutdownReminder.SignIn
                ? !options.RemindAtSignIn || signedInAt is null : !options.RemindAfterResume)) return null;
        var candidate = History().FirstOrDefault(r => r.Result is ShutdownRequest.Started or ShutdownRequest.Accepted);
        if (candidate is null || (trigger == ShutdownReminder.SignIn && candidate.DetectedAt >= signedInAt) ||
            Read<Presented>(Watermark, 1024)?.Ticks >= candidate.DetectedAt.UtcTicks) return null;
        return candidate;
    }

    public void MarkPresented(ShutdownLog record)
    {
        using var lease = Acquire();
        if (File.Exists(FileFor(record)) && (Read<Presented>(Watermark, 1024)?.Ticks ?? 0) < record.DetectedAt.UtcTicks)
            Write(Watermark, new Presented(record.DetectedAt.UtcTicks));
    }

    long Cutoff(ShutdownAuditOptions options) => Math.Max(0, clock.GetUtcNow().UtcTicks -
        TimeSpan.FromDays(options.RetentionDays).Ticks);

    void Trim(ShutdownAuditOptions options)
    {
        RemoveInterruptedWrites();
        var cutoff = Cutoff(options);
        var count = 0;
        foreach (var entry in Entries())
            if (++count > MaxRecords || entry.Ticks < cutoff) File.Delete(entry.File);
    }

    string FileFor(ShutdownLog entry) => Path.Combine(root,
        FormattableString.Invariant($"entry-{entry.DetectedAt.UtcTicks:D19}-{entry.Id:N}.json"));

    // Under the cross-process lease, any leftover temporary file is from an interrupted
    // atomic write. Only remove names that this archive generates.
    void RemoveInterruptedWrites()
    {
        foreach (var entry in Entries(temporary: true)) File.Delete(entry.File);
        File.Delete(Preferences + ".tmp");
        File.Delete(Watermark + ".tmp");
    }

    IEnumerable<Entry> Entries(bool temporary = false)
    {
        if (!Directory.Exists(root)) yield break;
        var pattern = temporary ? "entry-*.json.tmp" : "entry-*.json";
        foreach (var path in Directory.EnumerateFiles(root, pattern).OrderDescending(StringComparer.Ordinal))
        {
            var name = Path.GetFileName(path);
            if (temporary) name = Path.GetFileNameWithoutExtension(name);
            if (name.Length != 63 || name[25] != '-' ||
                !long.TryParse(name.AsSpan(6, 19), NumberStyles.None, CultureInfo.InvariantCulture, out var ticks) ||
                ticks > DateTime.MaxValue.Ticks || !Guid.TryParseExact(name.AsSpan(26, 32), "N", out var id)) continue;
            yield return new(path, ticks, id);
        }
    }

    // A short cross-process lease serializes updates to a revision, deletion and retention.
    // No lease is held while inspecting programs, displaying a dialog or requesting power.
    FileStream Acquire()
    {
        Directory.CreateDirectory(root);
        var path = Path.Combine(root, "write.lock");
        for (int i = 0; ; i++)
        {
            try { return new FileStream(path, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None); }
            catch (IOException) when (i < 30) { Thread.Sleep(10); }
        }
    }

    static T? Read<T>(string path, int limit) where T : class
    {
        try
        {
            using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
            return stream.Length > limit ? null : JsonSerializer.Deserialize<T>(stream, Json.Options);
        }
        catch (Exception ex) when (ex is JsonException or FileNotFoundException or DirectoryNotFoundException)
        {
            return null;
        }
    }

    static void Write<T>(string path, T value)
    {
        var temporary = path + ".tmp";
        try
        {
            using (var stream = new FileStream(temporary, FileMode.Create, FileAccess.Write, FileShare.None))
            {
                JsonSerializer.Serialize(stream, value, Json.Options);
                stream.Flush(flushToDisk: true);
            }
            File.Move(temporary, path, true);
        }
        finally
        {
            File.Delete(temporary);
        }
    }
}
