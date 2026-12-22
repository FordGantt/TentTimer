using TentTimer.Core;

namespace TentTimer.Core.Tests;

public sealed class WakeWarningTests
{
    static readonly PowerCapabilities Modern = new(true, false, true, true, false, true);

    [Theory]
    [InlineData(true, false)]
    [InlineData(true, true)]
    [InlineData(false, false)]
    [InlineData(false, true)]
    public void Important_only_is_a_real_warning_even_when_the_other_supply_allows_wake(bool ac, bool otherAllowed)
    {
        var restricted = Modern with
        {
            WakeTimersOnAc = !ac && otherAllowed,
            WakeTimersOnBattery = ac && otherAllowed,
            OnAcPower = ac,
            ImportantTimersOnly = true
        };
        var result = WakeAdvisor.Assess(restricted);
        Assert.False(result.CanWake);
        Assert.Contains(UiText.Get("WakeImportantOnly"), result.Warnings);
        Assert.DoesNotContain(UiText.Get("WakeDisabled"), result.Notes);
        var unknown = WakeAdvisor.Assess(restricted with { WakeTimersKnown = false });
        Assert.DoesNotContain(UiText.Get("WakeImportantOnly"), unknown.Notes);
        Assert.Contains(UiText.Get("WakeCheckUnavailable"), unknown.Warnings);
    }

    [Fact]
    public void Routine_explanations_and_current_restrictions_have_different_lifetimes()
    {
        var supported = WakeAdvisor.Assess(Modern);
        Assert.True(supported.CanWake);
        Assert.Empty(supported.Warnings);
        Assert.Equal([UiText.Get("UseHibernate"), UiText.Get("NeedPower")], supported.Guidance);

        var unplugged = WakeAdvisor.Assess(Modern with { OnAcPower = false });
        Assert.False(unplugged.CanWake);
        Assert.Equal([UiText.Get("NeedPower"), UiText.Get("OnBattery")], unplugged.Warnings);
        Assert.Equal(UiText.Get("UseHibernate"), Assert.Single(unplugged.Guidance));

        var batteryOnly = Modern with { WakeTimersOnAc = false, WakeTimersOnBattery = true };
        Assert.Contains(UiText.Get("BatteryOnly"), WakeAdvisor.Assess(batteryOnly).Warnings);
        Assert.Empty(WakeAdvisor.Assess(batteryOnly with { OnAcPower = false }).Warnings);
    }

    [Fact]
    public void Unknown_hardware_or_policy_is_never_reported_as_authorized_or_disabled()
    {
        var missing = Modern with { WakeTimersKnown = false, SupplyKnown = false, SleepSupportKnown = false };
        Assert.False(missing.TimersEnabled);
        var assessment = WakeAdvisor.Assess(missing);
        Assert.False(assessment.CanWake);
        Assert.Equal(UiText.Get("WakeCheckUnavailable"), Assert.Single(assessment.Warnings));
        Assert.Empty(assessment.Guidance);
        var unknownSupply = WakeAdvisor.Assess(Modern with { SupplyKnown = false, WakeTimersOnAc = false });
        Assert.Equal(UiText.Get("WakeCheckUnavailable"), Assert.Single(unknownSupply.Warnings));
        var unsupported = WakeAdvisor.Assess(Modern with { Hibernate = false, WakeTimersOnAc = false });
        Assert.Contains(UiText.Get("NoHibernate"), unsupported.Warnings);
        Assert.Contains(UiText.Get("WakeDisabled"), unsupported.Warnings);
    }
}
