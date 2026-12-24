using System.Globalization;
using System.Net;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text.Json;
using TentTimer.App.Updates;
using TentTimer.Core;
using Velopack;
using Velopack.Locators;
using Velopack.Logging;

namespace TentTimer.App.Tests;

// Exercise Velopack's actual release selection against an isolated install and scripted HTTP responses.
public sealed class UpdateTests : IDisposable
{
    const string Version = "1.0.1";
    const string FileName = "TentTimer-1.0.1-win-x64-full.nupkg";
    static readonly byte[] Package = "package"u8.ToArray();
    readonly DirectoryInfo folder = Directory.CreateTempSubdirectory("TentTimer-update-");
    readonly Clock clock = new();
    readonly Transport transport = new();
    readonly Log log = new();
    readonly List<Alarm> alarms = [];
    readonly HttpClient client;
    readonly GitHubReleaseSource source;
    public UpdateTests()
    {
        client = new(transport);
        source = new(client);
    }

    public void Dispose()
    {
        client.Dispose();
        folder.Delete(recursive: true);
    }

    static object Asset(string version = Version, string name = FileName, string appId = "TentTimer",
        string? hash = null) => new
    {
        PackageId = appId, Version = version, Type = "Full", FileName = name, Size = Package.Length,
        SHA256 = hash ?? Convert.ToHexString(SHA256.HashData(Package))
    };

    static HttpResponseMessage Feed(params object[] assets) => new(HttpStatusCode.OK)
    {
        Content = new StringContent(JsonSerializer.Serialize(new { Assets = assets }))
    };

    Updater Create(string version = Version) => new(log, () => new UpdateManager(source, new UpdateOptions
    {
        ExplicitChannel = "win-x64"
    }, new TestVelopackLocator("TentTimer", version, folder.FullName)), folder.FullName, clock,
        (action, delay) =>
        {
            var alarm = new Alarm(action, delay);
            alarms.Add(alarm);
            return alarm;
        });

    UpdateCheckState Saved(string version = Version) =>
        Assert.IsType<UpdateCheckState>(UpdateCheckState.Load(folder.FullName, version, clock.GetUtcNow()));

    Alarm LastAlarm => Assert.Single(alarms, a => !a.Cancelled);

    [Fact]
    public async Task Stable_manifest_is_anonymous_and_package_is_pinned_to_its_release_tag()
    {
        transport.Reply(Feed(Asset(), Asset("2.0.0-beta", "TentTimer-2.0.0-beta-win-x64-full.nupkg"),
            Asset(appId: "Other"), Asset(name: "https://example.org/package"), Asset(hash: "bad")));
        transport.Reply(new(HttpStatusCode.OK) { Content = new ByteArrayContent(Package) });
        var feed = await source.GetReleaseFeed(NullVelopackLogger.Instance, "TentTimer", "win-x64", null, null);
        var asset = Assert.Single(feed.Assets);
        var package = Path.Combine(folder.FullName, "test.partial");
        var progress = new List<int>();
        await source.DownloadReleaseEntry(NullVelopackLogger.Instance, asset, package, progress.Add,
            TestContext.Current.CancellationToken);
        Assert.Equal(Package, File.ReadAllBytes(package));
        Assert.Equal(100, progress.Last());
        Assert.Equal([
            "https://github.com/FordGantt/TentTimer/releases/latest/download/releases.win-x64.json",
            "https://github.com/FordGantt/TentTimer/releases/download/v1.0.1/" + FileName
        ], transport.Urls);
        Assert.True(transport.Anonymous);
    }

    [Fact]
    public async Task Reject_wrong_channel_untrusted_path_and_truncated_download()
    {
        var logger = NullVelopackLogger.Instance;
        await Assert.ThrowsAsync<InvalidDataException>(() =>
            source.GetReleaseFeed(logger, "TentTimer", "win-arm64", null, null));
        Assert.Empty(transport.Urls);
        transport.Reply(Feed(Asset()));
        transport.Reply(new(HttpStatusCode.OK) { Content = new ByteArrayContent([1]) });
        var feed = await source.GetReleaseFeed(logger, "TentTimer", "win-x64", null, null);
        var asset = Assert.Single(feed.Assets);
        var output = Path.Combine(folder.FullName, "test.partial");
        Task Fetch() => source.DownloadReleaseEntry(logger, asset, output, _ => { }, TestContext.Current.CancellationToken);
        await Assert.ThrowsAsync<InvalidDataException>(Fetch);
        asset.FileName = "../payload.nupkg";
        await Assert.ThrowsAsync<InvalidDataException>(Fetch);
        Assert.Equal(2, transport.Urls.Count);
        Assert.False(File.Exists(output));
    }

    [Fact]
    public async Task Cached_success_survives_restarts_and_manual_checks_can_refresh_after_thirty_seconds()
    {
        transport.Reply(Feed(Asset()));
        transport.Reply(Feed(Asset()));
        var first = Create();
        await first.SetAutomaticAsync(false);
        Assert.Empty(transport.Urls);
        await first.SetAutomaticAsync(true);
        Assert.Equal(UpdateResult.Current, Saved().Result);
        Assert.Equal(TimeSpan.FromHours(6), LastAlarm.Delay);
        await first.SetAutomaticAsync(false);
        Assert.All(alarms, a => Assert.True(a.Cancelled));
        clock.Now += TimeSpan.FromSeconds(29);
        var next = Create();
        await next.SetAutomaticAsync(true);
        await next.CheckAsync();
        Assert.Single(transport.Urls);
        Assert.Equal(TimeSpan.FromHours(6) - TimeSpan.FromSeconds(29), LastAlarm.Delay);
        clock.Now += TimeSpan.FromSeconds(1);
        await next.CheckAsync();
        Assert.Equal(2, transport.Urls.Count);
        Assert.Equal(TimeSpan.FromHours(6), LastAlarm.Delay);
    }

    [Fact]
    public async Task Server_reset_outlasts_retry_after_and_applies_to_both_modes_across_restart()
    {
        var server = clock.Now.AddHours(-1);
        var limit = new HttpResponseMessage(HttpStatusCode.Forbidden);
        limit.Headers.Date = server;
        limit.Headers.RetryAfter = new RetryConditionHeaderValue(TimeSpan.FromSeconds(90));
        limit.Headers.Add("X-RateLimit-Remaining", "0");
        limit.Headers.Add("X-RateLimit-Reset", server.AddMinutes(47).ToUnixTimeSeconds().ToString(CultureInfo.InvariantCulture));
        transport.Reply(limit);
        transport.Reply(Feed(Asset()));
        var first = Create();
        await first.CheckAsync();
        Assert.Equal(UpdateResult.Limited, Saved().Result);
        Assert.Empty(alarms);
        clock.Now += TimeSpan.FromMinutes(46);
        var next = Create();
        await next.SetAutomaticAsync(true);
        await next.CheckAsync();
        Assert.Equal(TimeSpan.FromMinutes(1), LastAlarm.Delay);
        Assert.Single(transport.Urls);
        clock.Now += TimeSpan.FromMinutes(1);
        LastAlarm.Fire();
        Assert.Equal(2, transport.Urls.Count);
        Assert.Equal(0, Saved().Failures);
        Assert.Equal(TimeSpan.FromHours(6), LastAlarm.Delay);
    }

    [Theory]
    [InlineData(403, "API rate limit exceeded", UpdateResult.Limited, 60)]
    [InlineData(403, "You have exceeded a secondary rate limit.", UpdateResult.Limited, 60)]
    [InlineData(403, "Forbidden", UpdateResult.Denied, 21600)]
    [InlineData(429, "", UpdateResult.Limited, 60)]
    [InlineData(404, "", UpdateResult.Unavailable, 21600)]
    [InlineData(500, "", UpdateResult.NetworkError, 300)]
    [InlineData(503, "", UpdateResult.NetworkError, 300)]
    [InlineData(200, "{", UpdateResult.Invalid, 21600)]
    [InlineData(200, "{\"Assets\":[]}", UpdateResult.Invalid, 21600)]
    public async Task Classify_failure_and_do_not_log_server_payload(int code, string body, UpdateResult expected, int seconds)
    {
        transport.Reply(new((HttpStatusCode)code)
            { Content = new StringContent(code == 200 ? body : body + " private-response") });
        var updater = Create();
        await updater.SetAutomaticAsync(true);
        Assert.Equal(expected, Saved().Result);
        Assert.Equal(TimeSpan.FromSeconds(seconds), LastAlarm.Delay);
        Assert.False(updater.IsUpdateReady);
        Assert.False(updater.IsChecking);
        Assert.DoesNotContain(log.Messages, s => s.Contains("private-response"));
        Assert.Contains(log.Messages, s => s.Contains($"result={expected}"));
    }

    [Fact]
    public async Task Reason_phrase_alone_can_distinguish_the_observed_GitHub_403()
    {
        transport.Reply(new(HttpStatusCode.Forbidden) { ReasonPhrase = "rate limit exceeded" });
        var updater = Create();
        await updater.CheckAsync();
        await updater.CheckAsync();
        Assert.Equal(UpdateResult.Limited, Saved().Result);
        Assert.Single(transport.Urls);
        Assert.Empty(alarms);
    }

    [Fact]
    public async Task Oversized_manifest_is_rejected_before_parsing()
    {
        transport.Reply(new(HttpStatusCode.OK) { Content = new ByteArrayContent(new byte[1024 * 1024 + 1]) });
        var updater = Create();
        await updater.CheckAsync();
        Assert.Equal(UpdateResult.Invalid, Saved().Result);
        Assert.False(updater.IsUpdateReady);
        Assert.Single(transport.Urls);
    }

    [Theory]
    [InlineData(403, false, UpdateResult.Limited)]
    [InlineData(429, true, UpdateResult.Limited)]
    [InlineData(503, true, UpdateResult.Busy)]
    public async Task Retry_after_seconds_and_http_date_are_honored(int code, bool date, UpdateResult expected)
    {
        var response = new HttpResponseMessage((HttpStatusCode)code);
        response.Headers.Date = clock.Now;
        response.Headers.RetryAfter = date ? new(clock.Now.AddMinutes(17)) : new(TimeSpan.FromMinutes(17));
        transport.Reply(response);
        var updater = Create();
        await updater.SetAutomaticAsync(true);
        clock.Now += TimeSpan.FromMinutes(16);
        await updater.CheckAsync();
        Assert.Single(transport.Urls);
        Assert.Equal(expected, Saved().Result);
        Assert.Equal(TimeSpan.FromMinutes(1), LastAlarm.Delay);
    }

    [Fact]
    public async Task In_flight_automatic_check_is_not_duplicated_or_allowed_to_start_download_after_disable()
    {
        var response = new TaskCompletionSource<HttpResponseMessage>(TaskCreationOptions.RunContinuationsAsynchronously);
        transport.Queue.Enqueue(response.Task);
        var updater = Create("1.0.0");
        var check = updater.SetAutomaticAsync(true);
        Assert.True(updater.IsChecking);
        await updater.CheckAsync();
        await updater.SetAutomaticAsync(false);
        response.SetResult(Feed(Asset()));
        await check;
        Assert.Single(transport.Urls);
        Assert.Empty(alarms);
        Assert.False(updater.IsChecking);
        Assert.False(updater.IsUpdateReady);
        Assert.Contains(Version, updater.Status);
    }

    [Fact]
    public async Task Package_throttle_does_not_turn_into_a_new_manifest_check_or_ready_state()
    {
        transport.Reply(Feed(Asset()));
        transport.Reply(new(HttpStatusCode.TooManyRequests)
            { Headers = { RetryAfter = new(TimeSpan.FromMinutes(12)) } });
        var updater = Create("1.0.0");
        await updater.SetAutomaticAsync(true);
        await updater.CheckAsync();
        Assert.Equal(UpdateResult.Limited, Saved("1.0.0").Result);
        Assert.Equal(2, transport.Urls.Count);
        Assert.Equal(TimeSpan.FromMinutes(12), LastAlarm.Delay);
        Assert.Contains(log.Messages, s => s.Contains("stage=package") && s.Contains("http=429"));
        Assert.False(updater.IsUpdateReady);
    }

    [Fact]
    public async Task Same_size_package_with_wrong_digest_is_never_marked_ready()
    {
        transport.Reply(Feed(Asset()));
        transport.Reply(new(HttpStatusCode.OK) { Content = new ByteArrayContent(new byte[Package.Length]) });
        var updater = Create("1.0.0");
        await updater.CheckAsync();
        Assert.Equal(UpdateResult.Invalid, Saved("1.0.0").Result);
        Assert.False(updater.IsUpdateReady);
        Assert.Empty(folder.GetFiles("*.nupkg"));
        Assert.Empty(alarms);
    }

    [Fact]
    public async Task Turning_off_background_download_cancels_the_transfer_without_reporting_a_network_failure()
    {
        transport.Reply(Feed(Asset()));
        var pending = new TaskCompletionSource<HttpResponseMessage>(TaskCreationOptions.RunContinuationsAsynchronously);
        transport.Queue.Enqueue(pending.Task);
        var updater = Create("1.0.0");
        var check = updater.SetAutomaticAsync(true);
        await transport.Downloading.Task.WaitAsync(TimeSpan.FromSeconds(5), TestContext.Current.CancellationToken);
        await updater.SetAutomaticAsync(false);
        await check.WaitAsync(TimeSpan.FromSeconds(5), TestContext.Current.CancellationToken);
        Assert.False(updater.IsChecking);
        Assert.False(updater.IsUpdateReady);
        Assert.Empty(alarms);
        Assert.Contains(Version, updater.Status);
        Assert.Null(UpdateCheckState.Load(folder.FullName, "1.0.0", clock.Now));
    }

    [Fact]
    public async Task Transport_errors_do_not_leak_query_parameters_or_prevent_a_later_recovery()
    {
        transport.Queue.Enqueue(Task.FromException<HttpResponseMessage>(
            new HttpRequestException("Request expired at https://example.org/package?signature=private-response")));
        transport.Reply(Feed(Asset()));
        var updater = Create();
        await updater.SetAutomaticAsync(true);
        Assert.Equal(UpdateResult.NetworkError, Saved().Result);
        Assert.Equal(TimeSpan.FromMinutes(5), LastAlarm.Delay);
        Assert.DoesNotContain(log.Messages, line => line.Contains("private-response"));
        Assert.DoesNotContain("private-response", File.ReadAllText(Path.Combine(folder.FullName, "update-check.json")));
        clock.Now += TimeSpan.FromMinutes(5);
        await updater.CheckAsync();
        Assert.Equal(UpdateResult.Current, Saved().Result);
    }

    [Fact]
    public async Task Read_only_cache_failure_still_enforces_the_in_memory_limit()
    {
        Directory.CreateDirectory(Path.Combine(folder.FullName, "update-check.json"));
        transport.Reply(new(HttpStatusCode.TooManyRequests));
        var updater = Create();
        await updater.SetAutomaticAsync(true);
        await updater.CheckAsync();
        Assert.Single(transport.Urls);
        Assert.Equal(TimeSpan.FromMinutes(1), LastAlarm.Delay);
        Assert.Contains(log.Messages, line => line.Contains("cache not saved"));
    }

    sealed class Clock : TimeProvider
    {
        public DateTimeOffset Now { get; set; } = new(2026, 1, 1, 12, 0, 0, TimeSpan.Zero);
        public override DateTimeOffset GetUtcNow() => Now;
    }

    sealed class Alarm(Action action, TimeSpan delay) : IDisposable
    {
        public bool Cancelled { get; private set; }
        public TimeSpan Delay => delay;
        public void Dispose() => Cancelled = true;
        public void Fire() => action();
    }

    sealed class Log : ILog
    {
        public List<string> Messages { get; } = [];
        public void Write(string message) => Messages.Add(message);
    }

    sealed class Transport : HttpMessageHandler
    {
        public List<string> Urls { get; } = [];
        public TaskCompletionSource Downloading { get; } = new(TaskCreationOptions.RunContinuationsAsynchronously);
        public bool Anonymous { get; private set; } = true;
        public Queue<Task<HttpResponseMessage>> Queue { get; } = new();
        public void Reply(HttpResponseMessage response) => Queue.Enqueue(Task.FromResult(response));

        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            Urls.Add(request.RequestUri!.AbsoluteUri);
            Anonymous &= request.Method == HttpMethod.Get && request.Headers.Authorization is null &&
                !request.Headers.Contains("Cookie") && request.Headers.UserAgent.ToString().StartsWith("TentTimer/");
            if (request.RequestUri.AbsolutePath.EndsWith(".nupkg", StringComparison.Ordinal)) Downloading.TrySetResult();
            return Queue.Dequeue().WaitAsync(cancellationToken);
        }
    }
}
