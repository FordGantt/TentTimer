using System.Security.Cryptography;
using System.Text.Json;

namespace TentTimer.Core;

public interface IAutomationVault
{
    byte[] Protect(byte[] plain);
    byte[] Unprotect(byte[] stored);
}

/// <summary>The current encrypted revision is authorized outside the mutable profile.</summary>
public interface IAutomationAuthority
{
    string? Read(string profile);
    void Commit(string profile, string digest);
    IDisposable? ProtectLocation(string file, bool create);
}

public sealed class AutomationStore(string dataDirectory, IAutomationVault vault, IAutomationAuthority authority)
{
    readonly string folder = Path.GetFullPath(Path.Combine(dataDirectory, "automation"));
    string FileName => Path.Combine(folder, "presets.dat");
    string Pending => FileName + ".pending";
    string Profile => StoreLease.Key(FileName);
    const int MaxBytes = 16 * 1024 * 1024;

    public bool Exists => File.Exists(FileName) || File.Exists(Pending);

    public AutomationConfig Load()
    {
        using var gate = new StoreLease(FileName);
        if (!Exists && !Directory.Exists(folder))
        {
            if (authority.Read(Profile) is not null) throw new InvalidDataException("ConfigInvalid");
            return new();
        }
        using var protection = authority.ProtectLocation(FileName, create: false);
        return ReadCurrent();
    }

    AutomationConfig ReadCurrent()
    {
        try
        {
            var approved = authority.Read(Profile);
            byte[]? bytes;
            try { bytes = ReadBytes(FileName); }
            catch (InvalidDataException) when (approved is not null && File.Exists(Pending)) { bytes = null; }
            if (approved is not null && !Matches(bytes, approved))
            {
                // Commit writes the external marker before publishing the file. Only the
                // exact staged bytes may complete an interrupted publication.
                bytes = ReadBytes(Pending);
                if (!Matches(bytes, approved)) throw new InvalidDataException("ConfigInvalid");
                File.Move(Pending, FileName, true);
            }
            if (bytes is null) return new();
            var plain = vault.Unprotect(bytes);
            try
            {
                var config = JsonSerializer.Deserialize<AutomationConfig>(plain, Json.Options);
                if (config is null || config.Revision == Guid.Empty || config.Validate() is not null)
                    throw new InvalidDataException();
                return approved is null ? AsDrafts(config) : config with { Options = config.Options.Normalize() };
            }
            finally { CryptographicOperations.ZeroMemory(plain); }
        }
        catch (Exception e) when (e is JsonException or CryptographicException or InvalidDataException or ArgumentException)
        {
            throw new InvalidDataException("ConfigInvalid", e);
        }
    }

    static bool Matches(byte[]? bytes, string digest) => bytes is not null &&
        string.Equals(Convert.ToHexString(SHA256.HashData(bytes)), digest, StringComparison.Ordinal);

    static byte[]? ReadBytes(string path)
    {
        if (!File.Exists(path)) return null;
        if (File.GetAttributes(path).HasFlag(FileAttributes.ReparsePoint)) throw new InvalidDataException();
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        if (stream.Length is <= 0 or > MaxBytes) throw new InvalidDataException();
        var bytes = new byte[(int)stream.Length];
        stream.ReadExactly(bytes);
        return bytes;
    }

    // No automatic first-use trust. Migration/import keeps names, plan references and
    // editable actions, but never unattended permissions or process approvals.
    static AutomationConfig AsDrafts(AutomationConfig config) => config with
    {
        // Separate draft and approved editor revisions even when a marker was lost mid-edit.
        Revision = new Guid(SHA256.HashData(config.Revision.ToByteArray()).AsSpan(0, 16)),
        Options = new AutomationOptions { UnlockTimeoutSeconds = config.Options.Normalize().UnlockTimeoutSeconds },
        Presets = config.Presets.Select(p => p with
        {
            RequiresReview = true,
            Steps = p.Steps.Select(s => s with { LaunchIdentity = null, RunInBackground = false }).ToArray()
        }).ToArray()
    };

    /// <summary>Serialize cross-process changes independently of any lock file inside the profile.</summary>
    public AutomationConfig Save(AutomationConfig config, bool reset = false)
    {
        if (reset) config = new();
        if (config.Validate() is { } code) throw new InvalidDataException(code);
        using var gate = new StoreLease(FileName);
        using var protection = authority.ProtectLocation(FileName, create: true);
        Directory.CreateDirectory(folder);
        if (!reset && ReadCurrent().Revision != config.Revision) throw new InvalidDataException("Changed");
        var saved = config with { Revision = Guid.NewGuid(), Options = config.Options.Normalize() };
        var plain = JsonSerializer.SerializeToUtf8Bytes(saved, Json.Options);
        try
        {
            var bytes = vault.Protect(plain);
            if (bytes.Length is <= 0 or > MaxBytes) throw new InvalidDataException("ConfigInvalid");
            AtomicWrite(Pending, bytes);
            authority.Commit(Profile, Convert.ToHexString(SHA256.HashData(bytes)));
            File.Move(Pending, FileName, true);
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
