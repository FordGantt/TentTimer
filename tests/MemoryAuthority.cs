using TentTimer.Core;

namespace TentTimer;

// Use a fresh authority per test. No test needs to write credentials to the user's account.
internal sealed class MemoryAuthority : IAutomationAuthority
{
    readonly Dictionary<string, string> entries = new();
    public bool Unavailable { get; set; }
    public bool InterruptPublication { get; set; }
    public bool UnsafeLocation { get; set; }
    public void Forget() => entries.Clear();
    public string? Read(string profile) => Unavailable
        ? throw new IOException("AuthorityUnavailable") : entries.GetValueOrDefault(profile);

    public void Commit(string profile, string digest)
    {
        if (Unavailable) throw new IOException("AuthorityUnavailable");
        entries[profile] = digest;
        if (InterruptPublication) throw new IOException("Simulated interruption");
    }

    public IDisposable? ProtectLocation(string file, bool create) =>
        UnsafeLocation ? throw new UnauthorizedAccessException("UnsafeStorage") : null;
}
