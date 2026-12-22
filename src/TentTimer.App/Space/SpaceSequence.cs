using Avalonia.Input;

namespace TentTimer.App.Space;

internal enum SequenceResult { Ignore, Accepted, Repeated, Mistake, Confirmed }

/// <summary>Only a prefix length and held bits for the seven relevant keys. No text or raw input history.</summary>
internal sealed class SpaceSequence
{
    internal static ReadOnlySpan<Key> Code =>
        [Key.Up, Key.Up, Key.Down, Key.Down, Key.Left, Key.Right, Key.Left, Key.Right, Key.B, Key.A, Key.Enter];

    public static readonly TimeSpan Limit = TimeSpan.FromSeconds(3);
    public int Count { get; private set; }
    public TimeSpan LastPress { get; private set; }
    int held;

    public SequenceResult Press(Key key, KeyModifiers modifiers, TimeSpan now)
    {
        Expire(now);
        if (key is Key.LeftShift or Key.RightShift or Key.CapsLock) return SequenceResult.Ignore;
        var index = Code.IndexOf(key);
        if (index >= 0)
        {
            var bit = 1 << index;
            if ((held & bit) != 0) return SequenceResult.Repeated;
            held |= bit;
        }

        if (key != Code[Count] || (modifiers & ~KeyModifiers.Shift) != 0)
        {
            if (Count == 0) return SequenceResult.Ignore;
            Count = 0;
            return SequenceResult.Mistake;
        }

        LastPress = now;
        if (++Count < Code.Length) return SequenceResult.Accepted;
        Count = 0;
        return SequenceResult.Confirmed;
    }

    public void Release(Key key)
    {
        var index = Code.IndexOf(key);
        if (index >= 0) held &= ~(1 << index);
    }

    public bool Expire(TimeSpan now)
    {
        if (Count == 0 || now - LastPress < Limit) return false;
        // A held arrow cannot start a new sequence on an OS auto-repeat after timeout.
        Count = 0;
        return true;
    }

    public void Reset()
    {
        held = 0;
        Count = 0;
    }
}
