# 版本与发布核对清单

[项目首页](../README.md) · [构建指南](../CONTRIBUTING.md) · [安装与迁移](installation.md) · [第三方许可](../third_party/README.md)

构建、生成候选包和对外发布是三个独立步骤。程序固定从 `FordGantt/TentTimer` 的 GitHub Releases 读取稳定版。任何本地命令、普通代码提交或版本标签都不会自动创建公开 Release。

## 1. 检查待发布的源码

- 核对当前分支、变更范围与 [CHANGELOG](../CHANGELOG.md)。检查 [LICENSE](../LICENSE)、[NOTICE](../NOTICE) 的原始署名，以及本次新增或改变的素材和依赖。
- 在 [Directory.Build.props](../Directory.Build.props) 维护唯一的产品版本 `X.Y.Z`。应用显示为 `vX.Y.Z`，Windows 文件版本为 `X.Y.Z.0`。运行 `./scripts/Sync-Version.ps1` 同步当前版本标记，保留历史版本记录。新版截图需重新渲染并人工确认。
- 在暂存文件后运行 `./scripts/Test-Repository.ps1`。复核 `git diff --cached`，逐张检查图片中的用户名、文件路径和私人内容，同时检查图片元数据。不得提交真实计划、录制、日志、调试包、旧仓库、证书或签名密钥。
- 从干净的源代码目录还原锁定依赖。确认没有借用上一次发布残留的二进制文件。根据[贡献指南](../CONTRIBUTING.md)核对 NuGet 安全公告及弃用报告。
- 用独立测试数据核对新建、修改、暂停和取消计划。验证重复计划错过一次后的恢复、唤醒来源核对、强制重试的授权边界、自动化步骤的取消与超时。模拟通过不能证明某台电脑一定支持定时唤醒。

## 2. 构建候选包

在 Windows x64 的 PowerShell 7.4+ 中，从仓库根目录运行以下命令。

```powershell
$version = ([xml](Get-Content -Raw Directory.Build.props)).Project.PropertyGroup[0].Version
./scripts/Pack-Release.ps1 -Tag "v$version"
Get-Content ./artifacts/release/SHA256SUMS.txt
```

脚本核对标签、文档、构建、测试结果和 Windows 文件属性。打包时再次按锁文件还原应用依赖，在独立目录内编译自包含程序，避免复用测试阶段带调试信息的中间文件。脚本按 [runtime.json](../third_party/runtime.json) 核对依赖和许可，再用本地工具清单指定的 Velopack 打包。便携 ZIP 和安装器嵌入的应用包都与自包含程序逐文件比对。工具默认不分发崩溃转储工具和调试符号。安装器校验针对当前版本工具生成的未签名文件。

只有命令成功退出时，`artifacts/release/` 中的以下五个文件才可用于本次复核。换版本前将上次结果移到其他目录。

| 文件名模板 | 交付内容 |
| --- | --- |
| `TentTimer-vX.Y.Z-Windows-x64.zip` | 便携版，顶层含 `TentTimer.exe`、`Resources/` 和中英文 `README.txt` |
| `TentTimer-vX.Y.Z-Setup-x64.exe` | Windows x64 安装程序 |
| `releases.win-x64.json` | Windows 更新清单，保留原文件名 |
| `TentTimer-X.Y.Z-win-x64-full.nupkg` | 清单引用的完整更新包，保留原文件名 |
| `SHA256SUMS.txt` | 上述四个文件的 SHA-256 校验值 |

维护[便携版快速指南](portable/README.txt)时同步修改中英文。运行 `./scripts/Sync-Version.ps1` 会更新指南首行版本。打包脚本校验产品、版本和作者，使用带 BOM 的 UTF-8 和 Windows 换行写入 ZIP 顶层，再比对归档内外的文件摘要。解压后用记事本检查文字、文件名和链接。指南随 ZIP 分发，不写入安装程序或自动更新包。

公开发布时，将五个文件放入同一个正式 Release。程序通过 `releases.win-x64.json` 查找完整包，文件名、版本、长度和摘要必须一致。不要把更新清单或完整包再压入用户下载的 ZIP。便携版的顶层入口只负责启动 `Resources/current/TentTimer.exe`。在线更新替换内部程序，若改动了顶层启动器，需要提示便携版用户重新下载 ZIP。

确认正式版在 GitHub 上标为 Latest，标签使用 `vX.Y.Z`。从 `/releases/latest/download/releases.win-x64.json` 匿名读取清单，再按清单中的版本访问同仓库的 `/releases/download/vX.Y.Z/<完整包文件名>`。发布后按这个顺序核对两项附件，避免新版本上线时下载到与清单不匹配的包。检查过程无需列举仓库的所有 Releases。

发布前确认 `.github/ISSUE_TEMPLATE/bug_report.yml` 位于默认分支且已启用 Issues，实测「关于 → 反馈问题」打开缺陷表单、「关于 → 项目主页」打开正确的公开仓库。仓库地址集中在 [AppInfo.cs](../src/TentTimer.App/AppInfo.cs)。

程序版本和依赖由清单固定。打包时间戳等因素可能改变不同批次的文件摘要。请为每次最终分发的文件重新核对摘要。

## 3. GitHub Actions 的权限与边界

| 工作流 | 触发方式 | 结果 |
| --- | --- | --- |
| [Windows CI](../.github/workflows/ci.yml) | 主分支 `main` 收到提交、拉取请求或手工触发 | 检查仓库、编译并测试。 |
| [Windows release candidates](../.github/workflows/package.yml) | 创建或更新与产品版本完全一致的稳定版本标签 `vX.Y.Z` | 重新验证并构建，上传五个文件作为 Actions 的限时审核产物，保留 14 天。 |

工作流仅申请源码读取权限，检出后不保留访问凭据。审核产物可能对有权限查看工作流的人可见。公开仓库的候选包也应先通过分发权利和隐私检查。不要把正式签名凭据传给来自外部的拉取请求。

## 4. 对外分发之前

- **角色图稿与截图**　核对发布者使用和允许他人再分发图标、衍生尺寸及含图标截图的权利。ChatGPT 生成来源见 [NOTICE](../NOTICE)。保留素材来源和许可依据。若缺少必要授权，使用权利明确的素材并重新生成图标、截图与程序包。
- **运行时与组件**　复核字体、原生库、安装器和 Windows 运行时的随附声明。检查 [Microsoft .NET Library](../third_party/licenses/dotnet-Library-Windows.txt) 第 3.a.ii 节和 [Windows SDK](https://learn.microsoft.com/en-us/legal/windows-sdk/license) 第 2.a.ii 节的适用要求。发布者应在分发前确认适用条件、分发商与最终用户接受保护条款的方式，仅把许可文件放入包内不能证明已获同意。
- **安装与升级**　在专用 Windows 测试环境中核对安装、便携启动、旧版迁移、路径变更、注销登录及卸载。保存证据并写明未验证的硬件状态和故障。不要在日常工作电脑上试验真实电源动作。
- **来源与签名**　此次脚本不自动签名。公开说明签名情况，必要时先在可信环境安排签名，再复核文件、重算校验值。用户需通过可信渠道取得校验值。
- **项目渠道**　确认维护者身份和私密安全报告渠道，按实际情况更新 [SECURITY.md](../SECURITY.md)、中英文首页、安装指南和发布状态。公开发布需要维护者另行明确决定，并核对目标仓库、提交、标签和五个最终文件。
