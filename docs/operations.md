# Windows 调度、电源与关机记录

本页供维护者核对运行边界和回归范围。入口在 [应用会话](../crates/app/src/session.rs)，调度器通过 [Effects](../crates/scheduler/src/model.rs) 请求倒计时、关机前记录和唤醒后自动化。修改任何一个入口时，都要验证托盘常驻进程与 Windows 触发的短进程同时运行的情况。

## 一个时间点至多提交一次

1. [日历](../crates/scheduler/src/calendar.rs) 使用本地日期和时间计算单次与每周计划。星期日编号为 0。夏令时跳过的时刻使用跳变前的偏移换算，保留分钟数。重复时刻只取第一次。用户选择的相对推迟保留绝对时间，跨时区后仍按原先推迟的时长执行。
2. 命令行只接受 `--run <UUID> --at <Unix 秒> --plan <64 位十六进制摘要> [--weekly]`。摘要涵盖计划 ID、操作、日期或星期、时间、唤醒预设 ID、触发时间、每周标志和适用的锁屏重试许可。它用来识别过时的注册，任何能读写同一用户配置的程序都能重算。旧版缺少摘要的参数仅供注册识别和迁移。
3. [执行器](../crates/scheduler/src/runner.rs) 从当前配置重新解析本次到期时间，核对实际注册的宿主、账户、启用状态和命令。每周任务检查原始锚点能否覆盖本次，已触发的单次任务不要求 Windows 还能提供下一次时间。安装或迁移写入 `activation.json` 时，`NotBefore` 是包含端点的最早允许时间，旧检查点、推迟任务和每周锚点都必须受此限制。提前超过 2 秒忽略，迟到超过 5 分钟记录跳过。已按时进入倒计时的操作另有受限的交互时长，计时界面拒绝过期点击。
4. 电源提醒按配置目录、计划 ID、到期秒数争取唯一展示权。等待用户选择时释放编辑通道，允许修改、暂停和删除。提交时再次核对计划、配置、执行窗口和检查点。先持久化单次计划的停用状态或重复计划的消费进度，再请求系统操作。唤醒也先消费再等证据。清空历史不会清空进度。进程在消费后异常退出可能漏掉一次操作，恢复时不会据此重发电源请求。
5. [恢复处理](../crates/scheduler/src/recovery.rs) 只在有限范围内补记遗漏，最多回看 31 天。它可以修复可识别的失效注册，保留 Windows 侧暂停状态。遇到运行中、归属不明或无法读取的任务，保留现场。恢复助手仅允许提交带摘要的唤醒回调。

回归入口包括 [时间、跨夏令时及参数向量](../crates/scheduler/src/tests/calendars.rs)、[配置、并发、消费进度与恢复](../crates/scheduler/src/tests/service.rs) 和 [倒计时期间改动、重复触发与迟到](../crates/scheduler/src/tests/dispatch.rs)。

## Windows 注册与迁移

[任务定义](../crates/scheduler/src/task_xml.rs) 使用当前用户交互令牌和最低运行权限。定时触发器不启用 `StartWhenAvailable`。每周任务保留本地日历，推迟一次时可以同时带有单次触发器与后续每周触发器。仅在唤醒计划上请求 `WakeToRun`。

新任务名采用 `TentTimer-v2-<32 位计划 ID>`。旧版卸载器按旧任务名清理，无法按该名称删到新任务。正常运行时发现同一计划的 `TentTimer-<ID>` 或 `NapPilot-<ID>` 仍在，会报告冲突，停止修复和执行该计划，避免两个版本重复发起电源操作。

[迁移](../crates/scheduler/src/migration.rs) 和常规[卸载](../crates/scheduler/src/registration.rs) 按已有计划 ID 在任务计划程序根目录定点检查。修改前核对产品标识、账户或 SID、登录类型、运行权限、单个执行动作、参数和宿主路径。旧名称 NapPilot 只适用于兼容迁移场景。迁移时对照清单检查运行记录、任务触发器及启用状态。应用与 Windows 任一方已停用的计划，迁移后仍停用。保留数据卸载时将 Windows 侧的停用状态写回计划，避免重装后自行恢复。

已初始化的 v2 丢失 `schedules.json` 时停止派发和写入，避免用新清单覆盖恢复线索。只有用户明确卸载且清单丢失或无法解析时，才用 [Windows 任务集合](https://learn.microsoft.com/en-us/windows/win32/api/taskschd/nf-taskschd-itaskfolder-gettasks) 在根目录按规范的 v2 任务名筛选。此时无法重算原计划摘要，会额外核对任务名称与命令中的 ID、当前格式参数、执行路径和触发器结构。其他账户与其他安装保留，正在运行或回调异常的任务会中止清理。该路径仅供卸载解除注册，不能授权执行或重建计划。清单损坏时需恢复有效的用户数据后再使用。

迁移先以仅新建方式写入禁用的新任务，回读后才暂停旧任务、同步启用状态并移除旧名称。原定义没有 `Data` 时，临时用该字段存放本次迁移的随机标记，以便创建结果未返回时确认任务归属。已有数据原样保留。该字段的用途见 [Microsoft 任务计划程序文档](https://learn.microsoft.com/en-us/windows/win32/taskschd/taskschedulerschema-data-tasktype-element)。

宿主变化的判定见 [安装身份](../crates/scheduler/src/native/install.rs)。安装、便携移动和明确的安装接管分别有自己的条件，路径、版本资源、标记和安装清单用于限定适用范围。这些检查不能证明文件经过发布者数字签名。验证时不启动发现的旧程序。配置写入和 Windows 任务更新没有共同事务，失败时以回读结果为依据，尽力撤销自己的改动。遇到并发替换、权限变化或服务不可用，应保留冲突对象并检查错误后再试。

[迁移与撤销测试](../crates/scheduler/src/tests/migration.rs) 覆盖同名冲突、其他账户、额外动作、外部暂停、安装接管和写入后 RPC 报错。[COM 定义测试](../crates/scheduler/src/native/tasks.rs) 在内存创建禁用的 `ITaskDefinition`，交给 Windows 解析后回读，不打开任务文件夹或注册任务。

## 倒计时与锁屏关机

- 关机和重启的自定义提醒上限为 600 秒。开启活跃使用保护后，即使常规提醒为零，检测到正在使用也会显示 120 秒提醒。休眠类操作的活跃提醒同样为 120 秒。用户可继续、取消本次，或推迟 10、30、60 分钟。
- 提醒绑定本次开始时的模拟设置。显示前读到不一致的模式按提醒失败处理。开始时或提交前任一次读到模拟模式，该次操作均不能发出真实电源请求。
- 选择推迟时长超时，或处于活跃提醒且无人确认，默认推迟 10 分钟。关机和重启连续自动推迟最多 3 次，再次需要自动推迟就跳过本次。手动推迟重置计数。普通提醒到时允许继续，提交前还会检查桌面、解锁变化与输入状态。锁定状态不采样输入，无法判断当前会话时采取保护措施。
- [普通关机和重启请求](../crates/scheduler/src/native/power.rs) 不附加强制关闭选项。只有 Windows 返回 1271 时才考虑一次锁屏重试。保存计划时的配对提示仅供参考。[运行时核验](../crates/scheduler/src/pairing.rs) 要求该操作有明确许可、仍在执行窗口、同次登录的真实唤醒证据有效、前序唤醒距离本次不足 24 小时，且中间没有破坏配对的操作。最新恢复记录须能追溯到匹配的非 S0 唤醒，恢复时间最迟为相应计划后 60 秒。重试前要求桌面仍锁定。
- 获准的重试包含 `SHUTDOWN_FORCE_SELF`，当前用户未保存的工作有丢失风险。代码不请求强制关闭其他用户会话，也不请求提权。Windows 接受请求后，仍可能因系统状态或其他会话而未完成关机。

可用 [运行时分支测试](../crates/scheduler/src/tests/dispatch.rs) 搜索 `retry_denied`、`automatic_retries`、`desktop_transitions`，用 [提醒窗口测试](../crates/audit/src/prompt.rs) 核对倒计时边界。

## 唤醒证据与睡眠预检

[证据解析](../crates/scheduler/src/evidence.rs) 区分按计划唤醒、原已运行、其他来源、无法确认和恢复过晚。任务名必须匹配根目录完整名称。迁移会保留已有计划的重试选择，但升级前旧任务的唤醒来源不能证明新任务已按时唤醒。如果关机或重启依赖前序唤醒，建议在这组计划完成后再升级。仅凭接近计划时间、列出的计时器或 `SystemEventsBroker` 名称，均不足以确认唤醒来源。系统发出恢复通知与事件日志实际可读之间可能有延迟，执行器按有限次数复查。确认恢复过晚时跳过亮屏和预设。其他结果交给 [自动化策略](../crates/automation/src/engine.rs) 再核对，只有用户允许电脑已醒时运行，真实预设才可能在未确认本计划唤醒时继续。

[监视器](../crates/scheduler/src/monitor.rs) 合并系统通知并在恢复后使旧的睡眠转换失效。有待执行唤醒计划时，进入睡眠或休眠前检查最近一项的注册、当前供电策略和硬件能力。计划至少要留出 45 秒，且 Windows 已列出对应计时器或备用唤醒计时器已获接受。在写入跨进程睡眠请求标记前复查设置、最近任务及剩余时间。备用计时器依赖持有句柄的进程。接受计时器只表示系统接收了请求，固件仍可能无法按时恢复。

支持 S3 时优先请求普通睡眠。在仅支持现代待机的设备上，按用户设置选择原生睡眠或可用的休眠。若原生请求报错，不再发送第二次电源请求。监视器处理系统发起的现代待机转换时，还会排除模拟模式、最近已自行请求睡眠、自动化仍在运行和没有待唤醒计划等情形。

回归见 [合成事件、供电分支和预检时序](../crates/scheduler/src/tests/verification.rs) 及 [通知合并与复查周期](../crates/scheduler/src/monitor.rs)。

## 关机前应用记录

[应用记录](../crates/audit/src/lib.rs) 需要单独开启，仅处理对应的关机或重启请求。真实记录在提交前采集并写入，提交后按系统返回结果更新。采集或归档失败不会重新触发电源请求。模拟执行和隔离实例禁止采集真实应用。

[采集器](../crates/audit/src/capture.rs) 根据当前会话窗口获取应用名称、进程文件名、图标和响应状态等有限信息，不记录窗口标题、文档内容或可执行文件完整路径。忽略名单按文件名匹配，最多 200 项。单次记录最多 128 个应用，每个图标最多 12 KiB。记录可能含有敏感的应用使用信息，收集故障材料前请先检查并脱敏。

[存储](../crates/audit/src/archive.rs) 位于配置目录的 `shutdown-audit` 下。记录默认保留 30 天，允许 1 至 365 天，最多 500 条。清空记录保留偏好设置，延迟返回的完成通知不会恢复已删除条目。偏好损坏时不套用更短的默认保留期清理。登录和恢复后的提醒独立开关，登录提醒要求记录早于本次登录。[提醒](../crates/audit/src/reminders.rs) 在窗口打开时才提交已展示时间，同一条不会因两个通知相继到达而重复展示。默认关闭时不启动提醒线程。只开启程序检测时，托盘启动后执行一次保留期限检查，不驻留提醒线程。会话锁定时等待系统通知，避免持续查询桌面状态。登录初期如果 [Windows 会话服务尚未就绪](https://learn.microsoft.com/windows/win32/api/wtsapi32/nf-wtsapi32-wtsregistersessionnotification)，[监听器](../crates/scheduler/src/native/listener.rs) 对失败的订阅最多重试四次，成功后重新核验待展示记录所需的桌面状态。

回归见 [隔离、记录格式、隐私与并发测试](../crates/audit/src/tests.rs)、[历史界面](../crates/audit/src/history.rs) 和 [日期筛选](../crates/audit/src/date.rs)。

## 本地验证与限制

在 Windows 上从工作区根目录运行以下命令。先按项目说明准备 Rust 和依赖，测试进程需要能读取当前用户 SID、创建用户范围的互斥量和调用 COM。

```powershell
cargo test -p tt-scheduler -p tt-audit
cargo clippy -p tt-scheduler -p tt-audit --all-targets --no-deps -- -D warnings
```

[操作组合测试](../crates/scheduler/src/tests/sequences.rs) 默认检查同一分钟、相隔 1 分钟或 2 分钟的 48 组计划，以及跨午夜的代表性序列。完整矩阵会逐个创建 2,040 个临时配置，单独运行。它覆盖由唤醒、睡眠、重启和关机组成的全部 340 种长度为 1 至 4 的序列，分别验证单次和每天重复计划，并区分正常可用、无人值守及明确允许配对重试三种情形。每日计划还会重复投递次日的回调。

```powershell
cargo test -p tt-scheduler --lib sequence_matrix -- --ignored --test-threads=1
```

可选环境变量 `TT_SCHEDULER_QA_MATRIX` 指定尚不存在的 CSV 文件绝对路径。完整矩阵全部通过后才会新建该文件，按场景列出预期和观察到的历史结果、模拟系统调用、提醒次数、锁屏重试、漏执行次数及次日执行次数。连续两次唤醒相隔 40 分钟时，先前的事件已超出 10 分钟实时观察窗口，第二条允许记录为 `WakeUnconfirmed`。后续锁屏重试仍需对原始计划时间独立验证。

验证旧版迁移与新便携版识别时，另行准备可信的发行文件。将 `TT_SCHEDULER_QA_V1` 指向 1.0.2 的 `Resources\current\TentTimer.exe`，`TT_SCHEDULER_QA_V2` 指向 2.0.0 的 `TentTimer.exe`，`TT_SCHEDULER_QA_DIR` 指向已有的专用临时目录。三项均使用本地绝对路径。[版本资源与标记测试](../crates/scheduler/src/tests/migration.rs) 只复制文件、构建临时目录结构并读取版本资源，不启动这些文件。它还检查错误文件名、错误版本、缺失旧版启动器和无效便携标记均无法通过识别。

```powershell
cargo test -p tt-scheduler --lib release_host_identity -- --ignored --test-threads=1
```

这些测试使用临时配置、内存任务后端、可控时钟、合成事件与离屏界面。需要保存界面样例时，将 `TT_AUDIT_QA_DIR` 指向专用空目录。调度器的 `Scheduler::isolated` 强制模拟并使用内存注册。日常设置里的 `DryRun` 仍允许管理真实 Windows 任务，不能代替隔离测试。

自动测试没有在真实任务计划程序中创建或执行任务，没有读取个人应用清单和真实恢复日志，也没有实际锁屏、关机、重启、睡眠、休眠、固件唤醒或驱动桌面输入。可额外使用 Windows 计划任务服务的 [TASK_VALIDATE_ONLY](https://learn.microsoft.com/windows/win32/api/taskschd/ne-taskschd-task_creation) 单独校验合成 XML，仅传 `0x1`，不组合其他标志。COM 定义回读与服务语法校验只能证明当前系统可以解析对应 XML。要核实跨账户权限、Windows 服务实际注册、锁屏返回 1271、S3/S4/S0、电池策略和硬件恢复，仍需在获准的独立环境中逐项验证。
