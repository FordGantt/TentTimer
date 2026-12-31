# 在 Windows 上安装、更新和卸载 TentTimer

[返回首页](../README.md) · [迁移指南](migration.md) · [使用指南](usage.md) · [English summary](#english-summary)

TentTimer 2.0.0 适用于 **Windows 11 x64**。安装版和便携版都使用当前 Windows 账户的数据，计划任务会记住程序位置。**一个账户固定使用一份程序。** 从 1.x 升级时，请先备份，再手动下载 2.0.0，保留旧版目录直到迁移完成。

## 选择并核对下载文件

在 [FordGantt/TentTimer 正式发布页](https://github.com/FordGantt/TentTimer/releases) 找到对应版本，下载其中一个程序包和同页的 `SHA256SUMS.txt`。

| 文件 | 适用情况 |
| --- | --- |
| `TentTimer-v2.0.0-Setup-x64.exe` | 希望通过安装向导选位置、建快捷方式，并能从 Windows 设置卸载。 |
| `TentTimer-v2.0.0-Portable-x64.zip` | 希望自行管理程序目录。完整解压后运行，保留目录中的全部文件。 |

在下载目录打开 PowerShell，按所选文件执行对应的一行。

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\TentTimer-v2.0.0-Setup-x64.exe
Get-FileHash -Algorithm SHA256 -LiteralPath .\TentTimer-v2.0.0-Portable-x64.zip
```

将输出的 `Hash` 与 `SHA256SUMS.txt` 中**同名文件**的 64 位十六进制值逐位核对，字母大小写可忽略。项目当前打包流程未配置 Windows 代码签名。SHA-256 用于比对文件内容，不能单独证明发布者身份。来源不明、数值不符或系统提示风险时，请停止运行并先核实。许可与组件说明见 [LICENSE](../LICENSE) 和 [NOTICE](../NOTICE)。

## 安装前

1. 使用将来执行计划的 Windows 账户。先保存工作，停止录制和回放，避开即将执行的计划。已有计划需要暂时停用时，先在应用里暂停。退出托盘后，Windows 仍可能按已登记的任务启动程序。
2. 从系统托盘选择「退出 TentTimer」。关闭主窗口会让应用留在托盘。确认其他会话里的 TentTimer 和 NapPilot 已退出。
3. 备份已有程序目录和用户数据。默认配置在 `%APPDATA%\TentTimer\v2`，旧版 TentTimer 数据在它的上级目录。旧版 NapPilot 数据通常在 `%APPDATA%\NapPilot`。备份放到这些目录之外，另存需要的壁纸原图。跨账户复制文件可能无法恢复受保护的预设。
4. 已经使用 1.x、NapPilot，或需要处理两份旧配置时，请先看[迁移指南](migration.md)。请将新版安装或解压到旧程序目录及其子目录之外。旧版卸载程序会清理整个旧安装目录。迁移前不要删除旧程序或 Windows 任务。

**为什么 1.x 没有提示升级到 2.0？** 旧版使用 Velopack 清单和专用更新包，不能在应用内直接安装 2.0 的 EXE 或 ZIP。1.0.0 和 1.0.1 可能只找到 1.0.2，或者显示「已是最新版本」。1.0.2 找不到旧格式清单时可能显示「GitHub 暂未提供公开更新」。这些提示只反映旧更新通道。请按上文手动下载 2.0，核对文件后再迁移。

## 使用安装向导

运行 Setup。向导仅为当前账户安装，默认无需管理员权限。

1. **欢迎**　查看发现的旧版、已有安装和计划、预设数量。升级或修复时，向导会核对原安装记录。
2. **许可与信息**　阅读许可协议和「查看第三方声明」中的内容，同意后勾选接受。
3. **安装位置**　默认是 `%LOCALAPPDATA%\Programs\TentTimer`。可以浏览或输入完整本地路径，支持中文和空格，例如 `D:\我的应用\TentTimer`。首次安装选新目录或空目录。更新或修复时，原路径只读，可滚动查看或复制。向导会检查所需空间、可用空间和写入权限。
4. **安装选项**　可选桌面快捷方式、开始菜单入口、登录时最小化到托盘，以及完成后立即打开。在可核实的旧配置上，先检查向导带入的选择。全新安装默认关闭登录启动。升级时仅接管可核实的旧版启动项。若提示旧版登录项无法核实，请在 Windows「设置 → 应用 → 启动」中检查，避免同时运行新旧版。
5. **确认安装**　核对展开后的完整路径、启动项和数据处理方式。可返回修改，点击「安装」后开始写入。
6. **安装进度**　等待程序文件、Windows 注册信息和计划任务处理完毕。期间不要启动其他版本或强行结束向导。
7. **完成**　查看是否有位置不可写、同名入口被保留等提示。可再次决定是否打开程序。首次打开后，核对计划的启用状态、时间、预设和登录启动，再确认「设置」里的模拟模式及提醒时间。

**导入选择**　发现旧数据、尚无可用 v2 配置时，向导默认勾选「导入已检测到的旧版数据」。取消会创建新配置并解除能核实的旧任务登记。已有 v2 配置时优先恢复，包括上次卸载时保留的配置。向导不会把两套数据自动合并。

**防止重复执行**　无论是否勾选导入，在接管或解除旧任务登记后，向导都会停用旧版的活动计划，并在原数据目录留下 `schedules.pre-v2-<摘要>.json` 归档。请勿再次启动旧程序或手动恢复旧计划。恢复已有计划时，程序会保留两分钟的安全间隔。空白配置不增加这段等待时间。核对新版计划的下次执行时间和预设。新版使用 `TentTimer-v2-` 开头的任务名，登录启动项名为 `TentTimer 2`。Windows 的启动应用界面可能显示产品名。

**路径要求**　安装文件夹路径最长 190 个 UTF-16 代码单元。请使用可写的独立本地目录，输入实际路径，不要使用 `%` 环境变量、磁盘根目录、网络共享、符号链接、目录联接、用户数据目录或旧版更新程序管理的目录。更新已安装版本时沿用原位置。要搬迁，请先选「仅卸载程序，保留全部用户数据」，再安装到新目录。

## 使用便携版与切换版本

将 ZIP 完整解压到长期保留且可写的本地文件夹。目录顶层应有以下五个文件。

```text
TentTimer.exe
TentTimer.portable
README.txt
LICENSE.txt
NOTICE.txt
```

从解压目录双击 `TentTimer.exe`。不要直接在压缩包预览中运行，也不要把标记文件移走。便携版共用默认的账户配置，更新缓存位于 `%LOCALAPPDATA%\TentTimer-v2\cache\updates`。仅复制程序目录无法带走全部计划和设置。

**便携版转安装版**

1. 退出托盘并保留原便携目录，包括可执行文件、标记文件和旧版目录结构。向导需要它们来核实已有入口和任务。
2. 运行相同版本或较新版本的 Setup，另选一个空目录。已有 v2 数据会恢复。从 1.x 迁移时核对导入选项。
3. 从新安装位置打开应用。在「设置」和 Windows 任务计划程序中核对登录启动、任务动作路径、暂停状态和下次执行时间。检查自己创建或固定的快捷方式。
4. 全部入口确认指向新程序后，再单独归档旧便携目录。向导会保留旧程序文件。若旧版也在 Windows 中登记安装，请先查阅[迁移指南](migration.md)，避免误卸新版本。

**安装版转便携版**　先用下文的保留数据模式卸载。把便携包完整解压到新目录，在原账户下正常启动，核对恢复的计划和登录启动。便携版不会自行添加 Windows 卸载入口。要移除仍有任务登记的便携版，可先用安装版接管，确认切换成功后再通过卸载向导处理。

## 自动与手动更新

在「设置」中的「更新」区域使用「自动下载更新」或「立即检查」。手动检查发现新版本时也会下载。关闭自动下载会取消正在进行的后台检查或下载。已提示就绪的包仍可在退出时应用。

- 检查结果为最新时，自动检查通常间隔六小时。手动检查可提前刷新，30 秒内的重复请求可复用结果。服务繁忙或限流时请按界面显示的时间重试。
- 检查使用官方仓库的 GitHub 正式发布信息。程序核对版本、对应发行形式的文件名、大小和 GitHub 提供的 SHA-256，应用前再次校验。程序还会检查安装包和主程序的产品及版本信息。若程序带有嵌入式 Windows 签名，自动更新会请求 Windows 在本机核验。签名无法验证时会停止，已签名的程序也不会自动降为未签名版本。
- 提示就绪后，可点「重启并更新」，或从托盘退出，让程序更新后保持关闭。安装版只升级已登记的原位置，保留当前快捷方式和登录启动选择。便携版在原目录更新五个发行文件。两种版本都会在替换修改过的配套文档时保留旧副本，例如 `NOTICE.txt.v2.0.0.bak`。若同名备份内容不同，升级会停止，请先分别另存。
- 自动更新只面向更高的正式版本。发现摘要缺失、文件不符、路径不可信或原程序被占用时，更新会停止。不要手动运行更新缓存里的程序，也不要通过改名来强制安装。

**更新失败时**　主动更新会显示提示，退出时应用失败可查看日志中的 `Update failed` 或 `Update deferred`。重新从原入口打开并核对版本。网络恢复或文件解除占用后再检查。若仍无法更新，安装版可从正式发布页下载、核对并运行同版本或更高版本的 Setup。便携版请保留备份，退出后将完整新包解压到空目录，按[迁移指南](migration.md)核对任务和登录启动。请勿删除用户数据来修复更新。

## 卸载与重新安装

保存工作、备份数据并从托盘退出。在 Windows「设置 → 应用 → 已安装的应用」中找到对应版本的 TentTimer，选择「卸载」。也可以从已登记的安装目录运行 `Uninstall.exe`。

两种方式都会移除本次安装中可核实的程序文件、快捷方式、登录启动项和计划任务登记。卸载向导只处理能确认归属的项目。其他程序、个人原件、无关文件和无法核实的入口会保留，部分冲突会阻止操作。

| 模式 | 结果 |
| --- | --- |
| **仅卸载程序，保留全部用户数据（推荐）** | 默认选项。保留计划、唤醒预设、自动化操作、个性化设置和历史。用原账户重新安装会自动恢复配置并尝试重新登记任务。请再次核对登录启动及计划状态。 |
| **彻底卸载 TentTimer** | 删除可核实的当前和旧版 TentTimer 数据、相关更新缓存及受保护的预设信息。若当前配置从 NapPilot 导入，也会处理可核实的对应旧数据。请先把需要的备份放到独立位置。 |

彻底卸载需要再次确认，确认框默认选择「否」。

> **彻底卸载 TentTimer**
>
> 此操作将删除 TentTimer 及其全部用户数据，包括已创建的计划、唤醒预设、自动化操作、个性化设置及历史记录。删除后将无法恢复，是否继续？

卸载向导从当前账户的临时副本运行，以便移除安装目录里的程序。关闭向导后，Windows 自带的 `timeout.exe` 只等待约 3 秒，让系统在卸载程序退出后自动释放并删除临时文件。若系统策略阻止它运行，`%LOCALAPPDATA%\Temp` 可能暂留 `TentTimer.Uninstall.<随机标识>.<校验标记>.exe`。下次使用相同构建成功安装时，向导会尝试清理文件名和内容均通过校验的副本。

## 常见问题

| 提示或情况 | 处理方式 |
| --- | --- |
| 安装记录或清单不一致，原位置不可用 | 接回原磁盘，核对 Windows 账户和安装目录。保留 `.tenttimer-install.json`、`Uninstall.exe` 及已修改的文件。不要通过删除注册表项或清空目录来绕过检查。 |
| 文件夹不可写、空间不足或包含其他文件 | 选择短一些的本地空目录，核实磁盘空间和当前账户的写入权限。不要选择原便携目录或把新程序放进旧版的 `current` 目录。 |
| 存在同名快捷方式或登录项 | 核实目标和参数。向导会保留无法确认归属的项目。检查 Windows 启动应用中是否已禁用对应入口。 |
| 旧版仍在运行、任务忙或安装前数据已变化 | 从托盘退出其他副本，等待任务结束，重新打开向导并核对数据摘要。 |
| 检测到多份旧配置、迁移中断或预设无法读取 | 请保留旧程序和两版数据，退出两版，使用同一目录和导入选项重试。中途不要再启动旧版或手动改计划。若已接管任务但后续设置失败，旧计划可能已归档并停用。先按[迁移指南](migration.md)核实来源、账户及任务归属。 |
| 使用了自定义数据目录 | 设置 `TENTTIMER_DATA_DIR` 或 `NAPPILOT_DATA_DIR` 的隔离运行环境不支持安装、卸载、登录启动和自动更新。请从正常账户环境启动向导。 |

## English summary

- **Choose one copy per Windows account.** For Windows 11 x64, get the Setup EXE or Portable ZIP and `SHA256SUMS.txt` from [official releases](https://github.com/FordGantt/TentTimer/releases). Compare the full SHA-256 digest against the matching filename. The current build process does not apply Windows code signing.
- **Before switching**, save work, avoid imminent tasks, quit from the tray and back up your profile. v2 uses `%APPDATA%\TentTimer\v2` for both editions. Keep legacy files in place until migration is verified. See the [migration guide](migration.md).
- **Upgrade 1.x manually.** Its Velopack update channel cannot install the v2 EXE or ZIP. Older clients may offer 1.0.2, report that they are current, or report that GitHub has no public feed.
- **Setup** installs for the current user. Select a writable, empty local folder. The default is `%LOCALAPPDATA%\Programs\TentTimer`. Updates and repairs show the existing location as read-only. To move it, uninstall the program while keeping your data and reinstall at the new location. Review shortcuts, sign-in, launch and import options. Unverified sign-in entries are left untouched. If warned, check Windows Settings → Apps → Startup to avoid launching two copies. Retained v2 data takes priority. Restored schedules have a two-minute safety window. A fresh, empty profile has no extra delay. Unchecking legacy import creates a fresh profile. Either choice archives and disables active legacy schedules to prevent duplicate execution. Keep v2 outside the entire v1 folder, including its subfolders. Quit v1 before switching and do not reopen it. If migration fails, keep both profiles and the old application. Exit both versions and retry with the same location and import choice. Schedules may be archived and paused after the handoff. Do not edit them during recovery.
- **Portable** requires the full five-file ZIP contents in one writable folder. To switch to Setup, quit but keep the complete portable folder. Install elsewhere and check registered task paths and sign-in before retiring the old copy.
- **Updates** use the matching stable release asset and GitHub’s SHA-256 digest. Choose **Restart and update** or quit from the tray. Before replacing edited documents, both editions preserve local copies such as `NOTICE.txt.v2.0.0.bak`. An existing backup with different contents blocks the upgrade. If verification fails, leave the cache alone, verify the installed version and use a freshly verified official package if needed.
- **Uninstall** from Windows Settings → Apps → Installed apps. The default option keeps user data for reinstallation. Complete removal requires another confirmation and permanently deletes identified application data. Both modes remove verified task registrations and startup entries. Check your schedules and sign-in settings after reinstalling. On exit the wizard uses the Windows timeout utility to hold a reference to its temporary image for a few seconds so Windows can delete it. If policy prevents this, setup can reclaim a verified copy when reinstalling the same build.
