//! `convert` turns a picture or video into a wallpaper file. Without a command:
//! the prototype, which plays made-up moving characters behind the desktop
//! icons to measure what that costs, and ends by itself.

mod convert;
mod desktop;
mod glyphs;
mod letters;
mod media;
mod pack;
mod render;
mod scene;
mod shrink;

use render::{Gpu, Pane};
use scene::Kind;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WAIT_FAILED, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

const FRAMES: usize = 60;
const USAGE: &str = "letterpane [--seconds N] [--fps N] [--cell W H] [--kind all|part|still] [--whole] [--ignore-cover]";

struct Options {
    seconds: u64,
    fps: u32,
    cell: (usize, usize),
    kind: Kind,
    partial: bool,
    pause: bool,
}

fn options(mut args: impl Iterator<Item = String>) -> Option<Options> {
    let mut o = Options {
        seconds: 20,
        fps: 15,
        cell: (8, 16),
        kind: Kind::Part,
        partial: true,
        pause: true,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seconds" => o.seconds = args.next()?.parse().ok()?,
            "--fps" => o.fps = args.next()?.parse().ok().filter(|f| (1..=60).contains(f))?,
            "--cell" => {
                let mut side = || args.next()?.parse().ok().filter(|s| (4..=64).contains(s));
                o.cell = (side()?, side()?);
            }
            "--kind" => {
                o.kind = match args.next()?.as_str() {
                    "all" => Kind::All,
                    "part" => Kind::Part,
                    "still" => Kind::Still,
                    _ => return None,
                }
            }
            "--whole" => o.partial = false,
            "--ignore-cover" => o.pause = false,
            _ => return None,
        }
    }
    Some(o)
}

unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// Sleeps until `until`, answering window messages: the windows are children of
/// Explorer's, so silence here would make Explorer hang.
fn sleep(timer: windows::Win32::Foundation::HANDLE, until: Instant) -> Result<()> {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        unsafe {
            let due = -((left.as_nanos() / 100).max(1) as i64);
            SetWaitableTimer(timer, &due, 0, None, None, false)?;
            let woke = MsgWaitForMultipleObjectsEx(
                Some(&[timer]),
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            if woke == WAIT_FAILED {
                return Err(windows::core::Error::from_thread());
            }
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
    }
}

fn run(o: &Options) -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)?;
        let class = w!("LetterpanePrototype");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: class,
            ..Default::default()
        });
        let Some(host) = desktop::host() else {
            eprintln!("No place behind the desktop icons found.");
            return Ok(());
        };
        // Blue, green, red: background, text and accent of the default look.
        let mut palette = [[0xEA, 0xEE, 0xF0, 0xFF]; 256];
        palette[0] = [0x0B, 0x0B, 0x0B, 0xFF];
        palette[usize::from(scene::ACCENT)] = [0x4F, 0x38, 0xF0, 0xFF];
        let gpu = Gpu::new(o.cell, &palette)?;
        let screens = desktop::screens();
        let mut panes = Vec::new();
        for screen in &screens {
            panes.push(Pane::new(&gpu, host, screen, class)?);
        }
        let loops: Vec<Vec<Vec<pack::Cell>>> = panes
            .iter()
            .map(|p| {
                let count = if o.kind == Kind::Still { 1 } else { FRAMES };
                (0..count)
                    .map(|i| scene::frame(o.kind, p.cols, p.rows, i as f32 / FRAMES as f32))
                    .collect()
            })
            .collect();
        for (pane, frames) in panes.iter_mut().zip(&loops) {
            pane.show(&gpu, &frames[0], o.partial)?;
        }
        gpu.commit()?;
        let cells: usize = panes.iter().map(|p| p.cols * p.rows).sum();
        println!(
            "ready: {} screens, {cells} cells, new desktop layout: {}",
            panes.len(),
            host.icons.is_some()
        );

        let timer = CreateWaitableTimerExW(
            None,
            None,
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS.0,
        )?;
        let start = Instant::now();
        let step = Duration::from_secs(1) / o.fps;
        let check = Duration::from_millis(250);
        let (mut drawn, mut same, mut paused) = (0u32, 0u32, 0u32);
        let mut covered = vec![false; panes.len()];
        let mut next_check = start;
        while start.elapsed().as_secs() < o.seconds {
            let now = Instant::now();
            if o.pause && now >= next_check {
                covered = desktop::covered(&screens);
                next_check = now + check;
            }
            // shortcut: Explorer restart, new screens and a lost graphics card end
            // the prototype; the real wallpaper process has to recover from them.
            if panes.iter().any(|p| !IsWindow(Some(p.window)).as_bool()) {
                eprintln!("Explorer removed the window.");
                break;
            }
            let tick = (start.elapsed().as_nanos() / step.as_nanos()) as u32;
            for ((pane, frames), covered) in panes.iter_mut().zip(&loops).zip(&covered) {
                if *covered {
                    paused += 1;
                } else if pane.show(&gpu, &frames[tick as usize % frames.len()], o.partial)? {
                    drawn += 1;
                } else {
                    same += 1;
                }
            }
            let next = if covered.iter().all(|c| *c) {
                next_check
            } else {
                start + step * (tick + 1)
            };
            sleep(timer, next)?;
        }
        println!("drawn {drawn}, unchanged {same}, paused {paused}");
        for pane in &panes {
            DestroyWindow(pane.window)?;
        }
    }
    Ok(())
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let command = args.next_if(|a| a == "convert" || a == "frame");
    if let Some(command) = command {
        let result = if command == "convert" {
            convert::run(args)
        } else {
            convert::frame(args)
        };
        if let Err(e) = result {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let Some(options) = options(args) else {
        eprintln!("{USAGE}\n{}", convert::USAGE);
        std::process::exit(2);
    };
    if let Err(e) = run(&options) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
