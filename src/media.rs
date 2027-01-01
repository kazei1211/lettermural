//! Reads pictures and MP4 with what Windows brings along, WebP with Microsoft's
//! extension from the Store. The kind is decided by the content, and only readers
//! of Microsoft are ever asked.

use crate::shrink::{Shrink, Turn, fill};
use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{GENERIC_READ, HMODULE};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{GUID, HSTRING, Interface, w};

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// One second in the time unit of Media Foundation.
pub const SECOND: i64 = 10_000_000;
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
pub const NO_WEBP: &str = "Windows cannot read WebP yet. Install the free \"WebP Image Extension\" by Microsoft from the Microsoft Store, then choose the file again.";
const MAX_PIXELS: u64 = 200_000_000;
/// The most H.264 allows up to level 5.2. Larger ones no card decodes, and the
/// processor needs more than the allowed memory for them.
const MAX_VIDEO_PIXELS: usize = 4096 * 2304;
/// Slows decoding down to stay under 10 % of the graphics card.
// shortcut: measured on one card (RTX 3070 Ti, 8.8 % at 138 million); measure
// the load itself once slower cards matter.
const PIXELS_PER_SECOND: f64 = 110e6;

/// What the wallpaper needs from a picture.
#[derive(Clone, Copy)]
pub struct Want {
    pub cols: usize,
    pub rows: usize,
    /// Width divided by height of the whole grid on the screen.
    pub shape: f64,
    pub focus: (f64, f64),
    pub zoom: f64,
}

/// A picture shrunk to the grid, all values from 0 to 1.
pub struct Samples {
    /// Brightness, 2 x 4 per cell.
    pub light: Vec<f32>,
    /// Red, green, blue, one per cell.
    pub color: Vec<[f32; 3]>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Jpeg,
    Png,
    Webp,
    Gif,
    Bmp,
    Mp4,
}

pub fn kind(path: &Path) -> Result<Kind> {
    let mut start = Vec::new();
    File::open(path)?.take(12).read_to_end(&mut start)?;
    match start.as_slice() {
        [0xFF, 0xD8, 0xFF, ..] => Ok(Kind::Jpeg),
        [0x89, b'P', b'N', b'G', 13, 10, 26, 10, ..] => Ok(Kind::Png),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P'] => Ok(Kind::Webp),
        [b'G', b'I', b'F', b'8', ..] => Ok(Kind::Gif),
        [b'B', b'M', ..] => Ok(Kind::Bmp),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => Ok(Kind::Mp4),
        _ => Err("This is not a JPG, PNG, WebP, GIF, BMP or MP4 file.".into()),
    }
}

/// Averages the 2 x 4 brightness values of each cell.
pub fn cell_light(light: &[f32], cols: usize, rows: usize) -> Vec<f32> {
    let mut out = vec![0.0; cols * rows];
    for (y, line) in light.chunks(cols * 2).enumerate() {
        for (x, v) in line.iter().enumerate() {
            out[y / 4 * cols + x / 2] += v / 8.0;
        }
    }
    out
}

/// Of moving pictures the first one.
pub fn picture(path: &Path, kind: Kind, want: &dyn Fn((f64, f64)) -> Want) -> Result<Samples> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let format = match kind {
            Kind::Png => GUID_ContainerFormatPng,
            Kind::Webp => GUID_ContainerFormatWebp,
            Kind::Gif => GUID_ContainerFormatGif,
            Kind::Bmp => GUID_ContainerFormatBmp,
            Kind::Jpeg | Kind::Mp4 => GUID_ContainerFormatJpeg,
        };
        // The vendor is only a wish, so what comes back is checked.
        let of_microsoft = |d: &IWICBitmapDecoder| {
            let vendor = d.GetDecoderInfo().and_then(|i| i.GetVendorGUID());
            vendor.is_ok_and(|v| [GUID_VendorMicrosoftBuiltIn, GUID_VendorMicrosoft].contains(&v))
        };
        let decoder = match factory.CreateDecoder(&format, &GUID_VendorMicrosoftBuiltIn) {
            Ok(d) if of_microsoft(&d) => d,
            _ if kind == Kind::Webp => return Err(NO_WEBP.into()),
            Ok(_) => return Err("Windows has no reader of its own for this file.".into()),
            Err(e) => return Err(e.into()),
        };
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path), GENERIC_READ.0)?;
        decoder.Initialize(&stream, WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
            return Err(format!("Pictures of {w} x {h} pixels are not supported.").into());
        }
        let turn = frame.GetMetadataQueryReader().ok().and_then(|meta| {
            let mut value = PROPVARIANT::default();
            // The second name finds it in WebP.
            meta.GetMetadataByName(w!("/app1/ifd/{ushort=274}"), &mut value)
                .or_else(|_| meta.GetMetadataByName(w!("System.Photo.Orientation"), &mut value))
                .ok()?;
            u16::try_from(&value).ok()
        });
        let turn = Turn::from_exif(turn.unwrap_or(1));
        let want = want(turn.size((f64::from(w), f64::from(h))));
        // Colors multiplied by opacity: see-through parts become black.
        let pixels = factory.CreateFormatConverter()?;
        pixels.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (width, height) = (w as usize, h as usize);
        let crop = fill(
            (f64::from(w), f64::from(h)),
            1.0,
            turn,
            want.shape,
            want.focus,
            want.zoom,
        );
        let upright = (want.cols * 2, want.rows * 4);
        let mut shrink = Shrink::<4>::new(crop, width, turn.size(upright));
        // In strips, so that a large picture never is in memory as a whole.
        let mut strip = vec![0u8; width * 4 * height.min(64)];
        for top in (0..height).step_by(64) {
            let lines = (height - top).min(64);
            let part = WICRect {
                X: 0,
                Y: top as i32,
                Width: w as i32,
                Height: lines as i32,
            };
            let strip = &mut strip[..width * 4 * lines];
            pixels.CopyPixels(&part, w * 4, strip)?;
            for (i, row) in strip.chunks(width * 4).enumerate() {
                shrink.row(top + i, row);
            }
        }
        let small = turn.upright(&shrink.finish(), upright);
        let light = small
            .iter()
            .map(|p| (0.0722 * p[0] + 0.7152 * p[1] + 0.2126 * p[2]) / 255.0);
        let mut color = vec![[0.0; 3]; want.cols * want.rows];
        for (i, p) in small.iter().enumerate() {
            let (x, y) = (i % upright.0, i / upright.0);
            let cell = &mut color[y / 4 * want.cols + x / 2];
            for c in 0..3 {
                cell[c] += p[2 - c] / 255.0 / 8.0;
            }
        }
        Ok(Samples {
            light: light.collect(),
            color,
        })
    }
}

/// How the decoder delivers its frames.
#[derive(Clone, Copy)]
struct Layout {
    /// Visible part: left, top, width, height.
    area: (usize, usize, usize, usize),
    /// Width of a pixel relative to its height.
    pixel: f64,
    turn: Turn,
    full_range: bool,
    /// Shares of red and blue in the brightness.
    red_blue: (f32, f32),
}

pub struct Video {
    reader: IMFSourceReader,
    layout: Layout,
    shown: Option<Frame>,
    next: Option<Frame>,
    ended: bool,
    pub length: i64,
    opened: Instant,
    decoded: f64,
    /// Pixels per second it may decode.
    pub pace: f64,
}

struct Frame {
    time: i64,
    end: i64,
    sample: IMFSample,
}

#[derive(PartialEq, Debug)]
pub enum Step {
    New,
    Same,
    End,
}

fn device_manager() -> windows::core::Result<IMFDXGIDeviceManager> {
    unsafe {
        let mut device = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT
                | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
        let _ = device
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true);
        let (mut token, mut manager) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or_else(windows::core::Error::empty)?;
        manager.ResetDevice(&device, token)?;
        Ok(manager)
    }
}

impl Video {
    /// With `card` the graphics card decodes, otherwise the processor.
    pub fn open(path: &Path, card: bool) -> Result<Self> {
        unsafe {
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 2)?;
            let attributes = attributes.ok_or("no attributes")?;
            if card {
                attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &device_manager()?)?;
                attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            }
            // A stream marked as MP4, not an address: nothing can lead to a
            // playlist or into the internet.
            let stream = MFCreateFile(
                MF_ACCESSMODE_READ,
                MF_OPENMODE_FAIL_IF_NOT_EXIST,
                MF_FILEFLAGS_NONE,
                &HSTRING::from(path),
            )?;
            stream
                .cast::<IMFAttributes>()?
                .SetString(&MF_BYTESTREAM_CONTENT_TYPE, w!("video/mp4"))?;
            let reader = MFCreateSourceReaderFromByteStream(&stream, &attributes)
                .map_err(|_| "The video cannot be read, it seems to be damaged or incomplete.")?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader
                .SetStreamSelection(VIDEO, true)
                .map_err(|_| "This MP4 file contains no video.")?;
            let stored = reader.GetNativeMediaType(VIDEO, 0)?;
            if stored.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_H264 {
                return Err(
                    "Only MP4 videos in H.264 are supported, this one uses another format.".into(),
                );
            }
            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader
                .SetCurrentMediaType(VIDEO, None, &wanted)
                .map_err(|_| "Windows cannot decode this kind of H.264 video.")?;
            let length = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .ok()
                .and_then(|v| u64::try_from(&v).ok())
                .and_then(|v| i64::try_from(v).ok())
                .ok_or("The video does not say how long it is.")?;
            let layout = Self::layout(&reader)?;
            Ok(Self {
                reader,
                layout,
                shown: None,
                next: None,
                ended: false,
                length,
                opened: Instant::now(),
                decoded: 0.0,
                pace: PIXELS_PER_SECOND,
            })
        }
    }

    fn layout(reader: &IMFSourceReader) -> Result<Layout> {
        unsafe {
            let kind = reader.GetCurrentMediaType(VIDEO)?;
            let stored = reader.GetNativeMediaType(VIDEO, 0)?;
            let pair = |id: &GUID| kind.GetUINT64(id).map(|v| ((v >> 32) as u32, v as u32));
            let size = pair(&MF_MT_FRAME_SIZE)?;
            let mut area = (0, 0, size.0 as usize, size.1 as usize);
            let mut a = MFVideoArea::default();
            let bytes =
                std::slice::from_raw_parts_mut((&raw mut a).cast(), size_of::<MFVideoArea>());
            if kind
                .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None)
                .is_ok()
            {
                let part = (
                    a.OffsetX.value.max(0) as usize,
                    a.OffsetY.value.max(0) as usize,
                    a.Area.cx.max(0) as usize,
                    a.Area.cy.max(0) as usize,
                );
                if part.2 > 0
                    && part.3 > 0
                    && part.0 + part.2 <= area.2
                    && part.1 + part.3 <= area.3
                {
                    area = part;
                }
            }
            if area.2 < 2 || area.3 < 2 || area.2 * area.3 > MAX_VIDEO_PIXELS {
                return Err(format!(
                    "Videos of {} x {} pixels are not supported, the limit is 4K.",
                    area.2, area.3
                )
                .into());
            }
            let pixel = match pair(&MF_MT_PIXEL_ASPECT_RATIO) {
                Ok((x, y)) if x > 0 && y > 0 => (f64::from(x) / f64::from(y)).clamp(0.1, 10.0),
                _ => 1.0,
            };
            // Counted against the clock: 90 has to be turned with the clock.
            let turn = match stored.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) {
                90 => 6,
                180 => 3,
                270 => 8,
                _ => 1,
            };
            let matrix = kind.GetUINT32(&MF_MT_YUV_MATRIX).unwrap_or(0) as i32;
            let old = matrix == MFVideoTransferMatrix_BT601.0
                || (matrix != MFVideoTransferMatrix_BT709.0 && area.3 < 720);
            let range = kind.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).unwrap_or(0) as i32;
            Ok(Layout {
                area,
                pixel,
                turn: Turn::from_exif(turn),
                full_range: range == MFNominalRange_0_255.0,
                red_blue: if old {
                    (0.299, 0.114)
                } else {
                    (0.2126, 0.0722)
                },
            })
        }
    }

    /// Continues at the last complete frame before `time`.
    /// Width and height as shown.
    pub fn size(&self) -> (f64, f64) {
        let Layout {
            area, pixel, turn, ..
        } = self.layout;
        turn.size((area.2 as f64 * pixel, area.3 as f64))
    }

    pub fn seek(&mut self, time: i64) -> Result<()> {
        (self.shown, self.next, self.ended) = (None, None, false);
        unsafe {
            Ok(self
                .reader
                .SetCurrentPosition(&GUID::zeroed(), &PROPVARIANT::from(time))?)
        }
    }

    /// When the picture `step` stopped at begins.
    pub fn time(&self) -> i64 {
        self.shown.as_ref().map_or(0, |s| s.time)
    }

    fn read(&mut self) -> Result<()> {
        while self.next.is_none() && !self.ended {
            let due = Duration::from_secs_f64(self.decoded / self.pace);
            std::thread::sleep(due.saturating_sub(self.opened.elapsed()));
            self.decoded += (self.layout.area.2 * self.layout.area.3) as f64;
            let (mut flags, mut time, mut sample) = (0, 0, None);
            unsafe {
                self.reader
                    .ReadSample(
                        VIDEO,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut time),
                        Some(&mut sample),
                    )
                    .map_err(|_| "The video is damaged.")?;
            }
            let has = |flag: MF_SOURCE_READER_FLAG| flags & flag.0 as u32 != 0;
            if has(MF_SOURCE_READERF_ERROR) {
                return Err("The video is damaged.".into());
            }
            if has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                self.layout = Self::layout(&self.reader)?;
            }
            self.ended = has(MF_SOURCE_READERF_ENDOFSTREAM);
            self.next = sample.map(|sample| {
                let length = unsafe { sample.GetSampleDuration() }.unwrap_or(0);
                Frame {
                    time,
                    end: time.saturating_add(length),
                    sample,
                }
            });
        }
        Ok(())
    }

    /// Moves on to the frame that is visible at `time`, which must not go back.
    pub fn step(&mut self, time: i64) -> Result<Step> {
        let mut step = Step::Same;
        loop {
            self.read()?;
            match &self.next {
                Some(next) if next.time <= time || self.shown.is_none() => {
                    self.shown = self.next.take();
                    step = Step::New;
                }
                Some(_) => return Ok(step),
                None => {
                    let over = self
                        .shown
                        .as_ref()
                        .is_none_or(|s| time >= s.end.max(s.time + 1));
                    return Ok(if over { Step::End } else { step });
                }
            }
        }
    }

    /// The frame `step` stopped at.
    pub fn samples(&self, want: &Want) -> Result<Samples> {
        let shown = self.shown.as_ref().ok_or("no frame")?;
        let Layout {
            area: (left, top, width, height),
            pixel,
            turn,
            full_range,
            red_blue,
        } = self.layout;
        let crop = fill(
            (width as f64, height as f64),
            pixel,
            turn,
            want.shape,
            want.focus,
            want.zoom,
        );
        let fine = (want.cols * 2, want.rows * 4);
        let coarse = (want.cols, want.rows);
        let mut luma = Shrink::<1>::new(crop, width, turn.size(fine));
        let half = crate::shrink::Crop {
            x: crop.x / 2.0,
            y: crop.y / 2.0,
            w: crop.w / 2.0,
            h: crop.h / 2.0,
        };
        let mut chroma = Shrink::<2>::new(half, width.div_ceil(2), turn.size(coarse));
        unsafe {
            let buffer: IMF2DBuffer2 = shown.sample.GetBufferByIndex(0)?.cast()?;
            let (mut first, mut pitch) = (std::ptr::null_mut(), 0);
            let (mut start, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock2DSize(
                MF2DBuffer_LockFlags_Read,
                &mut first,
                &mut pitch,
                &mut start,
                &mut length,
            )?;
            let result = (|| {
                let bytes = std::slice::from_raw_parts(start, length as usize);
                let pitch = usize::try_from(pitch).map_err(|_| "upside-down frame")?;
                // The color part follows after all rows, also the invisible ones.
                let rows = (bytes.len() / pitch.max(1)) * 2 / 3;
                let left = left / 2 * 2;
                if first != start || pitch < left + width.next_multiple_of(2) || rows < top + height
                {
                    return Err("Windows delivered the video in an unknown layout.");
                }
                for (y, row) in bytes.chunks(pitch).skip(top).take(height).enumerate() {
                    luma.row(y, &row[left..left + width]);
                }
                let color = bytes
                    .chunks(pitch)
                    .skip(rows + top / 2)
                    .take(height.div_ceil(2));
                for (y, row) in color.enumerate() {
                    let end = left + width.next_multiple_of(2);
                    if row.len() < end {
                        return Err("Windows delivered the video in an unknown layout.");
                    }
                    chroma.row(y, &row[left..end]);
                }
                Ok(())
            })();
            buffer.Unlock2D()?;
            result?;
        }
        let (black, range, swing) = if full_range {
            (0., 255., 255.)
        } else {
            (16., 219., 224.)
        };
        let light: Vec<f32> = turn
            .upright(&luma.finish(), fine)
            .iter()
            .map(|v| ((v[0] - black) / range).clamp(0.0, 1.0))
            .collect();
        let (kr, kb) = red_blue;
        let color = turn.upright(&chroma.finish(), coarse);
        let color = color
            .iter()
            .zip(cell_light(&light, want.cols, want.rows))
            .map(|(c, y)| {
                let (u, v) = ((c[0] - 128.0) / swing, (c[1] - 128.0) / swing);
                let (r, b) = (y + 2.0 * (1.0 - kr) * v, y + 2.0 * (1.0 - kb) * u);
                let g = (y - kr * r - kb * b) / (1.0 - kr - kb);
                [r, g, b].map(|c| c.clamp(0.0, 1.0))
            });
        let color = color.collect();
        Ok(Samples { light, color })
    }
}
