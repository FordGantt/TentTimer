# TentTimer 2.0 的 Windows 架构

[使用说明](usage.md) · [升级指南](migration.md) · [性能测量](performance.md) · [开发入口](../CONTRIBUTING.md)

TT 2.0 是 Windows x64 原生桌面程序。主程序、界面、任务执行器、录制与回放、安装和卸载都用 Rust 实现。运行时由 Windows 提供窗口、文本、图形和电源接口。应用包不附带 Web 前端、浏览器进程、.NET、Avalonia、Velopack 或 1.x 运行文件。保留的旧资产包括原图标、许可声明、界面文案和布局模块标识。

## 选型依据

1.0.2 的界面是 Avalonia XAML，依赖 C# 视图模型和自定义控件。没有可直接移植到 WebView 的 DOM 或现成样式表。最重要的路径有三条，分别是登录后常驻托盘、打开 Material 风格的界面、由 Windows 触发独立的短任务。选型比较针对这三条路径，没有为未实现的方案推算体积或性能。

| 候选 | 适合本项目的方面 | 取舍 |
| --- | --- | --- |
| [Tauri](https://v2.tauri.app/concept/architecture/) | 把 Windows 集成和 Web UI 分开，Web 工具链灵活 | 仍需重写现有 XAML。需额外处理 WebView 生命周期、进程间消息、前后台资源和权限边界 |
| [Slint](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backends_and_renderers/) | 声明式组件和可选渲染后端 | 仍需自定义自由画布、动效、托盘、输入控件和 Windows 对话框的衔接 |
| [egui](https://github.com/emilk/egui) | 即时模式适合编辑器和可视化调试 | 为保持产品原有排版和文本输入行为，仍需自行处理组件、文本和复杂交互 |
| [windows-rs](https://github.com/microsoft/windows-rs) 与 [Direct2D](https://learn.microsoft.com/en-us/windows/win32/direct2d/direct2d-overview) | 直接使用 Win32、COM、硬件或软件渲染，托盘可完全不创建设备图形资源 | **采用。** 增加了窗口过程、DPI、输入、无障碍和资源释放的维护负担。自绘按钮不具备标准 Win32 按钮的全部辅助技术语义 |

## 运行时分工

| 模块 | 职责 | 最先阅读 |
| --- | --- | --- |
| `tt-app` | 启动分派、计划列表与抽屉、设置、个性化、帮助、主题和更新状态 | [session.rs](../crates/app/src/session.rs) · [events.rs](../crates/app/src/events.rs) |
| `tt-ui` | 消息循环、输入焦点、托盘、Direct2D、DirectWrite、图像解码、语言包 | [host.rs](../crates/ui/src/host.rs) · [draw.rs](../crates/ui/src/draw.rs) |
| `tt-scheduler` | 日历、系统任务、提醒决策、唤醒诊断、运行凭据与执行去重 | [runner.rs](../crates/scheduler/src/runner.rs) · [调度说明](operations.md) |
| `tt-audit` | 倒计时、关机前可见应用、日志与登录/恢复提醒 | [prompt.rs](../crates/audit/src/prompt.rs) · [history.rs](../crates/audit/src/history.rs) |
| `tt-automation` | 预设校验、受保护的本地授权、录制、回放、停止和步骤记录 | [engine.rs](../crates/automation/src/engine.rs) · [storage.rs](../crates/automation/src/storage.rs) |
| `tt-automation-ui` | 预设、步骤、历史窗口与录制控制 | [library.rs](../crates/automation-ui/src/library.rs) · [预设说明](automation.md) |
| `tt-store` | 用户范围互斥、原子文件替换、配置与诊断日志 | [lib.rs](../crates/store/src/lib.rs) |
| `tt-lifecycle` | 配置版本、旧版交接、安装保护期和卸载数据清单 | [lib.rs](../crates/lifecycle/src/lib.rs) · [files.rs](../crates/lifecycle/src/files.rs) |
| `tt-updates` | 登录启动、GitHub 发布检查、文件校验和更新交接 | [lib.rs](../crates/updates/src/lib.rs) |
| `tt-setup` | 当前用户安装、路径与选项、安装清单、快捷方式、回滚和卸载 | [安装工程](../crates/setup) · [构建脚本](../scripts/rust/build.ps1) |

## 窗口与后台开销

- 普通启动打开主窗口，`--tray` 使用同一个用户配置的桌面实例。第二次打开会请求显示已有窗口。托盘不靠高频定时器检查每一条计划。
- 系统计划调用同一个 `TentTimer.exe` 的 `--run` 入口。它先验证参数、配置状态与登记信息。这个入口不启动第二个托盘或触发首次迁移。任务在独立进程中处理，提醒和预设按需创建窗口。`--tt-portable-update` 由更新流程专用。
- 界面以设备无关像素布局，命中区域与绘制共享尺寸、裁剪和镜像规则。原生编辑框负责文字输入。抽屉和弹窗拥有独立的命中层。布局编辑器将草稿放在正式视图的同一画布上，提交前不写入活动布局。
- 隐藏和最小化时停止帧计时、丢弃设备纹理和文字缓存。持续显示的星空复用两层纹理，静置时约每 250 毫秒请求一帧，窗口失焦时约每秒一帧。短时动画按需请求更快的刷新。系统减少动画偏好会关闭相应效果。这些间隔是刷新请求，实际显示频率受系统调度影响。
- 本地 PNG、JPEG 由 Windows Imaging Component 解码，WebP 使用 Rust 解码器。解码与可分离模糊在工作线程上串行进行。只接收仍与当前壁纸、模糊量相符的结果。限制输入文件大小、像素数与纹理分辨率。解码失败时保留默认背景。

## 数据与执行保护

`profile.json` 声明配置版本。导入流程先检查计划 ID 和日期、历史与预设，再接管登记。接管完成后先归档并暂停旧计划，再核对新计划。`detached.state` 存在时不接受执行请求。中断后按已写入的阶段重试，防止重新导入覆盖后续变更。原子的单文件写入不能替代跨文件、任务服务和注册表的事务，因此每个阶段都需要独立的重试和冲突检查。

计划执行区分操作意图和系统结果。记录一次关机请求不能证明主机已经断电，注册唤醒计时器也不能证明固件会唤醒机器。Windows 锁屏与解锁由系统处理。未确认解锁时不向桌面回放，未取得明确授权时不升级为强制关机或重启。

开发测试请用[隔离配置](../CONTRIBUTING.md)，不要把 `--run` 当作手动试运行开关。新旧版本的环境变量行为有差异。1.x 的数据目录重定向不能隔离系统登记，2.0 将重定向的配置作为测试用途。
