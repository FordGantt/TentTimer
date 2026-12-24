using System.Diagnostics;
using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Presenters;
using Avalonia.Media;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;

namespace TentTimer.App.Design;

/// <summary>Animate the visible portion of a successful toggle. The scheduler and list order commit immediately.</summary>
internal sealed class ScheduleRowMotion(ListBox list, Canvas flight)
{
    sealed record Slide(Control Item, EntryRow Row, TranslateTransform Offset, double From)
    {
        RectangleGeometry? overlap;
        GeometryGroup? mask;

        // Both rows are transparent. Cut the intersection out of the lower row so
        // text never doubles up and the wallpaper stays visible through the upper row.
        public void ClipBehind(Control upper)
        {
            if (upper.TranslatePoint(default, Item) is not { } origin) return;
            var bounds = new Rect(Item.Bounds.Size);
            var covered = bounds.Intersect(new Rect(origin, upper.Bounds.Size));
            if (overlap is null)
            {
                if (covered.Width <= 0 || covered.Height <= 0 || Item.Clip is not null) return;
                overlap = new RectangleGeometry();
                mask = new GeometryGroup
                {
                    FillRule = FillRule.EvenOdd,
                    Children = { new RectangleGeometry(bounds), overlap }
                };
                Item.Clip = mask;
            }
            overlap.Rect = covered;
        }

        public void Reset()
        {
            if (mask is not null && Item.Clip == mask) Item.ClearValue(Visual.ClipProperty);
            if (Item.RenderTransform == Offset) Item.ClearValue(Visual.RenderTransformProperty);
            Item.Classes.Remove("travelling");
        }
    }

    readonly List<Slide> slides = [];
    readonly Dictionary<EntryRow, Rect> positions = [];
    int sourceIndex;
    MainViewModel? model;
    EntryRow? active;
    IReadOnlyList<EntryRow>? destination;
    int generation;

    public static void Attach(ListBox list, Canvas flight)
    {
        var motion = new ScheduleRowMotion(list, flight);
        list.AttachedToVisualTree += (_, _) => motion.Connect(list.DataContext as MainViewModel);
        list.DataContextChanged += (_, _) =>
        {
            if (list.IsAttachedToVisualTree()) motion.Connect(list.DataContext as MainViewModel);
        };
        list.DetachedFromVisualTree += (_, _) => motion.Connect(null);
        list.SizeChanged += (_, _) =>
        {
            if (motion.slides.Count > 0) motion.Stop();
        };
        list.AddHandler(ScrollViewer.ScrollChangedEvent, (_, e) =>
        {
            if (motion.slides.Count > 0 && e.OffsetDelta != default) motion.Stop();
        });
        list.ContainerClearing += (_, _) =>
        {
            if (motion.slides.Count > 0) motion.Stop();
        };
    }

    void Connect(MainViewModel? next)
    {
        Stop();
        if (model is not null) model.ScheduleReordering -= Capture;
        model = next;
        if (model is not null) model.ScheduleReordering += Capture;
    }

    void Capture(EntryRow toggled)
    {
        if (!list.IsEffectivelyVisible || !Motion.IsEnabled) { Stop(); return; }

        // TranslatePoint includes the in-flight transform. A rapid second click starts
        // at the visible positions rather than snapping to the previous destination.
        positions.Clear();
        foreach (var item in list.GetRealizedContainers().Concat(flight.Children))
            if (item.DataContext is EntryRow row && item.TranslatePoint(default, list) is { } p)
                positions[row] = new Rect(p, item.Bounds.Size);

        sourceIndex = list.Items.IndexOf(toggled);
        ResetSlides();
        if (!positions.ContainsKey(toggled)) { Stop(); return; }
        active = toggled;
        destination = model?.Rows;
        list.LayoutUpdated -= Begin;
        list.LayoutUpdated += Begin;
    }

    void Begin(object? sender, EventArgs e)
    {
        list.LayoutUpdated -= Begin;
        if (active is null || !ReferenceEquals(destination, list.ItemsSource) || !list.IsEffectivelyVisible ||
            TopLevel.GetTopLevel(list) is not Window { IsVisible: true, WindowState: not WindowState.Minimized } window)
        {
            Stop();
            return;
        }

        // Apply the inverse displacement during layout, before the first paint.
        var targetIndex = list.Items.IndexOf(active);
        if (sourceIndex < 0 || targetIndex < 0) { Stop(); return; }
        var origin = positions[active];
        var goingDown = targetIndex > sourceIndex;
        var visibleTarget = false;
        foreach (var item in list.GetRealizedContainers().OfType<ListBoxItem>())
        {
            if (item.DataContext is not EntryRow row || item.TranslatePoint(default, list) is not { } p) continue;
            if (row == active) visibleTarget = true;
            if (positions.TryGetValue(row, out var old)) SlideFrom(item, row, old.Y - p.Y);
            else
            {
                // A new neighbour is entering the viewport from the opposite edge.
                var i = list.IndexFromContainer(item);
                if (goingDown && sourceIndex <= i && i < targetIndex) SlideFrom(item, row, origin.Height);
                if (!goingDown && targetIndex < i && i <= sourceIndex) SlideFrom(item, row, -origin.Height);
            }
        }
        if (!visibleTarget) SlideToEdge(active, origin, goingDown);
        positions.Clear();
        if (slides.Count == 0) { Stop(); return; }

        var upper = slides.Find(s => s.Row == active)?.Item;
        void ClipCrossingRows()
        {
            if (upper is null) return;
            foreach (var slide in slides)
                if (slide.Item != upper) slide.ClipBehind(upper);
        }
        ClipCrossingRows();

        var distance = slides.Max(s => Math.Abs(s.From));
        var duration = Math.Clamp(235 + distance * .38, 240, 365);
        var token = generation;
        long previous = 0;
        double elapsed = 0;
        void Tick(TimeSpan _)
        {
            if (token != generation) return;
            // Layout and a cold theme's first render must not consume the slide.
            var now = Stopwatch.GetTimestamp();
            if (previous != 0) elapsed += Math.Min(40, Stopwatch.GetElapsedTime(previous, now).TotalMilliseconds);
            previous = now;
            var t = elapsed / duration;
            if (t >= 1 || !list.IsEffectivelyVisible || window.WindowState == WindowState.Minimized ||
                !ReferenceEquals(destination, list.ItemsSource))
            {
                Stop();
                return;
            }

            // Smooth acceleration and soft landing, with no overshoot into the next row.
            var remaining = 1 - t * t * (3 - 2 * t);
            foreach (var slide in slides)
            {
                if (slide.Item.DataContext != slide.Row) { Stop(); return; }
                slide.Offset.Y = slide.From * remaining;
            }
            ClipCrossingRows();
            window.RequestAnimationFrame(Tick);
        }
        window.RequestAnimationFrame(Tick);
    }

    void SlideFrom(Control item, EntryRow row, double delta)
    {
        if (Math.Abs(delta) < .5) return;
        var offset = new TranslateTransform(0, delta);
        item.RenderTransform = offset;
        if (row == active && item is ListBoxItem) item.Classes.Add("travelling");
        slides.Add(new(item, row, offset, delta));
    }

    void SlideToEdge(EntryRow row, Rect origin, bool goingDown)
    {
        // The destination is virtualized. Reuse the template for just this departing
        // row, without scrolling away from the click or realizing the rest of the list.
        var item = new ContentPresenter
        {
            Content = row, ContentTemplate = list.ItemTemplate, DataContext = row,
            Width = origin.Width, Height = origin.Height,
            HorizontalContentAlignment = Avalonia.Layout.HorizontalAlignment.Stretch
        };
        var edge = goingDown ? list.Bounds.Height : -origin.Height;
        Canvas.SetTop(item, edge);
        Canvas.SetLeft(item, origin.X);
        flight.Children.Add(item);
        SlideFrom(item, row, origin.Y - edge);
    }

    void ResetSlides()
    {
        generation++;
        foreach (var slide in slides) slide.Reset();
        slides.Clear();
        flight.Children.Clear();
    }

    void Stop()
    {
        list.LayoutUpdated -= Begin;
        positions.Clear();
        active = null;
        destination = null;
        ResetSlides();
    }
}
