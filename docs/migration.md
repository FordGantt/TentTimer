# 从 TentTimer 1.x 升级到 2.0

[下载正式版](https://github.com/FordGantt/TentTimer/releases/latest) · [安装向导](installation.md) · [日常操作](usage.md) · [English](#upgrade-from-1x)

**已使用 2.0.0？** 在「设置」或「关于」中点击「立即检查」。就绪后选择「重启并更新」，原有 v2 配置直接沿用。下面的导入步骤仅用于 1.x。

> [!IMPORTANT]
> **不用先卸载 1.x。** 退出旧托盘程序，保留旧程序目录和用户数据，手动下载新版。请在原 Windows 账户中安装到**另一个空目录**。1.x 的内置更新器不认识新版安装包，显示“已是最新版本”也需要手动升级。

## 先留好能恢复的副本

1. 保存工作，停止正在录制或执行的预设。检查近期的关机、重启、睡眠和唤醒时间，避开执行时段。若刚刚自动唤醒，请等随后的一组任务结束再升级。v2 无法把旧版任务的唤醒记录作为新版强制重试的凭据。暂时不想运行的计划，先在旧版里暂停。**关掉主窗口或退出托盘都不会删除已登记的计划。**
2. 在旧版的「关于」打开数据文件夹，记下路径和当前计划、预设数量。查看是否启用了模拟模式、登录启动和各条计划的锁屏重试。通过托盘退出，在其他登录会话里也退出 TT 和 NapPilot。
3. 将数据文件夹整体复制到独立的私有位置。旧版 TT 默认位于 `%APPDATA%\TentTimer`。如用过 NapPilot，也保留 `%APPDATA%\NapPilot`。保留外部壁纸和需要启动的应用。不要把备份放到程序、配置或缓存目录内。
4. 从发布页下载一个程序包及同页的 `SHA256SUMS.txt`。[核对散列值](installation.md#选择并核对下载文件)后再运行。出现与预期不符的发布者、文件名或校验值时请停止。

## 选一种方式迁移

| 场景 | 操作 |
| --- | --- |
| 想通过 Windows 卸载，或想选安装位置 | 运行 `TentTimer-v2.0.1-Setup-x64.exe`。在「安装位置」浏览或输入路径，例如 `D:\我的软件\TentTimer`。首次安装使用独立、可写的本地空目录。 |
| 想保留原有计划和设置 | 看清向导显示的计划与预设数量，在「安装选项」保留勾选「导入已检测到的旧版数据」。选择桌面和开始菜单快捷方式、登录启动及完成后启动。 |
| 想从全新配置开始 | 仅当尚无 v2 配置时，取消勾选导入。**这也会解除可核实的旧任务登记并暂停旧计划。** 不会把旧预设和外观带入新版。以后重装默认恢复这份新配置，不能靠重复安装合并旧数据。 |
| 继续用便携版 | 将 `TentTimer-v2.0.1-Portable-x64.zip` 完整解压到独立的固定位置。不要将文件覆盖到旧版的 `Resources` 中。双击 `TentTimer.exe`，首次运行会自动接管已识别的旧配置。需要选择是否导入时请改用安装版。 |
| 之前已用过 v2 | 保留的数据优先。安装到原位置可更新或修复，想更换安装目录，先选保留数据卸载，再重新安装。 |

同一账户只运行一份 TT。**不要在旧版安装目录、其子目录或用户数据目录中安装新版。** 旧卸载程序可能连同子目录一起清除。向导会核实能接管的 Windows 任务和快捷方式，无法安全确认归属的项目可能保留或阻止继续。

## 迁移后，按这份清单检查

- **身份与目录**　从新入口打开「关于」，版本应为 `v2.0.1`。打开数据文件夹，应进入 `%APPDATA%\TentTimer\v2`。两种版本共用这里的数据。更新缓存另放在 `%LOCALAPPDATA%\TentTimer-v2\cache`。
- **计划**　在「全部计划」「待执行」「历史记录」核对名称、启用状态、日期、星期、下次执行时间和错过记录。过期的单次任务不会补执行，重复任务保留后续周期。迁移或重装有约两分钟保护期，临近的执行点可能被跳过。不要把紧急任务安排在这个间隔内。
- **预设**　检查唤醒计划绑定、步骤、录制和执行记录。文件受 Windows 账户及本机授权状态保护。若提示需要复核，请先核对程序路径、参数、窗口、输入范围和锁屏执行权限。先用「预览步骤」，不要用关机测试迁移结果。[预设说明](automation.md)
- **外观与设置**　核对语言、主题、布局、模拟模式、提醒时间、活动保护、关机日志与登录启动。壁纸仍引用原图，丢失时显示默认背景。在个性化编辑页重新选择原图并保存即可。
- **系统入口**　检查桌面、开始菜单和任务栏固定项。手动创建的快捷方式可能仍指向 1.x，按属性里的目标路径区分。任务计划程序中由 v2 登记的任务名以 `TentTimer-v2-` 开头，操作指向新位置。启用登录启动时，新注册表值名为 `TentTimer 2`。打开唤醒计时器诊断，核对时间与实际设备能力。

确认无误后，才考虑在「设置 → 应用 → 已安装的应用」中卸载旧的 **1.x** 条目，或归档不再使用的旧便携目录。按版本号和路径区分两代程序。旧版移除后再核对一次新版入口、任务和登录启动。不要删除 `%APPDATA%\TentTimer`，它也是新版数据目录的上级目录。

## 如果自动迁移没有完成

**先保留两版程序和所有数据，退出两版。** 不要为了重试而清空记录、删任务、改 `profile.json`、移除 `detached.state` 或手工拼接新旧 JSON。正常迁移在接管后会暂停旧版的活动计划。原来有启用计划时，旧数据目录中会留下 `schedules.pre-v2-<摘要>.json`，内容是暂停前的原始计划文件。它用于核对和恢复，不能当成第二套活动计划同时启用。

| 现象 | 怎样处理 |
| --- | --- |
| 安装中断或提示尚有程序在运行 | 退出两版和正在等待的提醒或预设，核对安装目录可写、空间充足，再用同一安装位置和同一导入选择重试。便携版从同一新目录重新打开。不要在重试期间打开旧托盘。 |
| 提示旧版登录启动项未能完成迁移 | 在 Windows「设置 → 应用 → 启动」核对 TentTimer，同时在任务管理器「启动应用」核对程序位置。避免同时启用两个版本。保留旧文件和原路径，确认是旧版后再处理，切勿按名称删除其他项目。最后复查新版「登录时自动启动 TentTimer 并最小化到托盘」。 |
| 同时检测到 TT 和 NapPilot 的计划，或存在两组同名任务 | 停下来分别备份，核对两份计划和 Windows 任务的目标、账户与时间。确认哪一份曾在运行。若两份都在使用、归属不明或已经开始迁移，不要自行混合或删除。 |
| 提示计划清单丢失或执行状态损坏 | 保留整个原目录。从同一次、同一账户的完整备份恢复旧数据，再按相同选项重试。不要创建空的 `schedules.json`，也不要删掉 `schedules.json.runs`。缺少可靠备份时，应先核对系统登记并寻求帮助。 |
| 只剩旧版备份，还没创建 v2 配置 | 按下面的手动导入步骤操作。已经创建 v2 配置时，不会自动合并另外一份旧备份。 |
| 授权、设置、计划或历史文件无法读取 | 确认使用原 Windows 账户，再核对原数据位置、权限和备份。恢复被移动的旧程序到原路径。不要为了通过检查改用管理员账户。加密预设可能依赖当前文件之外的系统凭据，复制文件不一定能恢复授权。 |
| 安装后有重复提醒、路径冲突或计划数不符 | 保持重要工作已保存，先暂停能确认归属的有关计划。记录两版版本号和脱敏后的错误信息，从[问题反馈](https://github.com/FordGantt/TentTimer/issues/new?template=bug_report.yml)说明出现在哪一步。不要附上数据文件、真实命令行、私人路径或完整日志。 |

### 从旧版备份手动导入

仅适用于**同一台电脑、原 Windows 账户、还没有 v2 配置或迁移断点**的情况。安装器不提供任意文件覆盖或多份数据合并。

1. 确认托盘已退出、没有正在执行的计划。保留原程序和一份未改动的旧数据备份。在文件资源管理器地址栏输入 `%APPDATA%`。
2. 如果已有 `TentTimer\v2`、任何未完成的迁移文件，或目标目录中已经存在其他设置和计划，停止。不要覆盖，优先按上表恢复。
3. 将**旧版 TT 用户数据目录的内容**复制回原路径 `%APPDATA%\TentTimer`。确认 `settings.json`、`schedules.json` 直接位于该目录中，保留原有的 `appearance`、`automation`、`shutdown-audit` 和记录目录。不要复制应用程序文件。旧 NapPilot 备份只恢复到原来的 `%APPDATA%\NapPilot`，不要同时恢复两套活动数据。
4. 保持原有程序文件在原位置，用新版安装向导检查计划和预设数量，选择导入。仍无法核实来源时，请先咨询维护者。更早的 PowerPlan 目录、手工设置的测试路径不会作为正式 TT 配置自动导入。

## 卸载、重装与数据去向

默认「仅卸载程序」移除程序、入口和任务登记，保留数据。重新安装后会读回计划、预设、历史、个性化和解锁状态。**登录启动是 Windows 注册项**，重新安装时请再次检查勾选状态。

「彻底卸载」需再次确认。它会删除能确认属于 TT 的用户数据，包括旧版 TT 数据、识别出的原始计划归档及相应的本机授权。若这份 v2 配置从 NapPilot 导入，也会处理对应的旧数据。原始壁纸、外部程序、无关文件和用户另存的备份不在清理范围。另行保留的旧配置仍可能被重新检测到。详见[两种卸载方式](installation.md#卸载与重新安装)。

## Upgrade from 1.x

Already on 2.0.0? Choose **Check now** in Settings or About and **Restart and update** when ready. The v2 profile is reused. The instructions below apply to 1.x.

**Keep 1.x installed until you have verified the migration.** Its updater cannot install the new package format. Download [Setup or Portable](https://github.com/FordGantt/TentTimer/releases/latest) manually and check `SHA256SUMS.txt`. Version 2 uses native Windows components and Rust. No .NET runtime or 1.x updater is required.

1. Save your work, avoid imminent actions and stop any recording or playback. Wait for a wake and its following actions to finish together. The new scheduler cannot use an old wake event to authorize a forced retry. Pause sensitive schedules first. Quit both tray applications in all sessions. Exiting the tray does not unregister scheduled tasks.
2. Back up the entire old data folder outside all application folders. On the original PC use the same Windows account. Keep the old binaries, wallpaper originals and preset targets available. TT 1.x used `%APPDATA%\TentTimer`. Also keep `%APPDATA%\NapPilot` if present.
3. In Setup, browse to or type a **separate empty writable directory**. Unicode and spaces are supported. Avoid all 1.x installation and data folders. Check the detected counts, keep the import option selected and choose your shortcuts, sign-in and launch preferences. Alternatively, extract the complete portable ZIP to a separate stable location and launch `TentTimer.exe`. Portable imports automatically. Both editions prioritize retained v2 data.
4. Declining import starts a fresh profile. Both choices retire verified legacy registrations and pause active legacy schedules. An archive of the original active schedule file is kept with the source as `schedules.pre-v2-<digest>.json`. Never enable two copies. The new registration names begin with `TentTimer-v2-`. Missed actions are not replayed. Allow a two-minute safety window after installation or restoration.
5. Verify the version in About, shortcuts, scheduled action paths, next occurrences, enabled states, reminders, simulation mode, sign-in, logs, language, themes and layouts. Check the wake diagnostics and the preset attached to each wake. Review permissions and preview steps before live playback. Some approvals depend on the original Windows credentials. Reselect missing wallpaper files. Once verified, archive the old portable folder or uninstall **only the 1.x entry**, then check the new paths again.
6. Both editions use `%APPDATA%\TentTimer\v2`. Keep its parent folder. Update files use `%LOCALAPPDATA%\TentTimer-v2\cache`. The default uninstall option removes program files, shortcuts, the startup entry and task registrations while retaining your data. Reinstall with the same account to restore it and check the sign-in option. Complete removal needs a second confirmation and erases identified TT data, including recognized 1.x archives and imported legacy data. External files and separate backups are not removed.

**Interrupted upgrade** — Quit both apps and retry with the same location and import choice. Keep both versions and profiles. Do not edit internal state files, delete tasks, run 1.x or merge directories. If two profiles exist, ownership checks fail or counts differ, stop and [report the step and redacted error](https://github.com/FordGantt/TentTimer/issues/new?template=bug_report.yml).

**Startup warning** — If TT cannot transfer the login entry, check Settings → Apps → Startup and verify the executable paths in Task Manager before the next sign-in. Avoid enabling two versions at once. Leave unfamiliar entries alone. Recheck the new sign-in setting after resolving the conflict.

**Manual import from backup** — Only before any v2 profile or interrupted migration exists, restore the intact 1.x data folder to its original empty location under the same Windows account. `settings.json` and `schedules.json` belong directly under `%APPDATA%\TentTimer` with their original subdirectories. Do not overwrite an existing profile. Restore the original application path, run Setup, confirm the counts and select import. File copies alone cannot recreate lost OS credentials. See [installation](installation.md#english-summary) and [usage](usage.md#english-quick-start).

If the schedule manifest is missing and run checkpoints remain, migration stops before taking over tasks. Keep the original directory and restore a consistent profile from the same account. Do not create an empty manifest or delete the checkpoints to bypass this check.
