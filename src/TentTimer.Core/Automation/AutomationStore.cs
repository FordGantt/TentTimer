using System.Security.Cryptography;
using System.Text.Json;

namespace TentTimer.Core;

public interface IAutomationVault
{
    byte[] Protect(byte[] plain);
    byte[] Unprotect(byte[] stored);
}

/// <summary>A separate, versioned file. Loading settings does not create folders, start watchers or touch schedules.</summary>
public sealed class AutomationStore(string dataDirectory, IAutomationVault vault)
{
    readonly string folder = Path.Combine(dataDirectory, "automation");
    string FileName => Path.Combine(folder, "presets.dat");
    const int MaxBytes = 16 * 1024 * 1024;
    public bool Exists => File.Exists(FileName);

    public AutomationConfig Load()
    {
        if (!Exists) return new();
        try
        {
            using var stream = new FileStream(FileName, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
            if (stream.Length is <= 0 or > MaxBytes) throw new InvalidDataException();
            var buffer = new byte[(int)stream.Length];
            stream.ReadExactly(buffer);
            var plain = vault.Unprotect(buffer);
            try
            {
                var config = JsonSerializer.Deserialize<AutomationConfig>(plain, Json.Options);
                if (config is null || config.Revision == Guid.Empty || config.Validate() is not null)
                    throw new InvalidDataException();
                return config with { Options = config.Options.Normalize() };
            }
            finally { CryptographicOperations.ZeroMemory(plain); }
        }
        catch (Exception e) when (e is JsonException or CryptographicException or InvalidDataException or ArgumentException)
        {
            throw new InvalidDataException("ConfigInvalid", e);
        }
    }

    /// <summary>Reject edits based on a stale selection from a second window. A reset always requires explicit UI confirmation.</summary>
    public AutomationConfig Save(AutomationConfig config, bool reset = false)
    {
        if (config.Validate() is { } code) throw new InvalidDataException(code);
        Directory.CreateDirectory(folder);
        using var gate = new FileStream(Path.Combine(folder, "writer.lock"), FileMode.OpenOrCreate, FileAccess.Write, FileShare.None);
        if (!reset && Load().Revision != config.Revision) throw new InvalidDataException("Changed");
        var saved = config with { Revision = Guid.NewGuid(), Options = config.Options.Normalize() };
        var plain = JsonSerializer.SerializeToUtf8Bytes(saved, Json.Options);
        try
        {
            var bytes = vault.Protect(plain);
            if (bytes.Length is <= 0 or > MaxBytes) throw new InvalidDataException("ConfigInvalid");
            AtomicWrite(FileName, bytes);
        }
        finally { CryptographicOperations.ZeroMemory(plain); }
        return saved;
    }

    internal static void AtomicWrite(string path, byte[] bytes)
    {
        var temporary = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            using (var file = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None))
            {
                file.Write(bytes);
                file.Flush(true);
            }
            File.Move(temporary, path, true);
        }
        finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }
}
