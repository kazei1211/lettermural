//! Turns pictures and videos into character wallpapers and plays them behind
//! the desktop icons.

mod convert;
mod desktop;
mod glyphs;
mod letters;
mod media;
mod pack;
mod play;
mod render;
mod scene;
mod shrink;

fn main() {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("play") => play::run(args),
        Some("convert") => convert::run(args),
        Some("frame") => convert::frame(args),
        Some("sample") => scene::run(args),
        Some("screens") => desktop::print_screens(),
        _ => {
            eprintln!(
                "{}\n{}\nletterpane screens\n{}",
                play::USAGE,
                convert::USAGE,
                scene::USAGE
            );
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
