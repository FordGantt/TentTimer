using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Presenters;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.Media;
using Avalonia.Media.Imaging;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Theory]
    [InlineData(1.25, "Light")]
    [InlineData(1.5, "Dark")]
    public Task Settings_number_fields_keep_a_single_outline_across_states(double scale, string theme) => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        services.Settings = services.Settings with { Theme = theme };
        var window = new MainWindow { Width = 1100, Height = 690 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        try
        {
            window.SetRenderScaling(scale);
            vm.NavigateCommand.Execute("Settings");
            Flush(window);
            var field = Get<NumericUpDown>(Get<SettingsPage>(window, "Preferences"), "SettingReminderSecondsField");
            field.BringIntoView();
            Flush(window);
            var input = field.GetVisualDescendants().OfType<TextBox>().Single(b => b.Name == "PART_TextBox");
            var inner = input.GetVisualDescendants().OfType<Border>().Single(b => b.Name == "PART_BorderElement");
            var spinner = field.GetVisualDescendants().OfType<ButtonSpinner>().Single();
            var outline = spinner.GetVisualDescendants().OfType<Border>().Single(b => b.TemplatedParent == spinner);
            var up = spinner.GetVisualDescendants().OfType<RepeatButton>().Single(b => b.Name == "PART_IncreaseButton");
            var down = spinner.GetVisualDescendants().OfType<RepeatButton>().Single(b => b.Name == "PART_DecreaseButton");
            var size = field.Bounds.Size;
            var bounds = input.Bounds;

            void Check(string name)
            {
                Flush(window);
                Assert.Equal(size, outline.Bounds.Size);
                Assert.Equal(field.CornerRadius, outline.CornerRadius);
                Assert.Equal(field.BorderBrush, outline.BorderBrush);
                Assert.Equal(bounds, input.Bounds);
                Assert.True(input.Bounds.X >= 0 && input.Bounds.Y >= 0);
                Assert.Equal(default, inner.BorderThickness);
                Assert.Equal(0, Assert.IsAssignableFrom<ISolidColorBrush>(inner.Background).Color.A);
                if (Environment.GetEnvironmentVariable("TENTTIMER_TEST_ARTIFACTS") is not { Length: > 0 } output) return;
                Directory.CreateDirectory(output);
                using var image = new RenderTargetBitmap(PixelSize.FromSize(size, 3), new Vector(288, 288));
                image.Render(field);
                image.Save(Path.Combine(output, $"numeric-{theme}-{name}.png"), PngBitmapEncoderOptions.Default);
            }

            Check("idle");
            var initial = outline.BorderBrush;
            window.MouseMove(Centre(window, input));
            Check("hover");
            Assert.True(input.IsPointerOver);
            Assert.NotEqual(initial, outline.BorderBrush);
            var hover = outline.BorderBrush;
            Click(window, input);
            Check("focus");
            Assert.True(input.IsFocused);
            Assert.NotEqual(hover, outline.BorderBrush);
            input.SelectAll();
            window.KeyTextInput("75");
            Press(window, PhysicalKey.Enter);
            Assert.Equal(75, services.Settings.ReminderSeconds);
            Press(window, PhysicalKey.ArrowUp);
            Assert.Equal(80, services.Settings.ReminderSeconds);
            Press(window, PhysicalKey.ArrowDown);
            Assert.Equal(75, services.Settings.ReminderSeconds);

            foreach (var step in new[] { up, down })
            {
                var surface = step.GetVisualDescendants().OfType<ContentPresenter>().Single();
                var idle = surface.Background;
                var point = Centre(window, step);
                window.MouseMove(point);
                Check($"{step.Name}-hover");
                Assert.True(step.IsPointerOver);
                Assert.NotEqual(idle, surface.Background);
                var highlight = surface.Background;
                window.MouseDown(point, MouseButton.Left);
                Check($"{step.Name}-press");
                Assert.True(step.IsPressed);
                Assert.NotEqual(highlight, surface.Background);
                window.MouseUp(point, MouseButton.Left);
                Flush(window);
                Assert.Equal(step == up ? 80 : 75, services.Settings.ReminderSeconds);
            }

            window.MouseMove(Centre(window, input));
            input.Focus(NavigationMethod.Tab);
            var downSurface = down.GetVisualDescendants().OfType<ContentPresenter>().Single();
            var normal = downSurface.Background;
            down.Focus(NavigationMethod.Tab);
            Check("keyboard");
            Assert.True(down.IsFocused);
            Assert.NotEqual(normal, downSurface.Background);
            Assert.Equal(field.CornerRadius.TopRight - field.BorderThickness.Right, downSurface.CornerRadius.TopRight);
            Assert.Equal(downSurface.CornerRadius.TopRight, downSurface.CornerRadius.BottomRight);
            vm.SettingReminderSeconds = field.Maximum;
            Flush(window);
            Check("maximum");
            Assert.False(up.IsEffectivelyEnabled);
            Assert.True(down.IsEffectivelyEnabled);
            vm.SettingReminderSeconds = 75;
            field.IsEnabled = false;
            Click(window, up);
            Check("disabled");
            Assert.Equal(75, services.Settings.ReminderSeconds);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });
}
