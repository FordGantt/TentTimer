using System.Security.Cryptography;
using System.Text.Json;
using TentTimer.Core;

namespace TentTimer.Platform.Mac;

internal interface ILaunchAgent
{
    bool OwnsJob(Guid id, DateTimeOffset due);
    void Register(Schedule schedule, DateTimeOffset due, string token);
    void Unregister(Guid id);
}

internal interface IGrantStore
{
    ScheduleGrant? Read(Guid id);
    void Write(Guid id, ScheduleGrant? grant);
}

// The plist nonce selects exactly one approved occurrence. The authority is this
// Keychain record. Neither the job, the plan stamp nor a profile file can mint it.
internal sealed record ScheduleGrant(string Binding, long Due, string? Token, bool Paused, string? Spent = null);

public sealed class AuthorizedMacScheduler : IAuthorizedScheduleBackend
{
    readonly ILaunchAgent jobs;
    readonly IGrantStore grants;
    readonly TimeProvider time;
    readonly Func<string> profile;
    readonly Func<AppSettings> settings;
    readonly Func<AppSettings?> readSettings;

    public AuthorizedMacScheduler(string executable, string directory, ILog log, Func<AppSettings> settings)
        : this(new MacScheduleBackend(executable, directory, log), new KeychainGrants(), TimeProvider.System,
            () => MacProfile.Canonical(directory), settings,
            () => AppSettings.ReadExisting(Path.Combine(directory, "settings.json"))) { }

    internal AuthorizedMacScheduler(ILaunchAgent jobs, IGrantStore grants, TimeProvider time,
        Func<string> profile, Func<AppSettings> settings, Func<AppSettings?> readSettings)
    {
        this.jobs = jobs;
        this.grants = grants;
        this.time = time;
        this.profile = profile;
        this.settings = settings;
        this.readSettings = readSettings;
    }

    static InvalidOperationException Review() => new(UiText.Get("ScheduleReview"));

    sealed record ExecutionPolicy(bool DryRun, bool PauseForActiveUse, int IdleThresholdSeconds, int ReminderSeconds);
    static ExecutionPolicy Policy(AppSettings s) =>
        new(s.DryRun, s.PauseForActiveUse, s.IdleThresholdSeconds, s.ReminderSeconds);

    public static bool PolicyChanged(AppSettings previous, AppSettings current) => Policy(previous) != Policy(current);

    string Binding(Schedule schedule)
    {
        var policy = Policy(settings());
        if (readSettings() is not { } disk || policy != Policy(disk)) throw Review();
        var data = JsonSerializer.SerializeToUtf8Bytes(new
        {
            Version = 1, Profile = profile(), Zone = time.LocalTimeZone.Id,
            Schedule = schedule with { Enabled = true }, Policy = policy
        });
        return Convert.ToHexString(SHA256.HashData(data));
    }

    static string Nonce() => RandomNumberGenerator.GetHexString(64);

    // Called only by the interactive editor or enable/disable switch, with the per-plan lease held.
    public void Save(Schedule schedule, Schedule? previousPlan, DateTimeOffset? next, bool approvedEdit, Action persist)
    {
        var id = schedule.Id;
        var previous = grants.Read(id);
        var binding = Binding(schedule);
        ScheduleGrant? updated;
        if (!schedule.Enabled)
        {
            // A pause can always revoke, but cannot approve an imported or altered schedule.
            updated = approvedEdit ? new(binding, 0, null, true)
                : previous?.Binding == binding ? previous with { Paused = true, Token = null, Spent = null } : null;
        }
        else
        {
            if (!approvedEdit)
            {
                if (previous is not { Paused: true } || previous.Binding != binding) throw Review();
                if (previous.Due > time.GetUtcNow().ToUnixTimeSeconds())
                    next = DateTimeOffset.FromUnixTimeSeconds(previous.Due);
            }
            if (next is null) throw Review();
            updated = new(binding, next.Value.ToUnixTimeSeconds(), Nonce(), false);
        }

        grants.Write(id, updated);
        var registered = false;
        try
        {
            if (updated?.Token is { } token) jobs.Register(schedule, DateTimeOffset.FromUnixTimeSeconds(updated.Due), token);
            else jobs.Unregister(id);
            registered = true;
            persist();
        }
        catch (Exception failure)
        {
            try
            {
                // Restore the protected record first. Never leave the failed edit authorized.
                grants.Write(id, previous);
                if (registered)
                {
                    if (previousPlan is { Enabled: true } && previous is { Paused: false, Token: not null } &&
                        previous.Binding == Binding(previousPlan))
                        Restore(previousPlan);
                    else jobs.Unregister(id);
                }
            }
            catch (Exception rollback) { throw new AggregateException(failure, rollback); }
            throw;
        }
    }

    public void Unregister(Guid id)
    {
        grants.Write(id, null);
        jobs.Unregister(id);
    }

    public void Restore(Schedule schedule)
    {
        if (!schedule.Enabled) return;
        var grant = Active(schedule);
        var due = DateTimeOffset.FromUnixTimeSeconds(grant.Due);
        var now = time.GetUtcNow();
        if (grant.Token is { } token && due >= now - ScheduledRunner.LateLimit)
        {
            if (due > now) jobs.Register(schedule, due, token);
            return;
        }
        // Crash recovery can roll an approved recurrence forward, never replay a spent job
        // or promote a postponement found only in the user-writable checkpoints.
        if (schedule.Recurrence.IsOnce) return;
        var next = ScheduleCalculator.NextOccurrence(schedule, due > now ? due : now, time.LocalTimeZone);
        if (next is null) throw Review();
        ArmSuccessor(schedule, grant, next.Value);
    }

    ScheduleGrant Active(Schedule schedule)
    {
        var grant = grants.Read(schedule.Id);
        if (!schedule.Enabled || grant is not { Paused: false } || grant.Binding != Binding(schedule)) throw Review();
        return grant;
    }

    public bool Verify(Schedule schedule, ScheduleTrigger trigger, bool consume)
    {
        if (trigger.Weekly || trigger.Due is not { } due || trigger.Authorization is not { Length: 64 } nonce ||
            !trigger.Matches(schedule) || due > time.GetUtcNow() + ScheduledRunner.EarlyLimit) return false;
        var grant = grants.Read(schedule.Id);
        if (grant is not { Paused: false } || grant.Token != nonce || grant.Due != due.ToUnixTimeSeconds() ||
            grant.Binding != Binding(schedule) || !jobs.OwnsJob(schedule.Id, due)) return false;
        if (consume) grants.Write(schedule.Id, grant with { Token = null, Spent = nonce });
        return true;
    }

    public bool CanPerform(Schedule schedule, ScheduleTrigger trigger) =>
        trigger.Authorization is not null && trigger.Matches(schedule) &&
        Active(schedule).Spent == trigger.Authorization;

    // These calls only follow a successful consume under the same edit lease.
    public void Register(Schedule schedule, DateTimeOffset runAt)
    {
        var grant = Spent(schedule);
        if (schedule.Recurrence.IsOnce || ScheduleCalculator.NextOccurrence(schedule, runAt.AddSeconds(-1),
            time.LocalTimeZone) != runAt) throw Review();
        ArmSuccessor(schedule, grant, runAt);
    }

    public void RegisterRetry(Schedule schedule, DateTimeOffset retry, DateTimeOffset? following)
    {
        var grant = Spent(schedule);
        var delay = retry - time.GetUtcNow();
        if (delay <= TimeSpan.Zero || delay > TimeSpan.FromMinutes(61)) throw Review();
        ArmSuccessor(schedule, grant, retry);
    }

    ScheduleGrant Spent(Schedule schedule) =>
        Active(schedule) is { Token: null, Spent: not null } grant ? grant : throw Review();

    void ArmSuccessor(Schedule schedule, ScheduleGrant grant, DateTimeOffset next)
    {
        if (next.ToUnixTimeSeconds() <= grant.Due) throw Review();
        var token = Nonce();
        grants.Write(schedule.Id, grant with { Due = next.ToUnixTimeSeconds(), Token = token });
        jobs.Register(schedule, next, token);
    }
}
