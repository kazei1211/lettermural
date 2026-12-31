# Lettermural

Turns your own pictures and videos into ASCII letters, blocks or dots, and plays them as a live wallpaper behind the desktop icons of Windows.

**[Try it in the browser](https://lettermural.phamnguyen.dev)** · **[Download for Windows](https://github.com/kazei1211/lettermural/releases/latest)**

![The Lettermural window: a large preview of a fish drawn in letters, beside it the controls for characters, size and colors](https://lettermural.phamnguyen.dev/app.png)

- **Your files:** JPG, PNG and MP4 (H.264, up to 4K), with a section of up to an hour
- **Your look:** characters, size, contrast and zoom; no color, the original colors, or one color replaced by another, also only in a part of the picture
- **Every screen by itself:** its own picture and settings, the same on all, or switched off
- **Light:** the file is converted once, after that only stored letters are played
- **Private:** no account, no tracking, online only when you press the update buttons

> **Early version**, tested by one person on one PC with Windows 11. Not tried yet: Windows 10, a full day without a break, screens plugged in and out, other graphics cards. Please report what breaks under [Issues](https://github.com/kazei1211/lettermural/issues).

## Install

For Windows 10 22H2 and 11, 64-bit, from the [latest release](https://github.com/kazei1211/lettermural/releases/latest):

| File | |
|---|---|
| `lettermural-VERSION-setup.exe` | installs for your user account, without administrator rights |
| `lettermural-VERSION.zip` | a single program that runs from any folder: unpack it, then start it |

**Windows will warn you**, because the files are not signed: a certificate costs money every year. "More info", then "Run anyway" starts them. To check that a download is unchanged, compare `Get-FileHash FILE` in PowerShell with `SHA256SUMS.txt` on the release page.

**Update:** "Settings", then "Check for updates". Version 0.1.0 cannot do this yet: install the new version over it.

**Uninstall** in Windows' settings; it asks before it deletes your settings and converted wallpapers. For the single program: `lettermural remove --all`, then delete the file. Your original pictures and videos are never touched.

## Use

1. Start Lettermural and drop in a picture or video.
2. Adjust it in the live preview. Drag to choose the visible part, the wheel zooms.
3. Press Apply. The desktop does not change before that, and afterwards you can close the window.

- **Videos:** the timeline below the preview chooses the section that becomes the wallpaper.
- **More screens:** "All" shows them as they lie on the desktop. Without the check "Use on screen 2" that screen shows what is behind, usually the wallpaper of Windows. Screens are told apart by their place: after unplugging one, look whether the right one is switched off.
- **Settings:** light and dark colors, themes, start with Windows, opening and animations. "Back to home" or Esc leads back.
- **Tray icon:** a click opens the window; its menu has Pause, Settings and Quit. After Quit the wallpaper of Windows, which is never changed, is visible again.

The wallpaper stands still where nobody sees it: on a covered screen, and everywhere while a program fills a whole screen, the PC is locked, the screens are off, or it runs on battery. Without a usable graphics card and over Remote Desktop it shows a still picture.

## What it costs

| While it plays | Measured | Limit |
|---|---|---|
| Graphics card | 0.22 % | 0.5 % |
| Processor | 0.17 % | 0.5 % |
| Memory of its own | 3.4 MB | 5 MB |

Highest values of short runs on one PC (Core i5-11400F, RTX 3070 Ti, two screens, 15 pictures a second); the [website](https://lettermural.phamnguyen.dev/#cost) says how they were measured. Converting stays under 10 % of the processor and 1 GB of memory.

## Privacy and security

- **Internet:** used only after you press "Check for updates" or "Update", by a process of its own, encrypted and only to GitHub. Nothing about you, your files or your settings is sent.
- **Your files** are opened only by separate processes with limits on memory and processor, which can start no other program. They use the readers of Windows. It is not a full sandbox: they run with the rights of your account, so keep Windows up to date.
- **Updates** are compared with their checksum. That finds a damaged download, but the checksum comes from the same page, so it does not protect against somebody who took over that page.
- **On your PC:** settings and converted wallpapers are in `%LOCALAPPDATA%\Lettermural`; "Start with Windows" adds one entry for your user account. Libraries are loaded only from Windows' own folder.

Found a hole? Please report it privately: "Security" on GitHub, "Report a vulnerability".

## Command line

| `lettermural` … | |
|---|---|
| without a command | opens the window |
| `start`, `quit` | plays what was applied last, ends the wallpaper |
| `screens` | lists the sizes of the screens, the main screen first |
| `convert FROM TO.lpw --screen 2560 1440` | converts a picture or video |
| `play FILE.lpw...` | plays converted files: one per screen, the last one on all others |
| `frame FILE.lpw NUMBER PICTURE.bmp` | saves one picture of a converted file |
| `remove [--all]` | ends the wallpaper and the start with Windows; `--all` also deletes settings and converted wallpapers |

Options of `convert`:

- `--set ascii|blocks|dots`, `--size s|m|l`, `--contrast N`, `--focus X Y` (which part stays visible, 0 to 1), `--zoom N` (1 to 5)
- Colors: `--mono` (default), `--original`, or `--accent PICK,TOLERANCE,ACCENT[,LEFT,TOP,WIDTH,HEIGHT]`. For example `--accent c02020,0.3,2060ff` turns red into blue and leaves the rest plain.
- Video: `--start SECONDS`, `--seconds N` (60 if nothing is said, at most an hour), `--fps N`

`play` also takes `--dim PERCENT` (0 to 90, default 15), which darkens the wallpaper so that icons stay readable.

PowerShell shows the output but does not wait for it, because the program has windows. In scripts send it through a pipe: `lettermural screens | ForEach-Object { $_ }`.

## Development

Written in Rust with [Slint](https://slint.dev) for the window and Direct3D 11 for the wallpaper. `cargo build --release` needs Rust and the C++ build tools of Visual Studio. [DESIGN.md](DESIGN.md) holds the rules for the look.

| Where | What |
|---|---|
| `src/window.rs`, `src/window/`, `ui/` | the window |
| `src/play.rs`, `src/render.rs` | the wallpaper |
| `src/convert.rs`, `src/media.rs`, `src/letters.rs` | reading and converting files |
| `src/pack.rs` | the file format `.lpw` |
| `src/update.rs` | updates, the only part that goes online |

**Tests.** `cargo test`, and `cargo test limits_hold -- --ignored` for the limits of the converter. After `cargo build --release` these scripts work the real program, with settings of their own; a wallpaper you have running is left alone:

- `tools/window-test.ps1`: the window
- `tools/play-test.ps1`: the running wallpaper, its pauses, menu and leaks
- `tools/update-test.ps1`: the update, against a stand-in for GitHub
- `tools/setup-test.ps1`: installing and uninstalling; refuses to run where Lettermural is installed

`LETTERMURAL_EXE` names another program file, `LETTERMURAL_HOME` another settings folder, and `LETTERMURAL_STILL` acts as if Windows' animation effects were off.

**Measuring.** `tools/desktop-test.ps1` measures the wallpaper on an empty desktop, `tools/measure.ps1` graphics card, processor and memory (Nvidia only), `tools/clock.ps1` the clock and power of the card. `lettermural sample FILE.lpw all|part|still WIDTH HEIGHT [FPS]` makes a wallpaper with much, little or no movement for them.

**Releasing.** `tools/release.ps1` (needs [Inno Setup 6](https://jrsoftware.org/isinfo.php)) builds the installer, the zip and the checksums into `target/release-files`. The app looks for `lettermural-VERSION.zip` and `SHA256SUMS.txt` in the newest release, so these names must stay.

## License

[GPL-3.0-only](LICENSE). The licenses of the libraries come with every download, in `THIRD-PARTY.txt`.
