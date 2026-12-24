using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Security.Principal;
using Microsoft.Win32.SafeHandles;

namespace TentTimer.Core;

/// <summary>The same account must coordinate disk transactions and claims across login sessions.</summary>
internal static class UserMutex
{
    internal static NamedWaitHandleOptions Options => new() { CurrentUserOnly = true, CurrentSessionOnly = false };

    internal static Mutex Create(string name, out bool first)
    {
        // An ACL alone prevents opening a hostile object, but doesn't prevent another user
        // from reserving a predictable name first. Use a SID boundary for the namespace too.
        var scoped = OperatingSystem.IsWindows() ? WindowsNamespace.Prefix + name : name;
        return new Mutex(false, scoped, Options, out first);
    }

    [SupportedOSPlatform("windows")]
    static class WindowsNamespace
    {
        const string Alias = "TentTimer.Private.v1";
        // Keep the alias mapped for this process. Destroying a shared namespace on exit
        // would let a new scheduler lose contact with a still-running tray.
        static readonly Lazy<NamespaceHandle> Reservation = new(Reserve);
        public static string Prefix
        {
            get
            {
                _ = Reservation.Value;
                return Alias + "\\";
            }
        }

        static NamespaceHandle Reserve()
        {
            using var account = WindowsIdentity.GetCurrent();
            var sid = account.User ?? throw new UnauthorizedAccessException();
            var bytes = new byte[sid.BinaryLength];
            sid.GetBinaryForm(bytes, 0);
            var boundary = CreateBoundaryDescriptorW(Alias, 0);
            if (boundary == 0) throw new Win32Exception();
            nint descriptor = 0;
            try
            {
                if (!AddSIDToBoundaryDescriptor(ref boundary, bytes)) throw new Win32Exception();
                if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    $"O:{sid.Value}D:P(A;;GA;;;{sid.Value})(A;;GA;;;SY)", 1, out descriptor, 0))
                    throw new Win32Exception();
                var security = new SecurityAttributes { Length = Marshal.SizeOf<SecurityAttributes>(), Descriptor = descriptor };
                var handle = CreatePrivateNamespaceW(ref security, boundary, Alias);
                if (handle != 0) return new NamespaceHandle(handle);
                const int alreadyExists = 183;
                if (Marshal.GetLastWin32Error() != alreadyExists) throw new Win32Exception();
                handle = OpenPrivateNamespaceW(boundary, Alias);
                return handle != 0 ? new NamespaceHandle(handle) : throw new Win32Exception();
            }
            finally
            {
                DeleteBoundaryDescriptor(boundary);
                if (descriptor != 0) LocalFree(descriptor);
            }
        }

        sealed class NamespaceHandle : SafeHandleZeroOrMinusOneIsInvalid
        {
            internal NamespaceHandle(nint value) : base(true) => SetHandle(value);
            protected override bool ReleaseHandle() => ClosePrivateNamespace(handle, 0);
        }

        [StructLayout(LayoutKind.Sequential)]
        struct SecurityAttributes
        {
            public int Length;
            public nint Descriptor;
            public int Inherit;
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern nint CreateBoundaryDescriptorW(string name, uint flags);
        [DllImport("kernel32.dll", SetLastError = true)]
        static extern bool AddSIDToBoundaryDescriptor(ref nint boundary, byte[] sid);
        [DllImport("kernel32.dll")]
        static extern void DeleteBoundaryDescriptor(nint boundary);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern nint CreatePrivateNamespaceW(ref SecurityAttributes attributes, nint boundary, string alias);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern nint OpenPrivateNamespaceW(nint boundary, string alias);
        [DllImport("kernel32.dll")]
        [return: MarshalAs(UnmanagedType.U1)]
        static extern bool ClosePrivateNamespace(nint handle, uint flags);
        [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        static extern bool ConvertStringSecurityDescriptorToSecurityDescriptorW(string sddl, uint revision, out nint sd, nint size);
        [DllImport("kernel32.dll")]
        static extern nint LocalFree(nint ptr);
    }
}
