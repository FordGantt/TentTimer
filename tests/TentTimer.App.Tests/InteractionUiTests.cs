#if WINDOWS
using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Styling;
using Avalonia.VisualTree;
using TentTimer.App.Interaction;
using TentTimer.Core;
using TentTimer.Platform.Windows;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    // Only inert choices are provided. The toolbar is never attached to a real Windows device.
    [Fact]
    public Task Interaction_picker_requires_a_fresh_grant_and_disables_launch_in_simulation() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var before = services.Settings;
        var picker = new RecorderPicker(false, () => Task.FromResult<IReadOnlyList<AppChoice>>(
        [
            new(@"C:\Apps\Canvas.exe", 4321), new(@"C:\Apps\Reader.exe", 5678),
        ]));
        picker.Show();
        Flush(picker);
        var start = Part<Button>(picker, "StartRecorder");
        var target = Part<CheckBox>(picker, "RecorderTarget4321");
        Assert.False(start.IsEnabled);
        Assert.Empty(picker.Selected);
        Assert.DoesNotContain(picker.GetVisualDescendants().OfType<Button>(), b => b.Name == "ChooseRecorderExe");
        Assert.Equal(TimeSpan.FromMinutes(2), picker.Limit);
        target.BringIntoView();
        Flush(picker);
        Click(picker, target);
        Assert.True(start.IsEnabled);
        Assert.Contains(4321, picker.Selected);
        var minutes = Part<ComboBox>(picker, "RecorderDuration");
        minutes.SelectedIndex = 2;
        Assert.Equal(TimeSpan.FromMinutes(5), picker.Limit);
        Capture(picker, "interaction-picker");
        Click(picker, Part<Button>(picker, "RefreshRecorder"));
        Assert.False(start.IsEnabled);
        Assert.Empty(picker.Selected);
        picker.Close();
        var empty = new RecorderPicker(true, () => Task.FromResult<IReadOnlyList<AppChoice>>([]))
            { RequestedThemeVariant = ThemeVariant.Dark };
        empty.Show();
        empty.Width = 420;
        empty.Height = 480;
        empty.SetRenderScaling(2d);
        Flush(empty);
        Assert.True(Part<Button>(empty, "ChooseRecorderExe").IsEffectivelyVisible);
        Assert.False(Part<Button>(empty, "StartRecorder").IsEnabled);
        Assert.Null(empty.LaunchApproval);
        Capture(empty, "interaction-empty");
        empty.Close();
        Assert.Equal(before, services.Settings);
        Assert.Equal(0, backend.Calls);
    });

    [Fact]
    public Task Interaction_floating_controls_remain_visible_in_active_paused_and_stopped_states() => session.Run(folder =>
    {
        var (_, _, backend, _) = Fixture(folder);
        int index = 0;
        foreach (var code in UiText.Languages.Where(x => !x.IsSystem).Select(x => x.Code))
        {
            double scale = 1 + index++ % 5 * .25;
            UiText.SetLanguage(code);
            var bar = new RecorderToolbar { RequestedThemeVariant = code == "de" ? ThemeVariant.Dark : ThemeVariant.Light };
            bar.Show();
            bar.SetRenderScaling(scale);
            if (code != "zh-Hans") bar.Width = bar.MinWidth;
            foreach (var mode in new[] { RecorderState.Recording, RecorderState.Paused,
                         RecorderState.Waiting, RecorderState.Complete, RecorderState.Failed })
            {
                bar.Present(mode, "Canvas.exe", TimeSpan.FromSeconds(36), 27, 2);
                Flush(bar);
                Assert.True(bar.Topmost);
                Assert.NotNull(Part<Border>(bar, "RecorderIndicator").Background);
                Assert.True(Part<Button>(bar, "FinishRecorder").IsEnabled);
                var pause = Part<Button>(bar, "PauseRecorder");
                Assert.Equal(mode is RecorderState.Recording or RecorderState.Paused or RecorderState.Waiting, pause.IsEnabled);
                var controls = new[] { pause, Part<Button>(bar, "FinishRecorder"), Part<Button>(bar, "DiscardRecording") };
                foreach (var button in controls)
                {
                    Assert.True(button.IsEffectivelyVisible);
                    Assert.True(button.Bounds.Width >= 40 && button.Bounds.Height >= 32);
                    Assert.True(new Rect(bar.ClientSize).Inflate(1).Contains(ToolbarRect(bar, button)),
                        $"{code} {scale} {mode} {button.Name} {ToolbarRect(bar, button)} bounds {bar.ClientSize}");
                    Assert.DoesNotContain(controls.Where(c => c != button),
                        c => ToolbarRect(bar, button).Intersects(ToolbarRect(bar, c)));
                }
                if (mode == RecorderState.Recording)
                {
                    Capture(bar, "interaction-toolbar-" + code);
                    foreach (var button in controls)
                    {
                        bar.MouseMove(Centre(bar, button));
                        Flush(bar);
                        Assert.True(button.IsPointerOver, $"{code} {button.Name}");
                    }
                }
            }
            Click(bar, Part<Button>(bar, "DiscardRecording"));
            Assert.False(bar.IsVisible);
        }
        UiText.SetLanguage("zh-Hans");
        Assert.Equal(0, backend.Calls);
    });

    static Rect ToolbarRect(Window bar, Control control) =>
        // Mirrored controls translate their local origin to the right edge. Transform both corners.
        new Rect(control.Bounds.Size).TransformToAABB(control.TransformToVisual(bar)!.Value);

    static T Part<T>(Window window, string name) where T : Control =>
        window.GetVisualDescendants().OfType<T>().Single(item => item.Name == name);
}
#endif
