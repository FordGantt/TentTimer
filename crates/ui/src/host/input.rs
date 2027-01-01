use super::*;

pub(super) struct Press {
    id: String,
    start: Point,
    last: Point,
    drag: bool,
}
fn point(lp: isize, dpi: u32) -> Point {
    pt(
        dip(lp as i16 as i32, dpi),
        dip((lp >> 16) as i16 as i32, dpi),
    )
}
impl Window {
    fn logical(&self, mut p: Point) -> Point {
        if self.view.try_borrow().is_ok_and(|v| v.style().lang.rtl) {
            p.x = dip(self.size().0, self.dpi.get()) - p.x;
        }
        p
    }
    fn hit_at(&self, p: Point) -> Option<Hit> {
        self.data.try_borrow().ok()?.frame.hit(p).cloned()
    }
    pub(super) fn cursor(&self) {
        let current = self.input.borrow().pointer.and_then(|p| self.hit_at(p));
        let c = match current.map(|h| h.cursor) {
            Some(Cursor::Hand) => IDC_HAND,
            Some(Cursor::Edit) => IDC_IBEAM,
            Some(Cursor::Move) => IDC_SIZEALL,
            Some(Cursor::SizeX) => IDC_SIZEWE,
            Some(Cursor::SizeY) => IDC_SIZENS,
            Some(Cursor::SizeDown) => IDC_SIZENWSE,
            Some(Cursor::SizeUp) => IDC_SIZENESW,
            _ => IDC_ARROW,
        };
        unsafe {
            SetCursor(LoadCursorW(null_mut(), c));
        }
    }
    fn hover_changed(&self, over: Option<&Hit>) {
        self.tip.set(false);
        unsafe {
            KillTimer(self.hwnd, HINT);
            if over.is_some_and(|h| !h.tip.is_empty()) {
                SetTimer(self.hwnd, HINT, 650, None);
            }
        }
        self.cursor();
        self.repaint();
    }

    /// Rows can trade places and a drawer can move under a stationary mouse.
    /// Match the hover and tooltip to the just-presented hit map, without
    /// generating a synthetic mouse gesture or changing an active press.
    pub(super) fn reconcile_hover(&self) {
        let Some(p) = self.input.borrow().pointer else {
            return;
        };
        let over = self.hit_at(p);
        let id = over.as_ref().map_or("", |hit| hit.id.as_str());
        if self.input.borrow().hover != id {
            self.input.borrow_mut().hover = id.into();
            self.hover_changed(over.as_ref());
        }
    }

    pub(super) fn mouse_move(&self, lp: isize) {
        let p = point(lp, self.dpi.get());
        let over = self.hit_at(p);
        let id = over.as_ref().map_or("", |h| h.id.as_str());
        let (entered, changed) = {
            let mut i = self.input.borrow_mut();
            let entered = i.pointer.replace(p).is_none();
            let changed = i.hover != id;
            if changed {
                i.hover = id.into();
            }
            (entered, changed)
        };
        if entered {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as _,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                TrackMouseEvent(&mut track);
            }
        }
        if !changed
            && self.motion.get()
            && self.active.get()
            && self.data.try_borrow().is_ok_and(|s| s.frame.parallax)
            && self.next_frame.get().is_none()
            && self.animation.get().is_none_or(|t| t > time() + 0.020)
        {
            self.repaint();
        }
        if changed {
            self.hover_changed(over.as_ref());
        }
        let mut drag = None;
        {
            let mut press = self.pressed.borrow_mut();
            if let Some(gesture) = press.as_mut()
                && gesture.drag
                && p != gesture.last
            {
                gesture.last = p;
                drag = Some((gesture.id.clone(), gesture.start));
            }
        }
        if let Some((id, start)) = drag {
            self.notify(Event::Drag(
                id,
                DragPhase::Move,
                self.logical(start),
                self.logical(p),
            ));
        }
    }
    pub(super) fn mouse_leave(&self) {
        let changed = {
            let mut input = self.input.borrow_mut();
            input.pointer = None;
            !std::mem::take(&mut input.hover).is_empty()
        };
        self.tip.set(false);
        unsafe {
            KillTimer(self.hwnd, HINT);
        }
        if changed {
            self.repaint();
        }
    }
    pub(super) fn mouse_down(&self, lp: isize) {
        let p = point(lp, self.dpi.get());
        let hit = self.hit_at(p);
        self.tip.set(false);
        unsafe {
            KillTimer(self.hwnd, HINT);
        }
        let Some(hit) = hit else {
            self.set_focus("", false);
            return;
        };
        let field = self.data.borrow().frame.field(&hit.id).is_some();
        self.set_focus(if hit.tab { &hit.id } else { "" }, false);
        if self.destroyed.get() {
            return;
        }
        if field {
            self.click_edit(p);
            return;
        }
        {
            let mut input = self.input.borrow_mut();
            input.down = hit.id.clone();
            input.pointer = Some(p);
            input.pressed_at = time();
            input.press_point = p;
        }
        *self.pressed.borrow_mut() = Some(Press {
            id: hit.id.clone(),
            start: p,
            last: p,
            drag: hit.drag,
        });
        unsafe {
            SetCapture(self.hwnd);
        }
        if hit.drag {
            let start = self.logical(p);
            self.notify(Event::Drag(hit.id, DragPhase::Begin, start, start));
        }
        self.repaint();
    }
    pub(super) fn mouse_up(&self, lp: isize) {
        let p = point(lp, self.dpi.get());
        let down = self.pressed.borrow_mut().take();
        self.input.borrow_mut().down.clear();
        unsafe {
            if GetCapture() == self.hwnd {
                ReleaseCapture();
            }
        }
        if let Some(down) = down {
            if down.drag {
                self.notify(Event::Drag(
                    down.id,
                    DragPhase::End,
                    self.logical(down.start),
                    self.logical(p),
                ));
            } else if !down.id.is_empty() && self.hit_at(p).is_some_and(|up| up.id == down.id) {
                // Only the region that owned the press may consume its release.
                // No bubbling, including when the view closes an overlay here.
                self.notify(Event::Click(down.id));
            }
        }
        self.repaint();
    }
    pub(super) fn cancel_press(&self) {
        let press = self.pressed.borrow_mut().take();
        self.input.borrow_mut().down.clear();
        if let Some(p) = press
            && p.drag
        {
            self.notify(Event::Drag(
                p.id,
                DragPhase::Cancel,
                self.logical(p.start),
                self.logical(p.last),
            ));
        }
        self.repaint();
    }
    pub(super) fn screen_point(&self, lp: isize) -> Point {
        let mut point = POINT {
            x: lp as i16 as i32,
            y: (lp >> 16) as i16 as i32,
        };
        unsafe {
            ScreenToClient(self.hwnd, &mut point);
        }
        pt(dip(point.x, self.dpi.get()), dip(point.y, self.dpi.get()))
    }
    pub(super) fn wheel(&self, wp: usize, lp: isize) {
        let p = self.screen_point(lp);
        let id = self.data.borrow().frame.wheel(p).unwrap_or_default();
        self.tip.set(false);
        self.notify(Event::Wheel(id, (wp >> 16) as i16 as f32 / 120.));
    }
    fn tab(&self, back: bool) {
        let focus = self.input.borrow().focus.clone();
        let id = {
            let s = self.data.borrow();
            let list: Vec<_> = s
                .frame
                .hits
                .iter()
                .filter(|h| h.tab && !h.id.is_empty())
                .collect();
            if list.is_empty() {
                return;
            }
            let n = list.len();
            let next =
                list.iter()
                    .position(|h| h.id == focus)
                    .map_or(if back { n - 1 } else { 0 }, |i| {
                        if back { (i + n - 1) % n } else { (i + 1) % n }
                    });
            list[next].id.clone()
        };
        self.set_focus(&id, true);
    }
    pub(super) fn key(&self, code: u32, lp: isize, up: bool) {
        if up {
            self.notify(Event::KeyUp(code));
            return;
        }
        let down = |vk: u16| unsafe { GetKeyState(vk as _) < 0 };
        let key = Key {
            code,
            repeat: lp & (1 << 30) != 0,
            ctrl: down(VK_CONTROL),
            shift: down(VK_SHIFT),
            alt: down(VK_MENU),
        };
        if code == VK_ESCAPE as u32 {
            if key.repeat {
                return;
            }
            if self.pressed.borrow().as_ref().is_some_and(|p| p.drag) {
                self.cancel_press();
                unsafe {
                    if GetCapture() == self.hwnd {
                        ReleaseCapture();
                    }
                }
                return;
            }
        }
        if self
            .view
            .try_borrow()
            .is_ok_and(|v| v.capture_key(key, super::time()))
        {
            self.notify(Event::Key(key));
            return;
        }
        if code == VK_TAB as u32 {
            self.tab(key.shift);
            return;
        }
        if (code == VK_RETURN as u32 || code == VK_SPACE as u32) && !key.ctrl && !key.alt {
            let selected = {
                let state = self.input.borrow();
                let data = self.data.borrow();
                if state.keyboard
                    && state.native.is_empty()
                    && data.frame.hits.iter().any(|h| h.tab && h.id == state.focus)
                {
                    Some(state.focus.clone())
                } else {
                    None
                }
            };
            if let Some(id) = selected {
                if !key.repeat {
                    self.notify(Event::Click(id));
                }
                return;
            }
        }
        self.notify(Event::Key(key));
    }
}
