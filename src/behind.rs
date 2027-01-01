//! The wallpaper of Windows itself, which is seen whenever Lettermural does not run: sets
//! one picture for each screen and brings the old ones back. A process of its own, as
//! Explorer may take its time.

use crate::desktop;
use crate::lock::same;
use crate::settings::{home, test_home};
use std::error::Error;
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::UI::Shell::{
    DESKTOP_WALLPAPER_POSITION, DWPOS_FILL, DesktopWallpaper, IDesktopWallpaper,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub const USAGE: &str = "lettermural behind PICTURE.png|- ... | --back
  One for each screen; - leaves a screen alone and brings its old picture back.";
/// How the old picture was laid out, then for each screen three lines: its name, the
/// picture that was set, and the one before it.
const NOTE: &str = "behind.txt";
/// Tests write here instead of changing the desktop of the user: the layout, then the
/// picture of each screen.
const STAND_IN: &str = "behind-test.txt";

trait Desk {
    /// Their names, in the order of `desktop::screens`.
    fn screens(&self) -> Result<Vec<String>>;
    /// Empty for a plain color.
    fn now(&self, screen: &str) -> Result<String>;
    /// On one screen, or on all.
    fn set(&self, screen: Option<&str>, file: &str) -> Result<()>;
    fn layout(&self) -> Result<i32>;
    fn lay_out(&self, layout: i32) -> Result<()>;
}

struct Windows(IDesktopWallpaper);

fn text(name: PWSTR) -> String {
    let text = unsafe { name.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(name.0.cast())) };
    text
}

impl Desk for Windows {
    fn screens(&self) -> Result<Vec<String>> {
        let mut known = Vec::new();
        for i in 0..unsafe { self.0.GetMonitorDevicePathCount()? } {
            let name = text(unsafe { self.0.GetMonitorDevicePathAt(i)? });
            // One that was unplugged has no place.
            if let Ok(area) = unsafe { self.0.GetMonitorRECT(&HSTRING::from(&name)) } {
                known.push((name, area));
            }
        }
        let name = |s: desktop::Screen| {
            let found = known.iter().find(|(_, area)| *area == s.area);
            found.map(|(name, _)| name.clone())
        };
        let all: Option<Vec<_>> = desktop::screens().into_iter().map(name).collect();
        Ok(all.ok_or("Windows does not name every screen.")?)
    }

    fn now(&self, screen: &str) -> Result<String> {
        Ok(text(unsafe {
            self.0.GetWallpaper(&HSTRING::from(screen))?
        }))
    }

    fn set(&self, screen: Option<&str>, file: &str) -> Result<()> {
        unsafe {
            if file.is_empty() {
                // The color itself was never changed. It is always on all screens.
                let how = SPIF_UPDATEINIFILE | SPIF_SENDCHANGE;
                let none = HSTRING::new();
                let none = Some(none.as_ptr().cast_mut().cast());
                return Ok(SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, none, how)?);
            }
            let screen = screen.map(HSTRING::from);
            let screen = screen
                .as_ref()
                .map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
            Ok(self.0.SetWallpaper(screen, &HSTRING::from(file))?)
        }
    }

    fn layout(&self) -> Result<i32> {
        Ok(unsafe { self.0.GetPosition()? }.0)
    }

    fn lay_out(&self, layout: i32) -> Result<()> {
        unsafe { self.0.SetPosition(DESKTOP_WALLPAPER_POSITION(layout))? };
        Ok(())
    }
}

struct StandIn {
    file: PathBuf,
    screens: usize,
}

impl StandIn {
    fn lines(&self) -> Vec<String> {
        let text = std::fs::read_to_string(&self.file).unwrap_or_default();
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        lines.resize(self.screens + 1, String::new());
        lines
    }

    fn write(&self, line: usize, text: &str) -> Result<()> {
        let mut lines = self.lines();
        lines[line] = text.into();
        Ok(std::fs::write(&self.file, lines.join("\n") + "\n")?)
    }
}

impl Desk for StandIn {
    fn screens(&self) -> Result<Vec<String>> {
        Ok((1..=self.screens).map(|i| i.to_string()).collect())
    }

    fn now(&self, screen: &str) -> Result<String> {
        Ok(self.lines()[screen.parse::<usize>()?].clone())
    }

    fn set(&self, screen: Option<&str>, file: &str) -> Result<()> {
        match screen {
            Some(screen) => self.write(screen.parse()?, file),
            None => (1..=self.screens).try_for_each(|i| self.write(i, file)),
        }
    }

    fn layout(&self) -> Result<i32> {
        Ok(self.lines()[0].parse().unwrap_or(DWPOS_FILL.0))
    }

    fn lay_out(&self, layout: i32) -> Result<()> {
        self.write(0, &layout.to_string())
    }
}

fn desk() -> Result<Box<dyn Desk>> {
    desktop::real_pixels()?;
    if let Some(home) = test_home() {
        return Ok(Box::new(StandIn {
            file: home.join(STAND_IN),
            screens: desktop::screens().len(),
        }));
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let windows = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        Ok(Box::new(Windows(windows)))
    }
}

pub fn run(args: impl Iterator<Item = String>) -> Result<()> {
    let args: Vec<String> = args.collect();
    match args.first().map(String::as_str) {
        None => Err(USAGE.into()),
        Some("--back") => back(),
        Some(_) => {
            let files: Vec<_> = args.into_iter().map(|a| (a != "-").then_some(a)).collect();
            change(&home(), &*desk()?, &files)
        }
    }
}

/// There is an old picture to bring back.
pub fn kept() -> bool {
    home().join(NOTE).is_file()
}

pub fn back() -> Result<()> {
    change(&home(), &*desk()?, &[])
}

#[derive(Clone)]
struct Entry {
    screen: String,
    ours: String,
    old: String,
}

struct Note {
    layout: i32,
    entries: Vec<Entry>,
}

impl Note {
    fn read(home: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(home.join(NOTE)).ok()?;
        let mut lines = text.lines().map(str::to_owned);
        let layout = lines.next()?.parse().ok()?;
        let mut entries = Vec::new();
        while let Some(screen) = lines.next() {
            entries.push(Entry {
                screen,
                ours: lines.next()?,
                old: lines.next()?,
            });
        }
        Some(Self { layout, entries })
    }

    fn write(&self, home: &Path) -> Result<()> {
        if self.entries.is_empty() {
            let _ = std::fs::remove_file(home.join(NOTE));
            return Ok(());
        }
        let mut text = format!("{}\n", self.layout);
        for e in &self.entries {
            text += &format!("{}\n{}\n{}\n", e.screen, e.ours, e.old);
        }
        // Never half a note: it alone knows the old pictures.
        let part = home.join("behind.txt.part");
        std::fs::write(&part, text)?;
        Ok(std::fs::rename(part, home.join(NOTE))?)
    }
}

/// Sets the pictures of the screens that have one, and brings the old ones back on the
/// others. A picture the user chose in Windows since then stays.
fn change(home: &Path, desk: &dyn Desk, files: &[Option<String>]) -> Result<()> {
    let screens = desk.screens()?;
    let mut note = match Note::read(home) {
        Some(note) => note,
        None => Note {
            layout: desk.layout()?,
            entries: Vec::new(),
        },
    };
    let fresh = note.entries.is_empty();
    let mut returns = Vec::new();
    for (i, screen) in screens.iter().enumerate() {
        let now = desk.now(screen)?;
        let at = note.entries.iter().position(|e| e.screen == *screen);
        let ours = at.is_some_and(|at| same(&note.entries[at].ours, &now));
        let Some(file) = files.get(i).cloned().flatten() else {
            match at {
                Some(_) if ours => returns.push(screen.clone()),
                Some(at) => drop(note.entries.remove(at)),
                None => {}
            }
            continue;
        };
        // Set by us last time: the old picture is still the one from before that.
        let old = match at {
            Some(at) if ours => note.entries.remove(at).old,
            Some(at) => {
                note.entries.remove(at);
                now.clone()
            }
            None => now.clone(),
        };
        note.entries.push(Entry {
            screen: screen.clone(),
            ours: file.clone(),
            old: old.clone(),
        });
        // Before the change, so that the old picture is never forgotten.
        note.write(home)?;
        if let Err(e) = desk.set(Some(screen), &file) {
            note.entries.pop();
            if ours {
                note.entries.push(Entry {
                    screen: screen.clone(),
                    ours: now,
                    old,
                });
            }
            note.write(home)?;
            return Err(format!("Windows did not take the picture as its wallpaper: {e}").into());
        }
        // As Windows writes it.
        if let (Some(entry), Ok(now)) = (note.entries.last_mut(), desk.now(screen)) {
            entry.ours = now;
        }
        note.write(home)?;
    }
    give_back(home, desk, &mut note, &returns)?;
    if files.iter().any(Option::is_some) {
        // The pictures have exactly the size of their screens.
        if fresh || desk.layout()? != DWPOS_FILL.0 {
            desk.lay_out(DWPOS_FILL.0)?;
        }
    } else if note.entries.is_empty() && !returns.is_empty() && desk.layout()? == DWPOS_FILL.0 {
        desk.lay_out(note.layout)?;
    }
    sweep_in(home);
    Ok(())
}

fn give_back(home: &Path, desk: &dyn Desk, note: &mut Note, screens: &[String]) -> Result<()> {
    let is_one = |e: &&Entry| screens.contains(&e.screen);
    let olds: Vec<String> = note
        .entries
        .iter()
        .filter(is_one)
        .map(|e| e.old.clone())
        .collect();
    let gone = |old: &&String| !old.is_empty() && !Path::new(old).is_file();
    if let Some(old) = olds.iter().find(gone) {
        return Err(format!(
            "The old wallpaper of Windows is no longer there: {old}. Choose another one in Windows' settings."
        )
        .into());
    }
    // One picture across all screens comes back as one.
    let all = desk.screens()?.len() == olds.len();
    if let Some(old) = olds
        .first()
        .filter(|o| all && olds.iter().all(|x| same(x, o)))
    {
        desk.set(None, old)?;
    } else {
        for e in note.entries.iter().filter(is_one) {
            desk.set(Some(&e.screen), &e.old)?;
        }
    }
    note.entries.retain(|e| !screens.contains(&e.screen));
    note.write(home)
}

/// Removes the pictures the window made for Windows, except those in use.
pub fn sweep() {
    sweep_in(&home());
}

fn sweep_in(home: &Path) {
    let used = Note::read(home).map_or(Vec::new(), |n| n.entries);
    for entry in std::fs::read_dir(home).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours =
            name.starts_with("behind-") && (name.ends_with(".png") || name.ends_with(".png.part"));
        let path = entry.path().to_string_lossy().into_owned();
        if ours && !used.iter().any(|e| same(&e.ours, &path)) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only looks: `cargo test -- --ignored reads_the_real_desktop --nocapture`.
    #[test]
    #[ignore = "depends on the PC"]
    fn reads_the_real_desktop() {
        desktop::real_pixels().unwrap();
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let desk =
            Windows(unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }.unwrap());
        let screens = desk.screens().unwrap();
        assert_eq!(screens.len(), desktop::screens().len());
        for screen in &screens {
            println!("{:?} {}", desk.now(screen).unwrap(), desk.layout().unwrap());
        }
    }

    #[test]
    fn the_old_wallpapers_come_back() {
        let home = std::env::temp_dir().join(format!("lettermural-behind-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let file = |name: &str| {
            let path = home.join(name);
            std::fs::write(&path, "x").unwrap();
            path.to_string_lossy().into_owned()
        };
        let desk = StandIn {
            file: home.join(STAND_IN),
            screens: 2,
        };
        let (old, other) = (file("old.jpg"), file("other.jpg"));
        desk.set(Some("1"), &old).unwrap();
        desk.set(Some("2"), &other).unwrap();
        desk.lay_out(5).unwrap();
        let set = |files: &[Option<&String>]| {
            let files: Vec<_> = files.iter().map(|f| f.cloned()).collect();
            change(&home, &desk, &files)
        };
        let now = || [desk.now("1").unwrap(), desk.now("2").unwrap()];

        let (a, b) = (file("behind-1-1.png"), file("behind-2-1.png"));
        set(&[Some(&a), Some(&b)]).unwrap();
        assert_eq!((now(), desk.layout().unwrap()), ([a.clone(), b], 4));
        // Again: the first ones go, the old ones are still known.
        let (c, d) = (file("behind-1-2.png"), file("behind-2-2.png"));
        set(&[Some(&c), Some(&d)]).unwrap();
        assert!(!Path::new(&a).exists() && Path::new(&c).exists());
        // One screen is switched off.
        set(&[Some(&c), None]).unwrap();
        assert_eq!(now(), [c.clone(), other.clone()]);
        assert!(!Path::new(&d).exists());
        set(&[]).unwrap();
        assert_eq!((now(), desk.layout().unwrap()), ([old.clone(), other], 5));
        assert!(Note::read(&home).is_none() && !Path::new(&c).exists());

        // Chosen in Windows since: it stays, and is what comes back next time.
        let e = file("behind-1-3.png");
        set(&[Some(&e), None]).unwrap();
        let new = file("new.jpg");
        desk.set(Some("1"), &new).unwrap();
        set(&[]).unwrap();
        assert!(now()[0] == new && Note::read(&home).is_none());

        // The old one was deleted: ours stays instead of a black desktop.
        let f = file("behind-1-4.png");
        set(&[Some(&f), None]).unwrap();
        std::fs::remove_file(&new).unwrap();
        assert!(set(&[]).is_err() && now()[0] == f && Path::new(&f).exists());

        // A plain color has no picture.
        std::fs::remove_file(home.join(NOTE)).unwrap();
        desk.set(None, "").unwrap();
        let (g, h) = (file("behind-1-5.png"), file("behind-2-5.png"));
        set(&[Some(&g), Some(&h)]).unwrap();
        set(&[]).unwrap();
        assert_eq!(now(), ["", ""]);
        std::fs::remove_dir_all(home).unwrap();
    }
}
