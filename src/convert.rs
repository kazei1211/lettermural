//! `lettermural convert`: one picture or video in, one wallpaper file out.
//! Runs as its own process with fixed limits, because files can be harmful.

use crate::glyphs::Set;
use crate::letters::{Colors, Look, Painter, Zone};
use crate::media::{self, Kind, Result, SECOND, Step, Video, Want};
use crate::pack::{self, Cell, Info, Palette, Reader, Writer};
use crate::preview::{self, Drawing};
use crate::settings::{
    BACKGROUND, CELLS, MAX_ZONES, MOST_SECTION, MOST_ZOOM, SECTION, TEXT, color,
};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_LITE, MFStartup};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, PCWSTR};

pub const USAGE: &str =
    "lettermural convert FROM TO --screen W H [--size s|m|l] [--set ascii|blocks|dots]
    [--mono | --original | --accent PICK,TOLERANCE,ACCENT[,LEFT,TOP,WIDTH,HEIGHT]]...
    [--contrast N] [--focus X Y] [--zoom N] [--text COLOR] [--background COLOR]
    [--start SECONDS] [--seconds N] [--fps N] [--at SECONDS] [--dim PERCENT]
  TO.png saves one picture as large as the screen, of a video the one at --at, darkened by --dim.
  Colors as RRGGBB, shares and tolerance from 0 to 1. Up to 8 --accent, the first one wins.";

/// Longest side of the pictures of a film: twice the columns of the smallest
/// letters on a large screen, more would not be seen in the preview.
const LIVE: usize = 960;
/// The same for the small pictures of the timeline.
const STRIP: usize = 128;
/// How far a film may be late and still catch up.
const BEHIND: Duration = Duration::from_millis(200);

#[derive(Clone)]
struct Order {
    from: PathBuf,
    to: PathBuf,
    screen: (usize, usize),
    cell: (usize, usize),
    look: Look,
    focus: (f64, f64),
    zoom: f64,
    start: f64,
    seconds: f64,
    fps: u8,
    /// For a PNG: the moment of the video, otherwise the start.
    at: Option<f64>,
    /// For a PNG: darker by this many percent, as a wallpaper is when it plays.
    dim: u32,
}

fn zone(text: &str) -> Option<Zone> {
    let parts: Vec<&str> = text.split(',').collect();
    let share = |s: &&str| s.parse().ok().filter(|v| (0.0..=1.0).contains(v));
    let area = match parts.len() {
        3 => vec![0.0, 0.0, 1.0, 1.0],
        7 => parts[3..].iter().map(share).collect::<Option<Vec<f32>>>()?,
        _ => return None,
    };
    Some(Zone {
        pick: color(parts[0])?,
        tolerance: share(&parts[1])?,
        accent: color(parts[2])?,
        area: area.try_into().ok()?,
    })
}

fn order(mut args: impl Iterator<Item = String>) -> Option<Order> {
    let mut o = Order {
        from: args.next()?.into(),
        to: args.next()?.into(),
        screen: (0, 0),
        cell: (8, 16),
        look: Look {
            set: Set::Ascii,
            colors: Colors::Mono,
            contrast: 1.0,
            text: TEXT,
            background: BACKGROUND,
        },
        focus: (0.5, 0.5),
        zoom: 1.0,
        start: 0.0,
        seconds: SECTION,
        fps: 15,
        at: None,
        dim: 0,
    };
    while let Some(arg) = args.next() {
        let mut number = |low: f64, high: f64| {
            args.next()?
                .parse()
                .ok()
                .filter(|v: &f64| (low..=high).contains(v))
        };
        match arg.as_str() {
            "--screen" => {
                o.screen = (
                    number(64.0, 16384.0)? as usize,
                    number(64.0, 16384.0)? as usize,
                );
            }
            "--contrast" => o.look.contrast = number(0.1, 5.0)? as f32,
            "--focus" => o.focus = (number(0.0, 1.0)?, number(0.0, 1.0)?),
            "--start" => o.start = number(0.0, 1e6)?,
            "--seconds" => o.seconds = number(0.1, MOST_SECTION)?,
            "--zoom" => o.zoom = number(1.0, MOST_ZOOM)?,
            "--fps" => o.fps = number(1.0, 60.0)? as u8,
            "--at" => o.at = Some(number(0.0, 1e6)?),
            "--dim" => o.dim = number(0.0, 90.0)? as u32,
            "--mono" => o.look.colors = Colors::Mono,
            "--original" => o.look.colors = Colors::Original,
            "--accent" => {
                let zone = zone(&args.next()?)?;
                match &mut o.look.colors {
                    Colors::Selective(zones) if zones.len() < MAX_ZONES => zones.push(zone),
                    Colors::Selective(_) => return None,
                    other => *other = Colors::Selective(vec![zone]),
                }
            }
            "--text" => o.look.text = color(&args.next()?)?,
            "--background" => o.look.background = color(&args.next()?)?,
            "--size" => {
                o.cell = match args.next()?.as_str() {
                    "s" => CELLS[0],
                    "m" => CELLS[1],
                    "l" => CELLS[2],
                    _ => return None,
                }
            }
            "--set" => {
                o.look.set = match args.next()?.as_str() {
                    "ascii" => Set::Ascii,
                    "blocks" => Set::Blocks,
                    "dots" => Set::Dots,
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    (o.screen.0 > 0).then_some(o)
}

/// Under 10 % processor, 1 GB memory, no other programs, and at an efficient
/// clock. Held by Windows, whatever the file makes the readers do.
fn limit() -> windows::core::Result<()> {
    unsafe {
        let job = CreateJobObjectW(None, PCWSTR::null())?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_PROCESS_MEMORY | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.ProcessMemoryLimit = 1 << 30;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        )?;
        // Windows lets through up to an eighth more than asked in the first seconds.
        let rate = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
            ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
            Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: 850 },
        };
        SetInformationJobObject(
            job,
            JobObjectCpuRateControlInformation,
            (&raw const rate).cast(),
            size_of_val(&rate) as u32,
        )?;
        // The handle stays open on purpose: the limits last as long as the process.
        AssignProcessToJobObject(job, GetCurrentProcess())?;
        let slow = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            (&raw const slow).cast(),
            size_of_val(&slow) as u32,
        )?;
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS)
    }
}

/// Must run once before pictures and videos are read.
pub fn prepare() -> windows::core::Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_LITE)
    }
}

fn is_png(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

/// The characters as pixels, without the part of the grid that sticks out of the screen.
fn save_png(o: &Order, cols: usize, palette: Palette, cells: &[Cell], to: &Path) -> Result<u32> {
    let (width, height) = o.screen;
    let ink = o.look.set.ink(o.cell)?;
    let palette = &preview::dimmed(palette, o.dim);
    let drawing = Drawing {
        cell: o.cell,
        cols,
        set: o.look.set,
        ink: &ink,
        cells,
        palette,
    };
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = factory.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(to), GENERIC_WRITE.0)?;
        let encoder =
            factory.CreateEncoder(&GUID_ContainerFormatPng, &GUID_VendorMicrosoftBuiltIn)?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or("no frame")?;
        frame.Initialize(None)?;
        frame.SetSize(width as u32, height as u32)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        let (mut line, mut row) = (Vec::new(), Vec::new());
        for y in 0..height {
            drawing.line(y, &mut line);
            row.clear();
            row.extend(line.chunks(4).take(width).flat_map(|p| &p[..3]));
            frame.WritePixels(1, row.len() as u32, &row)?;
        }
        frame.Commit()?;
        encoder.Commit()?;
    }
    Ok(1)
}

fn convert(o: &Order, kind: Kind, card: bool, to: &Path) -> Result<u32> {
    let (cols, rows) = (o.screen.0.div_ceil(o.cell.0), o.screen.1.div_ceil(o.cell.1));
    let shape = (cols * o.cell.0) as f64 / (rows * o.cell.1) as f64;
    let want = Want {
        cols,
        rows,
        shape,
        focus: o.focus,
        zoom: o.zoom,
    };
    let info = Info {
        cell: o.cell,
        cols,
        rows,
        set: o.look.set,
        fps: o.fps,
        frames: 0,
    };
    let painter = |survey: &[_]| Painter::new(o.look.clone(), (cols, rows), o.cell, survey);

    if kind != Kind::Mp4 {
        let samples = media::picture(&o.from, kind, &|_| want)?;
        let mut painter = painter(std::slice::from_ref(&samples))?;
        if is_png(&o.to) {
            return save_png(o, cols, painter.palette(), painter.paint(&samples), to);
        }
        let mut writer = Writer::new(to, info, painter.palette())?;
        writer.add(painter.paint(&samples))?;
        return Ok(writer.finish()?);
    }

    let mut video = Video::open(&o.from, card)?;
    let start = (o.start * SECOND as f64) as i64;
    let length = (video.length.saturating_sub(start)).min((o.seconds * SECOND as f64) as i64);
    if length <= 0 {
        return Err("The start lies behind the end of the video.".into());
    }
    // A look at pictures from the whole part, at key frames because that is quick.
    const LOOKS: i64 = 12;
    let mut survey = Vec::new();
    for i in 0..LOOKS {
        video.seek(start + length * i / LOOKS)?;
        if video.step(0)? == Step::New {
            survey.push(video.samples(&want)?);
        }
    }
    let mut painter = painter(&survey)?;
    drop(survey);
    if is_png(&o.to) {
        let at = o.at.map_or(start, |at| (at * SECOND as f64) as i64);
        // The end itself shows nothing.
        let at = at.min((video.length - SECOND / 10).max(0));
        video.seek(at)?;
        video.step(at)?;
        let samples = video.samples(&want)?;
        return save_png(o, cols, painter.palette(), painter.paint(&samples), to);
    }
    let mut writer = Writer::new(to, info, painter.palette())?;
    video.seek(start)?;
    // Rounded: 2 seconds often are stored as 1.99999.
    let count = ((length * i64::from(o.fps) + SECOND / 2) / SECOND).max(1);
    let mut last = Vec::new();
    for i in 0..count {
        match video.step(start + i * SECOND / i64::from(o.fps))? {
            Step::New => last = painter.paint(&video.samples(&want)?).to_vec(),
            Step::Same => {}
            Step::End => break,
        }
        writer.add(&last)?;
        if (i + 1) * 100 / count > i * 100 / count {
            println!("{} %", (i + 1) * 100 / count);
        }
    }
    let frames = writer.finish()?;
    if frames == 0 {
        return Err("The video contains no pictures.".into());
    }
    Ok(frames)
}

/// Writes next to the target first, so a fault never leaves half a file or
/// destroys the old one.
fn safely(o: &Order) -> Result<u32> {
    pack::fits(o.screen.0.div_ceil(o.cell.0), o.screen.1.div_ceil(o.cell.1))?;
    let kind = media::kind(&o.from)?;
    let place = |p: &Path| std::fs::canonicalize(p).ok();
    if place(&o.to).is_some_and(|to| place(&o.from) == Some(to)) {
        return Err("This is the original file, choose another name.".into());
    }
    let mut part = o.to.clone().into_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    // The user chose the place of a PNG, so a fault there gets its own words.
    let place_fault = |e: std::io::Error| -> Box<dyn std::error::Error> {
        if is_png(&o.to) {
            "The picture cannot be saved there. Close programs that show the old one, or choose another folder or name.".into()
        } else {
            e.into()
        }
    };
    std::fs::File::create(&part).map_err(place_fault)?;
    let result = convert(o, kind, true, &part)
        // Without a usable card, or with a video it cannot decode.
        .or_else(|e| {
            if kind == Kind::Mp4 {
                convert(o, kind, false, &part)
            } else {
                Err(e)
            }
        })
        .and_then(|frames| {
            std::fs::rename(&part, &o.to)
                .map(|()| frames)
                .map_err(place_fault)
        });
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Windows' own words with a number help nobody.
fn plain(e: Box<dyn std::error::Error>) -> Box<dyn std::error::Error> {
    if e.is::<windows::core::Error>() {
        "The file is damaged or of a kind Windows cannot read.".into()
    } else {
        e
    }
}

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let order = order(args).ok_or(USAGE)?;
    limit()?;
    prepare()?;
    let frames = safely(&order).map_err(plain)?;
    println!("done, {frames} frames");
    Ok(())
}

/// `lettermural look FROM START SECONDS`: a small copy of the file for the preview, sent
/// to the settings window. Of a video some pictures of the part that will play.
pub fn look(args: impl Iterator<Item = String>) -> Result<()> {
    look_at(args).map_err(plain)
}

/// What a film is asked for, one line each.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wish {
    /// Again and again from the first to the second time, with this step. Goes on
    /// where it is, if that lies between them.
    Play(i64, i64, i64),
    Stop,
    /// Shows the picture at this time and stands.
    At(i64),
}

fn wish(line: &str) -> Option<Wish> {
    let mut words = line.split(' ');
    let name = words.next()?;
    let mut time = || {
        let seconds: f64 = words.next()?.parse().ok()?;
        (0.0..1e6)
            .contains(&seconds)
            .then_some((seconds * SECOND as f64) as i64)
    };
    match name {
        "play" => {
            let (from, to) = (time()?, time()?);
            let fps: i64 = words.next()?.parse().ok()?;
            ((1..=60).contains(&fps) && from < to).then(|| Wish::Play(from, to, SECOND / fps))
        }
        "at" => time().map(Wish::At),
        "stop" => Some(Wish::Stop),
        _ => None,
    }
}

/// The whole picture, small.
fn whole(size: (f64, f64), most: usize) -> Want {
    let (w, h) = preview::small(size, most);
    Want {
        cols: w / 2,
        rows: h / 4,
        shape: size.0 / size.1,
        focus: (0.5, 0.5),
        zoom: 1.0,
    }
}

/// Opens a video and tries its first picture, without the card if that fails.
fn opened(from: &Path) -> Result<Video> {
    if media::kind(from)? != Kind::Mp4 {
        return Err("Only videos move.".into());
    }
    let first = |card| {
        let mut v = Video::open(from, card)?;
        v.step(0).map(|_| v)
    };
    first(true).or_else(|_| first(false))
}

/// `lettermural film FROM`: pictures of a video for the live preview, as asked for on
/// the input. Ends with the window; as long as nothing is asked it waits and costs
/// nothing.
pub fn film(args: impl Iterator<Item = String>) -> Result<()> {
    film_of(args).map_err(plain)
}

fn film_of(mut args: impl Iterator<Item = String>) -> Result<()> {
    let from = PathBuf::from(args.next().ok_or("lettermural film FROM")?);
    limit()?;
    prepare()?;
    let (say, wishes) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(|l| l.ok()) {
            if let Some(wish) = wish(&line) {
                let _ = say.send(wish);
            }
        }
        // The window is gone.
        std::process::exit(0);
    });
    let mut video = opened(&from)?;
    // It plays in real time, which already limits the work.
    video.pace = f64::INFINITY;
    let want = whole(video.size(), LIVE);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    preview::send_size(&mut out, (want.cols * 2, want.rows * 4))?;
    let mut send = |video: &Video, at: i64| -> Result<()> {
        let time = at as f64 / SECOND as f64;
        Ok(preview::send_picture(
            &mut out,
            time,
            &video.samples(&want)?,
        )?)
    };

    let mut play = None;
    // Where it stands, and whether the video still has to go there.
    let (mut at, mut away) = (0, true);
    // Something to show while it stands: first the nearest key frame, then exactly.
    let (mut quick, mut exact) = (false, false);
    // The last key frame that was shown, and how far the exact one was looked for.
    let (mut key, mut reach) = (-1, 0);
    let (mut due, mut sent) = (Instant::now(), true);
    loop {
        let first = if quick || exact || play.is_some() {
            let wait = match play {
                Some(_) => due.saturating_duration_since(Instant::now()),
                None => Duration::ZERO,
            };
            match wishes.recv_timeout(wait) {
                Ok(wish) => Some(wish),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else {
            Some(wishes.recv()?)
        };
        for wish in first.into_iter().chain(wishes.try_iter()) {
            match wish {
                Wish::Play(from, to, step) => {
                    (play, quick, exact, sent) = (Some((from, to, step)), false, false, true);
                    if !(from..to).contains(&at) {
                        (at, away) = (from, true);
                    }
                }
                Wish::Stop => play = None,
                Wish::At(time) => {
                    at = time.min((video.length - SECOND / 10).max(0));
                    (play, away, quick, exact) = (None, true, true, true);
                }
            }
        }
        if let Some((from, to, step)) = play {
            if Instant::now() < due {
                continue;
            }
            if away {
                video.seek(at)?;
                away = false;
            }
            let found = video.step(at)?;
            if found == Step::New {
                send(&video, at)?;
                sent = true;
            }
            at += step;
            if found == Step::End || at >= to {
                if !std::mem::take(&mut sent) {
                    return Err("The video contains no pictures.".into());
                }
                (at, away) = (from, true);
            }
            // After a pause it goes on from here instead of catching up.
            let next = due + Duration::from_nanos(step as u64 * 100);
            due = next.max(Instant::now() - BEHIND);
        } else if std::mem::take(&mut quick) {
            video.seek(at)?;
            video.step(0)?;
            reach = video.time();
            // Not again and again while the hand moves between the same two.
            if std::mem::replace(&mut key, reach) != reach {
                send(&video, at)?;
            }
        } else if exact {
            // In parts, so that a newer wish does not have to wait.
            reach = (reach + SECOND / 5).min(at.max(reach));
            exact = video.step(reach)? != Step::End && reach < at;
            if !exact {
                send(&video, at)?;
                away = false;
            }
        }
    }
}

/// `lettermural strip FROM COUNT [START SECONDS]`: small pictures from a video or a part
/// of it, for the timeline.
pub fn strip(args: impl Iterator<Item = String>) -> Result<()> {
    strip_of(args).map_err(plain)
}

fn strip_of(mut args: impl Iterator<Item = String>) -> Result<()> {
    let usage = "lettermural strip FROM COUNT [START SECONDS]";
    let from = PathBuf::from(args.next().ok_or(usage)?);
    let count: i64 = args.next().ok_or(usage)?.parse()?;
    let part = match (args.next(), args.next()) {
        (Some(start), Some(long)) => Some((start.parse::<f64>()?, long.parse::<f64>()?)),
        _ => None,
    };
    limit()?;
    prepare()?;
    let mut video = opened(&from)?;
    let want = whole(video.size(), STRIP);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    preview::send_size(&mut out, (want.cols * 2, want.rows * 4))?;
    let (start, long) = part.map_or((0, video.length), |(start, long)| {
        (
            (start * SECOND as f64) as i64,
            (long * SECOND as f64) as i64,
        )
    });
    // Close together, several would show the same key frame. Otherwise that will do, as
    // it is quick.
    let exact = part.is_some() && long / count < SECOND / 2;
    if exact {
        video.pace = f64::INFINITY;
        video.seek(start)?;
    }
    for i in 0..count {
        let at = start + long / count * i + long / count / 2;
        if !exact {
            video.seek(at)?;
        }
        let found = video.step(if exact { at } else { 0 })?;
        // Closer than the pictures of the video: the same one again.
        if found == Step::New || exact {
            let time = at as f64 / SECOND as f64;
            preview::send_picture(&mut out, time, &video.samples(&want)?)?;
        }
    }
    Ok(())
}

fn look_at(mut args: impl Iterator<Item = String>) -> Result<()> {
    let usage = "lettermural look FROM START SECONDS";
    let from = PathBuf::from(args.next().ok_or(usage)?);
    let start: f64 = args.next().ok_or(usage)?.parse()?;
    let seconds: f64 = args.next().ok_or(usage)?.parse()?;
    limit()?;
    prepare()?;
    let kind = media::kind(&from)?;
    let mut size = (0, 0);
    let mut length = 0.0;
    let mut frames = Vec::new();
    if kind == Kind::Mp4 {
        let mut read = |card: bool| -> Result<()> {
            const LOOKS: i64 = 6;
            frames.clear();
            let mut video = Video::open(&from, card)?;
            length = video.length as f64 / SECOND as f64;
            let want = whole(video.size(), preview::MOST * 3 / 4);
            size = (want.cols * 2, want.rows * 4);
            // The end itself shows nothing.
            let start =
                ((start * SECOND as f64) as i64).clamp(0, (video.length - SECOND / 10).max(0));
            let part = (video.length - start).min((seconds * SECOND as f64) as i64);
            for i in 0..LOOKS {
                video.seek(start + part * i / LOOKS)?;
                // The first one is shown, so it is exact; for the others the
                // nearest key frame will do.
                if video.step(if i == 0 { start } else { 0 })? == Step::New {
                    frames.push(video.samples(&want)?);
                }
            }
            Ok(())
        };
        read(true).or_else(|_| read(false))?;
        if frames.is_empty() {
            return Err("The video contains no pictures.".into());
        }
    } else {
        let want = std::cell::Cell::new((0, 0));
        frames.push(media::picture(&from, kind, &|s| {
            let w = whole(s, preview::MOST);
            want.set((w.cols * 2, w.rows * 4));
            w
        })?);
        size = want.get();
    }
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    Ok(preview::send(&mut out, length, size, &frames)?)
}

/// `lettermural frame FILE NUMBER PICTURE.bmp`: shows one frame as it will look.
pub fn frame(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut next = || {
        args.next()
            .ok_or("lettermural frame FILE NUMBER PICTURE.bmp")
    };
    let (from, number, to) = (next()?, next()?.parse::<u32>()?, next()?);
    let mut reader = Reader::open(Path::new(&from))?;
    let Info {
        cell: (cw, ch),
        cols,
        rows,
        set,
        frames,
        ..
    } = reader.info;
    for _ in 0..number % frames {
        reader.next()?;
    }
    let palette = reader.palette;
    let cells = reader.next()?;
    let ink = set.ink((cw, ch))?;
    let (w, h) = (cols * cw, rows * ch);
    let mut out = std::io::BufWriter::new(std::fs::File::create(to)?);
    out.write_all(b"BM")?;
    for n in [
        54 + w * h * 4,
        0,
        54,
        40,
        w,
        h.wrapping_neg(),
        1 | 32 << 16,
        0,
        0,
        0,
        0,
        0,
        0,
    ] {
        out.write_all(&(n as u32).to_le_bytes())?;
    }
    let drawing = Drawing {
        cell: (cw, ch),
        cols,
        set,
        ink: &ink,
        cells,
        palette: &palette,
    };
    let mut line = Vec::new();
    for y in 0..h {
        drawing.line(y, &mut line);
        out.write_all(&line)?;
    }
    Ok(out.flush()?)
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod tests;
