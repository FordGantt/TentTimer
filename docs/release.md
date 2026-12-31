# TentTimer 发布核对清单

[贡献指南](../CONTRIBUTING.md) · [迁移](migration.md) · [测试方法](performance.md) · [第三方许可](../NOTICE)

## 1. 确定提交和版本

- 读取 `git status -sb`、`git remote -v`、`git log --oneline --decorate -5`，核对目标为 `FordGantt/TentTimer`。不要输出带凭据的远程地址。获取远程状态后分别检查本地与远程多出的提交。保留其他开发者的提交和现有标签。
- [工作区清单](../Cargo.toml) 的 `workspace.package.version` 是程序、安装器、文件属性和打包版本的来源。换版时同步 Cargo.lock 的工作区包、徽章、两个 README、更新记录和[便携版说明](README-portable.txt)。使用三段数字版本，对应标签在前面加 `v`。
- 沿用 [MIT 许可证](../LICENSE) 和来源声明。检查新依赖、图标等资源的授权。随编译工具链变化复核运行库，不能只依赖自动生成的列表。
- 2.0.0 正式构建使用 Rust 1.101.0（`x86_64-pc-windows-gnu`）、MinGW-w64 14.0.0 和 GCC 16.2.0。`NOTICE` 中的 GNU 工具链版本对应这组发布产物。GitHub 托管镜像的编译器会变动，CI 工件仅供核对。若改用另一套工具链分发，应先按实际静态链接的运行库复核声明并重建两个包。

## 2. 生成候选文件

在 Windows x64 原生开发终端按[开发说明](../CONTRIBUTING.md)准备环境。以下命令以 2.0.0 为例。许可核对脚本需要 Python 3.11 或更高版本和两个 Windows 目标的依赖缓存。

```powershell
cargo fetch --locked --target x86_64-pc-windows-gnu
cargo fetch --locked --target x86_64-pc-windows-msvc
python -B scripts/rust/notices.py --check
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
./scripts/rust/package.ps1 -Tag v2.0.0 -Test -VerifyInstallation
```

脚本从本机工具链读取程序版本，执行锁定依赖的常规工作区测试，生成两个原生 PE 文件并组装向导。它会重新打开最终的安装包和 ZIP，验证内容、文件属性和两种部署中的主程序，运行独立的安装及卸载样本。输出目录要为空，重复操作请用 `-OutputDirectory` 选一个新目录。默认位置为 `artifacts/rust-v2/v2.0.0/`。

| 文件 | 用途 |
| --- | --- |
| `TentTimer-v2.0.0-Setup-x64.exe` | 当前用户安装向导，允许选择位置和附加选项 |
| `TentTimer-v2.0.0-Portable-x64.zip` | 便携程序、标识、许可与快速使用指南 |
| `SHA256SUMS.txt` | 上述两个最终文件的 SHA-256 值 |

保留构建日志中的 `TT_INSTALL_MEASURE` 和测试结果供复核。摘要产生后不再改包。失败的中间文件、`target` 内的普通向导可执行文件、测试用的未来版本、旧的 Velopack NUPKG 和 JSON 索引均不发布。

## 3. 复查与回归

1. 从新解压位置启用独立的 v2 测试目录，核对应用名称、版本、控件、语言、主题、计划、唤醒诊断、托盘和退出。测试不应改动正式任务。实际操作需在有权限、可恢复的独立环境进行。设备无法验证的项目写明限制。
2. 验证全新安装、带中文和空格的路径、同目录再安装、旧数据导入、仅卸载程序再安装、彻底卸载再安装。确认无旧登记复活，外部文件和自有壁纸保持完整。详见[安装说明](installation.md)。
3. 逐项检查 `#[ignore]` 测试的前置条件。单独验证长矩阵、旧版程序和配置样本、候选文件、更新路径、网络与签名用例，不要直接对在用的设备或私人配置执行测试。区分替代服务、真实 API、离屏绘制和真实硬件结果。
4. 检查暂存列表、差异和文件权限，运行 `git diff --cached --check`。扫描源码、截图、模板、包内文件和 PE 文本。排除机器路径、账户、网络凭据、私钥、日志、运行数据、测试输出和个人壁纸。用 `Get-FileHash -Algorithm SHA256` 逐个复算并对比发布摘要。

## 4. 发布与下载核验

[CI](../.github/workflows/ci.yml) 在主分支推送和 PR 验证候选包。[标签构建](../.github/workflows/package.yml) 仅在选择已存在的稳定版本标签、手动调度后运行，生成供审阅的 Actions 工件。两条工作流都没有写发布页的权限。Actions 产物和本地候选可能因工具链、时间戳不同而有不同的摘要，不能交叉使用。

- 全部必要检查完成后，合并已审查的开发分支，正常推送 `main`。确认远程提交与通过测试的版本一致，在同一提交创建带说明的版本标签。不要强制推送，不移动既有发布标签。
- 创建草稿，先写明[旧版用户升级与迁移指南](migration.md)，说明安装路径、保留数据、过期任务、验证范围与限制。上传同一轮的三个文件。核对标签、附件名称、长度、校验和及源码。确认后将草稿公开。
- 用 GitHub 正式版本接口和浏览器可用的发布地址重新下载，核对 SHA-256。确认首页、ZIP 内说明、安装指引、问题反馈、更新检查的目标一致。用当前版和较旧版本号分别检查更新解析。1.x 升级到 2.x 要手动下载。
- 最新正式版本标签与本地版本一致时，可用 `cargo test --locked -p tt-updates github::tests::public_ -- --ignored --nocapture --test-threads=1` 验证公开元数据和两种发行文件。测试使用程序自己的下载逻辑并在内存中检查摘要，不安装下载文件。
- 如果发布后发现严重回归，先保存受影响版本的证据，停止推广并公开影响和安全恢复步骤，修复后用新版本号发布。不要把新配置直接交给旧程序回放。
