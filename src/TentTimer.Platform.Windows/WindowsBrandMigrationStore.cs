using System.Runtime.InteropServices;
using Microsoft.Win32;

namespace TentTimer.Platform.Windows;

internal sealed record RegisteredPlan(string Xml, int State, bool Enabled);

internal interface IBrandMigrationStore
{
    RegisteredPlan? Read(string name);
    void CreateDisabled(string name, string xml);
    void SetEnabled(string name, bool enabled);
    void Delete(string name);
    object? ReadStartup(string name, bool approval);
    void WriteStartup(string name, bool approval, object? value);
}

// Only the exact root task names of plans in the current user's profile are queried.
internal sealed class WindowsBrandMigrationStore(string account) : IBrandMigrationStore, IDisposable
{
    object? service, folder;

    dynamic Root
    {
        get
        {
            if (folder is null)
            {
                service = Activator.CreateInstance(Type.GetTypeFromProgID("Schedule.Service", throwOnError: true)!)!;
                ((dynamic)service).Connect();
                folder = ((dynamic)service).GetFolder(@"\");
            }
            return folder!;
        }
    }

    public RegisteredPlan? Read(string name)
    {
        var root = Root;
        object task;
        try { task = root.GetTask(name); }
        catch (Exception e) when (e.HResult == unchecked((int)0x80070002)) { return null; }
        try
        {
            dynamic registration = task;
            return new((string)registration.Xml, (int)registration.State, (bool)registration.Enabled);
        }
        finally { Marshal.ReleaseComObject(task); }
    }

    public void CreateDisabled(string name, string xml)
    {
        // TASK_CREATE only. A concurrent registration must not be overwritten.
        const int create = 2, disable = 8, ignoreRegistrationTriggers = 32, interactiveToken = 3;
        object task = Root.RegisterTask(name, xml, create | disable | ignoreRegistrationTriggers,
            account, null, interactiveToken, null);
        Marshal.ReleaseComObject(task);
    }

    public void Update(string name, string xml, bool enabled)
    {
        // Update only: never recreate a concurrent deletion or run a registration trigger.
        const int update = 4, disable = 8, ignoreRegistrationTriggers = 32, interactiveToken = 3;
        object task = Root.RegisterTask(name, xml, update | ignoreRegistrationTriggers | (enabled ? 0 : disable),
            account, null, interactiveToken, null);
        Marshal.ReleaseComObject(task);
    }

    public void SetEnabled(string name, bool enabled)
    {
        object task = Root.GetTask(name);
        try { ((dynamic)task).Enabled = enabled; }
        finally { Marshal.ReleaseComObject(task); }
    }

    public void Delete(string name) => Root.DeleteTask(name, 0);

    static string Key(bool approval) => approval ? WindowsLoginItem.ApprovedKey : WindowsLoginItem.RunKey;
    static RegistryValueKind Kind(bool approval) => approval ? RegistryValueKind.Binary : RegistryValueKind.String;

    public object? ReadStartup(string name, bool approval)
    {
        using var key = Registry.CurrentUser.OpenSubKey(Key(approval));
        var value = key?.GetValue(name, null, RegistryValueOptions.DoNotExpandEnvironmentNames);
        if (key != null && key.GetValueNames().Contains(name, StringComparer.OrdinalIgnoreCase) &&
            (value is null || key.GetValueKind(name) != Kind(approval)))
            throw new InvalidOperationException($"Unexpected startup value type for {name}.");
        return value;
    }

    public void WriteStartup(string name, bool approval, object? value)
    {
        if (value is null)
        {
            using var existing = Registry.CurrentUser.OpenSubKey(Key(approval), writable: true);
            existing?.DeleteValue(name);
        }
        else
        {
            using var key = Registry.CurrentUser.CreateSubKey(Key(approval));
            key.SetValue(name, value, Kind(approval));
        }
    }

    public void Dispose()
    {
        if (folder != null) Marshal.ReleaseComObject(folder);
        if (service != null) Marshal.ReleaseComObject(service);
    }
}
