# TentTimer 2.0 性能实测

[返回主页](../README.md) · [验证范围](validation.md) · [English summary](#english-summary)

以下对比使用同一台 Windows 11 x64 电脑（24 个逻辑处理器）、官方 v1.0.2 与同一份 2.0.0 源码的 GNU x64 Release 构建。运行对比使用独立的空计划模拟配置，屏幕缩放 150%，窗口客户区为 1,800 × 1,200 像素。最终下载文件的大小和安装目录大小取正式候选包；运行对比取同一份源码早先构建的候选程序。

## 下载、解压和安装

按文件逻辑大小计算，1 MiB = 1,048,576 字节。安装目录不含个人配置和目录外的快捷方式。旧版的安装布局按其实际下载包中的载荷和更新缓存核对；新版由安装器在临时目录真实落盘后统计。新安装目录中用于保存安装位置的文件大小会随路径略有变化。

| 指标 | v1.0.2 | v2.0.0 | 减少 |
| --- | ---: | ---: | ---: |
| 便携版 ZIP | 87.95 MiB | 1.99 MiB | 97.7% |
| 安装程序 | 95.59 MiB | 3.62 MiB | 96.2% |
| 便携包完整解压 | 207.85 MiB | 3.76 MiB | 98.2% |
| 安装目录（包含旧版更新缓存） | 296.57 MiB | 5.44 MiB | 98.2% |
| 安装目录（不计旧版更新缓存） | 208.28 MiB | 5.44 MiB | 97.4% |

旧安装布局中，.NET 和 Windows Desktop 运行库占约 153.71 MiB，旧更新包缓存约 88.29 MiB，Avalonia 与渲染组件另占约 28.51 MiB。新版使用系统的 Win32、Direct2D 和 DirectWrite，不再随包分发旧运行库或更新包缓存。

## 启动

每版启动 7 次，计时从创建新进程开始，到主窗口首次能响应探测消息为止。保留 Windows 文件缓存。未测量系统刚重启后的首次冷启动。

| 指标 | v1.0.2 | v2.0.0 |
| --- | ---: | ---: |
| 启动中位数 | 1,672 ms | 214 ms |
| 7 次的最小值至最大值 | 1,338–2,573 ms | 206–252 ms |
| 启动至窗口可响应时的累计读取量，中位数 | 236,354 B | 108,072 B |
| 启动至窗口可响应时的累计写入量，中位数 | 1,342 B | 313 B |

启动中位数缩短 **87.2%**。I/O 使用 Windows 的进程计数器，包含文件缓存等访问，不能换算为物理磁盘实际读写。

## 稳态资源占用

每个采样点统计主程序及同一进程组的启动器和子进程。内存分别报告工作集和私有提交的采样均值，CPU 按整台机器的逻辑处理器数折算。每项、每版取连续 60 秒、121 个样本；太空模式前台和最小化两项仅使用**双方状态持续一致的前 25 秒、51 个样本**。按前台、失焦、最小化或隐藏到托盘的实际窗口状态校验样本，不拼接中断前后的数据。

| 主题 / 状态 | 平均工作集，MiB（旧 → 新） | 工作集减少 | 平均私有提交，MiB（旧 → 新） | 整机 CPU（旧 → 新） | I/O 读取，B（旧 → 新） |
| --- | ---: | ---: | ---: | ---: | ---: |
| 浅色 · 前台 | 224.87 → 53.36 | 76.3% | 194.60 → 66.15 | 0.0130% → 0.0000% | 8 → 2 |
| 浅色 · 失焦 | 222.83 → 51.93 | 76.7% | 194.13 → 66.49 | 0.0184% → 0.0000% | 8 → 2 |
| 浅色 · 最小化 | 227.06 → 31.88 | 86.0% | 196.25 → 11.87 | 0.0065% → 0.0000% | 6 → 0 |
| 浅色 · 托盘 | 229.42 → 32.10 | 86.0% | 193.77 → 11.63 | 0.0043% → 0.0000% | 0 → 0 |
| 太空 · 前台 | 226.53 → 53.26 | 76.5% | 216.35 → 72.41 | 0.1093% → 0.0130% | 4 → 0 |
| 太空 · 失焦 | 233.55 → 53.27 | 77.2% | 217.18 → 72.27 | 0.0108% → 0.0054% | 6 → 2 |
| 太空 · 最小化 | 233.81 → 32.13 | 86.3% | 215.40 → 13.04 | 0.0104% → 0.0000% | 2 → 0 |
| 太空 · 托盘 | 240.02 → 32.34 | 86.5% | 231.74 → 11.62 | 0.0011% → 0.0000% | 0 → 0 |

两版在这些稳态窗口均未观测到新增写入字节。CPU 数据为采样区间两端的累计进程时间差；表中的 0 表示在该时段和计数器分辨率下未观测到增长，不表示程序在所有负载下都不占 CPU。v2 的测试配置不登记真实 Windows 任务，也不运行生产环境中的调度监视。功能和调度的隔离测试另见[验证记录](validation.md)。

## 常驻与重复操作

从最终便携包在独立非交互桌面以太空模式启动到托盘。连续观察 **60 分 02 秒**，717 次采样均确认主窗口保持隐藏且可响应，最大采样间隔 5.13 秒。工作集在 **15.31–16.39 MiB** 之间，句柄从 154 降至 153；区间内累计进程 CPU 时间增加约 0.016 秒，进程 I/O 计数器没有新增读取或写入字节。

同一程序另通过 **120 轮**抽屉开合、主题切换、关闭到托盘及恢复，隔离计划内容每轮保持不变。以首尾各五轮中位数比较，恢复窗口后的工作集从 70.59 MiB 增至 76.72 MiB，总句柄从 528 降至 519，GDI 对象保持 58 个。这些有限样本不能判定是否存在长期内存泄漏。

单机、空计划、有限时长的测试不能代表不同显卡、多显示器、重负载、长时间主动使用，以及安装在不同硬件上的真实电源行为。

## English summary

On one Windows 11 x64 PC, the portable archive shrank from **87.95 to 1.99 MiB**, the installer from **95.59 to 3.62 MiB**, and installed files excluding the old updater cache from **208.28 to 5.44 MiB**. The median time from creating a new process to its window responding fell from **1,672 to 214 ms** across seven launches per build, without flushing the Windows file cache. This was not a post-reboot cold-start test.

The complete process group averaged **224.87 to 53.36 MiB** in the light foreground and **229.42 to 32.10 MiB** when the light window was closed to the tray. The table above covers eight window states, private commit, CPU normalized across the machine, and process I/O counters. Space foreground and minimized used matched, continuous 25-second windows; the other states used 60 seconds. The isolated 2.0 profile disables live task registration and monitoring. These figures do not represent physical disk I/O or a full hardware and workload benchmark.

The final portable binary stayed hidden and responsive at all 717 samples in a 60-minute tray test on a non-interactive desktop. Its working set was 15.31–16.39 MiB. It also completed 120 UI and tray-reopen cycles without changing the test schedules.
