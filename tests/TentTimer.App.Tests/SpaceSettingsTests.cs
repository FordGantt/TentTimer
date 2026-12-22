using Avalonia;
using Avalonia.Controls;
using Avalonia.Headless;
using Avalonia.Styling;
using Avalonia.VisualTree;
using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Space_locked_or_malformed_preferences_cannot_select_the_theme_or_reset_power_choices() =>
        session.Run(folder =>
        {
            var (services, _, backend, _) = Fixture(folder);
            var file = Path.Combine(services.DataDirectory, "settings.json");
            foreach (var extra in new[] { "", ",\"SpaceUnlocked\":null", ",\"SpaceUnlocked\":\"true\"",
                ",\"SpaceUnlocked\":42", ",\"SpaceUnlocked\":{\"value\":true}", ",\"SpaceUnlocked\":[true]" })
            {
                var json = $$"""{"Theme":"Space","DryRun":true,"ReminderSeconds":127{{extra}},"IdleThresholdSeconds":13}""";
                File.WriteAllText(file, json);
                services.Settings = AppSettings.Load(file);
                using var vm = ThemeModel(services);
                Assert.False(vm.IsSpaceUnlocked);
                Assert.True(vm.IsSystemTheme);
                Assert.True(vm.SettingDryRun);
                Assert.Equal(127, vm.SettingReminderSeconds);
                Assert.Equal(13, vm.SettingIdleSeconds);
                Assert.False(vm.UnlockSpace());
                vm.ChooseThemeCommand.Execute("Space");
                vm.SelectedTheme = ThemeChoice.Space;
                Assert.False(vm.IsSpaceTheme);
                Assert.Equal(ThemeVariant.Default, Application.Current!.RequestedThemeVariant);
                Assert.Equal(json, File.ReadAllText(file));
                vm.NavigateCommand.Execute("About");
                Assert.True(vm.UnlockSpace());
                Assert.Equal(ThemeChoice.System, Appearance.FromSettings(AppSettings.Load(file)));
            }
            Assert.Equal(0, backend.Calls);
        });

    [Fact]
    public Task Space_unlock_only_commits_on_success_and_replaying_is_read_only() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var file = Path.Combine(services.DataDirectory, "settings.json");
        var original = services.Settings;
        using var vm = ThemeModel(services);
        vm.NavigateCommand.Execute("About");
        vm.CustomizeCommand.Execute(null);
        Assert.False(vm.UnlockSpace());
        vm.CancelStudioCommand.Execute(null);
        var block = Directory.CreateDirectory(file);
        Assert.False(vm.UnlockSpace());
        Assert.True(vm.HasError);
        Assert.False(vm.IsSpaceUnlocked);
        Assert.Equal(original, services.Settings);
        block.Delete();
        Assert.True(vm.UnlockSpace());
        Assert.True(vm.IsLightTheme);
        Assert.Equal(original with { SpaceUnlocked = true }, AppSettings.Load(file));

        File.Move(file, file + ".saved");
        block = Directory.CreateDirectory(file);
        Assert.True(vm.UnlockSpace());
        vm.ChooseThemeCommand.Execute("Space");
        Assert.True(vm.IsLightTheme);
        Assert.Equal(ThemeVariant.Light, Application.Current!.RequestedThemeVariant);
        block.Delete();
        File.Move(file + ".saved", file);
        vm.ChooseThemeCommand.Execute("Space");
        Assert.True(vm.IsSpaceTheme);
        Assert.True(vm.DisplaySpace);
        Assert.Equal(Appearance.SpaceVariant, Application.Current!.RequestedThemeVariant);
        vm.CustomizeCommand.Execute(null);
        Assert.False(vm.DisplaySpace);
        Assert.Equal(ThemeChoice.Dark, vm.Studio!.Draft.BaseTheme);
        vm.CancelStudioCommand.Execute(null);
        Assert.True(vm.DisplaySpace);
        Assert.Equal(0, backend.Calls);
    });

    [Fact]
    public Task Space_restart_and_switches_keep_the_custom_profile_and_unlocked_state() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var profile = SampleProfile(folder);
        ThemeStore.Commit(services, profile);
        var previous = services.Settings;
        var file = Path.Combine(services.DataDirectory, "settings.json");
        var path = ThemeStore.ProfilePath(services.DataDirectory, previous.CustomThemeId)!;
        var bytes = File.ReadAllBytes(path);
        using (var vm = ThemeModel(services))
        {
            vm.NavigateCommand.Execute("About");
            Assert.True(vm.UnlockSpace());
            Assert.True(vm.IsCustomTheme);
            Assert.True(vm.ActiveProfile.Matches(profile));
            vm.ChooseThemeCommand.Execute("Space");
        }
        var (again, _, secondBackend, _) = Fixture(folder);
        again.Settings = AppSettings.Load(file);
        Assert.Equal(previous with { SpaceUnlocked = true, Theme = "Space" }, again.Settings);
        using var reopened = ThemeModel(again);
        Assert.True(reopened.IsSpaceUnlocked);
        Assert.True(reopened.IsSpaceTheme);
        Assert.True(reopened.SavedTheme.Matches(profile));
        reopened.ChooseThemeCommand.Execute("System");
        reopened.ChooseThemeCommand.Execute("Custom");
        Assert.True(reopened.Studio!.Draft.Matches(profile));
        reopened.CancelStudioCommand.Execute(null);
        Assert.True(reopened.IsSystemTheme);
        Assert.Equal(previous with { SpaceUnlocked = true, Theme = "System" }, AppSettings.Load(file));
        Assert.Equal(bytes, File.ReadAllBytes(path));
        Assert.Equal(0, backend.Calls + secondBackend.Calls);
    });

    [Fact]
    public Task Space_studio_exit_preserves_the_draft_and_only_switches_after_a_decision() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var file = Path.Combine(services.DataDirectory, "settings.json");
        using var vm = ThemeModel(services);
        var window = new MainWindow { Width = 1100, Height = 780, DataContext = vm };
        window.Show();
        try
        {
            Button OpenPicker(PersonalizationStudio studio)
            {
                Click(window, Get<Button>(studio, "LeaveButton"));
                var menu = Get<StackPanel>(studio, "LeaveItems");
                var button = menu.Children.OfType<Button>().Single(b => Equals(b.CommandParameter, "Space"));
                if (button.IsVisible) button.BringIntoView();
                Flush(window);
                return button;
            }

            vm.CustomizeCommand.Execute(null);
            var locked = CurrentStudio(window);
            Assert.False(OpenPicker(locked).IsVisible);
            Get<Button>(locked, "LeaveButton").Flyout!.Hide();
            vm.CancelStudioCommand.Execute(null);
            Flush(window);
            vm.NavigateCommand.Execute("About");
            Assert.True(vm.UnlockSpace());
            vm.CustomizeCommand.Execute(null);
            var editor = CurrentStudio(window);
            var draft = vm.Studio!;
            draft.Change(draft.Draft with { BaseTheme = ThemeChoice.Dark });
            Click(window, OpenPicker(editor));
            Assert.True(vm.ShowUnsaved);
            Assert.True(vm.IsLightTheme);
            Assert.Equal("Light", AppSettings.Load(file).Theme);
            Click(window, Get<Button>(editor, "KeepButton"));
            Assert.Same(draft, vm.Studio);
            Assert.True(draft.Dirty);
            Click(window, OpenPicker(editor));
            Click(window, Get<Button>(editor, "DiscardButton"));
            Assert.True(vm.IsSpaceTheme);
            Assert.Null(vm.Studio);
            Assert.Null(AppSettings.Load(file).CustomThemeId);

            vm.ChooseThemeCommand.Execute("System");
            vm.CustomizeCommand.Execute(null);
            editor = CurrentStudio(window);
            vm.Studio!.Change(vm.Studio.Draft with { BaseTheme = ThemeChoice.Light });
            Click(window, OpenPicker(editor));
            Click(window, Get<Button>(editor, "SaveExitButton"));
            Assert.True(vm.DisplaySpace);
            var stored = AppSettings.Load(file);
            Assert.True(stored.SpaceUnlocked);
            Assert.Equal("Space", stored.Theme);
            var profile = ThemeStore.Read(services.DataDirectory, stored, out var recovered);
            Assert.False(recovered);
            Assert.Equal(ThemeChoice.Light, profile.BaseTheme);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task Space_unlocked_picker_still_works_in_a_relocated_theme_module() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var layout = LayoutOperations.Move(LayoutRegistry.Default, "theme", LayoutPage.Home, "clock");
        ThemeStore.Commit(services, ThemeProfile.Default with { Modules = layout });
        using var vm = ThemeModel(services);
        var window = new MainWindow { Width = 1120, Height = 800, DataContext = vm };
        window.Show();
        try
        {
            var board = Get<ModuleBoard>(window, "LiveBoard");
            Button Picker() => board.Find("theme")!.GetVisualDescendants().OfType<Button>()
                .Single(b => b.Name == "ChooseSpace");

            Flush(window);
            Assert.False(Picker().IsVisible);
            vm.NavigateCommand.Execute("About");
            Assert.True(vm.UnlockSpace());
            vm.NavigateCommand.Execute(MainViewModel.FilterAll);
            Flush(window);
            var tile = Picker();
            Assert.True(tile.IsEffectivelyVisible);
            tile.BringIntoView();
            Flush(window);
            Click(window, tile);
            Assert.True(vm.IsSpaceTheme);
            Assert.Equal(layout.ToArray(), vm.SavedTheme.Modules.ToArray());
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });

    [Fact]
    public Task Space_picker_is_hidden_until_unlocked_then_reflows_and_stays_clickable() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        using var vm = ThemeModel(services);
        var window = new MainWindow { Width = 1200, Height = 800, DataContext = vm };
        window.Show();
        try
        {
            var settings = Get<SettingsPage>(window, "Preferences");
            var system = Get<Button>(settings, "ChooseSystem");
            var custom = Get<Button>(settings, "ChooseCustom");
            var tile = Get<Button>(settings, "ChooseSpace");
            var menu = Get<ThemeOptions>(window, "ThemeMenu");
            var header = Get<Button>(window, "ThemeButton");
            var quick = Get<Button>(menu, "SpaceButton");
            vm.NavigateCommand.Execute("Settings");
            Flush(window);
            Assert.False(tile.IsVisible);
            var right = custom.TranslatePoint(new Point(custom.Bounds.Width, 0), window)!.Value.X;
            Click(window, header);
            Assert.False(quick.IsVisible);
            Click(window, Get<Button>(menu, "LightButton"));
            vm.NavigateCommand.Execute("About");
            Assert.True(vm.UnlockSpace());
            Assert.True(vm.UnlockSpace());
            vm.NavigateCommand.Execute("Settings");
            Flush(window);
            Assert.True(tile.IsEffectivelyVisible);
            Assert.InRange(Math.Abs(Centre(window, system).Y - Centre(window, tile).Y), 0, 1);
            var newRight = tile.TranslatePoint(new Point(tile.Bounds.Width, 0), window)!.Value.X;
            Assert.InRange(Math.Abs(newRight - right), 0, 2);
            Click(window, tile);
            Assert.True(vm.IsSpaceTheme);
            Assert.Contains("selected", tile.Classes);
            SpaceFrame(window, "space-picker-wide");
            Click(window, header);
            Assert.True(quick.IsEffectivelyVisible);
            Assert.Contains("selected", quick.Classes);
            var check = Assert.Single(menu.GetVisualDescendants().OfType<PathIcon>(),
                icon => icon.Classes.Contains("themeCheck") && icon.IsEffectivelyVisible);
            Assert.Same(quick, check.FindAncestorOfType<Button>());
            Assert.Contains(quick.GetVisualDescendants().OfType<TextBlock>(), t => t.Text == UiText.Get("ThemeSpace"));
            Click(window, Get<Button>(menu, "LightButton"));
            Click(window, header);
            Click(window, quick);
            Assert.True(vm.IsSpaceTheme);
            Assert.False(header.Flyout!.IsOpen);

            window.Width = 420;
            window.Height = 580;
            window.SetRenderScaling(1.5);
            Flush(window);
            tile.BringIntoView();
            Flush(window);
            Assert.True(Centre(window, custom).Y < Centre(window, tile).Y);
            Assert.True(tile.Bounds.Width > custom.Bounds.Width * 1.8);
            SpaceFrame(window, "space-picker-narrow");
            vm.ChooseThemeCommand.Execute("System");
            Click(window, tile);
            Assert.True(vm.IsSpaceTheme);
            Assert.Equal(0, backend.Calls);
        }
        finally { window.Close(); }
    });
}
