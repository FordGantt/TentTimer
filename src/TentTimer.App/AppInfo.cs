using System.Reflection;

namespace TentTimer.App;

public static class AppInfo
{
    // The update source is part of the product, never a setting or a runtime argument.
    public const string ReleaseRepository = "https://github.com/FordGantt/TentTimer";
    public const string BugReportUrl = ReleaseRepository + "/issues/new?template=bug_report.yml";
    public static string AttributionPath => Path.Combine(AppContext.BaseDirectory, "NOTICE.txt");

    static readonly Assembly Product = typeof(AppInfo).Assembly;
    public static string Copyright { get; } = Product.GetCustomAttribute<AssemblyCopyrightAttribute>()!.Copyright;
    public static string Author { get; } = Product.GetCustomAttribute<AssemblyCompanyAttribute>()!.Company;
    public static string Version { get; } = Product.GetCustomAttribute<AssemblyInformationalVersionAttribute>()!
        .InformationalVersion.Split('+')[0];
}
