using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Studio_localized_toolbar_and_grid_fit_the_smallest_and_widest_views() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow();
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        var issues = new HashSet<string>();
        foreach (var locale in UiText.Languages.Skip(1))
        {
            vm.SelectedLanguage = locale;
            vm.CustomizeCommand.Execute(null);
            var studio = CurrentStudio(window);
            var board = Get<LayoutOverlay>(studio, "Board");
            var chooser = Get<ComboBox>(studio, "PageChoice");
            foreach (var (width, height, scaling) in new[] { (420, 480, 2d), (760, 540, 1.5), (1180, 800, 1.25) })
            {
                window.Width = width;
                window.Height = height;
                window.SetRenderScaling(scaling);
                Flush(window);
                void Inspect(string stage)
                {
                    Flush(window);
                    string context = $"{locale.Code} {width} {stage}";
                    foreach (var block in studio.GetVisualDescendants().OfType<TextBlock>())
                    {
                        if (!block.IsEffectivelyVisible || string.IsNullOrWhiteSpace(block.Text)) continue;
                        var button = block.FindAncestorOfType<Button>();
                        if (button is null || !button.IsEffectivelyVisible) continue;
                        var first = block.TranslatePoint(default, button)!.Value.X;
                        var last = block.TranslatePoint(new Point(block.Bounds.Width, 0), button)!.Value.X;
                        if (Math.Min(first, last) < -1 || Math.Max(first, last) > button.Bounds.Width + 1 ||
                            block.TextLayout.Width > block.Bounds.Width + 1 || block.TextLayout.TextLines.Any(line => line.HasCollapsed))
                            issues.Add($"{context} {button.Name} {block.Text} {block.TextLayout.Width:F1}/{block.Bounds.Width:F1}");
                    }
                    foreach (var section in new[] { "TopTools", "CanvasTools", "Tabs" })
                    {
                        var row = Get<Panel>(studio, section);
                        var parts = row.Children.Where(c => c.IsVisible).ToList();
                        if (parts.Any(c => c.Bounds.Left < -1 || c.Bounds.Right > row.Bounds.Width + 1) ||
                            parts.Any(a => parts.Any(b => a != b && a.Bounds.Intersects(b.Bounds))))
                            issues.Add($"{context} {section} {row.Bounds.Width} {string.Join(" ", parts.Select(p => p.Bounds.ToString()))}");
                    }
                    var canvas = Get<Canvas>(studio, "CanvasScroll");
                    if (canvas.IsEffectivelyVisible && canvas.Bounds.Size.Height < 70)
                        issues.Add($"{context} canvas {canvas.Bounds.Size}");
                    if (Get<ScrollViewer>(studio, "InspectorScroll").Viewport.Height < 72)
                        issues.Add($"{context} inspector clipped");
                    foreach (var (slot, bounds) in board.Placements)
                        if (bounds.Right > board.Bounds.Width + 1 || bounds.X < -1)
                            issues.Add($"{context} {slot.Id}: {bounds}, {board.Bounds}");
                }
                chooser.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Home);
                Click(window, Get<Button>(studio, "LayoutTab"));
                Inspect("layout");
                Click(window, Get<ToggleButton>(studio, "FreeButton"));
                Assert.True(board.Free);
                Inspect("free");
                InsideCanvas(board);
                if (locale.Code == "zh-Hans" || (locale.Code is "de" or "ar" && width == 420))
                    Capture(window, $"free-{locale.Code}-{width}", scaling);
                Click(window, Get<Button>(studio, "UndoButton"));
                Assert.False(board.Free);
                Assert.False(vm.Studio!.Dirty);
                if (width == 420)
                {
                    var panel = Get<ScrollViewer>(studio, "InspectorScroll");
                    var canvas = Get<Canvas>(studio, "CanvasScroll");
                    var before = canvas.Bounds;
                    Click(window, Get<Button>(studio, "CollapseButton"));
                    Assert.False(panel.IsVisible);
                    Assert.Equal(before, canvas.Bounds);
                    if (locale.Code == "zh-Hans") Capture(window, "studio-narrow-canvas");
                    Click(window, Get<Button>(studio, "CollapseButton"));
                    Assert.True(panel.IsVisible);
                    Assert.False(vm.Studio!.Dirty);
                }
                if (locale.Code == "zh-Hans" || (locale.Code is "de" or "ar" && width == 420))
                    Capture(window, $"studio-{locale.Code}-{width}");
                Click(window, Get<Button>(studio, "ComponentsTab"));
                Inspect("components");
                Click(window, Get<Button>(studio, "WallpaperTab"));
                Inspect("wallpaper");
                Click(window, Get<Button>(studio, "LayoutTab"));
                chooser.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Settings);
                Inspect("options");
                if (locale.Code == "zh-Hans" && width == 420) Capture(window, "studio-narrow-options");
                if (width != 1180)
                {
                    foreach (var section in new[] { LayoutPage.About, LayoutPage.Navigation, LayoutPage.Editor,
                        LayoutPage.Upcoming, LayoutPage.History })
                    {
                        chooser.SelectedIndex = LayoutRegistry.Pages.IndexOf(section);
                        Inspect(section.ToString());
                        if (width == 420 && locale.Code == "zh-Hans" && section == LayoutPage.Editor)
                            Capture(window, "studio-narrow-editor");
                    }
                    chooser.SelectedIndex = LayoutRegistry.Pages.IndexOf(LayoutPage.Settings);
                    Flush(window);
                }
                vm.Studio!.SetModules(LayoutOperations.Hide(vm.Studio.Draft.Modules, "clock"));
                vm.CancelStudioCommand.Execute(null);
                Inspect("prompt");
                if (locale.Code == "de" && width == 420) Capture(window, "studio-prompt-de");
                Click(window, Get<Button>(studio, "KeepButton"));
                vm.Studio!.Undo();
            }
            vm.CancelStudioCommand.Execute(null);
            Assert.Null(vm.Studio);
        }
        window.Close();
        Assert.Equal(0, backend.Calls);
        Assert.True(issues.Count == 0, string.Join(Environment.NewLine, issues.Take(28)) + $" ({issues.Count} issues)");
    });
}
