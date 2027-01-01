# 更新记录

## [v2.0.1](https://github.com/FordGantt/TentTimer/releases/tag/v2.0.1) · 2027-01-01

- **启动和托盘恢复**　先绘制主窗口，再把已提交的首帧显示出来，避免先露出空白客户区。
- **关于页与太空模式**　恢复整页按键反馈，连续输入和输错重试时从当前画面接续。壁纸和星空保持铺满。点击「稍后使用」或按 Esc 会立即撤下菜单和点击拦截。
- **计划开关**　启用或暂停后，若顺序改变，计划行会滑到新位置。连续切换时从上一帧接续，图标、开关和点击区跟随同一条计划。
- **新建与编辑**　抽屉和遮罩一起平滑移动，打开途中取消也能从当前位置收起。前台动效按显示器刷新率安排绘制，动效结束后停止高频绘制，最小化或隐藏至托盘时暂停动画。

**升级**　2.0.0 用户可在「关于」中立即检查更新。沿用现有数据，调度规则不变。1.x 用户请查看[旧版用户升级与迁移指南](docs/migration.md)。[验证方法与结果](docs/validation.md#界面动效回归)

Windows now displays the first rendered frame on launch and tray restore. About-page feedback carries through consecutive inputs. **Later** and Esc immediately release the overlay and its hit targets. Schedule rows slide to their new positions when toggled. Add and Edit share a smoother drawer transition that can reverse mid-slide. Short foreground animations follow the display refresh rate and respect reduced motion.

## [v2.0.0](https://github.com/FordGantt/TentTimer/releases/tag/v2.0.0) · 2026-12-31

**[旧版用户升级与迁移指南](docs/migration.md)**　1.x 用户请手动下载安装包或便携包。避开计划执行时间，备份用户数据并退出旧版。首次使用请选新目录，确认计划、预设和个性化设置后再考虑移除 1.x。

- **Windows 原生应用**　主程序、调度、预设、录制、界面和安装工具迁至 Rust，使用 Win32、Direct2D 和 DirectWrite。移除 .NET 运行时和 Velopack 依赖。[架构](docs/architecture.md) · [性能测量](docs/performance.md)
- **安装与卸载**　向导可选路径、桌面和开始菜单快捷方式、登录启动、旧数据导入和完成后启动。默认卸载仅移除程序及系统登记。彻底删除已识别的用户数据需再次确认，外部壁纸和无关文件保留。
- **升级保护**　新版独立维护用户配置版本和任务登记。接管已有计划时检查任务归属、重复与暂停状态。恢复时保留保护期，过期的危险操作不会在安装时补执行。清单缺失但仍有执行检查点时，中止导入并提示恢复。
- **提醒与唤醒**　保留每条计划独立的锁屏重试选择、使用中保护、自动推迟上限和唤醒来源核对。锁屏期间仅执行获准的后台步骤，交互步骤等待正常解锁。
- **界面与资源**　保留原有主题、个性化布局和 14 种语言。数字输入和增减按钮共用一个外框。窄窗口下，信息和警告图标的圆形背景、图形中心与点击区域保持对齐。[查看小窗及数字框实测](docs/validation.md#程序和界面) 修正抽屉按钮和从右向左显示语言的日期顺序。窗口最小化或隐藏时暂停绘制并释放图形缓存。
- **设置和个性化**　编辑提醒秒数、空闲阈值后直接最小化也能保存。布局编辑器保持未确认的修改为草稿，修正组件分组拖动、撤销与同路径壁纸重新加载。登录时正在启动托盘，双击图标会短暂等待主窗口就绪。
- **更新**　2.x 安装版与便携版分别下载对应 GitHub 发布包，替换前检查来源、版本与校验值。1.x 不会通过旧更新渠道自动切换到 2.0。

**[Upgrade and migration guide](docs/migration.md)** · Download 2.0 manually, exit 1.x and use a separate program directory. Verify schedules, presets, customizations and sign-in choices before retiring the old copy. This Windows x64 release replaces the managed runtime with a Rust desktop app, adds a per-user installation wizard and two uninstall modes, and adapts schedule registration and unattended safeguards for the new engine. Compact status icons stay centered on hover. Numeric controls share one outline and commit settings before the window is minimized. Layout changes stay in the editor until you apply them.

## [v1.0.2](https://github.com/FordGantt/TentTimer/releases/tag/v1.0.2) · 2026-12-25

### 2026-12-28 · 锁屏后的关机与重启修复

- Windows 确认当前会话已锁定时，TT 跳过输入活动检测，保留常规倒计时和原有强制重试授权条件。会话状态不明时不会按锁屏处理。
- 用户在倒计时期间解锁或恢复操作，TT 会在自动执行前重新判断。关机前应用检测期间状态发生变化时，TT 会在发出请求前再次检查。
- 每次关机或重启最多连续自动推迟 3 次，每次 10 分钟。再次需要自动推迟时只跳过本次，后续重复计划保留。手动选定推迟时长会重新计数。
- 历史记录显示达到上限或执行前状态变化的原因。诊断日志补充检查阶段、会话状态、空闲秒数或跳过原因、推迟次数和异常类型。
- 本次保持版本号 v1.0.2。已安装原版 v1.0.2 的用户请手动下载更新后的文件，并使用同页的 `SHA256SUMS.txt` 校验。

### 2026-12-25 · 初次发布

移动便携版后，从新目录启动一次 TT，就能修复仍指向旧位置的常用入口。本次还改进了计划排序动画、唤醒预设的启动授权和 GitHub 更新检查。

### 便携版与任务栏

- 2026-12-26 补充便携版说明。重新下载的 ZIP 在顶层附带中英文 `README.txt`，当时只更改了说明文件。12 月 28 日的修复还更新了程序文件。
- 从托盘退出，移动整个便携目录，再双击新目录顶层的 `TentTimer.exe`。TT 会检查当前账户桌面、开始菜单、启动文件夹和任务栏固定目录中已有的 TentTimer 快捷方式，修复失效路径、工作目录、图标和应用标识，解决任务栏显示白纸图标的问题。
- 已有登录启动项和可核验的 Windows 计划任务会改用新路径。保留登录禁用标记、计划参数、周期、推迟时间及 Windows 侧的暂停状态。不会自动创建用户删掉的快捷方式，也不会接管另一份仍可用的程序。

### 计划与唤醒预设

- 启用或暂停计划时，列表行平滑移到新的位置，保留原有底色，开关和点击区域同步移动。支持自定义壁纸，并遵循系统减少动效设置。
- 路径允许 Windows「已验证用户」组修改时，可在确认风险后逐个授权启动步骤。TT 会复核程序身份和获批权限。程序或权限变化后需重新确认。请只授权可信目录，尤其要自行检查解释器读取的脚本和依赖。

### 更新检查

- 直接读取 GitHub 最新正式版的更新清单，减少共享网络下的 API 限流。自动检查成功后缓存 6 小时，手动检查可提前刷新，30 秒内的重复检查复用结果。
- 分别提示访问被拒绝、请求限流和网络故障。遇到限流时显示可重试时间，重启 TT 后仍遵守等待时间。

### 升级方法

在「关于」或「设置」点「立即检查」，下载完成后选择「重启并更新」。只重启 TT，保留现有配置、计划及有效的预设授权。从 v1.0.0 直接升级或导入旧预设时，请先[复核自动执行权限](docs/usage.md#升级后重新授权)。若旧版检查更新遇到 403，可从[正式发布页](https://github.com/FordGantt/TentTimer/releases/tag/v1.0.2)手动下载并[核对文件](docs/installation.md)。

[查看 v1.0.1 以来的全部变更](https://github.com/FordGantt/TentTimer/compare/v1.0.1...v1.0.2)

## [v1.0.1](https://github.com/FordGantt/TentTimer/releases/tag/v1.0.1) · 2026-12-24

本次更新修复侧栏选项切换时的闪烁，并收紧程序启动、自动化预设和计划任务的授权检查。

> [!IMPORTANT]
> **使用唤醒预设的用户请在下次计划前完成复核。** 升级保留现有计划、可读取的预设步骤和绑定关系。旧预设的自动执行权限默认关闭。请在「高级设置 → 唤醒预设」核对目标程序和参数，重新保存启动步骤与预设，再按需开启后台启动、唤醒自动化和回放。独立的关机、重启计划仍按原时间触发。详见[升级后重新授权](docs/usage.md#升级后重新授权)。

### 界面

- 修复左侧导航在切换时短暂变亮的问题。原选项的底色平滑淡出，悬停反馈跟随鼠标。关闭系统动效后，窄屏导航栏和折叠菜单立即显示新的选中项。

### 安全与可靠性

- **程序启动**　Windows 在手动、录制和计划启动时核对已授权的可执行文件。程序更新或被替换后，需重新确认对应的启动步骤。
- **预设授权**　Windows 凭据管理器独立保存授权校验信息。恢复旧预设文件不能重新取得已撤销的权限。保存意外中断时，程序只恢复与已提交记录一致的内容。
- **多用户运行**　数据写入和电源任务按账户隔离。同一账户的不同会话仍会协调执行，避免重复操作。启动或任务分发失败时会留下简短诊断。
- **计划校验**　macOS 调度层将授权与配置、计划内容、实际动作和本次触发关联。旧登记需在原配置中复核并重新保存。本次发布提供 Windows x64 成品。

### 升级方法

在「关于」或「设置」中点「立即检查」，下载完成后选择「重启并更新」。这只会重启 TentTimer。手动安装前请[备份用户数据并核对下载文件](docs/installation.md)。[查看两个版本间的完整变更](https://github.com/FordGantt/TentTimer/compare/v1.0.0...v1.0.1)。

## [v1.0.0](https://github.com/FordGantt/TentTimer/releases/tag/v1.0.0) · 首个独立发行版

TentTimer 的首个独立版本，由 FordGantt 维护，主要面向 Windows 11 x64。原项目来源和授权见 [NOTICE](NOTICE) 与 [LICENSE](LICENSE)。

### 计划与提醒

- 支持单次和按星期重复的唤醒、睡眠、重启及关机计划。提供模拟模式、执行历史和系统托盘入口。
- 统一关机与重启倒计时，支持取消本次执行、推迟和使用电脑时询问。
- 增加唤醒计时器检查、备用计时器和计划登记核查。修复周期计划漏执行一次后不再调度的问题。
- 针对紧跟唤醒的关机和重启，保存时分别询问是否允许强制重试。未授权的旧计划保持普通执行。[重试条件及数据丢失风险](docs/usage.md#锁屏时的关机和重启)

### 唤醒预设与日志

- 可为唤醒计划绑定不同的步骤序列，配置等待、启动程序、打开文件或网页、切换窗口和失败处理。
- 支持指定应用的鼠标操作录制、步骤编辑、预览、测试、回放和紧急停止。
- 已授权的程序可在当前用户已登录但锁屏时启动。需要桌面交互的步骤可等待正常解锁、跳过或终止。移除旧版应用密码、隐私遮罩和预设完成后自动锁屏的功能。
- 支持关机或重启前记录可见应用、筛选本地日志、登录或唤醒后提醒。

### 界面与分发

- 更新产品名称、版本信息和多语言界面，提供明暗主题、自定义壁纸及可拖动、缩放和组合的页面模块。
- 新建和编辑计划时，点击面板外部、按 `Esc` 或点关闭、取消均通过同一退出流程处理未保存的更改。
- 初版便携包顶层包含 `TentTimer.exe` 和 `Resources`，更新器与运行依赖放在资源目录内。
- 「关于」提供项目主页、问题反馈和离线许可说明。便携版和安装版从 `FordGantt/TentTimer` 的稳定版发布中检查更新。
- 提供 Windows x64 便携包、安装包、更新清单、完整更新包及 SHA-256 校验文件。使用默认数据目录的旧版用户请先阅读[迁移与备份说明](docs/installation.md)。

### 已知限制

定时唤醒取决于设备、供电策略与 Windows 支持的电源状态，无法从完全关机状态自动开机。预设不能代替 Windows 登录或解锁。不同计划按各自的时间触发，请为桌面解锁和自动化步骤预留时间。详见[使用指南](docs/usage.md)。
