namespace TentTimer.Core;

public enum CapturedKind { Launch, WaitForWindow, Focus, Pointer }
public enum PointerKind { LeftClick, RightClick, DoubleClick, Drag, Wheel }

/// <summary>Signed physical pixels can include monitors to the left or above the primary display.</summary>
public sealed record RecordedPoint(int X, int Y)
{
    [System.Text.Json.Serialization.JsonIgnore]
    public bool InRange => X is >= short.MinValue and <= short.MaxValue && Y is >= short.MinValue and <= short.MaxValue;
}

/// <summary>
/// Authorized gestures use client-area fractions. A named, verified control can also carry
/// a last-resort physical point in the protected preset. No text, keys, or screen images.
/// </summary>
public sealed record PointerAction
{
    public PointerKind Kind { get; init; }
    public double X { get; init; }
    public double Y { get; init; }
    public double EndX { get; init; }
    public double EndY { get; init; }
    public int WheelDelta { get; init; }
    public int DurationMs { get; init; }
    public string AutomationId { get; init; } = "";
    public int ControlType { get; init; }
    public string EndAutomationId { get; init; } = "";
    public int EndControlType { get; init; }
    public string WindowClass { get; init; } = "";
    public RecordedPoint? OriginalPoint { get; init; }
    public RecordedPoint? OriginalEnd { get; init; }

    public bool IsValid() =>
        Enum.IsDefined(Kind) && Unit(X) && Unit(Y) && Unit(EndX) && Unit(EndY)
        && DurationMs is >= 0 and <= 30000
        && (Kind == PointerKind.Wheel ? WheelDelta is >= -12000 and <= 12000 and not 0 : WheelDelta == 0)
        && ControlType is >= 50000 and <= 50049
        && WindowClass is { Length: > 0 and <= 256 } && !WindowClass.Any(char.IsControl)
        && AutomationId is { Length: <= 96 } && !AutomationId.Any(char.IsControl)
        && (OriginalPoint is null || OriginalPoint.InRange && AutomationId.Length > 0)
        && (OriginalEnd is null || OriginalEnd.InRange && Kind == PointerKind.Drag && EndAutomationId is { Length: > 0 })
        // Keep old recordings readable. Playback rejects a drag without an identified end.
        && (EndControlType == 0 ? EndAutomationId == "" :
            Kind == PointerKind.Drag && EndControlType is >= 50000 and <= 50049
            && EndAutomationId is { Length: <= 96 } && !EndAutomationId.Any(char.IsControl));

    static bool Unit(double n) => n is >= 0 and <= 1;
}

public sealed record CapturedAction(CapturedKind Kind, string ApplicationPath, int DelayMs = 0,
    PointerAction? Pointer = null, LaunchIdentity? LaunchIdentity = null);
