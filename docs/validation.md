# TentTimer 2.0 验证记录

[返回主页](../README.md) · [性能与测量方法](performance.md) · [升级指南](migration.md) · [English summary](#english-summary)

## 界面动效回归

v2.0.1 在 Windows 11 x64 上通过 **388 项常规测试**。另外用真实构建产物完成 6 项专项检查，覆盖安装体积、安装与保留数据重装、临时注册表下的完整卸载、计划服务可见的版本信息、拒绝降级和回滚，以及 2.0.0 客户端对新包的识别与便携版替换。测试采用隔离配置，没有执行真实电源操作。

### 画面提交与响应

在同一台电脑上交替运行 v2.0.0 和 v2.0.1 的 Release 测量构建。测试窗口为 1500 × 1000 像素，缩放为 125%。每版启动两次，分别采样 10 次抽屉开合、6 次暂停、6 次恢复、4 次「稍后使用」。按成功提交的画面统计不同的中间位置，不计起点和终点。

| 观测项目 | v2.0.0 | v2.0.1 |
| --- | ---: | ---: |
| 首帧提交时主窗口仍被合成器遮蔽 | 0 / 2 | 2 / 2 |
| 抽屉展开中间位置数，中位数 | 9 | 30 |
| 展开期间提交间隔，第 95 百分位 | 34.75 ms | 7.49 ms |
| 展开期间最大单步位移 | 228.81 DIP | 32.00 DIP |
| 抽屉收起中间位置数，中位数 | 9 | 25 |
| 暂停计划后换位的中间位置数，中位数 | 0 | 40 |
| 「稍后使用」至关于页恢复交互的首次提交 | 241–256 ms | 0.79–2.86 ms |

DIP 是与显示缩放无关的逻辑像素。上述时间和位置取自应用内部，不能用来推算屏幕实际帧率或输入到亮屏的总延迟。新建和编辑共用同一抽屉。前台动效结束后停止按刷新率请求画面，太空模式保留低频星光。

- 在测试进程中为每帧额外增加 20 ms 耗时并强制连续重绘约 1 秒。移除消息调度修正后，6 次提前重开全部丢失。恢复修正后，6 次关闭后的重开全部生效。
- 首轮采样在首次枚举进程时漏过初始窗口状态。改为从启动时直接跟踪目标进程，复测浅色与太空模式的主窗口启动和从托盘打开，各做 3 次。12 次都先观察到遮蔽，随后恢复显示并正常响应。
- 使用未加测量代码的正式便携包复查了计划开关和遮罩关闭。点击「稍后使用」或按 Esc 后约 45 ms 即可再次点击新建。另用离屏画面检查 150% 缩放下的自定义壁纸、按钮位置与遮罩退出。
- 减少动态效果、动画中反向收起、绘制前取消、连续换位、配置无法写入和输错后直接重试均有专项覆盖。测试只使用合成计划，不代表已验证特定机器的休眠、唤醒或关机行为。

## v2.0.0 首发验证

本次验证区分了本机 Windows 实际运行、隔离环境中的系统接口、注入的时钟及服务、尚未执行的硬件测试。以下检查在 Windows 11 x64 上完成，使用 TT v1.0.2 的正式发布文件、合成的用户数据和 2.0.0 的 Release 构建。测试没有对日常使用的系统执行电源操作、输入密码或修改现有计划。

本地工作区常规测试通过 **373 项**。从干净源码构建的最终双包通过 2 项打包专项，另通过 4 项隔离复测：实包安装与重装、旧版配置往返、可执行文件归属识别以及替换回滚。常规计数不包含这些专项、调度矩阵内的组合、窗口采样或发布后才能进行的公网文件核对。未测试的情形列在文末。

## 程序和界面

以下均为正式便携包在 150% 缩放下的窗口局部截图。左侧是鼠标悬停在警告图标时的紧凑布局，右侧是提醒秒数输入框及增减按钮。

![小窗提示图标与悬停状态](screenshots/compact-status.png)　![提醒秒数使用共用外框](screenshots/reminder-control.png)

| 检查项 | 验证方法与结果 |
| --- | --- |
| 程序启动 | 从便携包解压并启动程序，检查可响应窗口、版本、依赖和托盘。普通弹窗未关闭时，关闭消息与托盘点击均未绕过弹窗。 |
| 计划与计划抽屉 | 在真实窗口新建模拟计划并检查文件，取消修改时原内容不变。连续采样关闭过程，抽屉边缘只向退出方向移动，背景亮度不回跳。另测新建与编辑的外部点击、取消、关闭按钮、Esc、未保存提示、撤销删除和快速重复输入。 |
| 窄窗与数字输入框 | 从正式便携包运行主程序，在 150% 缩放、420 / 452 / 504 逻辑像素宽的窗口内分别检查静止和悬停的两个提示图标。两处底圈均为 54 × 54 像素。图形相对底圈的横向中心差为 0，纵向中心差不超过 0.5 像素。编辑 60 为 85，上下按钮分别得到 90、85。提醒秒数和空闲阈值分别改为 53、133 后不按回车，最小化并关闭。文件和恢复后的显示值一致。核对浅色、深色和特殊主题的焦点及悬停轮廓。 |
| 布局与语言 | 14 种语言逐项校验词条和占位符。检查 420 × 480 到 1200 × 800 之间六档窗口的页面和抽屉命中范围。使用 Direct2D、DirectWrite 离屏绘制主界面、日期、编辑、弹窗和布局工具。中文和阿拉伯语再按 100%、125%、150%、175%、200%、250% 检查紧凑黄底和图形的实际像素中心，涵盖静止、悬停信息图标和悬停警告图标三种状态。 |
| 主题与个性化 | 测试主题保存、应用、拖动调整位置及宽度、进入预览、放弃、撤销与重做。对工具栏和壁纸参数进行多轮拖拽取消，比较操作前后的像素和设置。关于页的隐藏互动只限活动窗口，核对输入重置、解锁、稍后启用和再次启动读取。不在文档中公开触发方式。 |
| 真实配置互通 | 使用 1.0.2 程序集保存四种操作、历史和 44 个布局模块，核对跨页、分组、隐藏、几何、网格、中文壁纸路径、提醒、空闲阈值和主题。导入后保留卸载、重装、再彻底卸载，检查每次结果。 |

界面配图来自独立测试数据。图中模拟状态、计划、提示和墙钟时间取决于截图时的配置。坐标和渲染测试不等于逐字逐像素检查了所有显示器、语言及显卡组合。

最终便携包另通过 **120 轮**窗口操作与托盘恢复。在太空模式下从同一便携包启动到托盘，连续观察 **60 分 02 秒**，717 次采样均确认主窗口保持隐藏且可响应。资源变化见[性能实测](performance.md#常驻与重复操作)。

## 调度和电源

- **顺序与接续**　[序列测试](../crates/scheduler/src/tests/sequences.rs)使用可控时钟，按 40 分钟间隔跨过午夜。枚举四种操作长度 1 至 4 的全部 340 种顺序，允许重复。每种组合测试一次性和每日计划，以及三种会话与授权情形。共 2,040 组，模拟重复到期回调、错过时段和次日接续。三轮结果一致。
- **结果核对**　首轮到期共 7,512 个事件，其中 4,424 个模拟完成、228 个模拟拒绝、2,672 个按规则跳过、188 个无法确认唤醒来源。每日计划的 3,756 个次日事件在模拟设备可用后正常接续。按预期跳过的危险操作不能计为实际执行成功。
- **系统任务**　通过真实 Windows 任务计划程序的 `TASK_VALIDATE_ONLY` 检查 32 个定义，每次核对测试任务名在验证前后均未登记。登记、更新、撤销和注入错误时的回滚使用隔离的测试后端。
- **时间与迁移**　单独用 1.0.2 程序集生成 16 个计划和 12 个检查点，覆盖 10 个启用、6 个暂停、延期计数和两条独立的强制重试授权。验证两种升级路径、15 个写入故障点、旧时间戳与时区偏移、已读和新提醒的区分。
- **提醒**　核对真实模拟倒计时窗口、进入活动提醒、超时推迟、取消和锁屏分支。Windows 锁屏、活动输入、拒绝普通关机的错误码和关机前后状态通过测试接口提供。没有向实际会话提交关机或重启。

## 自动化和日志

- 在独立测试目录使用旧版程序集及 Windows DPAPI 迁移两套预设、19 个步骤、两条绑定和测试执行记录，验证修改检测、重复迁移和授权失配后的降级。凭据后端使用测试替身。
- 在独立非交互桌面使用本项目创建的测试窗口，实测 UI Automation 控件识别、窗口移动后的重新匹配及定向窗口消息。向录制步骤转换器提供合成手势，覆盖左键、右键、双击、拖动、滚轮及中止。核对 17 条目标窗口消息的顺序和参数。未经授权的窗口不会用作测试对象。
- 验证关机审计的记录条件、程序过滤、去重、提醒水位、按日期和名称检索及保留策略。登录或恢复信号用夹具输入，未重启本机。

## 安装、卸载与更新

1. 通过安装器实际解包、校验和落盘流程，在临时位置测试默认路径解析、中文和空格、重复安装、保留数据、彻底清除、两次确认、升级与路径冲突。使用独立的内存注册表或短期测试子键和临时快捷方式，不写入用户正在使用的卸载项或启动项。
2. 两种卸载都注入撤销失败，检查任务执行阻断、配置保留、程序文件和快捷方式回滚及后续重试。检查无关文件、用户原始壁纸、硬链接及目录重定向的处理。
3. 从真实候选文件验证产品及版本标识、文件摘要、替换与失败回滚。用仅供隔离测试的更高版本包验证更新分支。该包不属于正式发布。
4. 构建与复测入口见[贡献指南](../CONTRIBUTING.md)和[发布核对](release.md)。长序列、真实发布产物、原生窗口和网络测试需要相应环境，默认测试命令会跳过带前置条件的用例。

## 仍需在专用设备验证

- 真实睡眠、休眠、固件计时唤醒、登录后的恢复、锁屏状态下的关机与重启，以及不同平台电源策略的差异。
- 日常 Windows 用户的计划任务登记、开机登录、应用管理器卸载、跨账户权限、Windows 凭据库和真实前台输入设备的完整联动。
- 在常用第三方程序中实际录制与回放，含不同完整性级别、焦点竞争、多显示器与实时 DPI 改变。使用专用账户和无敏感输入的应用。
- 多日常驻、冷开机、多种显卡与高负载时的表现。单机一小时的托盘测试和测量限制见[性能报告](performance.md)。

建议先在可恢复的单独账户或测试机检查两种卸载模式，再用测试机的实际电源状态确定可测项目。先验证无预设唤醒，再测试需解锁的预设。由测试人员亲自完成系统验证，核对历史中同一计划仅执行一次。最后在所有文档都已保存、无其他用户工作时，单独检查非强制与明确授权的失败重试。只在 Windows 事件、应用记录和实际物理状态互相印证时判断唤醒或关机成功。

## English summary

For **v2.0.1**, all 388 standard tests passed. Six additional checks covered the packaged files, setup, uninstall, version detection and the 2.0.0 update path. At 125% display scaling, the median number of intermediate drawer positions rose from 9 to 30 across ten openings per build. The 95th percentile of application submission intervals during opening fell from 34.75 to 7.49 ms. The uninstrumented portable build accepted another click about 45 ms after dismissing the theme invitation. These are local application measurements. Display scanout and real hardware power transitions were outside this test.

**v2.0.0 baseline**

All 373 standard workspace tests passed locally. Checks requiring external fixtures, a specific desktop or a public release are counted separately. Release binaries were launched on Windows 11 x64 with separate test profiles. UI checks covered the schedule drawer, compact status icons, number fields, themes, layout gestures, localized hit targets and tray behavior. The final portable binary passed 120 UI cycles and stayed hidden and responsive through 717 samples over an hour in the tray. The scheduling matrix covered 2,040 combinations using a controlled clock. Windows Task Scheduler validated definitions without registering live jobs. Migration tests used genuine 1.0.2 assemblies and synthetic data. Setup tests wrote real files into isolated locations with test registration backends.

Hardware wake and shutdown, real login and lock transitions, live task registration, physical input capture, production credential storage and the full third-party automation sequence remain unverified on the host. For hardware-dependent checks, use a recoverable test machine and verify both OS events and application history.
