//! The live preview: a shrunken copy of the file, which `letterpane look` reads
//! in its own process, and the wallpaper made from it, drawn small.

use crate::glyphs::Set;
use crate::letters::{Colors, Look, Painter, Rgb};
use crate::media::{Samples, Want};
use crate::pack::{Cell, Palette};
use crate::settings::{BACKGROUND, CELLS, Mode, TEXT, Wall};
use crate::shrink::{Crop, Shrink};
use std::io::{self, Read, Write};

const MAGIC: &[u8; 4] = b"LPS1";
/// Enough for the smallest letters on a large screen.
pub const MOST: usize = 2048;

/// The whole picture, not cut to a screen: brightness for each point, color for
/// each group of 2 x 4 points.
pub struct Source {
    /// Seconds, 0 for a picture.
    pub length: f64,
    pub width: usize,
    pub height: usize,
    frames: Vec<(Vec<u8>, Vec<u8>)>,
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
    let byte = |v: &f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    for f in frames {
        out.write_all(&f.light.iter().map(byte).collect::<Vec<_>>())?;
        out.write_all(&f.color.iter().flatten().map(byte).collect::<Vec<_>>())?;
    }
    out.flush()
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
        let fits = |v: usize, step: usize| (step..=MOST).contains(&v) && v.is_multiple_of(step);
        if &head[..4] != MAGIC
            || !fits(width, 2)
            || !fits(height, 4)
            || !(1..=16).contains(&count)
            || !(0.0..1e7).contains(&length)
        {
            return None;
        }
        let mut frames = Vec::new();
        for _ in 0..count {
            let mut frame = (vec![0; width * height], vec![0; width * height / 8 * 3]);
            from.read_exact(&mut frame.0).ok()?;
            from.read_exact(&mut frame.1).ok()?;
            frames.push(frame);
        }
        Some(Self {
            length,
            width,
            height,
            frames,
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
                (0..3).for_each(|c| sum[c] += u32::from(self.frames[0].1[i + c]));
                sum[3] += 1;
            }
        }
        [0, 1, 2].map(|c| (sum[c] / sum[3]) as u8)
    }

    /// The most colorful place, as a first guess for the color to replace.
    pub fn strongest(&self) -> Rgb {
        let rate = |c: &&[u8; 3]| c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0);
        let best = self.frames[0].1.as_chunks::<3>().0.iter().max_by_key(rate);
        best.copied().unwrap_or_default()
    }

    /// The picture itself, only the part that is seen, as red, green, blue.
    pub fn original(&self, seen: Crop, size: (usize, usize)) -> Vec<u8> {
        let Samples { light, color } = self.points(0, size, size, seen);
        light
            .iter()
            .zip(&color)
            .flat_map(|(light, c)| {
                let more = light - (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]);
                c.map(|v| ((v + more).clamp(0.0, 1.0) * 255.0).round() as u8)
            })
            .collect()
    }

    fn samples(&self, frame: usize, want: &Want, seen: Crop) -> Samples {
        let cells = (want.cols, want.rows);
        self.points(frame, (want.cols * 2, want.rows * 4), cells, seen)
    }

    /// Brightness and color in these numbers of columns and rows.
    fn points(
        &self,
        frame: usize,
        light_size: (usize, usize),
        color_size: (usize, usize),
        seen: Crop,
    ) -> Samples {
        let (light, color) = &self.frames[frame];
        let part = |w: usize, h: usize| Crop {
            x: seen.x * w as f64,
            y: seen.y * h as f64,
            w: seen.w * w as f64,
            h: seen.h * h as f64,
        };
        let (w, h) = (self.width, self.height);
        let mut fine = Shrink::<1>::new(part(w, h), w, light_size);
        light
            .chunks(w)
            .enumerate()
            .for_each(|(y, row)| fine.row(y, row));
        let (w, h) = (w / 2, h / 4);
        let mut coarse = Shrink::<3>::new(part(w, h), w, color_size);
        color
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

/// The wallpaper as it will look, `size` pixels large, as red, green, blue.
pub fn draw(
    source: &Source,
    wall: &Wall,
    screen: (usize, usize),
    dim: u32,
    size: (usize, usize),
) -> windows::core::Result<Vec<u8>> {
    let (cols, rows, shape) = wall.grid(screen);
    let cell = CELLS[wall.size];
    let want = Want {
        cols,
        rows,
        shape,
        focus: wall.focus,
    };
    let seen = wall.visible(screen);
    let survey: Vec<Samples> = (0..source.frames.len())
        .map(|i| source.samples(i, &want, seen))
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
    let mut painter = Painter::new(look, (cols, rows), cell, &survey)?;
    let palette = dimmed(painter.palette(), dim);
    let drawing = Drawing {
        cell,
        cols,
        set: wall.set,
        ink: &wall.set.ink(cell)?,
        cells: painter.paint(&survey[0]),
        palette: &palette,
    };
    // The grid may stick out over the screen by part of a cell.
    let all = Crop {
        x: 0.0,
        y: 0.0,
        w: screen.0 as f64,
        h: screen.1 as f64,
    };
    let mut shrink = Shrink::<4>::new(all, cols * cell.0, size);
    let mut line = Vec::new();
    for y in 0..screen.1 {
        drawing.line(y, &mut line);
        shrink.row(y, &line);
    }
    Ok(shrink
        .finish()
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]].map(|v| v.round() as u8))
        .collect())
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
        assert_eq!(source.color_at(0.1, 0.5), [0, 0, 102]);
        assert_eq!(source.color_at(1.0, 1.0), [255, 51, 51]);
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
        let rgb = draw(&source, &wall, (1600, 800), 0, size).unwrap();
        assert_eq!(rgb.len(), 400 * 200 * 3);
        assert!(
            at(&rgb, 300)[1] > 200 && at(&rgb, 300)[0] < 20,
            "{:?}",
            at(&rgb, 300)
        );
        assert!(at(&rgb, 100).iter().all(|v| *v < 60), "{:?}", at(&rgb, 100));
        // Half as bright, and only the right part of the picture.
        wall.focus = (1.0, 0.5);
        let rgb = draw(&source, &wall, (400, 800), 50, (100, 200)).unwrap();
        assert!(
            (100..140).contains(&rgb[(100 * 100 + 10) * 3 + 1]),
            "{:?}",
            &rgb[30030..30033]
        );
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
        let left = source.original(half(0.0), (20, 20));
        let right = source.original(half(0.5), (20, 20));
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
