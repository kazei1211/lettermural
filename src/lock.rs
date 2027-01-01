//! The picture of Windows' lock screen: sets one and brings the old one back.
//! Only after a click; a process of its own, as Windows may take its time.

use crate::settings::{home, test_home};
use std::error::Error;
use std::path::Path;
use windows::Foundation::Uri;
use windows::Storage::StorageFile;
use windows::System::UserProfile::LockScreen;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::HSTRING;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub const USAGE: &str = "lettermural lock PICTURE.png | --back";
/// Two lines: the picture that was set, and the one before it.
const NOTE: &str = "lock.txt";
/// Tests write here instead of changing the lock screen of the user.
const STAND_IN: &str = "lock-test.txt";
const REFUSED: &str = "Windows did not take the picture for the lock screen. Save it as a PNG and choose it in Windows' settings: Personalization, Lock screen.";

pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    match args.next().as_deref() {
        Some("--back") => back(),
        Some(file) => {
            ready();
            set_in(&home(), file, now(), put)
        }
        None => Err(USAGE.into()),
    }
}

/// There is an old picture to bring back.
pub fn kept() -> bool {
    home().join(NOTE).is_file()
}

pub fn back() -> Result<()> {
    ready();
    back_in(&home(), now(), put)
}

fn ready() {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn now() -> Option<String> {
    if let Some(home) = test_home() {
        return std::fs::read_to_string(home.join(STAND_IN)).ok();
    }
    path_of(&LockScreen::OriginalImageFile().ok()?)
}

fn path_of(uri: &Uri) -> Option<String> {
    // Not Path(), which spoils all letters beyond ASCII.
    let raw = uri.RawUri().ok()?.to_string_lossy();
    let path = raw.strip_prefix("file:")?;
    let path = path.strip_prefix("///").unwrap_or(path);
    Some(plain(path).unwrap_or(path.into()).replace('/', "\\"))
}

/// %20 and the like become letters again.
fn plain(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut out = parts.next()?.as_bytes().to_vec();
    for part in parts {
        out.push(u8::from_str_radix(part.get(..2)?, 16).ok()?);
        out.extend(&part.as_bytes()[2..]);
    }
    String::from_utf8(out).ok()
}

/// The path comes back as Windows writes it.
fn put(file: &str) -> Result<String> {
    if let Some(home) = test_home() {
        std::fs::write(home.join(STAND_IN), file)?;
        return Ok(file.into());
    }
    let set = || {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(file))?.join()?;
        LockScreen::SetImageFileAsync(&file)?.join()?;
        file.Path()
    };
    Ok(set()
        .map_err(|_: windows::core::Error| REFUSED)?
        .to_string_lossy())
}

pub fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn note(home: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(home.join(NOTE)).ok()?;
    let mut lines = text.lines().map(str::to_owned);
    Some((lines.next()?, lines.next()?))
}

fn set_in(
    home: &Path,
    file: &str,
    now: Option<String>,
    put: impl Fn(&str) -> Result<String>,
) -> Result<()> {
    let before = note(home);
    // Set by us last time: the old picture is still the one from before that.
    let old = match &before {
        Some((ours, old)) if now.as_ref().is_none_or(|n| same(n, ours)) => Some(old.clone()),
        _ => now,
    };
    let write = |ours: &str| match &old {
        Some(old) => std::fs::write(home.join(NOTE), format!("{ours}\n{old}\n")),
        None => Ok(()),
    };
    // Before the change, so that the old picture is never forgotten.
    write(file)?;
    match put(file) {
        Ok(ours) => write(&ours)?,
        Err(e) => {
            let _ = match before {
                Some((ours, old)) => std::fs::write(home.join(NOTE), format!("{ours}\n{old}\n")),
                None => std::fs::remove_file(home.join(NOTE)),
            };
            return Err(e);
        }
    }
    sweep(home, file);
    Ok(())
}

fn back_in(home: &Path, now: Option<String>, put: impl Fn(&str) -> Result<String>) -> Result<()> {
    let (ours, old) = note(home).ok_or("There is no old lock screen picture to put back.")?;
    let changed = now.is_some_and(|n| !same(&n, &ours));
    if !changed {
        if !Path::new(&old).is_file() {
            return Err(format!("The old lock screen picture is no longer there: {old}").into());
        }
        put(&old)?;
    }
    std::fs::remove_file(home.join(NOTE))?;
    sweep(home, "");
    if changed {
        return Err("The lock screen has another picture by now. It stays.".into());
    }
    Ok(())
}

/// Removes the pictures the window made for the lock screen, except one.
fn sweep(home: &Path, keep: &str) {
    for entry in std::fs::read_dir(home).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = name.starts_with("lock-") && name.ends_with(".png");
        if ours && !same(&entry.path().to_string_lossy(), keep) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn the_old_picture_comes_back() {
        let home = std::env::temp_dir().join(format!("lettermural-lock-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let file = |name: &str| {
            let path = home.join(name);
            std::fs::write(&path, "x").unwrap();
            path.to_string_lossy().into_owned()
        };
        let (old, one) = (file("old.jpg"), file("lock-1.png"));
        let screen = RefCell::new(old.clone());
        let now = || Some(screen.borrow().clone());
        let put = |f: &str| {
            *screen.borrow_mut() = f.to_uppercase();
            Ok(f.to_uppercase())
        };
        let refuse = |_: &str| Err("no".into());

        assert!(set_in(&home, &one, now(), refuse).is_err());
        assert!(note(&home).is_none(), "nothing was changed");

        set_in(&home, &one, now(), put).unwrap();
        let two = file("lock-2.png");
        set_in(&home, &two, now(), put).unwrap();
        assert!(!Path::new(&one).exists() && Path::new(&two).exists());
        assert!(back_in(&home, now(), refuse).is_err() && note(&home).is_some());
        back_in(&home, now(), put).unwrap();
        assert!(same(&screen.borrow(), &old) && note(&home).is_none());
        assert!(!Path::new(&two).exists() && Path::new(&old).exists());

        // Chosen by the user since: it stays.
        set_in(&home, &file("lock-3.png"), now(), put).unwrap();
        *screen.borrow_mut() = "C:\\new.jpg".into();
        assert!(back_in(&home, now(), put).is_err());
        assert_eq!(
            (now().unwrap().as_str(), note(&home)),
            ("C:\\new.jpg", None)
        );
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn addresses_become_paths() {
        for (address, path) in [
            (
                "file:///C:/WINDOWS/Web/img100.jpg",
                "C:\\WINDOWS\\Web\\img100.jpg",
            ),
            (
                "file:///C:/a%20b/%C3%BC%20100%25.png",
                "C:\\a b\\ü 100%.png",
            ),
            ("file:///C:/ü 100%.png", "C:\\ü 100%.png"),
            ("file://server/share/a.png", "\\\\server\\share\\a.png"),
        ] {
            let uri = Uri::CreateUri(&address.into()).unwrap();
            assert_eq!(path_of(&uri).unwrap(), path);
        }
    }
}
