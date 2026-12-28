using Avalonia;
using Avalonia.Threading;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App;

/// <summary>Standalone UI in the scheduler's STA process. No tray, login registration or re-arming.</summary>
public sealed class ScheduledActivityPrompt(Func<AppServices> getServices) : IActivityPrompt
{
    public PostponeDecision Ask(Schedule schedule, DateTimeOffset scheduledFor, PowerReminder reminder)
    {
        var services = getServices();
        var log = services.Log;
        PostponeDecision answer;
        try
        {
            // --run is handled before the desktop lifetime or single-instance lock is created.
            if (Application.Current is null) Program.BuildAvaloniaApp().SetupWithoutStarting();
            Dispatcher.UIThread.VerifyAccess();
            var dialog = new ActivityDialog(schedule, reminder, dryRun: services.Settings.DryRun);
            var frame = new DispatcherFrame();
            dialog.Closed += (_, _) => frame.Continue = false;
            try
            {
                dialog.Show();
                Dispatcher.UIThread.PushFrame(frame);
                answer = dialog.Decision;
            }
            finally
            {
                if (dialog.IsVisible) dialog.Close();
            }
        }
        catch (Exception error)
        {
            log.Write($"Activity prompt failed id={schedule.Id:N} action={schedule.Action} error={error.GetType().Name}");
            answer = PostponeDecision.Defer(DecisionSource.PromptFailure);
        }

        services.RecheckAfterPrompt(schedule);
        log.Write($"Activity prompt id={schedule.Id:N} action={schedule.Action} due={scheduledFor:O} " +
            $"active={reminder.ActiveUse} seconds={reminder.Duration.TotalSeconds:0} choice={answer.Choice} source={answer.Source}");
        return answer;
    }
}
