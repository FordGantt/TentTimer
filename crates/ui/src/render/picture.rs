use super::{bitmap, draw_bitmap};
use crate::{Fit, Raster, Wallpaper, r};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::Read,
    path::{Component, Path, PathBuf, Prefix},
    ptr::null,
    sync::{Mutex, mpsc},
};
use windows::Win32::{
    Graphics::{Direct2D::*, Imaging::*},
    System::Com::*,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

const LIMIT: u64 = 64 * 1024 * 1024;
pub(crate) const IMAGE_READY: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 35;
const LOGO: &[u8] = include_bytes!("../../../../assets/icons/tenttimer.png");

pub(super) fn logo(rt: &ID2D1RenderTarget) -> Result<ID2D1Bitmap> {
    bitmap(rt, &decode_wic(LOGO)?).map_err(Into::into)
}
pub fn check_wallpaper(path: &Path) -> bool {
    matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        && path.is_absolute()
        && path.extension().is_some_and(|e| {
            matches!(
                &*e.to_string_lossy().to_ascii_lowercase(),
                "jpg" | "jpeg" | "png" | "webp"
            )
        })
        && fs::metadata(path).is_ok_and(|m| m.is_file() && (1..=LIMIT).contains(&m.len()))
}

fn dimensions(w: u32, h: u32) -> Result<(u32, u32)> {
    ensure!(
        w > 0 && h > 0 && w.max(h) <= 32768 && w as u64 * h as u64 <= 36_000_000,
        "Image too large"
    );
    let scale = (4096. / w.max(h) as f32).min(1.);
    Ok((
        ((w as f32 * scale).round() as u32).max(1),
        ((h as f32 * scale).round() as u32).max(1),
    ))
}

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}
fn decode_wic(data: &[u8]) -> Result<Raster> {
    unsafe {
        let _com = Apartment(CoInitializeEx(None, COINIT_MULTITHREADED).is_ok());
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(data)?;
        let decoder =
            factory.CreateDecoderFromStream(&stream, null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let (dw, dh) = dimensions(w, h)?;
        let converter = factory.CreateFormatConverter()?;
        let format = &GUID_WICPixelFormat32bppPBGRA;
        if (w, h) == (dw, dh) {
            converter.Initialize(
                &frame,
                format,
                WICBitmapDitherTypeNone,
                None,
                0.,
                WICBitmapPaletteTypeCustom,
            )?;
        } else {
            let scaler = factory.CreateBitmapScaler()?;
            scaler.Initialize(&frame, dw, dh, WICBitmapInterpolationModeFant)?;
            converter.Initialize(
                &scaler,
                format,
                WICBitmapDitherTypeNone,
                None,
                0.,
                WICBitmapPaletteTypeCustom,
            )?;
        }
        let mut pixels = vec![0u8; (dw * dh * 4) as usize];
        converter.CopyPixels(null(), dw * 4, &mut pixels)?;
        Ok(Raster {
            w: dw,
            h: dh,
            pixels: pixels.into(),
        })
    }
}
fn decode_webp(data: &[u8]) -> Result<Raster> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(data))?;
    decoder.set_memory_limit(192 * 1024 * 1024);
    let (w, h) = decoder.dimensions();
    let (dw, dh) = dimensions(w, h)?;
    let channels = if decoder.has_alpha() { 4 } else { 3 };
    let mut buf = vec![0; decoder.output_buffer_size().context("WebP dimensions")?];
    decoder.read_image(&mut buf)?;
    let mut pixels = Vec::with_capacity((dw * dh * 4) as usize);
    for y in 0..dh {
        for x in 0..dw {
            let n = ((y * h / dh) * w + x * w / dw) as usize * channels;
            let a = if channels == 4 { buf[n + 3] } else { 255 };
            let part = |i: usize| ((buf[n + i] as u16 * a as u16 + 127) / 255) as u8;
            pixels.extend([part(2), part(1), part(0), a]);
        }
    }
    Ok(Raster {
        w: dw,
        h: dh,
        pixels: pixels.into(),
    })
}
pub fn decode_picture(data: &[u8]) -> Result<Raster> {
    ensure!(
        !data.is_empty() && data.len() as u64 <= LIMIT,
        "Invalid image size"
    );
    if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        return decode_webp(data);
    }
    ensure!(
        data.starts_with(b"\x89PNG\r\n\x1a\n") || data.starts_with(b"\xff\xd8\xff"),
        "Unsupported image format"
    );
    decode_wic(data)
}

fn blur(image: &mut Raster, amount: u8) {
    if amount == 0 {
        return;
    }
    let radius = (amount as usize / 2).max(1);
    let (w, h) = (image.w as usize, image.h as usize);
    let pixels = std::sync::Arc::make_mut(&mut image.pixels);
    let mut temp = vec![0; pixels.len()];
    // Three separable box passes approximate a Gaussian. Each pass uses a
    // sliding integer sum, with cost independent of the requested radius.
    for _ in 0..3 {
        blur_pass(pixels, &mut temp, w, h, radius);
        blur_pass(&temp, pixels, h, w, radius);
    }
}
fn blur_pass(source: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    for y in 0..h {
        let line = &source[4 * y * w..4 * (y + 1) * w];
        let mut total = [0u32; 4];
        let span = (2 * radius + 1) as u32;
        for n in 0..=radius * 2 {
            let idx = n.saturating_sub(radius).min(w - 1) * 4;
            for i in 0..4 {
                total[i] += line[idx + i] as u32;
            }
        }
        for x in 0..w {
            let left = x.saturating_sub(radius) * 4;
            let right = (x + radius + 1).min(w - 1) * 4;
            let index = (x * h + y) * 4;
            for i in 0..4 {
                dst[index + i] = ((total[i] + span / 2) / span) as u8;
                total[i] = total[i] + line[right + i] as u32 - line[left + i] as u32;
            }
        }
    }
}

// A failed decode is cached like a successful one. Selecting a repaired
// file explicitly requests one retry without polling the filesystem.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Key {
    file: PathBuf,
    blur: u8,
    revision: u64,
}
pub(super) struct Background {
    hwnd: isize,
    current: Option<Key>,
    job: Option<(Key, mpsc::Receiver<Option<Raster>>)>,
    texture: Option<ID2D1Bitmap>,
    pub(super) failed: bool,
}
impl Background {
    pub fn new(hwnd: isize) -> Self {
        Self {
            hwnd,
            current: None,
            job: None,
            texture: None,
            failed: false,
        }
    }
    pub fn clear(&mut self) {
        self.failed = false;
        self.current = None;
        self.job = None;
        self.texture = None;
    }
    fn load(&mut self, key: Key) {
        let (tx, rx) = mpsc::channel();
        let hwnd = self.hwnd;
        self.job = Some((key.clone(), rx));
        if std::thread::Builder::new()
            .name("wallpaper".into())
            .spawn(move || {
                // Across several settings windows only one high-resolution decode
                // may be in flight. No file access happens in the render loop.
                static ONE: Mutex<()> = Mutex::new(());
                let result = (|| {
                    let _guard = ONE.lock().ok()?;
                    if !check_wallpaper(&key.file) {
                        return None;
                    }
                    let mut bytes = Vec::new();
                    fs::File::open(key.file)
                        .ok()?
                        .take(LIMIT + 1)
                        .read_to_end(&mut bytes)
                        .ok()?;
                    let mut image = decode_picture(&bytes).ok()?;
                    blur(&mut image, key.blur);
                    Some(image)
                })();
                if tx.send(result).is_ok() && hwnd != 0 {
                    unsafe {
                        PostMessageW(hwnd as _, IMAGE_READY, 0, 0);
                    }
                }
            })
            .is_err()
        {
            self.failed = true;
            self.current = self.job.take().map(|(key, _)| key);
            self.texture = None;
        }
    }

    // A draft may be cancelled while a large photo is still decoding. Never
    // present a stale draft (even for one frame) or enqueue a worker per tick.
    fn resolve(&mut self, wanted: Key, upload: impl FnOnce(&Raster) -> Option<ID2D1Bitmap>) {
        if self
            .current
            .as_ref()
            .is_some_and(|key| key.file != wanted.file)
        {
            self.current = None;
            self.texture = None;
        }
        if let Some((key, rx)) = &self.job {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                result if key == &wanted => {
                    self.texture = result.ok().flatten().as_ref().and_then(upload);
                    self.failed = self.texture.is_none();
                    self.current = Some(key.clone());
                }
                _ => {}
            }
            self.job = None;
        }
        if self.current.as_ref() != Some(&wanted) {
            self.load(wanted);
        }
    }
    pub fn draw(&mut self, rt: &ID2D1RenderTarget, settings: &Wallpaper) {
        let wanted = Key {
            file: settings.file.clone(),
            blur: settings.blur.clamp(0., 32.).round() as u8,
            revision: settings.revision,
        };
        self.resolve(wanted, |pic| bitmap(rt, pic).ok());
        let Some(image) = &self.texture else { return };
        let opacity = settings.opacity.clamp(0., 1.) * (1. - settings.shade.clamp(0., 1.));
        let size = unsafe { rt.GetSize() };
        let (w, h) = (size.width, size.height);
        let image_size = unsafe { image.GetSize() };
        let (iw, ih) = (image_size.width, image_size.height);
        if settings.fit == Fit::Tile {
            unsafe {
                if let Ok(brush) = rt.CreateBitmapBrush(image, None, None) {
                    brush.SetExtendModeX(D2D1_EXTEND_MODE_WRAP);
                    brush.SetExtendModeY(D2D1_EXTEND_MODE_WRAP);
                    brush.SetOpacity(opacity);
                    rt.FillRectangle(&super::bounds(r(0., 0., w, h)), &brush);
                }
            }
            return;
        }
        let (dw, dh) = match settings.fit {
            Fit::Fill | Fit::Fit => {
                let scale = if settings.fit == Fit::Fill {
                    (w / iw).max(h / ih)
                } else {
                    (w / iw).min(h / ih)
                };
                (iw * scale, ih * scale)
            }
            Fit::Center => (iw, ih),
            _ => (w, h),
        };
        draw_bitmap(
            rt,
            image,
            r((w - dw) * 0.5, (h - dh) * 0.5, dw, dh),
            opacity,
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancelled_decode_never_replaces_active_wallpaper() {
        let saved = Key {
            file: PathBuf::from("saved.png"),
            blur: 0,
            revision: 0,
        };
        let alternate = Key {
            file: PathBuf::from("draft.png"),
            blur: 8,
            revision: 1,
        };
        let mut state = Background::new(0);
        let (tx, rx) = mpsc::channel();
        state.current = Some(saved.clone());
        state.job = Some((alternate, rx));
        tx.send(Some(Raster {
            w: 1,
            h: 1,
            pixels: vec![255; 4].into(),
        }))
        .unwrap();
        state.resolve(saved.clone(), |_| panic!("stale draft was uploaded"));
        assert_eq!(state.current, Some(saved.clone()));
        assert!(state.job.is_none() && !state.failed);

        let (tx, rx) = mpsc::channel();
        state.job = Some((saved.clone(), rx));
        tx.send(None).unwrap();
        state.resolve(saved, |_| panic!("missing texture was uploaded"));
        assert!(state.failed && state.texture.is_none() && state.job.is_none());
    }

    #[test]
    fn explicitly_reselecting_same_file_retries_decode_once() {
        let mut state = Background::new(0);
        let selected = Key {
            file: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../assets/icons/tenttimer.png"),
            blur: 0,
            revision: 0,
        };
        let (tx, rx) = mpsc::channel();
        state.job = Some((selected.clone(), rx));
        tx.send(None).unwrap();
        state.resolve(selected.clone(), |_| panic!("failed decode"));
        assert!(state.failed && state.job.is_none());
        state.resolve(selected.clone(), |_| panic!("unexpected per-frame retry"));
        assert!(state.job.is_none());

        let reselected = Key {
            revision: 1,
            ..selected
        };
        state.resolve(reselected.clone(), |_| panic!("old upload"));
        let (key, rx) = state.job.take().expect("retry missing");
        assert_eq!(key, reselected);
        let image = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(image.w, image.h);
    }

    #[test]
    fn decode_branded_png_and_reject_truncated_or_oversize() {
        let mut logo = decode_picture(LOGO).unwrap();
        assert!(logo.w >= 128 && logo.w == logo.h);
        let original = logo.pixels.clone();
        blur(&mut logo, 12);
        assert_ne!(original, logo.pixels);
        assert!(decode_picture(&LOGO[..8]).is_err());
        assert!(dimensions(50000, 50000).is_err());
        assert_eq!(dimensions(8000, 4000).unwrap(), (4096, 2048));
        let mut tiny = Raster {
            w: 1,
            h: 1,
            pixels: vec![120, 32, 11, 180].into(),
        };
        blur(&mut tiny, 32);
        assert_eq!(&*tiny.pixels, &[120, 32, 11, 180]);
    }
}
