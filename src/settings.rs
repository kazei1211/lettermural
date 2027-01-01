//! What the user chose, for each screen, and what is on the desktop now. Kept
//! as a text file of lines "name value"; anything unreadable gets its default.

use crate::colors::PRESETS;
use crate::glyphs::Set;
use crate::letters::{Rgb, Zone};
use crate::shrink::{Crop, Turn, fill};
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;

pub const CELLS: [(usize, usize); 3] = [(6, 12), (8, 16), (12, 24)];
pub const RED: Rgb = [0xF0, 0x38, 0x4F];
pub const TEXT: Rgb = [0xF0, 0xEE, 0xEA];
pub const BACKGROUND: Rgb = [0x0B; 3];
pub const MAX_ZONES: usize = 8;
/// Beyond this a tolerance takes nearly every color anyway.
pub const MOST_TOLERANCE: f32 = 0.6;
/// Closer than this the preview has too few points.
pub const MOST_ZOOM: f64 = 5.0;
/// Seconds of a video that play if nothing else is chosen, and at most.
pub const SECTION: f64 = 60.0;
pub const MOST_SECTION: f64 = 3600.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Plain,
    Original,
    Selective,
}

/// A color that is replaced, in the whole picture or in a part of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub pick: Rgb,
    pub tolerance: f32,
    pub accent: Rgb,
    /// Takes every color, whatever `pick` says.
    pub all: bool,
    /// Left, top, width, height as shares of the picture, so it stays on its
    /// motif when another part of the picture is shown.
    pub area: Option<[f32; 4]>,
}

impl Default for Spot {
    fn default() -> Self {
        Self {
            pick: [200, 40, 40],
            tolerance: 0.2,
            accent: RED,
            all: false,
            area: None,
        }
    }
}

/// The wallpaper of one screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Wall {
    /// Off: this screen keeps what is behind Lettermural.
    pub on: bool,
    pub path: PathBuf,
    /// Width by height of the picture, known once it was opened.
    pub shape: f64,
    /// The part of a video that plays, in seconds. It may reach beyond the end.
    pub start: f64,
    pub long: f64,
    pub set: Set,
    pub size: usize,
    pub mode: Mode,
    pub contrast: f32,
    pub fps: u8,
    pub focus: (f64, f64),
    pub zoom: f64,
    pub spots: Vec<Spot>,
    /// Seconds: the moment of a video that Windows shows as its own wallpaper.
    pub frame: f64,
}

impl Default for Wall {
    fn default() -> Self {
        Self {
            on: true,
            path: PathBuf::new(),
            shape: 0.0,
            start: 0.0,
            long: SECTION,
            set: Set::Ascii,
            size: 1,
            mode: Mode::Plain,
            contrast: 1.0,
            fps: 15,
            focus: (0.5, 0.5),
            zoom: 1.0,
            spots: vec![Spot::default()],
            frame: 0.0,
        }
    }
}

fn hex([r, g, b]: Rgb) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

pub fn color(text: &str) -> Option<Rgb> {
    let n = u32::from_str_radix(text, 16)
        .ok()
        .filter(|_| text.len() == 6 && text.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

impl Wall {
    /// Columns, rows and shape of the wallpaper on a screen of this size.
    pub fn grid(&self, screen: (usize, usize)) -> (usize, usize, f64) {
        let cell = CELLS[self.size];
        let (cols, rows) = (screen.0.div_ceil(cell.0), screen.1.div_ceil(cell.1));
        (cols, rows, (cols * cell.0) as f64 / (rows * cell.1) as f64)
    }

    /// The visible part as shares of the picture.
    pub fn visible(&self, screen: (usize, usize)) -> Crop {
        let shape = if self.shape > 0.0 { self.shape } else { 1.0 };
        let c = fill(
            (shape, 1.0),
            1.0,
            Turn::from_exif(1),
            self.grid(screen).2,
            self.focus,
            self.zoom,
        );
        Crop {
            x: c.x / shape,
            w: c.w / shape,
            ..c
        }
    }

    /// The spots as shares of the wallpaper, without those out of sight.
    pub fn zones(&self, screen: (usize, usize)) -> Vec<Zone> {
        let seen = self.visible(screen);
        let side = |at: f32, long: f32, from: f64, size: f64| {
            let to = |v: f32| ((f64::from(v) - from) / size).clamp(0.0, 1.0) as f32;
            (to(at), to(at + long) - to(at))
        };
        self.spots
            .iter()
            .filter_map(|s| {
                let (x, y, w, h) = match s.area {
                    None => (0.0, 0.0, 1.0, 1.0),
                    Some([x, y, w, h]) => {
                        let (x, w) = side(x, w, seen.x, seen.w);
                        let (y, h) = side(y, h, seen.y, seen.h);
                        (x, y, w, h)
                    }
                };
                (w > 0.0 && h > 0.0).then_some(Zone {
                    pick: s.pick,
                    tolerance: if s.all { 1.0 } else { s.tolerance },
                    accent: s.accent,
                    area: [x, y, w, h],
                })
            })
            .collect()
    }

    /// The options of `lettermural convert`, without the two files.
    pub fn options(&self, screen: (usize, usize)) -> Vec<String> {
        let set = ["ascii", "blocks", "dots"][self.set as usize];
        let mut o: Vec<String> = [
            "--screen",
            &screen.0.to_string(),
            &screen.1.to_string(),
            "--size",
            ["s", "m", "l"][self.size],
            "--set",
            set,
            "--contrast",
            &self.contrast.to_string(),
            "--focus",
            &self.focus.0.to_string(),
            &self.focus.1.to_string(),
            "--start",
            &self.start.to_string(),
            "--fps",
            &self.fps.to_string(),
        ]
        .map(String::from)
        .to_vec();
        // Only if used: wallpapers made before these existed stay valid.
        if self.long != SECTION {
            o.extend(["--seconds".into(), self.long.to_string()]);
        }
        if self.zoom != 1.0 {
            o.extend(["--zoom".into(), self.zoom.to_string()]);
        }
        match self.mode {
            Mode::Plain => o.push("--mono".into()),
            Mode::Original => o.push("--original".into()),
            Mode::Selective => {
                let zones = self.zones(screen);
                if zones.is_empty() {
                    o.push("--mono".into());
                }
                for z in zones {
                    let [x, y, w, h] = z.area;
                    let (pick, accent) = (hex(z.pick), hex(z.accent));
                    o.push("--accent".into());
                    o.push(format!("{pick},{},{accent},{x},{y},{w},{h}", z.tolerance));
                }
            }
        }
        o
    }
}

/// What stands in `from` for a screen that is off.
pub const OFF: &str = "off";

/// A converted wallpaper and what it was made from.
#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub from: String,
    /// Empty for a screen that is off.
    pub file: PathBuf,
}

impl Made {
    pub fn off() -> Self {
        Self {
            from: OFF.into(),
            file: PathBuf::new(),
        }
    }

    pub fn is_off(&self) -> bool {
        self.from == OFF
    }
}

/// Adds the unplugged screens that are off to what goes on the desktop, so that they
/// stay off when they come back. One that is on gets what a new screen gets.
pub fn keep_off(made: &mut Vec<Made>, walls: &[Wall]) {
    let Some(last) = walls.iter().rposition(|w| !w.on) else {
        return;
    };
    let fill = made.iter().rfind(|m| !m.is_off()).cloned();
    for wall in walls.get(made.len()..=last).into_iter().flatten() {
        let fill = fill.clone().filter(|_| wall.on);
        made.push(fill.unwrap_or_else(Made::off));
    }
}

/// The window itself. Undo and Reset leave this alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Config {
    /// Which ink.
    pub theme: usize,
    /// 0 dark, 1 light, 2 as Windows.
    pub paper: usize,
    /// 0 short, 1 always in full, 2 none.
    pub opening: usize,
    /// 0 as Windows, 1 everything moves, 2 reduced.
    pub motion: usize,
    /// The preview of a video plays. Not chosen yet: as `motion` says.
    pub live: Option<bool>,
    /// The full opening was played once; from then on the short one.
    pub opened: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub config: Config,
    pub dim: u32,
    pub same: bool,
    /// Windows gets a still picture of it as its own wallpaper.
    pub behind: bool,
    pub walls: Vec<Wall>,
    /// On the desktop: one per screen, and its dimming.
    pub shown: Vec<Made>,
    pub shown_dim: u32,
    pub shown_behind: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            config: Config::default(),
            dim: 15,
            same: true,
            behind: false,
            walls: Vec::new(),
            shown: Vec::new(),
            shown_dim: 15,
            shown_behind: false,
        }
    }
}

/// `LETTERMURAL_HOME` is for tests, so they never touch the user's settings.
pub fn test_home() -> Option<PathBuf> {
    std::env::var_os("LETTERMURAL_HOME").map(PathBuf::from)
}

/// The first name, or in tests the second, so that a test never meets the
/// window or the wallpaper the user has open.
pub fn lane(real: PCWSTR, test: PCWSTR) -> PCWSTR {
    if test_home().is_some() { test } else { real }
}

pub fn home() -> PathBuf {
    test_home().unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Lettermural")
    })
}

/// Removes converted wallpapers that are no longer on the desktop.
pub fn clean(s: &Settings) {
    crate::behind::sweep();
    for entry in std::fs::read_dir(home()).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours =
            name.starts_with("wall-") && (name.ends_with(".lpw") || name.ends_with(".lpw.part"));
        if ours && !s.shown.iter().any(|m| m.file == entry.path()) {
            // Still open in the old wallpaper process: next time.
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        std::fs::read_to_string(home().join("settings.txt"))
            .map(|text| Self::read(&text))
            .unwrap_or_default()
    }

    /// At least one wall for each screen. Those of unplugged screens stay for their
    /// return; a new screen is on.
    pub fn fit(&mut self, screens: usize) {
        let model = self.walls.iter().find(|w| w.on).or(self.walls.first());
        let model = Wall {
            on: true,
            ..model.cloned().unwrap_or_default()
        };
        self.walls.resize(self.walls.len().max(screens), model);
    }

    /// Written beside the old file first, so a fault never leaves half a file.
    pub fn save(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(home())?;
        let part = home().join("settings.txt.part");
        std::fs::write(&part, self.write())?;
        std::fs::rename(part, home().join("settings.txt"))
    }

    fn write(&self) -> String {
        let mut lines = vec![
            format!("dim {}", self.dim),
            format!("theme {}", self.config.theme),
            format!("paper {}", self.config.paper),
            format!("opening {}", self.config.opening),
            format!("motion {}", self.config.motion),
            format!("same {}", self.same),
            format!("behind {}", self.behind),
            format!("opened {}", self.config.opened),
        ];
        lines.extend(self.config.live.map(|on| format!("live {on}")));
        for w in &self.walls {
            lines.push("screen".into());
            lines.push(format!("on {}", w.on));
            lines.push(format!("path {}", w.path.display()));
            lines.push(format!("shape {}", w.shape));
            lines.push(format!("start {}", w.start));
            lines.push(format!("long {}", w.long));
            lines.push(format!("set {}", w.set as u8));
            lines.push(format!("size {}", w.size));
            lines.push(format!("colors {}", w.mode as u8));
            lines.push(format!("contrast {}", w.contrast));
            lines.push(format!("fps {}", w.fps));
            lines.push(format!("focus {} {}", w.focus.0, w.focus.1));
            lines.push(format!("zoom {}", w.zoom));
            lines.push(format!("frame {}", w.frame));
            for s in &w.spots {
                let mut line = format!(
                    "zone {} {} {} {}",
                    hex(s.pick),
                    s.tolerance,
                    hex(s.accent),
                    s.all
                );
                for v in s.area.iter().flatten() {
                    line += &format!(" {v}");
                }
                lines.push(line);
            }
        }
        lines.push(format!("shown-dim {}", self.shown_dim));
        lines.push(format!("shown-behind {}", self.shown_behind));
        for m in &self.shown {
            lines.push(format!("made {}", m.from));
            lines.push(format!("file {}", m.file.display()));
        }
        lines.join("\n") + "\n"
    }

    fn read(text: &str) -> Self {
        let mut s = Self::default();
        let mut made = None;
        for line in text.lines() {
            let (name, value) = line.split_once(' ').unwrap_or((line, ""));
            let share = |t: &str| t.parse().ok().filter(|v| (0.0..=1.0).contains(v));
            let within = |low: f64, high: f64| {
                value
                    .parse()
                    .ok()
                    .filter(|v: &f64| (low..=high).contains(v))
            };
            // Each returns None for a value that makes no sense: it is skipped.
            let _ = (|| {
                match name {
                    "dim" => s.dim = within(0.0, 90.0)? as u32,
                    "shown-dim" => s.shown_dim = within(0.0, 90.0)? as u32,
                    "theme" => s.config.theme = within(0.0, (PRESETS.len() - 1) as f64)? as usize,
                    "paper" => s.config.paper = within(0.0, 2.0)? as usize,
                    "opening" => s.config.opening = within(0.0, 2.0)? as usize,
                    "motion" => s.config.motion = within(0.0, 2.0)? as usize,
                    "live" => s.config.live = Some(value.parse().ok()?),
                    "same" => s.same = value.parse().ok()?,
                    "behind" => s.behind = value.parse().ok()?,
                    "shown-behind" => s.shown_behind = value.parse().ok()?,
                    "opened" => s.config.opened = value.parse().ok()?,
                    "screen" => s.walls.push(Wall {
                        spots: Vec::new(),
                        ..Default::default()
                    }),
                    "made" => made = Some(value.to_string()),
                    "file" => s.shown.push(Made {
                        from: made.take()?,
                        file: value.into(),
                    }),
                    _ => {
                        let w = s.walls.last_mut()?;
                        match name {
                            "on" => w.on = value.parse().ok()?,
                            "path" => w.path = value.into(),
                            "shape" => w.shape = within(0.0, 1e4)?,
                            "frame" => w.frame = within(0.0, 1e6)?,
                            "start" => w.start = within(0.0, 1e6)?,
                            "long" => w.long = within(0.1, MOST_SECTION)?,
                            "zoom" => w.zoom = within(1.0, MOST_ZOOM)?,
                            "set" => w.set = Set::from_number(value.parse().ok()?)?,
                            "size" => w.size = within(0.0, 2.0)? as usize,
                            "colors" => {
                                w.mode = *[Mode::Plain, Mode::Original, Mode::Selective]
                                    .get(value.parse::<usize>().ok()?)?;
                            }
                            "contrast" => w.contrast = within(0.1, 5.0)? as f32,
                            "fps" => w.fps = within(1.0, 60.0)? as u8,
                            "focus" => {
                                let (x, y) = value.split_once(' ')?;
                                let share = |t: &str| {
                                    t.parse().ok().filter(|v: &f64| (0.0..=1.0).contains(v))
                                };
                                w.focus = (share(x)?, share(y)?);
                            }
                            "zone" if w.spots.len() < MAX_ZONES => {
                                let v: Vec<&str> = value.split(' ').collect();
                                let area = match v.get(4..)? {
                                    [] => None,
                                    a => {
                                        let a = a.iter().map(|t| share(t));
                                        Some(a.collect::<Option<Vec<f32>>>()?.try_into().ok()?)
                                    }
                                };
                                w.spots.push(Spot {
                                    pick: color(v[0])?,
                                    tolerance: share(v[1])?,
                                    accent: color(v[2])?,
                                    all: v[3].parse().ok()?,
                                    area,
                                });
                            }
                            _ => {}
                        }
                    }
                }
                Some(())
            })();
        }
        for w in &mut s.walls {
            if w.spots.is_empty() {
                w.spots.push(Spot::default());
            }
        }
        s
    }
}

/// Says whether a wallpaper has to be made again: same file, unchanged, and the
/// same options.
pub fn origin(path: &Path, options: &[String]) -> String {
    let about = std::fs::metadata(path).ok().map(|m| {
        let changed = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        (m.len(), changed.unwrap_or_default().as_millis())
    });
    let (size, time) = about.unwrap_or_default();
    format!("{size} {time} {} {}", options.join(" "), path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: (usize, usize) = (2560, 1440);
    const TALL: (usize, usize) = (1080, 2560);

    #[test]
    fn settings_survive_the_file() {
        let wall = Wall {
            on: false,
            path: "C:\\Bilder und so\\ä b.mp4".into(),
            shape: 1.7,
            start: 12.5,
            long: 477.25,
            zoom: 2.5,
            set: Set::Dots,
            size: 2,
            mode: Mode::Selective,
            contrast: 1.25,
            fps: 10,
            focus: (0.25, 1.0),
            frame: 12.345,
            spots: vec![
                Spot::default(),
                Spot {
                    all: true,
                    area: Some([0.1, 0.2, 0.3, 0.4]),
                    ..Default::default()
                },
            ],
        };
        let s = Settings {
            dim: 40,
            config: Config {
                theme: 2,
                paper: 1,
                opening: 2,
                motion: 1,
                live: Some(false),
                opened: true,
            },
            same: false,
            walls: vec![Wall::default(), wall],
            shown: vec![
                Made {
                    from: "1 2 --mono C:\\a b.png".into(),
                    file: "C:\\x y\\1.lpw".into(),
                },
                Made::off(),
            ],
            shown_dim: 30,
            behind: true,
            shown_behind: true,
        };
        assert_eq!(Settings::read(&s.write()), s);
    }

    #[test]
    fn every_theme_survives_the_file() {
        for theme in 0..PRESETS.len() {
            let mut s = Settings::default();
            s.config.theme = theme;
            assert_eq!(Settings::read(&s.write()).config.theme, theme);
        }
    }

    #[test]
    fn nonsense_in_the_file_does_no_harm() {
        let s = Settings::read(
            "dim 900\npath x\nfile y\nscreen\nsize 7\nzoom 0\nlong 0\nfocus 2 2\nzone\nzone 12 1 1 1\nset 9\n\nfps x\ncontrast NaN",
        );
        let plain = Settings {
            walls: vec![Wall::default()],
            ..Default::default()
        };
        assert_eq!(s, plain);
        assert_eq!(Settings::read("\u{0}\u{1}"), Settings::default());
    }

    #[test]
    fn screens_of_an_old_file_are_on() {
        let s = Settings::read("same false\nscreen\npath a.png\nscreen\npath b.png\non maybe");
        assert!(s.walls.len() == 2 && s.walls.iter().all(|w| w.on));
    }

    #[test]
    fn screens_come_and_go() {
        let mut s = Settings::read("screen\non false\npath a.png\nscreen\npath b.png");
        // One was unplugged: its choice stays for its return.
        s.fit(1);
        assert_eq!(s.walls.len(), 2);
        // A new one is on, with the look of one that is on.
        s.fit(3);
        assert!(s.walls[2].on && s.walls[2].path == Path::new("b.png"));
        s.walls.truncate(1);
        s.fit(2);
        assert!(!s.walls[0].on && s.walls[1].on);
        let mut empty = Settings::default();
        empty.fit(2);
        assert!(empty.walls.iter().all(|w| w.on));
    }

    #[test]
    fn an_unplugged_screen_stays_off() {
        let wall = |on: &bool| Wall {
            on: *on,
            ..Default::default()
        };
        let one = Made {
            from: "1".into(),
            file: "1.lpw".into(),
        };
        let kept = |on: &[bool]| {
            let mut made = vec![one.clone()];
            keep_off(&mut made, &on.iter().map(wall).collect::<Vec<_>>());
            made
        };
        assert_eq!(kept(&[true]).len(), 1);
        assert_eq!(kept(&[true, true]).len(), 1);
        assert_eq!(kept(&[true, false]), [one.clone(), Made::off()]);
        assert_eq!(
            kept(&[true, true, false, true]),
            [one.clone(), one.clone(), Made::off()]
        );
    }

    #[test]
    fn new_choices_keep_old_wallpapers() {
        let mut w = Wall::default();
        let has = |w: &Wall, name: &str| w.options(WIDE).iter().any(|o| o == name);
        assert!(!has(&w, "--seconds") && !has(&w, "--zoom"));
        (w.long, w.zoom, w.shape) = (90.0, 2.0, 16.0 / 9.0);
        assert!(has(&w, "--seconds") && has(&w, "--zoom"));
        let seen = w.visible(WIDE);
        assert!((seen.w - 0.5).abs() < 0.01 && (seen.x - 0.25).abs() < 0.01);
    }

    #[test]
    fn zones_stay_on_their_motif() {
        let mut w = Wall {
            shape: 16.0 / 9.0,
            spots: vec![Spot {
                area: Some([0.4, 0.25, 0.2, 0.5]),
                ..Default::default()
            }],
            ..Default::default()
        };
        let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
        // The whole picture is visible: the same shares.
        assert!(close(w.zones(WIDE)[0].area, [0.4, 0.25, 0.2, 0.5]));
        // An upright screen shows the middle 24 % of the width: wider than that.
        let tall = w.zones(TALL)[0].area;
        assert!(
            close(
                [tall[0], tall[1], tall[2], tall[3]],
                [0.08, 0.25, 0.84, 0.5]
            ),
            "{tall:?}"
        );
        // The left end is shown: nothing of the zone is visible, nothing is colored.
        w.focus = (0.0, 0.5);
        w.mode = Mode::Selective;
        assert!(w.zones(TALL).is_empty());
        assert!(w.options(TALL).contains(&"--mono".to_string()));
    }
}
