use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, Timelike};
use std::ptr::null;
use tt_scheduler::Instant;
use tt_ui::*;
use windows_sys::Win32::{Foundation::SYSTEMTIME, Globalization::*};

fn system(value: NaiveDateTime) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: value.year() as u16,
        wMonth: value.month() as u16,
        wDay: value.day() as u16,
        wHour: value.hour() as u16,
        wMinute: value.minute() as u16,
        wSecond: value.second() as u16,
        ..Default::default()
    }
}

fn localized(lang: &Locale, f: impl FnOnce(*const u16, *mut u16, i32) -> i32) -> Option<String> {
    let locale: Vec<_> = lang.culture.encode_utf16().chain([0]).collect();
    let mut buf = [0u16; 128];
    let n = f(locale.as_ptr(), buf.as_mut_ptr(), buf.len() as i32);
    (n > 1).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
}

fn locale_info(l: &Locale, field: u32) -> Option<String> {
    localized(l, |locale, result, length| unsafe {
        GetLocaleInfoEx(locale, field | LOCALE_NOUSEROVERRIDE, result, length)
    })
}

pub(crate) fn date(l: &Locale, day: NaiveDate, month: bool) -> String {
    let at = system(day.into());
    let flag = if month {
        DATE_YEARMONTH
    } else {
        DATE_SHORTDATE
    };
    localized(l, |locale, result, length| unsafe {
        GetDateFormatEx(
            locale,
            flag | LOCALE_NOUSEROVERRIDE,
            &at,
            null(),
            result,
            length,
            null(),
        )
    })
    .unwrap_or_else(|| {
        day.format(if month { "%Y-%m" } else { "%Y-%m-%d" })
            .to_string()
    })
}

pub(crate) fn local(l: &Locale, at: Instant) -> String {
    let value = at.with_timezone(&Local).naive_local();
    let system_time = system(value);
    let time = localized(l, |locale, result, length| unsafe {
        GetTimeFormatEx(
            locale,
            TIME_NOSECONDS | LOCALE_NOUSEROVERRIDE,
            &system_time,
            null(),
            result,
            length,
        )
    })
    .unwrap_or_else(|| value.format("%H:%M").to_string());
    format!("{}  {time}", date(l, value.date(), false))
}

pub(crate) struct Calendar {
    chosen: NaiveDate,
    today: NaiveDate,
    typed: String,
    first: u32,
    weekdays: [String; 7],
    rtl: bool,
}

impl Calendar {
    pub fn new(l: &Locale, selected: Option<NaiveDate>) -> Self {
        let first = locale_info(l, LOCALE_IFIRSTDAYOFWEEK)
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|n| *n < 7)
            .unwrap_or(0);
        let weekdays = std::array::from_fn(|i| {
            let day = (first + i as u32) % 7;
            locale_info(l, LOCALE_SSHORTESTDAYNAME1 + day)
                .unwrap_or_else(|| ["M", "T", "W", "T", "F", "S", "S"][day as usize].to_owned())
        });
        let today = Local::now().date_naive();
        let chosen = selected.unwrap_or(today);
        Self {
            chosen,
            today,
            typed: chosen.to_string(),
            first,
            weekdays,
            rtl: l.rtl,
        }
    }

    fn month_start(&self) -> NaiveDate {
        self.chosen.with_day(1).unwrap_or(self.chosen)
    }

    fn start(&self) -> NaiveDate {
        let head = self.month_start();
        let n = (7 + head.weekday().num_days_from_monday() - self.first) % 7;
        head.checked_sub_days(Days::new(n.into())).unwrap_or(head)
    }

    fn adjacent_month(&self, previous: bool) -> Option<NaiveDate> {
        let shift = Months::new(1);
        let day = if previous {
            self.chosen.checked_sub_months(shift)
        } else {
            self.chosen.checked_add_months(shift)
        };
        day.filter(|day| (1..=9999).contains(&day.year()))
    }

    fn choose(&mut self, day: Option<NaiveDate>) {
        if let Some(day) = day.filter(|d| (1..=9999).contains(&d.year())) {
            self.chosen = day;
            self.typed = day.to_string();
        }
    }

    pub fn input(&mut self, text: String) {
        self.typed = text;
        if let Some(value) = self.valid() {
            self.chosen = value
        }
    }

    fn valid(&self) -> Option<NaiveDate> {
        self.typed
            .trim()
            .parse::<NaiveDate>()
            .ok()
            .filter(|d| (1..=9999).contains(&d.year()))
    }

    /// Some(None) clears a date. None keeps the calendar open.
    pub fn click(&mut self, id: &str) -> Option<Option<NaiveDate>> {
        match id {
            "date-back" => self.choose(self.adjacent_month(true)),
            "date-next" => self.choose(self.adjacent_month(false)),
            "date-reset" => return Some(None),
            "date-today" => return Some(Some(self.today)),
            "date-apply" => return self.valid().map(Some),
            _ => {
                if let Some(value) = id
                    .strip_prefix("date-day-")
                    .and_then(|s| s.parse::<NaiveDate>().ok())
                    .filter(|d| (1..=9999).contains(&d.year()))
                {
                    return Some(Some(value));
                }
            }
        }
        None
    }

    pub fn key(&mut self, code: u32) -> Option<Option<NaiveDate>> {
        match code {
            13 => return self.click("date-apply"),
            33 => return self.click("date-back"),
            34 => return self.click("date-next"),
            37 | 39 if (code == 37) != self.rtl => self.choose(self.chosen.pred_opt()),
            37 | 39 => self.choose(self.chosen.succ_opt()),
            38 => self.choose(self.chosen.checked_sub_days(Days::new(7))),
            40 => self.choose(self.chosen.checked_add_days(Days::new(7))),
            _ => {}
        }
        None
    }

    pub fn draw(&self, ui: &mut Ui) {
        ui.modal();
        let bounds = ui.bounds();
        ui.fill(bounds, 0., 0x60000000);
        ui.cover("date-close", bounds);
        let box_ = bounds.mid(360_f32.min(bounds.w - 20.), 410_f32.min(bounds.h - 16.));
        ui.fill(box_, 22., ui.p.surface);
        ui.outline(box_, 22., ui.p.outline, 1.);
        ui.cover("date-panel", box_);
        let content = box_.inset(14.);
        let header = content.top(34.);
        // Draw in logical coordinates so both chevrons follow grid direction.
        for (id, rect, direction, label) in [
            ("date-back", header.left(34.), -1., "Audit.Previous"),
            ("date-next", header.end(34.), 1., "Audit.Next"),
        ] {
            let color = if self.adjacent_month(direction < 0.).is_some() {
                ui.icon_button(id, rect, "", ui.t(label));
                ui.p.muted
            } else {
                opacity(ui.p.muted, 95)
            };
            let point = pt(rect.cx() + 3. * direction, rect.cy());
            for dy in [-6., 6.] {
                ui.line(
                    pt(rect.cx() - 3. * direction, rect.cy() + dy),
                    point,
                    color,
                    1.8,
                );
            }
        }
        ui.text(
            header.pad(38., 0.),
            date(&ui.l, self.chosen, true),
            16.,
            ui.p.ink,
            600,
            Align::Center,
        );
        let footer = content.last(36.);
        let input = footer.shift(0., -44.);
        let top = header.bottom() + 3.;
        let week = r(header.x, top, header.w, 23.);
        let col = week.w / 7.;
        let row = (input.y - week.bottom() - 6.) / 6.;
        for (i, name) in self.weekdays.iter().enumerate() {
            ui.text(
                week.left(col).shift(i as f32 * col, 0.),
                name,
                12.,
                ui.p.muted,
                500,
                Align::Center,
            );
        }
        let start = self.start();
        for index in 0..42 {
            let Some(day) = start.checked_add_days(Days::new(index)) else {
                break;
            };
            if !(1..=9999).contains(&day.year()) {
                continue;
            }
            let cell = r(
                week.x + (index % 7) as f32 * col,
                week.bottom() + (index / 7) as f32 * row,
                col,
                row,
            );
            let round = cell.mid(row - 2., row - 2.);
            let id = format!("date-day-{day}");
            let color = if day == self.chosen {
                ui.fill(round, row / 2., ui.p.primary);
                ui.p.on_primary
            } else if day == self.today {
                ui.outline(round, row / 2., ui.p.primary, 1.5);
                ui.p.primary
            } else if day.month() == self.chosen.month() {
                ui.p.ink
            } else {
                ui.p.muted
            };
            ui.push_hit(&id, cell, Cursor::Hand, false, false);
            ui.state(&id, round, row / 2.);
            ui.text(cell, day.day().to_string(), 13., color, 500, Align::Center);
        }
        ui.field_style(
            "date-input",
            input.cut(44.),
            &self.typed,
            "YYYY-MM-DD",
            Input::IsoDate,
            14.,
            Align::Start,
            10,
        );
        ui.button(
            "date-apply",
            input.end(36.),
            "",
            "Check",
            if self.valid().is_some() {
                Button::Primary
            } else {
                Button::Disabled
            },
        );
        ui.tip("date-apply", ui.t("PickDate"));
        let width = (footer.w - 46.) / 2.;
        ui.button(
            "date-reset",
            footer.left(width),
            ui.t("Clear"),
            "",
            Button::Text,
        );
        ui.button(
            "date-today",
            footer.left(width).shift(width + 4., 0.),
            ui.t("Today"),
            "",
            Button::Tonal,
        );
        ui.icon_button("date-dismiss", footer.end(36.), "Close", ui.t("Close"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_picker_supports_week_starts_leap_day_keyboard_navigation_and_clear() {
        let jan = NaiveDate::from_ymd_opt(2028, 1, 31).unwrap();
        let feb = NaiveDate::from_ymd_opt(2028, 2, 29).unwrap();
        let mut picker = Calendar::new(&Locale::new("en"), Some(jan));
        assert_eq!(
            picker.start().weekday().num_days_from_monday(),
            picker.first
        );
        assert_eq!(picker.click("date-next"), None);
        assert_eq!(picker.chosen, feb);
        assert_eq!(picker.key(13), Some(Some(feb)));
        picker.key(38);
        assert_eq!(picker.chosen, feb - Days::new(7));
        picker.key(40);
        assert_eq!(picker.chosen, feb);
        picker.key(39);
        assert_eq!(picker.chosen.month(), 3);
        picker.key(37);
        assert_eq!(picker.chosen, feb);
        assert_eq!(picker.click("date-reset"), Some(None));
        assert_eq!(picker.click("date-day-2028-01-31"), Some(Some(jan)));
        picker.input("2027-02-29".into());
        assert_eq!(picker.key(13), None);
        picker.input("2028-02-29".into());
        assert_eq!(picker.key(13), Some(Some(feb)));
        assert_eq!(picker.click("date-today"), Some(Some(picker.today)));
        let mut arabic = Calendar::new(&Locale::new("ar"), Some(feb));
        arabic.key(37);
        assert_eq!(arabic.chosen, feb + Days::new(1));
        arabic.key(39);
        assert_eq!(arabic.chosen, feb);
        arabic.key(34);
        assert_eq!(arabic.chosen.month(), 3);
        arabic.key(33);
        assert_eq!(arabic.chosen, feb);
    }
}
