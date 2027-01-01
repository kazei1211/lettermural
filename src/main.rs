//! Turns pictures and videos into character wallpapers and plays them behind
//! the desktop icons. Without a command: the settings window.
#![windows_subsystem = "windows"]

mod autostart;
mod behind;
mod colors;
mod convert;
mod desktop;
mod glyphs;
mod letters;
mod lock;
mod media;
mod mosaic;
mod pack;
mod play;
mod preview;
mod render;
mod scene;
mod settings;
mod shrink;
mod tiles;
mod update;
mod window;

use windows::Win32::System::Console::*;
use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
};

/// Shows the output in the console the program was started from. A program
/// with windows gets none by itself; output sent to a file or program stays.
fn console() {
    unsafe {
        if GetStdHandle(STD_OUTPUT_HANDLE).is_ok_and(|h| !h.is_invalid()) {
            return;
        }
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    // Libraries come from Windows only, never from the folder the program lies in, which
    // may be Downloads. build.rs does the same for those loaded before this line.
    if let Err(e) = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } {
        eprintln!("{e}");
        std::process::exit(1);
    }
    let mut args = std::env::args().skip(1);
    let command = args.next();
    if command.is_some() {
        console();
    }
    let result = match command.as_deref() {
        None => window::run(None),
        // After an update, with the number of the process it takes the place of.
        Some("updated") => window::run(args.next().and_then(|a| a.parse().ok())),
        Some("update") => update::run(args),
        Some("play") => play::run(args),
        Some("start") => play::start(),
        Some("quit") => play::quit(),
        Some("remove") => play::remove(args.next().as_deref() == Some("--all")),
        Some("lock") => lock::run(args),
        Some("behind") => behind::run(args),
        Some("look") => convert::look(args),
        Some("film") => convert::film(args),
        Some("strip") => convert::strip(args),
        Some("convert") => convert::run(args),
        Some("frame") => convert::frame(args),
        Some("sample") => scene::run(args),
        Some("screens") => desktop::print_screens(),
        _ => {
            eprintln!(
                "lettermural\n{}\n{}\nlettermural start | screens | quit | remove [--all]\n{}\n{}\n{}",
                play::USAGE,
                convert::USAGE,
                scene::USAGE,
                lock::USAGE,
                behind::USAGE
            );
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
