//! `letterpane convert`: one picture or video in, one wallpaper file out.
//! Runs as its own process with fixed limits, because files can be harmful.

use crate::glyphs::Set;
use crate::letters::{Colors, Look, Painter, Zone};
use crate::media::{self, Kind, Result, SECOND, Step, Video, Want};
use crate::pack::{self, Info, Reader, Writer};
use crate::preview::{self, Drawing};
use crate::settings::{BACKGROUND, CELLS, MAX_ZONES, TEXT, color};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_LITE, MFStartup};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

pub const USAGE: &str =
    "letterpane convert FROM TO --screen W H [--size s|m|l] [--set ascii|blocks|dots]
    [--mono | --original | --accent PICK,TOLERANCE,ACCENT[,LEFT,TOP,WIDTH,HEIGHT]]...
    [--contrast N] [--focus X Y] [--text COLOR] [--background COLOR]
    [--start SECONDS] [--seconds N] [--fps N]
  Colors as RRGGBB, shares and tolerance from 0 to 1. Up to 8 --accent, the first one wins.";

const MAX_SECONDS: f64 = 60.0;
/// Longest side of the pictures of a film: twice the columns of the smallest
/// letters on a large screen, more would not be seen in the preview.
const LIVE: usize = 960;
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
    start: f64,
    seconds: f64,
    fps: u8,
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
        start: 0.0,
        seconds: MAX_SECONDS,
        fps: 15,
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
            "--seconds" => o.seconds = number(0.1, MAX_SECONDS)?,
            "--fps" => o.fps = number(1.0, 60.0)? as u8,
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
        let rate = JOBOBJECT_CPU_RATE_CONTROL_INFORMATION {
            ControlFlags: JOB_OBJECT_CPU_RATE_CONTROL_ENABLE | JOB_OBJECT_CPU_RATE_CONTROL_HARD_CAP,
            Anonymous: JOBOBJECT_CPU_RATE_CONTROL_INFORMATION_0 { CpuRate: 900 },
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

fn convert(o: &Order, kind: Kind, card: bool, to: &Path) -> Result<u32> {
    let (cols, rows) = (o.screen.0.div_ceil(o.cell.0), o.screen.1.div_ceil(o.cell.1));
    let shape = (cols * o.cell.0) as f64 / (rows * o.cell.1) as f64;
    let want = Want {
        cols,
        rows,
        shape,
        focus: o.focus,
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
    let mut part = o.to.clone().into_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = convert(o, kind, true, &part)
        // Without a usable card, or with a video it cannot decode.
        .or_else(|e| {
            if kind == Kind::Mp4 {
                convert(o, kind, false, &part)
            } else {
                Err(e)
            }
        })
        .and_then(|frames| Ok(std::fs::rename(&part, &o.to).map(|()| frames)?));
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

/// `letterpane look FROM START`: a small copy of the file for the preview, sent
/// to the settings window. Of a video some pictures of the part that will play.
pub fn look(args: impl Iterator<Item = String>) -> Result<()> {
    look_at(args).map_err(plain)
}

/// `letterpane film FROM START FPS`: the part that will play, again and again, for
/// the live preview. Ends when nobody reads it any more; as long as the reader
/// takes nothing it waits and costs nothing.
pub fn film(args: impl Iterator<Item = String>) -> Result<()> {
    film_of(args).map_err(plain)
}

fn film_of(mut args: impl Iterator<Item = String>) -> Result<()> {
    let usage = "letterpane film FROM START FPS";
    let from = PathBuf::from(args.next().ok_or(usage)?);
    let start: f64 = args.next().ok_or(usage)?.parse()?;
    let fps: u8 = args.next().ok_or(usage)?.parse()?;
    if !(1..=60).contains(&fps) || !(0.0..1e6).contains(&start) {
        return Err(usage.into());
    }
    limit()?;
    prepare()?;
    if media::kind(&from)? != Kind::Mp4 {
        return Err("Only videos move.".into());
    }
    let start = (start * SECOND as f64) as i64;
    let step = SECOND / i64::from(fps);
    let mut video = Video::open(&from, true)
        .and_then(|mut v| {
            v.seek(start)?;
            v.step(start)?;
            Ok(v)
        })
        .or_else(|_| Video::open(&from, false))?;
    // It plays in real time, which already limits the work.
    video.pace = f64::INFINITY;
    let size = preview::small(video.size(), LIVE);
    let want = Want {
        cols: size.0 / 2,
        rows: size.1 / 4,
        shape: video.size().0 / video.size().1,
        focus: (0.5, 0.5),
    };
    let part = (video.length - start).min((MAX_SECONDS * SECOND as f64) as i64);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    preview::send_size(&mut out, size)?;
    let mut due = Instant::now();
    loop {
        video.seek(start)?;
        let mut sent = false;
        for i in 0..(part / step).max(1) {
            match video.step(start + i * step)? {
                Step::New => {
                    preview::send_picture(&mut out, &video.samples(&want)?)?;
                    sent = true;
                }
                Step::Same => {}
                Step::End => break,
            }
            // After a pause it goes on from here instead of catching up.
            due = (due + Duration::from_secs(1) / u32::from(fps)).max(Instant::now() - BEHIND);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
        }
        if !sent {
            return Err("The video contains no pictures.".into());
        }
    }
}

fn look_at(mut args: impl Iterator<Item = String>) -> Result<()> {
    let usage = "letterpane look FROM START";
    let from = PathBuf::from(args.next().ok_or(usage)?);
    let start: f64 = args.next().ok_or(usage)?.parse()?;
    limit()?;
    prepare()?;
    let whole = |size: (f64, f64), most: usize| {
        let (w, h) = preview::small(size, most);
        Want {
            cols: w / 2,
            rows: h / 4,
            shape: size.0 / size.1,
            focus: (0.5, 0.5),
        }
    };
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
            let part = (video.length - start).min((MAX_SECONDS * SECOND as f64) as i64);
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

/// `letterpane frame FILE NUMBER PICTURE.bmp`: shows one frame as it will look.
pub fn frame(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut next = || {
        args.next()
            .ok_or("letterpane frame FILE NUMBER PICTURE.bmp")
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
