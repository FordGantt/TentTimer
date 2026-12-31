//! Test-only offscreen rendering. Exercises actual Direct2D paths and DirectWrite
//! font metrics without interacting with the desktop or registering a tray app.
use super::*;
use crate::{Context, InputState, Messenger, Motion, Rect, Surface, Ui, View, WindowSpec};
use anyhow::ensure;
use std::{path::Path, sync::mpsc};
use windows::Win32::{Graphics::Imaging::*, System::Com::*};

pub fn test_context(spec: &WindowSpec) -> Context {
    let (tx, _) = mpsc::channel();
    Context {
        hwnd: 0,
        parent: None,
        owner: None,
        width: spec.w,
        height: spec.h,
        active: true,
        visible: true,
        motion: false,
        now: 1.,
        focused: String::new(),
        actions: vec![],
        messenger: Messenger { id: 0, tx },
        keep: false,
        dirty: true,
    }
}
fn prepare(spec: &WindowSpec, view: &mut impl View, dpi: u32) -> Frame {
    prepare_with_hover(spec, view, dpi, "")
}

fn prepare_with_hover(spec: &WindowSpec, view: &mut impl View, dpi: u32, hover: &str) -> Frame {
    let surface = Surface {
        w: spec.w,
        h: spec.h,
        dpi,
        now: 1.,
        active: true,
        motion: false,
    };
    let mut motions = Motion::default();
    let input = InputState {
        hover: hover.to_owned(),
        ..Default::default()
    };
    let mut ui = Ui::new(surface, view.style(), &input, &mut motions);
    view.draw(&mut ui);
    assert_eq!(
        ui.frame
            .cmds
            .iter()
            .filter(|cmd| matches!(cmd, Draw::Clip(_)))
            .count(),
        ui.frame
            .cmds
            .iter()
            .filter(|cmd| matches!(cmd, Draw::Unclip))
            .count(),
        "unbalanced clip"
    );
    ui.frame
}
pub fn test_regions(spec: &WindowSpec, view: &mut impl View) -> Vec<(String, Rect)> {
    prepare(spec, view, 96)
        .hits
        .into_iter()
        .map(|h| (h.id, h.rect))
        .collect()
}
pub fn render_preview(spec: &WindowSpec, view: &mut impl View, path: &Path) -> anyhow::Result<()> {
    render_scaled(spec, view, path, 96)
}
pub fn render_scaled(
    spec: &WindowSpec,
    view: &mut impl View,
    path: &Path,
    dpi: u32,
) -> anyhow::Result<()> {
    render_hovered(spec, view, path, dpi, "")
}

/// Draw a stable native frame with a controlled hover target. Tests can
/// compare device pixels against logical bounds without moving a real cursor.
pub fn render_hovered(
    spec: &WindowSpec,
    view: &mut impl View,
    path: &Path,
    dpi: u32,
    hover: &str,
) -> anyhow::Result<()> {
    let (w, h) = (
        (spec.w * dpi as f32 / 96.).round() as u32,
        (spec.h * dpi as f32 / 96.).round() as u32,
    );
    ensure!((1..=8192).contains(&w) && (1..=8192).contains(&h) && (48..=480).contains(&dpi));
    let style = view.style();
    let frame = prepare_with_hover(spec, view, dpi, hover);
    struct Apt(bool);
    impl Drop for Apt {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }
    unsafe {
        let _apt = Apt(CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok());
        let imaging: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let destination =
            imaging.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = factory.CreateWicBitmapRenderTarget(
            &destination,
            &D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                dpiX: dpi as f32,
                dpiY: dpi as f32,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                ..Default::default()
            },
        )?;
        let brush = target.CreateSolidColorBrush(&color(0xff000000), None)?;
        let mut renderer = Renderer {
            target,
            brush,
            icons: icons::Icons::new(factory),
            logo: None,
            pictures: vec![],
            wallpaper: picture::Background::new(0),
            sky: Default::default(),
            gradients: HashMap::new(),
            size: D2D_SIZE_U {
                width: w,
                height: h,
            },
            dpi,
        };
        renderer.paint(&style, &frame)?;
        drop(renderer);
        let pixels = w * h * 4;
        let mut bytes = vec![0; (54 + pixels) as usize];
        bytes[0..2].copy_from_slice(b"BM");
        for (i, n) in [
            (2, pixels + 54),
            (10, 54),
            (14, 40),
            (18, w),
            (22, 0u32.wrapping_sub(h)),
            (26, 32 << 16 | 1),
            (34, pixels),
        ] {
            bytes[i..i + 4].copy_from_slice(&n.to_le_bytes());
        }
        destination.CopyPixels(std::ptr::null(), w * 4, &mut bytes[54..])?;
        std::fs::write(path, bytes)?;
    }
    Ok(())
}

pub fn test_icons(spec: &WindowSpec, view: &mut impl View) -> Vec<(String, Rect)> {
    prepare(spec, view, 96)
        .cmds
        .into_iter()
        .filter_map(|draw| {
            if let Draw::Icon(rect, name, _) = draw {
                Some((name, rect))
            } else {
                None
            }
        })
        .collect()
}
