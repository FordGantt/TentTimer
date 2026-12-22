using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;

namespace TentTimer.Core;

public static class AppPaths
{
    public const string ProductName = "TentTimer";
    public const string LegacyProductName = "NapPilot";

    /// <summary>Overrides the data folder only. OS task registrations still use the current Windows account.</summary>
    static readonly string? CustomDirectory = Environment.GetEnvironmentVariable("TENTTIMER_DATA_DIR") is { Length: > 0 } custom
        ? custom : Environment.GetEnvironmentVariable("NAPPILOT_DATA_DIR");
    public static bool UsesDefaultDirectory => string.IsNullOrEmpty(CustomDirectory);
    public static string DataDirectory { get; } = UsesDefaultDirectory ? Path.Combine(DataRoot, ProductName) : CustomDirectory!;
    public static string LegacyDirectory => Path.Combine(DataRoot, LegacyProductName);

    // .NET maps ApplicationData to ~/.config on macOS; Mac apps keep their data in Application Support.
    static string DataRoot => OperatingSystem.IsMacOS()
        ? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), "Library", "Application Support")
        : Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData);

    /// <summary>Creates the data directory, moving it over from the app's old name (PowerPlan) on first start.</summary>
    public static string EnsureDataDirectory()
    {
        var old = Path.Combine(DataRoot, "PowerPlan");
        if (UsesDefaultDirectory && !Directory.Exists(DataDirectory) && Directory.Exists(old))
            Directory.Move(old, DataDirectory);
        Directory.CreateDirectory(DataDirectory);
        return DataDirectory;
    }
}

// Synchronous, re-entrant file transactions shared by the tray and scheduler processes.
// A separate key per task lets an OS registration wait without blocking other tasks.
internal sealed class StoreLease : IDisposable
{
    readonly Mutex mutex;

    public static IDisposable Enter(object store, Guid? task = null) => store switch
    {
        JsonScheduleStore schedules => new StoreLease(schedules.FileName, task),
        JsonHistoryStore history => new StoreLease(history.FileName, task),
        _ => new InMemoryLease(store)
    };

    sealed class InMemoryLease : IDisposable
    {
        readonly object gate;
        public InMemoryLease(object gate) { this.gate = gate; Monitor.Enter(gate); }
        public void Dispose() => Monitor.Exit(gate);
    }

    internal static string Key(string path)
    {
        var file = Path.GetFullPath(path);
        if (OperatingSystem.IsWindows()) file = file.ToUpperInvariant();
        return Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(file)));
    }

    public StoreLease(string path, Guid? task = null)
    {
        var key = Key(path);
        // Keep the OS default ACL. Requiring an exact user-only descriptor rejects handles
        // created by another process with a different token, even under the same account.
        mutex = new Mutex(false, $"TentTimer-{key}-{task:N}",
            new NamedWaitHandleOptions { CurrentUserOnly = false, CurrentSessionOnly = false });
        try
        {
            if (!mutex.WaitOne(TimeSpan.FromSeconds(5)))
                throw new IOException("The TentTimer data file is busy.");
        }
        catch (AbandonedMutexException) { } // We own it now. Only complete JSON files were published.
        catch
        {
            mutex.Dispose();
            throw;
        }
    }

    public void Dispose()
    {
        mutex.ReleaseMutex();
        mutex.Dispose();
    }
}

internal static class Json
{
    public static readonly JsonSerializerOptions Options = new()
    {
        WriteIndented = true,
        Converters = { new JsonStringEnumConverter() },
    };

    public static T? Read<T>(string path) where T : class
    {
        try
        {
            // Windows may reject a replace while the destination is open, even when the
            // older snapshot was opened with delete sharing. Coordinate our own readers.
            using var read = new StoreLease(path);
            using var file = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
            return JsonSerializer.Deserialize<T>(file, Options);
        }
        catch (Exception error) when (error is FileNotFoundException or DirectoryNotFoundException) { return null; }
    }

    public static void Save<T>(string path, T value)
    {
        using var write = new StoreLease(path);
        Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(path))!);
        var temp = $"{path}.{Guid.NewGuid():N}.tmp";
        try
        {
            using (var file = new FileStream(temp, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                JsonSerializer.Serialize(file, value, Options);
                file.Flush(flushToDisk: true);
            }
            // A short-lived external reader (e.g. an indexer) can still hold a handle.
            // Retry only publication, never the edit or any associated scheduler action.
            for (var attempt = 0; ; attempt++)
            {
                try { File.Move(temp, path, overwrite: true); break; }
                catch (Exception e) when (OperatingSystem.IsWindows() && attempt < 4 &&
                    e is IOException or UnauthorizedAccessException && (e.HResult & 0xffff) is 5 or 32 or 33)
                {
                    Thread.Sleep(15 << attempt);
                }
            }
        }
        finally { if (File.Exists(temp)) File.Delete(temp); }
    }
}

public sealed class FileLog(string path) : ILog
{
    public void Write(string message)
    {
        using var write = new StoreLease(path);
        File.AppendAllText(path, $"{DateTimeOffset.Now:yyyy-MM-dd HH:mm:ss.fff zzz}  {message}{Environment.NewLine}");
    }
}

public sealed class JsonScheduleStore(string path) : IScheduleStore
{
    internal string FileName { get; } = Path.GetFullPath(path);

    public IReadOnlyList<Schedule> Load() => Json.Read<List<Schedule>>(FileName) ?? [];

    public void Save(IReadOnlyList<Schedule> schedules) => Json.Save(FileName, schedules);
}

public sealed class JsonHistoryStore(string path) : IHistoryStore
{
    internal string FileName { get; } = Path.GetFullPath(path);

    public IReadOnlyList<RunRecord> Load() => Json.Read<List<RunRecord>>(FileName) ?? [];

    public void Save(IReadOnlyList<RunRecord> records) => Json.Save(FileName, records);
}

// One small checkpoint per schedule, independent of the clearable history. No user text or
// command arguments. Always recheck under the per-schedule lease before acting.
internal sealed record ScheduleCheckpoint(string Plan, long LastDue, DateTimeOffset? PostponedTo,
    DateTimeOffset? Expected = null, long? WakeRetry = null);

internal sealed class ScheduleCheckpoints(IScheduleStore store)
{
    static readonly System.Runtime.CompilerServices.ConditionalWeakTable<IScheduleStore,
        System.Collections.Concurrent.ConcurrentDictionary<Guid, ScheduleCheckpoint>> VolatileStores = new();

    string? FileFor(Guid id) => store is JsonScheduleStore disk
        ? Path.Combine(disk.FileName + ".runs", $"{id:N}.json") : null;

    public ScheduleCheckpoint? Read(Schedule schedule)
    {
        var state = FileFor(schedule.Id) is { } file
            ? Json.Read<ScheduleCheckpoint>(file) : VolatileStores.GetOrCreateValue(store).GetValueOrDefault(schedule.Id);
        return state?.Plan == ScheduleTrigger.CalendarStamp(schedule) ? state : null;
    }

    public void Save(Schedule schedule, DateTimeOffset due, DateTimeOffset? postponed,
        DateTimeOffset? expected = null, long? wakeRetry = null)
    {
        var state = new ScheduleCheckpoint(ScheduleTrigger.CalendarStamp(schedule),
            due.ToUnixTimeSeconds(), postponed, expected, wakeRetry);
        if (FileFor(schedule.Id) is { } file) Json.Save(file, state);
        else VolatileStores.GetOrCreateValue(store)[schedule.Id] = state;
    }

    public void Remove(Guid id)
    {
        if (FileFor(id) is { } file)
        {
            if (File.Exists(file)) File.Delete(file);
        }
        else VolatileStores.GetOrCreateValue(store).TryRemove(id, out _);
    }
}

// A malformed optional appearance value must never invalidate the user's scheduling settings.
internal sealed class AppearanceReferenceConverter : JsonConverter<string>
{
    public override string? Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options)
    {
        if (reader.TokenType == JsonTokenType.String) return reader.GetString();
        reader.Skip();
        return null;
    }

    public override void Write(Utf8JsonWriter writer, string value, JsonSerializerOptions options) =>
        writer.WriteStringValue(value);
}

// Ignore damaged, optional appearance metadata without discarding the user's power settings.
internal sealed class ThemeUnlockConverter : JsonConverter<bool>
{
    public override bool Read(ref Utf8JsonReader reader, Type type, JsonSerializerOptions options)
    {
        if (reader.TokenType == JsonTokenType.True) return true;
        reader.Skip();
        return false;
    }

    public override void Write(Utf8JsonWriter writer, bool value, JsonSerializerOptions options) =>
        writer.WriteBooleanValue(value);
}

public sealed record AppSettings
{
    /// <summary>UI theme. A missing or unknown value follows the operating system.</summary>
    [JsonConverter(typeof(AppearanceReferenceConverter))]
    public string Theme { get; init; } = "System";

    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)]
    [JsonConverter(typeof(ThemeUnlockConverter))]
    public bool SpaceUnlocked { get; init; }

    /// <summary>Opaque reference to the last committed UI profile. The scheduler never interprets its contents.</summary>
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    [JsonConverter(typeof(AppearanceReferenceConverter))]
    public string? CustomThemeId { get; init; }

    /// <summary>BCP 47 language tag, or an empty string to follow the system display language.</summary>
    public string Language { get; init; } = "";

    /// <summary>
    /// Log power actions instead of performing them. On by default in Debug builds so development never powers the
    /// PC off; off in Release builds, which are what users install.
    /// </summary>
    public bool DryRun { get; init; } = DefaultDryRun;

    /// <summary>Let Windows handle sleep on Modern Standby hardware. Existing profiles retain S4.</summary>
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)]
    public bool UseModernStandby { get; init; }

    /// <summary>Seconds of warning before a scheduled shutdown or restart; the user can cancel in that time.</summary>
    public int ReminderSeconds { get; init; } = 60;

    // Import the old system countdown only on read. New saves contain just the app reminder.
    [JsonInclude, JsonPropertyName("ShutdownGraceSeconds")]
    internal int LegacyWarning { init => ReminderSeconds = value; }

    public bool CheckForUpdates { get; init; } = true;

    /// <summary>Set once start at sign-in has been switched on by default; see <see cref="StartAtSignIn"/>.</summary>
    public bool StartAtSignInDefaultApplied { get; init; }

    /// <summary>When on, a scheduled shutdown, restart or sleep asks before running if the user is active.</summary>
    public bool PauseForActiveUse { get; init; } = true;

    /// <summary>Below this much time since the last key press or click, the user counts as active.</summary>
    public int IdleThresholdSeconds { get; init; } = 120;

#if DEBUG
    const bool DefaultDryRun = true;
#else
    const bool DefaultDryRun = false;
#endif

    /// <summary>Read-only authorization check. Never create a default real-execution profile after a file race.</summary>
    public static AppSettings? ReadExisting(string path) => Json.Read<AppSettings>(path);

    public static AppSettings Load(string path)
    {
        if (File.Exists(path))
        {
            var settings = Json.Read<AppSettings>(path) ?? new();
            return settings.Theme is null ? settings with { Theme = "System" } : settings;
        }

        var defaults = new AppSettings();
        defaults.Save(path);
        return defaults;
    }

    // Apply only the first-run marker when the previous product already had its own startup choice.
    // Retain any keys that are unknown to the current settings model.
    public static void MarkMigratedProfile(string path)
    {
        var document = Json.Read<System.Text.Json.Nodes.JsonObject>(path) ?? new();
        document[nameof(StartAtSignInDefaultApplied)] = true;
        Json.Save(path, document);
    }

    public void Save(string path) => Json.Save(path, this);
}

public sealed class DryRunPowerController(ILog log) : IPowerController
{
    public void Shutdown() => log.Write("[dry-run] would shut down");
    public void Restart() => log.Write("[dry-run] would restart");
    public void Sleep() => log.Write("[dry-run] would sleep");
    public void Hibernate() => log.Write("[dry-run] would hibernate");
    public void TurnDisplayOn() => log.Write("[dry-run] would turn the display on");
}

/// <summary>Picks the real or the dry-run controller on every call, so the dry-run setting applies without a restart.</summary>
public sealed class SwitchingPowerController(Func<bool> dryRun, IPowerController real, IPowerController dry) : IPowerController
{
    IPowerController Current => dryRun() ? dry : real;

    public void Shutdown() => Current.Shutdown();
    public void Shutdown(Func<bool> allowLockedRetry) => Current.Shutdown(allowLockedRetry);
    public void Restart() => Current.Restart();
    public void Restart(Func<bool> allowLockedRetry) => Current.Restart(allowLockedRetry);
    public void Sleep() => Current.Sleep();
    public void Hibernate() => Current.Hibernate();
    public void TurnDisplayOn() => Current.TurnDisplayOn();
}
