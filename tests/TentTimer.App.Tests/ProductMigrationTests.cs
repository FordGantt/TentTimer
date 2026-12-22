using System.Reflection;
using System.Text.Json;
using Avalonia;
using Avalonia.Controls;
using TentTimer.App.ViewModels;
using TentTimer.App.Views;
using TentTimer.Core;

namespace TentTimer.App.Tests;

public partial class WindowTests
{
    [Fact]
    public Task Entire_profile_moves_once_preserving_unknown_settings_legacy_records_and_checkpoints() =>
        session.Run(folder =>
        {
            var old = Directory.CreateDirectory(Path.Combine(folder, AppPaths.LegacyProductName)).FullName;
            var next = Path.Combine(folder, AppPaths.ProductName);
            var settings = Path.Combine(old, "settings.json");
            File.WriteAllText(settings, """{"ShutdownGraceSeconds":45,"DryRun":true,"Future":{"Enabled":false}}""");
            var plan = new Schedule { Action = PowerAction.Wake, Time = new(7, 0), WakePresetId = Guid.NewGuid() };
            new JsonScheduleStore(Path.Combine(old, "schedules.json")).Save([plan]);
            File.WriteAllText(Path.Combine(old, "nappilot.log"), "prior");
            string[] paths = ["history.json", "appearance/custom.json", "automation/presets.dat",
                "automation/runs/1.claim", "schedules.json.runs/test.json", "shutdown-audit/entry-old.json"];
            foreach (var path in paths)
            {
                var file = Path.Combine(old, path);
                Directory.CreateDirectory(Path.GetDirectoryName(file)!);
                File.WriteAllBytes(file, [1, 0, 255]);
            }
            var calls = 0;
            for (int i = 0; i < 2; ++i)
                ProductMigration.Migrate(old, next, (plans, log) =>
                {
                    Assert.Equal(plan.Id, Assert.Single(plans).Id);
                    Assert.Equal(plan.WakePresetId, plans[0].WakePresetId);
                    log.Write("migrated");
                    calls++;
                });

            Assert.Equal(1, calls);
            Assert.False(Directory.Exists(old));
            Assert.False(File.Exists(Path.Combine(next, ProductMigration.Pending)));
            Assert.StartsWith("prior", File.ReadAllText(Path.Combine(next, "tenttimer.log")));
            foreach (var path in paths) Assert.Equal(new byte[] { 1, 0, 255 }, File.ReadAllBytes(Path.Combine(next, path)));
            var migrated = Path.Combine(next, "settings.json");
            var parsed = AppSettings.Load(migrated);
            Assert.True(parsed.StartAtSignInDefaultApplied);
            Assert.True(parsed.DryRun);
            Assert.Equal(45, parsed.ReminderSeconds);
            using var json = JsonDocument.Parse(File.ReadAllBytes(migrated));
            Assert.False(json.RootElement.GetProperty("Future").GetProperty("Enabled").GetBoolean());
        });

    [Fact]
    public Task A_failed_registration_rolls_the_complete_profile_back_for_the_previous_binary() =>
        session.Run(folder =>
        {
            var old = Directory.CreateDirectory(Path.Combine(folder, "legacy")).FullName;
            var next = Path.Combine(folder, "next");
            File.WriteAllText(Path.Combine(old, "nappilot.log"), "keep");
            File.WriteAllText(Path.Combine(old, "settings.json"), """{"DryRun":true}""");
            Assert.Throws<InvalidOperationException>(() =>
                ProductMigration.Migrate(old, next, (_, _) => throw new InvalidOperationException()));
            Assert.False(Directory.Exists(next));
            Assert.Equal("keep", File.ReadAllText(Path.Combine(old, "nappilot.log")));
            Assert.Equal("""{"DryRun":true}""", File.ReadAllText(Path.Combine(old, "settings.json")));
            Assert.False(File.Exists(Path.Combine(old, ProductMigration.Pending)));
        });

    [Fact]
    public Task Two_existing_plan_directories_are_never_merged_or_overwritten() => session.Run(folder =>
    {
        var old = Directory.CreateDirectory(Path.Combine(folder, "legacy")).FullName;
        var next = Directory.CreateDirectory(Path.Combine(folder, "next")).FullName;
        File.WriteAllText(Path.Combine(old, "schedules.json"), "old");
        File.WriteAllText(Path.Combine(next, "schedules.json"), "new");
        Assert.Throws<IOException>(() => ProductMigration.Migrate(old, next, (_, _) => Assert.Fail()));
        Assert.Equal("old", File.ReadAllText(Path.Combine(old, "schedules.json")));
        Assert.Equal("new", File.ReadAllText(Path.Combine(next, "schedules.json")));
    });

    [Fact]
    public Task Interrupted_profile_move_resumes_registration_without_creating_a_second_profile() => session.Run(folder =>
    {
        var old = Path.Combine(folder, "previous");
        var next = Directory.CreateDirectory(Path.Combine(folder, "new")).FullName;
        File.WriteAllText(Path.Combine(next, ProductMigration.Pending), AppPaths.ProductName);
        File.WriteAllText(Path.Combine(next, "nappilot.log"), "previous");
        var count = 0;
        ProductMigration.Migrate(old, next, (_, _) => count++);
        ProductMigration.Migrate(old, next, (_, _) => count++);
        Assert.Equal(1, count);
        Assert.Equal("previous", File.ReadAllText(Path.Combine(next, "tenttimer.log")));
        Assert.False(Directory.Exists(old));
        Assert.False(File.Exists(Path.Combine(next, ProductMigration.Pending)));
    });

    [Fact]
    public Task Window_brand_and_localizations_follow_the_assembly_and_never_update_from_upstream() =>
        session.Run(folder =>
        {
            var (services, _, _, _) = Fixture(folder);
            using var vm = new MainViewModel(services, new Updater(services.Log));
            var main = new MainWindow { DataContext = vm };
            var child = new Window();
            try
            {
                main.Show();
                child.Show(main);
                Flush(main);
                Assert.NotNull(main.Icon);
                Assert.NotNull(child.Icon);
                Assert.Equal(AppPaths.ProductName, Application.Current!.Name);
                Assert.Equal(AppPaths.ProductName, main.Title);
                Assert.Equal(AppPaths.ProductName, typeof(AppInfo).Assembly.GetName().Name);
                Assert.Equal("FordGantt", AppInfo.Author);
                Assert.Equal("Author: FordGantt", vm.Author);
                Assert.Equal("TentTimer © 2026 FordGantt · MIT", vm.Copyright);
                Assert.Equal(AppInfo.Version, typeof(AppInfo).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()!.InformationalVersion);
                Assert.Null(AppInfo.ValidateRepository(AppInfo.AttributionPath));
                Assert.True(File.Exists(AppInfo.AttributionPath));
                Assert.True(File.Exists(Path.Combine(AppContext.BaseDirectory, "LICENSE.txt")));
                Assert.Null(AppInfo.ValidateRepository("https://github.com/example/TentTimer/subfolder"));
                Assert.Equal("https://github.com/example/TentTimer", AppInfo.ValidateRepository("https://github.com/example/TentTimer/"));
                foreach (var language in UiText.Languages.Where(l => !l.IsSystem))
                {
                    UiText.SetLanguage(language.Code);
                    Assert.Equal("v" + AppInfo.Version, vm.Version);
                    Assert.Equal(vm.Version, vm.ReleaseNumber);
                    Assert.DoesNotContain(UiText.Strings.Values, value => value.Contains(AppPaths.LegacyProductName, StringComparison.OrdinalIgnoreCase));
                }
            }
            finally { child.Close(); main.Close(); }
        });
}
