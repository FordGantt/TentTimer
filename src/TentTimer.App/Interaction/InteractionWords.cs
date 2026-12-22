namespace TentTimer.App.Interaction;

internal static class InteractionWords
{
    internal static readonly Dictionary<string, (string Zh, string En)> Entries = new()
    {
        ["Interaction.Title"] = ("录制操作", "Record actions"),
        ["Interaction.Choose"] = ("选择允许录制的应用", "Choose apps to record"),
        ["Interaction.Permission"] = ("只在所选应用位于前台、控制栏可见时记录可识别的鼠标操作。不会读取键盘、控件内容或窗口标题。", "Only recognized mouse actions in selected foreground apps are recorded while the toolbar is visible. Keystrokes, field contents and window titles are never read."),
        ["Interaction.Privacy"] = ("请先关闭登录、支付及其他敏感页面。密码框、文本输入区、网页正文及无法确认安全的控件会跳过。", "Close sign-in, payment and other private pages first. Passwords, text inputs, web documents and unverified controls are skipped."),
        ["Interaction.Refresh"] = ("刷新", "Refresh"),
        ["Interaction.Empty"] = ("没有可授权的普通窗口。请先打开要录制的应用，再点刷新。", "No eligible windows. Open the app you want to record, then refresh."),
        ["Interaction.Browse"] = ("选择要启动的应用", "Select an app to launch"),
        ["Interaction.AddLaunch"] = ("点“开始录制”时会运行此程序，并将启动操作加入预设。只选择你信任的本机程序。", "Starting the recording will run this app and add a launch step. Choose only a trusted local app."),
        ["Interaction.Remove"] = ("移除", "Remove"),
        ["Interaction.LaunchOff"] = ("启动应用已受限。可录制已打开的应用。", "App launch is disabled. You can record apps that are already open."),
        ["Interaction.Limit"] = ("最长录制时间", "Recording limit"),
        ["Interaction.Minute"] = ("{0} 分钟", "{0} min"),
        ["Interaction.CountLimit"] = ("最多 90 条操作，达到上限即停止。", "Stops after 90 actions."),
        ["Interaction.Start"] = ("开始录制", "Start recording"),
        ["Interaction.Stop"] = ("停止", "Stop"),
        ["Interaction.Pause"] = ("暂停", "Pause"),
        ["Interaction.Continue"] = ("继续", "Resume"),
        ["Interaction.Cancel"] = ("取消", "Cancel"),
        ["Interaction.Paused"] = ("录制已暂停", "Recording paused"),
        ["Interaction.Recording"] = ("正在录制", "Recording"),
        ["Interaction.Switch"] = ("等待切换到已授权应用", "Switch to an authorized app"),
        ["Interaction.Stopped"] = ("已到达录制上限", "Recording limit reached"),
        ["Interaction.Count"] = ("{0} 条 · 已跳过 {1} 条", "{0} actions · {1} skipped"),
        ["Interaction.Select"] = ("请先选择要授权的应用。", "Choose at least one app."),
        ["Interaction.LaunchError"] = ("无法授权新进程。如果程序已在运行，请从列表中选择它。", "Cannot authorize the new process. If the app is already running, select it in the list."),
        ["Interaction.Unavailable"] = ("当前桌面不可用。请登录并解锁 Windows。", "The desktop is unavailable. Sign in and unlock Windows."),
        ["Interaction.Invalid"] = ("鼠标操作或目标程序无效。请重新录制。", "Invalid mouse action or application. Record it again."),
        ["Interaction.Target"] = ("目标程序未在前台，或操作位置被其他窗口遮挡。", "The target is not in the foreground or another window covers the action."),
        ["Interaction.Restricted"] = ("该控件涉及输入、隐私或无法安全识别，已阻止操作。", "Blocked an input, private or unverified control."),
        ["Interaction.Control"] = ("目标控件已改变或无法使用。请检查窗口后重试。", "The target control changed or is unavailable. Check the window and retry."),
        ["Interaction.Busy"] = ("应用未及时响应，已中止本次操作。", "The app did not respond in time. This action was stopped."),
        ["Interaction.Ambiguous"] = ("检测到多个匹配的窗口或控件，请关闭多余窗口后重试。", "Several windows or controls match. Close extra windows and try again."),
        ["Interaction.Registration"] = ("无法安全启用本次鼠标录制，已停止。", "Could not safely enable mouse recording. Recording stopped."),
        ["Interaction.DragBar"] = ("拖动可移动录制控制栏", "Drag to move the recording toolbar"),
    };
}
