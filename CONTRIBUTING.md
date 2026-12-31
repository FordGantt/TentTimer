# 参与开发 · Contributing

请用中文或英文提交可复现的问题、翻译或代码。若涉及敏感数据、权限或漏洞，请先读 [安全政策](SECURITY.md)。日常使用见[操作指南](docs/usage.md)，从 1.x 升级见[迁移指南](docs/migration.md)。

## Windows 开发环境

发布目标是 Windows 11 x64。准备 Git、64 位 PowerShell 7.2 或以上、[Rustup](https://rustup.rs/) 和一套本机 x64 工具链。CI 使用 stable GNU。开发者也可使用 MSVC 工具链和 Windows SDK 的 `rc.exe`。Rust 依赖由 [Cargo.lock](Cargo.lock) 锁定。首次取依赖需要联网。

### GNU 工具链

安装 x64 MinGW-w64 和 GNU Binutils，确保 `gcc.exe`、`windres.exe`、`dlltool.exe`、`ld.exe` 和 `objdump.exe` 都在当前终端的 PATH 中。以下命令在仓库根目录执行，仅在当前终端指定 Rust 工具链。

```powershell
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-gnu'
rustup toolchain install $env:RUSTUP_TOOLCHAIN --profile minimal --component rustfmt,clippy
rustc -vV
gcc -dumpmachine
windres --version
objdump --version
cargo fetch --locked --target x86_64-pc-windows-gnu
```

`gcc -dumpmachine` 应返回 `x86_64-w64-mingw32`。部分 GNU 工具无法在非 ASCII 中间目录生成导入库。仓库路径较深或遇到链接失败时，给当前终端的 `CARGO_TARGET_DIR` 指定自己拥有的短英文目录，例如 `D:\tt-target`。建议绝对路径不超过 60 个 UTF-16 代码单元，为安装器的路径测试留足空间。这个限制只涉及开发工具，成品安装路径可以有中文和空格。

### MSVC 工具链

在配置好 Windows SDK 和 x64 C++ 工具的 Developer PowerShell 中，选择 `stable-x86_64-pc-windows-msvc`，确认 `rc.exe`、`link.exe` 来自预期的 SDK 与工具链。发布基准和性能数据使用 GNU 版本，切换链接器后需要重新核对许可、依赖和文件大小。

## 编译与验证

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --locked --workspace
./scripts/rust/build.ps1 -Test
```

Cargo 测试和构建脚本中的 `-Test` 二选一即可运行常规测试。构建脚本还会核对产品和架构，组装包含实际应用的安装器。单独构建 `tt-setup` 不能生成可分发的自解压安装包。打包见[发布核对清单](docs/release.md)。

### 用空配置启动测试窗口

建议在专用 Windows 测试账户中操作。以下代码启动的是 v2 源码的空白测试窗口，关闭主窗口会进入托盘，请从测试实例的托盘菜单退出。

```powershell
$old = $env:TENTTIMER_DATA_DIR
try {
    $env:TENTTIMER_DATA_DIR = Join-Path ([IO.Path]::GetTempPath()) ("TT-" + [guid]::NewGuid())
    cargo run --locked -p tt-app
} finally {
    $env:TENTTIMER_DATA_DIR = $old
}
```

- 该变量仅用于 v2 测试。请指定全新的专属目录。测试配置不登记系统任务，不执行实际电源操作、自动化、自动更新或登录启动。它也不会自动导入真实配置。不要用它模拟安装或运行 1.x 的实机任务。
- 外部程序启动、锁屏、真实睡眠和电源测试应在已保存状态、获得明确许可且可恢复的环境中进行。不能用一次计时器登记成功证明实机能唤醒。
- 常规测试忽略了要求特定旧版样本、网络、已签名程序、安装包或较长时间的用例。先阅读每个测试的前置条件。请勿用个人计划、录制或正式目录代替合成样本。
- 修改布局时，检查中英文、长字符串和 RTL，覆盖缩放、键盘、焦点、弹窗、拖动取消、隐藏与托盘恢复。上传截图只保留应用本身和虚构的示例计划。

## 从哪里开始

| 变更 | 入口 | 重点验证 |
| --- | --- | --- |
| 页面、主题、交互 | [app](crates/app/src) · [ui](crates/ui/src) · [翻译](assets/locales) | 绘制区域与输入命中、主题切换、隐藏后停止刷新 |
| 计划、电源与记录 | [scheduler](crates/scheduler/src) · [audit](crates/audit/src) | 重复、时区、遗漏恢复、权限、取消与去重 |
| 唤醒后操作 | [automation](crates/automation/src) · [automation-ui](crates/automation-ui/src) | 授权、锁屏、执行顺序、停止及异常结果 |
| 文件、迁移与卸载 | [store](crates/store/src) · [lifecycle](crates/lifecycle/src) | 原子更新、恢复、路径归属、保留外部文件 |
| 安装与更新 | [setup](crates/setup/src) · [updates](crates/updates/src) | 两种部署形态、校验、失败回滚、卸载及重装 |

[架构与选型](docs/architecture.md) · [Windows 调度](docs/operations.md) · [预设与录制](docs/automation.md) · [性能方法](docs/performance.md)

## 提交前

1. 从 `main` 建立独立分支。把同一修复和回归用例放在一起。依赖调整需提交锁文件，核对 [NOTICE](NOTICE) 及许可。
2. 说明变更原因、用户可见影响、验证步骤和仍需验证的环境。涉及配置必须给出 1.x 旧数据、保留后重装及重复操作的结果。
3. 检查 `git diff --cached --check` 和 `git diff --cached --stat`。不要提交机器路径、真实配置、测试日志、密钥、编译产物或未授权资源。文档保留原有致谢与署名。

## English quick start

Target Windows 11 x64. Install 64-bit PowerShell 7.2+, Rustup, and the matching native tools. CI uses the stable GNU host with x64 MinGW-w64 GCC and GNU Binutils (`windres`, `dlltool`, `ld`, `objdump`). Use a short ASCII `CARGO_TARGET_DIR` for GNU builds and installer path tests, preferably within 60 UTF-16 code units. The installer supports Unicode destinations. Run the commands above from the repository root. Use a new, isolated `TENTTIMER_DATA_DIR` for a v2-only smoke test. Exit the test instance from its tray menu.

Submit a focused patch with regression coverage, exact verification steps and any hardware limitations. Use synthetic profiles. Keep power, credential, automation and installer tests away from live schedules and personal files. Do not include secrets, local paths, binary artifacts or private screenshots. See [Security](SECURITY.md) for private reporting and [Release checks](docs/release.md) for packaging.
