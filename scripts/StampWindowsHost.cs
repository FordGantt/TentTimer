using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Build.Framework;
using Microsoft.Build.Utilities;

// The .NET SDK copies the DLL's version resource into apphost.exe. Stamp only RT_VERSION
// on the intermediate native host, before copying, packaging or signing. Keep RT_GROUP_ICON,
// the application manifest, the apphost binding and the managed assembly untouched.
public sealed class StampWindowsHost : Task
{
    [Required] public string Host { get; set; }
    [Required] public string Product { get; set; }
    [Required] public string Author { get; set; }
    [Required] public string Copyright { get; set; }
    [Required] public string VersionNumber { get; set; }
    [Required] public string FileNumber { get; set; }

    public override bool Execute()
    {
        try
        {
            ushort lang = 0;
            var module = LoadLibraryExW(Host, IntPtr.Zero, 2);
            if (module == IntPtr.Zero) throw new Win32Exception();
            try
            {
                if (!EnumResourceLanguagesW(module, (IntPtr)16, (IntPtr)1,
                    (m,t,n,l,p) => { lang=l; return true; }, IntPtr.Zero))
                    throw new Win32Exception();
            }
            finally { FreeLibrary(module); }

            byte[] version = BuildVersion(lang);
            var handle = BeginUpdateResourceW(Host, false);
            if (handle == IntPtr.Zero) throw new Win32Exception();
            if (!UpdateResourceW(handle, (IntPtr)16, (IntPtr)1, lang, version, (uint)version.Length))
            {
                var cause = new Win32Exception();
                EndUpdateResourceW(handle, true);
                throw cause;
            }
            if (!EndUpdateResourceW(handle, false)) throw new Win32Exception();
            return true;
        }
        catch (Exception error) { Log.LogErrorFromException(error); return false; }
    }

    byte[] BuildVersion(ushort language)
    {
        using (var stream = new MemoryStream())
        using (var writer = new BinaryWriter(stream, Encoding.Unicode))
        {
            void Align() { while (stream.Position % 4 != 0) writer.Write((byte)0); }
            void Wide(string text) => writer.Write(Encoding.Unicode.GetBytes(text + "\0"));
            void Block(string name, int length, int kind, Action write)
            {
                Align();
                long start = stream.Position;
                writer.Write((ushort)0);
                writer.Write((ushort)length);
                writer.Write((ushort)kind);
                Wide(name);
                Align();
                write();
                long end = stream.Position;
                stream.Position = start;
                writer.Write(checked((ushort)(end - start)));
                stream.Position = end;
            }
            void Field(string name, string value) => Block(name, value.Length + 1, 1, () => Wide(value));
            var v = new Version(FileNumber);
            Block("VS_VERSION_INFO", 52, 0, () =>
            {
                writer.Write(0xfeef04bdu);
                writer.Write(0x10000);
                for (int i = 0; i < 2; ++i)
                {
                    writer.Write((v.Major << 16) | v.Minor);
                    writer.Write((v.Build << 16) | v.Revision);
                }
                writer.Write(0x3f); writer.Write(0);
                writer.Write(0x40004); writer.Write(1);
                writer.Write(0); writer.Write(0); writer.Write(0);
                Block("StringFileInfo", 0, 1, () =>
                    Block(language.ToString("X4") + "04B0", 0, 1, () =>
                    {
                        Field("CompanyName", Author);
                        Field("FileDescription", Product);
                        Field("FileVersion", FileNumber);
                        Field("InternalName", Product);
                        Field("LegalCopyright", Copyright);
                        Field("OriginalFilename", Product + ".exe");
                        Field("ProductName", Product);
                        Field("ProductVersion", VersionNumber);
                    }));
                Block("VarFileInfo", 0, 1, () =>
                    Block("Translation", 4, 0, () => { writer.Write(language); writer.Write((ushort)1200); }));
            });
            return stream.ToArray();
        }
    }

    delegate bool EnumLanguage(IntPtr module, IntPtr type, IntPtr id, ushort language, IntPtr param);
    const string K = "kernel32.dll";
    [DllImport(K, SetLastError=true, CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern IntPtr LoadLibraryExW(string path, IntPtr file, uint flags);
    [DllImport(K)] static extern bool FreeLibrary(IntPtr module);
    [DllImport(K, SetLastError=true)] static extern bool EnumResourceLanguagesW(IntPtr module, IntPtr type, IntPtr name, EnumLanguage callback, IntPtr param);
    [DllImport(K, SetLastError=true, CharSet=CharSet.Unicode, ExactSpelling=true)]
    static extern IntPtr BeginUpdateResourceW(string file, bool deleteExisting);
    [DllImport(K, SetLastError=true)] static extern bool UpdateResourceW(IntPtr handle, IntPtr type, IntPtr name, ushort language, byte[] bytes, uint count);
    [DllImport(K, SetLastError=true)] static extern bool EndUpdateResourceW(IntPtr handle, bool discard);
}
