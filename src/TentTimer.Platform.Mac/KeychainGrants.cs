using System.Runtime.InteropServices;
using System.Text.Json;
using TentTimer.Core;

namespace TentTimer.Platform.Mac;

/// <summary>Non-synchronizing, app-scoped Data Protection Keychain records.
/// A missing entitlement or inaccessible keychain is an error, never a file fallback.</summary>
internal sealed class KeychainGrants : IGrantStore
{
    const string Core = "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation";
    const string Security = "/System/Library/Frameworks/Security.framework/Security";
    const int NotFound = -25300;
    static readonly Lazy<nint> Sec = new(() => NativeLibrary.Load(Security));
    static readonly Lazy<nint> Cf = new(() => NativeLibrary.Load(Core));

    static nint Symbol(nint library, string name) =>
        Marshal.ReadIntPtr(NativeLibrary.GetExport(library, name));

    static void Check(int status)
    {
        if (status != 0) throw new InvalidOperationException($"{UiText.Get("ScheduleReview")} ({status})");
    }

    public ScheduleGrant? Read(Guid id)
    {
        using var query = new DictionaryScope();
        query.Identify(id);
        query.Flag("kSecReturnData");
        int status = SecItemCopyMatching(query.Handle, out var data);
        if (status == NotFound) return null;
        Check(status);
        if (data == 0) throw new InvalidDataException(UiText.Get("ScheduleReview"));
        try
        {
            var length = CFDataGetLength(data);
            if (length is <= 0 or > 4096) throw new InvalidDataException(UiText.Get("ScheduleReview"));
            var bytes = new byte[(int)length];
            Marshal.Copy(CFDataGetBytePtr(data), bytes, 0, bytes.Length);
            return JsonSerializer.Deserialize<ScheduleGrant>(bytes) ??
                throw new InvalidDataException(UiText.Get("ScheduleReview"));
        }
        finally { CFRelease(data); }
    }

    public void Write(Guid id, ScheduleGrant? grant)
    {
        using var query = new DictionaryScope();
        query.Identify(id);
        if (grant is null)
        {
            var status = SecItemDelete(query.Handle);
            if (status != NotFound) Check(status);
            return;
        }

        using var changes = new DictionaryScope();
        var bytes = JsonSerializer.SerializeToUtf8Bytes(grant);
        changes.Data(bytes);
        int update = SecItemUpdate(query.Handle, changes.Handle);
        if (update != NotFound)
        {
            Check(update);
            return;
        }
        query.Data(bytes);
        query.Attribute("kSecAttrAccessible", "kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly");
        Check(SecItemAdd(query.Handle, 0));
    }

    // Null callbacks leave ownership of all dictionary entries with this scope.
    sealed class DictionaryScope : IDisposable
    {
        internal nint Handle { get; } = Required(CFDictionaryCreateMutable(0, 0, 0, 0));
        readonly List<nint> owned = [];

        internal void Identify(Guid id)
        {
            Attribute("kSecClass", "kSecClassGenericPassword");
            Flag("kSecUseDataProtectionKeychain");
            Attribute("kSecUseAuthenticationUI", "kSecUseAuthenticationUIFail");
            StringValue("kSecAttrService", "com.tenttimer.schedule.v1");
            StringValue("kSecAttrAccount", id.ToString("N"));
        }

        static nint Required(nint ptr) => ptr != 0 ? ptr : throw new OutOfMemoryException();
        void Set(string key, nint value) => CFDictionarySetValue(Handle, Symbol(Sec.Value, key), Required(value));
        void Own(string key, nint value)
        {
            owned.Add(Required(value));
            Set(key, value);
        }

        internal void Attribute(string key, string name) => Set(key, Symbol(Sec.Value, name));
        internal void Flag(string key) => Set(key, Symbol(Cf.Value, "kCFBooleanTrue"));
        void StringValue(string key, string value) => Own(key, CFStringCreateWithCString(0, value, 0x08000100));
        internal void Data(byte[] bytes) => Own("kSecValueData", CFDataCreate(0, bytes, bytes.Length));

        public void Dispose()
        {
            CFRelease(Handle);
            foreach (var value in owned) CFRelease(value);
        }
    }

    [DllImport(Core)] static extern nint CFDictionaryCreateMutable(nint allocator, nint capacity, nint keys, nint values);
    [DllImport(Core)] static extern void CFDictionarySetValue(nint dictionary, nint key, nint value);
    [DllImport(Core)] static extern nint CFStringCreateWithCString(nint allocator,
        [MarshalAs(UnmanagedType.LPUTF8Str)] string value, uint encoding);
    [DllImport(Core)] static extern nint CFDataCreate(nint allocator, byte[] bytes, nint count);
    [DllImport(Core)] static extern nint CFDataGetLength(nint data);
    [DllImport(Core)] static extern nint CFDataGetBytePtr(nint data);
    [DllImport(Core)] static extern void CFRelease(nint value);
    [DllImport(Security)] static extern int SecItemCopyMatching(nint query, out nint value);
    [DllImport(Security)] static extern int SecItemAdd(nint attributes, nint result);
    [DllImport(Security)] static extern int SecItemUpdate(nint query, nint attributes);
    [DllImport(Security)] static extern int SecItemDelete(nint query);
}
