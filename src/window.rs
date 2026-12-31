//! The settings window: choose a file, adjust, apply. Files are opened only by
//! other processes (`look` and `convert`); this one paints the preview.

use crate::colors::{self, Paper};
use crate::glyphs::Set;
use crate::letters::Rgb;
use crate::play::Result;
use crate::preview::{self, Brush, Points, Source};
use crate::settings::{
    self, CELLS, MAX_ZONES, MOST_SECTION, MOST_TOLERANCE, MOST_ZOOM, Made, Mode, RED, SECTION,
    Settings, Spot, Wall,
};
use crate::shrink::Crop;
use crate::tiles::{self, Opening, Place};
use crate::update::{self, Version};
use crate::{autostart, desktop, play};
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key as Pressed, NamedKey};
use slint::winit_030::winit::window::Theme;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{Color, ComponentHandle, Model, ModelRc, SharedPixelBuffer, SharedString, VecModel};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CreateMutexW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

#[allow(clippy::all)]
mod ui {
    slint::include_modules!();
}
use ui::{Board, Frame, Ink, Main, Seen};

const ACCENTS: [(&str, Rgb); 5] = [
    ("Red", RED),
    ("Orange", [0xFF, 0x9A, 0x3C]),
    ("Green", [0x3F, 0xCF, 0x7F]),
    ("Blue", [0x3C, 0x7D, 0xFF]),
    ("Violet", [0xA6, 0x6C, 0xFF]),
];
const HOME_PAGE: PCWSTR = w!("https://github.com/kazei1211/lettermural");
/// Pictures in the timeline.
const THUMBS: usize = 12;
/// Seconds of the shortest part of a video that can be chosen.
const LEAST_SECTION: f64 = 1.0;
/// Pixels between the screens when all are shown.
const BETWEEN: f32 = 8.0;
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

/// What was read: the file, and start and length of the part that plays.
type Key = (PathBuf, u64, u64);

struct Job {
    source: Arc<Source>,
    wall: Wall,
    screen: (usize, usize),
    dim: u32,
    size: (usize, usize),
    /// Size of the original beside it; none if all screens are shown.
    small: Option<(usize, usize)>,
    /// The film whose pictures are shown, if one plays or played.
    film: Option<u64>,
}

/// What the painting thread gets.
enum Message {
    /// One for the chosen screen, or one for each.
    Jobs(Vec<Option<Job>>),
    /// With the number of the film and the time in the video.
    Picture(u64, f64, Arc<Points>),
}

/// The video of the preview, read by its own limited process, which waits as long as
/// it is asked for nothing.
struct Film {
    number: u64,
    path: PathBuf,
    say: mpsc::Sender<String>,
    /// The last thing it was asked for.
    said: String,
    reel: Arc<Reel>,
}

#[derive(Default)]
struct Reel {
    child: Mutex<Option<Child>>,
    /// The picture that is seen, to pick colors from.
    seen: Mutex<Option<Arc<Points>>>,
}

impl Film {
    fn new(number: u64, path: PathBuf, jobs: mpsc::Sender<Message>) -> Self {
        let reel = Arc::new(Reel::default());
        let (say, wishes) = mpsc::channel();
        let (its, from) = (reel.clone(), path.clone());
        // A film that cannot be read leaves the still picture.
        std::thread::spawn(move || its.play(number, &from, wishes, &jobs));
        Self {
            number,
            path,
            say,
            said: "stop".into(),
            reel,
        }
    }

    fn ask(&mut self, wish: String) {
        if wish != self.said {
            let _ = self.say.send(wish.clone());
            self.said = wish;
        }
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        // Not started yet: it ends by itself, as nobody can ask it any more.
        self.reel.kill();
    }
}

impl Reel {
    fn kill(&self) {
        if let Some(mut child) = self.child.lock().ok().and_then(|mut c| c.take()) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn play(
        &self,
        number: u64,
        path: &Path,
        wishes: mpsc::Receiver<String>,
        jobs: &mpsc::Sender<Message>,
    ) -> Option<()> {
        let first = wishes.recv().ok()?;
        let mut child = program(&["film", &path.to_string_lossy()])
            .ok()?
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (mut out, mut asks) = (child.stdout.take()?, child.stdin.take()?);
        *self.child.lock().ok()? = Some(child);
        std::thread::spawn(move || {
            for wish in std::iter::once(first).chain(wishes) {
                if writeln!(asks, "{wish}").is_err() {
                    break;
                }
            }
        });
        let size = preview::receive_size(&mut out);
        while let Some(size) = size
            && let Some((time, points)) = preview::receive_picture(&mut out, size)
        {
            let points = Arc::new(points);
            *self.seen.lock().ok()? = Some(points.clone());
            if jobs.send(Message::Picture(number, time, points)).is_err() {
                break;
            }
        }
        self.kill();
        None
    }
}

/// Small pictures of the whole video for the timeline.
fn strip(number: u64, path: &Path) -> Option<()> {
    let args = ["strip", &path.to_string_lossy(), &THUMBS.to_string()];
    let mut child = program(&args).ok()?.stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let size = preview::receive_size(&mut out);
    let mut at = 0;
    while let Some(size) = size
        && let Some((_, points)) = preview::receive_picture(&mut out, size)
    {
        let whole = Crop {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        };
        let rgb = points.original(whole, size);
        later(move |app| {
            if app.film.as_ref().is_some_and(|f| f.number == number) && at < THUMBS {
                app.thumbs.set_row_data(at, image(&rgb, size));
            }
        });
        at += 1;
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// What of the section is moved.
#[derive(Clone, Copy, PartialEq)]
enum Cut {
    Start,
    End,
    Both,
}

/// The section after one of its ends, or all of it, was moved to a time. An end that
/// meets the other one pushes the section along.
fn cut(what: Cut, time: f64, (from, to): (f64, f64), length: f64) -> (f64, f64) {
    let (long, least) = (to - from, LEAST_SECTION.min(length));
    let last = length - least;
    let time = (time * 10.0).round() / 10.0;
    match what {
        Cut::Both => {
            let from = time.clamp(0.0, (length - long).max(0.0));
            (from, from + long)
        }
        Cut::Start => {
            let from = time.clamp(0.0, last);
            let to = if from > to - least {
                (from + long).min(length)
            } else {
                to.min(from + MOST_SECTION)
            };
            (from, to)
        }
        Cut::End => {
            let to = time.clamp(least, length);
            let from = if to < from + least {
                (to - long).max(0.0)
            } else {
                from.max(to - MOST_SECTION)
            };
            (from, to)
        }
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

/// The place of the logo at the top of the window, in real pixels.
fn logo_spot(scale: f32) -> Place {
    Place {
        x: (32.0 * scale).round(),
        y: (18.0 * scale).round(),
        cell: (2.0 * scale).round(),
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
    /// Reduced, see `stands`.
    still: bool,
    curtain: Option<Curtain>,
    wait: Option<Wait>,
}

struct App {
    ui: slint::Weak<Main>,
    s: Settings,
    screens: Vec<(usize, usize)>,
    /// Where they lie on the desktop: left, top.
    places: Vec<(i32, i32)>,
    /// All of them are shown instead of the one with the number `now`.
    overview: bool,
    boards: Rc<VecModel<Board>>,
    paper: Paper,
    /// The scaling the logo is drawn for.
    logo_scale: f32,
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
    /// The video of the preview, and how many there were.
    film: Option<Film>,
    films: u64,
    thumbs: Rc<VecModel<slint::Image>>,
    /// Seconds: the preview stands here instead of playing the section.
    hold: Option<f64>,
    /// Whether the window is in front; behind others nothing plays.
    front: bool,
    apply: Option<Arc<Work>>,
    trouble: Option<String>,
    news: News,
    zones: Rc<VecModel<Frame>>,
    autostart: bool,
    motion: Motion,
}

/// The search for a newer version, and getting it.
#[derive(Default)]
struct News {
    work: Option<Arc<Work>>,
    found: Option<Version>,
    /// The new program is in place; it starts when this window is closed.
    ready: bool,
}

/// A running conversion or download.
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

fn read(path: &Path, start: f64, long: f64) -> std::result::Result<Source, String> {
    let name = path.to_string_lossy();
    let mut child = program(&["look", &name, &start.to_string(), &long.to_string()])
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

fn key(wall: &Wall) -> Key {
    (wall.path.clone(), wall.start.to_bits(), wall.long.to_bits())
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

    fn read_already(&self, i: usize) -> bool {
        let key = key(&self.s.walls[i]);
        self.sources.iter().any(|(k, _)| *k == key)
    }

    /// The file of a screen. Another part of the same video will do until the right one
    /// was read.
    fn source_of(&self, i: usize) -> Option<Arc<Source>> {
        let key = key(&self.s.walls[i]);
        let exact = self.sources.iter().find(|(k, _)| *k == key);
        let near = || self.sources.iter().rfind(|(k, _)| k.0 == key.0);
        exact.or_else(near).map(|(_, s)| s.clone())
    }

    fn source(&self) -> Option<Arc<Source>> {
        self.source_of(self.now)
    }

    /// Reading something the user waits for, not only another part of the same video.
    fn waits(&self) -> bool {
        let path = &self.wall().path;
        self.reading
            .as_ref()
            .is_some_and(|k| k.0 != *path || self.source().is_none())
    }

    /// The part of the video that plays, from and to, and the length of the video.
    fn section(&self) -> ((f64, f64), f64) {
        let length = self.source().map_or(0.0, |s| s.length);
        let from = self.wall().start.min((length - 0.1).max(0.0));
        ((from, (from + self.wall().long).min(length)), length)
    }

    fn live(&self) -> bool {
        self.s.config.live.unwrap_or(!self.motion.still)
    }

    /// The hand moves the section. The film follows it, the rest when it lets go.
    fn cut(&mut self, what: Cut, time: f64) {
        let (section, length) = self.section();
        if length == 0.0 {
            return;
        }
        self.remember("section");
        let (from, to) = cut(what, time, section, length);
        let wall = &mut self.s.walls[self.now];
        (wall.start, wall.long) = (from, to - from);
        self.stand(if what == Cut::End { to } else { from });
        self.show();
    }

    fn stand(&mut self, at: f64) {
        self.hold = Some(at);
        if let Some(ui) = self.ui.upgrade() {
            ui.set_at(at as f32);
        }
    }

    /// The hand let go of the timeline.
    fn cut_done(&mut self) {
        let ((from, to), _) = self.section();
        let inside = |t| (from..=to).contains(&t);
        // Looking outside of the section stands there until it is played again.
        if self.live() && self.hold.is_some_and(inside) {
            self.hold = None;
        }
        self.spread();
        self.load();
    }

    /// The whole video, or the usual section if it is chosen already.
    fn full(&mut self) {
        self.remember("full");
        let length = self.section().1;
        let whole = self.is_full();
        let wall = &mut self.s.walls[self.now];
        wall.start = 0.0;
        wall.long = if whole {
            SECTION
        } else {
            length.clamp(SECTION, MOST_SECTION)
        };
        self.hold = None;
        self.cut_done();
    }

    fn is_full(&self) -> bool {
        let ((from, to), length) = self.section();
        from == 0.0 && to >= length.min(MOST_SECTION)
    }

    /// Closer or further away; the place below the pointer stays there.
    fn zoom(&mut self, by: f64, x: f64, y: f64) {
        let zoom = self.wall().zoom * by;
        let zoom = if zoom < 1.02 {
            1.0
        } else {
            zoom.min(MOST_ZOOM)
        };
        if zoom == self.wall().zoom || self.source().is_none() || self.blank() {
            return;
        }
        let screen = self.screen();
        self.change("zoom", |w, _| {
            let old = w.visible(screen);
            w.zoom = zoom;
            let new = w.visible(screen);
            let to = |focus: f64, from: f64, old: f64, new: f64, at: f64| {
                if new > 0.999 {
                    focus
                } else {
                    ((from + at * (old - new)) / (1.0 - new)).clamp(0.0, 1.0)
                }
            };
            w.focus = (
                to(w.focus.0, old.x, old.w, new.w, x),
                to(w.focus.1, old.y, old.h, new.h, y),
            );
        });
    }

    /// The look of a new wallpaper for the same files.
    fn fresh(&self) -> (Vec<Wall>, u32) {
        let new = |w: &Wall| Wall {
            on: w.on,
            path: w.path.clone(),
            shape: w.shape,
            spots: vec![Spot {
                pick: w.spots[0].pick,
                ..Default::default()
            }],
            ..Default::default()
        };
        (
            self.s.walls.iter().map(new).collect(),
            Settings::default().dim,
        )
    }

    fn reset(&mut self) {
        self.last.0 = "";
        self.remember("reset");
        (self.s.walls, self.s.dim) = self.fresh();
        (self.zone, self.tool, self.hold) = (0, 0, None);
        self.load();
    }

    /// Takes over what was chosen for the window itself.
    fn dress(&mut self) {
        let config = &self.s.config;
        self.motion.still = stands(config.motion);
        let light = match config.paper {
            2 => windows_is_light(),
            paper => paper == 1,
        };
        self.paper = colors::paper(config.theme, light);
        let Some(ui) = self.ui.upgrade() else { return };
        let (p, ink) = (&self.paper, ui.global::<Ink>());
        ink.set_light(light);
        ink.set_accent(slint_color(p.ink));
        ink.set_bg(slint_color(p.back));
        ink.set_surface(slint_color(p.surface));
        ink.set_text(slint_color(p.tones[0]));
        ink.set_muted(slint_color(p.muted));
        ink.set_edge(slint_color(p.tones[5]));
        ink.set_divider(slint_color(p.divider));
        ink.set_hover(slint_color(p.hover));
        ink.set_danger(slint_color(p.danger));
        ui.set_themes(list(
            (0..colors::PRESETS.len()).map(|i| slint_color(colors::paper(i, light).ink)),
        ));
        ui.window().with_winit_window(|w| {
            w.set_theme(Some(if light { Theme::Light } else { Theme::Dark }));
        });
    }

    /// Whole pixels at every scaling, and the opening ends on the same ones.
    fn show_logo(&mut self, ui: &Main) {
        let scale = ui.window().scale_factor();
        self.logo_scale = scale;
        let spot = logo_spot(scale);
        ui.set_logo(tiles::logo(spot.cell as i32, &self.paper));
        ui.set_logo_x(spot.x / scale);
        ui.set_logo_y(spot.y / scale);
        ui.set_logo_cell(spot.cell / scale);
    }

    /// The scaling is known only once the window is on a screen, and may change.
    fn fit_logo(&mut self) {
        if let Some(ui) = self.ui.upgrade()
            && ui.window().scale_factor() != self.logo_scale
        {
            self.show_logo(&ui);
        }
    }

    fn configure(&mut self, f: impl FnOnce(&mut settings::Config)) {
        f(&mut self.s.config);
        self.dress();
        self.show();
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
                let (on, focus, zoom) = (wall.on, wall.focus, wall.zoom);
                *wall = Wall {
                    on,
                    focus,
                    zoom,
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
            // What is on the desktop and how the window looks is not undone.
            let (shown, shown_dim) = (self.s.shown.clone(), self.s.shown_dim);
            self.s = Settings {
                config: self.s.config.clone(),
                shown,
                shown_dim,
                ..old
            };
            (self.last.0, self.tool, self.trouble, self.hold) = ("", 0, None, None);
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
        self.start_reading((path, 0f64.to_bits(), SECTION.to_bits()), true);
        self.show();
    }

    /// Reads the files that are shown if that has not happened yet, one by one.
    fn load(&mut self) {
        let others = 0..if self.overview { self.screens.len() } else { 0 };
        let missing = std::iter::once(self.now).chain(others).find(|i| {
            let wall = &self.s.walls[*i];
            let seen = wall.on || *i == self.now;
            seen && !wall.path.as_os_str().is_empty() && !self.read_already(*i)
        });
        match missing.map(|i| key(&self.s.walls[i])) {
            Some(key) if self.reading.as_ref() == Some(&key) => {}
            Some(key) => self.start_reading(key, false),
            None => self.reading = None,
        }
        self.show();
    }

    fn start_reading(&mut self, key: Key, new: bool) {
        self.reading = Some(key.clone());
        std::thread::spawn(move || {
            let path = &key.0;
            let result = if path.is_file() {
                read(path, f64::from_bits(key.1), f64::from_bits(key.2))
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
                if self.sources.len() > self.screens.len().max(3) {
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
                    (wall.path, wall.start, wall.long) = (key.0.clone(), 0.0, SECTION);
                    (wall.focus, wall.zoom) = ((0.5, 0.5), 1.0);
                    wall.spots = vec![spot];
                    (self.zone, self.tool, self.hold) = (0, 0, None);
                    if self.s.same {
                        let walls = self.s.walls.iter_mut();
                        walls.for_each(|w| (w.focus, w.zoom) = ((0.5, 0.5), 1.0));
                    }
                }
                let walls = self.s.walls.iter_mut();
                walls
                    .filter(|w| w.path == key.0)
                    .for_each(|w| w.shape = shape);
                if new {
                    self.spread();
                }
                return self.load();
            }
        }
        self.show();
    }

    /// Starts or ends the film and tells it what to show, whatever fits now.
    fn play(&mut self) {
        let video = self.source().is_some_and(|s| s.length > 0.0);
        let path = video.then(|| self.wall().path.clone());
        let ((from, to), _) = self.section();
        if self.film.as_ref().map(|f| &f.path) != path.as_ref() {
            self.film = None;
            if let Some(path) = path {
                self.films += 1;
                let number = self.films;
                self.film = Some(Film::new(number, path.clone(), self.jobs.clone()));
                self.thumbs.set_vec(vec![slint::Image::default(); THUMBS]);
                std::thread::spawn(move || strip(number, &path));
                if let Some(ui) = self.ui.upgrade() {
                    ui.set_at(self.hold.unwrap_or(from) as f32);
                }
            }
        }
        // Stands still for a hand that picks a color, and does not compete with
        // the conversion.
        let on = self.front && self.tool != 1 && self.apply.is_none() && !self.waits();
        let wish = match self.hold {
            Some(at) => format!("at {at}"),
            None if on && self.live() => format!("play {from} {to} {}", self.wall().fps),
            None => "stop".into(),
        };
        if let Some(film) = &mut self.film {
            film.ask(wish);
        }
    }

    /// The picture that is seen: of the film, or the still one.
    fn points(&self) -> Option<Arc<Points>> {
        let film = self.film.as_ref();
        film.and_then(|f| f.reel.seen.lock().ok()?.clone())
            .or_else(|| self.source().map(|s| s.first().clone()))
    }

    /// Everything the window shows, from what is known.
    fn show(&mut self) {
        self.play();
        let Some(ui) = self.ui.upgrade() else { return };
        self.show_logo(&ui);
        let (source, wall) = (self.source(), self.wall());
        let selective = wall.mode == Mode::Selective;
        ui.set_screen(if self.overview {
            self.screens.len()
        } else {
            self.now
        } as i32);
        ui.set_overview(self.overview);
        ui.set_now(self.now as i32);
        ui.set_used(wall.on);
        ui.set_same(self.s.same);
        ui.set_loaded(source.is_some());
        ui.set_loading(self.waits());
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
        // Its place is kept while a video is read, so that nothing jumps.
        let comes = |k: &Key| {
            k.0.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("mp4"))
        };
        ui.set_video(length > 0.0 || (self.waits() && self.reading.as_ref().is_some_and(comes)));
        ui.set_playing(self.live() && self.hold.is_none());
        ui.set_held(self.hold.is_some());
        let ((from, to), _) = self.section();
        ui.set_length(length as f32);
        ui.set_from(from as f32);
        ui.set_to(to as f32);
        ui.set_full(self.is_full());
        let times = [to - from, from, to, length].map(time);
        let [long, from, to, length] = times;
        ui.set_section(format!("{from} to {to}, {long} of {length}").into());
        ui.set_zoom_percent((wall.zoom * 100.0).round() as i32);
        let (walls, dim) = self.fresh();
        ui.set_can_reset(walls != self.s.walls || dim != self.s.dim);
        let config = &self.s.config;
        ui.set_theme(config.theme as i32);
        ui.set_paper(config.paper as i32);
        ui.set_opening(config.opening as i32);
        ui.set_motion(config.motion as i32);
        ui.set_live(self.live());
        ui.set_tool(self.tool);
        let spot = self.spot();
        ui.set_pick(slint_color(spot.pick));
        ui.set_pick_hex(hex(spot.pick));
        ui.set_accent(slint_color(spot.accent));
        ui.set_accent_hex(hex(spot.accent));
        ui.set_tolerance(spot.tolerance / MOST_TOLERANCE * 100.0);
        ui.set_all(spot.all);
        ui.set_zone(self.zone as i32);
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
        } else if !wall.on {
            let n = self.now + 1;
            if self.is_shown() {
                format!("Screen {n} is off. You see what is behind Lettermural there.")
            } else {
                format!("Not on your desktop yet. Screen {n} will be off.")
            }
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
            let jobs = if self.overview {
                self.lay_out(&ui, scale)
            } else {
                let (size, small, below) =
                    preview::arrange(self.screen(), (space[0], space[1]), scale);
                ui.set_picture_w(size.0 as f32 / scale);
                ui.set_picture_h(size.1 as f32 / scale);
                ui.set_original_w(small.0 as f32 / scale);
                ui.set_original_h(small.1 as f32 / scale);
                ui.set_original_below(below);
                vec![self.job(self.now, size, Some(small))]
            };
            let _ = self.jobs.send(Message::Jobs(jobs));
        }
    }

    fn job(&self, i: usize, size: (usize, usize), small: Option<(usize, usize)>) -> Option<Job> {
        let wall = self.s.walls[i].clone();
        // On another screen the same video may show another part.
        let film = self
            .film
            .as_ref()
            .filter(|_| key(&wall) == key(self.wall()));
        Some(Job {
            source: self.source_of(i)?,
            wall,
            screen: self.screens[i],
            dim: self.s.dim,
            size,
            small,
            film: film.map(|f| f.number),
        })
    }

    /// All screens as they lie on the desktop.
    fn lay_out(&self, ui: &Main, scale: f32) -> Vec<Option<Job>> {
        let spots = arrangement(
            &self.places,
            &self.screens,
            (ui.get_space_w(), ui.get_space_h()),
        );
        let mut jobs = Vec::new();
        for (i, [x, y, w, h]) in spots.into_iter().enumerate() {
            let size = [w, h].map(|v| ((v * scale) as usize).max(1));
            let on = self.s.walls[i].on;
            let job = self.job(i, (size[0], size[1]), None).filter(|_| on);
            let (a, b) = self.screens[i];
            let board = Board {
                x,
                y,
                w,
                h,
                name: format!("{}  {a} × {b}", i + 1).into(),
                on: i == self.now,
                off: !on,
                filled: job.is_some(),
                picture: self.boards.row_data(i).unwrap_or_default().picture,
            };
            if i < self.boards.row_count() {
                self.boards.set_row_data(i, board);
            } else {
                self.boards.push(board);
            }
            jobs.push(job);
        }
        // The block for waiting lies over the middle of everything.
        ui.set_picture_w(ui.get_space_w());
        ui.set_picture_h(ui.get_space_h());
        jobs
    }

    /// What is waited for and how much is done, if that is known.
    fn waiting(&self) -> Option<(String, Option<f32>)> {
        if let Some(work) = &self.apply {
            let state = work.state.lock().map(|s| s.clone()).unwrap_or_default();
            Some((state.1, Some(state.0)))
        } else if self.waits() {
            Some(("Reading the file".into(), None))
        } else {
            None
        }
    }

    /// Starts the timer if something has to move.
    fn wake(&mut self) {
        let m = &self.motion;
        let needed =
            m.curtain.is_some() || m.wait.is_some() || self.apply.is_some() || self.waits();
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
        let (ink, word) = (&self.paper, wait.worded());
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
        let ink = &self.paper;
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
        let scale = ui.window().scale_factor();
        let home = logo_spot(scale);
        let fits = |o: &Opening| o.size == size && o.home == home;
        if !curtain.opening.as_ref().is_some_and(fits) {
            curtain.opening = Opening::new(size, scale, home).ok();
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
        if !wall.on {
            return settings::OFF.into();
        }
        settings::origin(&wall.path, &wall.options(self.screens[i]))
    }

    fn is_shown(&self) -> bool {
        self.s.shown.len() >= self.screens.len()
            && self.s.shown_dim == self.s.dim
            && (0..self.screens.len()).all(|i| self.s.shown[i].from == self.origin(i))
    }

    /// The chosen screen shows no picture that could be moved.
    fn blank(&self) -> bool {
        self.overview && !self.wall().on
    }

    fn pointer(&mut self, kind: i32, x: f64, y: f64) {
        if self.blank() {
            return;
        }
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
            let zone = if self.tool == 0 && !self.overview {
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
        if self.blank() {
            return;
        }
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
        (self.tool, self.overview) = (2, false);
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
        if self.apply.is_some() || (self.wall().on && self.source().is_none()) {
            return;
        }
        self.trouble = None;
        // Unplugged screens come after these.
        let walls = &self.s.walls[..self.screens.len()];
        if walls.iter().all(|w| !w.on) {
            let text = "Every screen is off. Switch one on, or press Quit in the menu of the tray icon to end the wallpaper.";
            self.trouble = Some(text.into());
            return self.show();
        }
        let lacks = |w: &Wall| w.on && w.path.as_os_str().is_empty();
        if let Some(i) = walls.iter().position(lacks) {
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
        for (i, wall) in walls.iter().enumerate() {
            if !wall.on {
                made.push(Made::off());
                continue;
            }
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
        settings::keep_off(&mut made, &self.s.walls);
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
            settings::clean(&self.s);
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
                settings::clean(&app.s);
                app.show();
            });
        });
        self.show();
    }
}

impl App {
    fn tell(&self, text: &str, bad: bool) {
        let Some(ui) = self.ui.upgrade() else { return };
        let found = self.news.found;
        ui.set_news(if self.news.work.is_some() {
            1
        } else {
            i32::from(found.is_some()) * 2
        });
        ui.set_news_version(found.map(update::name).unwrap_or_default().into());
        ui.set_news_text(text.into());
        ui.set_news_bad(bad);
    }

    /// The button: looks for a newer version, gets the one it found, or cancels.
    fn update(&mut self) {
        if let Some(work) = self.news.work.take() {
            work.cancel();
            return self.tell("", false);
        }
        let work = Arc::new(Work::default());
        self.news.work = Some(work.clone());
        let Some(new) = self.news.found else {
            self.tell("Asking GitHub…", false);
            std::thread::spawn(move || {
                let mut found = None;
                let result = ask(&work, &["update", "check"], |line| {
                    found = line.strip_prefix("latest ").and_then(update::version);
                });
                later(move |app| app.checked(result, found, &work));
            });
            return;
        };
        self.tell("Downloading…", false);
        std::thread::spawn(move || {
            let result = ask(&work, &["update", "get", &update::name(new)], |line| {
                let (work, text) = (work.clone(), format!("Downloading, {line}"));
                if line.ends_with('%') {
                    later(move |app| {
                        if app.works_on(&work) {
                            app.tell(&text, false);
                        }
                    });
                }
            });
            later(move |app| app.fetched(result, &work));
        });
    }

    /// Not cancelled since.
    fn works_on(&self, work: &Arc<Work>) -> bool {
        let now = self.news.work.as_ref();
        now.is_some_and(|w| Arc::ptr_eq(w, work))
    }

    fn checked(
        &mut self,
        result: std::result::Result<(), String>,
        found: Option<Version>,
        work: &Arc<Work>,
    ) {
        if !self.works_on(work) {
            return;
        }
        self.news.work = None;
        self.news.found = found.filter(|v| update::is_newer(*v));
        match (result, self.news.found) {
            (Err(e), _) => self.tell(&e, true),
            (_, None) => self.tell("You have the newest version.", false),
            _ => self.tell(
                "A newer version is there. The window and the wallpaper start again with it, your settings stay.",
                false,
            ),
        }
    }

    fn fetched(&mut self, result: std::result::Result<(), String>, work: &Arc<Work>) {
        if !self.works_on(work) {
            return;
        }
        self.news.work = None;
        // Started while it was downloading: that goes first.
        if result.is_ok() && self.apply.is_some() {
            return self.tell("Press Update again when converting is done.", false);
        }
        let result = result.and_then(|()| {
            std::env::current_exe()
                .and_then(|program| update::swap(&program))
                .map_err(|e| format!("The program cannot be replaced, nothing was changed: {e}"))
        });
        if let Err(e) = result {
            return self.tell(&e, true);
        }
        self.news.ready = true;
        let _ = slint::quit_event_loop();
    }
}

/// Runs this program for something and hands over what it says, line by line.
fn ask(work: &Work, args: &[&str], mut hear: impl FnMut(&str)) -> std::result::Result<(), String> {
    let mut child = program(args)
        .and_then(|mut c| c.spawn())
        .map_err(|e| e.to_string())?;
    let (out, errors) = (child.stdout.take(), child.stderr.take());
    if let Ok(mut c) = work.child.lock() {
        *c = Some(child);
    }
    // Cancelled before there was something to end.
    if work.ended.load(Relaxed) {
        work.cancel();
    }
    let lines = out.into_iter().flat_map(|o| BufReader::new(o).lines());
    lines.map_while(|l| l.ok()).for_each(|line| hear(&line));
    let text = reason(errors);
    let child = work.child.lock().ok().and_then(|mut c| c.take());
    let good = child.is_some_and(|mut c| c.wait().is_ok_and(|s| s.success()));
    if good { Ok(()) } else { Err(text) }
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
        let result = ask(work, &args, |line| {
            if let Some(percent) = line.strip_suffix(" %").and_then(|p| p.parse().ok()) {
                say(percent);
            }
        });
        if work.ended.load(Relaxed) {
            return Ok(());
        }
        result?;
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

/// Where each screen lies in a room of this size: left, top, width, height.
fn arrangement(
    places: &[(i32, i32)],
    screens: &[(usize, usize)],
    room: (f32, f32),
) -> Vec<[f32; 4]> {
    let all = places.iter().zip(screens);
    let all: Vec<[f32; 4]> = all
        .map(|(p, s)| [p.0 as f32, p.1 as f32, s.0 as f32, s.1 as f32])
        .collect();
    let least = |i: usize| all.iter().map(|b| b[i]).fold(f32::MAX, f32::min);
    let most = |i: usize| all.iter().map(|b| b[i] + b[i + 2]).fold(f32::MIN, f32::max);
    let (left, top) = (least(0), least(1));
    let (w, h) = (most(0) - left, most(1) - top);
    let scale = (room.0 / w).min(room.1 / h);
    let (x, y) = ((room.0 - w * scale) / 2.0, (room.1 - h * scale) / 2.0);
    all.iter()
        .map(|b| {
            [
                x + (b[0] - left) * scale + BETWEEN / 2.0,
                y + (b[1] - top) * scale + BETWEEN / 2.0,
                (b[2] * scale - BETWEEN).max(1.0),
                (b[3] * scale - BETWEEN).max(1.0),
            ]
        })
        .collect()
}

/// Paints the newest state and the newest picture of the film, and skips what is
/// already out of date.
fn painter(inbox: mpsc::Receiver<Message>, ui: slint::Weak<Main>) {
    let mut jobs: Vec<Option<(Job, Brush)>> = Vec::new();
    let mut film: Option<(u64, f64, Arc<Points>)> = None;
    // The original changes only with the picture, the part and the size.
    let mut last: Option<(Arc<Points>, Crop, (usize, usize))> = None;
    while let Ok(first) = inbox.recv() {
        let (mut new, mut moved) = (None, None);
        for message in std::iter::once(first).chain(inbox.try_iter()) {
            match message {
                Message::Jobs(j) => new = Some(j),
                Message::Picture(number, time, points) => {
                    film = Some((number, time, points));
                    moved = Some(time);
                }
            }
        }
        let all = new.is_some();
        if let Some(new) = new {
            let mut old = std::mem::take(&mut jobs).into_iter();
            jobs = new
                .into_iter()
                .map(|job| {
                    let old = old.next().flatten().map(|(_, brush)| brush);
                    let j = job?;
                    let brush = Brush::new(&j.source, &j.wall, j.screen, j.dim, j.size, old);
                    Some((j, brush.ok()?))
                })
                .collect();
        }
        let (mut original, mut done) = (None, Vec::new());
        for (i, job) in jobs.iter_mut().enumerate() {
            let Some((job, brush)) = job else { continue };
            let points = match &film {
                Some((number, _, points)) if job.film == Some(*number) => points,
                _ if !all => continue,
                _ => job.source.first(),
            };
            if let Some(small) = job.small {
                let seen = job.wall.visible(job.screen);
                if !last
                    .as_ref()
                    .is_some_and(|(p, c, n)| Arc::ptr_eq(p, points) && *c == seen && *n == small)
                {
                    original = Some((points.original(seen, small), small));
                    last = Some((points.clone(), seen, small));
                }
            }
            done.push((i, brush.draw(points), job.size, job.small.is_none()));
        }
        // All at once, so that the window is painted once.
        let _ = ui.upgrade_in_event_loop(move |ui| {
            if let Some(time) = moved
                && !ui.get_held()
            {
                ui.set_at(time as f32);
            }
            if let Some((original, small)) = original {
                ui.set_original(image(&original, small));
            }
            for (i, rgb, size, board) in done {
                let picture = image(&rgb, size);
                if !board {
                    ui.set_picture(picture);
                } else if let Some(row) = ui.get_boards().row_data(i) {
                    ui.get_boards().set_row_data(i, Board { picture, ..row });
                }
            }
        });
    }
}

fn image(rgb: &[u8], (w, h): (usize, usize)) -> slint::Image {
    let mut pixels = SharedPixelBuffer::<slint::Rgb8Pixel>::new(w as u32, h as u32);
    pixels.make_mut_bytes().copy_from_slice(rgb);
    slint::Image::from_rgb8(pixels)
}

/// Whether movement is reduced: 0 as "Animation effects" in Windows says, 1 no, 2 yes.
/// Tests say so with `LETTERMURAL_STILL`.
fn stands(motion: usize) -> bool {
    if std::env::var_os("LETTERMURAL_STILL").is_some() || motion != 0 {
        return motion != 1;
    }
    let mut on = BOOL(1);
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_ok() && !on.as_bool()
}

/// The colors of programs in Windows' own settings.
fn windows_is_light() -> bool {
    let (mut light, mut size) = (0u32, 4u32);
    let asked = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    asked.is_ok() && light != 0
}

/// Shows the page of the program in the browser of the user.
fn browse() {
    unsafe { ShellExecuteW(None, w!("open"), HOME_PAGE, None, None, SW_SHOWNORMAL) };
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
                w!("Local\\LettermuralSettings"),
                w!("Local\\LettermuralSettingsTest"),
            ),
        );
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return true;
        }
        if let Ok(other) = FindWindowW(None, w!("Lettermural")) {
            if IsIconic(other).as_bool() {
                let _ = ShowWindow(other, SW_RESTORE);
            }
            let _ = SetForegroundWindow(other);
        }
        false
    }
}

/// After an update, `before` is the process of the old window.
pub fn run(before: Option<u32>) -> Result<()> {
    if let Some(before) = before {
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, before) {
                WaitForSingleObject(process, 10_000);
                let _ = CloseHandle(process);
            }
        }
    }
    if !only_one() {
        return Ok(());
    }
    desktop::real_pixels()?;
    let screens = desktop::screen_sizes();
    let areas = desktop::screens().into_iter().map(|s| s.area);
    let places = areas.map(|a| (a.left, a.top)).collect();
    if screens.is_empty() {
        return Err("No screen.".into());
    }
    autostart::refresh();
    update::tidy();
    if before.is_some() {
        update::tell_windows();
    }
    let mut s = Settings::load();
    s.fit(screens.len());
    settings::clean(&s);
    let still = stands(s.config.motion);
    let curtain = (!still && s.config.opening != 2 && before.is_none()).then_some(Curtain {
        brief: s.config.opened && s.config.opening == 0,
        since: None,
        opening: None,
    });
    if curtain.is_some() && !s.config.opened {
        // Written now, so that it plays once even if the program is ended.
        s.config.opened = true;
        let _ = s.save();
    }

    let ui = Main::new()?;
    ui.set_covered(curtain.is_some());
    let (jobs, inbox) = mpsc::channel::<Message>();
    let weak = ui.as_weak();
    std::thread::spawn(move || painter(inbox, weak));
    let zones = Rc::new(VecModel::default());
    ui.set_zones(zones.clone().into());
    let (boards, thumbs) = (Rc::new(VecModel::default()), Rc::new(VecModel::default()));
    ui.set_boards(boards.clone().into());
    ui.set_thumbs(thumbs.clone().into());
    let names = (1..=screens.len()).map(|i| format!("Screen {i}").into());
    ui.set_screens(list(names.chain([SharedString::from("All")])));
    ui.set_accents(list(ACCENTS.map(|a| slint_color(a.1))));
    ui.set_accent_names(list(ACCENTS.map(|a| a.0.into())));
    ui.set_theme_names(list(colors::PRESETS.map(|a| a.0.into())));
    ui.set_version(env!("CARGO_PKG_VERSION").into());

    APP.set(Some(App {
        ui: ui.as_weak(),
        s,
        screens,
        places,
        overview: false,
        boards,
        paper: colors::paper(0, false),
        logo_scale: 0.0,
        now: 0,
        zone: 0,
        tool: 0,
        grab: None,
        sources: Vec::new(),
        reading: None,
        past: Vec::new(),
        last: ("", Instant::now()),
        jobs,
        film: None,
        films: 0,
        thumbs,
        hold: None,
        front: false,
        apply: None,
        trouble: None,
        news: News::default(),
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
    with(|a| {
        if before.is_some() {
            ui.set_page(true);
            a.tell(
                concat!("Updated to version ", env!("CARGO_PKG_VERSION"), "."),
                false,
            );
        }
        a.dress();
        ui.set_curtain(image(&a.paper.back, (1, 1)));
        a.load();
    });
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
        if let Some(work) = &app.news.work {
            work.cancel();
        }
        let saved = app.s.save();
        if app.news.ready {
            // Both are the new program; the new wallpaper takes the place of the old one.
            if play::runs() {
                let _ = start();
            }
            Command::new(std::env::current_exe()?)
                .args(["updated", &std::process::id().to_string()])
                .spawn()?;
        }
        saved?;
    }
    Ok(())
}

fn connect(ui: &Main) {
    ui.window().on_winit_window_event(|_, event| {
        // Any key, click or file ends the opening and the end of a wait. A click on the
        // opening does nothing else, as nobody could see what is below it.
        let mut lifted = false;
        match event {
            WindowEvent::RedrawRequested => with(App::fit_logo),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                ..
            } => with(|a| {
                lifted = a.lift();
                a.by_keys(false);
            }),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                with(|a| {
                    a.lift();
                    if let Pressed::Named(
                        NamedKey::Tab
                        | NamedKey::ArrowLeft
                        | NamedKey::ArrowRight
                        | NamedKey::ArrowUp
                        | NamedKey::ArrowDown,
                    ) = event.logical_key
                    {
                        a.by_keys(true);
                    }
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
                    if a.s.config.paper == 2 {
                        a.dress();
                    }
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
                a.overview = false;
                a.choose(i as usize);
            } else {
                (a.overview, a.tool) = (true, 0);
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
    ui.on_set_used(|| {
        with(|a| {
            a.remember("used");
            let wall = &mut a.s.walls[a.now];
            wall.on = !wall.on;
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
    ui.on_play(|| {
        with(|a| {
            // Also after a look outside of the section.
            let on = !a.live() || a.hold.is_some();
            a.s.config.live = Some(on);
            if on {
                a.hold = None;
            }
            a.show();
        })
    });
    ui.on_look_at(|t| {
        with(|a| {
            a.stand(f64::from(t).clamp(0.0, a.section().1));
            a.show();
        })
    });
    ui.on_set_from(|t| with(|a| a.cut(Cut::Start, t.into())));
    ui.on_set_to(|t| with(|a| a.cut(Cut::End, t.into())));
    ui.on_shift(|t| with(|a| a.cut(Cut::Both, t.into())));
    ui.on_cut_done(|| with(App::cut_done));
    ui.on_set_full(|| with(App::full));
    ui.on_reset(|| with(App::reset));
    ui.on_choose_board(|i| {
        with(|a| {
            if a.now != i as usize && (i as usize) < a.screens.len() {
                a.choose(i as usize);
            }
        })
    });
    ui.on_zoom(|notches, x, y| with(|a| a.zoom(1.15f64.powf(notches.into()), x.into(), y.into())));
    ui.on_set_tool(|t| {
        with(|a| {
            a.tool = t;
            a.overview &= t == 0;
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
    ui.on_set_theme(|i| with(|a| a.configure(|c| c.theme = i as usize)));
    ui.on_set_paper(|i| with(|a| a.configure(|c| c.paper = i as usize)));
    ui.on_set_opening(|i| with(|a| a.configure(|c| c.opening = i as usize)));
    ui.on_set_motion(|i| with(|a| a.configure(|c| c.motion = i as usize)));
    ui.on_browse(browse);
    ui.on_update(|| with(App::update));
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
    fn choose(&mut self, screen: usize) {
        (self.now, self.zone, self.tool) = (screen, 0, 0);
        (self.trouble, self.hold, self.last.0) = (None, None, "");
        self.load();
    }

    /// The frame around the focus is only for those who use the keyboard.
    fn by_keys(&self, on: bool) {
        if let Some(ui) = self.ui.upgrade() {
            ui.global::<Seen>().set_keys(on);
        }
    }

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
    fn a_section_stays_in_the_video() {
        let of = |what, time| cut(what, time, (10.0, 70.0), 100.0);
        assert_eq!(of(Cut::Start, 20.04), (20.0, 70.0));
        assert_eq!(of(Cut::Start, -5.0), (0.0, 70.0));
        assert_eq!(of(Cut::Start, 80.0), (80.0, 100.0));
        assert_eq!(of(Cut::Start, 500.0), (99.0, 100.0));
        assert_eq!(of(Cut::End, 500.0), (10.0, 100.0));
        assert_eq!(of(Cut::End, 5.0), (0.0, 5.0));
        assert_eq!(of(Cut::Both, 90.0), (40.0, 100.0));
        // At most an hour, also of a film.
        let long = cut(Cut::End, 7000.0, (0.0, 60.0), 7200.0);
        assert_eq!(long, (3400.0, 7000.0));
        assert_eq!(cut(Cut::Start, 3.0, (0.0, 0.5), 0.5), (0.0, 0.5));
    }

    #[test]
    fn screens_lie_as_on_the_desktop() {
        let two = arrangement(
            &[(0, 0), (-1080, -200)],
            &[(1920, 1080), (1080, 1920)],
            (600.0, 384.0),
        );
        // The second one is upright and on the left.
        assert_eq!(two[0], [220.0, 44.0, 376.0, 208.0]);
        assert_eq!(two[1], [4.0, 4.0, 208.0, 376.0]);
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
