namespace TentTimer.App;

/// <summary>
/// One local, per-user guide marker independent of settings and credentials. Closing a window
/// or declining an introduction cannot advance this marker to "read". Only the tray process
/// owns the session flag, so repeatedly bringing a window back does not repeat an alert.
/// </summary>
internal sealed class WakeTimerGuide
{
    const string SawDisabled = "off";
    const string Presented = "shown";
    const string Confirmed = "read";
    readonly string file;
    string? marker;

    internal WakeTimerGuide(string directory)
    {
        file = Path.Combine(directory, "wake-timer-guide.state");
        try
        {
            if (new FileInfo(file) is { Exists: true, Length: <= 32 })
                marker = File.ReadAllText(file);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            // An inaccessible or invalid marker is not an acknowledgement.
        }
    }

    internal bool Acknowledged => marker == Confirmed;
    internal bool PreviouslyDisabled => marker == SawDisabled;
    internal bool Offered { get; private set; }

    internal void ObserveDisabled()
    {
        if (!Acknowledged && !PreviouslyDisabled) Remember(SawDisabled);
    }

    internal void Offer(bool timersEnabled)
    {
        Offered = true;
        if (timersEnabled && PreviouslyDisabled) Remember(Presented);
    }

    // Observing a Windows change is best effort. Surface an explicit save failure to the
    // user on confirmation instead of interfering with unrelated actions on activation.
    void Remember(string state)
    {
        try { Commit(state); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { marker = state; }
    }

    internal void Acknowledge()
    {
        if (!Acknowledged) Commit(Confirmed);
    }

    void Commit(string state)
    {
        var temporary = file + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            File.WriteAllText(temporary, state);
            File.Move(temporary, file, overwrite: true);
            marker = state;
        }
        finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }
}
