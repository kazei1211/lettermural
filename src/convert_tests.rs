//! Tests with pictures and videos made on the spot.

use super::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::GUID;

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        prepare().unwrap();
        Self(std::env::temp_dir().join(format!("lp-{}-{name}", std::process::id())))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

const W: usize = 320;
const H: usize = 240;

/// 3 seconds, 30 frames each. Gray with a different brightness in each;
/// upper left quarter red, lower left quarter blue.
fn video(path: &Path) {
    unsafe {
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, None).unwrap();
        let kind = |format: GUID| {
            let kind = MFCreateMediaType().unwrap();
            let pair = |a: usize, b: usize| (a as u64) << 32 | b as u64;
            kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
            kind.SetGUID(&MF_MT_SUBTYPE, &format).unwrap();
            kind.SetUINT64(&MF_MT_FRAME_SIZE, pair(W, H)).unwrap();
            kind.SetUINT64(&MF_MT_FRAME_RATE, pair(30, 1)).unwrap();
            kind.SetUINT32(&MF_MT_INTERLACE_MODE, 2).unwrap();
            kind.SetUINT32(&MF_MT_AVG_BITRATE, 4_000_000).unwrap();
            kind
        };
        let stream = writer.AddStream(&kind(MFVideoFormat_H264)).unwrap();
        writer
            .SetInputMediaType(stream, &kind(MFVideoFormat_NV12), None)
            .unwrap();
        writer.BeginWriting().unwrap();
        for f in 0..90 {
            let mut bytes = vec![gray(f); W * H * 3 / 2];
            for (i, uv) in bytes[W * H..].chunks_mut(2).enumerate() {
                let (left, upper) = (i % (W / 2) < W / 4, i / (W / 2) < H / 4);
                uv.copy_from_slice(&match (left, upper) {
                    (true, true) => [110, 200],
                    (true, false) => [200, 110],
                    _ => [128, 128],
                });
            }
            let buffer = MFCreateMemoryBuffer(bytes.len() as u32).unwrap();
            let mut to = std::ptr::null_mut();
            buffer.Lock(&mut to, None, None).unwrap();
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
            buffer.Unlock().unwrap();
            buffer.SetCurrentLength(bytes.len() as u32).unwrap();
            let sample = MFCreateSample().unwrap();
            sample.AddBuffer(&buffer).unwrap();
            sample.SetSampleTime(i64::from(f) * SECOND / 30).unwrap();
            sample.SetSampleDuration(SECOND / 30).unwrap();
            writer.WriteSample(stream, &sample).unwrap();
        }
        writer.Finalize().unwrap();
    }
}

fn gray(frame: u8) -> u8 {
    // Large jumps, and no value twice: the encoder smooths over small ones.
    40 + (u16::from(frame) * 37 % 160) as u8
}

fn want(cols: usize, rows: usize) -> Want {
    Want {
        cols,
        rows,
        shape: cols as f64 / rows as f64 / 2.0,
        focus: (0.5, 0.5),
        zoom: 1.0,
    }
}

fn is_red(c: [f32; 3]) -> bool {
    c[0] > c[1] + 0.2 && c[0] > c[2] + 0.2
}

fn is_blue(c: [f32; 3]) -> bool {
    c[2] > c[1] + 0.2 && c[2] > c[0] + 0.2
}

#[test]
fn video_shows_the_right_moment_and_colors() {
    let file = Temp::new("video.mp4");
    video(&file.0);
    // 4:3 as 16 x 6 cells of 1:2.
    let want = want(16, 6);
    for card in [true, false] {
        let mut v = Video::open(&file.0, card).unwrap();
        assert!((v.length - 3 * SECOND).abs() < SECOND / 10, "{}", v.length);
        for start in [0, SECOND * 4 / 3] {
            v.seek(start).unwrap();
            for i in 0..20 {
                // A little after the start of each frame, to be clear of rounding.
                let time = start + i * SECOND / 15 + SECOND / 100;
                assert_eq!(v.step(time).unwrap(), Step::New);
                let frame = (time * 30 / SECOND) as u8;
                let light = v.samples(&want).unwrap().light[15];
                let expected = f32::from(gray(frame) - 16) / 219.0;
                assert!(
                    (light - expected).abs() < 0.01,
                    "card {card} frame {frame}: {light} {expected}"
                );
            }
        }
        let s = v.samples(&want).unwrap();
        assert!(
            is_red(s.color[0]) && is_blue(s.color[5 * 16]),
            "card {card} {:?}",
            s.color[0]
        );
        let plain = s.color[15];
        assert!((plain[0] - plain[2]).abs() < 0.02, "{plain:?}");
        // The same frame until the next one is due, then the end.
        let time = 2 * SECOND + SECOND * 2 / 3 + SECOND / 100;
        v.step(time).unwrap();
        assert_eq!(v.step(time + 100).unwrap(), Step::Same);
        assert_eq!(v.step(4 * SECOND).unwrap(), Step::End);
    }
}

/// Phones store upright videos lying down, with a turning matrix. It is set by
/// hand here as the MP4 standard describes it, to not trust one library twice.
#[test]
fn turned_video_is_brought_upright() {
    let file = Temp::new("turned.mp4");
    video(&file.0);
    let mut bytes = std::fs::read(&file.0).unwrap();
    let at = bytes.windows(4).position(|w| w == b"tkhd").unwrap();
    assert_eq!(bytes[at + 4], 0);
    let matrix = [0u32, 0x1_0000, 0, 0xFFFF_0000, 0, 0, 0, 0, 0x4000_0000];
    for (i, v) in matrix.iter().enumerate() {
        bytes[at + 44 + i * 4..][..4].copy_from_slice(&v.to_be_bytes());
    }
    std::fs::write(&file.0, bytes).unwrap();
    let mut v = Video::open(&file.0, true).unwrap();
    v.step(0).unwrap();
    // Now 3:4. Turned with the clock, the upper left red comes to the upper
    // right and the lower left blue to the upper left.
    let s = v.samples(&want(12, 8)).unwrap();
    assert!(
        is_blue(s.color[0]) && is_red(s.color[11]),
        "{:?} {:?}",
        s.color[0],
        s.color[11]
    );
    assert!(!is_red(s.color[7 * 12]) && !is_blue(s.color[7 * 12 + 11]));
}

/// Left half red, right half white; as PNG the lower half is see-through.
fn picture(path: &Path, format: &GUID) {
    let (w, h) = (300u32, 200u32);
    let png = *format == GUID_ContainerFormatPng;
    let size = if png { 4 } else { 3 };
    let mut pixels = Vec::new();
    for y in 0..h {
        for x in 0..w {
            pixels.extend(if x < w / 2 { [20, 20, 220] } else { [255; 3] });
            if png {
                pixels.push(if y < h / 2 { 255 } else { 0 });
            }
        }
    }
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let stream = factory.CreateStream().unwrap();
        stream
            .InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)
            .unwrap();
        let encoder = factory.CreateEncoder(format, std::ptr::null()).unwrap();
        encoder
            .Initialize(&stream, WICBitmapEncoderNoCache)
            .unwrap();
        let (mut frame, mut options) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut options).unwrap();
        let frame = frame.unwrap();
        frame.Initialize(None).unwrap();
        frame.SetSize(w, h).unwrap();
        let mut kind = if png {
            GUID_WICPixelFormat32bppBGRA
        } else {
            GUID_WICPixelFormat24bppBGR
        };
        frame.SetPixelFormat(&mut kind).unwrap();
        frame.WritePixels(h, w * size, &pixels).unwrap();
        frame.Commit().unwrap();
        encoder.Commit().unwrap();
    }
}

/// 1 x 1, as WebP.
const WEBP: &[u8] = b"\x52\x49\x46\x46\x1A\x00\x00\x00\x57\x45\x42\x50\x56\x50\x38\x4C\x0D\x00\x00\x00\x2F\x00\x00\x00\x10\x07\x10\x11\x11\x88\x88\xFE\x07\x00";

#[test]
fn bmp_gif_and_webp_are_read() {
    let file = Temp::new("more");
    picture(&file.0, &GUID_ContainerFormatBmp);
    assert_eq!(media::kind(&file.0).unwrap(), Kind::Bmp);
    let s = media::picture(&file.0, Kind::Bmp, &|_| want(12, 4)).unwrap();
    assert!(is_red(s.color[0]) && s.light[23] > 0.98);

    // Two pictures of 2 x 1: red and see-through, then all white.
    let mut gif = b"GIF89a\x02\0\x01\0\x91\0\0\xFF\0\0\0\xFF\0\xFF\xFF\xFF\0\0\0".to_vec();
    for cells in [b"\x44\x0A", b"\x94\x0A"] {
        gif.extend(b"\x21\xF9\x04\x01\x0A\0\x01\0\x2C\0\0\0\0\x02\0\x01\0\0\x02\x02");
        gif.extend(cells);
        gif.push(0);
    }
    gif.push(0x3B);
    std::fs::write(&file.0, gif).unwrap();
    assert_eq!(media::kind(&file.0).unwrap(), Kind::Gif);
    let want = Want {
        shape: 2.0,
        ..want(2, 1)
    };
    let s = media::picture(&file.0, Kind::Gif, &|_| want).unwrap();
    assert!(is_red(s.color[0]), "the first picture counts");
    assert!(s.color[1].iter().all(|v| *v < 0.01), "see-through is black");

    // Windows may lack the reader, then the user has to learn what to do.
    std::fs::write(&file.0, WEBP).unwrap();
    assert_eq!(media::kind(&file.0).unwrap(), Kind::Webp);
    if let Err(e) = media::picture(&file.0, Kind::Webp, &|_| want) {
        assert_eq!(e.to_string(), media::NO_WEBP);
    }
}

#[test]
fn pictures_keep_colors_transparency_and_direction() {
    let file = Temp::new("picture");
    let want = want(12, 4);
    picture(&file.0, &GUID_ContainerFormatPng);
    assert_eq!(media::kind(&file.0).unwrap(), Kind::Png);
    let s = media::picture(&file.0, Kind::Png, &|_| want).unwrap();
    assert!(is_red(s.color[0]) && s.color[11].iter().all(|v| *v > 0.99));
    assert!(
        s.color[36..].iter().flatten().all(|v| *v < 0.01),
        "see-through must be black"
    );

    picture(&file.0, &GUID_ContainerFormatJpeg);
    assert_eq!(media::kind(&file.0).unwrap(), Kind::Jpeg);
    let s = media::picture(&file.0, Kind::Jpeg, &|_| want).unwrap();
    assert!(is_red(s.color[0]) && s.light[23] > 0.98);

    // The note of a camera: turn by 90 degrees with the clock.
    let mut bytes = std::fs::read(&file.0).unwrap();
    let note = b"\xFF\xE1\x00\x22Exif\0\0MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    bytes.splice(2..2, *note);
    std::fs::write(&file.0, bytes).unwrap();
    let s = media::picture(&file.0, Kind::Jpeg, &|_| self::want(8, 6)).unwrap();
    assert!(
        is_red(s.color[0]) && is_red(s.color[7]),
        "red must be on top now"
    );
    assert!(!is_red(s.color[40]) && !is_red(s.color[47]));
}

fn order_for(from: &Path, to: &Path, more: &str) -> Order {
    let start = [from, to].map(|p| p.to_str().unwrap().to_owned());
    let more = format!("--screen 320 240 {more}");
    order(
        start
            .into_iter()
            .chain(more.split_whitespace().map(str::to_owned)),
    )
    .unwrap()
}

#[test]
fn whole_way_from_file_to_file() {
    let (from, to) = (Temp::new("whole.mp4"), Temp::new("whole.lpw"));
    video(&from.0);
    for (more, frames) in [
        ("", 45),
        ("--start 1 --original --set blocks --size s", 30),
        (
            "--start 1 --seconds 0.5 --fps 10 --set dots --accent c02020,0.3,00ff00",
            5,
        ),
    ] {
        assert_eq!(
            safely(&order_for(&from.0, &to.0, more)).unwrap(),
            frames,
            "{more}"
        );
        let mut reader = Reader::open(&to.0).unwrap();
        assert_eq!(reader.info.frames, frames);
        (0..frames + 2).for_each(|_| assert!(!reader.next().unwrap().is_empty()));
    }
    // A fault leaves the old wallpaper and nothing else behind.
    let old = std::fs::read(&to.0).unwrap();
    assert!(safely(&order_for(&from.0, &to.0, "--start 5")).is_err());
    assert!(safely(&order_for(&to.0, &to.0, "")).is_err());
    let huge = "--size s --screen 16384 16384 --seconds 0.1";
    assert!(safely(&order_for(&from.0, &to.0, huge)).is_err());
    assert_eq!(std::fs::read(&to.0).unwrap(), old);
    assert!(!PathBuf::from(format!("{}.part", to.0.display())).exists());
}

/// As fast as the video itself: each picture is asked for at the moment it begins.
#[test]
fn full_speed_shows_every_picture_once() {
    let (from, to) = (Temp::new("fast.mp4"), Temp::new("fast.lpw"));
    video(&from.0);
    for start in ["0", "1"] {
        let more = format!("--fps 30 --original --set blocks --start {start}");
        let frames = safely(&order_for(&from.0, &to.0, &more)).unwrap();
        assert_eq!(frames, if start == "0" { 90 } else { 60 });
        let mut reader = Reader::open(&to.0).unwrap();
        let mut last = Vec::new();
        for i in 0..frames {
            let cells = reader.next().unwrap().to_vec();
            assert!(cells != last, "start {start}: picture {i} came twice");
            last = cells;
        }
    }
}

/// Width, height and the pixels as blue, green, red, 255.
fn pixels(path: &Path) -> (usize, usize, Vec<u8>) {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
        let stream = factory.CreateStream().unwrap();
        let read = windows::Win32::Foundation::GENERIC_READ.0;
        stream
            .InitializeFromFilename(&HSTRING::from(path), read)
            .unwrap();
        let decoder = factory
            .CreateDecoder(&GUID_ContainerFormatPng, std::ptr::null())
            .unwrap();
        decoder
            .Initialize(&stream, WICDecodeMetadataCacheOnDemand)
            .unwrap();
        let frame = decoder.GetFrame(0).unwrap();
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).unwrap();
        let all = WICConvertBitmapSource(&GUID_WICPixelFormat32bppBGRA, &frame).unwrap();
        let mut bytes = vec![0; (w * h * 4) as usize];
        all.CopyPixels(std::ptr::null(), w * 4, &mut bytes).unwrap();
        (w as usize, h as usize, bytes)
    }
}

#[test]
fn png_is_the_wallpaper_as_large_as_the_screen() {
    let (from, film) = (Temp::new("save.jpg"), Temp::new("save.mp4"));
    let (to, wall) = (Temp::new("save.png"), Temp::new("save.lpw"));
    picture(&from.0, &GUID_ContainerFormatJpeg);
    // Neither side is a whole number of characters.
    let more = "--original --screen 301 250";
    safely(&order_for(&from.0, &wall.0, more)).unwrap();
    safely(&order_for(&from.0, &to.0, more)).unwrap();
    let (w, h, got) = pixels(&to.0);
    assert_eq!((w, h), (301, 250));
    let mut reader = Reader::open(&wall.0).unwrap();
    let (info, palette) = (reader.info, reader.palette);
    let ink = info.set.ink(info.cell).unwrap();
    let drawing = Drawing {
        cell: info.cell,
        cols: info.cols,
        set: info.set,
        ink: &ink,
        cells: reader.next().unwrap(),
        palette: &palette,
    };
    let mut line = Vec::new();
    for (y, row) in got.chunks(w * 4).enumerate() {
        drawing.line(y, &mut line);
        assert!(row == &line[..w * 4], "line {y}");
    }

    // Of a video the chosen moment; beyond the end the last one.
    video(&film.0);
    let shot = |at: &str| {
        safely(&order_for(&film.0, &to.0, &format!("--set blocks {at}"))).unwrap();
        pixels(&to.0).2
    };
    let first = shot("");
    assert!(first == shot("--at 0") && first != shot("--at 1.5"));
    assert!(shot("--at 99") == shot("--at 2.95"));

    // A fault leaves the old picture, and the original is never written over.
    let old = std::fs::read(&to.0).unwrap();
    assert!(safely(&order_for(&wall.0, &to.0, "")).is_err());
    assert!(safely(&order_for(&to.0, &to.0, "")).is_err());
    assert!(std::fs::read(&to.0).unwrap() == old);
    assert!(!PathBuf::from(format!("{}.part", to.0.display())).exists());
}

#[test]
fn damaged_files_end_with_a_message() {
    let (from, to) = (Temp::new("bad.mp4"), Temp::new("bad.lpw"));
    video(&from.0);
    let good = std::fs::read(&from.0).unwrap();
    let place = |name: &[u8]| good.windows(4).position(|w| w == name).unwrap();
    let with = |at: usize, new: &[u8]| {
        let mut bytes = good.clone();
        let end = (at + new.len()).min(bytes.len());
        bytes[at..end].copy_from_slice(&new[..end - at]);
        bytes
    };
    let must_fail = [
        good[..good.len() / 2].to_vec(),
        good[..12].to_vec(),
        with(place(b"moov") + 4, &[0; 400]),
        with(place(b"avc1"), b"hvc1"),
        with(place(b"avc1"), b"zzzz"),
        b"#EXTM3U\nhttp://localhost/a.mp4\n".to_vec(),
        b"GIF89a      ".to_vec(),
        b"BM          ".to_vec(),
        b"RIFF\x04\0\0\0WEBP".to_vec(),
        WEBP[..30].to_vec(),
        Vec::new(),
    ];
    for (i, bytes) in must_fail.iter().enumerate() {
        std::fs::write(&from.0, bytes).unwrap();
        assert!(
            safely(&order_for(&from.0, &to.0, "")).is_err(),
            "file {i} was accepted"
        );
    }
    // Spoiled pictures or numbers: any result is fine as long as there is one.
    for at in [
        b"mdat", b"stsz", b"stts", b"stco", b"avcC", b"tkhd", b"mdhd",
    ]
    .map(|n| place(n) + 8)
    {
        std::fs::write(&from.0, with(at, &[0xFF; 24])).unwrap();
        let _ = safely(&order_for(&from.0, &to.0, "--seconds 1"));
    }
    for kind in [
        GUID_ContainerFormatPng,
        GUID_ContainerFormatJpeg,
        GUID_ContainerFormatBmp,
    ] {
        picture(&from.0, &kind);
        let good = std::fs::read(&from.0).unwrap();
        for length in [12, 60, good.len() / 2] {
            std::fs::write(&from.0, &good[..length]).unwrap();
            let _ = safely(&order_for(&from.0, &to.0, ""));
        }
    }
}

#[test]
fn orders_are_checked() {
    let parse = |text: &str| order(text.split_whitespace().map(str::to_owned));
    let good = parse(
        "a b --screen 1920 1080 --accent ff0000,0.2,00ff00 --accent 0000ff,1,112233,0,0,.5,1",
    );
    let Colors::Selective(zones) = good.unwrap().look.colors else {
        panic!()
    };
    assert_eq!(
        (zones.len(), zones[1].accent, zones[1].area),
        (2, [0x11, 0x22, 0x33], [0., 0., 0.5, 1.])
    );
    for bad in [
        "a",
        "a b",
        "a b --screen 0 0",
        "a b --screen 100000 1080",
        "a b --screen 1920 1080 --fps 0",
        "a b --screen 1920 1080 --seconds 3601",
        "a b --screen 1920 1080 --contrast NaN",
        "a b --screen 1920 1080 --text red",
        "a b --screen 1920 1080 --text +12345",
        "a b --screen 1920 1080 --accent ff0000,2,00ff00",
        "a b --screen 1920 1080 --what",
    ] {
        assert!(parse(bad).is_none(), "{bad}");
    }
    let nine = "a b --screen 1920 1080".to_owned() + &" --accent ff0000,0,00ff00".repeat(9);
    assert!(parse(&nine).is_none());
}

/// Alone in its process, because the limits stay:
/// `cargo test --release limits_hold -- --ignored`
#[test]
#[ignore = "limits the whole test program"]
fn limits_hold() {
    limit().unwrap();
    let huge: std::result::Result<(), _> = Vec::<u8>::new().try_reserve_exact(1100 << 20);
    assert!(huge.is_err(), "1.1 GB were given out");
    assert!(
        std::process::Command::new("cmd")
            .args(["/c", "exit"])
            .status()
            .is_err()
    );

    let used = || unsafe {
        let mut t = [Default::default(); 4];
        let [created, ended, kernel, user] = &mut t;
        GetProcessTimes(GetCurrentProcess(), created, ended, kernel, user).unwrap();
        t[2..]
            .iter()
            .map(|t| (u64::from(t.dwHighDateTime) << 32) + u64::from(t.dwLowDateTime))
            .sum::<u64>()
    };
    let cores = std::thread::available_parallelism().unwrap().get();
    let (start, before) = (std::time::Instant::now(), used());
    std::thread::scope(|s| {
        for _ in 0..cores {
            s.spawn(|| {
                while start.elapsed().as_secs() < 5 {
                    std::hint::spin_loop();
                }
            });
        }
    });
    let share = (used() - before) as f64 / 1e7 / start.elapsed().as_secs_f64() / cores as f64;
    eprintln!("share {share}");
    assert!(share < 0.10, "{share}");
}
