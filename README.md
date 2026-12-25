<p align="center">
  <img src="assets/icons/tenttimer.png" width="96" height="96" alt="TentTimer 图标">
</p>
<h1 align="center">TentTimer</h1>
<p align="center">为 Windows 安排睡眠与唤醒，让常用程序按计划就绪。</p>
<p align="center">
  <a href="CHANGELOG.md"><img src="assets/badges/version.svg" alt="v1.0.2"></a>
  <a href="docs/installation.md"><img src="assets/badges/platform.svg" alt="Windows 11 x64"></a>
  <a href="LICENSE"><img src="assets/badges/license.svg" alt="代码许可 MIT"></a>
</p>
<p align="center">
  简体中文 · <a href="README_EN.md">English</a> · <a href="docs/installation.md">安装与迁移</a> · <a href="docs/usage.md">使用指南</a> · <a href="CONTRIBUTING.md">参与开发</a>
</p>

每天午休让电脑进入睡眠，下午开工前唤醒并打开工作目录。TentTimer 可以分别安排这两项计划，为唤醒绑定操作步骤，并在历史记录里核对执行情况。它也支持定时关机、重启和临时推迟。

![浅色模式下的全部计划，包含下一项计划和各项启用状态](docs/screenshots/overview-zh.png)

*截图来自运行中的 Avalonia 测试窗口。计划和时间均为隔离环境中的示例。*

## 第一次使用

**Windows 11 x64**　[下载便携版](https://github.com/FordGantt/TentTimer/releases/download/v1.0.2/TentTimer-v1.0.2-Windows-x64.zip) · [下载安装版](https://github.com/FordGantt/TentTimer/releases/download/v1.0.2/TentTimer-v1.0.2-Setup-x64.exe) · [校验文件](https://github.com/FordGantt/TentTimer/releases/download/v1.0.2/SHA256SUMS.txt) · [版本说明](https://github.com/FordGantt/TentTimer/releases/tag/v1.0.2)

**从旧版升级**　原计划、预设绑定和有效授权保留。首次升级到带有程序身份校验的版本或导入旧预设时，请在下次唤醒前[复核自动执行权限](docs/usage.md#升级后重新授权)。

**移动便携版**　先从托盘退出，再移动整个文件夹。双击新目录顶层的 `TentTimer.exe`，TT 会[检查并修复已有的快捷方式、图标、登录启动项和计划任务路径](docs/installation.md#移动更新与卸载)。

1. **选择一份程序。** 目标系统为 Windows 11 x64。便携版需完整解压，将 `TentTimer.exe` 和 `Resources` 放在一起，双击顶层 `TentTimer.exe`。安装版从开始菜单启动。两者都带有 .NET 运行时。已有计划的用户请先查看[备份与迁移](docs/installation.md)。
2. **先试一条暂停的计划。** 点「新建计划」，关闭右上角「已启用」，选「唤醒」，设为工作日 08:00。保存后从列表中编辑，检查星期、时间和下一次执行日期。
3. **确认电源条件后再启用。** 进入「设置 → 电源设置」查看唤醒计时器。需要后台核查和备用计时器时，请让程序留在托盘中。

> [!IMPORTANT]
> 新安装的正式版默认会执行真实电源操作。试用关机、重启或睡眠前请先开启「模拟模式」。模拟模式仍会登记计划，已启用的唤醒计划仍可能唤醒电脑。只看界面时请保持计划暂停。

「关于」里的[项目主页](https://github.com/FordGantt/TentTimer)和[反馈问题](https://github.com/FordGantt/TentTimer/issues/new?template=bug_report.yml)分别打开 GitHub 仓库和缺陷表单。提交前请移除私人信息。便携版和安装版都从项目的正式发布中检查更新，可在「设置」或「关于」管理自动下载。

程序包未做 Windows 代码签名。请参阅[安装与校验说明](docs/installation.md)和[第三方许可条款](third_party/README.md)，也可[从源码构建](#从源码构建)。

<details>
<summary>查看深色模式下的工作日唤醒计划</summary>

![深色模式的新建计划面板，工作日 08:00 唤醒](docs/screenshots/editor-zh.png)

</details>

## 能做什么

| 使用场景 | 操作 |
| --- | --- |
| 安排电源计划 | 单次、每日、工作日、周末或自选星期。可搜索、筛选、暂停、编辑和删除。 |
| 在关机前保留反应时间 | 设置关机、重启倒计时，取消或推迟本次执行。可选检测正在使用的应用，并在下次启动或唤醒后查看记录。 |
| 准备桌面环境 | 为不同唤醒计划绑定预设，按顺序等待、启动应用、打开文件夹或网页、切换窗口。可设置超时和失败处理。 |
| 复用鼠标操作 | 授权指定应用和录制时段，编辑步骤后预览或回放。运行时可紧急停止。程序不记录键盘输入。 |
| 整理界面 | 跟随系统、浅色、深色和自定义主题。使用本地壁纸，在[布局编辑器](docs/screenshots/appearance-zh.png)里移动、组合或缩放模块，预览后再保存。 |

### 唤醒预设与锁屏

在[高级设置](docs/screenshots/advanced-zh.png)里创建预设，先用「预览步骤」检查顺序，再启用唤醒自动化和需要的权限。回到唤醒计划中点击「唤醒预设」，完成绑定并保存计划。自动化默认关闭。

已登录但锁屏时，等待步骤可以继续。启动程序需要同时开启相关权限，并逐步授权锁屏启动。打开网页、切换窗口和回放鼠标操作等步骤需要可用桌面，可设置等待正常解锁、跳过或终止。TentTimer 不代替 Windows 登录或解锁。详见[配置与录制](docs/usage.md#唤醒预设与录制)。

### 哪些状态能定时唤醒

- 电脑需要支持相应的睡眠状态和 Windows 唤醒计时器。传统睡眠（S3）、休眠（S4）和现代待机（S0）的实际表现取决于固件、驱动及接电或电池策略。**完全关机（S5）后，TentTimer 无法自行开机。**
- 用 `powercfg /a` 查看支持的状态。到点前用 `powercfg /waketimers` 查看活动计时器，恢复后用 `powercfg /lastwake` 查看来源。部分查询需要管理员权限。看到计时器并不能保证固件会唤醒电脑。[微软电源命令参考](https://learn.microsoft.com/windows-hardware/design/device-experiences/powercfg-command-line-options)
- 各条计划独立计时。为解锁和预设执行预留时间。紧跟唤醒的关机或重启可以逐条选择是否允许锁屏拒绝后的强制重试。**强制关闭应用可能丢失未保存的内容。** [重试条件](docs/usage.md#锁屏时的关机和重启)

## 从源码构建

在 Windows x64 上准备 PowerShell 7.4 或更高版本、[global.json](global.json) 指定的 .NET 10 SDK 和可访问 NuGet 的网络。在仓库根目录执行。

```powershell
pwsh -NoProfile -File ./scripts/Build.ps1
```

该命令按锁文件还原依赖，编译 Release 并运行测试。需要两种发行包时，单独执行下列命令，它也会执行完整的构建和测试。

```powershell
pwsh -NoProfile -File ./scripts/Pack-Release.ps1
```

产物位于 `artifacts/release/`。详见[工程结构与开发环境](CONTRIBUTING.md)和[发布核对清单](docs/release.md)。

## 常见问题

**为什么错过一次后没有补执行？** 过期操作会跳过，以免你回来时突然关机。重复计划仍按日历继续。在「历史记录」中查看结果，确认下一次执行时间。

**电脑醒了，预设为什么没有运行？** 默认需要确认是对应计划唤醒了电脑。检查预设绑定、授权和「高级设置 → 自动化执行记录」，留意是否正在等待解锁或已超时。

**便携版的数据也在解压目录吗？** 默认存放在 `%APPDATA%\TentTimer`。请从「关于」打开数据文件夹，备份整个目录和壁纸原图。反馈问题前请先[去除隐私信息](SECURITY.md)。

## 来源与许可

由 **FordGantt** 维护，基于 Ugur Parmak 的 [NapPilot](https://github.com/ugurpm/NapPilot) 独立开发。感谢上游项目及 Avalonia、.NET、CommunityToolkit 和 Velopack 的贡献者。

程序代码沿用 [MIT 许可证](LICENSE)。分发时请保留版权与许可声明。应用图标由 FordGantt 使用 ChatGPT 对话模式生成。角色形象、字体与第三方组件的权利范围见 [NOTICE](NOTICE) 和 [第三方声明](third_party/README.md)。
