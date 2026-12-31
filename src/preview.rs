//! The live preview: a shrunken copy of the file, which `lettermural look` reads
//! in its own process, and the wallpaper made from it, drawn small.

use crate::glyphs::Set;
use crate::letters::{Colors, Look, Painter, Rgb};
use crate::media::{Samples, Want};
use crate::mosaic::{Mosaic, Plan};
use crate::pack::{Cell, Palette};
use crate::settings::{BACKGROUND, CELLS, Mode, TEXT, Wall};
use crate::shrink::{Crop, Shrink};
use std::io::{self, Read, Write};
use std::sync::Arc;

const MAGIC: &[u8; 4] = b"LPS1";
const FILM: &[u8; 4] = b"LPF1";
/// Enough for the smallest letters on a large screen.
pub const MOST: usize = 2048;

/// One picture of the file, not cut to a screen: brightness for each point,
/// color for each group of 2 x 4 points.
pub struct Points {
    width: usize,
    height: usize,
    light: Vec<u8>,
    color: Vec<u8>,
}

pub struct Source {
    /// Seconds, 0 for a picture.
    pub length: f64,
    pub width: usize,
    pub height: usize,
    /// The first one is shown, the others only say how light and colorful it gets.
    frames: Vec<Arc<Points>>,
}

/// Points of the small copy for a picture of this size.
pub fn small(size: (f64, f64), most: usize) -> (usize, usize) {
    let scale = (most as f64 / size.0.max(size.1)).min(1.0);
    let side = |v: f64, step: usize| ((v * scale / step as f64).round() as usize).max(1) * step;
    (side(size.0, 2), side(size.1, 4))
}

pub fn send(
    out: &mut impl Write,
    length: f64,
    size: (usize, usize),
    frames: &[Samples],
) -> io::Result<()> {
    out.write_all(MAGIC)?;
    out.write_all(&length.to_le_bytes())?;
    for n in [size.0, size.1, frames.len()] {
        out.write_all(&(n as u32).to_le_bytes())?;
    }
    for f in frames {
        send_points(out, f)?;
    }
    out.flush()
}

fn send_points(out: &mut impl Write, f: &Samples) -> io::Result<()> {
    let byte = |v: &f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    out.write_all(&f.light.iter().map(byte).collect::<Vec<_>>())?;
    out.write_all(&f.color.iter().flatten().map(byte).collect::<Vec<_>>())
}

/// Starts a film: pictures of one size without an end.
pub fn send_size(out: &mut impl Write, size: (usize, usize)) -> io::Result<()> {
    out.write_all(FILM)?;
    out.write_all(&(size.0 as u32).to_le_bytes())?;
    out.write_all(&(size.1 as u32).to_le_bytes())
}

/// `time`: seconds from the beginning of the video.
pub fn send_picture(out: &mut impl Write, time: f64, f: &Samples) -> io::Result<()> {
    out.write_all(&time.to_le_bytes())?;
    send_points(out, f)?;
    out.flush()
}

pub fn receive_size(from: &mut impl Read) -> Option<(usize, usize)> {
    let mut head = [0; 12];
    from.read_exact(&mut head).ok()?;
    let number =
        |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap_or_default()) as usize;
    let size = (number(4), number(8));
    (&head[..4] == FILM && fits(size)).then_some(size)
}

pub fn receive_picture(from: &mut impl Read, size: (usize, usize)) -> Option<(f64, Points)> {
    let mut time = [0; 8];
    from.read_exact(&mut time).ok()?;
    Some((f64::from_le_bytes(time), Points::receive(from, size)?))
}

fn fits((width, height): (usize, usize)) -> bool {
    let side = |v: usize, step: usize| (step..=MOST).contains(&v) && v.is_multiple_of(step);
    side(width, 2) && side(height, 4)
}

impl Source {
    /// `None` if the reading process delivered something else, for example
    /// because it was ended.
    pub fn receive(from: &mut impl Read) -> Option<Self> {
        let mut head = [0; 24];
        from.read_exact(&mut head).ok()?;
        let number = |at: usize| {
            u32::from_le_bytes(head[at..at + 4].try_into().unwrap_or_default()) as usize
        };
        let length = f64::from_le_bytes(head[4..12].try_into().ok()?);
        let (width, height, count) = (number(12), number(16), number(20));
        if &head[..4] != MAGIC
            || !fits((width, height))
            || !(1..=16).contains(&count)
            || !(0.0..1e7).contains(&length)
        {
            return None;
        }
        let mut frames = Vec::new();
        for _ in 0..count {
            frames.push(Arc::new(Points::receive(from, (width, height))?));
        }
        Some(Self {
            length,
            width,
            height,
            frames,
        })
    }

    pub fn first(&self) -> &Arc<Points> {
        &self.frames[0]
    }

    /// The most colorful place, as a first guess for the color to replace.
    pub fn strongest(&self) -> Rgb {
        let rate = |c: &&[u8; 3]| c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0);
        let colors = self.first().color.as_chunks::<3>().0;
        colors.iter().max_by_key(rate).copied().unwrap_or_default()
    }
}

impl Points {
    pub fn receive(from: &mut impl Read, (width, height): (usize, usize)) -> Option<Self> {
        let (mut light, mut color) = (vec![0; width * height], vec![0; width * height / 8 * 3]);
        from.read_exact(&mut light).ok()?;
        from.read_exact(&mut color).ok()?;
        Some(Self {
            width,
            height,
            light,
            color,
        })
    }

    /// The color of the picture around a place, given in shares.
    pub fn color_at(&self, x: f64, y: f64) -> Rgb {
        let (w, h) = (self.width / 2, self.height / 4);
        let at = |v: f64, most: usize| ((v * most as f64).max(0.0) as usize).min(most - 1);
        let (x, y) = (at(x, w), at(y, h));
        let mut sum = [0u32; 4];
        for y in y.saturating_sub(1)..(y + 2).min(h) {
            for x in x.saturating_sub(1)..(x + 2).min(w) {
                let i = (y * w + x) * 3;
                (0..3).for_each(|c| sum[c] += u32::from(self.color[i + c]));
                sum[3] += 1;
            }
        }
        [0, 1, 2].map(|c| (sum[c] / sum[3]) as u8)
    }

    /// The picture itself, only the part that is seen, as red, green, blue.
    pub fn original(&self, seen: Crop, size: (usize, usize)) -> Vec<u8> {
        let Samples { light, color } = self.points(size, size, seen);
        light
            .iter()
            .zip(&color)
            .flat_map(|(light, c)| {
                let more = light - (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]);
                c.map(|v| ((v + more).clamp(0.0, 1.0) * 255.0).round() as u8)
            })
            .collect()
    }

    fn samples(&self, want: &Want, seen: Crop) -> Samples {
        let cells = (want.cols, want.rows);
        self.points((want.cols * 2, want.rows * 4), cells, seen)
    }

    /// Brightness and color in these numbers of columns and rows.
    fn points(
        &self,
        light_size: (usize, usize),
        color_size: (usize, usize),
        seen: Crop,
    ) -> Samples {
        let part = |w: usize, h: usize| Crop {
            x: seen.x * w as f64,
            y: seen.y * h as f64,
            w: seen.w * w as f64,
            h: seen.h * h as f64,
        };
        let (w, h) = (self.width, self.height);
        let mut fine = Shrink::<1>::new(part(w, h), w, light_size);
        self.light
            .chunks(w)
            .enumerate()
            .for_each(|(y, row)| fine.row(y, row));
        let (w, h) = (w / 2, h / 4);
        let mut coarse = Shrink::<3>::new(part(w, h), w, color_size);
        self.color
            .chunks(w * 3)
            .enumerate()
            .for_each(|(y, row)| coarse.row(y, row));
        Samples {
            light: fine.finish().iter().map(|v| v[0] / 255.0).collect(),
            color: coarse
                .finish()
                .iter()
                .map(|c| c.map(|v| v / 255.0))
                .collect(),
        }
    }
}

/// Characters as pixels.
pub struct Drawing<'a> {
    pub cell: (usize, usize),
    pub cols: usize,
    pub set: Set,
    pub ink: &'a [u8],
    pub cells: &'a [Cell],
    pub palette: &'a Palette,
}

impl Drawing<'_> {
    /// One line of pixels, blue, green, red, 255.
    pub fn line(&self, y: usize, out: &mut Vec<u8>) {
        let (cw, ch) = self.cell;
        let row = &self.cells[y / ch * self.cols..][..self.cols];
        let ink = &self.ink[y % ch * cw * self.set.count()..][..cw * self.set.count()];
        let back = self.palette[0];
        out.clear();
        for [letter, color] in row {
            let front = self.palette[usize::from(*color)];
            for share in &ink[usize::from(*letter) * cw..][..cw] {
                let s = u32::from(*share);
                let mix = |i: usize| {
                    ((u32::from(back[i]) * (255 - s) + u32::from(front[i]) * s) / 255) as u8
                };
                out.extend([mix(0), mix(1), mix(2), 255]);
            }
        }
    }
}

pub fn dimmed(mut palette: Palette, dim: u32) -> Palette {
    for color in palette.as_flattened_mut() {
        *color = (u32::from(*color) * (100 - dim) / 100) as u8;
    }
    palette
}

/// Size of a screen shrunk to fit a box.
pub fn fitted(screen: (usize, usize), space: (usize, usize)) -> (usize, usize) {
    let scale = (space.0 as f64 / screen.0 as f64)
        .min(space.1 as f64 / screen.1 as f64)
        .min(1.0);
    let side = |v: usize| ((v as f64 * scale) as usize).max(1);
    (side(screen.0), side(screen.1))
}

/// Sizes of the wallpaper and of the original, which gets the room beside or
/// below it: whichever leaves the wallpaper larger. True means below. The gap
/// between them is 12 wide, the word at the original 64 wide and 24 high.
pub fn arrange(
    screen: (usize, usize),
    space: (usize, usize),
    scale: f32,
) -> ((usize, usize), (usize, usize), bool) {
    let px = |v: f32| (v * scale) as usize;
    let most = (space.0.min(space.1) * 2 / 5).clamp(px(96.0), px(320.0));
    let small = fitted(screen, (most, most));
    let below = fitted(
        screen,
        (space.0, space.1.saturating_sub(small.1 + px(12.0)).max(1)),
    );
    let column = small.0.max(px(64.0)) + px(12.0);
    let beside = fitted(screen, (space.0.saturating_sub(column).max(1), space.1));
    if below.0 >= beside.0 {
        (below, small, true)
    } else {
        (beside, small, false)
    }
}

/// Draws pictures of one file with one look. What belongs to all of them is
/// prepared once, as for the wallpaper itself.
pub struct Brush {
    painter: Painter,
    palette: Palette,
    want: Want,
    seen: Crop,
    mosaic: Mosaic,
}

impl Brush {
    /// Pictures of `size` pixels. An old brush saves work.
    pub fn new(
        source: &Source,
        wall: &Wall,
        screen: (usize, usize),
        dim: u32,
        size: (usize, usize),
        old: Option<Brush>,
    ) -> windows::core::Result<Self> {
        let (cols, rows, shape) = wall.grid(screen);
        let cell = CELLS[wall.size];
        let want = Want {
            cols,
            rows,
            shape,
            focus: wall.focus,
            zoom: wall.zoom,
        };
        let seen = wall.visible(screen);
        let survey: Vec<Samples> = source
            .frames
            .iter()
            .map(|f| f.samples(&want, seen))
            .collect();
        let look = Look {
            set: wall.set,
            colors: match wall.mode {
                Mode::Plain => Colors::Mono,
                Mode::Original => Colors::Original,
                Mode::Selective => Colors::Selective(wall.zones(screen)),
            },
            contrast: wall.contrast,
            text: TEXT,
            background: BACKGROUND,
        };
        let painter = Painter::new(look, (cols, rows), cell, &survey)?;
        let ink = wall.set.ink(cell)?;
        let plan = Plan {
            cell,
            cols,
            screen,
            size,
        };
        // The shrunken characters stay if only colors or contrast changed.
        let mosaic = old
            .map(|b| b.mosaic)
            .filter(|m| m.fits(&plan, &ink))
            .unwrap_or_else(|| Mosaic::new(plan, ink, wall.set.count()));
        Ok(Self {
            palette: dimmed(painter.palette(), dim),
            painter,
            want,
            seen,
            mosaic,
        })
    }

    /// The wallpaper as it will look, as red, green, blue.
    pub fn draw(&mut self, points: &Points) -> Vec<u8> {
        let samples = points.samples(&self.want, self.seen);
        self.mosaic
            .draw(self.painter.paint(&samples), &self.palette)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Left half dark blue, right half bright red.
    fn source() -> Source {
        let (cols, rows) = (100, 25);
        let right = |i: usize, w: usize| i % w >= w / 2;
        let frame = Samples {
            light: (0..cols * 2 * rows * 4)
                .map(|i| if right(i, cols * 2) { 0.9 } else { 0.1 })
                .collect(),
            color: (0..cols * rows)
                .map(|i| {
                    if right(i, cols) {
                        [1.0, 0.2, 0.2]
                    } else {
                        [0.0, 0.0, 0.4]
                    }
                })
                .collect(),
        };
        let mut sent = Vec::new();
        send(&mut sent, 0.0, (cols * 2, rows * 4), &[frame]).unwrap();
        assert!(Source::receive(&mut &sent[..sent.len() - 1]).is_none());
        assert!(Source::receive(&mut &b"something else entirely, no picture"[..]).is_none());
        Source::receive(&mut &sent[..]).unwrap()
    }

    #[test]
    fn preview_shows_the_picture() {
        let source = source();
        assert_eq!(source.first().color_at(0.1, 0.5), [0, 0, 102]);
        assert_eq!(source.first().color_at(1.0, 1.0), [255, 51, 51]);
        assert_eq!(source.strongest(), [255, 51, 51]);
        let mut wall = Wall {
            shape: 2.0,
            set: Set::Blocks,
            mode: Mode::Selective,
            ..Default::default()
        };
        wall.spots[0].pick = [255, 51, 51];
        wall.spots[0].accent = [0, 255, 0];
        let size = fitted((1600, 800), (400, 400));
        assert_eq!(size, (400, 200));
        let at = |rgb: &[u8], x: usize| {
            let i = (100 * 400 + x) * 3;
            [rgb[i], rgb[i + 1], rgb[i + 2]]
        };
        let mut brush = Brush::new(&source, &wall, (1600, 800), 0, size, None).unwrap();
        let rgb = brush.draw(source.first());
        assert_eq!(rgb.len(), 400 * 200 * 3);
        assert!(
            at(&rgb, 300)[1] > 200 && at(&rgb, 300)[0] < 20,
            "{:?}",
            at(&rgb, 300)
        );
        assert!(at(&rgb, 100).iter().all(|v| *v < 60), "{:?}", at(&rgb, 100));
        // Half as bright, and only the right part of the picture.
        wall.focus = (1.0, 0.5);
        let mut brush = Brush::new(&source, &wall, (400, 800), 50, (100, 200), None).unwrap();
        let rgb = brush.draw(source.first());
        assert!(
            (100..140).contains(&rgb[(100 * 100 + 10) * 3 + 1]),
            "{:?}",
            &rgb[30030..30033]
        );
    }

    #[test]
    fn films_arrive_picture_by_picture() {
        let picture = |v: f32| Samples {
            light: vec![v; 16],
            color: vec![[v, 0.0, 0.0]; 2],
        };
        let mut sent = Vec::new();
        send_size(&mut sent, (4, 4)).unwrap();
        send_picture(&mut sent, 1.5, &picture(0.0)).unwrap();
        send_picture(&mut sent, 2.5, &picture(1.0)).unwrap();
        let mut from = &sent[..];
        let size = receive_size(&mut from).unwrap();
        assert_eq!(size, (4, 4));
        let mut next = || receive_picture(&mut from, size).map(|(t, p)| (t, p.color_at(0.5, 0.5)));
        assert_eq!(next(), Some((1.5, [0, 0, 0])));
        assert_eq!(next(), Some((2.5, [255, 0, 0])));
        assert_eq!(next(), None);
        // Sizes that nothing sends are refused before memory is taken for them.
        for size in [(0, 4), (4, 6), (1 << 20, 4)] {
            let mut sent = Vec::new();
            send_size(&mut sent, size).unwrap();
            assert_eq!(receive_size(&mut &sent[..]), None);
        }
    }

    #[test]
    fn original_shows_the_same_part() {
        let source = source();
        let half = |x: f64| Crop {
            x,
            y: 0.0,
            w: 0.5,
            h: 1.0,
        };
        let left = source.first().original(half(0.0), (20, 20));
        let right = source.first().original(half(0.5), (20, 20));
        assert_eq!((left.len(), right.len()), (1200, 1200));
        // Blue and red, as bright as the points say.
        assert!(left[2] > left[0] + 60 && right[0] > right[2] + 60);
        assert!((200..=255).contains(&right[0]), "{:?}", &right[..3]);
    }

    #[test]
    fn original_takes_the_room_that_is_left() {
        let (big, small, below) = arrange((2560, 1440), (744, 595), 1.0);
        assert!(below && big == (744, 418) && small.1 + 12 + 418 <= 595);
        let (big, small, below) = arrange((1080, 2560), (744, 595), 1.0);
        assert!(!below && big == (251, 595) && small.0 >= 96);
        // Every shape and size stays inside.
        for screen in [(2560, 1440), (1080, 2560), (5120, 1440), (1000, 1000)] {
            for space in [
                (324, 339),
                (300, 200),
                (2064, 339),
                (324, 1100),
                (3000, 1500),
            ] {
                for scale in [1.0, 2.25] {
                    let space = (
                        (space.0 as f32 * scale) as usize,
                        (space.1 as f32 * scale) as usize,
                    );
                    let (big, small, below) = arrange(screen, space, scale);
                    let gap = (12.0 * scale) as usize;
                    let fits = if below {
                        big.0 <= space.0 && big.1 + gap + small.1 <= space.1
                    } else {
                        let word = ((64.0 * scale) as usize, (24.0 * scale) as usize);
                        big.0 + gap + small.0.max(word.0) <= space.0
                            && big.1.max(small.1 + word.1) <= space.1
                    };
                    assert!(
                        fits && small.0 <= big.0,
                        "{screen:?} {space:?} {big:?} {small:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn small_copies_keep_their_shape() {
        assert_eq!(small((4096.0, 2048.0), 2048), (2048, 1024));
        assert_eq!(small((1080.0, 1920.0), 1536), (864, 1536));
        assert_eq!(small((1.0, 1.0), 2048), (2, 4));
        assert_eq!(small((100000.0, 10.0), 2048), (2048, 4));
    }
}
