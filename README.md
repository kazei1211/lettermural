# Letterpane
Turns your own pictures and videos into ASCII and plays them behind the desktop icons of Windows 10 and 11.

**State: converter and prototype.** The converter makes finished wallpaper files; playing them behind the icons is the next step. Nothing to install yet.

## Converter
`letterpane convert FROM TO.lpw --screen 2560 1440` reads JPG, PNG and MP4 (H.264, up to 4K; at most 60 seconds are used).

- `--set ascii|blocks|dots`, `--size s|m|l`, `--contrast N`, `--focus X Y` (which part stays visible, 0 to 1)
- Colors: `--mono` (default), `--original`, or `--accent PICK,TOLERANCE,ACCENT[,LEFT,TOP,WIDTH,HEIGHT]`, for example `--accent c02020,0.3,2060ff` turns red into blue and leaves the rest plain
- Video: `--start SECONDS`, `--seconds N`, `--fps N`
- `letterpane frame FILE.lpw NUMBER PICTURE.bmp` shows one frame of the result

It limits itself to under 10 % of the processor and 1 GB of memory, and never uses the internet.

## Prototype
`letterpane` alone plays made-up moving characters behind the icons for 20 seconds, to measure what that costs. Options: `--seconds N --fps N --cell W H --kind all|part|still --whole --ignore-cover`

- `tools/measure.ps1` measures graphics card, processor and memory (Nvidia only)
- `tools/clock.ps1` logs the card's clock and power second by second
- `tools/desktop-test.ps1` measures the visible wallpaper on an empty desktop

## Tests
`cargo test`, and `cargo test limits_hold -- --ignored` for the limits of the converter.

License: GPL-3.0-only
