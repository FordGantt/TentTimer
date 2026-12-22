using System.Globalization;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Data;
using Avalonia.Input;

namespace TentTimer.App.Views;

/// <summary>Edits a 24-hour time without replacing incomplete input with a valid previous value.</summary>
public partial class TimeInput : UserControl
{
    public static readonly StyledProperty<TimeSpan?> ValueProperty =
        AvaloniaProperty.Register<TimeInput, TimeSpan?>(nameof(Value), defaultBindingMode: BindingMode.TwoWay);

    public TimeSpan? Value
    {
        get => GetValue(ValueProperty);
        set => SetValue(ValueProperty, value);
    }

    bool updating;

    public TimeInput()
    {
        InitializeComponent();
        Wire(HoursBox, HoursUp, HoursDown, 60);
        Wire(MinutesBox, MinutesUp, MinutesDown, 1);
    }

    void Wire(TextBox box, Button up, Button down, int step)
    {
        up.Click += (_, _) => Adjust(step);
        down.Click += (_, _) => Adjust(-step);
        box.GotFocus += (_, _) => box.SelectAll();
        box.LostFocus += (_, _) =>
        {
            if (TryNumber(box, step == 60 ? 23 : 59, out var number)) box.Text = Format(number);
        };
        box.KeyDown += (_, e) =>
        {
            if (e.Key is Key.Up or Key.Down)
            {
                Adjust(e.Key == Key.Up ? step : -step);
                box.SelectAll();
                e.Handled = true;
            }
            else if (e.Key == Key.Enter && box == HoursBox)
            {
                MinutesBox.Focus();
                e.Handled = true;
            }
        };
        box.PropertyChanged += (_, e) =>
        {
            if (e.Property != TextBox.TextProperty || updating) return;
            var hoursOk = TryNumber(HoursBox, 23, out var hours);
            var minutesOk = TryNumber(MinutesBox, 59, out var minutes);
            HoursBlock.Classes.Set("invalid", !hoursOk);
            MinutesBlock.Classes.Set("invalid", !minutesOk);
            updating = true;
            try { SetCurrentValue(ValueProperty, hoursOk && minutesOk ? new TimeSpan(hours, minutes, 0) : null); }
            finally { updating = false; }
        };
    }

    void Adjust(int minutes)
    {
        if (Value is { } time)
        {
            SetCurrentValue(ValueProperty, TimeOnly.FromTimeSpan(time).AddMinutes(minutes).ToTimeSpan());
            return;
        }

        // A stepper may only repair its own field. Never turn an invalid other field into midnight.
        var hours = Math.Abs(minutes) == 60;
        var box = hours ? HoursBox : MinutesBox;
        var count = hours ? 24 : 60;
        box.Text = TryNumber(box, count - 1, out var value)
            ? Format((value + Math.Sign(minutes) + count) % count)
            : Format(minutes < 0 ? count - 1 : 0);
    }

    static bool TryNumber(TextBox box, int maximum, out int result)
    {
        result = 0;
        if (box.Text is not { Length: 1 or 2 } digits) return false;
        foreach (var digit in digits)
        {
            if (!char.IsDigit(digit)) return false;
            result = result * 10 + (int)char.GetNumericValue(digit);
        }
        return result <= maximum;
    }

    static string Format(int value) => value.ToString("D2", CultureInfo.InvariantCulture);

    protected override void OnPropertyChanged(AvaloniaPropertyChangedEventArgs change)
    {
        base.OnPropertyChanged(change);
        if (change.Property != ValueProperty || updating) return;
        updating = true;
        try
        {
            HoursBox.Text = Value is { } hour ? Format(hour.Hours) : "";
            MinutesBox.Text = Value is { } minute ? Format(minute.Minutes) : "";
            HoursBlock.Classes.Remove("invalid");
            MinutesBlock.Classes.Remove("invalid");
        }
        finally { updating = false; }
    }
}
