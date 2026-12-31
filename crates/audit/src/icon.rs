//! Extract only the first icon resource of a prevalidated local image.
//! Decoding stored history uses a bounded PNG decoder with no shell extensions.
use crate::model::MAX_ICON_BYTES;
use png::{BitDepth, ColorType, Decoder, Encoder, Limits, Transformations};
use std::{io::Cursor, ptr::null_mut};
use tt_ui::Raster;
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

const SIZE: usize = 32;
const BYTES: usize = SIZE * SIZE * 4;

struct Icon(HICON);
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *mut u8,
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}
impl Canvas {
    fn new() -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIZE as i32,
                biHeight: -(SIZE as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut result = Self {
                dc: CreateCompatibleDC(null_mut()),
                bitmap: null_mut(),
                previous: null_mut(),
                bits: null_mut(),
            };
            if result.dc.is_null() {
                return None;
            }
            let mut bits = null_mut();
            result.bitmap =
                CreateDIBSection(result.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if result.bitmap.is_null() || bits.is_null() {
                return None;
            }
            result.bits = bits.cast();
            result.previous = SelectObject(result.dc, result.bitmap);
            if result.previous.is_null() {
                return None;
            }
            Some(result)
        }
    }

    fn draw(&mut self, icon: &Icon, background: u8) -> Option<[u8; BYTES]> {
        // A 32-bit top-down DIB has exactly SIZE*4 bytes per scanline. Flush
        // the GDI batch before touching that backing memory again.
        let mut pixels = [0; BYTES];
        unsafe {
            self.bits.write_bytes(background, BYTES);
            if DrawIconEx(
                self.dc,
                0,
                0,
                icon.0,
                SIZE as i32,
                SIZE as i32,
                0,
                null_mut(),
                DI_NORMAL,
            ) == 0
                || GdiFlush() == 0
            {
                return None;
            }
            self.bits.copy_to_nonoverlapping(pixels.as_mut_ptr(), BYTES);
        }
        Some(pixels)
    }
}

pub(crate) fn extract(file: &str) -> Option<Vec<u8>> {
    let path: Vec<_> = file.encode_utf16().chain([0]).collect();
    let mut handle = null_mut();
    let found = unsafe {
        PrivateExtractIconsW(
            path.as_ptr(),
            0,
            SIZE as i32,
            SIZE as i32,
            &mut handle,
            null_mut(),
            1,
            0,
        )
    };
    if handle.is_null() {
        return None;
    }
    let icon = Icon(handle);
    if found != 1 {
        return None;
    }
    let mut dc = Canvas::new()?;
    let dark = dc.draw(&icon, 0)?;
    let light = dc.draw(&icon, 255)?;
    encode(&dark, &light)
}

fn encode(dark: &[u8; BYTES], light: &[u8; BYTES]) -> Option<Vec<u8>> {
    // Difference on white and black recovers opacity from either classic
    // one-bit masks or modern premultiplied alpha resources.
    let mut rgba = Vec::with_capacity(BYTES);
    for (black, white) in dark.as_chunks::<4>().0.iter().zip(light.as_chunks::<4>().0) {
        let a = 255 - white[1].saturating_sub(black[1]);
        let component = |c: u8| {
            if a == 0 {
                0
            } else {
                ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
            }
        };
        rgba.extend([
            component(black[2]),
            component(black[1]),
            component(black[0]),
            a,
        ]);
    }
    let mut png = Vec::new();
    let mut encoder = Encoder::new(&mut png, SIZE as u32, SIZE as u32);
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(&rgba).ok()?;
    writer.finish().ok()?;
    (png.len() <= MAX_ICON_BYTES).then_some(png)
}

pub(crate) fn decode(bytes: &[u8]) -> Option<Raster> {
    if bytes.len() > MAX_ICON_BYTES {
        return None;
    }
    let mut decoder = Decoder::new(Cursor::new(bytes));
    decoder.set_limits(Limits { bytes: 512 * 1024 });
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_ignore_text_chunk(true);
    decoder.set_transformations(Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width > 128 || info.height > 128 || info.animation_control.is_some() {
        return None;
    }
    let mut source = vec![0; reader.output_buffer_size()?];
    let output = reader.next_frame(&mut source).ok()?;
    let mut pixels = Vec::with_capacity((output.width * output.height * 4) as usize);
    for pixel in source[..output.buffer_size()].chunks_exact(output.color_type.samples()) {
        let (r, g, b, a) = match *pixel {
            [v] => (v, v, v, 255),
            [v, a] => (v, v, v, a),
            [r, g, b] => (r, g, b, 255),
            [r, g, b, a] => (r, g, b, a),
            _ => return None,
        };
        let part = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
        pixels.extend([part(b), part(g), part(r), a]);
    }
    Some(Raster {
        w: output.width,
        h: output.height,
        pixels: pixels.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_opaque_and_partial_pixels_roundtrip_in_premultiplied_bgra() {
        let mut dark = [0; BYTES];
        let mut light = [255; BYTES];
        dark[..8].copy_from_slice(&[255, 20, 12, 0, 64, 40, 2, 0]);
        light[..8].copy_from_slice(&[255, 20, 12, 255, 191, 167, 129, 255]);
        let png = encode(&dark, &light).unwrap();
        let raster = decode(&png).unwrap();
        assert_eq!(raster.w, SIZE as u32);
        assert_eq!(
            &raster.pixels[..12],
            &[255, 20, 12, 255, 64, 40, 2, 128, 0, 0, 0, 0]
        );
        assert!(decode(&png[..8]).is_none());
        assert!(decode(&[0; MAX_ICON_BYTES + 1]).is_none());
    }
}
