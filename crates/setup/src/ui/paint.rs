//! Small GDI layer. All dimensions are logical pixels. Keep native edit,
//! checkbox and radio controls for IME, keyboard navigation and screen readers.
use super::{CONTENT, FOOTER, HEIGHT, LEFT, NEXT, Page, WIDTH, Wizard};
use std::ptr;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{Controls::*, WindowsAndMessaging::*},
    },
    core::w,
};

pub const fn color(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xff) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 0xff))
}
pub const WHITE: COLORREF = color(0xffffff);
pub const INK: COLORREF = color(0x233449);
pub const GRAY: COLORREF = color(0x52647a);
pub const BLUE: COLORREF = color(0x355b8a);
pub const PALE: COLORREF = color(0xeaf0f7);
pub const LINE: COLORREF = color(0xdce4ef);
pub const RED: COLORREF = color(0x9e3737);
pub const GREEN: COLORREF = color(0x246b5e);

#[derive(Clone, Copy)]
pub enum Font {
    Title,
    Brand,
    Lead,
    Body,
    Hint,
}
pub struct Theme {
    pub dpi: i32,
    pub icon: HICON,
    fonts: [HFONT; 5],
}

impl Theme {
    pub fn new(dpi: i32, icon: HICON) -> Self {
        let make = |size: i32, bold: bool| unsafe {
            CreateFontW(
                -(size * dpi + 48) / 96,
                0,
                0,
                0,
                if bold {
                    FW_SEMIBOLD.0 as i32
                } else {
                    FW_NORMAL.0 as i32
                },
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Microsoft YaHei UI"),
            )
        };
        Self {
            dpi,
            icon,
            fonts: [
                make(27, true),
                make(19, true),
                make(16, true),
                make(15, false),
                make(14, false),
            ],
        }
    }
    pub fn font(&self, t: Font) -> HFONT {
        self.fonts[t as usize]
    }
    pub fn px(&self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }
    pub(super) fn rect(&self, x: i32, y: i32, w: i32, h: i32) -> RECT {
        RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        }
    }
    fn text(&self, dc: HDC, rect: RECT, text: &str, font: Font, ink: COLORREF, center: bool) {
        let mut text = text.encode_utf16().collect::<Vec<_>>();
        let mut rect = rect;
        unsafe {
            let old = SelectObject(dc, self.font(font).into());
            let _ = SetTextColor(dc, ink);
            let _ = SetBkMode(dc, TRANSPARENT);
            let flags = DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
            DrawTextW(
                dc,
                &mut text,
                &mut rect,
                if center { flags | DT_CENTER } else { flags },
            );
            let _ = SelectObject(dc, old);
        }
    }
    pub fn button(&self, draw: &DRAWITEMSTRUCT, danger: bool) {
        let dc = draw.hDC;
        let rect = draw.rcItem;
        let disabled = draw.itemState.0 & ODS_DISABLED.0 != 0;
        let pressed = draw.itemState.0 & ODS_SELECTED.0 != 0;
        let primary = draw.CtlID == NEXT;
        let background = match (disabled, primary, pressed, danger) {
            (true, _, _, _) => color(0xe6ebf2),
            (_, true, true, true) => color(0x7d2626),
            (_, true, _, true) => RED,
            (_, true, true, _) => color(0x22466f),
            (_, true, _, _) => BLUE,
            (_, false, true, _) => color(0xd6e2ef),
            _ => PALE,
        };
        let ink = if disabled {
            color(0x738096)
        } else if primary {
            WHITE
        } else {
            INK
        };
        fill(dc, rect, WHITE);
        rounded(dc, rect, background, self.px(12));
        let mut label = [0u16; 128];
        let length = unsafe { GetWindowTextW(draw.hwndItem, &mut label) } as usize;
        self.text(
            dc,
            rect,
            &String::from_utf16_lossy(&label[..length]),
            Font::Body,
            ink,
            true,
        );
        if draw.itemState.0 & ODS_FOCUS.0 != 0 && draw.itemState.0 & ODS_NOFOCUSRECT.0 == 0 {
            let r = inset(rect, self.px(4));
            unsafe {
                let _ = DrawFocusRect(dc, &r);
            }
        }
    }
}

impl Drop for Theme {
    fn drop(&mut self) {
        for font in self.fonts {
            unsafe {
                let _ = DeleteObject(font.into());
            }
        }
    }
}

fn inset(r: RECT, n: i32) -> RECT {
    RECT {
        left: r.left + n,
        right: r.right - n,
        top: r.top + n,
        bottom: r.bottom - n,
    }
}
fn fill(dc: HDC, r: RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(dc, &r, brush);
        let _ = DeleteObject(brush.into());
    }
}
fn rounded(dc: HDC, r: RECT, color: COLORREF, radius: i32) {
    unsafe {
        let brush = CreateSolidBrush(color);
        let old = SelectObject(dc, brush.into());
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let _ = RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, radius, radius);
        let _ = SelectObject(dc, pen);
        let _ = SelectObject(dc, old);
        let _ = DeleteObject(brush.into());
    }
}

impl Wizard {
    fn paint(&self, dc: HDC) {
        let theme = &self.theme;
        let r = |x, y, w, h| theme.rect(x, y, w, h);
        let p = |n| theme.px(n);
        let sidebar = LEFT - 34;
        fill(dc, r(0, 0, WIDTH, HEIGHT), WHITE);
        fill(dc, r(0, 0, sidebar, HEIGHT), PALE);
        fill(dc, r(LEFT, FOOTER, CONTENT, 1), LINE);
        unsafe {
            let _ = DrawIconEx(
                dc,
                p(18),
                p(24),
                theme.icon,
                p(54),
                p(54),
                0,
                None,
                DI_NORMAL,
            );
        }
        theme.text(dc, r(81, 27, 123, 29), "TentTimer", Font::Brand, INK, false);
        theme.text(
            dc,
            r(82, 55, 115, 23),
            &format!("v{}", crate::package::VERSION),
            Font::Hint,
            GRAY,
            false,
        );
        let steps = self.steps();
        let active = self.index();
        let y0 = 124;
        let spacing = 46;
        let count = steps.len() as i32;
        fill(
            dc,
            r(38, y0 + 12, 1, spacing * (count - 1)),
            color(0xc2cfe1),
        );
        if active > 0 {
            fill(dc, r(38, y0 + 12, 1, spacing * (active as i32)), BLUE);
        }
        for (i, step) in steps.iter().enumerate() {
            let y = y0 + (i as i32) * spacing;
            let circle = r(26, y, 25, 25);
            let current = active == i;
            let done = active > i;
            let alert = current && self.destructive();
            if done || current {
                rounded(dc, circle, if alert { RED } else { BLUE }, p(25));
            } else {
                rounded(dc, circle, color(0xb9c9dd), p(25));
                rounded(dc, inset(circle, p(1)), PALE, p(25));
            }
            let mark = if done {
                "✓".to_owned()
            } else {
                (i + 1).to_string()
            };
            theme.text(
                dc,
                circle,
                &mark,
                Font::Hint,
                if done || current { WHITE } else { GRAY },
                true,
            );
            theme.text(
                dc,
                r(65, y - 2, 132, 29),
                step,
                if current { Font::Lead } else { Font::Body },
                if alert {
                    RED
                } else if current {
                    INK
                } else {
                    GRAY
                },
                false,
            );
        }
        theme.text(
            dc,
            r(26, HEIGHT - 68, 160, 22),
            "Windows 11  ·  x64",
            Font::Hint,
            GRAY,
            false,
        );
        theme.text(
            dc,
            r(26, HEIGHT - 44, 160, 22),
            "FordGantt",
            Font::Hint,
            GRAY,
            false,
        );
        match self.page {
            Page::Path if self.state.installed.is_none() => {
                rounded(
                    dc,
                    r(LEFT - 2, 180, CONTENT - 108, 38),
                    color(0x9db1cb),
                    p(7),
                );
                rounded(dc, r(LEFT - 1, 181, CONTENT - 110, 36), WHITE, p(6));
            }
            Page::Progress => {
                let bar = r(LEFT, 253, CONTENT, 12);
                rounded(dc, bar, PALE, p(12));
                if self.percent > 0 {
                    let width = (CONTENT * self.percent as i32 / 100).max(8);
                    rounded(
                        dc,
                        r(LEFT, 253, width, 12),
                        if self.destructive() { RED } else { BLUE },
                        p(12),
                    );
                }
            }
            Page::Welcome => {
                fill(dc, r(LEFT, 143, 4, 72), BLUE);
                fill(dc, r(LEFT, 253, CONTENT, 1), LINE);
            }
            Page::Options => fill(dc, r(LEFT, 302, CONTENT, 1), LINE),
            _ => {}
        }
    }
    pub fn paint_window(&self, hwnd: HWND) {
        unsafe {
            let mut state = PAINTSTRUCT::default();
            let target = BeginPaint(hwnd, &mut state);
            let (width, height) = (self.theme.px(WIDTH), self.theme.px(HEIGHT));
            let memory = CreateCompatibleDC(Some(target));
            let bitmap = CreateCompatibleBitmap(target, width, height);
            if memory.0.is_null() || bitmap.0.is_null() {
                self.paint(target);
            } else {
                let old = SelectObject(memory, bitmap.into());
                self.paint(memory);
                let _ = BitBlt(target, 0, 0, width, height, Some(memory), 0, 0, SRCCOPY);
                let _ = SelectObject(memory, old);
            }
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(memory);
            let _ = EndPaint(hwnd, &state);
        }
    }
    pub fn print(&self, dc: HDC) {
        self.paint(dc);
    }
    pub fn control_color(&self, dc: HDC, child: HWND) -> LRESULT {
        let ink = self
            .controls
            .iter()
            .find(|child_info| child_info.window == child)
            .map(|c| c.color)
            .unwrap_or(INK);
        unsafe {
            let _ = SetTextColor(dc, ink);
            let _ = SetBkColor(dc, WHITE);
            LRESULT(GetStockObject(WHITE_BRUSH).0 as isize)
        }
    }
}

pub fn set_caption_color(hwnd: HWND) {
    use windows::Win32::Graphics::Dwm::*;
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            ptr::from_ref(&WHITE).cast(),
            size_of::<COLORREF>() as u32,
        );
    }
}
