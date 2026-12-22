using System.Buffers.Binary;
using Avalonia.Controls;
using Avalonia.Layout;
using Avalonia.Media.Imaging;
using TentTimer.Core;
using U = TentTimer.App.Advanced.AdvancedUi;
using W = TentTimer.App.Advanced.Words;

namespace TentTimer.App.ShutdownAudit;

internal static class AuditControls
{
    internal static string Local(DateTimeOffset instant) => instant.ToLocalTime().ToString("g", UiText.Culture);

    internal static Control Summary(ShutdownLog entry)
    {
        var icon = entry.Action == PowerAction.Restart ? "Icon.Restart" : "Icon.Shutdown";
        var title = UiText.ActionName(entry.Action);
        if (entry.TaskName.Length > 0 && entry.TaskName != title) title += " · " + entry.TaskName;
        var meta = U.Column(4, U.Text(title, "label"), U.Text(W.Format("Audit.Time", Local(entry.DetectedAt)), "caption"));
        if (entry.ScheduledFor is { } due)
            meta.Children.Add(U.Text(W.Format("Audit.Due", Local(due)), "caption"));
        var badge = U.Card(U.Icon(icon, 21), "PrimarySoftBrush", 10, 15);
        badge.VerticalAlignment = VerticalAlignment.Top;
        return U.Pair(badge, meta, fixedLeft: true);
    }

    internal static Control Details(ShutdownLog log, int maximum = ApplicationSnapshot.MaxApplications)
    {
        var note = U.Text(W.Get("Audit." + log.Result), "caption", log.Result == ShutdownRequest.Failed ? "DangerBrush" : "MutedBrush");
        if (log.Result == ShutdownRequest.Simulated) return note;
        var apps = log.Snapshot.Applications;
        var panel = U.Column(10, note, U.Text(W.Format("Audit.Count", apps.Length), "label"));
        if (log.Snapshot.Incomplete)
            panel.Children.Add(U.Text(W.Get("Audit.Incomplete"), "caption", "WarningBrush"));
        foreach (var app in apps.Take(maximum))
        {
            var status = W.Get("Audit." + app.Status);
            var label = U.Column(2,
                U.Text(string.IsNullOrEmpty(app.Name) ? app.Process : app.Name, "label"),
                U.Text(app.Process + " · " + status, "caption"));
            var row = U.Pair(ProgramIcon(app.IconPng), label, fixedLeft: true);
            panel.Children.Add(row);
        }
        return panel;
    }

    static Control ProgramIcon(byte[]? data)
    {
        var holder = U.Card(U.Icon("Icon.System"), "SubtleBrush", 6, 12);
        holder.VerticalAlignment = VerticalAlignment.Center;
        if (!IsSmallPng(data)) return holder;
        var fallback = U.Icon("Icon.System");
        var picture = new Image { Width = 24, Height = 24 };
        var layers = new Grid();
        layers.Children.AddRange([fallback, picture]);
        holder.Child = layers;
        Bitmap? icon = null;
        holder.AttachedToVisualTree += (_, _) =>
        {
            try
            {
                using var stream = new MemoryStream(data!, writable: false);
                icon = new Bitmap(stream);
                picture.Source = icon;
                fallback.IsVisible = false;
            }
            catch (Exception) { /* Damaged record: leave the application glyph in place. */ }
        };
        holder.DetachedFromVisualTree += (_, _) =>
        {
            if (icon is null) return;
            picture.Source = null;
            fallback.IsVisible = true;
            icon.Dispose();
            icon = null;
        };
        return holder;
    }

    static bool IsSmallPng(byte[]? data) => data is { Length: >= 33 and <= ApplicationSnapshot.MaxIconBytes } &&
        data.AsSpan(0, 8).SequenceEqual(new byte[] { 137, 80, 78, 71, 13, 10, 26, 10 }) &&
        data.AsSpan(12, 4).SequenceEqual("IHDR"u8) &&
        BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(16)) is > 0 and <= 128 &&
        BinaryPrimitives.ReadUInt32BigEndian(data.AsSpan(20)) is > 0 and <= 128;
}
