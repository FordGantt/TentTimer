using System.Runtime.InteropServices;
using System.Windows.Forms;
using TentTimer.Core;
using static TentTimer.Platform.Windows.NativeMethods;

namespace TentTimer.Platform.Windows;

/// <summary>
/// Decides when a sleep should become hibernate. Pure so it can be tested without power events.
/// </summary>
internal sealed class SleepCatchGate(TimeSpan graceAfterAwake)
{
    DateTimeOffset lastAwake = DateTimeOffset.MinValue;
    bool converted;

    /// <summary>The screen came on or the user resumed the PC.</summary>
    public void OnAwake(DateTimeOffset now)
    {
        lastAwake = now;
        converted = false;
    }

    /// <summary>
    /// Called when the screen goes off or Windows announces suspend. The grace period skips the
    /// brief screen-off flicker seen right after a timer wake, which would otherwise re-hibernate the PC.
    /// </summary>
    public bool ShouldConvert(DateTimeOffset now, bool wakePending)
    {
        if (!wakePending || converted || now - lastAwake < graceAfterAwake) return false;
        converted = true;
        return true;
    }
}

/// <summary>
/// Optional S4 conversion on Modern Standby devices. The live policy is checked
/// at the notification, at worker startup and again after preflight. Explicit
/// native sleep requests and TentTimer's own sleep transitions are left alone.
/// </summary>
public sealed class SleepCatcher(
    Func<bool> wakePending, Func<bool> sleepAlreadyRequested, Action<Func<bool>> hibernate, TimeProvider time, ILog log) : IDisposable
{
    readonly SleepCatchGate gate = new(TimeSpan.FromSeconds(30));
    int generation;
    volatile bool disposed;
    Thread? thread;
    Listener? listener;

    public static bool ShouldMonitor(PowerCapabilities caps) =>
        SleepPolicy.SupportsModernStandby(caps) && caps.Hibernate;

    public static bool ShouldConvert(bool useModernStandby, bool dryRun, Func<bool> pending) =>
        !useModernStandby && !dryRun && pending();

    public void Start()
    {
        var ready = new ManualResetEventSlim();
        thread = new Thread(() =>
        {
            listener = new Listener(this);
            ready.Set();
            Application.Run();
            listener.DestroyHandle();
        })
        { IsBackground = true, Name = "TentTimer sleep catcher" };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        ready.Wait();
        log.Write("Sleep catcher listening");
    }

    public void Dispose()
    {
        disposed = true;
        if (listener is not null) PostMessage(listener.Handle, WM_CLOSE, 0, 0);
        thread?.Join(TimeSpan.FromSeconds(2));
    }

    void OnAwake(string reason)
    {
        Interlocked.Increment(ref generation);
        gate.OnAwake(time.GetUtcNow());
        try { log.Write($"Sleep catcher: awake ({reason})"); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    void OnSleeping(string reason)
    {
        // Treat an unreadable schedule store as a reason to leave the power state alone.
        try { HandleSleep(reason); }
        catch (Exception e) { ReportFailure(e); }
    }

    void ReportFailure(Exception error)
    {
        try { log.Write($"Sleep catcher failed: {error.Message}"); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
    }

    void HandleSleep(string reason)
    {
        if (sleepAlreadyRequested())
        {
            log.Write($"Sleep catcher: {reason}, TentTimer already started this sleep");
            return;
        }
        if (!gate.ShouldConvert(time.GetUtcNow(), wakePending())) return;
        var before = Volatile.Read(ref generation);
        log.Write($"Sleep catcher: {reason} while a wake is pending, switching to hibernate");
        // Calling SetSuspendState from the window thread would block power broadcasts.
        new Thread(() =>
        {
            try
            {
                // A scheduled process may have started between the display event and this worker.
                hibernate(() => !disposed && before == Volatile.Read(ref generation) &&
                    wakePending() && !sleepAlreadyRequested());
            }
            catch (Exception error) { ReportFailure(error); }
        }) { IsBackground = true }.Start();
    }

    sealed class Listener : NativeWindow
    {
        readonly SleepCatcher owner;

        public Listener(SleepCatcher owner)
        {
            this.owner = owner;
            CreateHandle(new CreateParams());
            var display = GUID_CONSOLE_DISPLAY_STATE;
            RegisterPowerSettingNotification(Handle, ref display, 0);
            // Suspend/resume broadcasts reach top-level windows without registering;
            // RegisterSuspendResumeNotification would deliver each one a second time.
        }

        protected override void WndProc(ref Message m)
        {
            if (m.Msg == WM_CLOSE)
            {
                Application.ExitThread();
                return;
            }
            if (m.Msg == WM_POWERBROADCAST)
            {
                switch ((int)m.WParam)
                {
                    case PBT_POWERSETTINGCHANGE:
                        var setting = Marshal.PtrToStructure<POWERBROADCAST_SETTING>(m.LParam);
                        if (setting.Data == 0) owner.OnSleeping("display off");
                        else if (setting.Data == 1) owner.OnAwake("display on");
                        break;
                    case PBT_APMSUSPEND:
                        owner.OnSleeping("suspend");
                        break;
                    case PBT_APMRESUMEAUTOMATIC:
                        owner.OnAwake("automatic resume");
                        break;
                    case PBT_APMRESUMESUSPEND:
                        owner.OnAwake("user resume");
                        break;
                }
                m.Result = 1;
            }
            base.WndProc(ref m);
        }
    }
}
