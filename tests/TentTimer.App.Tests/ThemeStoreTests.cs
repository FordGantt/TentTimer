using TentTimer.App.Personalization;
using TentTimer.App.ViewModels;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public void Existing_layouts_keep_the_advanced_shortcut_and_drop_the_removed_sidebar_item()
    {
        var frame = new CanvasBox(50, 10, 310, 90, 900);
        var saved = LayoutRegistry.Default.Select(slot => slot.Id == "advanced"
            ? slot with { Id = "parental", Page = LayoutPage.Home, Frame = frame, Hidden = true }
            : slot).Append(new ModuleSlot("nav.parent", LayoutPage.Navigation));
        var loaded = LayoutRegistry.Normalize(saved);
        Assert.DoesNotContain(loaded, s => s.Id is "parental" or "nav.parent");
        Assert.Equal(LayoutRegistry.All.Count, loaded.Length);
        var shortcut = Assert.Single(loaded, s => s.Id == "advanced");
        Assert.Equal(LayoutPage.Home, shortcut.Page);
        Assert.Equal(frame, shortcut.Frame);
        Assert.True(shortcut.Hidden);
        Assert.Equal(loaded.ToArray(), LayoutRegistry.Normalize(loaded).ToArray());
    }

    static MainViewModel ThemeModel(AppServices services) =>
        new(services, new Updater(services.Log));

    static ThemeProfile SampleProfile(string folder)
    {
        var slots = LayoutOperations.Move(LayoutRegistry.Default, "simulation", LayoutPage.Home, "clock");
        slots = LayoutOperations.Resize(slots, "clock", 2, 3);
        slots = LayoutOperations.Combine(slots, "quick.sleep", "quick.wake");
        slots = LayoutOperations.Hide(slots, "schedules");
        return new(ThemeChoice.Dark, new(Path.Combine(folder, "背景 1.webp"), WallpaperFit.Tile, .47, 9, .6), slots);
    }

    [Fact]
    public void Theme_slider_samples_form_one_step_and_cancel_preserves_redo()
    {
        var edit = new EditSession(ThemeProfile.Default);
        edit.SetModules([.. edit.Draft.Modules.Select(m => m with { })]);
        Assert.False(edit.Dirty);
        Assert.False(edit.CanUndo);

        edit.BeginGesture();
        foreach (var value in new[] { .1, .25, .5 })
        {
            edit.SetWallpaper(edit.Draft.Wallpaper with { Opacity = value });
            Assert.Equal(value, edit.Draft.Wallpaper.Opacity);
            Assert.True(edit.Dirty);
        }
        edit.EndGesture();
        edit.Undo();
        Assert.False(edit.Dirty);
        Assert.False(edit.CanUndo);
        Assert.True(edit.CanRedo);

        edit.BeginGesture();
        edit.SetWallpaper(edit.Draft.Wallpaper with { Blur = 22 });
        edit.EndGesture(cancel: true);
        Assert.False(edit.Dirty);
        Assert.True(edit.CanRedo);
        edit.Redo();
        Assert.Equal(ThemeProfile.Default.Wallpaper with { Opacity = .5 }, edit.Draft.Wallpaper);
        edit.Undo();
        edit.SetModules(LayoutOperations.Hide(edit.Draft.Modules, "clock"));
        Assert.False(edit.CanRedo);
        edit.ResetLayout();
        Assert.False(edit.Dirty);
        Assert.True(edit.CanUndo);
    }

    [Fact]
    public Task Theme_legacy_settings_and_first_discard_leave_disk_unchanged() => session.Run(folder =>
    {
        var (services, _, backend, _) = Fixture(folder);
        var file = Path.Combine(services.DataDirectory, "settings.json");
        const string legacy = """{"DryRun":true,"CheckForUpdates":false,"IdleThresholdSeconds":0}""";
        File.WriteAllText(file, legacy);
        services.Settings = AppSettings.Load(file);
        Assert.Null(services.Settings.CustomThemeId);
        using var vm = ThemeModel(services);
        Assert.True(vm.IsSystemTheme);
        Assert.False(vm.HasNotice);
        vm.ChooseThemeCommand.Execute("Custom");
        var edit = Assert.IsType<EditSession>(vm.Studio);
        Assert.True(vm.IsBlocked);
        edit.Change(SampleProfile(folder));
        Assert.True(vm.ActiveProfile.Matches(ThemeProfile.Default));
        Assert.Equal(legacy, File.ReadAllText(file));

        vm.CancelStudioCommand.Execute(null);
        Assert.True(vm.ShowUnsaved);
        vm.KeepEditingCommand.Execute(null);
        Assert.False(vm.ShowUnsaved);
        Assert.Same(edit, vm.Studio);
        edit.Undo();
        vm.CancelStudioCommand.Execute(null);
        Assert.False(vm.ShowUnsaved);
        Assert.Null(vm.Studio);

        vm.CustomizeCommand.Execute(null);
        vm.Studio!.Change(SampleProfile(folder));
        vm.NavigateCommand.Execute("About");
        Assert.True(vm.ShowUnsaved);
        Assert.False(vm.IsAbout);
        vm.DiscardStudioCommand.Execute(null);
        Assert.True(vm.IsAbout);
        Assert.False(vm.IsBlocked);
        Assert.True(vm.IsSystemTheme);
        Assert.True(vm.SavedTheme.Matches(ThemeProfile.Default));
        Assert.Equal(legacy, File.ReadAllText(file));
        Assert.False(Directory.Exists(Path.Combine(services.DataDirectory, "appearance")));
        Assert.Equal(0, backend.Calls);
    });

    [Fact]
    public Task Theme_commit_and_restart_preserve_tasks_history_and_power_preferences() => session.Run(folder =>
    {
        var (services, time, backend, login) = Fixture(folder);
        var file = Path.Combine(services.DataDirectory, "settings.json");
        var plans = Path.Combine(services.DataDirectory, "schedules.json");
        var history = Path.Combine(services.DataDirectory, "history.json");
        var original = services.Settings with
        {
            ReminderSeconds = 900, IdleThresholdSeconds = 0, PauseForActiveUse = true,
        };
        services.SaveSettings(original);
        Assert.Empty(services.Schedules.Save(new Schedule { Name = "休息", Action = PowerAction.Sleep, Time = new(20, 30) }));
        services.Schedules.Record(new RunRecord
        {
            Name = "休息", Action = PowerAction.Sleep, RanAt = time.GetUtcNow(), Outcome = RunOutcome.DryRun,
        });
        var planBytes = File.ReadAllBytes(plans);
        var historyBytes = File.ReadAllBytes(history);
        var calls = backend.Calls;
        var expected = SampleProfile(folder);
        using (var vm = ThemeModel(services))
        {
            vm.ChooseThemeCommand.Execute("Custom");
            var edit = Assert.IsType<EditSession>(vm.Studio);
            Assert.Equal(ThemeChoice.Light, edit.Draft.BaseTheme);
            edit.Change(expected);
            Assert.True(vm.IsLightTheme);
            Assert.Equal(original, AppSettings.Load(file));
            vm.NavigateCommand.Execute("Settings");
            Assert.True(vm.ShowUnsaved);
            vm.ApplyStudioCommand.Execute(null);
            Assert.True(vm.IsSettings);
            Assert.Null(vm.Studio);
            Assert.True(vm.ActiveProfile.Matches(expected));
            Assert.True(vm.IsCustomTheme);
        }

        var (reopened, _, secondBackend, _) = Fixture(folder);
        reopened.Settings = AppSettings.Load(file);
        Assert.NotNull(reopened.Settings.CustomThemeId);
        Assert.Equal(original with { Theme = "Custom", CustomThemeId = reopened.Settings.CustomThemeId }, reopened.Settings);
        using var restarted = ThemeModel(reopened);
        Assert.True(restarted.IsCustomTheme);
        Assert.True(restarted.ActiveProfile.Matches(expected));
        Assert.Equal(planBytes, File.ReadAllBytes(plans));
        Assert.Equal(historyBytes, File.ReadAllBytes(history));
        Assert.Equal(calls, backend.Calls);
        Assert.Equal(0, secondBackend.Calls);
        Assert.False(login.IsEnabled);
    });

    [Fact]
    public Task Theme_saved_revision_survives_discard_and_standard_themes_until_confirmed_reset() => session.Run(folder =>
    {
        var (services, _, _, _) = Fixture(folder);
        var original = SampleProfile(folder);
        ThemeStore.Commit(services, original);
        var saved = services.Settings;
        var file = Path.Combine(services.DataDirectory, "settings.json");
        using var vm = ThemeModel(services);
        vm.CustomizeCommand.Execute(null);
        var edit = Assert.IsType<EditSession>(vm.Studio);
        edit.ResetLayout();
        Assert.True(edit.Draft.Matches(original with { Modules = LayoutRegistry.Default }));
        edit.Reset();
        Assert.True(edit.Draft.Matches(ThemeProfile.Default));
        edit.Undo();
        Assert.Equal(original.Wallpaper, edit.Draft.Wallpaper);
        edit.Undo();
        Assert.False(edit.Dirty);
        edit.Redo();
        Assert.True(edit.Dirty);
        vm.ChooseThemeCommand.Execute("Light");
        Assert.True(vm.ShowUnsaved);
        Assert.True(vm.IsCustomTheme);
        vm.KeepEditingCommand.Execute(null);
        vm.CancelStudioCommand.Execute(null);
        vm.DiscardStudioCommand.Execute(null);
        Assert.True(vm.IsCustomTheme);
        Assert.True(vm.ActiveProfile.Matches(original));
        Assert.Equal(saved, AppSettings.Load(file));

        vm.ChooseThemeCommand.Execute("Light");
        Assert.Equal(saved with { Theme = "Light" }, AppSettings.Load(file));
        vm.ChooseThemeCommand.Execute("Custom");
        var resumed = Assert.IsType<EditSession>(vm.Studio);
        Assert.True(resumed.Draft.Matches(original));
        Assert.True(vm.IsLightTheme);
        resumed.Reset();
        Assert.True(vm.SavedTheme.Matches(original));
        vm.ApplyStudioCommand.Execute(null);
        Assert.True(vm.IsCustomTheme);
        var restored = ThemeStore.Read(services.DataDirectory, AppSettings.Load(file), out var recovered);
        Assert.False(recovered);
        Assert.True(restored.Matches(ThemeProfile.Default));
    });

    [Fact]
    public Task Theme_failed_settings_swap_keeps_revision_draft_and_pending_exit_safe() => session.Run(folder =>
    {
        var (services, _, _, _) = Fixture(folder);
        var original = SampleProfile(folder);
        ThemeStore.Commit(services, original);
        var saved = services.Settings;
        var file = Path.Combine(services.DataDirectory, "settings.json");
        var revision = ThemeStore.ProfilePath(services.DataDirectory, saved.CustomThemeId)!;
        var bytes = File.ReadAllBytes(revision);
        using var vm = ThemeModel(services);
        vm.CustomizeCommand.Execute(null);
        var edit = Assert.IsType<EditSession>(vm.Studio);
        edit.Reset();
        var exits = 0;
        vm.RequestExitStudio(() => exits++);
        Assert.True(vm.ShowUnsaved);
        // Fail the destination swap itself. Temporary names are intentionally unique per writer.
        if (OperatingSystem.IsWindows())
        {
            using var reader = File.Open(file, FileMode.Open, FileAccess.Read, FileShare.Read);
            vm.ApplyStudioCommand.Execute(null);
        }
        else
        {
            // Unix permits replacing an open file. Use a directory at the destination instead.
            var originalPath = file + ".original";
            File.Move(file, originalPath);
            var block = Directory.CreateDirectory(file);
            try { vm.ApplyStudioCommand.Execute(null); }
            finally
            {
                block.Delete();
                File.Move(originalPath, file);
            }
        }
        Assert.Empty(Directory.EnumerateFiles(services.DataDirectory, "settings.json.*.tmp"));
        Assert.False(vm.ShowUnsaved);
        Assert.False(string.IsNullOrWhiteSpace(vm.StudioError));
        Assert.Same(edit, vm.Studio);
        Assert.True(edit.Dirty);
        Assert.Equal(0, exits);
        Assert.True(vm.ActiveProfile.Matches(original));
        Assert.Equal(saved, services.Settings);
        Assert.Equal(saved, AppSettings.Load(file));
        Assert.Equal(bytes, File.ReadAllBytes(revision));
        Assert.Equal(revision, Assert.Single(Directory.GetFiles(Path.GetDirectoryName(revision)!)));

        vm.ApplyStudioCommand.Execute(null);
        Assert.Null(vm.Studio);
        Assert.Null(vm.StudioError);
        Assert.Equal(0, exits);
        Assert.NotEqual(saved.CustomThemeId, AppSettings.Load(file).CustomThemeId);
        Assert.True(vm.ActiveProfile.Matches(ThemeProfile.Default));
        Assert.False(File.Exists(revision));
    });

    [Fact]
    public Task Theme_invalid_reference_cannot_read_or_retire_arbitrary_files() => session.Run(folder =>
    {
        var (services, _, _, _) = Fixture(folder);
        var outside = Path.Combine(folder, "unrelated.json");
        File.WriteAllText(outside, "untouched");
        foreach (var id in new[] { outside, "../unrelated.json", @"..\..\unrelated", "file:///outside", "", null })
        {
            Assert.Null(ThemeStore.ProfilePath(services.DataDirectory, id));
            services.Settings = services.Settings with { Theme = "Custom", CustomThemeId = id };
            using var vm = ThemeModel(services);
            Assert.True(vm.IsSystemTheme);
            Assert.True(vm.HasNotice);
            Assert.True(vm.ActiveProfile.Matches(ThemeProfile.Default));
        }
        services.Settings = services.Settings with { CustomThemeId = outside };
        ThemeStore.Commit(services, SampleProfile(folder));
        Assert.Equal("untouched", File.ReadAllText(outside));
    });

    [Theory]
    [InlineData("[]")]
    [InlineData("{}")]
    [InlineData("12")]
    public Task Theme_invalid_id_type_does_not_discard_other_settings(string invalid) => session.Run(folder =>
    {
        var invalidThemeFile = Path.Combine(folder, "wrong-type.json");
        File.WriteAllText(invalidThemeFile, $$"""
            {"Theme":{{invalid}},"DryRun":true,"CheckForUpdates":false,"ParentalModeEnabled":true}
            """);
        var fallback = AppSettings.Load(invalidThemeFile);
        Assert.Equal("System", fallback.Theme);
        Assert.True(fallback.DryRun);
        Assert.False(fallback.CheckForUpdates);
        var (services, _, _, _) = Fixture(folder);
        var file = Path.Combine(services.DataDirectory, "settings.json");
        var json = $$"""
            {"Theme":"Custom","CustomThemeId":{{invalid}},"DryRun":true,"CheckForUpdates":false,
             "ParentalModeEnabled":true,"IdleThresholdSeconds":17,"ShutdownGraceSeconds":308}
            """;
        File.WriteAllText(file, json);
        services.Settings = AppSettings.Load(file);
        Assert.Null(services.Settings.CustomThemeId);
        Assert.True(services.Settings.DryRun);
        Assert.Equal(17, services.Settings.IdleThresholdSeconds);
        Assert.Equal(308, services.Settings.ReminderSeconds);
        using var vm = ThemeModel(services);
        Assert.True(vm.IsSystemTheme);
        Assert.Equal(json, File.ReadAllText(file));
    });

    [Fact]
    public Task Theme_missing_corrupt_or_unsupported_revision_is_ignored_without_rewriting() => session.Run(folder =>
    {
        var (services, _, _, _) = Fixture(folder);
        var id = Guid.NewGuid().ToString("N");
        services.Settings = services.Settings with { Theme = "Custom", CustomThemeId = id };
        var path = ThemeStore.ProfilePath(services.DataDirectory, id)!;
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        const string valid = """
            {"Version":1,"Profile":{"BaseTheme":"Dark","Wallpaper":{"Fit":"Tile","Blur":88,"Opacity":-1},
             "Modules":[{"Id":"clock","Page":"Home","Size":9,"Span":-1,"Hidden":true}]}}
            """;
        foreach (var text in new[]
        {
            null, "", "{broken", "null", """{"Version":1,"Profile":null}""",
            valid.Replace("\"Version\":1", "\"Version\":2"),
            valid.Replace("\"Tile\"", "\"Unknown\""), valid.PadRight(256 * 1024 + 1),
        })
        {
            if (text is not null) File.WriteAllText(path, text);
            using var vm = ThemeModel(services);
            Assert.True(vm.IsSystemTheme);
            Assert.True(vm.HasNotice);
            Assert.True(vm.SavedTheme.Matches(ThemeProfile.Default));
            Assert.Equal(text, File.Exists(path) ? File.ReadAllText(path) : null);
        }
        File.WriteAllText(path, valid);
        var repaired = ThemeStore.Read(services.DataDirectory, services.Settings, out var recovered);
        Assert.False(recovered);
        Assert.Equal(ThemeChoice.Dark, repaired.BaseTheme);
        Assert.Equal(WallpaperFit.Tile, repaired.Wallpaper.Fit);
        Assert.Equal(32d, repaired.Wallpaper.Blur);
        Assert.Equal(0d, repaired.Wallpaper.Opacity);
        Assert.Equal(LayoutRegistry.Default.Length, repaired.Modules.Length);
        Assert.Equal(new ModuleSlot("clock", LayoutPage.Home, Span: 1, Size: 3, Hidden: true), repaired.Modules[0]);
    });

    [Fact]
    public Task Theme_cannot_commit_a_path_that_would_fail_reload() => session.Run(folder =>
    {
        var (services, _, _, _) = Fixture(folder);
        var original = SampleProfile(folder);
        ThemeStore.Commit(services, original);
        var saved = services.Settings;
        var invalid = original with { Wallpaper = new(new string('x', 32768)) };
        Assert.ThrowsAny<IOException>(() => ThemeStore.Commit(services, invalid));
        Assert.Equal(saved, services.Settings);
        var onDisk = AppSettings.Load(Path.Combine(services.DataDirectory, "settings.json"));
        Assert.Equal(saved, onDisk);
        Assert.True(ThemeStore.Read(services.DataDirectory, onDisk, out var recovered).Matches(original));
        Assert.False(recovered);
    });
}
