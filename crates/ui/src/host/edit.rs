//! Native text editing supplies Windows IME, caret, selection and clipboard
//! support. Only the focused editor exists as a child HWND.
use super::*;
use windows_sys::Win32::UI::Controls::{EM_CHARFROMPOS, EM_SETLIMITTEXT, EM_SETMARGINS, EM_SETSEL};

pub(super) struct Edit {
    hwnd: HWND,
    id: String,
    font: HFONT,
    brush: HBRUSH,
    fg: u32,
    bg: u32,
    bounds: (i32, i32, i32, i32),
    height: i32,
    language: &'static str,
}
impl Drop for Edit {
    fn drop(&mut self) {
        unsafe {
            RemoveWindowSubclass(self.hwnd, Some(subclass), 1);
            DestroyWindow(self.hwnd);
            DeleteObject(self.font);
            DeleteObject(self.brush);
        }
    }
}
fn rgb(v: u32) -> u32 {
    ((v >> 16) & 255) | (v & 0xff00) | ((v & 255) << 16)
}
fn colors(field: &Field, style: &Style) -> (u32, u32) {
    let p = style.theme.palette();
    let bg = match field.kind {
        Input::Search | Input::SearchWithSuffix(_) => p.search,
        Input::Time => p.subtle,
        _ => p.surface,
    };
    (
        rgb(p.ink),
        rgb(mix(p.surface, bg, ((bg >> 24) as f32) / 255.)),
    )
}
fn rect(field: &Field, dpi: u32) -> (i32, i32, i32, i32) {
    let area = field.rect;
    let h = (field.size * 1.45).min(area.h);
    (
        scale(area.x, dpi),
        scale(area.cy() - h * 0.5, dpi),
        scale(area.w, dpi).max(1),
        scale(h, dpi).max(1),
    )
}
fn font(field: &Field, locale: &Locale, dpi: u32) -> HFONT {
    let nums = matches!(field.kind, Input::Time | Input::IsoDate);
    unsafe {
        CreateFontW(
            -scale(field.size, dpi),
            0,
            0,
            0,
            if field.kind == Input::Time { 600 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET as _,
            0,
            0,
            CLEARTYPE_QUALITY as _,
            0,
            wide(if nums { "Segoe UI" } else { locale.font() }).as_ptr(),
        )
    }
}
fn current_text(h: HWND) -> String {
    unsafe {
        let mut buf = vec![0u16; (GetWindowTextLengthW(h).clamp(0, 65535) + 1) as usize];
        let len = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32);
        String::from_utf16_lossy(&buf[..len.max(0) as usize])
    }
}
impl Window {
    pub(super) fn end_edit(&self) {
        let editor = self.edit.borrow_mut().take();
        self.input.borrow_mut().native.clear();
        if let Some(e) = editor {
            unsafe {
                if GetFocus() == e.hwnd && !self.destroyed.get() {
                    SetFocus(self.hwnd);
                }
            }
            drop(e);
        }
    }

    pub(super) fn set_focus(&self, id: &str, keyboard: bool) {
        let (changed, editing) = {
            let mut i = self.input.borrow_mut();
            let changed = i.focus != id;
            i.focus = id.to_owned();
            i.keyboard = keyboard;
            (changed, !id.is_empty() && i.native == id)
        };
        if editing {
            if keyboard && let Some(hwnd) = self.edit.borrow().as_ref().map(|e| e.hwnd) {
                unsafe {
                    SendMessageW(hwnd, EM_SETSEL, 0, -1);
                }
            }
            return;
        }
        self.end_edit();
        let field = self
            .data
            .try_borrow()
            .ok()
            .and_then(|d| d.frame.field(id).cloned());
        if let Some(field) = field {
            self.open_edit(&field, keyboard);
        } else if !self.spec.no_activate && self.visible() {
            unsafe {
                SetFocus(self.hwnd);
            }
        }
        if changed {
            self.notify(Event::Focus(id.to_owned()));
        }
        self.repaint();
    }
    fn open_edit(&self, field: &Field, keyboard: bool) {
        let Ok(view) = self.view.try_borrow() else {
            return;
        };
        let style = view.style();
        drop(view);
        let dpi = self.dpi.get();
        let (x, y, w, h) = rect(field, dpi);
        let mut flags = WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32;
        if field.kind == Input::Number {
            flags |= ES_NUMBER as u32;
        }
        flags |= match field.align {
            Align::Center => ES_CENTER,
            Align::End => ES_RIGHT,
            _ => ES_LEFT,
        } as u32;
        unsafe {
            let hwnd = CreateWindowExW(
                if style.lang.rtl && !matches!(field.kind, Input::Time | Input::IsoDate) {
                    WS_EX_RTLREADING
                } else {
                    0
                },
                windows_sys::w!("EDIT"),
                wide(&field.text).as_ptr(),
                flags,
                x,
                y,
                w,
                h,
                self.hwnd,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            if hwnd.is_null() {
                return;
            }
            let (fg, bg) = colors(field, &style);
            let font = font(field, &style.lang, dpi);
            SendMessageW(hwnd, WM_SETFONT, font as usize, 0);
            SendMessageW(hwnd, EM_SETMARGINS, 3, 0);
            SendMessageW(hwnd, EM_SETLIMITTEXT, field.max as usize, 0);
            SetWindowSubclass(hwnd, Some(subclass), 1, self.hwnd as _);
            *self.edit.borrow_mut() = Some(Edit {
                hwnd,
                id: field.id.clone(),
                font,
                brush: CreateSolidBrush(bg),
                fg,
                bg,
                bounds: (x, y, w, h),
                height: scale(field.size, dpi),
                language: style.lang.code,
            });
            self.input.borrow_mut().native = field.id.clone();
            ShowWindow(hwnd, SW_SHOW);
            SetFocus(hwnd);
            if keyboard || field.kind == Input::Time {
                SendMessageW(hwnd, EM_SETSEL, 0, -1);
            }
        }
    }
    pub(super) fn click_edit(&self, p: Point) {
        let editor = self
            .edit
            .borrow()
            .as_ref()
            .map(|e| (e.hwnd, e.bounds, e.id.clone()));
        if let Some((h, (x, y, _, _), id)) = editor {
            if self
                .data
                .borrow()
                .frame
                .field(&id)
                .is_some_and(|f| f.kind == Input::Time)
            {
                return;
            }
            let lp = (scale(p.x, self.dpi.get()) - x).max(0) as isize
                | (((scale(p.y, self.dpi.get()) - y).max(0) as isize) << 16);
            unsafe {
                let pos = SendMessageW(h, EM_CHARFROMPOS, 0, lp) & 65535;
                SendMessageW(h, EM_SETSEL, pos as _, pos);
            }
        }
    }
    pub(super) fn move_edit(&self, field: &Field, style: &Style) {
        let dpi = self.dpi.get();
        let Some((h, bounds)) = self.edit.borrow().as_ref().map(|e| (e.hwnd, e.bounds)) else {
            return;
        };
        let target = rect(field, dpi);
        let fg_bg = colors(field, style);
        let mut new_font = None;
        {
            let mut edit = self.edit.borrow_mut();
            let Some(e) = edit.as_mut() else {
                return;
            };
            if e.height != scale(field.size, dpi) || e.language != style.lang.code {
                new_font = Some((font(field, &style.lang, dpi), e.font));
                e.height = scale(field.size, dpi);
                e.language = style.lang.code;
            }
            if fg_bg != (e.fg, e.bg) {
                (e.fg, e.bg) = fg_bg;
                unsafe {
                    DeleteObject(e.brush);
                    e.brush = CreateSolidBrush(e.bg);
                    InvalidateRect(h, null(), 1);
                }
            }
            e.bounds = target;
        }
        unsafe {
            if let Some((f, old)) = new_font {
                SendMessageW(h, WM_SETFONT, f as _, 1);
                if let Some(e) = self.edit.borrow_mut().as_mut() {
                    e.font = f;
                }
                DeleteObject(old);
            }
            if target != bounds {
                let (x, y, w, h2) = target;
                SetWindowPos(h, null_mut(), x, y, w, h2, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            if current_text(h) != field.text {
                let text = wide(&field.text);
                let old = self.syncing_edit.replace(true);
                SetWindowTextW(h, text.as_ptr());
                self.syncing_edit.set(old);
                SendMessageW(h, EM_SETSEL, 0, -1);
            }
        }
    }
    pub(super) fn edit_color(&self, dc: HDC, hwnd: HWND) -> Option<isize> {
        let edit = self.edit.try_borrow().ok()?;
        let e = edit.as_ref().filter(|e| e.hwnd == hwnd)?;
        unsafe {
            SetTextColor(dc, e.fg);
            SetBkColor(dc, e.bg);
        }
        Some(e.brush as isize)
    }
    pub(super) fn edit_changed(&self, hwnd: HWND) {
        // EN_CHANGE is synchronous, painting is deferred. A user may type and
        // undo between two paints. Suppress only the view's own WM_SETTEXT.
        if self.syncing_edit.get() {
            return;
        }
        let id = self
            .edit
            .try_borrow()
            .ok()
            .and_then(|e| e.as_ref().filter(|e| e.hwnd == hwnd).map(|e| e.id.clone()));
        if let Some(id) = id {
            self.notify(Event::Change(id, current_text(hwnd)));
        }
    }
}

unsafe extern "system" fn subclass(
    h: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    data: usize,
) -> isize {
    let handled = catch_unwind(AssertUnwindSafe(|| {
        let Some(window) = find(data as HWND) else {
            return false;
        };
        let key = wp as u16;
        let time = || {
            window.input.try_borrow().ok().is_some_and(|state| {
                window.data.try_borrow().is_ok_and(|s| {
                    s.frame
                        .field(&state.native)
                        .is_some_and(|f| f.kind == Input::Time)
                })
            })
        };
        if msg == WM_CHAR
            && key >= 32
            && key != 127
            && time()
            && !matches!(key,48..=57 | 0x660..=0x669 | 0x6f0..=0x6f9 | 0x966..=0x96f | 0xff10..=0xff19)
        {
            return true;
        }
        if msg == WM_KEYDOWN
            && (matches!(key, VK_TAB | VK_RETURN | VK_ESCAPE)
                || (matches!(key, VK_UP | VK_DOWN) && time())
                || (key == VK_F4 && unsafe { GetKeyState(VK_MENU as i32) } >= 0)
                || (unsafe { GetKeyState(VK_CONTROL as i32) } < 0
                    && unsafe { GetKeyState(VK_MENU as i32) } >= 0
                    && unsafe { GetKeyState(VK_SHIFT as i32) } >= 0
                    && matches!(key, VK_S | VK_K | VK_N | VK_F)))
        {
            window.key(wp as _, lp, false);
            return true;
        }
        if msg == WM_CHAR && matches!(key, VK_TAB | VK_RETURN | VK_ESCAPE) {
            return true;
        }
        if msg == WM_KEYDOWN
            && key == VK_A
            && unsafe { GetKeyState(VK_CONTROL as i32) } < 0
            && unsafe { GetKeyState(VK_MENU as i32) } >= 0
            && unsafe { GetKeyState(VK_SHIFT as i32) } >= 0
        {
            unsafe {
                SendMessageW(h, EM_SETSEL, 0, -1);
            }
            return true;
        }
        if msg == WM_MOUSEWHEEL {
            window.wheel(wp, lp);
            return true;
        }
        false
    }));
    if handled.unwrap_or(true) {
        0
    } else {
        unsafe { DefSubclassProc(h, msg, wp, lp) }
    }
}
