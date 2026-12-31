# Letterpane
Turns your own pictures and videos into ASCII and plays them behind the desktop icons of Windows 10 and 11.

**State: prototype.** It plays made-up moving characters for a few seconds to measure what that costs. Nothing to install yet.

- `cargo run --release` shows it for 20 seconds. Options: `--seconds N --fps N --cell W H --kind all|part|still --whole --ignore-cover`
- `tools/measure.ps1` measures graphics card, processor and memory (Nvidia only)
- `tools/clock.ps1` logs the card's clock and power second by second
- `tools/desktop-test.ps1` measures the visible wallpaper on an empty desktop

License: GPL-3.0-only
