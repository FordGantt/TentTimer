# 贡献指南 · Contributing

欢迎用中文或英文报告可复现的问题、完善翻译和提交改动。若问题可能涉及安全漏洞或数据泄露，请先阅读 [SECURITY.md](SECURITY.md)。

## 开发环境

- 使用 Windows 11 x64、Git、x64 [PowerShell 7.4 或以上](https://learn.microsoft.com/powershell/scripting/install/installing-powershell-on-windows) 和 [.NET 10 SDK](https://dotnet.microsoft.com/download/dotnet/10.0)。SDK 版本以 [global.json](global.json) 为准。同一功能带内可使用更新的修补版本，打包前请核对运行时清单。
- 从源码根目录运行 `dotnet --version`，确认实际选用的 SDK。使用 `dotnet --list-sdks` 检查多个版本的安装情况。使用仅解压的 SDK 时，请将其路径放到**当前终端**的 `PATH` 首位并设置 `DOTNET_ROOT`。
- 使用 [nuget.config](nuget.config) 指定的 NuGet 官方源。首次还原和漏洞检查需要网络。打包使用仓库内的 [.NET 工具清单](.config/dotnet-tools.json)，无需全局安装 Velopack。

## 仓库结构

| 位置 | 内容 |
| --- | --- |
| [TentTimer.slnx](TentTimer.slnx) | 应用、核心、两个平台适配层和对应测试 |
| [src/TentTimer.App](src/TentTimer.App) | Avalonia 桌面窗口、视图模型、通知、个性化和启动流程 |
| [src/TentTimer.Core](src/TentTimer.Core) | 计划计算、执行与恢复、自动化、日志、存储与本地化 |
| [src/TentTimer.Platform.Windows](src/TentTimer.Platform.Windows) | Windows 任务计划、唤醒来源、会话、桌面交互与电源接口 |
| [src/TentTimer.Portable](src/TentTimer.Portable) | 便携版入口，打包时用 SDK 编译器和 Windows 自带的 .NET Framework 4.x 程序集构建。使用与主程序相同的图标和版本资源 |
| [src/TentTimer.Platform.Mac](src/TentTimer.Platform.Mac) | 保留的独立平台适配层。当前仅发布 Windows x64 |
| [tests](tests) | 每个工程对应的测试和隔离的 Avalonia 窗口用例 |
| [assets](assets) · [docs](docs) | 应用图标、说明徽章、使用文档和公开示例截图 |
| [scripts](scripts) · [.github](.github) | 本地脚本、持续集成、候选包构建和反馈模板 |
| [third_party](third_party) | 随包依赖清单、许可原文与署名 |

## 编译和测试

在根目录执行以下命令。构建脚本按锁文件还原，生成 Release，并对每个测试工程检查实际执行数量和结果。测试使用 xUnit.net v3 和 Microsoft.Testing.Platform，结果输出为 TRX。测试失败或跳过时，请先复现原因。

```powershell
pwsh -NoProfile -File ./scripts/Build.ps1
```

- 编译输出在 `artifacts/bin/`，中间文件在 `artifacts/obj/`。每轮测试结果单独保存在 `artifacts/tests/`。测试报告可能包含本地路径、账户名和计算机名，勿直接上传。
- 需要界面证据时，改用 `./scripts/Build.ps1 -Screenshots`。测试在 Avalonia Headless 中用 Skia 渲染实际控件，使用专用临时数据、固定时间和模拟后端。查阅本轮 `screens/` 中的示例，只选取人工复核过的画面。
- 变更功能前补充可复现的测试。调度测试使用可控时钟，覆盖重复触发、错过计划、取消与跨日。涉及用户操作时，检查窗口缩放、深浅主题、简体中文和英文。
- 不要在日常电脑上用真实关机、重启、睡眠、强制关闭应用或自动回放验证代码。普通应用的「模拟模式」仍会保存计划并登记 Windows 任务。只修改数据路径也不能隔离系统任务、启动项或设备。相关端到端操作请使用带快照的专用环境。
- 新增文案要检查 [基础语言文件](src/TentTimer.Core/Localization)和[高级设置翻译](src/TentTimer.App/Advanced/Locales)的键、插值参数和回退行为。保持已有数据兼容，涉及路径或配置变化时提供迁移测试。

## 修改依赖与版本

直接依赖版本统一维护在 [Directory.Packages.props](Directory.Packages.props)。构建脚本会在运行测试期间关闭 [Microsoft.Testing.Platform 遥测](https://learn.microsoft.com/en-us/dotnet/core/testing/microsoft-testing-platform-telemetry)，结束后恢复原有环境。仅在有意调整依赖或 SDK 时执行以下命令，并审核各工程 `packages.lock.json` 的变化。

```powershell
dotnet restore TentTimer.slnx --configfile nuget.config --force-evaluate
dotnet package list --project TentTimer.slnx --include-transitive --vulnerable --no-restore
dotnet package list --project TentTimer.slnx --include-transitive --deprecated --no-restore
```

重新验证运行时清单和许可文件，具体步骤见[第三方声明](third_party/README.md)。产品版本、名称和作者在 [Directory.Build.props](Directory.Build.props) 中维护。更改版本后运行 `./scripts/Sync-Version.ps1` 并补充 [CHANGELOG.md](CHANGELOG.md)。检查截图是否仍与产品一致。打包步骤参见[发布核对清单](docs/release.md)。

## 提交前

1. 从 `main` 创建一个范围清晰的分支，遵循 [.editorconfig](.editorconfig)。将系统接口放在相应平台层，界面与计划逻辑分开。
2. 只暂存与本次改动有关的文件。检查 `git diff --cached` 并运行 `./scripts/Test-Repository.ps1`。手工复核文本、图片和元数据中是否有隐私、密钥或无权分发的内容。
3. 说明需求、影响范围、验证方式和仍未覆盖的情况。涉及界面的改动请用示例数据提供前后对比，注明缩放比例。保留原始许可与署名。

## English quick reference

Use a feature branch from `main`, x64 PowerShell 7.4+ and the .NET 10 SDK in `global.json`. Run `./scripts/Build.ps1` for a locked Release build and all tests. Add `-Screenshots` for test captures under `artifacts/tests/`. Use simulated services in tests. A custom profile alone does not isolate Windows tasks, startup entries or power operations.

Review the staged diff and run `./scripts/Test-Repository.ps1`. Only submit redacted sample data. Explain the change, verification and remaining risks. For sensitive findings use the [security policy](SECURITY.md). Include attribution and evidence of redistribution rights for any new assets.
