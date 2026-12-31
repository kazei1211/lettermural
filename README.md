# Letterpane
Turns your own pictures and videos into ASCII and plays them behind the desktop icons of Windows 10 and 11.

**State: converter and wallpaper.** Both work from the command line; the settings window is the next step. Nothing to install yet.

## Wallpaper
`letterpane play FILE.lpw...` plays wallpaper files behind the icons: one file per screen, the main screen first, the last file on all others. `letterpane screens` lists the screens in that order, with the sizes to convert for; other sizes are scaled to fill.

- `--dim PERCENT` darkens the wallpaper so icons stay readable (0 to 90, default 15)
- The tray icon has Pause and Quit. Starting it again replaces the running wallpaper.
- It stands still on a covered screen, and everywhere when the PC is locked, the screens are off, a program fills a whole screen, or it runs on battery. Without a usable graphics card and over Remote Desktop it shows a still picture.
- Windows' own wallpaper is never changed. It is visible again after Quit.

## Converter
`letterpane convert FROM TO.lpw --screen 2560 1440` reads JPG, PNG and MP4 (H.264, up to 4K; at most 60 seconds are used).

- `--set ascii|blocks|dots`, `--size s|m|l`, `--contrast N`, `--focus X Y` (which part stays visible, 0 to 1)
- Colors: `--mono` (default), `--original`, or `--accent PICK,TOLERANCE,ACCENT[,LEFT,TOP,WIDTH,HEIGHT]`, for example `--accent c02020,0.3,2060ff` turns red into blue and leaves the rest plain
- Video: `--start SECONDS`, `--seconds N`, `--fps N`
- `letterpane frame FILE.lpw NUMBER PICTURE.bmp` shows one frame of the result

It limits itself to under 10 % of the processor and 1 GB of memory, and never uses the internet.

## Measuring
`letterpane sample FILE.lpw all|part|still WIDTH HEIGHT [FPS]` makes a made-up wallpaper with much, little or no movement.

- `tools/measure.ps1` measures graphics card, processor and memory (Nvidia only)
- `tools/clock.ps1` logs the card's clock and power second by second
- `tools/desktop-test.ps1` measures the visible wallpaper on an empty desktop

## Tests
`cargo test`, and `cargo test limits_hold -- --ignored` for the limits of the converter. `tools/play-test.ps1` tests the running wallpaper: pauses, menu, lost windows, leaks (build with `--release` first).

License: GPL-3.0-only
