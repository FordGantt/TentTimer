using System.IO.Pipes;
using TentTimer.Core;

namespace TentTimer.App;

/// <summary>
/// One tray app per user. A second launch (Start menu, login item, installer) asks the running app to show its window
/// and exits, instead of adding a second tray icon and a second sleep catcher.
/// </summary>
public sealed class SingleInstance : IDisposable
{
    // Scope the UI instance to its data folder. Windows task and login-item names remain account-scoped.
    static readonly string Name = InstanceName(AppPaths.ProductName, AppPaths.DataDirectory);

    internal static string InstanceName(string product, string directory) => $"{product}-{Environment.UserName}-" +
        Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(directory)))[..12];

    // Keep the previous tray from arming the same schedules while the renamed app is alive.
    // The previous implementation checks only the existence of this mutex, not its ownership.
    public static IDisposable? ReserveLegacyName()
    {
        if (!OperatingSystem.IsWindows() || !AppPaths.UsesDefaultDirectory) return null;
        var legacy = new Mutex(false, InstanceName(AppPaths.LegacyProductName, AppPaths.LegacyDirectory), out var created);
        if (created) return legacy;
        legacy.Dispose();
        throw new InvalidOperationException("The previous version is still running.");
    }

    readonly Mutex mutex;
    readonly CancellationTokenSource stop = new();

    SingleInstance(Mutex mutex) => this.mutex = mutex;

    /// <summary>Raised on a background thread when another launch asks for the window.</summary>
    public event Action? ShowRequested;

    /// <summary>Returns null if the app is already running, after asking it to show its window.</summary>
    public static SingleInstance? TryClaim()
    {
        var mutex = new Mutex(initiallyOwned: true, Name, out var created);
        if (!created)
        {
            mutex.Dispose();
            NotifyRunningInstance();
            return null;
        }
        var instance = new SingleInstance(mutex);
        _ = Task.Run(instance.ListenAsync);
        return instance;
    }

    static void NotifyRunningInstance()
    {
        try
        {
            using var pipe = new NamedPipeClientStream(".", Name, PipeDirection.Out);
            pipe.Connect(TimeSpan.FromSeconds(2));
            pipe.WriteByte(1);
        }
        catch (Exception e) when (e is TimeoutException or IOException)
        {
            // The running app is starting up or shutting down; nothing more to do.
        }
    }

    async Task ListenAsync()
    {
        while (!stop.IsCancellationRequested)
        {
            try
            {
                await using var pipe = new NamedPipeServerStream(Name, PipeDirection.In, 1, PipeTransmissionMode.Byte, PipeOptions.Asynchronous);
                await pipe.WaitForConnectionAsync(stop.Token);
                if (pipe.ReadByte() == 1) ShowRequested?.Invoke();
            }
            catch (OperationCanceledException)
            {
                return;
            }
            catch (IOException)
            {
                // A client that disconnects early; keep listening.
            }
        }
    }

    public void Dispose()
    {
        stop.Cancel();
        mutex.ReleaseMutex();
        mutex.Dispose();
    }
}
