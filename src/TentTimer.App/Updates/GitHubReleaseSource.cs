using System.Net;
using System.Net.Http.Headers;
using TentTimer.Core;
using Velopack;
using Velopack.Logging;
using Velopack.Sources;

namespace TentTimer.App.Updates;

/// <summary>Read the public stable asset directly, without a token or a REST releases query.</summary>
internal sealed class GitHubReleaseSource(HttpClient client) : IUpdateSource
{
    const string Channel = "win-x64";
    const string Releases = AppInfo.ReleaseRepository + "/releases";
    internal const string FeedUrl = Releases + "/latest/download/releases." + Channel + ".json";
    static readonly HttpClient SharedClient = new(new SocketsHttpHandler
    {
        UseCookies = false,
        PooledConnectionLifetime = TimeSpan.FromMinutes(10)
    }) { Timeout = Timeout.InfiniteTimeSpan };

    public GitHubReleaseSource() : this(SharedClient) { }

    public async Task<VelopackAssetFeed> GetReleaseFeed(IVelopackLogger logger, string? appId, string channel,
        Guid? stagingId, VelopackAsset? latestLocalRelease)
    {
        if (appId is not (null or AppPaths.ProductName) || channel != Channel)
            throw new InvalidDataException("Unexpected update channel.");

        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
        using var response = await GetAsync(FeedUrl, timeout.Token).ConfigureAwait(false);
        await response.Content.LoadIntoBufferAsync(1024 * 1024, timeout.Token).ConfigureAwait(false);
        var json = await response.Content.ReadAsStringAsync(timeout.Token).ConfigureAwait(false);
        var feed = VelopackAssetFeed.FromJson(json);
        var stable = feed?.Assets?.Where(IsStablePackage).ToArray();
        if (stable is not { Length: > 0 }) throw new InvalidDataException("No valid stable update package.");
        return new VelopackAssetFeed { Assets = stable };
    }

    // This project publishes full packages. Never use an arbitrary URL or local path from a manifest.
    static bool IsStablePackage(VelopackAsset? asset) =>
        asset is { PackageId: AppPaths.ProductName, Type: VelopackAssetType.Full, Size: > 0,
            Version: { IsPrerelease: false, HasMetadata: false }, SHA256.Length: 64 } &&
        asset.SHA256.All(char.IsAsciiHexDigit) &&
        asset.FileName == $"{AppPaths.ProductName}-{asset.Version}-{Channel}-full.nupkg";

    public async Task DownloadReleaseEntry(IVelopackLogger logger, VelopackAsset releaseEntry, string localFile,
        Action<int> progress, CancellationToken cancelToken)
    {
        if (!IsStablePackage(releaseEntry)) throw new InvalidDataException("Unexpected update package.");
        // Pin the version. A new Latest release can appear between the two requests.
        var url = $"{Releases}/download/v{releaseEntry.Version}/{releaseEntry.FileName}";
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancelToken);
        timeout.CancelAfter(TimeSpan.FromMinutes(20));
        var token = timeout.Token;
        using var response = await GetAsync(url, token).ConfigureAwait(false);
        if (response.Content.Headers.ContentLength is { } length && length != releaseEntry.Size)
            throw new InvalidDataException("Update size mismatch.");

        // Velopack owns the partial file and verifies the package checksum before marking it ready.
        await using var input = await response.Content.ReadAsStreamAsync(token).ConfigureAwait(false);
        await using var output = new FileStream(localFile, FileMode.Create, FileAccess.Write, FileShare.None,
            65536, FileOptions.Asynchronous | FileOptions.SequentialScan);
        var buffer = new byte[65536];
        long written = 0;
        int last = -1, read;
        while ((read = await input.ReadAsync(buffer, token).ConfigureAwait(false)) > 0)
        {
            written += read;
            if (written > releaseEntry.Size) throw new InvalidDataException("Update exceeds expected size.");
            await output.WriteAsync(buffer.AsMemory(0, read), token).ConfigureAwait(false);
            int percent = (int)(written * 100 / releaseEntry.Size);
            if (percent != last) progress(last = percent);
        }
        if (written != releaseEntry.Size) throw new InvalidDataException("Incomplete update.");
    }

    async Task<HttpResponseMessage> GetAsync(string url, CancellationToken token)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get, url);
        request.Headers.UserAgent.Add(new ProductInfoHeaderValue(AppPaths.ProductName, AppInfo.Version));
        var response = await client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, token)
            .ConfigureAwait(false);
        if (response.StatusCode == HttpStatusCode.OK) return response;
        using (response)
        {
            await GitHubBackoff.ThrowIfLimited(response, token).ConfigureAwait(false);
            throw new HttpRequestException("GitHub release request failed.", null, response.StatusCode);
        }
    }
}
