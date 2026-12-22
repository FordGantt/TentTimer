using System.Text;
using TentTimer.Core;

namespace TentTimer.Core.Tests;

/// <summary>
/// Exhaustive words of lengths 1..4. Real scheduling, stamps, deduplication, reconciliation and history.
/// Windows, the user's sign-in and the effect of a successful power transition are explicitly modelled.
/// </summary>
public sealed class PowerSequenceTests
{
    enum Host { Ready, Locked, Asleep, Off, SignedOut }
    public enum Scenario { Available, Unattended, Approved }
    static readonly DateTimeOffset First = new(2026, 12, 22, 23, 20, 0, TimeSpan.Zero);
    static readonly PowerAction[] Alphabet = [PowerAction.Wake, PowerAction.Sleep, PowerAction.Restart, PowerAction.Shutdown];

    sealed class Scheduler(FixedTime clock) : IScheduleBackend, IScheduleInspector
    {
        public readonly Dictionary<Guid, ScheduleTrigger> Commands = [];
        public void Register(Schedule schedule, DateTimeOffset runAt)
        {
            var args = ScheduleTrigger.Arguments(schedule, runAt, !schedule.Recurrence.IsOnce);
            Assert.True(ScheduleTrigger.TryParse(args.Split(' '), out var command));
            Commands[schedule.Id] = command;
        }
        public void Unregister(Guid id) => Commands.Remove(id);
        public ScheduleRegistration Inspect(Schedule schedule) =>
            Commands.TryGetValue(schedule.Id, out var command)
                ? new(RegistrationState.Ready, command, ScheduleCalculator.NextOccurrence(schedule, clock.Now, clock.LocalTimeZone))
                : new(RegistrationState.Missing);
    }

    sealed class Device : IPowerController, IWakeVerifier
    {
        public Host State;
        public readonly List<PowerAction> Calls = [];
        public int Retries;
        public void Shutdown() => Power(PowerAction.Shutdown, null);
        public void Shutdown(Func<bool> allowLockedRetry) => Power(PowerAction.Shutdown, allowLockedRetry);
        public void Restart() => Power(PowerAction.Restart, null);
        public void Restart(Func<bool> allowLockedRetry) => Power(PowerAction.Restart, allowLockedRetry);
        void Power(PowerAction action, Func<bool>? authorized)
        {
            Calls.Add(action);
            if (State == Host.Locked)
            {
                if (authorized?.Invoke() != true) throw new InvalidOperationException("1271");
                Retries++;
            }
            State = action == PowerAction.Restart ? Host.SignedOut : Host.Off;
        }
        public void Sleep() { Calls.Add(PowerAction.Sleep); State = Host.Asleep; }
        public void Hibernate() => throw new NotSupportedException();
        public void TurnDisplayOn()
        {
            Calls.Add(PowerAction.Wake);
            if (State == Host.Asleep) State = Host.Locked;
        }
        Guid? lastResume;
        public WakeCheck Check(Guid id)
        {
            if (State != Host.Asleep) return WakeCheck.AlreadyAwake;
            lastResume = id;
            return WakeCheck.WokeOnSchedule;
        }

        public Func<WakeSlot, WakeCheck> CaptureLastResume()
        {
            var id = lastResume;
            return slot => slot.Id == id ? WakeCheck.WokeOnSchedule : WakeCheck.AlreadyAwake;
        }
    }

    [Theory]
    [InlineData(0)]
    [InlineData(1)]
    [InlineData(2)]
    public void Distinct_plans_keep_their_own_registration_at_tight_intervals(int minutes)
    {
        foreach (var first in Alphabet)
        foreach (var second in Alphabet)
        {
            var clock = new FixedTime(First.AddMinutes(-5), TimeZoneInfo.Utc);
            var os = new Scheduler(clock);
            var log = new ListLog();
            var device = new RecordingPower();
            var service = new ScheduleService(new MemoryStore(), new MemoryHistory(), os, clock, log);
            var runner = new ScheduledRunner(service, device, new FixedWakeVerifier(WakeCheck.WokeOnSchedule),
                () => true, log, new FakeIdleTime(), new ScriptedPrompt(), true, TimeSpan.FromMinutes(2));
            var a = new Schedule { Name = "A", Action = first, Time = new(23, 20) };
            var b = new Schedule { Name = "B", Action = second, Time = new(23, 20 + minutes) };
            Assert.Empty(service.Save(a));
            Assert.Equal(minutes > 0 && first == PowerAction.Wake &&
                second is PowerAction.Shutdown or PowerAction.Restart, service.FollowsWake(b));
            Assert.Empty(service.Save(b));
            Assert.Equal(2, os.Commands.Count);
            clock.Now = First;
            Assert.True(runner.Run(os.Commands[a.Id]));
            clock.Now = First.AddMinutes(minutes);
            Assert.True(runner.Run(os.Commands[b.Id]));
            Assert.True(runner.Run(os.Commands[a.Id]));
            Assert.True(runner.Run(os.Commands[b.Id]));
            Assert.Equal(2, device.Calls.Count);
            Assert.Equal(2, service.History().Count);
            Assert.All(service.History(), r => Assert.Equal(RunOutcome.DryRun, r.Outcome));
            Assert.Single(service.History(), r => r.ScheduleId == a.Id && r.ScheduledFor == First);
            Assert.Single(service.History(), r => r.ScheduleId == b.Id && r.ScheduledFor == First.AddMinutes(minutes));
        }
    }

    static IEnumerable<PowerAction[]> Words()
    {
        for (int count = 1, size = 4; count <= 4; count++, size *= 4)
            for (var code = 0; code < size; code++)
                yield return Enumerable.Range(0, count).Select(i => Alphabet[(code >> (i * 2)) & 3]).ToArray();
    }

    [Theory]
    [InlineData(Scenario.Available, false)]
    [InlineData(Scenario.Available, true)]
    [InlineData(Scenario.Unattended, false)]
    [InlineData(Scenario.Unattended, true)]
    [InlineData(Scenario.Approved, false)]
    [InlineData(Scenario.Approved, true)]
    public void Every_order_including_repeats_and_midnight(Scenario scenario, bool daily)
    {
        var words = Words().ToArray();
        Assert.Equal(340, words.Length);
        Assert.Equal(16, words.Count(w => w.Length == 2));
        Assert.Equal(24, words.Count(w => w.Distinct().Count() == 4));
        var rows = new List<string> { "Length,Sequence,Scenario,Daily,Expected,Observed,Requests,LockedRetries,Missed,Status" };
        var failures = new List<string>();
        foreach (var word in words)
        {
            var label = string.Join(">", word);
            var result = Exercise(word, scenario, daily);
            if (!result.Match) failures.Add($"{label} {result.Expected} vs {result.Actual}");
            rows.Add($"{word.Length},{label},{scenario},{daily},{result.Expected},{result.Actual}," +
                $"{result.Requests},{result.Retries},{result.Missed},{(result.Match ? "OK" : "MISMATCH")}");
        }
        if (Environment.GetEnvironmentVariable("TENTTIMER_TEST_ARTIFACTS") is { Length: > 0 } path)
        {
            Directory.CreateDirectory(path);
            File.WriteAllLines(Path.Combine(path, $"sequences-{scenario}-{(daily ? "daily" : "once")}.csv"),
                rows, Encoding.UTF8);
        }
        Assert.True(failures.Count == 0, $"{failures.Count} mismatches. " + string.Join(" | ", failures.Take(14)));
    }

    static (bool Match, string Expected, string Actual, int Requests, int Retries, int Missed)
        Exercise(PowerAction[] order, Scenario scenario, bool daily)
    {
        var clock = new FixedTime(First.AddMinutes(-10), TimeZoneInfo.Utc);
        var backend = new Scheduler(clock);
        var log = new ListLog();
        var device = new Device { State = order[0] == PowerAction.Wake ? Host.Asleep : Host.Ready };
        var expectedState = device.State;
        var service = new ScheduleService(new MemoryStore(), new MemoryHistory(), backend, clock, log);
        var prompt = new ScriptedPrompt();
        var runner = new ScheduledRunner(service, device, device, () => false, log, new FakeIdleTime(),
            prompt, true, TimeSpan.FromMinutes(2), reminderSeconds: 60, realPowerStillEnabled: () => true);
        var expected = new List<RunOutcome>();
        var due = order.Select((_, i) => First.AddMinutes(40 * i)).ToArray();
        var plans = new List<Schedule>();
        for (int i = 0; i < order.Length; i++)
        {
            var plan = new Schedule
            {
                Action = order[i], Name = order[i].ToString(), Time = TimeOnly.FromDateTime(due[i].DateTime),
                Recurrence = daily ? Recurrence.Daily : Recurrence.Once(DateOnly.FromDateTime(due[i].DateTime))
            };
            bool afterWake = i > 0 && order[i - 1] == PowerAction.Wake &&
                order[i] is PowerAction.Shutdown or PowerAction.Restart;
            Assert.Equal(afterWake, service.FollowsWake(plan));
            if (afterWake && scenario == Scenario.Approved) plan = plan with { LockedRetryFor = plan.Action };
            Assert.Empty(service.Save(plan));
            plans.Add(plan);
        }

        int retries = 0, skipped = 0, warnings = 0;
        var calls = new List<PowerAction>();
        for (int i = 0; i < order.Length; i++)
        {
            var action = order[i];
            clock.Now = due[i];
            if (scenario == Scenario.Available)
                device.State = expectedState = action == PowerAction.Wake ? Host.Asleep : Host.Ready;
            if (expectedState is Host.Off or Host.SignedOut || expectedState == Host.Asleep && action != PowerAction.Wake)
            {
                // No process can run here. Only a wake task has WakeToRun, and none can boot S5 or log in.
                expected.Add(RunOutcome.SkippedLate);
                skipped++;
                continue;
            }

            var power = action is PowerAction.Shutdown or PowerAction.Restart;
            if (power) warnings++;
            bool locked = power && expectedState == Host.Locked;
            bool approved = locked && scenario == Scenario.Approved && i > 0 && order[i - 1] == PowerAction.Wake;
            if (approved) retries++;
            calls.Add(action);
            expected.Add(locked && !approved ? RunOutcome.Failed : RunOutcome.Done);
            if (expected[^1] == RunOutcome.Done)
                expectedState = action switch
                {
                    PowerAction.Restart => Host.SignedOut,
                    PowerAction.Shutdown => Host.Off,
                    PowerAction.Sleep => Host.Asleep,
                    _ => expectedState == Host.Asleep ? Host.Locked : expectedState,
                };

            var trigger = backend.Commands[plans[i].Id];
            try { Assert.True(runner.Run(trigger)); }
            catch (InvalidOperationException e) when (e.Message == "1271") { }
            // A second delivery for the same slot, including the tray fallback, cannot duplicate the effect.
            runner.Run(trigger);
            if (action == PowerAction.Wake)
            {
                // An earlier missed action may be discovered *after* the successful resume.
                clock.Now = clock.Now.AddSeconds(2);
                Assert.Equal(0, service.Reconcile("resume").Failed);
            }
        }

        // Model a manual return after the sequence to check recovery without replaying stale power requests.
        clock.Now = due[^1].AddMinutes(8);
        Assert.Equal(0, service.Reconcile("login").Failed);
        Assert.Equal(0, service.Reconcile("second-check").Missed);
        var runs = service.History();
        Assert.Equal(order.Length, runs.Count);
        var actual = new List<RunOutcome>();
        for (int i = 0; i < plans.Count; i++)
        {
            var record = Assert.Single(runs, r => r.ScheduleId == plans[i].Id);
            Assert.Equal(due[i], record.ScheduledFor);
            Assert.Equal(order[i], record.Action);
            actual.Add(record.Outcome);
            Assert.Equal(daily, service.Find(plans[i].Id)!.Enabled);
            if (daily) Assert.True(backend.Inspect(plans[i]).Covers(plans[i], due[i].AddDays(1)));
        }
        var match = calls.SequenceEqual(device.Calls) && warnings == prompt.Asked.Count &&
            expected.SequenceEqual(actual) && retries == device.Retries && expectedState == device.State;
        var result = (match, string.Join(">", expected), string.Join(">", actual), device.Calls.Count, device.Retries, skipped);
        if (daily)
        {
            // The next calendar day is available even when yesterday failed, was missed, or crossed midnight.
            // Deliver the same registered commands twice, as a late tray retry could do.
            device.Calls.Clear();
            for (int i = 0; i < plans.Count; i++)
            {
                clock.Now = due[i].AddDays(1);
                device.State = order[i] == PowerAction.Wake ? Host.Asleep : Host.Ready;
                var trigger = backend.Commands[plans[i].Id];
                Assert.True(runner.Run(trigger));
                Assert.True(runner.Run(trigger));
                var record = Assert.Single(service.History(), r =>
                    r.ScheduleId == plans[i].Id && r.ScheduledFor == clock.Now);
                Assert.Equal(RunOutcome.Done, record.Outcome);
                Assert.True(backend.Inspect(plans[i]).Covers(plans[i], clock.Now.AddDays(1)));
            }
            Assert.Equal(order, device.Calls);
            Assert.Equal(order.Length * 2, service.History().Count);
        }
        return result;
    }
}
