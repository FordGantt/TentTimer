using Avalonia;
using Avalonia.Headless;
using TentTimer.Core;

namespace TentTimer.App.Tests;

/// <summary>A single Skia dispatcher, with separate data directories and no desktop lifetime.</summary>
public sealed class DesktopSession : IAsyncDisposable
{
    const string ReducedMotion = "TENTTIMER_REDUCED_MOTION";
    readonly string? original = Environment.GetEnvironmentVariable(ReducedMotion);
    readonly HeadlessUnitTestSession session;

    public DesktopSession()
    {
        Environment.SetEnvironmentVariable(ReducedMotion, "1");
        session = HeadlessUnitTestSession.StartNew(typeof(DesktopSession), AvaloniaTestIsolationLevel.PerAssembly);
    }

    public static AppBuilder BuildAvaloniaApp() => AppBuilder.Configure<App>().UseSkia().WithInterFont()
        .UseHeadless(new AvaloniaHeadlessPlatformOptions { UseHeadlessDrawing = false });

    public Task Run(Action<string> scenario) => session.Dispatch(() =>
    {
        var folder = Directory.CreateTempSubdirectory("TentTimer-window-");
        try
        {
            UiText.SetLanguage("en");
            scenario(folder.FullName);
        }
        finally
        {
            folder.Delete(recursive: true);
        }
    }, TestContext.Current.CancellationToken);

    public async ValueTask DisposeAsync()
    {
        // xUnit can finish the last test on the UI dispatcher. Never synchronously wait for that same thread.
        try { await session.DisposeAsync().ConfigureAwait(false); }
        finally { Environment.SetEnvironmentVariable(ReducedMotion, original); }
    }
}
