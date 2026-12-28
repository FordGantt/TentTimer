<div align="center">

<img src="assets/icons/tenttimer.png" width="88" height="88" alt="TentTimer icon">

# TentTimer

**Wake your PC on schedule and get your apps ready.**

A local scheduler for Windows 11. Plan sleep, wake, restart and shutdown, then choose what runs after a wake.

[![Latest version v1.0.2](assets/badges/version.svg)][latest] [![Windows 11 x64](assets/badges/platform.svg)](#download-and-first-run) [![MIT license for code](assets/badges/license.svg)](LICENSE) [![14 interface languages](assets/badges/languages.svg)](#languages-and-personalization)

**[Portable ZIP][zip] · [Installer EXE][setup] · [All releases][releases]**

[简体中文](README.md)　·　**English**

</div>

![TentTimer showing a 07:30 wake, a weekday lunch break, an afternoon wake and a paused end-of-day shutdown](docs/screenshots/overview-en.png)

[Get started](#download-and-first-run) · [Features](#find-a-feature) · [Advanced settings](#advanced-settings) · [Examples](#four-worked-examples) · [Comparison](#compare-tools) · [FAQ](#frequently-asked-questions) · [Development](#development-and-feedback)

## Find a feature

Put your PC to sleep at lunch and wake it before you get back. If you’re still working when the evening shutdown reminder appears, take another half hour. The next morning, check which apps were open when the shutdown request went out.

TentTimer (TT) separates **when to wake** from **what to do next**. A simple shutdown takes one schedule. If you open the same tools every morning, save those steps as a preset and reuse it across wake schedules. Your schedules and records stay on your PC. No account is required.

| I want to… | Start here |
| --- | --- |
| Set a date or repeat days, search, pause or edit a schedule | [Schedules and history](#schedules-and-history) |
| Change the countdown or idle threshold, cancel or postpone | [Reminders and cancellation](#reminders-and-cancellation) |
| Check whether this PC can wake and inspect the next timer | [Scheduled wake](#scheduled-wake) |
| See which apps were running and get a reminder at sign-in or resume | [App checks and shutdown logs](#app-checks-and-shutdown-logs) |
| Open apps, documents and websites, wait for windows or switch to them | [Wake presets](#wake-presets) |
| Run approved steps while locked and resume others after unlock | [Locked sessions and approvals](#locked-sessions-and-approvals) |
| Record mouse actions, test steps, play them back or investigate a failure | [Recording and playback](#recording-and-playback) · [Logs](#execution-history-and-data) |
| Change the language, wallpaper or layout, manage startup and updates | [Personalization](#languages-and-personalization) · [System tray](#system-tray-and-updates) |

## Download and first run

Use **Windows 11 x64**. The packages include the required .NET runtime. Pick one distribution per Windows account. Both use the same data folder by default.

**December 28, 2026** — The fix for shutdown and restart while locked keeps version v1.0.2. If you already have an earlier build of v1.0.2, back up your data, quit TT and download the updated package manually. The updater only offers newer versions.

| Download | How to use it |
| --- | --- |
| [Portable ZIP][zip] | Extract everything to a writable folder you plan to keep. Read `README.txt` and run `TentTimer.exe` next to it. Keep the entire `Resources` folder. |
| [Installer EXE][setup] | Run the installer, follow the prompts and open TentTimer from Start. |
| [SHA256SUMS.txt][sums] | Compare the matching entry with PowerShell’s `Get-FileHash` output. Current downloads are unsigned. A matching hash checks file contents only. |

The updater uses the `.nupkg` and `releases.win-x64.json` files. See [requirements, bundled licenses and migration](docs/installation.md) before installing.

> [!IMPORTANT]
> **A fresh release installation performs real power actions by default.** For your first trial, enable **Settings → Power settings → Simulation**. TT logs requests and preset steps without shutting down, restarting, sleeping, launching apps or playing back actions. It still registers Windows tasks, so **a wake timer can still wake the computer**. Actions you perform yourself while recording are real.

**Try a schedule without interrupting your work**

1. With Simulation on, choose **New schedule → Shut down → Once on a date**. Pick a date and time a few minutes from now, check the preview and choose **Add schedule**.
2. Verify the time under **Upcoming**. When prompted, postpone, choose **Cancel for today**, or choose **Shut down now** while still in Simulation to see the simulated result.
3. Find the result in **History**. Before switching Simulation off, pause or delete any outstanding test schedules, especially ones you postponed.

## Schedules and history

Choose **New schedule** or press `Ctrl+N`. Select **Wake**, **Sleep**, **Restart** or **Shut down**. Leave the name blank to use the action name. Turn off **Active** in the top right to save a paused schedule.

- **Time** — Type a local 24-hour time or use an **At** shortcut. **In** sets a one-time schedule 5, 15 or 30 minutes, or 1 or 2 hours ahead and fills in the date.
- **Date** — **Once on a date** requires a future date and time. **Repeat on days** lets you choose every day, weekdays, weekends or individual days. Weekdays always mean Monday to Friday, without holiday adjustments.
- **Save and edit** — Check the next run, then choose **Add schedule**, **Save changes** or `Ctrl+S`. Use the pencil to edit, the switch to pause or resume, and the trash icon to delete. Click outside the panel, use × or **Cancel**, or press `Esc` to close. TT asks before discarding changes.
- **Find a run** — **All schedules** shows the clock and next action. Switch to **Upcoming** or **History**, press `Ctrl+K` to search by name, or filter by action. History keeps up to 500 entries. Delete individual entries or use **Clear past**. **Clearing also removes finished one-time schedules** and can affect retries that rely on recent wake records.

<details>
<summary>See a weekday wake schedule in the dark theme</summary>

![Creating an 08:00 weekday wake schedule with the Wake presets button above the time picker](docs/screenshots/editor-en.png)

</details>

### Reminders and cancellation

Open **Settings → Power settings**. **The scheduled time starts the warning.** With a 60-second countdown, a 23:00 shutdown typically reaches Windows around 23:01 if it isn’t postponed.

| Setting or choice | What happens |
| --- | --- |
| Shutdown or restart countdown (seconds) | Defaults to 60, adjustable from 0 to 600. Zero skips the regular warning. The active-use check still applies. |
| Ask when active / Idle threshold (seconds) | On by default. Input within the last 120 seconds counts as active unless you change the threshold. Active users see the existing countdown, or a two-minute prompt for sleep or when the regular warning is off. |
| Proceed now, Postpone, Cancel for today | Run the current action, postpone by 10 minutes, 30 minutes or 1 hour, or skip this occurrence. Future repeats stay scheduled. |
| No response | TT checks again at the end of a regular countdown. If it detected activity or you opened the duration picker without choosing a delay, it postpones by 10 minutes. |

For **shutdown and restart**, TT skips input detection when Windows confirms the session is locked. The regular countdown still applies. Unlocking during that countdown defers automatic execution. After three consecutive automatic delays, TT skips just this occurrence if another delay is needed. Choosing a delay yourself resets the count.

<details>
<summary>What happens if shutdown or restart follows a wake while Windows is locked?</summary>

When a shutdown or restart follows a wake by less than 24 hours with no enabled power action in between, TT asks how to handle a locked PC each time you save that schedule. This works across midnight. **Each schedule and action needs its own approval.**

- Choose **Normal only** to keep ordinary requests or revoke previous consent. **Cancel** returns to the draft.
- Even with forced shutdown or restart allowed, TT tries the normal request first. It retries once in your session only if Windows refuses because it is locked (1271), the session is still locked, consent remains valid, and both history and system evidence confirm the scheduled wake. **Forcing apps closed can lose unsaved work.** Windows may still refuse.
- Schedules run independently. Shutdown and restart do not wait for a preset to finish. Leave enough time to unlock, run the steps and save your work. [Conditions and revocation](docs/usage.md#锁屏时的关机和重启)

</details>

## Scheduled wake

**TT can request a resume from supported sleep or hibernation states. It cannot power on a fully shut down PC.** Only a Wake schedule asks Windows to wake the computer. Schedule a separate wake before a shutdown or restart that would otherwise occur during sleep.

1. Stay signed in to the Windows account that owns the schedule. Keep TT in the tray and use AC power if possible. In your active power plan, check **Sleep → Allow wake timers** for both battery and plugged-in use. “Important wake timers only” can block TT. Some devices hide this option.
2. Save an enabled Wake schedule. Open **Settings → Power settings → Wake timers** to check the next time, registration, available timer evidence and backup request. Acknowledging the introduction stops automatic repeats. You can reopen it, and actual problems still appear.
3. Windows Task Scheduler handles the primary request. TT maintains a backup timer while running. Registration cannot guarantee a hardware wake. **The display can stay dark even after the PC has resumed.** Check History and Windows logs. [Microsoft’s wake task documentation][wake]

| State | What to expect |
| --- | --- |
| Traditional sleep (S3) | TT requests S3 first where supported. Firmware and power policy still determine whether timed wake works. |
| Modern Standby (S0) | On devices with Modern Standby and no S3, **Use Windows sleep (S0 Modern Standby)** lets Windows choose the actual sleep state. |
| Hibernation (S4) | When S3 is unavailable and native sleep is off, TT requests hibernation. Windows must have hibernation enabled and the device must support timed resume from S4. |
| Full shutdown (S5) | Requires a separate power-on mechanism, such as a firmware alarm. Test wake from sleep or hibernation instead. |

<details>
<summary>Why did TT hibernate, cancel sleep or skip a run?</summary>

On Modern Standby devices with hibernation and no S3, the tray app may also request hibernation on a display-off or sleep notification if native sleep is off, Simulation is off and a wake is pending. When TT requests sleep with a wake pending, it checks registration and timers. It cancels sleep if the wake is less than 45 seconds away or a required check fails.

TT checks registrations and tries to restore missing or stale ones. It respects tasks disabled in Windows. Expired runs are skipped and repeat schedules continue on their calendar. A confirmed late resume won’t trigger a missed preset as a successful timed wake. See [Windows power states][states] and the [FAQ](#frequently-asked-questions).

</details>

## Advanced settings

Open **Advanced settings** in the sidebar. Use **Before shutdown**, **Wake presets** or **Action recording** at the top to jump to a section. **These features are off by default.** You can schedule power actions without enabling them. If a control is disabled, check the nearby prerequisite.

### App checks and shutdown logs

To see what was still open last night, enable **Check running apps before shutdown**. TT checks apps with visible windows just before a scheduled shutdown or restart request. A cancelled action does not produce a real app check. Simulation only records a simulated request.

<details>
<summary>Ignore apps, set sign-in and resume reminders, or find and delete a record</summary>

1. **Ignored apps** — Enter comma-separated process names such as `chrome.exe, Code.exe` and choose **Save**. Up to 200 are allowed. Save an empty list to clear it. Ignoring an app excludes it from the record without closing it.
2. **Logs and reminders** — **Show a reminder at next sign-in** works when TT starts after you sign back in. Enable startup at sign-in under **Settings → Startup** for an automatic reminder. **Show a reminder on resume** needs TT running in the tray. Either can be disabled separately. The same record appears only once across both triggers, after unlock. Disabling app checks also disables both reminders.
3. **Days to keep logs** — Defaults to 30. Enter 1–365 and choose **Save**. TT keeps up to 500 records. A shorter period removes expired entries immediately.
4. **Details** — Select **View details** in the **Last shutdown record** reminder, or open **Shutdown logs**. Filter by app or process name and date, reset filters, page through results, expand a record or delete it. **Clear shutdown logs** includes records hidden by filters. Your schedules stay intact.

Each record shows the associated schedule and action, scheduled and detection times, app names, processes, available icons and status such as running, minimized or not responding. TT lists up to 128 apps. It skips window titles and contents. Access restrictions can make the list incomplete. **Windows accepted the request** confirms delivery only. Check system records if the final result is unknown.

</details>

### Wake presets

Each Wake schedule can have one linked preset. Multiple schedules can share it. **Saving a preset stores the steps. To schedule them, link it and save the schedule too.**

| Under Advanced settings → Wake presets | When to use it |
| --- | --- |
| Enable wake automation | Master switch. Turning it off keeps presets editable but revokes the permissions for launching apps, accepting other wake sources, running while locked, recording and playback. Review them before using automation again. |
| Wake presets / Automation history | Manage presets or inspect individual runs. The preset count is independent of the number of linked schedules. |
| Allow launching apps | Lets presets open apps, files, folders and websites. Use trusted targets only. |
| Also run if already awake or wake source is unknown | By default the linked schedule must be the confirmed wake source. This option also permits an already awake PC, an unknown source or a different wake source. The schedule still has to fire on time. Signing in or unlocking alone never starts a new run. |
| Wake authentication | Review the warning to allow per-step approval for launching apps while locked. **While Windows is locked** counts enabled steps that can run in the background, need the desktop or lack permission. |
| Maximum wait for unlock | Choose 1, 3, 5, 10, 15 or 20 minutes for each interactive step. The default is 5 minutes. The entire preset has a 30-minute execution limit. |

<details>
<summary>Walkthrough · Create steps, link a schedule, edit or remove a preset</summary>

![Wake automation and app launch enabled, with steps grouped by locked-session requirements](docs/screenshots/advanced-en.png)

1. Open **Wake presets → New preset**. Give it a unique name, such as “Morning reading”. You can keep up to 64 presets of 1–200 steps, with names up to 80 characters.
2. Select **Add step** and choose an action. Use **Save step** for each item in the table below. Delays are separate steps you can move.
3. Drag the six-dot handle or use the up and down arrows to reorder. Use the switch to disable a step temporarily, the pencil to edit, the two-page icon to duplicate or the trash icon to remove it. Keep at least one step enabled to run the preset.
4. Choose **Preview steps** to check order and permissions, then **Save preset**. Return to **All presets** to edit it. Shared presets affect subsequent runs of every linked schedule.
5. In a new or existing schedule, choose **Wake → Wake presets** and select **Link to schedule** for your preset. You can also create a preset here. After saving it, verify its name in the panel. **Save the schedule**.
6. To unlink, select **Wake presets → No preset** and save the schedule. Unlink every schedule before using the trash icon and confirming deletion in the preset list.

| Step | What to enter or check |
| --- | --- |
| Launch app | Browse to a local `.exe`. Put only the app’s supported arguments in the separate arguments field. Avoid full command lines in Target and never include credentials or tokens. |
| Open file / Open folder | Pick a local file or directory. Files use their associated app. See the [allowed document, image and media extensions](src/TentTimer.Core/Automation/WakePreset.cs). |
| Open website | Enter a complete `https://` or `http://` URL without embedded credentials. |
| Delay | Enter 1–300,000 milliseconds. For example, `5000` waits five seconds. A fixed delay cannot confirm that an app is ready. |
| Wait for app window | Pick the app’s `.exe` to wait for a ready window. Useful when startup time varies. |
| Switch to app window | Pick the app’s `.exe` to bring its window forward before recorded mouse steps. |

**Timeouts and failures.** The default step timeout is 30 seconds, adjustable from 1 to 300. **On failure** offers **Stop preset**, **Skip and continue** or **Retry once, stop on timeout**. TT stops if authorization changes, the target becomes unsafe or an action may already have reached the app. A successful launch request does not confirm completion of work inside the app.

![Morning reading opens the project page, waits 5000 milliseconds, then opens the releases page](docs/screenshots/presets-en.png)

</details>

### Locked sessions and approvals

| Windows state | What can run |
| --- | --- |
| Signed out or session unavailable | Don’t rely on interactive tasks starting. Sign in to the account that created the schedule. TT never saves a Windows password or signs in or unlocks Windows for you. |
| Signed in, desktop locked | Delay steps can run. For an app that needs no desktop interaction, enable wake automation, app launching and **Wake authentication**, then check **Allow this app to start while locked** in that specific Launch app step. |
| Desktop unlocked | Permitted file, folder, website, window and mouse actions can resume. Steps stay in order. Put independent background work first. |

Under **If desktop is locked**, choose **Wait for unlock**, **Skip step** or **Stop**. If you choose to wait, unlock normally within the time limit and TT continues at that step. A program that starts while locked may still need you to click a button or sign in later.

<details>
<summary>Review permissions after an upgrade, a path change or restoring an older profile</summary>

Prefer local executables writable only by you and the system. Avoid shortcuts and shared locations. TT rejects some system tools, command interpreters and unsafe targets.

1. Open each preset flagged for review. Edit every enabled **Launch app** step, including recorded launches. Check the file, its origin and its arguments.
2. If TT warns about a replacement or a location writable by **Authenticated Users**, review the risk before choosing **Save step** again. Recheck locked-session approval after editing targets or arguments. TT rechecks executable identity and approved shared access. It cannot verify every script or dependency another user may have changed.
3. Save the entire preset, enable only the permissions you need and check its links. The master switch alone does not clear the review flag. [Upgrade and approval details](docs/usage.md#升级后重新授权)

</details>

### Recording and playback

**Recording and scheduled playback have separate permissions.** Under **Advanced settings → Action recording**, **Allow recording chosen apps** lets you initiate a recording. Turn on **Automatic playback** separately for scheduled mouse steps.

<details>
<summary>Choose apps, record, edit, test and stop playback</summary>

1. Enable wake automation. Use **Action recording → Start recording** for a new draft, or **Start recording** inside an existing preset to append steps.
2. Open the target apps, select **Refresh** and choose the windows you authorize. With app launching allowed and Simulation off, you can also **Select an app to launch**. Recording will actually start it. Remove a mistaken selection before starting. Choose 1, 2 or 5 minutes. Recording stops at 90 actions.
3. Keep the floating controls visible and work in an approved foreground window. TT can capture left, right and double clicks, drags, wheel movements and timing, adding launch, window-wait and window-switch steps as needed. Pause, resume, stop or cancel from the toolbar.
4. Stop to inspect the generated steps. Remove unwanted actions, adjust timing or reorder them. Mouse steps let you edit relative window coordinates, drag endpoint and duration, or wheel delta. **Save preset** and link it to a Wake schedule.
5. Use **Preview steps** to check order and permissions first. To verify the result, save your work, unlock the desktop, uncover the target window and choose **Test step** or **Play all**. With Simulation off, confirming a test performs the draft’s actions. **Stop now** cancels remaining work without closing apps already started.

TT does not record keystrokes. It skips text inputs, web page content and controls it cannot safely identify. **Close password, payment and authentication screens first.** Your own clicks really affect the app. Playback checks the app, window and recognizable controls. Test a single step after changing layouts, monitors, resolution or DPI. If several targets match or controls moved or changed, close extra windows, uncover the target or record again.

</details>

### Execution history and data

| Where to look | What it tells you |
| --- | --- |
| History | Did the power schedule fire, get postponed, get cancelled, expire or fail? Was the wake source confirmed? |
| Advanced settings → Shutdown logs | Which apps were visible? Did Windows accept the shutdown or restart request? |
| Advanced settings → Automation history | Which steps completed, were skipped or timed out, stopped or lacked permission in the last 100 runs or previews? **Clear automation history** preserves presets, schedules and duplicate protection. |

If several schedules call the same preset at the same time, TT runs it once. A scheduled run may wait up to two minutes for another preset to release the desktop. After an interruption, check the last recorded step and what actually happened in the target app before trying again.

Use **About → Open data folder**. Both editions default to `%APPDATA%\TentTimer`. Look for `schedules.json` and `history.json`, app checks under `shutdown-audit\`, presets in `automation\presets.dat`, execution records in `automation\runs\` and diagnostics in `tenttimer.log`.

Windows DPAPI protects preset contents for the current user. Automation execution logs omit target paths, URLs, arguments and click content. **Other logs and settings may still contain personal data.** Never publish the entire data folder. Back up original wallpapers separately. Restoring data does not restore revoked permissions. [Backup and migration](docs/installation.md#数据位置与备份)

## Four worked examples

Try one example at a time. Save your work, check for conflicting schedules and turn off Simulation when you want real actions. For wake examples, follow [Scheduled wake](#scheduled-wake), stay signed in and put the PC into a supported sleep or hibernation state.

<details>
<summary><strong>Wake at 07:30 every day and open an app</strong></summary>

1. In **Advanced settings**, turn on **Enable wake automation** and **Allow launching apps**. Select **Wake presets → New preset** and name it “Morning startup”.
2. Choose **Add step → Launch app**, browse to a trusted local `.exe` and leave arguments blank unless needed. Keep **Wait for unlock** for interactive apps. Save the step, preview the preset and save it.
3. Create a **Wake** schedule at 07:30. Select **Repeat on days → Every day**, link “Morning startup” under **Wake presets**, save the schedule and check its next run.
4. After TT confirms the scheduled wake, unlock within the wait period to launch the app. If it can run unattended, review [Locked sessions and approvals](#locked-sessions-and-approvals) first. Check the launch step in **Automation history** in the morning.

</details>

<details>
<summary><strong>Start a shutdown countdown at 23:00 and see which apps were still open at next sign-in</strong></summary>

1. Under **Settings → Power settings**, set the countdown to 60 seconds and enable **Ask when active**. Turn on startup at sign-in under **Startup**.
2. In **Advanced settings**, enable **Check running apps before shutdown**, save any app exclusions and turn on **Show a reminder at next sign-in**. Keep the 30-day retention period.
3. Create a **Shut down** schedule at 23:00. Select **Repeat on days → Every day** and save. No preset is needed. If asked about a locked desktop, start with **Normal only**.
4. Leave the PC running. Unless you cancel or postpone, TT checks apps and requests shutdown when the countdown ends. At next sign-in, select **View details** in the reminder. If Windows refused the request while locked, check **Shutdown logs** for the result.

</details>

<details>
<summary><strong>Resume after lunch on weekdays and wake later on weekend mornings</strong></summary>

1. Create a **Sleep** schedule at 12:20. Select **Repeat on days → Weekdays** and save.
2. Create a **Wake** schedule at 13:20, also on **Weekdays**. Select **No preset** and save.
3. Add a separate **Wake** schedule for 09:30 on **Weekends** only. Check that no daily schedule conflicts with either wake.
4. The first two schedules handle Monday through Friday. On weekends, only the morning wake applies, so put the PC to sleep or hibernate it the night before. For public holidays, pause schedules and use one-time exceptions.

</details>

<details>
<summary><strong>Open two websites five seconds apart at 08:00 on weekdays</strong></summary>

1. Enable wake automation and app launching. Create “Morning reading”. Save three steps in order — **Open website** with `https://github.com/FordGantt/TentTimer`, **Delay** with `5000` milliseconds, then **Open website** with `https://github.com/FordGantt/TentTimer/releases`.
2. Select **Wait for unlock** for both websites. Choose **Stop preset** for the first step so TT stops if the request fails. Review the order, preview the steps and save the preset.
3. Create a weekday **Wake** schedule at 08:00. Link “Morning reading” and save. Unlock within the wait period. The default browser receives the first address, then the second about five seconds later.
4. Check the run history. The delay only spaces out the requests. For a local app you need to interact with, try **Launch app → Wait for app window → Switch to app window** with the same executable in all three steps.

</details>

## Languages and personalization

Use the globe at the top of the window or open **Settings → Appearance → Language**. Choose from **14 interface languages**. Changes apply immediately and are saved. **System default** is a separate choice. It matches the system display language at startup and falls back to English.

| Language | Menu label | Language | Menu label |
| --- | --- | --- | --- |
| Simplified Chinese | 简体中文 | Traditional Chinese | 繁體中文 |
| English | English | Japanese | 日本語 |
| Korean | 한국어 | French | Français |
| German | Deutsch | Spanish | Español |
| Brazilian Portuguese | Português (Brasil) | Italian | Italiano |
| Russian | Русский | Turkish | Türkçe |
| Hindi | हिन्दी | Arabic | العربية |

Under **Settings → Appearance → Theme**, follow Windows, choose light or dark, or select **Custom**. Edit the layout in the same window. Only **Apply and save** changes the active layout.

<details>
<summary>Change the wallpaper, move modules or bring back a hidden item</summary>

![Editing the clock on the home page with position, size, density and grid snapping in the floating panel](docs/screenshots/appearance-en.png)

- **Wallpaper** — Select, replace or remove a local PNG, JPG, JPEG or WebP. Choose fill, fit, stretch, center or tile and adjust opacity, blur and overlay strength. Try **Show wallpaper only** to check the crop. Keep the original image. If it becomes unavailable, TT uses its default background.
- **Pages and modules** — Edit the home page, Upcoming, History, Settings, About, navigation or the schedule editor. In **Auto arrange**, reorder and resize items by dragging or adjusting their width and size. Use **Group with next** or **Ungroup item** where supported. Some modules can move between pages.
- **Free layout** — Drag modules, resize from an edge or corner, or type coordinates and dimensions. Adjust content density and turn grid snapping on or off. Available space and contents constrain dimensions. Hold `Shift` and drag onto a compatible module to group them.
- **Library** — Hiding a module preserves schedules and data. Bring it back from the library. Settings stays accessible.
- **Preview and save** — Drag the floating panel or press `F4` to collapse or expand it. `Ctrl+Z` undoes, `Ctrl+Y` redoes and `Ctrl+S` applies and saves. Save after restoring defaults too. You can discard unsaved changes when leaving.

</details>

## System tray and updates

- **Startup and exit** — Check **Settings → Startup → Start TentTimer in the tray when I sign in**. Closing the main window leaves TT in the tray. Right-click to open it, sleep now or quit. **Quitting stops the backup wake timer. Windows can still run registered tasks.** Pause schedules in the list to disable them.
- **Moving the portable app** — Between runs, quit from the tray, move the entire folder and run the top-level `TentTimer.exe` in its new location. TT tries to repair broken shortcuts, icons, startup entries and task paths it can identify as its own. It leaves other working copies alone. Check schedules and any external files used by wallpapers and presets.
- **Updates** — Both **Settings** and **About** offer **Download updates automatically** and **Check now**. Automatic downloads are on by default. TT normally waits six hours after a successful check. Manual checks can run sooner, reusing results for 30 seconds. After download and verification, **Restart and update** restarts only TT. For the current portable version, see **About**. The top-level launcher and offline guide can still show the original download version.

## Compare tools

Start with what should trigger your action. Wise Auto Shutdown covers timers and idle time. Shutter combines events such as network use, processes and windows. NapPilot offers cross-platform power scheduling. TT is useful if you want to manage wake schedules, app startup and run history together on Windows.

This comparison covers built-in Windows features described in public source code and official documentation reviewed on December 26, 2026. ✅ means documented support, 🟡 means conditions or partial coverage, and ➖ means the cited sources did not confirm the feature.

| Feature | TentTimer | NapPilot | Wise Auto Shutdown | Shutter |
| --- | --- | --- | --- | --- |
| Scheduled shutdown | ✅ | ✅ | ✅ | ✅ |
| Scheduled restart | ✅ | ✅ | ✅ | ✅ |
| Scheduled sleep | ✅ | ✅ | ✅ | ✅ |
| Scheduled wake | 🟡 Device and policy dependent | 🟡 Wake timer required | ➖ | ➖ |
| Multiple schedules | ✅ One list | ✅ One list | ➖ | 🟡 Instances or presets |
| Repetition | ✅ Selected days | ✅ Selected days | ✅ Daily and more | 🟡 Event loops |
| Actions on wake | ✅ Per-schedule presets | ➖ | ➖ | 🟡 Resume event monitoring |
| Mouse recording and playback | 🟡 Approved apps | ➖ | ➖ | ➖ |
| App list before shutdown | ✅ Visible apps | ➖ | ➖ | ➖ |
| History | ✅ Schedules, apps and automation | ✅ Schedule results | ➖ | ➖ |
| App wallpaper | ✅ | ➖ | ➖ | ➖ |
| Rearrange UI modules | ✅ | ➖ | ➖ | ➖ |
| UI languages | [14](src/TentTimer.Core/Localization/UiText.cs) | 1 in reviewed UI | 45 listed | 15 listed |
| Public source | [MIT](LICENSE) | [MIT][nap] | ➖ | ➖ |
| Price | Free | Free | Free | Lite free for noncommercial use, paid Pro |

<details>
<summary>Sources and scope</summary>

- **NapPilot** — [Features and license][nap] and [window source at the reviewed revision][napui]. The app UI is in English. The count excludes operating system dialogs.
- **Wise Auto Shutdown** — [Product overview][wise], [task timing][wisetime] and [language counts][wiselang]. Acting when a PC is idle differs from waking it from sleep.
- **Shutter** — [Features and languages][shutter], [events][events], [actions and loops][actions], [instances and resume settings][shsettings], [edition limits][editions] and [license][shlic]. Lite allows up to five presets, five events and five actions. Monitoring a process does not establish that an app list is saved at shutdown. Resuming event monitoring does not establish that the tool can wake a PC.

</details>

### From NapPilot to TentTimer

TT builds on [Ugur Parmak’s NapPilot][nap], retaining the four power actions, weekly schedules, history and prompts during active use. FordGantt redesigned the Windows sidebar, schedule editor and reminders. This version adds wake presets for individual schedules, authorized recording and playback, app checks before shutdown, timer diagnostics, portable path repair, multiple languages, wallpapers and a modular layout.

## Frequently asked questions

<details>
<summary>Where should I start if the PC did not wake?</summary>

Check the date and enabled state under **Upcoming** and review the **Wake timers** diagnostics. These read-only commands work in Windows Terminal. Some queries require administrator privileges.

| Command | What to check |
| --- | --- |
| `powercfg /a` | Which sleep and hibernation states Windows makes available |
| `powercfg /waketimers` | Active wake timers **before** the scheduled time |
| `powercfg /lastwake` | The wake source Windows reported after resume |

Windows may report no source. Check power policy, History and `tenttimer.log` together. TT does not change system power policy. [Microsoft command reference][powercfg]

</details>

<details>
<summary>The PC woke. Why didn’t the app start or playback run?</summary>

Check that Simulation is off and the schedule still has its preset. In **Automation history**, look for an unconfirmed wake source, missing approval, a locked desktop, a changed target, a timeout or a duplicate run. To check the order alone, use **Preview steps** and leave wake-source requirements in place.

</details>

<details>
<summary>I can’t find my schedules or read my presets. Should I reset them?</summary>

Check the Windows account and **About → Open data folder** first. Back up the folder and review the [migration instructions](docs/installation.md). Resolve any access errors before trying a reset. Use **Reset preset file** only if you accept losing unreadable presets. This disables automation and keeps the schedules. Check their bindings afterwards.

</details>

<details>
<summary>What if updates return 403 or ask me to try again later?</summary>

If rate-limited, retry at the local time shown. Restarting TT does not clear the wait. For access errors, check that GitHub and its asset download domains are reachable. You can also download from the [official release page][latest] and verify the checksum. To switch portable copies, quit the tray app first and extract everything into a new folder to avoid mixing versions.

</details>

## Development and feedback

**[v1.0.2][latest]** improves path repair after moving the portable copy, schedule reordering, app launch approval and update checks. See the [changelog](CHANGELOG.md), [installation and removal](docs/installation.md) and [usage guide](docs/usage.md).

TT uses C#, .NET 10, Avalonia, CommunityToolkit.Mvvm and Velopack. Windows Task Scheduler handles scheduling. Explore the [desktop app](src/TentTimer.App), [core](src/TentTimer.Core), [Windows integration](src/TentTimer.Platform.Windows) and [tests](tests).

<details>
<summary>Build, test and package locally</summary>

On Windows x64, install Git, PowerShell 7.4 or later and the .NET 10 SDK selected by [global.json](global.json). The first restore and dependency audit need access to NuGet. Run these commands in PowerShell.

```powershell
git clone https://github.com/FordGantt/TentTimer.git
Set-Location TentTimer
./scripts/Build.ps1
```

The build restores locked dependencies, compiles Release and runs the tests. For the installer and portable ZIP, run `./scripts/Pack-Release.ps1`. It repeats the build and tests, writes to `artifacts/release/` and never publishes. [Contributing](CONTRIBUTING.md) · [Release checklist](docs/release.md)

</details>

In **About**, search the **User guide**, visit **Project homepage**, open **Licenses and credits** or choose **Report a bug**. Sign in to GitHub to submit an issue or suggestion. Remove names, personal paths and sensitive details from screenshots and logs. Report security concerns privately.

[Report a bug][bug] · [Request a feature][feature] · [Security policy](SECURITY.md) · [Portable quick start](docs/portable/README.txt)

## License and acknowledgments

**FordGantt** maintains TentTimer. Thanks to **Ugur Parmak** for [NapPilot][nap] and to the maintainers of the libraries we use. The code retains the [MIT license](LICENSE). See [NOTICE](NOTICE) for original copyright and artwork terms, and [third-party notices](third_party/README.md) for bundled components.

[zip]: https://github.com/FordGantt/TentTimer/releases/download/v1.0.2/TentTimer-v1.0.2-Windows-x64.zip
[setup]: https://github.com/FordGantt/TentTimer/releases/download/v1.0.2/TentTimer-v1.0.2-Setup-x64.exe
[sums]: https://github.com/FordGantt/TentTimer/releases/download/v1.0.2/SHA256SUMS.txt
[latest]: https://github.com/FordGantt/TentTimer/releases/latest
[releases]: https://github.com/FordGantt/TentTimer/releases
[bug]: https://github.com/FordGantt/TentTimer/issues/new?template=bug_report.yml
[feature]: https://github.com/FordGantt/TentTimer/issues/new?template=feature_request.yml
[wake]: https://learn.microsoft.com/en-us/windows/win32/taskschd/taskschedulerschema-waketorun-settingstype-element
[states]: https://learn.microsoft.com/en-us/windows/win32/power/system-power-states
[powercfg]: https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/powercfg-command-line-options
[nap]: https://github.com/ugurpm/NapPilot/tree/5f21ed7d91e6f5be7c2ba12ae46b23aaf9de0c21
[napui]: https://github.com/ugurpm/NapPilot/blob/5f21ed7d91e6f5be7c2ba12ae46b23aaf9de0c21/src/PowerPlan.App/Views/MainWindow.axaml
[wise]: https://www.wisecleaner.com/wise-auto-shutdown.html
[wisetime]: https://www.wisecleaner.com/help/wiseautoshutdown/how-to-use/task-time.html
[wiselang]: https://www.wisecleaner.com/language.html
[shutter]: https://www.den4b.com/products/shutter
[events]: https://www.den4b.com/docs/books/shutter/page/events
[actions]: https://www.den4b.com/docs/books/shutter/page/actions
[shsettings]: https://www.den4b.com/docs/books/shutter/page/settings
[editions]: https://www.den4b.com/compare/shutter
[shlic]: https://www.den4b.com/license
