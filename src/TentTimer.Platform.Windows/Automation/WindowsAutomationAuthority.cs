using System.ComponentModel;
using System.Runtime.InteropServices;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>
/// Credential Manager keeps a 32-byte approval per local profile, independent of
/// exportable DPAPI files. Never store arguments, passwords or the preset here.
/// </summary>
public sealed class WindowsAutomationAuthority : IAutomationAuthority
{
    const uint Generic = 1;
    const uint LocalMachine = 2; // Persists for this user on this computer, not across machines.
    const int NotFound = 1168;

    static string Target(string profile) => "TentTimer:Automation:v1:" + profile;

    public string? Read(string profile)
    {
        if (!CredReadW(Target(profile), Generic, 0, out var ptr))
        {
            var status = Marshal.GetLastWin32Error();
            if (status == NotFound) return null;
            throw new IOException("AuthorityUnavailable", new Win32Exception(status));
        }
        try
        {
            var entry = Marshal.PtrToStructure<Credential>(ptr);
            if (entry.Type != Generic || entry.Persist != LocalMachine || entry.Size != 32 || entry.Data == 0)
                throw new InvalidDataException("ConfigInvalid");
            var bytes = new byte[32];
            Marshal.Copy(entry.Data, bytes, 0, bytes.Length);
            return Convert.ToHexString(bytes);
        }
        finally { CredFree(ptr); }
    }

    public void Commit(string profile, string digest)
    {
        var bytes = Convert.FromHexString(digest);
        if (bytes.Length != 32) throw new InvalidDataException("ConfigInvalid");
        var data = Marshal.AllocHGlobal(bytes.Length);
        try
        {
            Marshal.Copy(bytes, 0, data, bytes.Length);
            var entry = new Credential
            {
                TargetName = Target(profile), UserName = AppPaths.ProductName, Type = Generic, Persist = LocalMachine,
                Size = (uint)bytes.Length, Data = data
            };
            if (!CredWriteW(ref entry, 0))
                throw new IOException("AuthorityUnavailable", new Win32Exception());
        }
        finally { Marshal.FreeHGlobal(data); }
    }

    public IDisposable ProtectLocation(string file, bool create) =>
        WindowsLaunchSecurity.PinProfile(file, create);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct Credential
    {
        public uint Flags, Type;
        public string TargetName;
        public nint Comment;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWritten;
        public uint Size;
        public nint Data;
        public uint Persist, AttributeCount;
        public nint Attributes, Alias;
        public string UserName;
    }

    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CredReadW(string target, uint type, uint flags, out nint value);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CredWriteW(ref Credential entry, uint flags);
    [DllImport("advapi32.dll")]
    static extern void CredFree(nint value);
}
