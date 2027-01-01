# 安全与隐私 · Security policy

## 私下报告问题

TentTimer v2.0.1 的维护者是 FordGantt。本项目的官方仓库为 [FordGantt/TentTimer](https://github.com/FordGantt/TentTimer)。如果在该仓库的 **Security → Report a vulnerability** 能看到私密报告入口，请使用它。GitHub 的[私密报告说明](https://docs.github.com/en/code-security/security-advisories/guidance-on-reporting-and-writing-information-about-vulnerabilities/privately-reporting-a-security-vulnerability)介绍了具体流程。

如果入口不可用，请在已确认的项目渠道仅请求私下联系方式，等维护者确认后再发送技术细节。请不要在公开 Issue、讨论或 PR 中发布可利用细节、真实操作记录、账户信息或个人文件。不要把 TentTimer 的报告发给上游项目。

建议提供版本、Windows 版本、最小复现步骤、预期与实际行为、影响范围和脱敏后的必要信息。请使用模拟模式和专用测试数据。不要为复现问题中断正在使用的设备。

## 数据边界

- Windows 默认数据目录为「关于 → 打开数据文件夹」所示的 <code>%APPDATA%\TentTimer\v2</code>。计划、偏好、历史、壁纸路径、日志和关机前应用信息可包含个人数据。系统计划任务中也会有程序路径、时间和计划描述。
- 迁移时，旧版配置、暂停前的计划副本可能保留在上一级目录。更新缓存位于 `%LOCALAPPDATA%\TentTimer-v2\cache`。彻底卸载仅处理确认归属的数据，手动备份和外部原件要单独管理。
- Windows 预设内容使用当前用户范围的 DPAPI 保护。它不能防止同一账户下的其他程序读取数据，也不代表整个数据目录均已加密。不要分享配置目录、预设文件或录制内容。
- 仅允许可信的程序与自动化步骤。锁屏时仅允许获准的后台步骤。桌面操作需满足正常会话条件。程序不收集 Windows 登录凭据。强制关机或重启可能使当前会话的应用丢失未保存内容。
- 便携版和安装版通过 GitHub 检查 `FordGantt/TentTimer` 的正式发布，并从其发布附件下载更新。可在「设置」关闭「自动下载更新」。反馈按钮仅打开浏览器中的缺陷表单，不附加本机数据。只从可信来源获取程序。SHA-256 校验值可验证文件内容，无法单独证明作者身份。升级前保存工作并核对风险提示。

## Reporting in English

This policy covers TentTimer v2.0.1, maintained by FordGantt. The official repository is [FordGantt/TentTimer](https://github.com/FordGantt/TentTimer). If it offers **Security → Report a vulnerability**, use that private form. Otherwise, ask only for a private contact method and wait for confirmation. Keep details out of public issues, discussions and pull requests.

Windows data is stored under `%APPDATA%\TentTimer\v2`. Older profiles and pre-migration copies may remain in the parent folder. A program-only uninstall retains personal data. A full uninstall removes recognized product data and keeps external originals and manual backups.

Both Windows packages use stable GitHub Releases from `FordGantt/TentTimer`. You can turn off automatic downloads in Settings. The feedback button opens a browser without attaching diagnostics. Do not post security reports there.

Include a minimal reproduction, affected versions, impact and redacted evidence. Use a dedicated test profile in simulation mode. Never send credentials, schedules, raw logs, recordings or profile directories. On Windows the current user's DPAPI protects preset contents, not all local files. Applications under the same account may still read them. Review actions before authorizing them, particularly forced shutdown or restart.
