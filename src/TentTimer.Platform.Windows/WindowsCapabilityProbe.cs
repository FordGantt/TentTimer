using System.Runtime.InteropServices;
using TentTimer.Core;
using static TentTimer.Platform.Windows.NativeMethods;

namespace TentTimer.Platform.Windows;

public sealed class WindowsCapabilityProbe : ICapabilityProbe
{
    // Byte offsets in SYSTEM_POWER_CAPABILITIES (all BOOLEAN fields up to AoAc).
    const int SystemS3 = 5, SystemS4 = 6, HiberFilePresent = 8, AoAc = 20;

    public PowerCapabilities Probe()
    {
        var caps = new byte[128];
        var sleepKnown = GetPwrCapabilities(caps);
        var supplyKnown = GetSystemPowerStatus(out var status) && status.ACLineStatus is 0 or 1;
        var (ac, battery) = ReadWakeTimerSettings();

        return new PowerCapabilities(
            ModernStandby: caps[AoAc] != 0,
            S3Sleep: caps[SystemS3] != 0,
            Hibernate: caps[SystemS4] != 0 && caps[HiberFilePresent] != 0,
            WakeTimersOnAc: ac == TimerSetting.Enabled,
            WakeTimersOnBattery: battery == TimerSetting.Enabled,
            OnAcPower: status.ACLineStatus == 1)
        {
            SleepSupportKnown = sleepKnown,
            RtcFromHibernate = DecodeRtcWake(sleepKnown, caps),
            SupplyKnown = supplyKnown,
            ImportantTimersOnly = supplyKnown && (status.ACLineStatus == 1 ? ac : battery) == TimerSetting.ImportantOnly,
            WakeTimersKnown = ac.HasValue && battery.HasValue,
        };
    }

    // SYSTEM_POWER_CAPABILITIES.RtcWake is a SYSTEM_POWER_STATE, not the ACPI state number.
    // An ACPI wake alarm can supply another route even on a platform without a legacy RTC.
    internal static bool? DecodeRtcWake(bool known, byte[] caps)
    {
        if (!known || caps.Length < 68) return null;
        return BitConverter.ToInt32(caps, 64) switch
        {
            5 or 6 => true,
            >= 1 and <= 4 when caps[19] == 0 => false,
            _ => null
        };
    }

    internal enum TimerSetting : uint { Disabled = 0, Enabled = 1, ImportantOnly = 2 }

    internal static TimerSetting? DecodeTimerSetting(uint result, uint value) =>
        result == 0 && value <= (uint)TimerSetting.ImportantOnly ? (TimerSetting)value : null;

    static (TimerSetting? Ac, TimerSetting? Battery) ReadWakeTimerSettings()
    {
        if (PowerGetActiveScheme(IntPtr.Zero, out var schemePtr) != 0 || schemePtr == IntPtr.Zero) return default;
        try
        {
            var scheme = Marshal.PtrToStructure<Guid>(schemePtr);
            var subGroup = GUID_SLEEP_SUBGROUP;
            var setting = GUID_ALLOW_RTC_WAKE;
            var ac = PowerReadACValueIndex(IntPtr.Zero, ref scheme, ref subGroup, ref setting, out var acValue);
            var dc = PowerReadDCValueIndex(IntPtr.Zero, ref scheme, ref subGroup, ref setting, out var dcValue);
            return (DecodeTimerSetting(ac, acValue), DecodeTimerSetting(dc, dcValue));
        }
        finally
        {
            LocalFree(schemePtr);
        }
    }
}
