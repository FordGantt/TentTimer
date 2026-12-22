namespace TentTimer.Core;

/// <summary>Only Ready permits desktop interaction. Ambiguous results fail closed.</summary>
public enum DesktopState { Unavailable, LoggedOut, Locked, Ready }

public enum SessionRequirement { Background, Interactive, PermissionMissing }

/// <summary>Shared by the preset editor, the scheduler and the last native dispatch check.</summary>
public static class WakeAccess
{
    public static SessionRequirement Classify(AutomationStep step, AutomationOptions options)
    {
        if (!options.WakeEnabled || step.OpensTarget && !options.AllowLaunch ||
            step.Kind == StepKind.Pointer && !options.AutoReplay)
            return SessionRequirement.PermissionMissing;

        return step.Kind == StepKind.Delay || options.WakeAuthentication && !step.RequiresDesktop
            ? SessionRequirement.Background : SessionRequirement.Interactive;
    }

    public static bool CanExecute(AutomationStep step, DesktopState state, bool wakeAuthentication) =>
        state == DesktopState.Ready || state == DesktopState.Locked &&
        (step.Kind == StepKind.Delay || wakeAuthentication && !step.RequiresDesktop);
}
