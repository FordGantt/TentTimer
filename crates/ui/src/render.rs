//! One render target per visible HWND. Recreate on device loss, release on
//! minimize/close. The hidden tray path never constructs a drawing device.
use windows::core::Interface;
mod icons;
pub(crate) mod picture;
mod stars;
mod typeface;
pub use picture::{check_wallpaper, decode_picture};
pub(crate) use typeface::{clear_fonts, measure, measure_weight};

use crate::{Color, Draw, Frame, Raster, Rect, Style};
use std::collections::HashMap;
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct2D::{Common::*, *},
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
    },
    core::Result,
};
use windows_numerics::{Matrix3x2, Vector2};

fn v(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
fn color(c: Color) -> D2D1_COLOR_F {
    let part = |s: u32| ((c >> s) & 255) as f32 / 255.;
    D2D1_COLOR_F {
        r: part(16),
        g: part(8),
        b: part(0),
        a: part(24),
    }
}
fn bounds(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    }
}
fn rounded(r: Rect, rad: f32) -> D2D1_ROUNDED_RECT {
    let rad = rad.min(r.w * 0.5).min(r.h * 0.5);
    D2D1_ROUNDED_RECT {
        rect: bounds(r),
        radiusX: rad,
        radiusY: rad,
    }
}
pub(crate) struct Renderer {
    target: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    icons: icons::Icons,
    logo: Option<ID2D1Bitmap>,
    pictures: Vec<(Raster, ID2D1Bitmap)>,
    wallpaper: picture::Background,
    sky: stars::Sky,
    gradients: HashMap<[Color; 3], ID2D1GradientStopCollection>,
    size: D2D_SIZE_U,
    dpi: u32,
}
impl Renderer {
    pub fn new(hwnd: isize, width: u32, height: u32, dpi: u32, software: bool) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let size = D2D_SIZE_U { width, height };
            let target = factory.CreateHwndRenderTarget(
                &D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: if software {
                        D2D1_RENDER_TARGET_TYPE_SOFTWARE
                    } else {
                        D2D1_RENDER_TARGET_TYPE_DEFAULT
                    },
                    dpiX: dpi as f32,
                    dpiY: dpi as f32,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    ..Default::default()
                },
                &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd: HWND(hwnd as _),
                    pixelSize: size,
                    presentOptions: D2D1_PRESENT_OPTIONS_NONE,
                },
            )?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
            let brush = target.CreateSolidColorBrush(&color(0xff000000), None)?;
            Ok(Self {
                target: target.cast()?,
                brush,
                icons: icons::Icons::new(factory),
                logo: None,
                pictures: Vec::new(),
                wallpaper: picture::Background::new(hwnd),
                sky: Default::default(),
                gradients: HashMap::new(),
                size,
                dpi,
            })
        }
    }
    pub fn wallpaper_failed(&mut self) -> bool {
        std::mem::take(&mut self.wallpaper.failed)
    }
    pub fn resize(&mut self, w: u32, h: u32, dpi: u32) -> Result<()> {
        if self.size.width != w || self.size.height != h {
            self.size = D2D_SIZE_U {
                width: w,
                height: h,
            };
            unsafe {
                self.target
                    .cast::<ID2D1HwndRenderTarget>()?
                    .Resize(&self.size)?;
            }
        }
        if self.dpi != dpi {
            unsafe {
                self.target.SetDpi(dpi as f32, dpi as f32);
            }
            self.dpi = dpi;
        }
        Ok(())
    }
    pub fn paint(&mut self, style: &Style, frame: &Frame) -> Result<()> {
        let rt = &self.target;
        let brush = &self.brush;
        let mut matrix = Matrix3x2::identity();
        let mut transforms = Vec::new();
        let mut wall = false;
        let mut stars = false;
        let mut clipping = 0;
        unsafe {
            rt.BeginDraw();
            rt.SetTransform(&matrix);
            rt.Clear(Some(&color(style.theme.palette().canvas)));
            for cmd in &frame.cmds {
                match cmd {
                    Draw::Fill(rect, radius, c) => {
                        brush.SetColor(&color(*c));
                        if *radius <= 0. {
                            rt.FillRectangle(&bounds(*rect), brush)
                        } else {
                            rt.FillRoundedRectangle(&rounded(*rect, *radius), brush)
                        }
                    }
                    Draw::Outline(rect, radius, c, weight) => {
                        brush.SetColor(&color(*c));
                        rt.DrawRoundedRectangle(&rounded(*rect, *radius), brush, *weight, None);
                    }
                    Draw::Ellipse(rect, c, weight) => {
                        brush.SetColor(&color(*c));
                        let shape = D2D1_ELLIPSE {
                            point: v(rect.cx(), rect.cy()),
                            radiusX: rect.w * 0.5,
                            radiusY: rect.h * 0.5,
                        };
                        if *weight == 0. {
                            rt.FillEllipse(&shape, brush)
                        } else {
                            rt.DrawEllipse(&shape, brush, *weight, None)
                        }
                    }
                    Draw::Line(a, b, c, weight) => {
                        brush.SetColor(&color(*c));
                        rt.DrawLine(v(a.x, a.y), v(b.x, b.y), brush, *weight, None);
                    }
                    Draw::Stars(rect, near, alpha) => {
                        stars = true;
                        self.sky.show(rt, *rect, *near, *alpha, self.dpi);
                    }
                    Draw::Gradient(rect, radius, colors, direction) => {
                        if self.gradients.len() > 36 {
                            self.gradients.clear();
                        }
                        if !self.gradients.contains_key(colors) {
                            let stops: [D2D1_GRADIENT_STOP; 3] =
                                std::array::from_fn(|i| D2D1_GRADIENT_STOP {
                                    position: i as f32 * 0.5,
                                    color: color(colors[i]),
                                });
                            if let Ok(series) = rt.CreateGradientStopCollection(
                                &stops,
                                D2D1_GAMMA_2_2,
                                D2D1_EXTEND_MODE_CLAMP,
                            ) {
                                self.gradients.insert(*colors, series);
                            }
                        }
                        if let Some(series) = self.gradients.get(colors) {
                            let rect2 = rounded(*rect, *radius);
                            if *direction == crate::Gradient::Radial {
                                let prop = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                                    center: v(rect.x + rect.w * 0.34, rect.y + rect.h * 0.17),
                                    gradientOriginOffset: v(0., 0.),
                                    radiusX: rect.w * 0.92,
                                    radiusY: rect.h * 0.92,
                                };
                                if let Ok(b) = rt.CreateRadialGradientBrush(&prop, None, series) {
                                    rt.FillRoundedRectangle(&rect2, &b);
                                }
                            } else {
                                let prop = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                                    startPoint: v(rect.x, rect.y),
                                    endPoint: if *direction == crate::Gradient::Vertical {
                                        v(rect.x, rect.bottom())
                                    } else {
                                        v(rect.right(), rect.y + rect.h * 0.7)
                                    },
                                };
                                if let Ok(b) = rt.CreateLinearGradientBrush(&prop, None, series) {
                                    rt.FillRoundedRectangle(&rect2, &b);
                                }
                            }
                        }
                    }
                    Draw::Text(rect, text, size, c, weight, align, wrap, numeric) => {
                        if text.is_empty() {
                            continue;
                        }
                        let args = typeface::Params {
                            size: *size,
                            weight: *weight,
                            align: *align,
                            wrap: *wrap,
                            numeric: *numeric,
                            width: rect.w,
                            height: rect.h,
                        };
                        if let Ok(item) = typeface::text(&style.lang, text, args) {
                            brush.SetColor(&color(*c));
                            rt.DrawTextLayout(
                                v(rect.x, rect.y),
                                &item.layout,
                                brush,
                                D2D1_DRAW_TEXT_OPTIONS_CLIP
                                    | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                            );
                        }
                    }
                    Draw::Icon(rect, name, c) => {
                        if let Some(geo) = self.icons.get(name) {
                            let s = rect.w.min(rect.h) / 24.;
                            let m = Matrix3x2 {
                                M11: s,
                                M22: s,
                                M31: rect.cx() - 12. * s,
                                M32: rect.cy() - 12. * s,
                                ..Default::default()
                            };
                            rt.SetTransform(&(m * matrix));
                            brush.SetColor(&color(*c));
                            rt.FillGeometry(geo, brush, None);
                            rt.SetTransform(&matrix);
                        }
                    }
                    Draw::Logo(rect) => {
                        if self.logo.is_none() {
                            self.logo = picture::logo(rt).ok();
                        }
                        if let Some(bmp) = &self.logo {
                            draw_bitmap(rt, bmp, *rect, 1.);
                        }
                    }
                    Draw::Raster(rect, image) => {
                        if self.pictures.len() > 128 {
                            self.pictures.clear();
                        }
                        let cached = self
                            .pictures
                            .iter()
                            .find(|(src, _)| std::sync::Arc::ptr_eq(&src.pixels, &image.pixels));
                        if let Some((_, bmp)) = cached {
                            draw_bitmap(rt, bmp, *rect, 1.);
                        } else if let Ok(bmp) = bitmap(rt, image) {
                            draw_bitmap(rt, &bmp, *rect, 1.);
                            self.pictures.push((image.clone(), bmp));
                        }
                    }
                    Draw::Wallpaper(settings) => {
                        wall = true;
                        self.wallpaper.draw(rt, settings);
                    }
                    Draw::Clip(rect) => {
                        rt.PushAxisAlignedClip(&bounds(*rect), D2D1_ANTIALIAS_MODE_ALIASED);
                        clipping += 1;
                    }
                    Draw::Unclip => {
                        if clipping > 0 {
                            rt.PopAxisAlignedClip();
                            clipping -= 1;
                        }
                    }
                    Draw::Transform(m) => {
                        transforms.push(matrix);
                        matrix = *m * matrix;
                        rt.SetTransform(&matrix);
                    }
                    Draw::ResetTransform => {
                        if let Some(m) = transforms.pop() {
                            matrix = m;
                            rt.SetTransform(&matrix);
                        }
                    }
                }
            }
            for _ in 0..clipping {
                rt.PopAxisAlignedClip();
            }
            if !stars {
                self.sky = Default::default();
            }
            if !wall {
                self.wallpaper.clear();
            }
            rt.EndDraw(None, None)
        }
    }
}

fn draw_bitmap(rt: &ID2D1RenderTarget, bmp: &ID2D1Bitmap, rect: Rect, alpha: f32) {
    unsafe {
        rt.DrawBitmap(
            bmp,
            Some(&bounds(rect)),
            alpha,
            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            None,
        );
    }
}

fn bitmap(rt: &ID2D1RenderTarget, raster: &Raster) -> Result<ID2D1Bitmap> {
    let Raster { w, h, pixels } = raster;
    if *w == 0
        || *h == 0
        || *w > 16384
        || *h > 16384
        || pixels.len() != (*w as usize) * (*h as usize) * 4
    {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    let p = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.,
        dpiY: 96.,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: *w,
                height: *h,
            },
            Some(pixels.as_ptr().cast()),
            *w * 4,
            &p,
        )
    }
}

#[cfg(feature = "test-tools")]
pub(crate) mod preview;
