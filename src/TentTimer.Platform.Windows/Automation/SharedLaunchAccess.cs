using System.Security.AccessControl;
using System.Security.Cryptography;
using System.Security.Principal;
using System.Text;

namespace TentTimer.Platform.Windows;

/// <summary>Per-launch exceptions for Modify on the executable or its parents. Never used for storage or owners.</summary>
internal sealed class SharedLaunchAccess
{
    const uint Modify = (uint)(FileSystemRights.Modify | FileSystemRights.Synchronize);
    const uint DeleteChild = (uint)FileSystemRights.DeleteSubdirectoriesAndFiles;
    readonly StringBuilder grants = new();
    int component;
    uint authenticated, additional, denied;

    public void BeginObject(bool directory)
    {
        component++;
        authenticated = additional = 0;
        denied = directory ? 0 : DeleteChild; // Only directories can have children.
    }

    public void Deny(SecurityIdentifier sid, uint mask)
    {
        if (sid.IsWellKnown(WellKnownSidType.WorldSid)) denied |= mask & DeleteChild;
    }

    public bool Allow(SecurityIdentifier sid, uint mask)
    {
        if (sid.IsWellKnown(WellKnownSidType.AuthenticatedUserSid))
        {
            if ((mask & ~Modify) != 0) return false;
            authenticated |= mask;
        }
        else
        {
            // Some workspaces also carry a non-unique-authority SID. Its prefix alone
            // never grants trust. Require every effective right to be covered on this
            // very object by Authenticated Users, irrespective of allow-ACE order.
            if (!sid.Value.StartsWith("S-1-4-", StringComparison.Ordinal) ||
                sid.BinaryLength != 16 || (mask & ~denied) == 0 || (mask & ~denied & ~Modify) != 0) return false;
            additional |= mask & ~denied;
        }
        grants.Append(FormattableString.Invariant($"{component}:{sid.Value}:{mask:X8};"));
        return true;
    }

    public bool EndObject() => (additional & ~authenticated) == 0;

    // Include the component index, principals and masks so consent cannot migrate
    // from a shared drive root to a newly writable program or working directory.
    public string? Fingerprint() => grants.Length == 0 ? null :
        Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(grants.ToString())));
}
