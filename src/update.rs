//! `lettermural update`: the only part that goes online, in a process of its own and only
//! after a click in the settings. It asks GitHub for the newest version, and fetches it.

use crate::settings::test_home;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::{HSTRING, PCWSTR, w};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const RELEASES: &str = "/kazei1211/lettermural/releases";
const PROGRAM: &str = "lettermural.exe";
const TEXTS: [&str; 2] = ["LICENSE.txt", "THIRD-PARTY.txt"];
/// The zip has 7 MB today.
const MOST: usize = 64 << 20;

pub type Version = [u16; 3];

/// Only three numbers: the text becomes part of an address and of file names.
pub fn version(text: &str) -> Option<Version> {
    let mut parts = text.split('.').map(|p| {
        let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| p.parse().ok()).flatten()
    });
    let found = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(found)
}

pub fn name([a, b, c]: Version) -> String {
    format!("{a}.{b}.{c}")
}

pub fn is_newer(other: Version) -> bool {
    version(env!("CARGO_PKG_VERSION")).is_some_and(|own| other > own)
}

/// Tests have a server on this computer; nothing else can be asked instead of GitHub.
fn test_port() -> Option<u16> {
    test_home()?;
    std::env::var("LETTERMURAL_UPDATES").ok()?.parse().ok()
}

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self> {
        if handle.is_null() {
            return Err(offline(windows::core::Error::from_thread()));
        }
        Ok(Self(handle))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

fn offline(e: windows::core::Error) -> Box<dyn std::error::Error> {
    // The number tells apart no connection, a bad certificate and so on.
    let code = e.code().0 & 0xFFFF;
    format!("GitHub cannot be reached ({code}). Check the internet connection and try again.")
        .into()
}

/// An answer whose body was not read yet. The handles must live as long as it, and close
/// in this order.
struct Answer {
    request: Handle,
    _server: Handle,
    _session: Handle,
}

impl Answer {
    /// Always encrypted, with the certificate checked by Windows.
    fn to(path: &str, follow: bool) -> Result<Self> {
        let port = test_port();
        let (host, number, flags) = match port {
            Some(port) => (w!("127.0.0.1"), port, WINHTTP_OPEN_REQUEST_FLAGS(0)),
            None => (w!("github.com"), 443, WINHTTP_FLAG_SECURE),
        };
        unsafe {
            let none = PCWSTR::null();
            let proxy = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
            let session = Handle::new(WinHttpOpen(w!("Lettermural"), proxy, none, none, 0))?;
            WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 30_000)?;
            let server = Handle::new(WinHttpConnect(session.0, host, number, 0))?;
            let path = HSTRING::from(path);
            let request = Handle::new(WinHttpOpenRequest(
                server.0,
                w!("GET"),
                &path,
                none,
                none,
                std::ptr::null(),
                flags,
            ))?;
            if !follow {
                let off = WINHTTP_DISABLE_REDIRECTS.to_ne_bytes();
                WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&off))?;
            }
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(offline)?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(offline)?;
            Ok(Self {
                request,
                _server: server,
                _session: session,
            })
        }
    }

    fn header(&self, which: u32) -> Option<String> {
        let mut text = [0u16; 2048];
        let mut bytes = size_of_val(&text) as u32;
        let to = Some(text.as_mut_ptr().cast());
        unsafe {
            let none = PCWSTR::null();
            WinHttpQueryHeaders(
                self.request.0,
                which,
                none,
                to,
                &mut bytes,
                std::ptr::null_mut(),
            )
            .ok()?;
        }
        String::from_utf16(&text[..bytes as usize / 2]).ok()
    }

    fn body(self, most: usize, say: &dyn Fn(usize)) -> Result<Vec<u8>> {
        if self.header(WINHTTP_QUERY_STATUS_CODE).as_deref() != Some("200") {
            return Err("GitHub does not have the files of this version.".into());
        }
        let length = self.header(WINHTTP_QUERY_CONTENT_LENGTH);
        let length: Option<usize> = length.and_then(|l| l.parse().ok());
        let (mut all, mut part, mut told) = (Vec::new(), vec![0u8; 1 << 16], 0);
        loop {
            let mut got = 0;
            let to = part.as_mut_ptr().cast();
            unsafe { WinHttpReadData(self.request.0, to, part.len() as u32, &mut got) }
                .map_err(offline)?;
            if got == 0 {
                return Ok(all);
            }
            all.extend(&part[..got as usize]);
            if all.len() > most {
                return Err("The download is larger than it can be.".into());
            }
            if let Some(length) = length.filter(|l| *l > 0) {
                let percent = (all.len() * 100 / length).min(100);
                if percent > told {
                    told = percent;
                    say(percent);
                }
            }
        }
    }
}

/// GitHub answers with the address of the newest release, which ends with its version.
fn latest() -> Result<Version> {
    let answer = Answer::to(&format!("{RELEASES}/latest"), false)?;
    answer
        .header(WINHTTP_QUERY_LOCATION)
        .and_then(|to| version(to.rsplit_once("/tag/v")?.1))
        .ok_or_else(|| "GitHub gave an answer Lettermural does not understand.".into())
}

fn sha256(data: &[u8]) -> Result<String> {
    let mut hash = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }.ok()?;
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// The checksum of a file in a list as `sha256sum` writes it.
fn listed<'a>(sums: &'a str, file: &str) -> Option<&'a str> {
    let mut lines = sums.lines().filter_map(|l| l.split_once("  "));
    lines.find(|(_, name)| *name == file).map(|(sum, _)| sum)
}

/// Where the new files wait. Beside the program, so that they only have to be renamed.
fn waiting(program: &Path) -> PathBuf {
    program.with_file_name("lettermural-update")
}

fn get(new: Version) -> Result<()> {
    let version = name(new);
    let file = format!("lettermural-{version}.zip");
    let place = format!("{RELEASES}/download/v{version}");
    let sums = Answer::to(&format!("{place}/SHA256SUMS.txt"), true)?.body(1 << 16, &|_| {})?;
    let sums = String::from_utf8(sums)?;
    let right = listed(&sums, &file).ok_or("GitHub does not have the files of this version.")?;
    let zip = Answer::to(&format!("{place}/{file}"), true)?.body(MOST, &|p| println!("{p} %"))?;
    if sha256(&zip)? != right {
        return Err("The download is damaged, nothing was changed. Try again.".into());
    }
    let folder = waiting(&std::env::current_exe()?);
    let _ = std::fs::remove_dir_all(&folder);
    let denied = |e| format!("The folder of the program cannot be written to: {e}");
    std::fs::create_dir(&folder).map_err(denied)?;
    let packed = folder.join(&file);
    std::fs::write(&packed, &zip).map_err(denied)?;
    // Windows' own; only the files named here are unpacked.
    let mut system = [0u16; 260];
    let length = unsafe { GetSystemDirectoryW(Some(&mut system)) } as usize;
    let tar = Path::new(&String::from_utf16(&system[..length])?).join("tar.exe");
    let done = std::process::Command::new(tar)
        .arg("-xf")
        .arg(&packed)
        .arg("-C")
        .arg(&folder)
        .arg(PROGRAM)
        .args(TEXTS)
        .creation_flags(CREATE_NO_WINDOW.0)
        .output()?;
    if !done.status.success() || !folder.join(PROGRAM).is_file() {
        let _ = std::fs::remove_dir_all(&folder);
        return Err("The download cannot be unpacked, nothing was changed.".into());
    }
    Ok(())
}

pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    match (args.next().as_deref(), args.next()) {
        (Some("check"), None) => println!("latest {}", name(latest()?)),
        (Some("get"), Some(v)) => {
            get(version(&v).ok_or("No version.")?)?;
            println!("done");
        }
        _ => return Err("lettermural update check | get VERSION".into()),
    }
    Ok(())
}

fn old(program: &Path) -> PathBuf {
    let mut name = program.as_os_str().to_owned();
    name.push(".old");
    name.into()
}

/// Puts the fetched program in the place of this one, which goes on running from its new
/// name. If that fails everything is as before.
pub fn swap(program: &Path) -> std::io::Result<()> {
    let (folder, old) = (waiting(program), old(program));
    std::fs::rename(program, &old)?;
    if let Err(e) = std::fs::rename(folder.join(PROGRAM), program) {
        std::fs::rename(&old, program)?;
        return Err(e);
    }
    for text in TEXTS {
        let own = program.with_file_name(text);
        if own.is_file() {
            let _ = std::fs::rename(folder.join(text), own);
        }
    }
    let _ = std::fs::remove_dir_all(folder);
    Ok(())
}

/// What an update or a broken off download left.
pub fn tidy() {
    if let Ok(program) = std::env::current_exe() {
        let _ = std::fs::remove_file(old(&program));
        let _ = std::fs::remove_dir_all(waiting(&program));
    }
}

/// Windows' list of programs shows the version the installer wrote.
pub fn tell_windows() {
    let place = w!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{6E0B5E0B-7B0A-4C39-9E2D-3F6E3B0E9A41}_is1"
    );
    let mut text = [0u16; 1024];
    let mut bytes = size_of_val(&text) as u32;
    let to = Some(text.as_mut_ptr().cast());
    let found = unsafe {
        let name = w!("InstallLocation");
        RegGetValueW(
            HKEY_CURRENT_USER,
            place,
            name,
            RRF_RT_REG_SZ,
            None,
            to,
            Some(&mut bytes),
        )
    };
    let folder = String::from_utf16_lossy(&text[..(bytes as usize / 2).saturating_sub(1)]);
    let own = std::env::current_exe().unwrap_or_default();
    // Another copy than the installed one says nothing about it.
    if found.is_err() || own.parent() != Some(Path::new(folder.trim_end_matches('\\'))) {
        return;
    }
    for (name, value) in [
        (w!("DisplayName"), "Lettermural"),
        (w!("DisplayVersion"), env!("CARGO_PKG_VERSION")),
    ] {
        let value = HSTRING::from(value);
        let bytes = (value.len() as u32 + 1) * 2;
        let data = Some(value.as_ptr().cast());
        let _ = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, place, name, REG_SZ.0, data, bytes) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(version("0.10.2"), Some([0, 10, 2]));
        assert!(version("0.10.0") > version("0.9.9"));
        for wrong in [
            "",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.+2.3",
            "1..3",
            "1.2.3/..",
            "1.2.70000",
        ] {
            assert_eq!(version(wrong), None, "{wrong}");
        }
        assert!(!is_newer(version(env!("CARGO_PKG_VERSION")).unwrap()));
        assert!(!is_newer([0, 0, 9]));
    }

    #[test]
    fn checksums() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(sha256(b"").unwrap(), empty);
        let sums = format!("aa  a.zip.old\n{empty}  a.zip\n");
        assert_eq!(listed(&sums, "a.zip"), Some(empty));
        assert_eq!(listed(&sums, "b.zip"), None);
    }

    #[test]
    fn swaps_or_changes_nothing() {
        let folder = std::env::temp_dir().join(format!("lm-swap-{}", std::process::id()));
        let program = folder.join("my copy.exe");
        std::fs::create_dir_all(waiting(&program)).unwrap();
        std::fs::write(&program, "one").unwrap();
        assert!(swap(&program).is_err());
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "one");
        std::fs::write(waiting(&program).join(PROGRAM), "two").unwrap();
        swap(&program).unwrap();
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(old(&program)).unwrap(), "one");
        assert!(!waiting(&program).exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
