using System.Globalization;
using System.Text.RegularExpressions;
using TentTimer.Core;

namespace TentTimer.Core.Tests;

public class LanguageResourceTests
{
    [Theory]
    [InlineData("", "zh-CN", "zh-Hans")]
    [InlineData(null, "zh-Hant-HK", "zh-Hant")]
    [InlineData("", "zh-HK", "zh-Hant")]
    [InlineData("", "zh_TW", "zh-Hant")]
    [InlineData("", "zh-Hans-HK", "zh-Hans")]
    [InlineData("", "pt-PT", "pt-BR")]
    [InlineData("de", "en-US", "de")]
    [InlineData("", "ar-SA", "ar")]
    [InlineData("invalid", "ja-JP", "ja")]
    [InlineData("", "unknown", "en")]
    public void Preference_overrides_system_and_unsupported_systems_use_English(string? preference, string system, string expected)
        => Assert.Equal(expected, UiText.Resolve(preference, system).Code);

    [Fact]
    public void Every_embedded_language_has_the_same_keys_and_format_arguments_as_English()
    {
        var languages = UiText.Languages.Where(l => !l.IsSystem).ToList();
        Assert.Equal(14, languages.Count);
        Assert.Distinct(languages.Select(l => l.Code));
        Assert.Distinct(languages.Select(l => l.NativeName));
        var english = UiText.Load(UiText.Preference("en"));
        var instant = new DateTime(2026, 12, 31, 23, 45, 0);
        static IEnumerable<string> Arguments(string value) =>
            Regex.Matches(value, @"\{\d+\}").Select(m => m.Value).Order();

        foreach (var lang in languages)
        {
            var data = UiText.Load(lang);
            Assert.Equal(english.Keys.Order(), data.Keys.Order());
            var culture = CultureInfo.GetCultureInfo(lang.CultureName);
            foreach (var (key, value) in data)
            {
                Assert.False(string.IsNullOrWhiteSpace(value), $"{lang.Code} / {key}");
                Assert.Equal(Arguments(english[key]), Arguments(value));
                _ = string.Format(culture, value, "A", "B", "C", "D");
            }
            foreach (var key in new[] { "DatePattern", "RowDatePattern" })
                Assert.Contains("31", instant.ToString(data[key], culture));
            foreach (var retired in new[] { "Countdown", "ParentOff", "Parental", "WindowLocked", "ProtectionOn", "Password" })
                Assert.DoesNotContain(retired, data.Keys);
            foreach (var value in data.Values)
                Assert.DoesNotMatch(@"(?i)mac\s*os|\bmac\b|⌘|shutdown\s+/a", value);
            Assert.Contains("{0}", data["ProceedIn"]);
            Assert.Contains("0", data["WarningHelp"]);
        }
    }
}
