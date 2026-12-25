<p align="center">
  <img src="assets/icons/tenttimer.png" width="96" height="96" alt="TentTimer icon">
</p>
<h1 align="center">TentTimer</h1>
<p align="center">Schedule sleep and wake times on Windows and have your apps ready when you return.</p>
<p align="center">
  <a href="CHANGELOG.md"><img src="assets/badges/version.svg" alt="v1.0.2"></a>
  <a href="docs/installation.md"><img src="assets/badges/platform.svg" alt="Windows 11 x64"></a>
  <a href="LICENSE"><img src="assets/badges/license.svg" alt="MIT code license"></a>
</p>
<p align="center">
  <a href="README.md">简体中文</a> · English · <a href="#getting-started">Installation</a> · <a href="#wake-presets">Wake presets</a> · <a href="#build-from-source">Build</a>
</p>

Let a PC sleep through lunch, wake it before the afternoon session and open a project folder when you unlock it. Set up separate sleep and wake schedules, attach a preset to the wake schedule and check the results in History. TentTimer also schedules restarts and shutdowns.

![The All schedules view showing the next wake time and active and paused schedules](docs/screenshots/overview-en.png)

*Screenshots show the running Avalonia UI with a fixed clock and sample schedules in an isolated test session.*

## Getting started

**Windows 11 x64** · [Portable ZIP](https://github.com/FordGantt/TentTimer/releases/download/v1.0.2/TentTimer-v1.0.2-Windows-x64.zip) · [Installer](https://github.com/FordGantt/TentTimer/releases/download/v1.0.2/TentTimer-v1.0.2-Setup-x64.exe) · [Checksums](https://github.com/FordGantt/TentTimer/releases/download/v1.0.2/SHA256SUMS.txt) · [Release notes](https://github.com/FordGantt/TentTimer/releases/tag/v1.0.2)

Both packages include .NET and are unsigned. Review the [third-party terms](third_party/README.md) before use. You can also [build from source](#build-from-source).

**Upgrading?** Schedules, preset bindings and valid approvals carry over. [Review your wake presets](#faq) if you are upgrading to executable verification for the first time or importing an older preset.

**Moving the portable copy?** Exit TentTimer from the tray, move the entire folder, then open the top-level `TentTimer.exe` in its new location. TT checks the current user's existing TentTimer shortcuts, icons, sign-in entry and scheduled actions. It preserves paused tasks and leaves working copies in other locations alone.

1. **Choose one copy.** Extract the entire portable ZIP to a permanent location and keep `Resources` next to the top-level `TentTimer.exe`. Launch that executable. For an installed copy, run Setup and launch TentTimer from Start. Check the chosen file against `SHA256SUMS.txt` with `Get-FileHash -Algorithm SHA256`. A checksum alone does not identify the publisher.
2. **Try a paused schedule.** Select **New schedule**, turn off **Active**, choose **Wake**, set 08:00 on weekdays and save. Edit the entry to check the time and selected days.
3. **Check the machine before enabling it.** Go to **Settings → Power settings → Wake timers**. Leave TentTimer in the system tray to keep its schedule checks and backup timer running.

> [!IMPORTANT]
> A fresh Release profile executes real power requests by default. Enable **Simulation** before trying sleep, restart or shutdown. Schedules are still saved and registered with Windows in simulation. An active wake schedule can still wake the machine.

**Feedback and updates.** About links to the [project homepage](https://github.com/FordGantt/TentTimer) and [bug report form](https://github.com/FordGantt/TentTimer/issues/new?template=bug_report.yml). Remove private data before submitting an issue. Both portable and installed builds check stable releases from this project. Manage automatic downloads in Settings or About.

**Upgrading from NapPilot?** Quit the old tray app and back up `%APPDATA%\NapPilot`, any existing `%APPDATA%\TentTimer` profile and wallpaper originals. A normal launch from the default location checks whether migration is safe. It does not merge two active profiles. Check times, bindings and Task Scheduler targets after migration. See the [installation and migration guide in Chinese](docs/installation.md).

<details>
<summary>See a weekday wake schedule in dark mode</summary>

![New schedule editor set to 08:00 on weekdays](docs/screenshots/editor-en.png)

</details>

## Features

| Task | Controls |
| --- | --- |
| Plan power actions | Wake, sleep, restart or shut down once or on selected weekdays. Search, filter, pause, edit or delete entries. |
| Keep time to finish work | Configure the shutdown and restart countdown. Postpone or cancel a run. Optionally log visible applications before shutdown and review them at the next sign-in or wake. |
| Prepare a workspace | Order application launches, folder and web links, waits and window switches. Control timeouts and failure handling per step. |
| Repeat pointer actions | Grant access to a specific app for a limited recording session. Edit, preview or replay recorded steps and stop a run in progress. Keystrokes are excluded. |
| Personalize the window | Follow the system theme, choose light or dark, or open the custom editor. Pick a local wallpaper, move, resize and group modules, toggle grid snapping and preview changes before saving. |

### Wake presets

Automation starts disabled. Create a preset under **Advanced settings → Wake presets**, arrange steps and preview the order. Enable wake automation and the individual permissions your steps need. Open a wake schedule, choose **Wake presets**, bind the preset and save the schedule. By default the app looks for evidence that this schedule caused the wake.

During a locked, signed-in session, waits can proceed. Launching a program while locked requires explicit permission both in the automation settings and on that step. Interactive steps such as switching windows, opening a web page and replaying mouse input need an available desktop. Choose whether to wait for a normal Windows unlock, skip the step or stop. TentTimer cannot sign in or unlock Windows for you.

### Hardware limits

- Windows wake timers depend on the firmware, drivers, supported sleep states and current AC or battery policy. Results may differ between traditional sleep (S3), hibernation (S4) and Modern Standby (S0). **TentTimer cannot power on a fully shut down PC (S5).**
- Check `powercfg /a` for supported states, `powercfg /waketimers` before a scheduled wake and `powercfg /lastwake` after resuming. Some queries need elevation. A registered timer is no guarantee that the device will resume. [Microsoft powercfg reference](https://learn.microsoft.com/windows-hardware/design/device-experiences/powercfg-command-line-options)
- Subsequent schedules run on their own clocks. Leave enough time for unlock and automation. A shutdown or restart immediately following a wake can be individually authorized to retry once if Windows rejects the normal request because the session is locked. The retry also requires evidence of the scheduled wake. **Forcing applications to close can lose unsaved work.**

## Build from source

Use x64 Windows, PowerShell 7.4 or later and the .NET 10 SDK pinned in [global.json](global.json). NuGet access is needed for the first restore and dependency audit. Run the following from the project root to restore locked dependencies, build Release and run the tests.

```powershell
pwsh -NoProfile -File ./scripts/Build.ps1
```

To create both packages and their checksums in `artifacts/release/`, run the following instead. It includes the full build and tests.

```powershell
pwsh -NoProfile -File ./scripts/Pack-Release.ps1
```

See [Contributing](CONTRIBUTING.md) and the [release checklist](docs/release.md) for the project layout and review process.

## FAQ

**Why was a missed run skipped?** A stale power request is skipped to avoid an unexpected shutdown when you return. Recurring schedules continue on their next calendar occurrence. Review History and the next scheduled time.

**Upgrading to a build with executable verification?** Review imported or older presets, including recorded launch steps. Check the program and arguments, save each launch step again when prompted, then save the preset and enable only the permissions you need. Reapprove a program after an update or replacement. Windows Credential Manager stores a separate revision check. Restoring an older preset file cannot recover revoked permissions.

**Why did the computer wake without starting my preset?** Check the wake source, preset binding, permissions and automation history. The step may be waiting for an interactive session or may have timed out.

**Where does the portable version store my data?** The default location is `%APPDATA%\TentTimer`. Open the data folder from About, back up the full profile and keep the wallpaper originals. Windows protects presets for the current user. A copy may not decrypt on a different account or PC. [Security and privacy](SECURITY.md)

## Credits and license

**FordGantt** maintains this independent derivative of [NapPilot](https://github.com/ugurpm/NapPilot) by Ugur Parmak. Thanks to the upstream contributors and the teams behind Avalonia, .NET, CommunityToolkit and Velopack.

The code retains the [MIT license](LICENSE). Keep the original copyright and permission notices. FordGantt generated the application artwork using ChatGPT in chat mode. See [NOTICE](NOTICE) and [third-party notices](third_party/README.md) for separate rights and terms covering the artwork, fonts and bundled software.
