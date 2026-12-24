# 安装与迁移

[返回首页](../README.md) · [使用指南](usage.md) · [从源码构建](../CONTRIBUTING.md)

TentTimer v1.0.1 面向 **Windows 11 x64**。发布包包含所需的 .NET 运行时，使用成品无需安装开发工具。在 [GitHub 正式发布页](https://github.com/FordGantt/TentTimer/releases/tag/v1.0.1) 选择便携版或安装版。

## 从旧版升级

1. 备份[数据目录](#数据位置与备份)，确认当前没有录制、回放或即将执行的电源任务。
2. 在「关于」或「设置」中选择「立即检查」。下载完成后点「重启并更新」，等待 TentTimer 重新打开。
3. 从「关于」核对应用版本，在「全部计划」确认时间、重复日期和启用状态。便携版更新的是 `Resources/current` 内的主程序，顶层启动器的文件版本可能保持不变。
4. 使用唤醒预设时，请在下次执行前[复核启动步骤并重新授权](usage.md#升级后重新授权)。旧预设自动执行暂停期间，独立的关机和重启计划仍然有效。

## 使用前

Windows 自包含版附带 .NET、Windows 组件、字体和其他第三方软件。请先阅读并接受适用的[组件许可和再分发条件](../third_party/README.md)，包括[微软 .NET 库许可](../third_party/licenses/dotnet-Library-Windows.txt)和 [Windows SDK 许可](https://learn.microsoft.com/en-us/legal/windows-sdk/license)中适用的条款。如不同意，请勿安装、运行或再分发相关组件。程序代码和图稿的说明见 [NOTICE](../NOTICE)。

本地构建流程没有配置 Windows 代码签名。校验值用于比对文件内容，无法单独证明发布者身份。

## 选择安装方式

从[正式发布页](https://github.com/FordGantt/TentTimer/releases/tag/v1.0.1)的 Assets 下载所需文件并核对[校验值](https://github.com/FordGantt/TentTimer/releases/download/v1.0.1/SHA256SUMS.txt)。自行[编译打包](../CONTRIBUTING.md)时，文件在工程根目录的 `artifacts/release/` 中。

| 文件 | 用途 |
| --- | --- |
| `TentTimer-v1.0.1-Windows-x64.zip` | 便携版。完整解压到准备长期保留的文件夹，从解压目录顶层运行 `TentTimer.exe`。 |
| `TentTimer-v1.0.1-Setup-x64.exe` | 安装版。运行安装程序，按提示完成安装，从开始菜单打开 TentTimer。 |
| `SHA256SUMS.txt` | 按文件名核对所下载文件的 SHA-256 校验值。 |

**同一 Windows 账户请固定使用一份程序。** 便携版与安装版默认共用用户数据，Windows 计划任务还会记录程序位置。请解压到当前账户有写入权限的目录。不要在压缩包预览窗口中运行，也不要单独移动启动器。便携包顶层只有两项。

```text
TentTimer.exe
Resources/
├── .portable
├── Update.exe
└── current/
    ├── TentTimer.exe
    ├── sq.version
    └── …运行依赖及许可文件
```

顶层入口使用 Windows 自带的 .NET Framework 4.x，引导主程序启动。`Resources` 由程序管理，更新时可能生成缓存或内部启动器。不要手动运行 `Update.exe`。无需单独下载 `.nupkg` 或更新清单。

### 校验程序包

在程序包所在目录打开 PowerShell，按所选版本执行对应的一行。

```powershell
Get-FileHash -Algorithm SHA256 -LiteralPath .\TentTimer-v1.0.1-Windows-x64.zip
Get-FileHash -Algorithm SHA256 -LiteralPath .\TentTimer-v1.0.1-Setup-x64.exe
```

将输出中的 `Hash` 与可信来源提供的 `SHA256SUMS.txt` 中**同名文件**的值完整比对。校验值可用于确认文件内容一致，无法单独证明发布者身份。如果来源不明、结果不符或系统发出安全警告，请停止运行并核实文件。可查阅微软的 [Get-FileHash 说明](https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.utility/get-filehash)。

## 首次启动

1. 使用准备执行计划的 Windows 账户启动。TentTimer 通过 Windows 任务计划程序登记任务，需要当前账户有相应权限。
2. 在「设置 → 电源设置」核对**模拟模式**。全新 Release 配置默认执行真实操作，初次试用建议先开启模拟模式。已有账户会继续使用原来的设置。
3. 在「设置 → 启动」检查是否要在登录时启动并最小化到托盘。首次安装可能默认启用此项。关闭主窗口后程序留在托盘。
4. 按[使用指南](usage.md)试建一条模拟计划。核对历史记录后，删除或暂停测试计划再关闭模拟模式。

> 模拟模式仍会保存计划、登记 Windows 任务并写入历史。已启用的唤醒计划可让 Windows 请求唤醒电脑。若只想熟悉界面，请保持计划暂停，或在保存前取消编辑。

## 数据位置与备份

从「关于 → 打开数据文件夹」查看当前位置。默认目录为 `%APPDATA%\TentTimer`，便携版也使用这个目录。复制程序文件夹无法带走全部设置。

| 内容 | 默认数据目录中的位置 |
| --- | --- |
| 程序设置、计划与历史 | `settings.json`、`schedules.json`、`history.json` |
| 已执行的计划时间、推迟安排等调度状态 | `schedules.json.runs/` |
| 自定义主题与布局 | `appearance/` |
| 唤醒预设、自动化设置与执行记录 | `automation/` |
| 关机检测配置与日志 | `shutdown-audit/` |
| 运行诊断 | `tenttimer.log` |

在没有任务即将触发、没有录制或回放正在进行时，从托盘退出。将**整个数据目录**复制到安全的本地位置，并另存壁纸原图。恢复时留意程序位置、计划启用状态以及 Windows 中的注册项。

**更新到带有程序身份校验的版本时**，请先阅读[升级后重新授权](usage.md#升级后重新授权)。Windows 凭据管理器单独保留当前预设版本的校验信息。恢复较早的预设文件可能会被拒绝，切勿将回滚文件当作恢复授权的方式。

预设文件使用 Windows 当前用户的数据保护功能加密。跨电脑或更换账户后，即使复制了文件，也可能无法解密。迁移前请在原环境保留可用副本。参见微软的 [Windows 数据保护说明](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata)。日志和其他配置可能含计划名称、路径及使用时间，分享诊断信息前请先[检查隐私内容](../SECURITY.md)。

## 从 NapPilot 迁移

1. **保留旧版。** 在原账户确认没有即将执行的任务，从托盘完全退出旧程序，备份旧版程序、`%APPDATA%\NapPilot` 和壁纸。若已存在 TentTimer 数据，也请单独备份。
2. **固定新程序的位置。** 在同一账户下按常规方式打开 TentTimer。使用默认数据位置时，首次桌面启动会检查旧目录。仅有旧目录且符合迁移条件时，程序将其移到新位置，并核对能安全接管的计划任务和登录启动项。
3. **检查结果。** 核对每项计划的时间、星期、启用状态、下次执行时间及预设绑定。检查设置中的登录启动选项和 Windows 任务计划程序里的运行路径。原来没有授权强制操作的关机、重启计划保持普通执行。
4. 确认新程序正常工作后再停用旧快捷方式。避免交替启动两个版本，或为同一时刻重复建计划。

通过环境变量指定了其他数据目录，或仅由 Windows 计划任务调用程序时，以上迁移不会自动开始。

**遇到「无法接管旧版配置」时**，先退出两个版本并保留备份。新数据目录已存在且旧目录中仍有计划文件时，程序不会自动合并。旧目录使用重定向、任务仍在运行、同一计划的新旧注册项并存或启动项无法核实时，也可能停止迁移。请先比对两边内容和注册项，再决定保留哪份数据。不要为了继续启动而直接清空目录或重置预设。

## 移动、更新与卸载

- **手动更换程序目录**　先记下计划状态，暂停相关计划、关闭登录启动并从托盘退出。将整套程序放到新位置后再打开，按需恢复启动选项与计划，并检查 Windows 任务的程序路径。旧便携版使用 `current\TentTimer.exe`，新版改为 `Resources\current\TentTimer.exe`。不要把 ZIP 直接叠加到旧目录，避免留下两套程序。
- **检查更新**　在「关于」或「设置」点击「立即检查」。TT 直接读取 `FordGantt/TentTimer` 最新正式版的 Windows 更新清单，无需 GitHub 账号或令牌。发现新版本后会下载并校验安装包。可选择「重启并更新」，也可等退出时安装。关闭自动下载后仍可手动检查并下载。
- **检查间隔**　自动检查成功后六小时内，重启 TT 或重新开启自动下载都会沿用上次结果。手动检查可提前刷新，30 秒内的重复点击会复用结果。遇到 GitHub 限流或要求稍后重试时，界面会显示本地可重试时间，重启程序也会遵守这个时间。网络故障会延长自动重试间隔。若提示访问被拒绝（403），请检查网络是否允许访问 GitHub 发布页和附件下载域名。
- **暂时停用**　在「全部计划」中暂停计划。仅退出托盘会停止备用唤醒计时器和后台核查，Windows 仍可能按已经登记的任务启动程序。
- **卸载**　先备份需要保留的数据。安装版可从 Windows「设置 → 应用 → 已安装的应用」卸载。便携版应先暂停计划并关闭登录启动，退出托盘后再移除程序目录。检查是否仍有对应的任务或启动项。用户数据目录需要单独管理。
