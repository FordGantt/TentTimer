use super::*;
impl Window {
    fn icon_info(&self) -> NOTIFYICONDATAW {
        let mut tip = [0u16; 128];
        let title = self
            .view
            .try_borrow()
            .map(|v| v.tray_tip())
            .unwrap_or_else(|_| "TentTimer".to_string());
        let mut count = 0;
        for ch in title.chars() {
            let len = ch.len_utf16();
            if count + len >= tip.len() || ch == '\0' {
                break;
            }
            ch.encode_utf16(&mut tip[count..count + len]);
            count += len;
        }
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as _,
            hWnd: self.hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE,
            uCallbackMessage: TRAY,
            hIcon: icon(unsafe { GetSystemMetrics(SM_CXSMICON) }),
            szTip: tip,
            ..Default::default()
        }
    }
    pub(super) fn icon_add(&self) {
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &self.icon_info()) == 0 {
                Shell_NotifyIconW(NIM_MODIFY, &self.icon_info());
            }
        }
    }
    pub(super) fn icon_update(&self) {
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &self.icon_info());
        }
    }
    pub(super) fn icon_remove(&self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.icon_info());
        }
    }
    pub(super) fn icon_event(&self, msg: u32) {
        match msg {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => self.show_self(),
            WM_RBUTTONUP | WM_CONTEXTMENU if !self.modal_active() => self.menu(),
            _ => {}
        }
    }
    fn menu(&self) {
        let Ok(v) = self.view.try_borrow() else {
            return;
        };
        let entries = v.tray_menu();
        drop(v);
        if entries.is_empty() {
            return;
        }
        let index = unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            for (i, entry) in entries.iter().enumerate() {
                match entry {
                    TrayEntry::Open(label)
                    | TrayEntry::Action(_, label)
                    | TrayEntry::Quit(label) => {
                        AppendMenuW(
                            menu,
                            MF_STRING,
                            i + 1,
                            wide(&label.replace('&', "&&")).as_ptr(),
                        );
                    }
                    TrayEntry::Separator => {
                        AppendMenuW(menu, MF_SEPARATOR, 0, null());
                    }
                }
            }
            let mut p = POINT::default();
            GetCursorPos(&mut p);
            SetForegroundWindow(self.hwnd);
            let result = TrackPopupMenu(
                menu,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                p.x,
                p.y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(menu);
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            result
        };
        // TrackPopupMenu pumps messages and a modal window may have opened.
        if index <= 0 || self.modal_active() {
            return;
        }
        match entries.get(index as usize - 1) {
            Some(TrayEntry::Open(_)) => self.show_self(),
            Some(TrayEntry::Action(id, _)) => self.notify(Event::Click(id.clone())),
            Some(TrayEntry::Quit(_)) => self.notify(Event::Click("tray.quit".into())),
            _ => {}
        }
    }
}
