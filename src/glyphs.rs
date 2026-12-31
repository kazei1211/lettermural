//! The character sets and how much ink each character has where.

use std::ffi::c_void;
use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::*;
use windows::core::{Result, w};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Set {
    /// Characters 32 to 126.
    Ascii = 0,
    /// 2 x 4 squares per cell; the number is the pattern, bit 0 top left, bit 1
    /// right of it. Drawn here, because few fonts have them.
    Blocks = 1,
    /// The same with round dots.
    Dots = 2,
}

impl Set {
    pub fn from_number(number: u8) -> Option<Self> {
        [Self::Ascii, Self::Blocks, Self::Dots]
            .into_iter()
            .find(|s| *s as u8 == number)
    }

    pub fn count(self) -> usize {
        if self == Self::Ascii { 95 } else { 256 }
    }

    /// All characters side by side, one byte per pixel.
    pub fn ink(self, cell: (usize, usize)) -> Result<Vec<u8>> {
        if self == Self::Ascii {
            letters(cell)
        } else {
            Ok(patterns(cell, self == Self::Dots))
        }
    }
}

fn patterns((cw, ch): (usize, usize), round: bool) -> Vec<u8> {
    let (w, h) = (cw as f32 / 2.0, ch as f32 / 4.0);
    let radius = w.min(h) * 0.42;
    let mut out = vec![0; cw * 256 * ch];
    for y in 0..ch {
        for x in 0..cw {
            let bit = y * 4 / ch * 2 + x * 2 / cw;
            let ink = if round {
                let dx = x as f32 + 0.5 - ((x * 2 / cw) as f32 + 0.5) * w;
                let dy = y as f32 + 0.5 - ((y * 4 / ch) as f32 + 0.5) * h;
                ((radius + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0) * 255.0) as u8
            } else {
                255
            };
            for pattern in (0..256).filter(|p| p >> bit & 1 == 1) {
                out[y * cw * 256 + pattern * cw + x] = ink;
            }
        }
    }
    out
}

fn letters((cw, ch): (usize, usize)) -> Result<Vec<u8>> {
    let (width, height) = (cw * 95, ch);
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let font = CreateFontW(
            ch as i32,
            cw as i32,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            FIXED_PITCH.0 as u32,
            w!("Consolas"),
        );
        let (old_bitmap, old_font) = (
            SelectObject(dc, bitmap.into()),
            SelectObject(dc, font.into()),
        );
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        for i in 0..95u16 {
            let _ = TextOutW(dc, i32::from(i) * cw as i32, 0, &[i + 32]);
        }
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), width * height);
        let ink = pixels.iter().map(|p| p[1]).collect();
        SelectObject(dc, old_bitmap);
        SelectObject(dc, old_font);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
        Ok(ink)
    }
}
