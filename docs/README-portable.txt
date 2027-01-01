TentTimer v@VERSION@  |  FordGantt  |  Windows 11 x64

简体中文

解压整个压缩包到当前用户可写、长期保留的文件夹。将 TentTimer.portable、许可证和说明文件留在 TentTimer.exe 旁边。不要从压缩包内直接运行。每个 Windows 帐户只使用一份 TentTimer。首次运行后请先核对“设置”里的模拟模式和提醒时间，再启用真实计划。

从 2.0.0 升级
在“关于”中点击“立即检查”，下载就绪后选择“重启并更新”。如手动更新，请先从托盘退出，完整解压到原便携目录。原有计划和设置会自动保留，无需导入。

从 1.x 升级
1. 避开计划即将执行的时段。保存工作，在旧版托盘菜单中选择退出。保留旧程序及用户数据，先不要卸载，也不要把新文件覆盖进旧目录。
2. 在单独的新目录中运行 TentTimer.exe。使用原 Windows 帐户，程序会优先恢复已保留的 v2 配置，否则从旧版用户目录迁移。安装向导也提供导入选项。
3. 核对计划时间、启用状态、唤醒预设和个性化设置。检查登录启动及 Windows 计划任务指向，改用新版快捷方式。遇到配置冲突，停止两版程序并按迁移指南处理，不要反复运行旧版。
4. 用户数据保存在 %APPDATA%\TentTimer\v2，更新缓存位于 %LOCALAPPDATA%\TentTimer-v2\cache。原始壁纸保持在原位置。请勿向他人发送计划、录制数据或运行日志。

唤醒需要设备、电源策略支持，且账户已登录。无法从完全关机状态定时开机。需要桌面交互的步骤会等待 Windows 正常解锁。关机、重启前请先保存文件。
如需选择安装位置、创建快捷方式或通过 Windows 设置卸载，请使用同版本的 Setup 安装包。便携版切勿在任务仍注册时直接移除程序。可运行安装向导接管后，使用“已安装的应用”选择保留数据或彻底卸载。

English

Extract all files into a stable, writable folder. Keep TentTimer.portable, licenses and documentation beside TentTimer.exe. Use only one copy per Windows account. Check simulation mode and the reminder period before enabling live actions.

Updating from 2.0.0
Choose Check now in About, then Restart and update. For a manual update, exit from the tray and extract the complete ZIP into the existing portable folder. Your v2 settings and schedules are reused.

Upgrading from 1.x
1. Save work and exit the old tray application away from a scheduled action. Leave the old installation and its profile intact. Do not merge program directories.
2. Run TentTimer.exe from a separate folder under the same Windows account. A retained v2 profile takes priority. Otherwise the app migrates the previous profile. Setup also offers an import choice.
3. Check times, enabled states, presets, appearance, startup and Windows task paths. Update your shortcuts. On conflict, exit both versions and follow the migration guide.
4. Profiles live under %APPDATA%\TentTimer\v2 and update cache under %LOCALAPPDATA%\TentTimer-v2\cache. Keep original wallpapers in place. Keep personal logs, plans and recordings private.

Wake timers depend on hardware and policy. Stay signed in. Full shutdown does not support timed power-on here. Desktop interaction waits for normal Windows unlock. Save documents before shutdown or restart.
Use Setup for the install wizard and Windows uninstall entry. Do not remove a portable copy while its tasks are registered. You can switch to Setup, then choose whether to keep or erase data during uninstall.

https://github.com/FordGantt/TentTimer/blob/main/docs/migration.md
https://github.com/FordGantt/TentTimer/releases
https://github.com/FordGantt/TentTimer/issues
