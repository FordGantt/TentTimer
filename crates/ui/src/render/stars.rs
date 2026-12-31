//! Two independent, premultiplied star planes. A frame only translates and
//! composites two cached bitmaps. Rebuild on a size or DPI change. Dropping
//! the cache releases both textures when the theme is no longer visible.
use super::*;

fn sample(mut value: u32) -> f32 {
    value = value.wrapping_mul(0x9e37_79b9);
    value ^= value >> 16;
    value = value.wrapping_mul(0x21f0_aaad);
    value ^= value >> 15;
    (value & 65535) as f32 / 65535.
}

struct Plane {
    width: f32,
    height: f32,
    dpi: u32,
    image: ID2D1Bitmap,
}
#[derive(Default)]
pub(super) struct Sky([Option<Plane>; 2]);

fn draw_field(target: &ID2D1RenderTarget, area: Rect, near: bool, alpha: f32) -> Result<()> {
    let count = if near {
        (area.w * area.h / 2430.).clamp(8., 160.)
    } else {
        (area.w * area.h / 465.).clamp(8., 900.)
    } as u32;
    let shades = [0xffe6f2ff, 0xffb8d2ff, 0xfff7faff];
    unsafe {
        let brush = target.CreateSolidColorBrush(&color(shades[0]), None)?;
        for n in 0..count {
            let seed = n * 5 + if near { 1579 } else { 641 };
            let x = sample(seed);
            let y = sample(seed + 1);
            let fade = ((y - 0.18) / 0.74).clamp(0., 1.);
            let fade = 1. - fade * fade * (3. - 2. * fade);
            let brightness = fade
                * if near {
                    0.76 + 0.24 * sample(seed + 2)
                } else {
                    0.49 + 0.51 * sample(seed + 2)
                };
            if brightness < 0.04 {
                continue;
            }
            let radius = if near {
                0.79 + 1.18 * sample(seed + 3).powf(2.4)
            } else {
                0.35 + 0.46 * sample(seed + 3)
            };
            let mut ink = color(shades[(sample(seed + 4) * 2.999) as usize]);
            ink.a = brightness * alpha;
            brush.SetColor(&ink);
            target.FillEllipse(
                &D2D1_ELLIPSE {
                    point: v(area.x + area.w * x, area.y + area.h * y),
                    radiusX: radius,
                    radiusY: radius,
                },
                &brush,
            );
        }
    }
    Ok(())
}

fn layer(target: &ID2D1RenderTarget, rect: Rect, near: bool, dpi: u32) -> Result<Plane> {
    let size = D2D_SIZE_F {
        width: rect.w,
        height: rect.h,
    };
    let format = D2D1_PIXEL_FORMAT {
        format: DXGI_FORMAT_B8G8R8A8_UNORM,
        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
    };
    unsafe {
        let compatible = target.CreateCompatibleRenderTarget(
            Some(&size),
            None,
            Some(&format),
            D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
        )?;
        compatible.BeginDraw();
        compatible.Clear(Some(&color(0)));
        let status = draw_field(&compatible, crate::r(0., 0., rect.w, rect.h), near, 1.);
        compatible.EndDraw(None, None)?;
        status?;
        Ok(Plane {
            width: rect.w,
            height: rect.h,
            dpi,
            image: compatible.GetBitmap()?,
        })
    }
}
impl Sky {
    pub(super) fn show(
        &mut self,
        target: &ID2D1RenderTarget,
        rect: Rect,
        near: bool,
        alpha: f32,
        dpi: u32,
    ) {
        let slot = &mut self.0[near as usize];
        if slot
            .as_ref()
            .is_none_or(|p| p.dpi != dpi || p.width != rect.w || p.height != rect.h)
        {
            *slot = layer(target, rect, near, dpi).ok();
        }
        if let Some(p) = slot {
            draw_bitmap(target, &p.image, rect, alpha);
        } else {
            // Some software drivers cannot allocate compatible surfaces.
            let _ = draw_field(target, rect, near, alpha);
        }
    }
}
