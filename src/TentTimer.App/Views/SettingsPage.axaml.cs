using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;

namespace TentTimer.App.Views;

public partial class SettingsPage : UserControl
{
    public SettingsPage()
    {
        InitializeComponent();
        SettingReminderSecondsField.SizeChanged += ClipField;
        SettingIdleSecondsField.SizeChanged += ClipField;
    }

    // The Fluent spinner puts rectangular input and repeat buttons inside a round outline.
    // Apply its actual curve to the entire input subtree, including after a module is moved.
    static void ClipField(object? sender, SizeChangedEventArgs change)
    {
        if (sender is not NumericUpDown field) return;
        var radius = field.CornerRadius.TopLeft;
        field.Clip = new RectangleGeometry(new Rect(change.NewSize), radius, radius);
    }
}
