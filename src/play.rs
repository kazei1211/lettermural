//! `lettermural play`: shows wallpaper files behind the desktop icons, with a
//! tray icon, and draws nothing while nobody can see it.

use crate::autostart;
use crate::desktop::{self, Screen};
use crate::pack::Reader;
use crate::preview::dimmed;
use crate::render::{Gpu, Pane};
use crate::settings::{self, Settings, lane};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::*;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const USAGE: &str =
    "lettermural play FILE.lpw... [--dim PERCENT] [--seconds N] [--ignore-cover]
  One file per screen, the main screen first; the last file fills the other screens.";

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const PANE: PCWSTR = w!("LettermuralPane");
const TRAY: u32 = WM_APP;
const CHECK: Duration = Duration::from_millis(500);
/// How often Windows is asked about fullscreen programs if nothing points to one.
const ASK: Duration = Duration::from_secs(10);
/// After this the start is over, and memory only it needed is given back.
const STARTED: Duration = Duration::from_secs(3);

// Written by the window procedure, read by the loop; both on the same thread.
static HAND: AtomicBool = AtomicBool::new(false);
static LOCKED: AtomicBool = AtomicBool::new(false);
static SCREEN_OFF: AtomicBool = AtomicBool::new(false);
static CHANGED: AtomicBool = AtomicBool::new(false);
static NO_ICON: AtomicBool = AtomicBool::new(true);
static QUIT: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, PartialEq)]
struct Order {
    /// None for a screen that is off.
    files: Vec<Option<PathBuf>>,
    dim: u32,
    seconds: Option<u64>,
    ignore_cover: bool,
}

fn order(mut args: impl Iterator<Item = String>) -> Option<Order> {
    let mut o = Order {
        files: Vec::new(),
        dim: 15,
        seconds: None,
        ignore_cover: false,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dim" => o.dim = args.next()?.parse().ok().filter(|d| *d <= 90)?,
            "--seconds" => o.seconds = Some(args.next()?.parse().ok()?),
            "--ignore-cover" => o.ignore_cover = true,
            _ if arg.starts_with("--") => return None,
            _ => o.files.push(Some(arg.into())),
        }
    }
    (!o.files.is_empty()).then_some(o)
}

/// Not `println!`: that ends the program when nobody reads the output any more.
fn say(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

unsafe extern "system" fn pane_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

unsafe extern "system" fn owner_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        TRAY => {
            let event = l.0 as u32 & 0xFFFF;
            if event == NIN_SELECT || event == NIN_SELECT | 1 {
                settings();
            } else if event == WM_CONTEXTMENU {
                // The anchor of the icon, in two signed halves.
                menu(h, w.0 as i16 as i32, (w.0 >> 16) as i16 as i32);
            }
        }
        WM_WTSSESSION_CHANGE => {
            match w.0 as u32 {
                WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => {
                    LOCKED.store(true, Relaxed)
                }
                WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => {
                    LOCKED.store(false, Relaxed)
                }
                _ => {}
            }
            CHANGED.store(true, Relaxed);
        }
        WM_POWERBROADCAST => {
            if w.0 as u32 == PBT_POWERSETTINGCHANGE && l.0 != 0 {
                // Only one setting is registered; 0 is off, 1 on, 2 dimmed.
                let setting = unsafe { &*(l.0 as *const POWERBROADCAST_SETTING) };
                if setting.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                    SCREEN_OFF.store(setting.Data[0] == 0, Relaxed);
                }
            }
            return LRESULT(1);
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => CHANGED.store(true, Relaxed),
        WM_CLOSE => QUIT.store(true, Relaxed),
        _ if m != 0 && m == TASKBAR_CREATED.load(Relaxed) => {
            NO_ICON.store(true, Relaxed);
            CHANGED.store(true, Relaxed);
        }
        _ => return unsafe { DefWindowProcW(h, m, w, l) },
    }
    LRESULT(0)
}

/// Its own program run, so its memory is gone when it is closed.
fn settings() {
    if let Ok(program) = std::env::current_exe()
        && let Err(e) = std::process::Command::new(program).spawn()
    {
        say(&format!("settings: {e}"));
    }
}

// shortcut: the wallpaper stands still while the menu is open; give the menu its
// own thread if that ever bothers someone.
fn menu(owner: HWND, x: i32, y: i32) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let paused = HAND.load(Relaxed);
        let mark = if paused { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, MF_STRING | mark, 1, w!("&Pause"));
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("&Settings"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("&Quit"));
        // Without these two the menu stays open after a click elsewhere.
        let _ = SetForegroundWindow(owner);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
        let choice = TrackPopupMenu(menu, flags, x, y, None, owner, None);
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match choice.0 {
            1 => HAND.store(!paused, Relaxed),
            2 => QUIT.store(true, Relaxed),
            3 => settings(),
            _ => {}
        }
    }
}

/// The icon for the tray, in the size Windows wants there.
fn picture() -> windows::core::Result<HICON> {
    unsafe {
        let program = GetModuleHandleW(None)?.into();
        let [w, h] = [SM_CXSMICON, SM_CYSMICON].map(|m| GetSystemMetrics(m));
        // The program's own icon, number 1 of its resources.
        let icon = LoadImageW(
            Some(program),
            PCWSTR(1 as _),
            IMAGE_ICON,
            w,
            h,
            LR_DEFAULTCOLOR,
        )?;
        Ok(HICON(icon.0))
    }
}

struct Tray {
    data: NOTIFYICONDATAW,
}

impl Tray {
    fn new(owner: HWND) -> windows::core::Result<Self> {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: owner,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: TRAY,
            hIcon: picture()?,
            ..Default::default()
        };
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Ok(Self { data })
    }

    /// Fails while the taskbar does not exist yet; its arrival is announced.
    fn add(&self) {
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &self.data).as_bool() {
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &self.data);
            }
        }
    }

    fn tell(&mut self, state: &str) {
        self.data.szTip.fill(0);
        let text = format!("Lettermural: {state}");
        // One less than there is room for: the text has to end with a zero.
        for (to, from) in self.data.szTip[..127].iter_mut().zip(text.encode_utf16()) {
            *to = from;
        }
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &self.data);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            let _ = DestroyIcon(self.data.hIcon);
        }
    }
}

fn owner_class() -> PCWSTR {
    lane(w!("LettermuralOwner"), w!("LettermuralOwnerTest"))
}

/// One Lettermural at a time: a new one takes the place of the running one.
fn take_over() -> Result<HANDLE> {
    unsafe {
        let only = CreateMutexW(
            None,
            false,
            lane(w!("Local\\Lettermural"), w!("Local\\LettermuralTest")),
        )?;
        if WaitForSingleObject(only, 0) == WAIT_TIMEOUT {
            if let Ok(other) = FindWindowW(owner_class(), None) {
                PostMessageW(Some(other), WM_CLOSE, WPARAM(0), LPARAM(0))?;
            }
            if WaitForSingleObject(only, 5000) == WAIT_TIMEOUT {
                return Err("Another Lettermural is running and does not end.".into());
            }
        }
        Ok(only)
    }
}

/// Whether a wallpaper runs, also one of another copy of the program.
pub fn runs() -> bool {
    unsafe { FindWindowW(owner_class(), None) }.is_ok()
}

/// Waits for a message or until `until`. The panes are children of Explorer's
/// window, so not answering messages here would make Explorer hang.
fn wait(timer: HANDLE, until: Option<Instant>) -> windows::core::Result<()> {
    unsafe {
        if let Some(until) = until {
            let left = until.saturating_duration_since(Instant::now());
            let due = -((left.as_nanos() / 100).max(1) as i64);
            SetWaitableTimer(timer, &due, 0, None, None, false)?;
        } else {
            CancelWaitableTimer(timer)?;
        }
        let handles = [timer];
        let input = MWMO_INPUTAVAILABLE;
        if MsgWaitForMultipleObjectsEx(Some(&handles), INFINITE, QS_ALLINPUT, input) == WAIT_FAILED
        {
            return Err(windows::core::Error::from_thread());
        }
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
        Ok(())
    }
}

/// The next frame time after `elapsed` for file `i` of `files`. Counted from one
/// common start, but each file has its own moment within a step: screens drawn at the
/// same moment hold each other up on the graphics card, which costs about a third more.
fn next_frame(elapsed: Duration, fps: u8, i: usize, files: usize) -> Duration {
    let step = Duration::from_secs(1) / u32::from(fps);
    let late = step * i as u32 / files as u32;
    late + step * (elapsed.saturating_sub(late).as_nanos() / step.as_nanos() + 1) as u32
}

/// Why everything stands still, besides covered screens.
fn stopped(fullscreen: bool) -> Option<&'static str> {
    let mut power = SYSTEM_POWER_STATUS::default();
    let battery = unsafe { GetSystemPowerStatus(&mut power).is_ok() } && power.ACLineStatus == 0;
    if HAND.load(Relaxed) {
        Some("paused")
    } else if LOCKED.load(Relaxed) || SCREEN_OFF.load(Relaxed) {
        Some("paused, screen locked or off")
    } else if battery {
        Some("paused on battery")
    } else if fullscreen {
        Some("paused, fullscreen program")
    } else {
        None
    }
}

/// Games, videos and presentations over a whole screen; also screen savers.
fn fullscreen() -> bool {
    let state = unsafe { SHQueryUserNotificationState() };
    state.is_ok_and(|s| {
        [
            QUNS_NOT_PRESENT,
            QUNS_BUSY,
            QUNS_RUNNING_D3D_FULL_SCREEN,
            QUNS_PRESENTATION_MODE,
        ]
        .contains(&s)
    })
}

/// Asking Windows takes 10 ms and other programs have to answer too. So it is
/// asked when another window comes to the front or fills a screen, and once more
/// at the check after that, as the answer may come late.
struct Front {
    seen: (HWND, bool),
    again: bool,
    asked: Option<Instant>,
    busy: bool,
}

impl Front {
    fn new() -> Self {
        Self {
            seen: (HWND::default(), false),
            again: false,
            asked: None,
            busy: false,
        }
    }

    fn check(&mut self, now: Instant, seen: (HWND, bool), ask: impl FnOnce() -> bool) -> bool {
        let new = seen != self.seen;
        if new || self.again || self.asked.is_none_or(|a| now - a >= ASK) {
            self.busy = ask();
            self.asked = Some(now);
        }
        (self.seen, self.again) = (seen, new);
        self.busy
    }
}

/// The window in front, and whether it fills a screen.
fn front(screens: &[Screen]) -> (HWND, bool) {
    unsafe {
        let window = GetForegroundWindow();
        let mut r = RECT::default();
        let known = GetWindowRect(window, &mut r).is_ok();
        let fills = |a: &RECT| {
            r.left <= a.left && r.top <= a.top && r.right >= a.right && r.bottom >= a.bottom
        };
        (window, known && screens.iter().any(|s| fills(&s.area)))
    }
}

/// Gives back the memory only the start needed, most of it of the graphics
/// driver. What is still used comes back by itself.
fn tidy() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

struct Film {
    reader: Reader,
    due: Instant,
    /// A still picture, or a file that cannot be read any more.
    still: bool,
}

struct Wall {
    gpu: Gpu,
    /// One per screen, with the number of the film it shows; none where it is off.
    panes: Vec<Option<(Pane, usize)>>,
}

/// Which film a screen shows. One that came later gets the last film there is.
fn film_of<T>(films: &[Option<T>], screen: usize) -> Option<usize> {
    match films.get(screen) {
        Some(film) => film.as_ref().map(|_| screen),
        None => films.iter().rposition(Option::is_some),
    }
}

fn build(old: Option<Wall>, screens: &[Screen], films: &[Option<Film>]) -> Result<Wall> {
    // The card stays, only the windows are new.
    let gpu = match old {
        Some(wall) => wall.gpu,
        None => Gpu::new()?,
    };
    let host = desktop::host().ok_or("No place behind the desktop icons found.")?;
    if screens.is_empty() {
        return Err("No screen.".into());
    }
    let mut panes = Vec::new();
    for (i, screen) in screens.iter().enumerate() {
        let found = film_of(films, i).and_then(|n| Some((n, films[n].as_ref()?)));
        let Some((film, Film { reader: r, .. })) = found else {
            panes.push(None);
            continue;
        };
        let mut pane = Pane::new(&gpu, host, screen, &r.info, &r.palette, PANE)?;
        pane.show(&gpu, r.current())?;
        panes.push(Some((pane, film)));
    }
    gpu.commit()?;
    Ok(Wall { gpu, panes })
}

fn intact(wall: &Wall, screens: &[Screen]) -> bool {
    let fits = |(p, s): (&Option<(Pane, usize)>, _)| p.as_ref().is_none_or(|(p, _)| p.fits(s));
    wall.panes.len() == screens.len() && wall.panes.iter().zip(screens).all(fits)
}

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    play(order(args).ok_or(USAGE)?)
}

/// `lettermural start`: what the settings window put on the desktop.
pub fn start() -> Result<()> {
    let s = Settings::load();
    if s.shown.iter().all(|m| m.is_off()) {
        return Err("No wallpaper was applied yet.".into());
    }
    play(Order {
        files: s
            .shown
            .into_iter()
            .map(|m| (!m.is_off()).then_some(m.file))
            .collect(),
        dim: s.shown_dim,
        seconds: None,
        ignore_cover: false,
    })
}

/// `lettermural quit`: ends the running wallpaper, if there is one.
pub fn quit() -> Result<()> {
    take_over().map(drop)
}

/// `lettermural remove`, for uninstalling: no wallpaper, no start with Windows,
/// the old lock screen picture, the old wallpaper of Windows and, with `all`, no settings
/// and converted wallpapers. Only our own files, whatever else lies there.
pub fn remove(all: bool) -> Result<()> {
    quit()?;
    autostart::set(false)?;
    if crate::lock::kept()
        && let Err(e) = crate::lock::back()
    {
        eprintln!("{e}");
    }
    if crate::behind::kept()
        && let Err(e) = crate::behind::back()
    {
        eprintln!("{e}");
    }
    if all {
        settings::clean(&Settings::default());
        for name in [
            "settings.txt",
            "settings.txt.part",
            "lock.txt",
            "behind.txt",
        ] {
            let _ = std::fs::remove_file(settings::home().join(name));
        }
        // Stays if anything else is in it.
        let _ = std::fs::remove_dir(settings::home());
    }
    Ok(())
}

fn play(o: Order) -> Result<()> {
    let start = Instant::now();
    let mut films = Vec::new();
    for path in &o.files {
        let Some(path) = path else {
            films.push(None);
            continue;
        };
        let name = path.display();
        let mut reader = Reader::open(path).map_err(|e| format!("{name}: {e}"))?;
        reader.next().map_err(|e| format!("{name}: {e}"))?;
        reader.palette = dimmed(reader.palette, o.dim);
        films.push(Some(Film {
            still: reader.info.frames == 1,
            due: start,
            reader,
        }));
    }
    desktop::real_pixels()?;
    // Held until the program ends.
    let _only = take_over()?;
    let (owner, timer) = unsafe {
        let module = GetModuleHandleW(None)?.into();
        for (name, code) in [(owner_class(), owner_proc as _), (PANE, pane_proc as _)] {
            let class = WNDCLASSW {
                lpfnWndProc: Some(code),
                hInstance: module,
                lpszClassName: name,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(windows::core::Error::from_thread().into());
            }
        }
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
        // Never shown. Not a message-only window: those get no broadcasts.
        let style = WS_EX_TOOLWINDOW;
        let title = w!("Lettermural wallpaper");
        let owner = CreateWindowExW(
            style,
            owner_class(),
            title,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )?;
        WTSRegisterSessionNotification(owner, NOTIFY_FOR_THIS_SESSION)?;
        RegisterPowerSettingNotification(
            HANDLE(owner.0),
            &GUID_CONSOLE_DISPLAY_STATE,
            DEVICE_NOTIFY_WINDOW_HANDLE,
        )?;
        let access = TIMER_ALL_ACCESS.0;
        let kind = CREATE_WAITABLE_TIMER_HIGH_RESOLUTION;
        (owner, CreateWaitableTimerExW(None, None, kind, access)?)
    };
    let mut tray = Tray::new(owner)?;
    let end = o.seconds.map(|s| start + Duration::from_secs(s));

    let mut wall: Option<Wall> = None;
    let mut covered = Vec::new();
    let (mut busy, mut state) = (false, "");
    let mut check = start;
    // Explorer moves its windows some time after it announces new screens.
    let mut settle: Option<Instant> = None;
    let mut retry = Duration::from_secs(1);
    let (mut screen_filler, mut started) = (Front::new(), None);
    let (mut drawn, mut same, mut built) = (0u32, 0u32, 0u32);
    while !QUIT.load(Relaxed) && end.is_none_or(|e| Instant::now() < e) {
        let now = Instant::now();
        if NO_ICON.swap(false, Relaxed) {
            tray.add();
            tray.tell(state);
        }
        let changed = CHANGED.swap(false, Relaxed);
        if changed {
            settle = Some(now + Duration::from_secs(2));
        }
        let settled = settle.is_some_and(|s| now >= s);
        if settled {
            settle = None;
        }
        if changed || settled || now >= check || wall.is_none() {
            check = now + CHECK;
            let screens = desktop::screens();
            if let Some(w) = wall.take_if(|w| !intact(w, &screens)) {
                // Close the old windows first, keep the card.
                let Wall { gpu, panes } = w;
                drop(panes);
                wall = Some(Wall {
                    gpu,
                    panes: Vec::new(),
                });
            }
            if wall.as_ref().is_none_or(|w| w.panes.is_empty()) {
                match build(wall.take(), &screens, &films) {
                    Ok(new) => {
                        let on = new.panes.iter().flatten().count();
                        wall = Some(new);
                        built += 1;
                        started = Some(now + STARTED);
                        retry = Duration::from_secs(1);
                        say(&format!("ready: {on} screens"));
                    }
                    Err(e) => {
                        say(&format!("not ready: {e}"));
                        // A plain wait: messages may wake it earlier, that is fine.
                        let until = now + retry;
                        retry = (retry * 2).min(Duration::from_secs(30));
                        while Instant::now() < until && !QUIT.load(Relaxed) {
                            wait(timer, Some(until))?;
                            if CHANGED.load(Relaxed) {
                                break;
                            }
                        }
                        continue;
                    }
                }
            } else if (changed || settled)
                && let Some(host) = desktop::host()
            {
                for (pane, _) in wall.iter().flat_map(|w| w.panes.iter().flatten()) {
                    pane.raise(host);
                }
            }
            busy = !o.ignore_cover && screen_filler.check(now, front(&screens), fullscreen);
            covered = if o.ignore_cover {
                vec![false; screens.len()]
            } else {
                desktop::covered(&screens)
            };
            // Nothing is drawn where it is off.
            for (hidden, pane) in covered.iter_mut().zip(wall.iter().flat_map(|w| &w.panes)) {
                *hidden |= pane.is_none();
            }
        }
        let Some(w) = &mut wall else { continue };
        if started.take_if(|s| now >= *s).is_some() {
            tidy();
        }

        let remote = unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0;
        let off = w.panes.iter().all(Option::is_none);
        let still = films.iter().flatten().all(|f| f.still);
        let frozen = off || w.gpu.software || remote || still;
        let stop = stopped(busy);
        let all_covered = covered.iter().all(|c| *c);
        let new_state = match stop {
            Some(reason) => reason,
            None if off => "off on this screen",
            None if frozen => "still picture",
            None if all_covered => "paused, covered",
            None => "playing",
        };
        if new_state != state {
            state = new_state;
            tray.tell(state);
            say(state);
        }

        let mut next = settle;
        if let Some(s) = started {
            next = Some(next.map_or(s, |n| n.min(s)));
        }
        let mut sooner = |t: Instant| next = Some(next.map_or(t, |n| n.min(t)));
        if let Some(end) = end {
            sooner(end);
        }
        // Everything else that ends a stop is announced by a message.
        if !frozen && (stop.is_none() || (busy && stopped(false).is_none())) {
            sooner(check);
        }
        let mut lost = None;
        if !frozen && stop.is_none() && !all_covered {
            let count = films.len();
            let films = films.iter_mut().enumerate();
            for (i, film) in films.filter_map(|(i, f)| Some((i, f.as_mut()?))) {
                let seen = |(_, c): &(&mut (Pane, usize), &bool)| !**c;
                let mut panes = w
                    .panes
                    .iter_mut()
                    .zip(&covered)
                    .filter_map(|(p, c)| Some((p.as_mut()?, c)))
                    .filter(|((_, f), _)| *f == i);
                let Some(first) = panes.find(seen) else {
                    continue;
                };
                if film.still {
                    continue;
                }
                if now >= film.due {
                    film.due = start + next_frame(now - start, film.reader.info.fps, i, count);
                    if let Err(e) = film.reader.next() {
                        let name = o.files[i].as_deref().unwrap_or("".as_ref()).display();
                        say(&format!("{name}: {e}"));
                        film.still = true;
                        continue;
                    }
                    let cells = film.reader.current();
                    for ((pane, _), _) in std::iter::once(first).chain(panes.filter(seen)) {
                        match pane.show(&w.gpu, cells) {
                            Ok(true) => drawn += 1,
                            Ok(false) => same += 1,
                            Err(e) => lost = Some(e),
                        }
                    }
                }
                sooner(film.due);
            }
        }
        if let Some(e) = lost {
            // The graphics card was reset, or the window went away with Explorer.
            say(&format!("drawing failed: {e}"));
            wall = None;
            continue;
        }
        wait(timer, next)?;
    }
    say(&format!("drawn {drawn}, unchanged {same}, built {built}"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_times() {
        let ms = Duration::from_millis;
        assert_eq!(next_frame(ms(0), 10, 0, 1), ms(100));
        assert_eq!(next_frame(ms(100), 10, 0, 1), ms(200));
        // After a long pause: the next one, not all that were missed.
        assert_eq!(next_frame(ms(987_654), 10, 0, 1), ms(987_700));
        // A month in frames of the fastest file still fits.
        let month = Duration::from_secs(31 * 86400);
        assert!(next_frame(month, 60, 0, 1) > month);
        // Two screens take turns, each at its full speed.
        assert_eq!(next_frame(ms(0), 10, 1, 2), ms(150));
        assert_eq!(next_frame(ms(150), 10, 1, 2), ms(250));
        assert_eq!(next_frame(ms(249), 10, 1, 2), ms(250));
        assert_eq!(next_frame(ms(200), 10, 0, 2), ms(300));
    }

    #[test]
    fn windows_is_asked_only_if_something_changed() {
        let start = Instant::now();
        let mut front = Front::new();
        let (a, b) = (HWND(1 as _), HWND(2 as _));
        let mut asked = |ms: u64, seen, answer| {
            let mut asked = false;
            let busy = front.check(start + Duration::from_millis(ms), seen, || {
                asked = true;
                answer
            });
            (asked, busy)
        };
        assert_eq!(asked(0, (a, false), false), (true, false));
        assert_eq!(asked(500, (a, false), false), (true, false));
        assert_eq!(asked(1000, (a, false), true), (false, false));
        // The same window fills the screen now; the first answer is too early.
        assert_eq!(asked(1500, (a, true), false), (true, false));
        assert_eq!(asked(2000, (a, true), true), (true, true));
        assert_eq!(asked(2500, (a, true), false), (false, true));
        assert_eq!(asked(3000, (b, false), false), (true, false));
        assert_eq!(asked(3500, (b, false), false), (true, false));
        // Now and then even if nothing points to it.
        assert_eq!(asked(13_600, (b, false), true), (true, true));
    }

    #[test]
    fn films_of_screens() {
        let of = |films: &[Option<()>]| [0, 1, 2].map(|screen| film_of(films, screen));
        let (on, off) = (Some(()), None);
        assert_eq!(of(&[on]), [Some(0), Some(0), Some(0)]);
        assert_eq!(of(&[on, on]), [Some(0), Some(1), Some(1)]);
        // A screen that was plugged in later is on, like the last one that is on.
        assert_eq!(of(&[on, off]), [Some(0), None, Some(0)]);
        assert_eq!(of(&[off, on]), [None, Some(1), Some(1)]);
        assert_eq!(of(&[off]), [None; 3]);
    }

    #[test]
    fn orders() {
        let of = |text: &str| order(text.split_whitespace().map(String::from));
        let o = of("a.lpw b.lpw --dim 30").unwrap();
        assert_eq!((o.files.len(), o.dim, o.seconds), (2, 30, None));
        for wrong in [
            "",
            "--dim 20",
            "a.lpw --dim 95",
            "a.lpw --dim",
            "a.lpw --what",
        ] {
            assert_eq!(of(wrong), None, "{wrong}");
        }
    }
}
