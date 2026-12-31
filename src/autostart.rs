//! "Start with Windows": one entry for this user, no administrator rights.

use crate::settings::test_home;
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, Result, w};

const NAME: PCWSTR = w!("Lettermural");

/// Tests write beside the real place, so nothing starts because of them.
fn place() -> PCWSTR {
    if test_home().is_some() {
        w!("Software\\Lettermural-Test")
    } else {
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run")
    }
}

fn command() -> HSTRING {
    let program = std::env::current_exe().unwrap_or_default();
    format!("\"{}\" start", program.display()).into()
}

pub fn is_on() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            place(),
            NAME,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
        .is_ok()
    }
}

pub fn set(on: bool) -> Result<()> {
    unsafe {
        if on {
            let text = command();
            // With the zero at its end.
            let bytes = (text.len() as u32 + 1) * 2;
            let data = Some(text.as_ptr().cast());
            RegSetKeyValueW(HKEY_CURRENT_USER, place(), NAME, REG_SZ.0, data, bytes).ok()
        } else {
            match RegDeleteKeyValueW(HKEY_CURRENT_USER, place(), NAME) {
                ERROR_FILE_NOT_FOUND => Ok(()),
                other => other.ok(),
            }
        }
    }
}

/// The program was moved since: point to the new place.
pub fn refresh() {
    if is_on() {
        let _ = set(true);
    }
}
