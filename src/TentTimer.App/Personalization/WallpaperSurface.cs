using Avalonia;
using Avalonia.Controls;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using Avalonia.Styling;
using Avalonia.Threading;

namespace TentTimer.App.Personalization;

/// <summary>A non-interactive background. Its parent owns the default background colour and content.</summary>
public sealed class WallpaperSurface : Panel
{
    public static readonly StyledProperty<WallpaperSettings> SettingsProperty =
        AvaloniaProperty.Register<WallpaperSurface, WallpaperSettings>(nameof(Settings), new WallpaperSettings());

    public WallpaperSettings Settings
    {
        get => GetValue(SettingsProperty);
        set => SetValue(SettingsProperty, value);
    }

    readonly Border picture = new();
    readonly Border mask = new();
    readonly BlurEffect blur = new();
    WallpaperSettings current = new();
    Bitmap? bitmap;
    CancellationTokenSource? request;
    FileSystemWatcher? watcher;
    IDisposable? debounce;
    Task pending = Task.CompletedTask;
    bool attached;

    public bool HasImage => bitmap is not null;
    public bool LoadFailed { get; private set; }
    public event EventHandler? StateChanged;
    public Task WaitForLoadAsync() => pending;

    public WallpaperSurface()
    {
        IsHitTestVisible = false;
        ClipToBounds = true;
        FlowDirection = FlowDirection.LeftToRight;
        Children.Add(picture);
        Children.Add(mask);
        ActualThemeVariantChanged += (_, _) => UpdateMask();
        UpdateMask();
    }

    protected override void OnAttachedToVisualTree(VisualTreeAttachmentEventArgs e)
    {
        base.OnAttachedToVisualTree(e);
        attached = true;
        Reload();
    }

    protected override void OnDetachedFromVisualTree(VisualTreeAttachmentEventArgs e)
    {
        attached = false;
        Clear();
        base.OnDetachedFromVisualTree(e);
    }

    protected override void OnPropertyChanged(AvaloniaPropertyChangedEventArgs change)
    {
        base.OnPropertyChanged(change);
        if (change.Property != SettingsProperty) return;
        var previous = current;
        current = Settings?.Normalize() ?? new();
        if (previous.Path != current.Path) Reload();
        else UpdateVisuals(previous.Fit != current.Fit);
    }

    /// <summary>Retry the same path after the image has been replaced.</summary>
    public void Reload()
    {
        Clear();
        if (!attached || current.Path is not { } path) return;
        request = new CancellationTokenSource();
        pending = LoadAsync(path, request.Token);
    }

    void Clear()
    {
        request?.Cancel();
        request?.Dispose();
        request = null;
        debounce?.Dispose();
        debounce = null;
        watcher?.Dispose();
        watcher = null;
        pending = Task.CompletedTask;
        bool changed = HasImage || LoadFailed;
        LoadFailed = false;
        picture.Background = null;
        mask.IsVisible = false;
        bitmap?.Dispose();
        bitmap = null;
        if (changed) StateChanged?.Invoke(this, EventArgs.Empty);
    }

    async Task LoadAsync(string path, CancellationToken token)
    {
        Bitmap? decoded = null;
        FileSystemWatcher? watch = null;
        try
        {
            watch = await Task.Run(() => Watch(path, token), token).ConfigureAwait(false);
            decoded = await WallpaperDecoder.LoadAsync(path, token).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException or
            NotSupportedException or InvalidOperationException or OutOfMemoryException or OverflowException)
        {
            // A wallpaper is optional. Bad files should never prevent startup or silently replace the saved path.
        }
        await Dispatcher.UIThread.InvokeAsync(() =>
        {
            if (token.IsCancellationRequested)
            {
                watch?.Dispose();
                decoded?.Dispose();
                return;
            }
            watcher = watch;
            bitmap = decoded;
            LoadFailed = decoded is null;
            UpdateVisuals(true);
            StateChanged?.Invoke(this, EventArgs.Empty);
        });
    }

    FileSystemWatcher? Watch(string path, CancellationToken token)
    {
        FileSystemWatcher? watch = null;
        try
        {
            if (!WallpaperDecoder.IsLocalImage(path) ||
                (OperatingSystem.IsWindows() && new DriveInfo(path).DriveType == DriveType.Network)) return null;
            watch = new FileSystemWatcher(Path.GetDirectoryName(path)!, Path.GetFileName(path))
            {
                NotifyFilter = NotifyFilters.FileName | NotifyFilters.LastWrite | NotifyFilters.Size,
            };
            watch.Changed += Changed;
            watch.Deleted += Changed;
            watch.Created += Changed;
            watch.Renamed += Changed;
            watch.EnableRaisingEvents = true;
            return watch;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException or
            NotSupportedException or System.ComponentModel.Win32Exception)
        {
            watch?.Dispose();
            return null; // Readable files can still be used on a volume without change notifications.
        }

        void Changed(object sender, FileSystemEventArgs args) => Dispatcher.UIThread.Post(() =>
        {
            if (token.IsCancellationRequested) return;
            debounce?.Dispose();
            debounce = DispatcherTimer.RunOnce(Reload, TimeSpan.FromMilliseconds(180));
        });
    }

    void UpdateMask() => mask.Background = this.FindResource(ActualThemeVariant, "CanvasBrush") as IBrush ??
        (ActualThemeVariant == ThemeVariant.Dark ? Brushes.Black : Brushes.White);

    void UpdateVisuals(bool rebuildBrush)
    {
        if (bitmap is null) return;
        if (rebuildBrush)
        {
            var brush = new ImageBrush(bitmap)
            {
                Stretch = current.Fit switch
                {
                    WallpaperFit.Fill => Stretch.UniformToFill,
                    WallpaperFit.Fit => Stretch.Uniform,
                    WallpaperFit.Center => Stretch.None,
                    _ => Stretch.Fill,
                },
                AlignmentX = AlignmentX.Center,
                AlignmentY = AlignmentY.Center,
            };
            if (current.Fit == WallpaperFit.Tile)
            {
                brush.TileMode = TileMode.Tile;
                brush.DestinationRect = new RelativeRect(new Rect(bitmap.Size), RelativeUnit.Absolute);
            }
            picture.Background = brush;
        }
        picture.Opacity = current.Opacity;
        blur.Radius = current.Blur;
        picture.Effect = current.Blur > 0 ? blur : null;
        mask.IsVisible = current.Overlay > 0;
        mask.Opacity = current.Overlay;
        UpdateMask();
    }
}
