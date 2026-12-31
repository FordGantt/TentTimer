use crate::{Align, Locale};
use std::{cell::RefCell, collections::HashMap};
use windows::{
    Win32::Graphics::DirectWrite::*,
    core::{PCWSTR, Result},
};
#[derive(Hash, PartialEq, Eq)]
struct FormatKey(&'static str, u32, u16, Align, bool, bool);
#[derive(Hash, PartialEq, Eq)]
struct LayoutKey(String, u32, u32, FormatKey);
#[derive(Clone)]
pub(super) struct Text {
    pub layout: IDWriteTextLayout,
    pub width: f32,
    pub height: f32,
}
struct Fonts {
    factory: IDWriteFactory,
    formats: HashMap<FormatKey, IDWriteTextFormat>,
    layouts: HashMap<LayoutKey, Text>,
}
impl Fonts {
    fn new() -> Result<Self> {
        let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        Ok(Self {
            factory,
            formats: HashMap::new(),
            layouts: HashMap::new(),
        })
    }
    fn format(&mut self, lang: &Locale, key: FormatKey) -> Result<IDWriteTextFormat> {
        if let Some(f) = self.formats.get(&key) {
            return Ok(f.clone());
        }
        let FormatKey(_, size, weight, align, wrap, numeric) = key;
        let family = if numeric { "Segoe UI" } else { lang.font() };
        let face: Vec<_> = family.encode_utf16().chain([0]).collect();
        let culture: Vec<_> = lang.culture.encode_utf16().chain([0]).collect();
        let fmt = unsafe {
            let fmt = self.factory.CreateTextFormat(
                PCWSTR(face.as_ptr()),
                None,
                DWRITE_FONT_WEIGHT(weight as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                f32::from_bits(size),
                PCWSTR(culture.as_ptr()),
            )?;
            if lang.rtl && !numeric {
                fmt.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
            }
            fmt.SetTextAlignment(match align {
                Align::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            if !wrap {
                fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let ellipsis = self.factory.CreateEllipsisTrimmingSign(&fmt)?;
                fmt.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    },
                    &ellipsis,
                )?;
            }
            fmt
        };
        if self.formats.len() > 192 {
            self.formats.clear();
        }
        self.formats.insert(key, fmt.clone());
        Ok(fmt)
    }
    fn text(&mut self, lang: &Locale, text: &str, params: Params) -> Result<Text> {
        let Params {
            size,
            weight,
            align,
            wrap,
            numeric,
            width,
            height,
        } = params;
        // Use the same Latin face for clock numerals and ASCII labels.
        let east_asian = matches!(lang.code, "zh-Hans" | "zh-Hant" | "ko" | "ja");
        let numeric = numeric || (east_asian && text.is_ascii());
        let weight = if east_asian && !numeric && weight == 600 {
            400
        } else {
            weight
        };
        let key = LayoutKey(
            text.into(),
            width.to_bits(),
            height.to_bits(),
            FormatKey(lang.code, size.to_bits(), weight, align, wrap, numeric),
        );
        if let Some(t) = self.layouts.get(&key) {
            return Ok(t.clone());
        }
        let fmt = self.format(
            lang,
            FormatKey(lang.code, size.to_bits(), weight, align, wrap, numeric),
        )?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        let utf: Vec<_> = text.encode_utf16().collect();
        let layout = unsafe {
            self.factory
                .CreateTextLayout(&utf, &fmt, width.max(1.), height.max(1.))?
        };
        unsafe {
            layout.GetMetrics(&mut metrics)?;
        }
        let item = Text {
            layout,
            width: metrics.widthIncludingTrailingWhitespace,
            height: metrics.height,
        };
        if self.layouts.len() >= 512 {
            self.layouts.clear();
        }
        if text.len() <= 4096 {
            self.layouts.insert(key, item.clone());
        }
        Ok(item)
    }
}
pub(super) struct Params {
    pub size: f32,
    pub weight: u16,
    pub align: Align,
    pub wrap: bool,
    pub numeric: bool,
    pub width: f32,
    pub height: f32,
}
thread_local! {static CACHE:RefCell<Option<Fonts>>=const{RefCell::new(None)};}
pub(super) fn text(lang: &Locale, value: &str, params: Params) -> Result<Text> {
    CACHE.with_borrow_mut(|cache| {
        if cache.is_none() {
            *cache = Some(Fonts::new()?);
        }
        cache.as_mut().unwrap().text(lang, value, params)
    })
}
pub(crate) fn clear_fonts() {
    CACHE.with_borrow_mut(|c| *c = None);
}
pub(crate) fn measure(lang: &Locale, value: &str, size: f32, width: f32) -> (f32, f32) {
    measure_weight(lang, value, size, width, 400)
}
pub(crate) fn measure_weight(
    lang: &Locale,
    value: &str,
    size: f32,
    width: f32,
    weight: u16,
) -> (f32, f32) {
    if value.is_empty() {
        return (0., 0.);
    }
    let params = Params {
        size,
        weight,
        align: Align::Start,
        wrap: true,
        numeric: false,
        width: width.max(1.),
        height: 1_048_576.,
    };
    text(lang, value, params).map_or((width, size * 1.6), |item| (item.width, item.height))
}
#[test]
fn text_metrics_use_real_font_and_wrap() {
    let l = Locale::new("zh-Hans");
    let text = "输入任务名称，选择时间和日期。";
    let (w, h) = measure(&l, text, 16., 500.);
    assert!(w > 50. && w < 500. && h > 10.);
    assert!(measure(&l, text, 16., 80.).1 > h);
    clear_fonts();
}
