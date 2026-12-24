using System.Globalization;
using System.Net;
using System.Text;

namespace TentTimer.App.Updates;

/// <summary>Keep only the status and delay. Signed CDN URLs and error bodies must not enter the log.</summary>
internal sealed class GitHubBackoff(HttpStatusCode status, TimeSpan delay)
    : HttpRequestException("GitHub requested backoff.", null, status)
{
    public TimeSpan Delay { get; } = delay;

    public static async Task ThrowIfLimited(HttpResponseMessage response, CancellationToken token)
    {
        var status = response.StatusCode;
        var headers = response.Headers;
        var retry = headers.RetryAfter;
        if (status == HttpStatusCode.ServiceUnavailable && retry is null) return;
        if (status is not (HttpStatusCode.Forbidden or HttpStatusCode.TooManyRequests or
            HttpStatusCode.ServiceUnavailable)) return;

        string? Header(string name) => headers.TryGetValues(name, out var values) ? values.FirstOrDefault() : null;
        var exhausted = Header("X-RateLimit-Remaining") == "0";
        if (status == HttpStatusCode.Forbidden && !exhausted && retry is null &&
            !MentionsLimit(response.ReasonPhrase))
        {
            // GitHub can signal a secondary limit only in the message. A normal 403
            // (e.g. a policy denial) must not be retried as a rate limit.
            var buffer = new byte[4096];
            await using var body = await response.Content.ReadAsStreamAsync(token).ConfigureAwait(false);
            var length = await body.ReadAtLeastAsync(buffer, buffer.Length, false, token).ConfigureAwait(false);
            if (!MentionsLimit(Encoding.UTF8.GetString(buffer, 0, length))) return;
        }

        var now = headers.Date ?? DateTimeOffset.UtcNow;
        var wait = retry?.Delta ?? (retry?.Date - now) ?? TimeSpan.Zero;
        if (exhausted && long.TryParse(Header("X-RateLimit-Reset"), CultureInfo.InvariantCulture, out var unix) &&
            unix >= 0 && unix <= DateTimeOffset.MaxValue.ToUnixTimeSeconds())
        {
            var untilReset = DateTimeOffset.FromUnixTimeSeconds(unix) - now;
            if (untilReset > wait) wait = untilReset;
        }
        throw new GitHubBackoff(status, wait);
    }

    static bool MentionsLimit(string? message) =>
        message?.Contains("rate limit", StringComparison.OrdinalIgnoreCase) == true ||
        message?.Contains("too many requests", StringComparison.OrdinalIgnoreCase) == true;
}
