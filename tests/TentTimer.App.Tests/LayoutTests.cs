using Avalonia;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Input;
using Avalonia.VisualTree;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Localized_controls_fit_narrow_and_wide_windows() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var window = new MainWindow();
        using var vm = new MainViewModel(services, new Updater(services.Log));
        window.DataContext = vm;
        window.Show();
        var issues = new HashSet<string>();
        var schedules = services.Schedules;
        var longName = string.Concat(Enumerable.Repeat("A long title · 计划名称 ", 35));
        Assert.Empty(schedules.Save(new Schedule { Name = longName, Action = PowerAction.Restart, Time = new(10, 0) }));
        vm.SelectedFilter = vm.Filters[1];

        void Inspect(string page)
        {
            Flush(window);
            foreach (var block in window.GetVisualDescendants().OfType<TextBlock>())
            {
                if (!block.IsEffectivelyVisible || string.IsNullOrWhiteSpace(block.Text)) continue;
                var button = block.FindAncestorOfType<Button>();
                if (button is null || !button.IsEffectivelyVisible) continue;
                var left = block.TranslatePoint(default, button)!.Value.X;
                var right = block.TranslatePoint(new Point(block.Bounds.Width, 0), button)!.Value.X;
                if (Math.Min(left, right) < -1 || Math.Max(left, right) > button.Bounds.Width + 1 ||
                    block.TextLayout.Width > block.Bounds.Width + 1 || block.TextLayout.TextLines.Any(line => line.HasCollapsed))
                {
                    issues.Add($"{UiText.Current.Code} {window.Width} {page} {button.Name}: {block.Text} " +
                        $"({block.TextLayout.Width:F1} vs {block.Bounds.Width}, {left:F1} – {right:F1} in {button.Bounds.Width})");
                }
            }
        }

        foreach (var language in UiText.Languages.Skip(1))
        {
            vm.SelectedLanguage = language;
            foreach (var width in new[] { 420, 1024 })
            {
                window.Width = width;
                window.Height = width == 420 ? 480 : 768;
                vm.NavigateCommand.Execute(MainViewModel.FilterAll);
                Flush(window);
                Inspect("plans");
                vm.NewScheduleCommand.Execute(null);
                Inspect("new");
                Centre(window, Get<ToggleButton>(Get<ScheduleEditor>(window, "Editor"), "EnabledSwitch"));
                Centre(window, Get<Button>(Get<ScheduleEditor>(window, "Editor"), "SaveButton"));
                vm.CancelEditCommand.Execute(null);
                vm.EditCommand.Execute(vm.Rows.Single());
                Inspect("editor");
                vm.CancelEditCommand.Execute(null);
                vm.DeleteCommand.Execute(vm.Rows.Single());
                Inspect("delete");
                var confirm = Get<Button>(window, "ConfirmDialog");
                var centre = Centre(window, confirm);
                if (centre.Y + confirm.Bounds.Height / 2 > window.Bounds.Height)
                    issues.Add($"{language.Code} {width}: confirmation button out of bounds");
                vm.CloseDialogCommand.Execute(null);
                vm.NavigateCommand.Execute("Settings");
                Inspect("settings");
                vm.NavigateCommand.Execute("About");
                Inspect("about");
            }
        }
        window.Close();
        Assert.Equal(1, backend.Calls);
        Assert.True(issues.Count == 0, string.Join(Environment.NewLine, issues));
    });
}
