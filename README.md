# Lettermural
Turns your own pictures and videos into ASCII and plays them behind the desktop icons of Windows 10 and 11.

Try it in the browser: https://lettermural.phamnguyen.dev

## Download
From [Releases](https://github.com/kazei1211/lettermural/releases), for Windows 10 22H2 and 11, 64-bit:

- `lettermural-VERSION-setup.exe` installs for your user account, without administrator rights
- `lettermural-VERSION.zip` holds `lettermural.exe`, which runs from any folder: unpack it, then start it

**Windows will warn you**, because the files are not signed: a certificate costs money every year. "More info", then "Run anyway" starts them. To check that a download is unchanged, compare `Get-FileHash FILE` in PowerShell with `SHA256SUMS.txt` on the release page. Or build it yourself: `cargo build --release`.

Uninstall in Windows' settings; it asks before it deletes your settings and converted wallpapers. For the single file: `lettermural remove --all`, then delete the file. Your original pictures and videos are never touched.

Early version, tested by one person on one PC with Windows 11. Not tried yet: Windows 10, a full day without a break, screens plugged in and out, other graphics cards. Please report what breaks under [Issues](https://github.com/kazei1211/lettermural/issues).

## Settings window
Start `lettermural` without a command. Drop in a picture or video, adjust it in the live preview, press Apply. The desktop does not change before that, and closing the window leaves the wallpaper running. Its look is described in [DESIGN.md](DESIGN.md).

- Files are opened only by separate processes with limits on memory and processor. The original stays where it is.
- Settings and converted wallpapers: `%LOCALAPPDATA%\Lettermural`. "Start with Windows" adds one entry for the current user.
- `lettermural start` plays what was applied last, `lettermural quit` ends the wallpaper.
- The preview of a video plays while the window is in front. In the timeline below it you look around in the video and choose the section that becomes the wallpaper, up to the full length (at most an hour).
- Drag the preview to choose the visible part, the wheel zooms. "All" shows all screens as they lie on the desktop.
- With more than one screen, "Use on screen 2" switches Lettermural off for that screen alone. After Apply it shows what is behind, usually the wallpaper of Windows, and costs nothing. A new screen is on.
- "Settings" ("Back to home" or Esc leaves it) has light and dark colors, themes, the start with Windows, the opening, animations, version, updates and the link to GitHub.
- "Check for updates" asks GitHub for the newest version; "Update" fetches it, compares its checksum, puts it in place and starts the window and the wallpaper again. Lettermural goes online only when you press these two buttons, and sends nothing about you, your files or your settings.
- The small "Original" beside the preview shows the same part of the file, for a video the same moment.
- The first start plays a short opening (2 s), later ones only its end (0.55 s); any key, click or dropped file ends it. Reading, converting and putting it on the desktop share one tile animation with the share done. With Windows' "Animation effects" off, or "Reduced" in Settings, there is no opening and the tiles stand still.

## Wallpaper
`lettermural play FILE.lpw...` plays wallpaper files behind the icons: one file per screen, the main screen first, the last file on all others. `lettermural screens` lists the screens in that order, with the sizes to convert for; other sizes are scaled to fill.

- `--dim PERCENT` darkens the wallpaper so icons stay readable (0 to 90, default 15)
- A click on the tray icon opens the settings; its menu has Pause, Settings and Quit. Starting it again replaces the running wallpaper.
- It stands still on a covered screen, and everywhere when the PC is locked, the screens are off, a program fills a whole screen, or it runs on battery. Without a usable graphics card and over Remote Desktop it shows a still picture.
- Windows' own wallpaper is never changed. It is visible again after Quit.

## Converter
`lettermural convert FROM TO.lpw --screen 2560 1440` reads JPG, PNG and MP4 (H.264, up to 4K; 60 seconds if nothing else is said, at most an hour).

- `--set ascii|blocks|dots`, `--size s|m|l`, `--contrast N`, `--focus X Y` (which part stays visible, 0 to 1), `--zoom N` (1 to 5)
- Colors: `--mono` (default), `--original`, or `--accent PICK,TOLERANCE,ACCENT[,LEFT,TOP,WIDTH,HEIGHT]`, for example `--accent c02020,0.3,2060ff` turns red into blue and leaves the rest plain
- Video: `--start SECONDS`, `--seconds N`, `--fps N`
- `lettermural frame FILE.lpw NUMBER PICTURE.bmp` shows one frame of the result

It limits itself to under 10 % of the processor and 1 GB of memory, and never uses the internet.

The program has windows, so PowerShell shows its output but does not wait for it. In scripts send it through a pipe: `lettermural screens | ForEach-Object { $_ }`.

## Measuring
`lettermural sample FILE.lpw all|part|still WIDTH HEIGHT [FPS]` makes a made-up wallpaper with much, little or no movement.

- `tools/measure.ps1` measures graphics card, processor and memory (Nvidia only)
- `tools/clock.ps1` logs the card's clock and power second by second
- `tools/desktop-test.ps1` measures the visible wallpaper on an empty desktop

## Security
- No account, no tracking, no administrator rights. The internet is used only by a process of its own, after you press "Check for updates" or "Update", always encrypted and only to GitHub. The checksum finds a damaged download; it comes from the same page, so it does not protect against somebody who took over that page.
- Pictures and videos are opened with the readers of Windows, in a separate process that may use 1 GB of memory and 10 % of the processor and start no other program. It is not a full sandbox: it runs with the rights of your account, so keep Windows up to date.
- Libraries are loaded from Windows' own folder only.
- Found a hole? Please report it privately: "Security" on GitHub, "Report a vulnerability".

## Releasing
`tools/release.ps1` (needs [Inno Setup 6](https://jrsoftware.org/isinfo.php)) builds the installer, the zip and the checksums into `target/release-files`. `tools/setup-test.ps1` installs, updates and uninstalls it with settings of its own. `tools/update-test.ps1` tests the update inside the app against a stand-in for GitHub; the app looks for `lettermural-VERSION.zip` and `SHA256SUMS.txt` in the newest release, so these names must stay.

## Tests
`cargo test`, and `cargo test limits_hold -- --ignored` for the limits of the converter. `tools/play-test.ps1` tests the running wallpaper: pauses, menu, lost windows, leaks; `tools/window-test.ps1` tests the settings window (build with `--release` first; `LETTERMURAL_EXE` names another program file). Both set `LETTERMURAL_HOME`: own settings, and a wallpaper you have running is left alone. `LETTERMURAL_STILL` acts as if Windows' animation effects were off.

License: GPL-3.0-only
