using Avalonia;
using Avalonia.Controls;
using Avalonia.Layout;
using TentTimer.Core;
using U = TentTimer.App.Advanced.AdvancedUi;
using W = TentTimer.App.Advanced.Words;

namespace TentTimer.App.ShutdownAudit;

internal sealed class AuditReminderWindow : Window
{
    internal AuditReminderWindow(ShutdownArchive archive, ShutdownLog record)
    {
        var title = W.Get("Audit.Last");
        U.Prepare(this, title, 484, 560);
        MinHeight = 260;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        ShowInTaskbar = true;
        ShowActivated = false;
        var details = U.Button("AuditOpenDetails", W.Get("Audit.View"), "primary");
        var close = U.Button("AuditDismiss", W.Get("Close"), "plain");
        close.IsCancel = true;
        close.Click += (_, _) => Close();
        var error = U.Text(W.Get("Audit.Error"), "caption", "DangerBrush");
        error.IsVisible = false;
        details.Click += async (_, _) =>
        {
            details.IsEnabled = false;
            try
            {
                await new AuditHistory(archive, record.Id).ShowDialog(this);
                if (IsVisible) Close();
            }
            catch (Exception) { error.IsVisible = true; }
            finally { details.IsEnabled = true; }
        };
        var summary = U.Card(U.Column(16, AuditControls.Summary(record), AuditControls.Details(record, 5)));
        var actions = U.Actions(close, details);
        actions.HorizontalAlignment = HorizontalAlignment.Right;
        var layout = new Grid { RowDefinitions = new("Auto,*,Auto"), Margin = new Thickness(20), RowSpacing = 14 };
        var content = U.Scroll(summary);
        Grid.SetRow(content, 1);
        var footer = U.Column(8, error, actions);
        Grid.SetRow(footer, 2);
        layout.Children.AddRange([U.Text(title, "title"), content, footer]);
        Content = Space.SpaceEnvironment.Frame(this, layout);
        Opened += (_, _) =>
        {
            // Use the natural height for short reminders. The content scrolls on a small
            // display or when a translated status or program name takes several lines.
            layout.Measure(new Size(Width, double.PositiveInfinity));
            Height = Math.Clamp(Math.Ceiling(layout.DesiredSize.Height) + 2, MinHeight, Math.Max(MinHeight, Height));
        };
    }
}
