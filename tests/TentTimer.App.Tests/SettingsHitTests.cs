using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Headless;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Settings_scroll_gutter_stays_outside_content_and_keeps_thumb_and_page_clicks() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow { Width = 980, Height = 620 };
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        vm.NavigateCommand.Execute("Settings");
        Flush(window);
        var scroll = Get<ScrollViewer>(Get<SettingsPage>(window, "Preferences"), "SettingsScroll");
        Capture(window, "studio-scroll");
        var bar = scroll.GetVisualDescendants().OfType<ScrollBar>().Single(b => b.Name == "PART_VerticalScrollBar"
            && b.FindAncestorOfType<ScrollViewer>() == scroll);
        Assert.True(bar.IsEffectivelyVisible, $"Missing track {bar.Bounds} {scroll.Viewport} {scroll.Extent}");
        var thumb = bar.GetVisualDescendants().OfType<Thumb>().Single(t => t.IsEffectivelyVisible);
        var track = bar.GetVisualDescendants().OfType<Track>().Single(t => t.IsEffectivelyVisible);
        Assert.True(scroll.Viewport.Width <= bar.Bounds.X + 1);
        Assert.True(bar.Bounds.Width <= 12);
        var point = Centre(window, thumb);
        DragBetween(window, point, point + new Point(0, 60));
        Assert.True(scroll.Offset.Y > 0);
        Assert.True(thumb.Bounds.Y > 0);
        var previous = scroll.Offset.Y;
        Click(window, track.IncreaseButton!);
        Assert.True(scroll.Offset.Y > previous);
        Click(window, track.DecreaseButton!);
        Assert.True(scroll.Offset.Y <= previous + 1);
        Assert.Equal(0, backend.Calls);
        window.Close();
    });

    [Fact]
    public Task Settings_hit_regions_follow_scrolled_surfaces_and_display_scaling() => session.Run(folder =>
    {
        foreach (var (width, height, scale) in new[] { (1200, 800, 1d), (1024, 660, 1.25), (680, 510, 1.5), (420, 480, 2d) })
        {
            var (services, _, backend, login) = Fixture(folder);
            // Toggle updates only from on to off. Never contact an update feed.
            services.Settings = services.Settings with { CheckForUpdates = true };
            var window = new MainWindow { Width = width, Height = height };
            using var vm = new MainViewModel(services, new Updater(services.Log));
            window.DataContext = vm;
            window.Show();
            window.SetRenderScaling(scale);
            try
            {
                Assert.Equal(scale, window.RenderScaling);
                vm.NavigateCommand.Execute("Settings");
                Flush(window);
                var page = Get<SettingsPage>(window, "Preferences");
                var scroll = Get<ScrollViewer>(page, "SettingsScroll");

                Point At(Control control, double x, double y) =>
                    control.TranslatePoint(new Point(x, y), window)!.Value;

                void Tap(Point position)
                {
                    window.MouseMove(position);
                    window.MouseDown(position, MouseButton.Left);
                    window.MouseUp(position, MouseButton.Left);
                    Flush(window);
                }

                void CheckEdges(Control control)
                {
                    if (!control.IsEffectivelyEnabled) return;
                    AvaloniaHeadlessPlatform.ForceRenderTimerTick(1);
                    Flush(window);
                    foreach (var point in new[] { At(control, 2, control.Bounds.Height / 2),
                        At(control, control.Bounds.Width - 2, control.Bounds.Height / 2),
                        At(control, control.Bounds.Width / 2, 2), At(control, control.Bounds.Width / 2, control.Bounds.Height - 2) })
                    {
                        window.MouseMove(point);
                        Flush(window);
                        var hit = window.InputHitTest(point) as Visual;
                        Assert.True(control.IsPointerOver && hit != null && (hit == control || hit.GetVisualAncestors().Contains(control)),
                            $"Edge of {control.Name} {control.Bounds} at {point} ({width} @ {scale}) hit {hit} " +
                            string.Join(" > ", hit?.GetVisualAncestors().OfType<Control>().Take(10).Select(c => c.GetType().Name + c.Name + c.Bounds) ?? []));
                    }
                }

                void Reveal(Control control)
                {
                    control.BringIntoView();
                    Flush(window);
                    Centre(window, control);
                    CheckEdges(control);
                }

                var language = Get<LanguagePicker>(page, "SettingsLanguage");
                var picker = Get<ComboBox>(language, "LanguageChoice");
                Assert.Equal(language.Bounds.Size, picker.Bounds.Size);
                CheckEdges(picker);
                foreach (var outside in new[] { At(language, 1, 1), At(language, language.Bounds.Width - 1, 1),
                    At(language, language.Bounds.Width / 2, -2) })
                {
                    Tap(outside);
                    Assert.False(picker.IsPointerOver, $"Empty part of picker hit at {outside} ({scale})");
                    Assert.False(picker.IsDropDownOpen);
                }
                var top = At(language, language.Bounds.Width / 2, 2);
                window.MouseMove(top);
                Assert.True(picker.IsPointerOver);
                Tap(top);
                Assert.True(picker.IsDropDownOpen);
                var item = Assert.IsType<ComboBoxItem>(picker.ContainerFromItem(UiText.Preference("en")));
                Click(window, item);
                Assert.Equal("en", vm.SelectedLanguage.Code);
                Assert.False(picker.IsDropDownOpen);
                vm.SelectedLanguage = UiText.Preference("zh-Hans");
                Flush(window);

                var dark = Get<Button>(page, "ChooseDark");
                Reveal(dark);
                Tap(At(dark, -2, dark.Bounds.Height / 2));
                Tap(At(dark, 1, 1)); // Empty corner outside the rounded tile.
                Assert.True(vm.IsLightTheme);
                var edge = At(dark, 2, dark.Bounds.Height / 2);
                window.MouseMove(edge);
                Assert.True(dark.IsPointerOver);
                window.MouseDown(edge, MouseButton.Left);
                Flush(window);
                Assert.True(dark.IsPressed);
                window.MouseUp(edge, MouseButton.Left);
                Flush(window);
                Assert.True(vm.IsDarkTheme);
                Assert.Contains("selected", dark.Classes);
                var palette = Get<Button>(page, "ChooseCustom");
                Reveal(palette);
                Tap(At(palette, 1, 1));
                Assert.False(vm.IsCustomizing);
                Tap(At(palette, palette.Bounds.Width - 2, palette.Bounds.Height / 2));
                Assert.True(vm.IsCustomizing);
                vm.CancelStudioCommand.Execute(null);
                Flush(window);
                Assert.False(vm.ShowUnsaved);
                Assert.True(vm.IsDarkTheme);
                Reveal(Get<Button>(page, "ChooseSystem"));
                Click(window, Get<Button>(page, "ChooseSystem"));
                Assert.True(vm.IsSystemTheme);
                Click(window, Get<Button>(page, "ChooseLight"));
                Assert.True(vm.IsLightTheme);

                window.MouseWheel(Centre(window, scroll), new Vector(0, -2));
                Flush(window);
                Assert.True(scroll.Offset.Y > 0);

                void Toggle(ToggleButton toggle)
                {
                    Reveal(toggle);
                    var track = toggle.GetVisualDescendants().OfType<Border>().Single(b => b.Name == "Track");
                    Assert.Equal(track.Bounds.Size, toggle.Bounds.Size);
                    var initial = toggle.IsChecked;
                    toggle.Focus(NavigationMethod.Tab);
                    Flush(window);
                    Assert.True(toggle.IsFocused);
                    Assert.True(toggle.GetVisualDescendants().OfType<Border>().Single(b => b.Name == "FocusRing").IsVisible);
                    var middle = track.Bounds.Width / 2;
                    foreach (var outside in new[] { At(track, middle, -3), At(track, middle, track.Bounds.Height + 3), At(track, 1, 1) })
                    {
                        Tap(outside);
                        Assert.False(toggle.IsPointerOver);
                        Assert.Equal(initial, toggle.IsChecked);
                    }
                    var inside = At(track, middle, 2);
                    window.MouseMove(inside);
                    Assert.True(toggle.IsPointerOver);
                    Tap(inside);
                    Assert.NotEqual(initial, toggle.IsChecked);
                }

                Toggle(Get<ToggleButton>(page, "SettingDryRunSwitch"));
                Assert.False(services.Settings.DryRun);
                var protection = Get<ToggleButton>(page, "SettingPauseForActiveUseSwitch");
                var idle = Get<NumericUpDown>(page, "SettingIdleSecondsField");
                var grace = Get<NumericUpDown>(page, "SettingReminderSecondsField");
                void Spin(NumericUpDown field, string name)
                {
                    Reveal(field);
                    var step = field.GetVisualDescendants().OfType<RepeatButton>().Single(b => b.Name == name);
                    Click(window, step);
                }

                Reveal(grace);
                var valueBefore = grace.Value;
                foreach (var x in new[] { 2, grace.Bounds.Width - 2 })
                foreach (var y in new[] { 2, grace.Bounds.Height - 2 })
                {
                    var corner = At(grace, x, y);
                    Tap(corner);
                    Assert.Equal(valueBefore, grace.Value);
                    Assert.False(grace.IsKeyboardFocusWithin, $"Empty corner at {x}, {y} focused the number field.");
                }
                foreach (var button in grace.GetVisualDescendants().OfType<RepeatButton>()
                    .Where(b => b.Name is "PART_IncreaseButton" or "PART_DecreaseButton"))
                    CheckEdges(button);
                Tap(At(grace, 12, grace.Bounds.Height / 2));
                Assert.True(grace.IsKeyboardFocusWithin);
                Spin(grace, "PART_IncreaseButton");
                Assert.Equal(65, services.Settings.ReminderSeconds);
                Spin(grace, "PART_DecreaseButton");
                Assert.Equal(60, services.Settings.ReminderSeconds);
                Toggle(protection);
                Assert.False(idle.IsEffectivelyEnabled);
                var originalIdle = idle.Value;
                Spin(idle, "PART_IncreaseButton");
                Assert.Equal(originalIdle, idle.Value);
                Toggle(protection);
                Spin(idle, "PART_IncreaseButton");
                Assert.Equal(originalIdle + idle.Increment, idle.Value);

                var advanced = Get<Button>(page, "AdvancedLink");
                Reveal(advanced);
                Click(window, advanced);
                Assert.True(vm.IsAdvanced);
                Assert.NotNull(window.AdvancedHost.Content);
                vm.NavigateCommand.Execute("Settings");
                Flush(window);
                Toggle(Get<ToggleButton>(page, "SettingStartAtLoginSwitch"));
                Assert.True(login.IsEnabled);
                var updates = page.GetVisualDescendants().OfType<UpdatePanel>().Single();
                Toggle(Get<ToggleButton>(updates, "SettingCheckForUpdatesSwitch"));
                Assert.False(services.Settings.CheckForUpdates);
                var check = updates.GetVisualDescendants().OfType<Button>().Single(b => b.Command == vm.CheckForUpdatesCommand);
                check.Command = null;
                int clicks = 0;
                check.Click += (_, _) => clicks++;
                Reveal(check);
                Click(window, check);
                Assert.Equal(1, clicks);
                Assert.Equal(0, backend.Calls);
            }
            finally { window.Close(); }
        }
    });
}
