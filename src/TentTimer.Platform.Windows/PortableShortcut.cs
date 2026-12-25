using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Text;

namespace TentTimer.Platform.Windows;

/// <summary>Read stored paths directly. IShellLink.Resolve would search, rewrite or prompt for missing targets.</summary>
internal sealed class PortableShortcut : IDisposable
{
    static readonly Guid ClassId = new("00021401-0000-0000-C000-000000000046");
    static readonly PropertyKey AppIdKey = new(new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3"), 5);
    readonly IShellLink link = (IShellLink)Activator.CreateInstance(Type.GetTypeFromCLSID(ClassId, true)!)!;

    internal sealed record Entry(string Target, string Directory, string Icon, int Index, string Arguments, string AppId);

    internal static bool Repair(string path, PortableInstallation installation)
    {
        var file = new FileInfo(path);
        if ((file.Attributes & (FileAttributes.ReadOnly | FileAttributes.ReparsePoint)) != 0 ||
            file.Length is < 76 or > 1_048_576) return false;
        var version = file.LastWriteTimeUtc;
        Entry before;
        using (var shortcut = new PortableShortcut()) before = shortcut.Load(path);
        if (before.Arguments is not ("" or "--tray") || before.AppId is not ("" or PortableInstallation.AppId) ||
            !installation.CanRedirect(before.Target)) return false;

        var launcher = installation.Launcher;
        var after = new Entry(launcher, installation.Root, launcher, 0, before.Arguments, PortableInstallation.AppId);
        if (before == after) return false;

        // Keep the user's description, hotkey and window style. Validate a sibling link before
        // replacing the original, and never restore a shortcut the user deleted while we worked.
        var temporary = Path.Combine(file.DirectoryName!, $".tt-{Guid.NewGuid():N}.lnk");
        try
        {
            // IPropertyStore.Commit may write to the loaded file. Only give it a writable copy.
            File.Copy(path, temporary);
            using (var edit = new PortableShortcut())
            {
                if (edit.Load(temporary, writable: true) != before) return false;
                edit.Save(temporary, after);
            }
            using (var check = new PortableShortcut())
                if (check.Load(temporary) != after) throw new IOException("Shortcut readback failed.");
            file.Refresh();
            if (!file.Exists || file.LastWriteTimeUtc != version || file.LinkTarget != null) return false;
            File.Replace(temporary, path, null);
            // SHCNE_UPDATEITEM | SHCNF_PATHW | SHCNF_FLUSHNOWAIT; leave the global icon cache alone.
            SHChangeNotify(0x2000, 0x2005, path, 0);
            return true;
        }
        finally { File.Delete(temporary); }
    }

    internal Entry Load(string path, bool writable = false)
    {
        ((IPersistFile)link).Load(path, writable ? 2 : 0);
        const int rawPath = 4, capacity = 32768;
        var buffer = new StringBuilder(capacity);
        link.GetPath(buffer, capacity, 0, rawPath);
        var target = buffer.ToString();
        link.GetWorkingDirectory(buffer.Clear(), capacity);
        var directory = buffer.ToString();
        link.GetIconLocation(buffer.Clear(), capacity, out var index);
        var icon = buffer.ToString();
        link.GetArguments(buffer.Clear(), capacity);
        ((IPropertyStore)link).GetValue(in AppIdKey, out var id);
        try
        {
            var appId = id.Type switch
            {
                0 => "",
                31 => Marshal.PtrToStringUni(id.Pointer) ?? "",
                _ => throw new InvalidDataException("Unexpected shortcut application identifier.")
            };
            return new(target, directory, icon, index, buffer.ToString(), appId);
        }
        finally { PropVariantClear(ref id); }
    }

    internal void Save(string path, Entry entry)
    {
        link.SetPath(entry.Target);
        link.SetWorkingDirectory(entry.Directory);
        link.SetIconLocation(entry.Icon, entry.Index);
        link.SetArguments(entry.Arguments);
        if (entry.AppId.Length > 0)
        {
            var properties = (IPropertyStore)link;
            var value = new PropVariant { Type = 31, Pointer = Marshal.StringToCoTaskMemUni(entry.AppId) };
            try { properties.SetValue(in AppIdKey, in value); }
            finally { PropVariantClear(ref value); }
            properties.Commit();
        }
        ((IPersistFile)link).Save(path, false);
    }

    public void Dispose() => Marshal.FinalReleaseComObject(link);

    [DllImport("shell32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    static extern void SHChangeNotify(int eventId, uint flags, string path, nint unused);

    [DllImport("ole32.dll")]
    static extern int PropVariantClear(ref PropVariant value);

    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    readonly struct PropertyKey(Guid format, uint id)
    {
        readonly Guid format = format;
        readonly uint id = id;
    }

    [StructLayout(LayoutKind.Explicit, Size = 24)]
    struct PropVariant
    {
        [FieldOffset(0)] public ushort Type;
        [FieldOffset(8)] public nint Pointer;
    }

    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore
    {
        void GetCount(out uint count);
        void GetAt(uint index, out PropertyKey key);
        void GetValue(in PropertyKey key, out PropVariant value);
        void SetValue(in PropertyKey key, in PropVariant value);
        void Commit();
    }

    [ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IShellLink
    {
        void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder path, int capacity, nint findData, int flags);
        void GetIDList(out nint id);
        void SetIDList(nint id);
        void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder text, int capacity);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string text);
        void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder path, int capacity);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string path);
        void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder args, int capacity);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string args);
        void GetHotkey(out short key);
        void SetHotkey(short key);
        void GetShowCmd(out int show);
        void SetShowCmd(int show);
        void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder path, int capacity, out int index);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string path, int index);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string path, uint reserved);
        void Resolve(nint owner, uint flags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string path);
    }
}
