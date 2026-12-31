use super::*;
use paint::{BLUE, GRAY, GREEN, RED};

type Bounds = (i32, i32, i32, i32);
const LABEL: u32 = 100;
pub(super) const LICENSE_TEXT: u32 = 31;
pub(super) const SUMMARY: u32 = 32;

fn size(value: u64) -> String {
    if value >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", value as f64 / (1024.0 * 1024.0 * 1024.0))
    } else {
        format!("{:.1} MB", value as f64 / (1024.0 * 1024.0))
    }
}
fn choice(enabled: bool) -> &'static str {
    if enabled { "是" } else { "否" }
}
fn windows_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

fn edit_limits(edit: HWND, limit: usize, margin: i32) {
    let margin = margin as isize;
    unsafe {
        SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(limit)), None);
        SendMessageW(
            edit,
            EM_SETMARGINS,
            Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)),
            Some(LPARAM(margin | (margin << 16))),
        );
    }
}

impl Wizard {
    pub(super) fn clear(&mut self) {
        for control in self.controls.drain(..) {
            unsafe {
                let _ = DestroyWindow(control.window);
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        window: HWND,
        id: u32,
        class: PCWSTR,
        text: &str,
        style: WINDOW_STYLE,
        bounds: Bounds,
        font: Font,
        color: COLORREF,
    ) -> Result<HWND> {
        let (x, y, w, h) = bounds;
        // Scale both edges. Rounding an independent width or height lets
        // the control drift a pixel from painted borders at fractional DPI.
        let area = self.theme.rect(x, y, w, h);
        let text = wide(text);
        let id = if id == LABEL {
            id + self.controls.len() as u32
        } else {
            id
        };
        let handle = unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let extended = if matches!(id, FOLDER | LICENSE_TEXT | SUMMARY) {
                WS_EX_CLIENTEDGE
            } else {
                WINDOW_EX_STYLE(0)
            };
            let child = CreateWindowExW(
                extended,
                class,
                PCWSTR(text.as_ptr()),
                WS_CHILD | WS_VISIBLE | style,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                Some(window),
                Some(HMENU(id as usize as _)),
                Some(instance),
                None,
            )?;
            SendMessageW(
                child,
                WM_SETFONT,
                Some(WPARAM(self.theme.font(font).0 as usize)),
                Some(LPARAM(0)),
            );
            child
        };
        self.controls.push(Control {
            window: handle,
            color,
        });
        Ok(handle)
    }
    fn label(
        &mut self,
        window: HWND,
        bounds: Bounds,
        text: &str,
        font: Font,
        color: COLORREF,
    ) -> Result<()> {
        self.add(
            window,
            LABEL,
            w!("STATIC"),
            text,
            WINDOW_STYLE(0x80),
            bounds,
            font,
            color,
        )?;
        Ok(())
    }
    fn note(&mut self, window: HWND, y: i32, h: i32, text: &str) -> Result<()> {
        self.label(window, (LEFT, y, CONTENT, h), text, Font::Hint, GRAY)
    }
    fn heading(&mut self, window: HWND, title: &str, subtitle: &str) -> Result<()> {
        let color = if self.destructive() { RED } else { INK };
        self.label(window, (LEFT, 35, CONTENT, 45), title, Font::Title, color)?;
        self.note(window, 88, 33, subtitle)
    }
    fn button(&mut self, window: HWND, id: u32, text: &str, bounds: Bounds) -> Result<HWND> {
        self.add(
            window,
            id,
            w!("BUTTON"),
            text,
            WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
            bounds,
            Font::Body,
            INK,
        )
    }
    fn option(&mut self, window: HWND, id: u32, y: i32, text: &str, value: bool) -> Result<()> {
        let radio = matches!(id, KEEP | PURGE);
        let mut style = WINDOW_STYLE(if radio {
            BS_AUTORADIOBUTTON as u32
        } else {
            BS_AUTOCHECKBOX as u32
        });
        if id == KEEP {
            style |= WS_GROUP;
        }
        if !radio || value {
            style |= WS_TABSTOP;
        }
        let button = self.add(
            window,
            id,
            w!("BUTTON"),
            &format!("  {text}"),
            style,
            (LEFT, y, CONTENT, 31),
            Font::Body,
            if id == PURGE { RED } else { INK },
        )?;
        unsafe {
            SendMessageW(button, BM_SETCHECK, Some(WPARAM(value as usize)), None);
        }
        Ok(())
    }
    fn multiline(&mut self, window: HWND, id: u32, y: i32, h: i32, text: &str) -> Result<()> {
        let style = WS_VSCROLL
            | WS_TABSTOP
            | WINDOW_STYLE((ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32);
        let edit = self.add(
            window,
            id,
            w!("EDIT"),
            "",
            style,
            (LEFT, y, CONTENT, h),
            Font::Hint,
            INK,
        )?;
        edit_limits(edit, 18 << 20, self.theme.px(10));
        set_text(window, id, &windows_text(text))
    }
    fn data_summary(&self) -> String {
        let profile = &self.state.profile;
        if !profile.present {
            return "未发现已有配置。安装时将创建新的用户配置。".into();
        }
        let source = if profile.previous_version {
            "发现旧版数据"
        } else {
            "已保存的用户数据"
        };
        format!(
            "{source}，共 {} 项计划、{} 个唤醒预设。",
            profile.schedules, profile.presets
        )
    }
    fn welcome(&mut self, window: HWND) -> Result<()> {
        let title = if self.state.installed.is_some() {
            "更新或修复 TentTimer"
        } else {
            "欢迎安装 TentTimer"
        };
        self.heading(window, title, "设置电源计划、唤醒预设和自动化操作。")?;
        self.label(
            window,
            (LEFT + 18, 143, CONTENT - 18, 28),
            "仅为当前 Windows 账户安装",
            Font::Lead,
            INK,
        )?;
        self.label(
            window,
            (LEFT + 18, 180, CONTENT - 18, 60),
            "程序将安装在你选择的文件夹中。用户数据单独保存，更新程序时会继续沿用。",
            Font::Body,
            GRAY,
        )?;
        self.label(
            window,
            (LEFT, 275, CONTENT, 28),
            "安装前检查",
            Font::Lead,
            INK,
        )?;
        self.label(
            window,
            (LEFT, 312, CONTENT, 50),
            &self.data_summary(),
            Font::Body,
            INK,
        )?;
        let previous = if let Some(installed) = &self.state.installed {
            format!(
                "已安装 v{}，将核对原有文件后更新。",
                installed.manifest.version
            )
        } else if let Some(found) = self.state.previous.first() {
            format!(
                "已找到{}。旧程序会保留，请勿交替启动两个版本。",
                found.label
            )
        } else {
            "安装时无需管理员权限。".to_string()
        };
        self.note(window, 365, 46, &previous)?;
        self.note(
            window,
            418,
            35,
            "请先从托盘退出 TentTimer 和 NapPilot，避开即将执行的计划。",
        )
    }
    fn license(&mut self, window: HWND) -> Result<()> {
        self.heading(
            window,
            "许可与软件信息",
            &format!(
                "TentTimer {}   ·   FordGantt   ·   MIT License",
                crate::package::VERSION
            ),
        )?;
        let bytes = if self.notice {
            &self.package.notice
        } else {
            &self.package.license
        };
        let mut document = String::from_utf8_lossy(bytes)
            .trim_start_matches('\u{feff}')
            .to_owned();
        if !self.notice {
            // Undo the source file's fixed-width wrapping before the native
            // edit control reflows it at the monitor's actual DPI.
            document = document
                .replace("\r\n", "\n")
                .split("\n\n")
                .map(|paragraph| {
                    if paragraph.starts_with("Copyright") {
                        paragraph.to_owned()
                    } else {
                        paragraph.lines().collect::<Vec<_>>().join(" ")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n\n");
        }
        self.multiline(window, LICENSE_TEXT, 125, 233, &document)?;
        self.button(
            window,
            NOTICE,
            if self.notice {
                "查看许可协议"
            } else {
                "查看第三方声明"
            },
            (LEFT, 369, 155, 34),
        )?;
        self.option(
            window,
            ACCEPT,
            417,
            "我已阅读并接受许可协议及适用的第三方条款",
            self.accepted,
        )
    }
    pub(super) fn show_space(&mut self, window: HWND) -> Result<()> {
        let needed = self.package.needed();
        let result = self.state.probe(&self.root(), needed, false);
        let possible = result.is_ok();
        let (text, color) = match result {
            Ok(free) => (
                format!(
                    "可用空间  {}    ·    预计需要  {}",
                    size(free),
                    size(needed)
                ),
                GREEN,
            ),
            Err(failure) => (failure.to_string(), RED),
        };
        let child = control(window, SPACE)?;
        if let Some(item) = self.controls.iter_mut().find(|item| item.window == child) {
            item.color = color;
        }
        set_text(window, SPACE, &text)?;
        unsafe {
            let _ = InvalidateRect(Some(child), None, true);
            let _ = EnableWindow(control(window, NEXT)?, possible);
        }
        Ok(())
    }
    fn path_controls(&mut self, window: HWND) -> Result<()> {
        let update = self.state.installed.is_some();
        if update {
            self.heading(window, "核对安装位置", "更新或修复时将沿用当前的安装路径。")?;
        } else {
            self.heading(
                window,
                "选择安装位置",
                "输入完整的本地路径，或浏览文件夹。支持中文和空格。",
            )?;
        }
        self.label(
            window,
            (LEFT, 142, CONTENT, 29),
            "安装文件夹",
            Font::Lead,
            INK,
        )?;
        if update {
            // Existing installs have a fixed location. Let long paths wrap
            // so the user can inspect and copy them without editing them.
            self.multiline(window, FOLDER, 175, 102, &self.folder.clone())?;
        } else {
            let edit = self.add(
                window,
                FOLDER,
                w!("EDIT"),
                &self.folder.clone(),
                WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                (LEFT, 182, CONTENT - 112, 34),
                Font::Body,
                INK,
            )?;
            edit_limits(edit, 250, self.theme.px(6));
            self.button(
                window,
                BROWSE,
                "浏览…",
                (LEFT + CONTENT - 100, 180, 100, 38),
            )?;
        }
        self.add(
            window,
            SPACE,
            w!("STATIC"),
            "",
            WINDOW_STYLE(0x80),
            (LEFT, if update { 292 } else { 242 }, CONTENT, 66),
            Font::Hint,
            GREEN,
        )?;
        self.note(
            window,
            if update { 364 } else { 331 },
            if update { 35 } else { 56 },
            if update {
                "如需更换位置，请先选择「仅卸载程序」，再安装到新文件夹。"
            } else {
                "请选择空文件夹。若所选目录已有文件，向导会建议使用子目录。"
            },
        )?;
        self.note(
            window,
            405,
            48,
            "继续前将检查写入权限。安装程序不会覆盖无关文件。",
        )
    }
    fn options(&mut self, window: HWND) -> Result<()> {
        self.heading(
            window,
            "安装选项",
            "选择常用入口和启动方式。这些选项仅影响当前 Windows 账户。",
        )?;
        self.option(
            window,
            DESKTOP,
            137,
            "创建桌面快捷方式",
            self.options.desktop,
        )?;
        self.option(window, START, 176, "添加到开始菜单", self.options.start)?;
        self.option(
            window,
            LOGIN,
            215,
            "登录 Windows 时启动并最小化到系统托盘",
            self.options.login,
        )?;
        self.option(
            window,
            LAUNCH,
            254,
            "安装完成后打开 TentTimer",
            self.options.launch,
        )?;
        if self.state.profile.previous_version {
            self.option(
                window,
                IMPORT,
                326,
                "导入已检测到的旧版数据",
                self.options.import,
            )?;
            self.note(
                window,
                370,
                79,
                &format!(
                    "{}\r\n取消勾选将创建新配置。两种选择都会归档并停用旧版的活动计划。",
                    self.data_summary()
                ),
            )?;
        } else {
            self.label(
                window,
                (LEFT, 331, CONTENT, 30),
                "用户数据",
                Font::Lead,
                INK,
            )?;
            let message = if self.state.profile.present {
                format!("{} 重装后将自动恢复。", self.data_summary())
            } else {
                self.data_summary()
            };
            self.note(window, 371, 70, &message)?;
        }
        Ok(())
    }
    fn remove(&mut self, window: HWND) -> Result<()> {
        self.heading(
            window,
            "卸载 TentTimer",
            "两种方式都会移除程序、快捷方式、登录启动项和已登记的计划任务。",
        )?;
        self.option(
            window,
            KEEP,
            147,
            "仅卸载程序，保留全部用户数据（推荐）",
            !self.purge,
        )?;
        self.label(
            window,
            (LEFT + 21, 190, CONTENT - 21, 64),
            "保留计划、预设、自动化操作、个性化设置及历史记录。重新安装时会自动恢复。",
            Font::Hint,
            GRAY,
        )?;
        self.option(window, PURGE, 275, PURGE_TITLE, self.purge)?;
        self.label(
            window,
            (LEFT + 21, 318, CONTENT - 21, 100),
            PURGE_WARNING,
            Font::Hint,
            RED,
        )?;
        self.note(window, 427, 32, "请先退出程序，并备份需要保留的数据。")
    }
    fn confirm(&mut self, window: HWND) -> Result<()> {
        if self.removing {
            self.heading(
                window,
                if self.purge {
                    PURGE_TITLE
                } else {
                    "确认卸载"
                },
                "将移除下列位置中经核实的程序文件。",
            )?;
            self.multiline(window, SUMMARY, 139, 129, &self.folder.clone())?;
            let (title, body, color) = if self.purge {
                ("删除全部用户数据", PURGE_WARNING, RED)
            } else {
                (
                    "保留全部用户数据",
                    "计划任务将停止执行。再次安装时，向导会识别并恢复你保留的配置。",
                    GREEN,
                )
            };
            self.label(window, (LEFT, 294, CONTENT, 31), title, Font::Lead, color)?;
            self.label(window, (LEFT, 339, CONTENT, 98), body, Font::Body, color)?;
        } else {
            self.heading(
                window,
                "准备安装",
                "核对安装位置和选项。需要修改时，可返回上一步。",
            )?;
            let settings = if self.state.profile.previous_version {
                if self.options.import {
                    "导入旧版数据，停用旧版计划"
                } else {
                    "使用新配置，停用旧版计划"
                }
            } else if self.state.profile.present {
                "继续使用已有数据"
            } else {
                "创建新配置"
            };
            let message = format!(
                "安装位置\n{}\n\n桌面快捷方式　　　{}\n开始菜单快捷方式　{}\n登录时启动　　　　{}\n完成后打开　　　　{}\n用户数据　　　　　{}",
                self.folder,
                choice(self.options.desktop),
                choice(self.options.start),
                choice(self.options.login),
                choice(self.options.launch),
                settings
            );
            self.multiline(window, SUMMARY, 131, 247, &message)?;
            self.note(
                window,
                402,
                53,
                if self.state.profile.previous_version {
                    if self.options.import && self.state.profile.schedules > 0 {
                        "旧计划将归档并停用。导入后前两分钟不会执行计划，请勿重开旧版。"
                    } else {
                        "为避免重复执行，向导会在旧数据目录归档并停用原有活动计划。请勿再次开启旧程序。"
                    }
                } else if self.state.profile.schedules > 0 {
                    "恢复已有计划时，前两分钟不会执行。请核对下次执行时间。"
                } else {
                    "安装完成后，可从「新建计划」开始使用。"
                },
            )?;
        }
        Ok(())
    }
    fn progress(&mut self, window: HWND) -> Result<()> {
        self.heading(
            window,
            if self.removing {
                "正在卸载 TentTimer"
            } else {
                "正在安装 TentTimer"
            },
            "请稍候。操作期间请勿关闭向导或启动 TentTimer。",
        )?;
        self.add(
            window,
            PERCENT,
            w!("STATIC"),
            &format!("{}%", self.percent),
            WINDOW_STYLE(0),
            (LEFT, 195, CONTENT, 45),
            Font::Title,
            BLUE,
        )?;
        self.add(
            window,
            PROGRESS,
            w!("STATIC"),
            &self.status.clone(),
            WINDOW_STYLE(0x80),
            (LEFT, 288, CONTENT, 86),
            Font::Body,
            INK,
        )?;
        Ok(())
    }
    fn done(&mut self, window: HWND) -> Result<()> {
        let (title, summary) = match self.action() {
            Operation::Install(_) => ("安装完成", "TentTimer 已安装到当前 Windows 账户。"),
            Operation::Keep => ("已卸载 TentTimer", "用户数据已保留。重新安装时将自动恢复。"),
            Operation::Purge => ("已卸载 TentTimer", "已清理程序和可核实的用户数据。"),
        };
        self.heading(window, title, summary)?;
        if self.warnings.is_empty() {
            if self.removing {
                self.label(window,(LEFT,173,CONTENT,100),"已移除本次安装的程序入口和计划任务。其他程序、个人原件及无法确认归属的文件将保留在原位置。",Font::Body,GRAY)?;
            } else {
                self.label(
                    window,
                    (LEFT, 158, CONTENT, 30),
                    "安装位置",
                    Font::Lead,
                    INK,
                )?;
                self.multiline(window, SUMMARY, 200, 130, &self.folder.clone())?;
                self.note(
                    window,
                    349,
                    58,
                    "首次启动后，请检查计划时间、唤醒预设和模拟模式。",
                )?;
            }
        } else {
            self.label(
                window,
                (LEFT, 143, CONTENT, 34),
                "需要留意的项目",
                Font::Lead,
                INK,
            )?;
            self.multiline(window, SUMMARY, 188, 190, &self.warnings.join("\n\n"))?;
        }
        if !self.removing {
            self.option(window, LAUNCH, 414, "打开 TentTimer", self.options.launch)?;
        }
        Ok(())
    }
    pub(super) fn render(&mut self, window: HWND) -> Result<()> {
        self.clear();
        match self.page {
            Page::Welcome => self.welcome(window)?,
            Page::License => self.license(window)?,
            Page::Path => self.path_controls(window)?,
            Page::Options => self.options(window)?,
            Page::Remove => self.remove(window)?,
            Page::Confirm => self.confirm(window)?,
            Page::Progress => self.progress(window)?,
            Page::Done => self.done(window)?,
        }
        if self.page != Page::Progress {
            if self.page != Page::Done {
                self.button(window, CANCEL, "取消", (LEFT, FOOTER + 19, 88, 41))?;
                if self.index() > 0 {
                    self.button(
                        window,
                        BACK,
                        "上一步",
                        (LEFT + CONTENT - 239, FOOTER + 19, 104, 41),
                    )?;
                }
            }
            let label = match self.page {
                Page::Done => "完成",
                Page::Confirm if self.destructive() => "彻底卸载",
                Page::Confirm if self.removing => "卸载",
                Page::Confirm => "安装",
                _ => "下一步",
            };
            let next = self.button(
                window,
                NEXT,
                label,
                (LEFT + CONTENT - 122, FOOTER + 19, 122, 41),
            )?;
            if self.page == Page::License && !self.accepted {
                unsafe {
                    let _ = EnableWindow(next, false);
                }
            }
            if self.page == Page::Path {
                self.show_space(window)?;
            }
            let focus = match self.page {
                Page::License => ACCEPT,
                Page::Path => FOLDER,
                Page::Options => DESKTOP,
                Page::Remove if self.purge => PURGE,
                Page::Remove => KEEP,
                _ => NEXT,
            };
            unsafe {
                let _ = SetFocus(Some(control(window, focus)?));
            }
        }
        unsafe {
            let _ = InvalidateRect(Some(window), None, true);
        }
        Ok(())
    }
}
