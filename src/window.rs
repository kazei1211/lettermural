//! The settings window: choose a file, adjust, apply. Files are opened only by
//! other processes (`look` and `convert`); this one paints the preview.

use crate::glyphs::Set;
use crate::letters::Rgb;
use crate::play::Result;
use crate::preview::{self, Brush, Points, Source};
use crate::settings::{
    self, CELLS, MAX_ZONES, MOST_TOLERANCE, Made, Mode, RED, Settings, Spot, Wall,
};
use crate::shrink::Crop;
use crate::tiles::{self, Opening};
use crate::{autostart, desktop};
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{Color, ComponentHandle, Model, ModelRc, SharedPixelBuffer, SharedString, VecModel};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND};
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CreateMutexW};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, w};

#[allow(clippy::all)]
mod ui {
    slint::include_modules!();
}
use ui::{Frame, Ink, Main};

/// The ink of the window; every one is readable on its near-black.
const THEMES: [(&str, Rgb); 5] = [
    ("Red", RED),
    ("Green", [0x3F, 0xCF, 0x7F]),
    ("Blue", [0x5A, 0xA2, 0xFF]),
    ("Violet", [0xB5, 0x8C, 0xFF]),
    ("White", [0xF0, 0xEE, 0xEA]),
];
const ACCENTS: [(&str, Rgb); 5] = [
    ("Red", RED),
    ("Orange", [0xFF, 0x9A, 0x3C]),
    ("Green", [0x3F, 0xCF, 0x7F]),
    ("Blue", [0x3C, 0x7D, 0xFF]),
    ("Violet", [0xA6, 0x6C, 0xFF]),
];
const UNDO_STEPS: usize = 50;
const MIN_ZONE: f32 = 0.02;
/// How near to the side of a zone a press holds the side, in pixels.
const REACH: f32 = 8.0;
/// Time between two pictures of an animation: 60 in a second. The timer counts whole
/// milliseconds and rounds up.
const BEAT: Duration = Duration::from_millis(16);
/// A shorter wait shows nothing; what is shown stays for a moment.
const PATIENCE: Duration = Duration::from_millis(300);
const LEAST: Duration = Duration::from_millis(400);
/// Work with a known share that took longer ends with a word.
const LONG: Duration = Duration::from_secs(1);

/// What the preview shows: the file and where a video starts.
type Key = (PathBuf, u64);

struct Job {
    source: Arc<Source>,
    wall: Wall,
    screen: (usize, usize),
    dim: u32,
    size: (usize, usize),
    /// Size of the original beside it.
    small: (usize, usize),
    /// The film whose pictures are shown, if one plays or played.
    film: Option<u64>,
}

/// What the painting thread gets.
enum Message {
    Job(Job),
    Picture(u64, Arc<Points>),
}

/// The video as it plays in the preview, read by its own limited process.
struct Film {
    number: u64,
    /// Which file from where, and pictures per second.
    of: (Key, u8),
    state: Arc<Reel>,
}

#[derive(Default)]
struct Reel {
    /// Whether it runs, and whether it is over. While it stands nothing is
    /// read, and the process waits.
    runs: Mutex<(bool, bool)>,
    changed: Condvar,
    child: Mutex<Option<Child>>,
    /// The picture that is seen, to pick colors from.
    seen: Mutex<Option<Arc<Points>>>,
}

impl Film {
    fn new(number: u64, of: (Key, u8), jobs: mpsc::Sender<Message>) -> Self {
        let state = Arc::new(Reel::default());
        let film = Self {
            number,
            of: of.clone(),
            state: state.clone(),
        };
        // A film that cannot be read leaves the still picture.
        std::thread::spawn(move || state.play(number, &of, &jobs));
        film
    }

    fn run(&self, on: bool) {
        if let Ok(mut runs) = self.state.runs.lock()
            && runs.0 != on
        {
            runs.0 = on;
            self.state.changed.notify_all();
        }
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        if let Ok(mut runs) = self.state.runs.lock() {
            runs.1 = true;
            self.state.changed.notify_all();
        }
        self.state.kill();
    }
}

impl Reel {
    fn kill(&self) {
        if let Some(mut child) = self.child.lock().ok().and_then(|mut c| c.take()) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Waits while the film stands. False when it is over.
    fn goes_on(&self) -> bool {
        let Ok(runs) = self.runs.lock() else {
            return false;
        };
        self.changed
            .wait_while(runs, |(on, over)| !*on && !*over)
            .is_ok_and(|runs| !runs.1)
    }

    fn play(
        &self,
        number: u64,
        ((path, start), fps): &(Key, u8),
        jobs: &mpsc::Sender<Message>,
    ) -> Option<()> {
        if !self.goes_on() {
            return None;
        }
        let start = f64::from_bits(*start).to_string();
        let args = ["film", &path.to_string_lossy(), &start, &fps.to_string()];
        let mut child = program(&args).ok()?.stderr(Stdio::null()).spawn().ok()?;
        let mut out = child.stdout.take()?;
        *self.child.lock().ok()? = Some(child);
        let size = preview::receive_size(&mut out);
        while let Some(size) = size
            && self.goes_on()
            && let Some(points) = Points::receive(&mut out, size)
        {
            let points = Arc::new(points);
            *self.seen.lock().ok()? = Some(points.clone());
            if jobs.send(Message::Picture(number, points)).is_err() {
                break;
            }
        }
        self.kill();
        None
    }
}

/// A press in the preview: where, and what was there before.
struct Grab {
    at: (f64, f64),
    focus: (f64, f64),
    /// The zone in the hand: its area, and the side held in each direction.
    zone: Option<([f32; 4], [i32; 2])>,
}

/// What a press at a place holds of a zone: in each direction -1 for the left or
/// upper side, 1 for the other one, 0 for between them. All in shares of the
/// preview. A zone over the whole preview is not held, or the picture could not be
/// moved any more.
fn hold(frame: &Frame, reach: (f32, f32), x: f32, y: f32) -> Option<[i32; 2]> {
    let (right, below) = (frame.x + frame.w, frame.y + frame.h);
    if frame.x <= 0.0 && frame.y <= 0.0 && right >= 1.0 && below >= 1.0 {
        return None;
    }
    let side = |from: f32, to: f32, reach: f32, at: f32| {
        // Also a small zone has a middle.
        let inner = reach.min((to - from) / 4.0);
        if at < from - reach || at > to + reach {
            None
        } else if at < from + inner {
            Some(-1)
        } else {
            Some(i32::from(at > to - inner))
        }
    };
    Some([
        side(frame.x, right, reach.0, x)?,
        side(frame.y, below, reach.1, y)?,
    ])
}

/// Start and length of a zone in one direction after a side of it, or all of it,
/// was moved.
fn drag(from: f32, length: f32, side: i32, by: f32) -> (f32, f32) {
    let to = from + length;
    match side {
        -1 => {
            let from = (from + by).clamp(0.0, (to - MIN_ZONE).max(0.0));
            (from, to - from)
        }
        1 => (
            from,
            (length + by).clamp(MIN_ZONE, (1.0 - from).max(MIN_ZONE)),
        ),
        _ => ((from + by).clamp(0.0, (1.0 - length).max(0.0)), length),
    }
}

/// Another picked color. A new color that was the picked one stays the picked one.
fn repick(spot: &mut Spot, pick: Rgb) {
    if spot.accent == spot.pick {
        spot.accent = pick;
    }
    spot.pick = pick;
}

/// Something the user waits for.
struct Wait {
    since: Instant,
    shown: Option<Instant>,
    done: Option<Instant>,
    /// Runs after the true share, so that the block grows evenly.
    share: Option<f32>,
    /// Goes at once instead of opening.
    still: bool,
}

impl Wait {
    fn new(now: Instant, still: bool) -> Self {
        Self {
            still,
            since: now,
            shown: None,
            done: None,
            share: None,
        }
    }

    /// `share` is None once nothing is waited for any more, and holds None if
    /// it is not known. False when the block has to go.
    fn step(&mut self, now: Instant, share: Option<Option<f32>>) -> bool {
        match share {
            Some(to) => {
                if self.done.take().is_some() {
                    self.since = now;
                }
                if self.shown.is_none() && now - self.since >= PATIENCE {
                    self.shown = Some(now);
                }
                self.share = to.map(|to| match self.share {
                    // Done: catch up quickly, nothing may look open at 100 %.
                    Some(at) if to >= 1.0 && at < 0.9 => at + (to - at) * 0.6,
                    _ if to >= 1.0 => to,
                    // The last bit in one step, so that it arrives.
                    Some(at) if to - at > 0.01 => at + (to - at) * 0.3,
                    _ => to,
                });
                true
            }
            None => {
                if self.shown.is_none() {
                    return false;
                }
                self.done.get_or_insert(now);
                let most = if self.still { 0.0 } else { 1.0 };
                self.leaving(now).is_none_or(|p| p < most)
            }
        }
    }

    /// Whether the end shows the word.
    fn worded(&self) -> bool {
        self.share.is_some() && self.done.is_some_and(|d| d - self.since >= LONG)
    }

    /// How far the full block has opened, from 0 to 1. None before that.
    fn leaving(&self, now: Instant) -> Option<f32> {
        let word = if self.worded() { tiles::WORD } else { 0.0 };
        let full = self.done? + Duration::from_secs_f32(tiles::FULL_BLOCK + word);
        let from = full.max(self.shown? + LEAST);
        (now >= from).then(|| (now - from).as_secs_f32() / tiles::LEAVE)
    }
}

/// The opening while it plays.
struct Curtain {
    brief: bool,
    since: Option<Instant>,
    opening: Option<Opening>,
}

/// What moves in the window. The timer runs only while something does.
struct Motion {
    timer: slint::Timer,
    /// Windows' animation effects are off.
    still: bool,
    curtain: Option<Curtain>,
    wait: Option<Wait>,
}

struct App {
    ui: slint::Weak<Main>,
    s: Settings,
    screens: Vec<(usize, usize)>,
    now: usize,
    zone: usize,
    tool: i32,
    grab: Option<Grab>,
    /// The last few files, so that changing the screen does not read again.
    sources: Vec<(Key, Arc<Source>)>,
    /// What is being read.
    reading: Option<Key>,
    past: Vec<Settings>,
    /// Name and time of the last change: one drag is one step to undo.
    last: (&'static str, Instant),
    jobs: mpsc::Sender<Message>,
    /// The live preview: wanted, and the film that plays.
    live: bool,
    film: Option<Film>,
    films: u64,
    /// Whether the window is in front; behind others nothing plays.
    front: bool,
    apply: Option<Arc<Work>>,
    trouble: Option<String>,
    zones: Rc<VecModel<Frame>>,
    autostart: bool,
    motion: Motion,
}

/// A running conversion.
#[derive(Default)]
struct Work {
    ended: AtomicBool,
    child: Mutex<Option<Child>>,
    /// Share done and what is being done.
    state: Mutex<(f32, String)>,
}

impl Work {
    fn cancel(&self) {
        self.ended.store(true, Relaxed);
        if let Some(child) = self.child.lock().ok().as_mut().and_then(|c| c.as_mut()) {
            let _ = child.kill();
        }
    }
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with(f: impl FnOnce(&mut App)) {
    APP.with(|app| {
        if let Some(app) = app.borrow_mut().as_mut() {
            f(app);
        }
    });
}

/// From another thread; does nothing any more once the window is closed.
fn later(f: impl FnOnce(&mut App) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || with(f));
}

fn program(args: &[&str]) -> std::io::Result<Command> {
    let mut c = Command::new(std::env::current_exe()?);
    c.args(args)
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(c)
}

/// What the other process said before it ended.
fn reason(errors: Option<ChildStderr>) -> String {
    let mut text = String::new();
    if let Some(e) = errors {
        let _ = e.take(4000).read_to_string(&mut text);
    }
    let line = text.lines().next().unwrap_or_default().trim();
    // A crash says something no user can use.
    if line.is_empty() || line.contains("panicked") || line.contains("memory allocation") {
        "The file cannot be read. It is damaged or too large.".into()
    } else {
        line.into()
    }
}

fn read(path: &Path, start: f64) -> std::result::Result<Source, String> {
    let name = path.to_string_lossy();
    let mut child = program(&["look", &name, &start.to_string()])
        .and_then(|mut c| c.spawn())
        .map_err(|e| e.to_string())?;
    let source = child
        .stdout
        .take()
        .and_then(|mut out| Source::receive(&mut out));
    if source.is_none() {
        let _ = child.kill();
    }
    let errors = child.stderr.take();
    let text = reason(errors);
    let _ = child.wait();
    source.ok_or(text)
}

fn slint_color([r, g, b]: Rgb) -> Color {
    Color::from_rgb_u8(r, g, b)
}

fn hex([r, g, b]: Rgb) -> SharedString {
    format!("{r:02X}{g:02X}{b:02X}").into()
}

/// Forgiving: with or without #, spaces around, small letters.
fn typed(text: &str) -> Option<Rgb> {
    settings::color(text.trim().trim_start_matches('#'))
}

fn time(seconds: f64) -> String {
    format!("{}:{:02}", seconds as u64 / 60, seconds as u64 % 60)
}

fn list<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from_iter(items))
}

impl App {
    fn wall(&self) -> &Wall {
        &self.s.walls[self.now]
    }

    fn screen(&self) -> (usize, usize) {
        self.screens[self.now]
    }

    fn key(&self) -> Key {
        (self.wall().path.clone(), self.wall().start.to_bits())
    }

    fn source(&self) -> Option<Arc<Source>> {
        let key = self.key();
        self.sources
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, s)| s.clone())
    }

    /// Changes the wallpaper of this screen, or of all if they are the same.
    fn change(&mut self, name: &'static str, f: impl FnOnce(&mut Wall, &mut u32)) {
        self.remember(name);
        let mut dim = self.s.dim;
        f(&mut self.s.walls[self.now], &mut dim);
        self.s.dim = dim;
        self.spread();
        self.show();
    }

    fn spread(&mut self) {
        if self.s.same {
            let model = self.wall().clone();
            for wall in &mut self.s.walls {
                // Each screen has another shape, so each keeps its own part.
                let focus = wall.focus;
                *wall = Wall {
                    focus,
                    ..model.clone()
                };
            }
        }
    }

    fn remember(&mut self, name: &'static str) {
        self.trouble = None;
        if self.last.0 != name || self.last.1.elapsed() > Duration::from_secs(1) {
            if self.past.len() == UNDO_STEPS {
                self.past.remove(0);
            }
            self.past.push(self.s.clone());
        }
        self.last = (name, Instant::now());
    }

    fn undo(&mut self) {
        if let Some(old) = self.past.pop() {
            // What is on the desktop is not undone.
            let (shown, shown_dim) = (self.s.shown.clone(), self.s.shown_dim);
            self.s = Settings {
                shown,
                shown_dim,
                ..old
            };
            (self.last.0, self.tool, self.trouble) = ("", 0, None);
            self.load();
        }
    }

    fn accent(&self) -> Rgb {
        self.spot().accent
    }

    fn spot(&self) -> &Spot {
        let spots = &self.wall().spots;
        &spots[self.zone.min(spots.len() - 1)]
    }

    fn change_spot(&mut self, name: &'static str, f: impl FnOnce(&mut Spot)) {
        let zone = self.zone.min(self.wall().spots.len() - 1);
        self.change(name, |w, _| f(&mut w.spots[zone]));
    }

    /// Reads a file the user chose. It replaces the old one only when it could
    /// be read.
    fn open(&mut self, path: PathBuf) {
        self.trouble = None;
        self.start_reading(path, 0.0, true);
        self.show();
    }

    /// Reads the file of this screen if that has not happened yet.
    fn load(&mut self) {
        let (path, start) = (self.wall().path.clone(), self.wall().start);
        if self.source().is_none() && !path.as_os_str().is_empty() {
            self.start_reading(path, start, false);
        } else {
            self.reading = None;
        }
        self.show();
    }

    fn start_reading(&mut self, path: PathBuf, start: f64, new: bool) {
        let key = (path.clone(), start.to_bits());
        self.reading = Some(key.clone());
        std::thread::spawn(move || {
            let result = if path.is_file() {
                read(&path, start)
            } else {
                Err("This file is no longer there. Choose it again or another one.".into())
            };
            later(move |app| app.arrived(key, result, new));
        });
    }

    fn arrived(&mut self, key: Key, result: std::result::Result<Source, String>, new: bool) {
        // Something else was chosen meanwhile.
        if self.reading.as_ref() != Some(&key) {
            return;
        }
        self.reading = None;
        match result {
            Err(e) => {
                self.motion.wait = None;
                let name = key
                    .0
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                self.trouble = Some(format!("{name}: {e}"));
            }
            Ok(source) => {
                let source = Arc::new(source);
                self.sources.retain(|(k, _)| *k != key);
                if self.sources.len() >= 3 {
                    self.sources.remove(0);
                }
                self.sources.push((key.clone(), source.clone()));
                let shape = source.width as f64 / source.height as f64;
                if new {
                    self.remember("file");
                    // The look stays, what belongs to the old picture goes.
                    let mut spot = Spot {
                        pick: self.spot().pick,
                        accent: self.accent(),
                        ..Default::default()
                    };
                    repick(&mut spot, source.strongest());
                    let wall = &mut self.s.walls[self.now];
                    (wall.path, wall.start, wall.focus) = (key.0, 0.0, (0.5, 0.5));
                    wall.spots = vec![spot];
                    (self.zone, self.tool) = (0, 0);
                    if self.s.same {
                        self.s.walls.iter_mut().for_each(|w| w.focus = (0.5, 0.5));
                    }
                }
                self.s.walls[self.now].shape = shape;
                self.spread();
            }
        }
        self.show();
    }

    /// Starts, stops or ends the film, whatever fits now.
    fn play(&mut self) {
        let video = self.source().is_some_and(|s| s.length > 0.0);
        let of = (video && self.live).then(|| (self.key(), self.wall().fps));
        if self.film.as_ref().map(|f| &f.of) != of.as_ref() {
            self.film = None;
            if let Some(of) = of {
                self.films += 1;
                self.film = Some(Film::new(self.films, of, self.jobs.clone()));
            }
        }
        // Stands still for a hand that picks a color, and does not compete with
        // the conversion.
        let on = self.front && self.tool != 1 && self.apply.is_none() && self.reading.is_none();
        if let Some(film) = &self.film {
            film.run(on);
        }
    }

    /// The picture that is seen: of the film, or the still one.
    fn points(&self) -> Option<Arc<Points>> {
        let film = self.film.as_ref();
        film.and_then(|f| f.state.seen.lock().ok()?.clone())
            .or_else(|| self.source().map(|s| s.first().clone()))
    }

    /// Everything the window shows, from what is known.
    fn show(&mut self) {
        self.play();
        let Some(ui) = self.ui.upgrade() else { return };
        let (source, wall) = (self.source(), self.wall());
        let selective = wall.mode == Mode::Selective;
        ui.set_screen(self.now as i32);
        ui.set_same(self.s.same);
        ui.set_loaded(source.is_some());
        ui.set_loading(self.reading.is_some());
        ui.set_file(
            wall.path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .as_ref()
                .into(),
        );
        ui.set_letters(wall.set as i32);
        ui.set_size(wall.size as i32);
        ui.set_mode(wall.mode as i32);
        ui.set_contrast(wall.contrast * 100.0);
        ui.set_dim(self.s.dim as f32);
        ui.set_speed(i32::from(wall.fps < 15));
        let length = source.as_ref().map_or(0.0, |s| s.length);
        ui.set_video(length > 0.0);
        ui.set_live(self.live);
        ui.set_begin(wall.start as f32);
        ui.set_start_most((length - 60.0).max(0.0) as f32);
        ui.set_start_text(format!("{} of {}", time(wall.start), time(length)).into());
        ui.set_tool(self.tool);
        let spot = self.spot();
        ui.set_pick(slint_color(spot.pick));
        ui.set_pick_hex(hex(spot.pick));
        ui.set_accent(slint_color(spot.accent));
        ui.set_accent_hex(hex(spot.accent));
        ui.set_tolerance(spot.tolerance / MOST_TOLERANCE * 100.0);
        ui.set_all(spot.all);
        ui.set_zone(self.zone as i32);
        ui.global::<Ink>()
            .set_accent(slint_color(THEMES[self.s.theme].1));
        ui.set_theme(slint_color(THEMES[self.s.theme].1));
        ui.set_autostart(self.autostart);

        // One spot for the whole picture is no zone.
        let areas: Vec<_> = wall.spots.iter().filter_map(|s| s.area).collect();
        let frames = self.frames();
        // Rows that stay the same keep the focus of the button in them.
        for (i, frame) in frames.into_iter().enumerate() {
            if i < self.zones.row_count() {
                self.zones.set_row_data(i, frame);
            } else {
                self.zones.push(frame);
            }
        }
        while self.zones.row_count() > areas.len() {
            self.zones.remove(self.zones.row_count() - 1);
        }

        ui.set_busy(self.apply.is_some());
        ui.set_can_undo(!self.past.is_empty());
        ui.set_trouble(self.trouble.is_some() && self.apply.is_none());
        let status = if self.apply.is_some() {
            String::new()
        } else if let Some(trouble) = &self.trouble {
            trouble.clone()
        } else if source.is_none() {
            String::new()
        } else if selective
            && areas.len() == wall.spots.len()
            && wall.zones(self.screen()).is_empty()
        {
            "No zone lies in the visible part, so nothing is colored.".into()
        } else if self.is_shown() {
            "This is on your desktop.".into()
        } else {
            "Not on your desktop yet.".into()
        };
        ui.set_status(status.into());
        self.wake();

        // Also without a file, as the block for waiting lies where the preview will be.
        let scale = ui.window().scale_factor();
        let space = [ui.get_space_w(), ui.get_space_h()].map(|v| (v * scale) as usize);
        if space[0] > 0 && space[1] > 0 {
            let (size, small, below) = preview::arrange(self.screen(), (space[0], space[1]), scale);
            ui.set_picture_w(size.0 as f32 / scale);
            ui.set_picture_h(size.1 as f32 / scale);
            ui.set_original_w(small.0 as f32 / scale);
            ui.set_original_h(small.1 as f32 / scale);
            ui.set_original_below(below);
            if let Some(source) = source {
                let _ = self.jobs.send(Message::Job(Job {
                    source,
                    wall: self.wall().clone(),
                    screen: self.screen(),
                    dim: self.s.dim,
                    size,
                    small,
                    film: self.film.as_ref().map(|f| f.number),
                }));
            }
        }
    }

    /// What is waited for and how much is done, if that is known.
    fn waiting(&self) -> Option<(String, Option<f32>)> {
        if let Some(work) = &self.apply {
            let state = work.state.lock().map(|s| s.clone()).unwrap_or_default();
            Some((state.1, Some(state.0)))
        } else if self.reading.is_some() {
            Some(("Reading the file".into(), None))
        } else {
            None
        }
    }

    /// Starts the timer if something has to move.
    fn wake(&mut self) {
        let m = &self.motion;
        let needed = m.curtain.is_some()
            || m.wait.is_some()
            || self.apply.is_some()
            || self.reading.is_some();
        if needed && !m.timer.running() {
            m.timer
                .start(slint::TimerMode::Repeated, BEAT, || with(App::tick));
        } else if !needed {
            m.timer.stop();
            if let Some(ui) = self.ui.upgrade() {
                ui.set_waiting(false);
            }
        }
    }

    /// The next picture of what moves.
    fn tick(&mut self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let now = Instant::now();
        let waiting = self.waiting();
        if waiting.is_some() && self.motion.wait.is_none() {
            self.motion.wait = Some(Wait::new(now, self.motion.still));
        }
        let share = waiting.as_ref().map(|w| w.1);
        if self
            .motion
            .wait
            .as_mut()
            .is_some_and(|w| !w.step(now, share))
        {
            self.motion.wait = None;
        }
        // Nobody sees it.
        if !ui.window().is_minimized() {
            self.draw_curtain(&ui, now);
            if let Some((words, share)) = waiting {
                ui.set_wait_text(words.as_str().into());
                ui.set_wait_percent(share.map_or(-1, |s| (s * 100.0) as i32));
            } else if let Some(wait) = &self.motion.wait
                && wait.worded()
                && wait
                    .done
                    .is_some_and(|d| (now - d).as_secs_f32() >= tiles::FULL_BLOCK)
            {
                ui.set_wait_text("It is on your desktop".into());
                ui.set_wait_percent(-1);
            }
            self.draw_block(&ui, now);
        }
        self.wake();
    }

    fn draw_block(&self, ui: &Main, now: Instant) {
        let Some((wait, shown)) = self.motion.wait.as_ref().and_then(|w| Some((w, w.shown?)))
        else {
            return ui.set_waiting(false);
        };
        let scale = ui.window().scale_factor();
        let most = (ui.get_space_w() * 0.9 / tiles::BLOCK.0 as f32)
            .min(ui.get_picture_h() * 0.55 / tiles::BLOCK.1 as f32)
            .clamp(2.0, 36.0);
        let size = (most * scale) as i32;
        let seconds = |from: Instant| (now - from).as_secs_f32();
        let done = wait.done.map(seconds);
        let still = self.motion.still;
        let (ink, word) = (THEMES[self.s.theme].1, wait.worded());
        let high = (tiles::BLOCK.1 * size) as f32 / scale;
        let leaving = wait.leaving(now).filter(|_| !still);
        ui.set_block(if let Some(p) = leaving {
            // The space above the block and for the words, see window.slint.
            let band = [ui.get_space_w(), high + 44.0].map(|v| (v * scale) as i32);
            tiles::leave(p, (band[0], band[1]), (8.0 * scale) as i32, word, size, ink)
        } else {
            tiles::block(seconds(shown), wait.share, done, word, size, ink, still)
        });
        ui.set_leaving(leaving.is_some());
        ui.set_block_w((tiles::BLOCK.0 * size) as f32 / scale);
        ui.set_block_h(high);
        ui.set_waiting(true);
    }

    fn draw_curtain(&mut self, ui: &Main, now: Instant) {
        let ink = THEMES[self.s.theme].1;
        let Some(curtain) = &mut self.motion.curtain else {
            return;
        };
        let t = (now - *curtain.since.get_or_insert(now)).as_secs_f32();
        let end = if curtain.brief {
            tiles::BRIEF
        } else {
            tiles::FULL
        };
        let size = ui.window().size();
        let size = (size.width as i32, size.height as i32);
        if curtain.opening.as_ref().is_none_or(|o| o.size != size) {
            curtain.opening = Opening::new(size, ui.window().scale_factor()).ok();
        }
        match &mut curtain.opening {
            Some(opening) if t < end => {
                ui.set_opens(Opening::opens(t, curtain.brief));
                ui.set_curtain(opening.draw(t, curtain.brief, ink));
            }
            _ => {
                self.motion.curtain = None;
                ui.set_covered(false);
            }
        }
    }

    /// Ends the opening at once, and the end of the block for waiting. False if
    /// there is no opening.
    fn lift(&mut self) -> bool {
        let ending = self.motion.wait.as_ref().is_some_and(|w| w.done.is_some());
        if let Some(ui) = self.ui.upgrade() {
            ui.set_covered(false);
            if ending {
                self.motion.wait = None;
                ui.set_waiting(false);
            }
        }
        self.motion.curtain.take().is_some()
    }

    fn origin(&self, i: usize) -> String {
        let wall = &self.s.walls[i];
        settings::origin(&wall.path, &wall.options(self.screens[i]))
    }

    fn is_shown(&self) -> bool {
        self.s.shown.len() == self.screens.len()
            && self.s.shown_dim == self.s.dim
            && (0..self.screens.len()).all(|i| self.s.shown[i].from == self.origin(i))
    }

    fn pointer(&mut self, kind: i32, x: f64, y: f64) {
        let seen = self.wall().visible(self.screen());
        let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        let on = (seen.x + x * seen.w, seen.y + y * seen.h);
        if kind == 0 {
            if self.tool == 1 {
                if let Some(points) = self.points() {
                    let pick = points.color_at(on.0, on.1);
                    self.tool = 0;
                    self.change_spot("pick", |s| repick(s, pick));
                }
                return;
            }
            let zone = if self.tool == 0 {
                self.take(x, y)
            } else {
                None
            };
            let at = if self.tool == 2 || zone.is_some() {
                on
            } else {
                (x, y)
            };
            self.grab = Some(Grab {
                at,
                focus: self.wall().focus,
                zone,
            });
            // A new drag is a new step to undo.
            self.last.0 = "";
        }
        let Some(Grab { at, focus, zone }) = self.grab else {
            return;
        };
        if let (1, Some(([left, top, w, h], side))) = (kind, zone) {
            let (x, w) = drag(left, w, side[0], (on.0 - at.0) as f32);
            let (y, h) = drag(top, h, side[1], (on.1 - at.1) as f32);
            let area = Some([x, y, w, h]);
            if self.spot().area != area {
                self.change_spot("zone", |s| s.area = area);
            }
        } else if kind == 1 && self.tool == 0 {
            // The picture follows the hand; without room to move nothing happens.
            let to = |from: f64, by: f64, size: f64| {
                if size > 0.999 {
                    from
                } else {
                    (from - by * size / (1.0 - size)).clamp(0.0, 1.0)
                }
            };
            let focus = (to(focus.0, x - at.0, seen.w), to(focus.1, y - at.1, seen.h));
            if focus != self.wall().focus {
                self.change("focus", |w, _| w.focus = focus);
            }
        } else if kind == 1 {
            let side = |a: f64, b: f64| (a.min(b) as f32, ((a - b).abs() as f32).max(MIN_ZONE));
            let ((x, w), (y, h)) = (side(at.0, on.0), side(at.1, on.1));
            self.change_spot("zone", |s| s.area = Some([x, y, w, h]));
        } else if kind == 2 {
            self.grab = None;
            // A click without a drag leaves the tool in the hand.
            if self.tool == 2 && self.last.0 == "zone" {
                self.tool = 0;
                self.show();
            }
        }
    }

    /// The zones as the preview shows them.
    fn frames(&self) -> Vec<Frame> {
        let seen = self.wall().visible(self.screen());
        let areas = self.wall().spots.iter().filter_map(|s| s.area);
        areas
            .map(|a| {
                let [x, y, w, h] = a.map(f64::from);
                Frame {
                    x: ((x - seen.x) / seen.w) as f32,
                    y: ((y - seen.y) / seen.h) as f32,
                    w: (w / seen.w) as f32,
                    h: (h / seen.h) as f32,
                }
            })
            .collect()
    }

    /// Takes the zone at a place in the hand: the chosen one before the others.
    fn take(&mut self, x: f64, y: f64) -> Option<([f32; 4], [i32; 2])> {
        if self.wall().mode != Mode::Selective {
            return None;
        }
        let ui = self.ui.upgrade()?;
        let reach = (REACH / ui.get_picture_w(), REACH / ui.get_picture_h());
        let frames = self.frames();
        let now = self.zone.min(self.wall().spots.len() - 1);
        let (zone, side) = std::iter::once(now)
            .chain(0..frames.len())
            .find_map(|i| Some((i, hold(frames.get(i)?, reach, x as f32, y as f32)?)))?;
        if zone != self.zone {
            self.zone = zone;
            self.show();
        }
        Some((self.spot().area?, side))
    }

    /// The same by keyboard.
    fn arrow(&mut self, x: i32, y: i32, size: bool) {
        if self.tool == 2 {
            let (dx, dy) = (x as f32 * 0.02, y as f32 * 0.02);
            self.change_spot("zone", |s| {
                if let Some([x, y, w, h]) = &mut s.area {
                    if size {
                        *w = (*w + dx).clamp(MIN_ZONE, 1.0 - *x);
                        *h = (*h + dy).clamp(MIN_ZONE, 1.0 - *y);
                    } else {
                        *x = (*x + dx).clamp(0.0, 1.0 - *w);
                        *y = (*y + dy).clamp(0.0, 1.0 - *h);
                    }
                }
            });
        } else {
            let to = |v: f64, by: i32| (v + f64::from(by) * 0.05).clamp(0.0, 1.0);
            self.change("focus", |w, _| {
                w.focus = (to(w.focus.0, x), to(w.focus.1, y))
            });
        }
    }

    fn add_zone(&mut self) {
        let seen = self.wall().visible(self.screen());
        // The middle of what is visible, until the user draws it.
        let area = [
            seen.x + seen.w / 4.0,
            seen.y + seen.h / 4.0,
            seen.w / 2.0,
            seen.h / 2.0,
        ];
        let area = Some(area.map(|v| v as f32));
        let count = self.wall().spots.len();
        if count >= MAX_ZONES {
            return;
        }
        self.tool = 2;
        if self.wall().spots[0].area.is_none() {
            self.zone = 0;
            self.change("add", |w, _| w.spots[0].area = area);
        } else {
            let spot = Spot {
                area,
                ..self.spot().clone()
            };
            self.zone = count;
            self.change("add", |w, _| w.spots.push(spot));
        }
    }

    fn remove_zone(&mut self) {
        let zone = self.zone;
        self.tool = 0;
        self.last.0 = "";
        if self.wall().spots.len() == 1 {
            self.change("remove", |w, _| w.spots[0].area = None);
        } else {
            self.zone = zone.min(self.wall().spots.len() - 2);
            self.change("remove", |w, _| {
                w.spots.remove(zone);
            });
        }
    }

    fn move_zone(&mut self, by: i32) {
        let (from, to) = (self.zone, self.zone.wrapping_add_signed(by as isize));
        if to < self.wall().spots.len() {
            self.zone = to;
            self.last.0 = "";
            self.change("move", |w, _| w.spots.swap(from, to));
        }
    }

    /// Converts what changed, then hands everything to the wallpaper process.
    /// Until the last conversion is done the desktop stays as it is.
    fn apply(&mut self) {
        if self.apply.is_some() || self.source().is_none() {
            return;
        }
        self.trouble = None;
        if let Some(i) = self
            .s
            .walls
            .iter()
            .position(|w| w.path.as_os_str().is_empty())
        {
            self.now = i;
            self.trouble = Some(format!("Screen {} has no picture yet. Choose one.", i + 1));
            return self.show();
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let mut jobs = Vec::new();
        let mut made = Vec::new();
        for (i, wall) in self.s.walls.iter().enumerate() {
            let from = self.origin(i);
            let old = self
                .s
                .shown
                .iter()
                .find(|m| m.from == from && m.file.is_file());
            made.push(old.cloned().unwrap_or_else(|| {
                let file = settings::home().join(format!("wall-{}-{stamp}.lpw", i + 1));
                let to = file.to_string_lossy().into_owned();
                let mut args = vec![
                    "convert".to_string(),
                    wall.path.to_string_lossy().into_owned(),
                    to,
                ];
                args.extend(wall.options(self.screens[i]));
                jobs.push((i + 1, args));
                Made { from, file }
            }));
        }
        let work = Arc::new(Work::default());
        if let Ok(mut state) = work.state.lock() {
            state.1 = "Converting".into();
        }
        (self.apply, self.tool) = (Some(work.clone()), 0);
        let (dim, screens) = (self.s.dim, self.screens.len());
        std::thread::spawn(move || {
            let result = std::fs::create_dir_all(settings::home())
                .map_err(|e| format!("The settings folder cannot be created: {e}"))
                .and_then(|()| convert(&work, &jobs, screens));
            later(move |app| app.converted(result, made, dim, work));
        });
        self.show();
    }

    fn converted(
        &mut self,
        result: std::result::Result<(), String>,
        made: Vec<Made>,
        dim: u32,
        work: Arc<Work>,
    ) {
        if work.ended.load(Relaxed) || result.is_err() {
            self.apply = None;
            self.motion.wait = None;
            self.trouble = result.err().filter(|_| !work.ended.load(Relaxed));
            clean(&self.s);
            return self.show();
        }
        let before = (std::mem::replace(&mut self.s.shown, made), self.s.shown_dim);
        self.s.shown_dim = dim;
        if let Err(e) = self.s.save() {
            (self.s.shown, self.s.shown_dim) = before;
            self.apply = None;
            self.motion.wait = None;
            self.trouble = Some(format!("The settings cannot be saved: {e}"));
            return self.show();
        }
        if let Ok(mut state) = work.state.lock() {
            *state = (1.0, "Putting it on the desktop".into());
        }
        std::thread::spawn(|| {
            let result = start();
            later(|app| {
                app.apply = None;
                if let Err(e) = result {
                    app.motion.wait = None;
                    app.trouble = Some(e);
                }
                clean(&app.s);
                app.show();
            });
        });
        self.show();
    }
}

fn convert(
    work: &Arc<Work>,
    jobs: &[(usize, Vec<String>)],
    screens: usize,
) -> std::result::Result<(), String> {
    for (n, (screen, args)) in jobs.iter().enumerate() {
        let say = |percent: f32| {
            if let Ok(mut state) = work.state.lock() {
                let which = if screens > 1 {
                    format!(" for screen {screen}")
                } else {
                    String::new()
                };
                *state = (
                    (n as f32 + percent / 100.0) / jobs.len() as f32,
                    format!("Converting{which}"),
                );
            }
        };
        say(0.0);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut child = program(&args)
            .and_then(|mut c| c.spawn())
            .map_err(|e| e.to_string())?;
        let (out, errors) = (child.stdout.take(), child.stderr.take());
        if let Ok(mut c) = work.child.lock() {
            *c = Some(child);
        }
        // Cancelled between two files.
        if work.ended.load(Relaxed) {
            work.cancel();
        }
        for line in out
            .into_iter()
            .flat_map(|o| BufReader::new(o).lines())
            .map_while(|l| l.ok())
        {
            if let Some(percent) = line.strip_suffix(" %").and_then(|p| p.parse().ok()) {
                say(percent);
            }
        }
        let text = reason(errors);
        let child = work.child.lock().ok().and_then(|mut c| c.take());
        let good = child.is_some_and(|mut c| c.wait().is_ok_and(|s| s.success()));
        if work.ended.load(Relaxed) {
            return Ok(());
        }
        if !good {
            return Err(text);
        }
    }
    Ok(())
}

/// Starts the wallpaper process and waits until it draws.
fn start() -> std::result::Result<(), String> {
    let mut child = program(&["start"])
        .and_then(|mut c| c.spawn())
        .map_err(|e| e.to_string())?;
    let (out, errors) = (child.stdout.take(), child.stderr.take());
    let mut lines = out
        .into_iter()
        .flat_map(|o| BufReader::new(o).lines())
        .map_while(|l| l.ok());
    match lines.find(|l| l.starts_with("ready") || l.starts_with("not ready")) {
        Some(line) if line.starts_with("ready") => Ok(()),
        Some(line) => Err(format!(
            "The wallpaper cannot be shown yet, it keeps trying. {line}"
        )),
        None => Err(reason(errors)),
    }
}

/// Removes converted wallpapers that are no longer on the desktop.
fn clean(s: &Settings) {
    for entry in std::fs::read_dir(settings::home())
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours =
            name.starts_with("wall-") && (name.ends_with(".lpw") || name.ends_with(".lpw.part"));
        if ours && !s.shown.iter().any(|m| m.file == entry.path()) {
            // Still open in the old wallpaper process: next time.
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Paints the newest state and the newest picture of the film, and skips what is
/// already out of date.
fn painter(inbox: mpsc::Receiver<Message>, ui: slint::Weak<Main>) {
    let mut job: Option<(Job, Brush)> = None;
    let mut film: Option<(u64, Arc<Points>)> = None;
    // The original changes only with the picture, the part and the size.
    let mut last: Option<(Arc<Points>, Crop, (usize, usize))> = None;
    while let Ok(first) = inbox.recv() {
        let mut new = None;
        for message in std::iter::once(first).chain(inbox.try_iter()) {
            match message {
                Message::Job(j) => new = Some(j),
                Message::Picture(number, points) => film = Some((number, points)),
            }
        }
        if let Some(new) = new {
            let old = job.take().map(|(_, brush)| brush);
            job = Brush::new(&new.source, &new.wall, new.screen, new.dim, new.size, old)
                .ok()
                .map(|brush| (new, brush));
        }
        let Some((job, brush)) = &mut job else {
            continue;
        };
        let points = match &film {
            Some((number, points)) if job.film == Some(*number) => points,
            _ => job.source.first(),
        };
        let (seen, small, size) = (job.wall.visible(job.screen), job.small, job.size);
        let mut original = None;
        if !last
            .as_ref()
            .is_some_and(|(p, c, n)| Arc::ptr_eq(p, points) && *c == seen && *n == small)
        {
            original = Some(points.original(seen, small));
            last = Some((points.clone(), seen, small));
        }
        let rgb = brush.draw(points);
        // Both at once, so that the window is painted once.
        let _ = ui.upgrade_in_event_loop(move |ui| {
            if let Some(original) = original {
                ui.set_original(image(&original, small));
            }
            ui.set_picture(image(&rgb, size));
        });
    }
}

fn image(rgb: &[u8], (w, h): (usize, usize)) -> slint::Image {
    let mut pixels = SharedPixelBuffer::<slint::Rgb8Pixel>::new(w as u32, h as u32);
    pixels.make_mut_bytes().copy_from_slice(rgb);
    slint::Image::from_rgb8(pixels)
}

/// Whether the user switched off "Animation effects" in Windows. Tests say so
/// with `LETTERPANE_STILL`.
fn wants_stillness() -> bool {
    let mut on = BOOL(1);
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    (asked.is_ok() && !on.as_bool()) || std::env::var_os("LETTERPANE_STILL").is_some()
}

/// Windows' own dialog, on its own thread so that the preview goes on.
fn choose_file() {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if OPEN.swap(true, Relaxed) {
        return;
    }
    let owner = unsafe { GetActiveWindow() }.0 as usize;
    std::thread::spawn(move || {
        let path = unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let path = (|| {
                let dialog: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: w!("Pictures and videos"),
                    pszSpec: w!("*.jpg;*.jpeg;*.png;*.mp4"),
                }])?;
                dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
                dialog.Show((owner != 0).then_some(HWND(owner as _)))?;
                let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = PathBuf::from(name.to_string().unwrap_or_default());
                CoTaskMemFree(Some(name.0.cast()));
                windows::core::Result::Ok(path)
            })();
            CoUninitialize();
            path
        };
        OPEN.store(false, Relaxed);
        // An error here means the user pressed Cancel.
        if let Ok(path) = path {
            later(|app| app.open(path));
        }
    });
}

/// False if the window is already open; that one comes to the front.
fn only_one() -> bool {
    unsafe {
        // Never closed: held until the program ends.
        let _ = CreateMutexW(
            None,
            false,
            settings::lane(
                w!("Local\\LetterpaneSettings"),
                w!("Local\\LetterpaneSettingsTest"),
            ),
        );
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return true;
        }
        if let Ok(other) = FindWindowW(None, w!("Letterpane")) {
            if IsIconic(other).as_bool() {
                let _ = ShowWindow(other, SW_RESTORE);
            }
            let _ = SetForegroundWindow(other);
        }
        false
    }
}

pub fn run() -> Result<()> {
    if !only_one() {
        return Ok(());
    }
    desktop::real_pixels()?;
    let screens = desktop::screen_sizes();
    if screens.is_empty() {
        return Err("No screen.".into());
    }
    autostart::refresh();
    let mut s = Settings::load();
    let model = s.walls.first().cloned().unwrap_or_default();
    s.walls.resize(screens.len(), model);
    clean(&s);
    let still = wants_stillness();
    let curtain = (!still).then_some(Curtain {
        brief: s.opened,
        since: None,
        opening: None,
    });
    if curtain.is_some() && !s.opened {
        // Written now, so that it plays once even if the program is ended.
        s.opened = true;
        let _ = s.save();
    }

    let ui = Main::new()?;
    ui.set_curtain(image(&settings::BACKGROUND, (1, 1)));
    ui.set_covered(curtain.is_some());
    let (jobs, inbox) = mpsc::channel::<Message>();
    let weak = ui.as_weak();
    std::thread::spawn(move || painter(inbox, weak));
    let zones = Rc::new(VecModel::default());
    ui.set_zones(zones.clone().into());
    let names = screens
        .iter()
        .enumerate()
        .map(|(i, s)| format!("{}  {} × {}", i + 1, s.0, s.1).into());
    ui.set_screens(list(names.collect::<Vec<SharedString>>()));
    ui.set_accents(list(ACCENTS.map(|a| slint_color(a.1))));
    ui.set_accent_names(list(ACCENTS.map(|a| a.0.into())));
    ui.set_themes(list(THEMES.map(|a| slint_color(a.1))));
    ui.set_theme_names(list(THEMES.map(|a| a.0.into())));

    APP.set(Some(App {
        ui: ui.as_weak(),
        s,
        screens,
        now: 0,
        zone: 0,
        tool: 0,
        grab: None,
        sources: Vec::new(),
        reading: None,
        past: Vec::new(),
        last: ("", Instant::now()),
        jobs,
        live: !still,
        film: None,
        films: 0,
        front: false,
        apply: None,
        trouble: None,
        zones,
        autostart: autostart::is_on(),
        motion: Motion {
            timer: slint::Timer::default(),
            still,
            curtain,
            wait: None,
        },
    }));
    connect(&ui);
    with(App::load);
    // Never larger than the screen it opens on.
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let most = [SM_CXFULLSCREEN, SM_CYFULLSCREEN]
        .map(|m| unsafe { GetSystemMetrics(m) } as f32 / scale - 40.0);
    ui.window().set_size(slint::LogicalSize::new(
        most[0].min(1180.0),
        most[1].min(800.0),
    ));
    ui.run()?;

    // Closing keeps the wallpaper and what was adjusted, applied or not.
    if let Some(app) = APP.take() {
        if let Some(work) = &app.apply {
            work.cancel();
        }
        app.s.save()?;
    }
    Ok(())
}

fn connect(ui: &Main) {
    ui.window().on_winit_window_event(|_, event| {
        // Any key, click or file ends the opening and the end of a wait. A click on the
        // opening does nothing else, as nobody could see what is below it.
        let mut lifted = false;
        match event {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => with(|a| lifted = a.lift()),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                with(|a| {
                    a.lift();
                });
            }
            WindowEvent::HoveredFile(_) => with(|a| {
                a.lift();
            }),
            _ => {}
        }
        if lifted {
            return EventResult::PreventDefault;
        }
        match event {
            WindowEvent::Focused(front) => {
                with(|a| {
                    a.front = *front;
                    a.play();
                });
                return EventResult::Propagate;
            }
            WindowEvent::HoveredFile(_) => with(|a| a.dropping(true)),
            WindowEvent::HoveredFileCancelled => with(|a| a.dropping(false)),
            WindowEvent::DroppedFile(path) => with(|a| {
                a.dropping(false);
                a.open(path.clone());
            }),
            _ => return EventResult::Propagate,
        }
        EventResult::PreventDefault
    });
    ui.on_open(choose_file);
    ui.on_resized(|| with(App::show));
    ui.on_go_screen(|i| {
        with(|a| {
            if (i as usize) < a.screens.len() {
                (a.now, a.zone, a.tool, a.trouble) = (i as usize, 0, 0, None);
                a.load();
            }
        })
    });
    ui.on_set_same(|| {
        with(|a| {
            a.remember("same");
            a.s.same = !a.s.same;
            a.spread();
            a.load();
        })
    });
    ui.on_set_letters(|i| {
        with(|a| {
            a.change("letters", |w, _| {
                w.set = Set::from_number(i as u8).unwrap_or(w.set)
            })
        })
    });
    ui.on_set_size(|i| {
        with(|a| {
            a.change("size", |w, _| {
                w.size = (i.max(0) as usize).min(CELLS.len() - 1)
            })
        })
    });
    ui.on_set_mode(|i| {
        with(|a| {
            a.tool = 0;
            a.change("mode", |w, _| {
                w.mode = [Mode::Plain, Mode::Original, Mode::Selective][i.clamp(0, 2) as usize];
            });
        })
    });
    ui.on_set_contrast(|v| with(|a| a.change("contrast", |w, _| w.contrast = v / 100.0)));
    ui.on_set_dim(|v| with(|a| a.change("dim", |_, dim| *dim = v as u32)));
    ui.on_set_speed(|i| with(|a| a.change("speed", |w, _| w.fps = if i == 0 { 15 } else { 10 })));
    ui.on_set_live(|| {
        with(|a| {
            a.live = !a.live;
            a.show();
        })
    });
    ui.on_set_start(|v| {
        with(|a| {
            // The old picture stays until the hand lets go.
            a.remember("start");
            let Some(ui) = a.ui.upgrade() else { return };
            ui.set_begin(v);
            let length = a.source().map_or(0.0, |s| s.length);
            ui.set_start_text(format!("{} of {}", time(v.into()), time(length)).into());
        })
    });
    ui.on_start_done(|| {
        with(|a| {
            let Some(ui) = a.ui.upgrade() else { return };
            a.s.walls[a.now].start = f64::from(ui.get_begin().round());
            a.spread();
            a.load();
        })
    });
    ui.on_set_tool(|t| {
        with(|a| {
            a.tool = t;
            a.show();
        })
    });
    ui.on_pointer(|kind, x, y| with(|a| a.pointer(kind, x.into(), y.into())));
    // Which part of the zone is below the pointer, for its shape: 0 is none, then
    // from the upper left corner downwards.
    ui.on_hold(|frame, w, h, x, y| {
        let side = hold(&frame, (REACH / w, REACH / h), x, y);
        side.map_or(0, |[x, y]| 5 + 3 * x + y)
    });
    ui.on_arrow(|x, y, size| with(|a| a.arrow(x, y, size)));
    ui.on_set_pick(|t| {
        let color = typed(&t);
        if let Some(c) = color {
            with(|a| {
                if a.spot().pick != c {
                    a.change_spot("pick", |s| repick(s, c));
                }
            });
        }
        color.is_some()
    });
    let accent = |c: Rgb| {
        with(|a| {
            if a.accent() != c {
                a.change_spot("accent", |s| s.accent = c);
            }
        })
    };
    ui.on_set_accent(move |c| accent([c.red(), c.green(), c.blue()]));
    ui.on_type_accent(move |t| {
        let color = typed(&t);
        color.into_iter().for_each(accent);
        color.is_some()
    });
    ui.on_set_tolerance(|v| {
        with(|a| a.change_spot("tolerance", |s| s.tolerance = v / 100.0 * MOST_TOLERANCE))
    });
    ui.on_set_all(|| with(|a| a.change_spot("all", |s| s.all = !s.all)));
    ui.on_go_zone(|i| {
        with(|a| {
            (a.zone, a.tool) = (i as usize, 0);
            a.show();
        })
    });
    ui.on_add_zone(|| with(App::add_zone));
    ui.on_remove_zone(|| with(App::remove_zone));
    ui.on_move_zone(|by| with(|a| a.move_zone(by)));
    ui.on_set_theme(|c| {
        with(|a| {
            let rgb = [c.red(), c.green(), c.blue()];
            a.s.theme = THEMES.iter().position(|t| t.1 == rgb).unwrap_or(0);
            a.show();
        })
    });
    ui.on_set_autostart(|| {
        with(|a| {
            match autostart::set(!a.autostart) {
                Ok(()) => a.autostart = !a.autostart,
                Err(e) => a.trouble = Some(format!("Windows did not allow the change: {e}")),
            }
            a.show();
        })
    });
    ui.on_apply(|| with(App::apply));
    ui.on_undo(|| with(App::undo));
    ui.on_cancel(|| {
        with(|a| {
            if let Some(work) = &a.apply {
                work.cancel();
            }
        })
    });
}

impl App {
    fn dropping(&mut self, on: bool) {
        if let Some(ui) = self.ui.upgrade() {
            ui.set_dropping(on);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_colors_are_readable() {
        let light = |c: Rgb| {
            let [r, g, b] = c.map(|v| {
                let v = f64::from(v) / 255.0;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        for (name, c) in THEMES {
            let ratio = (light(c) + 0.05) / (light([0x0B; 3]) + 0.05);
            assert!(ratio >= 4.5, "{name}: {ratio}");
        }
    }

    #[test]
    fn short_waits_show_nothing_and_long_ones_do_not_flicker() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut quick = Wait::new(start, false);
        assert!(quick.step(at(290), Some(None)) && quick.shown.is_none());
        assert!(!quick.step(at(299), None));
        let mut slow = Wait::new(start, false);
        assert!(slow.step(at(310), Some(Some(0.5))) && slow.shown.is_some());
        assert_eq!(slow.share, Some(0.5));
        // Follows, but never says more than is true.
        assert!(slow.step(at(320), Some(Some(0.8))));
        assert!(slow.share.is_some_and(|s| s > 0.5 && s < 0.8));
        for ms in 0..30 {
            slow.step(at(330 + ms), Some(Some(1.0)));
        }
        assert_eq!(slow.share, Some(1.0));
        assert!(slow.step(at(360), None) && slow.leaving(at(700)).is_none());
        assert!(slow.leaving(at(720)).is_some() && slow.step(at(1000), None));
        assert!(!slow.step(at(1011), None));
        slow.still = true;
        assert!(slow.step(at(700), None) && !slow.step(at(711), None));
        // The word: only after long work whose share was known.
        for (share, end) in [(None, 5500), (Some(1.0), 7300)] {
            let mut long = Wait::new(start, false);
            long.step(at(400), Some(share));
            assert!(long.step(at(5000), None));
            assert_eq!(long.worded(), share.is_some());
            assert!(long.step(at(end - 10), None) && !long.step(at(end + 10), None));
        }
    }

    #[test]
    fn a_zone_is_moved_by_its_middle_and_sized_by_its_sides() {
        let frame = |x, y, w, h| Frame { x, y, w, h };
        let zone = frame(0.2, 0.2, 0.4, 0.4);
        let at = |x, y| hold(&zone, (0.02, 0.02), x, y);
        assert_eq!(at(0.4, 0.4), Some([0, 0]));
        assert_eq!(at(0.19, 0.4), Some([-1, 0]));
        assert_eq!(at(0.61, 0.59), Some([1, 1]));
        assert_eq!(at(0.4, 0.1), None);
        // A tiny one can still be moved, one over everything leaves the picture free.
        let tiny = frame(0.5, 0.5, 0.02, 0.02);
        assert_eq!(hold(&tiny, (0.02, 0.02), 0.51, 0.51), Some([0, 0]));
        let whole = frame(-0.5, 0.0, 2.0, 1.0);
        assert_eq!(hold(&whole, (0.02, 0.02), 0.5, 0.5), None);

        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() + (a.1 - b.1).abs() < 1e-5;
        assert!(near(drag(0.2, 0.4, 0, 0.1), (0.3, 0.4)));
        assert!(near(drag(0.2, 0.4, 0, 0.9), (0.6, 0.4)));
        assert!(near(drag(0.2, 0.4, -1, 0.1), (0.3, 0.3)));
        assert!(near(drag(0.2, 0.4, -1, 0.9), (0.6 - MIN_ZONE, MIN_ZONE)));
        assert!(near(drag(0.2, 0.4, 1, 0.9), (0.2, 0.8)));
        assert!(near(drag(0.2, 0.4, 1, -0.9), (0.2, MIN_ZONE)));
    }

    #[test]
    fn a_picked_color_that_is_kept_follows_the_next_pick() {
        let mut spot = Spot::default();
        repick(&mut spot, [1, 2, 3]);
        assert_eq!((spot.pick, spot.accent), ([1, 2, 3], RED));
        spot.accent = spot.pick;
        repick(&mut spot, [4, 5, 6]);
        assert_eq!((spot.pick, spot.accent), ([4, 5, 6], [4, 5, 6]));
    }

    #[test]
    fn typed_colors() {
        assert_eq!(typed(" #f0384f "), Some(RED));
        assert_eq!(typed("F0384"), None);
        assert_eq!(typed("+12345"), None);
        assert_eq!(time(125.9), "2:05");
    }
}
