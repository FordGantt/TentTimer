using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Principal;
using Microsoft.Win32.SafeHandles;
using TentTimer.Core;

namespace TentTimer.Platform.Windows;

/// <summary>Binds an approved launch to one verified, non-reparse executable until process creation completes.</summary>
public static class WindowsLaunchSecurity
{
    const uint GenericRead = 0x80000000;
    const uint ReadControl = 0x00020000;
    const uint ShareRead = 0x00000001;
    const uint ShareWrite = 0x00000002;
    const uint OpenExisting = 3;
    const uint OpenReparsePoint = 0x00200000;
    const uint BackupSemantics = 0x02000000;
    const uint Directory = 0x00000010;
    const uint ReparsePoint = 0x00000400;
    const uint OwnerSecurityInformation = 0x00000001;
    const uint DaclSecurityInformation = 0x00000004;
    const byte InheritOnlyAce = 0x08;
    const uint FileMutableRights = 0x500D0116; // generic all/write, delete, ACL/owner, and file content writes
    const uint DirectoryMutableRights = 0x500D0140; // generic all/write, delete, ACL/owner, attributes and delete-child

    static readonly HashSet<string> TrustedPrincipals = new(StringComparer.OrdinalIgnoreCase)
    {
        "S-1-5-18",       // LocalSystem
        "S-1-5-32-544",   // Builtin Administrators
        "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464" // TrustedInstaller
    };

    public static LaunchIdentity Authorize(string path)
    {
        using var opened = Open(path, expected: null);
        return opened.Identity;
    }

    internal static OpenedLaunch Open(string path, LaunchIdentity? expected)
    {
        var failure = expected is null ? "UnsafeProgram" : "LaunchReview";
        if (new AutomationStep { Target = path }.Validate() is not null)
            throw new StepException(failure);
        var directories = new List<SafeFileHandle>();
        FileStream? file = null;
        try
        {
            var fullPath = Path.GetFullPath(path);
            var root = Path.GetPathRoot(fullPath);
            if (root is null || new DriveInfo(root).DriveType != DriveType.Fixed) throw new StepException(failure);
            using var userToken = WindowsIdentity.GetCurrent();
            var currentUser = userToken.User?.Value ?? throw new StepException(failure);
            var review = new SharedLaunchAccess();
            PinParents(fullPath, currentUser, failure, directories, create: false, review);

            var executable = CreateFileW(fullPath, GenericRead | ReadControl, ShareRead, 0, OpenExisting,
                OpenReparsePoint, 0);
            if (executable.IsInvalid)
            {
                var error = Marshal.GetLastWin32Error();
                executable.Dispose();
                throw new Win32Exception(error);
            }
            try { file = new FileStream(executable, FileAccess.Read); }
            catch { executable.Dispose(); throw; }
            var info = VerifyObject(executable, currentUser, failure, review, directory: false);
            var canonical = FinalPath(executable);
            // Never dispatch a different spelling (e.g. a short-name alias) without
            // applying the same program policy and pinning its directory chain.
            if (!string.Equals(fullPath, canonical, StringComparison.OrdinalIgnoreCase) ||
                new AutomationStep { Target = canonical }.Validate() is not null)
                throw new StepException(failure);
            var identity = new LaunchIdentity
            {
                CanonicalPath = canonical,
                VolumeSerialNumber = info.VolumeSerialNumber,
                FileId = ((ulong)info.FileIndexHigh << 32) | info.FileIndexLow,
                Sha256 = Convert.ToHexString(SHA256.HashData(file)),
                SharedAccessHash = review.Fingerprint()
            };
            if (!identity.IsValid() || expected is not null && !SameIdentity(expected, identity))
                throw new StepException(failure);
            return new OpenedLaunch(identity, file, directories);
        }
        catch (Exception error)
        {
            file?.Dispose();
            foreach (var handle in directories) handle.Dispose();
            if (error is Win32Exception or IOException or UnauthorizedAccessException or NotSupportedException
                or ArgumentException or System.Security.SecurityException)
                throw new StepException(failure);
            throw;
        }
    }

    sealed class Pins : List<SafeFileHandle>, IDisposable
    {
        public void Dispose()
        {
            foreach (var handle in this) handle.Dispose();
        }
    }

    internal static IDisposable PinProfile(string path, bool create)
    {
        var pins = new Pins();
        try
        {
            if (path.Length < 3 || !char.IsAsciiLetter(path[0]) || path[1] != ':' ||
                new DriveInfo(Path.GetPathRoot(path)!).DriveType != DriveType.Fixed)
                throw new InvalidDataException("UnsafeStorage");
            using var token = WindowsIdentity.GetCurrent();
            PinParents(path, token.User?.Value ?? throw new UnauthorizedAccessException(),
                "UnsafeStorage", pins, create, review: null);
            return pins;
        }
        catch (Exception e)
        {
            pins.Dispose();
            if (e is StepException or Win32Exception or UnauthorizedAccessException or System.Security.SecurityException)
                throw new InvalidDataException("UnsafeStorage", e);
            throw;
        }
    }

    static void PinParents(string fullPath, string currentUser, string failure,
        List<SafeFileHandle> directories, bool create, SharedLaunchAccess? review)
    {
        var parent = Path.GetDirectoryName(fullPath);
        foreach (var directory in ParentDirectories(fullPath))
        {
            if (create && !System.IO.Directory.Exists(directory)) System.IO.Directory.CreateDirectory(directory);
            var handle = CreateFileW(directory, ReadControl, ShareRead | ShareWrite, 0, OpenExisting,
                OpenReparsePoint | BackupSemantics, 0);
            if (handle.IsInvalid)
            {
                var error = Marshal.GetLastWin32Error();
                handle.Dispose();
                throw new Win32Exception(error);
            }
            directories.Add(handle);
            var directParent = string.Equals(directory, parent, StringComparison.OrdinalIgnoreCase);
            VerifyObject(handle, currentUser, failure, review, directory: true, directParent);
            if (review is null && directParent && !string.Equals(directory, FinalPath(handle), StringComparison.OrdinalIgnoreCase))
                throw new StepException(failure);
        }
    }

    static IEnumerable<string> ParentDirectories(string path)
    {
        var root = Path.GetPathRoot(path)!;
        yield return root;
        var parts = path[root.Length..].Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries);
        var current = root;
        for (var i = 0; i + 1 < parts.Length; i++)
        {
            current = Path.Combine(current, parts[i]);
            yield return current;
        }
    }

    static FileInformation VerifyObject(SafeFileHandle handle, string currentUser, string failure,
        SharedLaunchAccess? review, bool directory, bool directParent = false)
    {
        if (!GetFileInformationByHandle(handle, out var info)) throw new Win32Exception(Marshal.GetLastWin32Error());
        if ((info.FileAttributes & ReparsePoint) != 0 ||
            ((info.FileAttributes & Directory) != 0) != directory ||
            !ProtectedAcl(handle, currentUser, directory, directParent, review))
            throw new StepException(failure);
        return info;
    }

    static bool ProtectedAcl(SafeFileHandle handle, string currentUser, bool directory, bool directParent,
        SharedLaunchAccess? review)
    {
        var result = GetSecurityInfo(handle, 1, OwnerSecurityInformation | DaclSecurityInformation,
            out var owner, out _, out var dacl, out _, out var descriptor);
        if (result != 0) throw new Win32Exception((int)result);
        try
        {
            if (owner == 0 || !IsValidSid(owner) || dacl == 0 || !Trusted(owner, currentUser)) return false;
            // Profiles never receive an exception, even for grants approved for a launch.
            review?.BeginObject(directory);
            var count = (ushort)Marshal.ReadInt16(dacl, 4);
            for (var i = 0; i < count; i++)
            {
                if (!GetAce(dacl, i, out var ace)) throw new Win32Exception(Marshal.GetLastWin32Error());
                var type = Marshal.ReadByte(ace);
                if ((Marshal.ReadByte(ace, 1) & InheritOnlyAce) != 0) continue;
                var mask = (uint)Marshal.ReadInt32(ace, 4);
                if (type == 1 && review is not null && IsValidSid(ace + 8))
                    review.Deny(new SecurityIdentifier(ace + 8), mask);
                if (type is not (0 or 4 or 5 or 9 or 11)) continue; // access-allowed ACE variants
                var sid = type == 4 ? 0 : AllowedSid(ace, type);
                var valid = sid != 0 && IsValidSid(sid);
                if (!UnsafeAccess(mask, directory, false, valid && Trusted(sid, currentUser), directParent)) continue;
                if (!valid || type != 0 || review is null || !review.Allow(new SecurityIdentifier(sid), mask))
                    return false;
            }
            return review is null || review.EndObject();
        }
        finally { if (descriptor != 0) LocalFree(descriptor); }
    }

    static nint AllowedSid(nint ace, byte type)
    {
        if (type is 0 or 9) return ace + 8;
        var flags = (uint)Marshal.ReadInt32(ace, 8);
        var offset = 12 + ((flags & 1) != 0 ? 16 : 0) + ((flags & 2) != 0 ? 16 : 0);
        return ace + offset;
    }

    static bool Trusted(nint sid, string currentUser)
    {
        var value = new SecurityIdentifier(sid).Value;
        return string.Equals(value, currentUser, StringComparison.OrdinalIgnoreCase) || TrustedPrincipals.Contains(value);
    }

    // Adding a sibling far above the program (e.g. C:\) cannot replace a pinned directory.
    // In the program's working directory it would allow injecting adjacent files.
    internal static bool UnsafeAccess(uint mask, bool directory, bool inheritOnly, bool trusted, bool directParent = false) =>
        !inheritOnly && !trusted && (mask & (directory
            ? DirectoryMutableRights | (directParent ? 0x116u : 0u)
            : FileMutableRights)) != 0;

    internal static bool SameIdentity(LaunchIdentity expected, LaunchIdentity actual)
    {
        if (!expected.IsValid() || !actual.IsValid() || !string.Equals(expected.CanonicalPath, actual.CanonicalPath,
            StringComparison.OrdinalIgnoreCase) || expected.VolumeSerialNumber != actual.VolumeSerialNumber ||
            expected.FileId != actual.FileId || expected.SharedAccessHash != actual.SharedAccessHash) return false;
        return CryptographicOperations.FixedTimeEquals(Convert.FromHexString(expected.Sha256),
            Convert.FromHexString(actual.Sha256));
    }

    static string FinalPath(SafeFileHandle handle)
    {
        var length = GetFinalPathNameByHandleW(handle, null, 0, 0);
        if (length == 0 || length > 32767) throw new Win32Exception(Marshal.GetLastWin32Error());
        var buffer = new char[length + 1];
        var written = GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Length, 0);
        if (written == 0 || written >= buffer.Length) throw new Win32Exception(Marshal.GetLastWin32Error());
        var path = new string(buffer, 0, (int)written);
        return path.StartsWith(@"\\?\", StringComparison.Ordinal) ? path[4..] : path;
    }

    internal sealed class OpenedLaunch(LaunchIdentity identity, FileStream file,
        IReadOnlyList<SafeFileHandle> directories) : IDisposable
    {
        public LaunchIdentity Identity { get; } = identity;

        public Process Start(string arguments, bool createNoWindow) => Process.Start(new ProcessStartInfo
        {
            FileName = Identity.CanonicalPath,
            Arguments = arguments,
            UseShellExecute = false,
            WorkingDirectory = Path.GetDirectoryName(Identity.CanonicalPath)!,
            CreateNoWindow = createNoWindow
        }) ?? throw new StepException("OpenFailed");

        public void Dispose()
        {
            file.Dispose();
            foreach (var handle in directories) handle.Dispose();
        }
    }

    [StructLayout(LayoutKind.Sequential)]
    struct FileInformation
    {
        public uint FileAttributes;
        public System.Runtime.InteropServices.ComTypes.FILETIME CreationTime;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastAccessTime;
        public System.Runtime.InteropServices.ComTypes.FILETIME LastWriteTime;
        public uint VolumeSerialNumber;
        public uint FileSizeHigh;
        public uint FileSizeLow;
        public uint NumberOfLinks;
        public uint FileIndexHigh;
        public uint FileIndexLow;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFileW(string fileName, uint desiredAccess, uint shareMode, nint securityAttributes,
        uint creationDisposition, uint flagsAndAttributes, nint templateFile);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool GetFileInformationByHandle(SafeFileHandle file, out FileInformation information);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern uint GetFinalPathNameByHandleW(SafeFileHandle file, [Out] char[]? path, uint length, uint flags);

    [DllImport("advapi32.dll", SetLastError = true)]
    static extern uint GetSecurityInfo(SafeFileHandle handle, int objectType, uint securityInformation,
        out nint owner, out nint group, out nint dacl, out nint sacl, out nint securityDescriptor);

    [DllImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool GetAce(nint acl, int index, out nint ace);

    [DllImport("advapi32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool IsValidSid(nint sid);

    [DllImport("kernel32.dll")]
    static extern nint LocalFree(nint memory);
}
