//! The moving tiles of the window: the opening and the block shown while
//! something is waited for. Everything is a function of time, so the same
//! moment always gives the same picture.

use crate::glyphs::Set;
use crate::letters::Rgb;
use crate::settings::{BACKGROUND, TEXT};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// Seconds of the full opening and of the short one.
pub const FULL: f32 = 1.95;
pub const BRIEF: f32 = 0.45;
/// Seconds in which the block fills up at the end.
pub const FILL: f32 = 0.15;
/// Tiles of the block, and of its picture with the brackets around it.
const COLS: i32 = 30;
const ROWS: i32 = 6;
pub const BLOCK: (i32, i32) = (COLS + 4, ROWS + 2);

const TONES: [Rgb; 6] = [
    TEXT,
    [0xD2, 0xCE, 0xC7],
    [0xB5, 0xB0, 0xA8],
    [0x97, 0x92, 0x8A],
    [0x7A, 0x75, 0x6D],
    [0x5F, 0x5B, 0x54],
];
const REST: Rgb = [0x34, 0x31, 0x2D];
const FIELD: Rgb = [0x16, 0x15, 0x13];
/// Size of a tile that is not there yet.
const DOT: f32 = 0.28;
const NAME: &str = "LETTERPANE";

/// A fixed "random" number from 0 to 1 for a place.
fn hash(a: i32, b: i32) -> f32 {
    let h = ((a + 7).wrapping_mul(73_856_093) ^ (b + 3).wrapping_mul(19_349_663)) as u32;
    let h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) & 255) as f32 / 256.0
}

/// Fast at first, slowing at the end.
fn ease(p: f32, power: f32) -> f32 {
    1.0 - (1.0 - p.clamp(0.0, 1.0)).powf(power)
}

struct Canvas {
    w: i32,
    h: i32,
    pixels: SharedPixelBuffer<Rgba8Pixel>,
}

impl Canvas {
    /// See-through at first.
    fn new(w: i32, h: i32) -> Self {
        Self {
            w,
            h,
            pixels: SharedPixelBuffer::new(w as u32, h as u32),
        }
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, [r, g, b]: Rgb) {
        let (left, right) = (x.clamp(0, self.w), (x + w).clamp(0, self.w));
        let (top, bottom) = (y.clamp(0, self.h), (y + h).clamp(0, self.h));
        if left >= right || top >= bottom {
            return;
        }
        let width = self.w as usize;
        let rows = self.pixels.make_mut_slice().chunks_mut(width);
        for row in rows.take(bottom as usize).skip(top as usize) {
            row[left as usize..right as usize].fill(Rgba8Pixel { r, g, b, a: 255 });
        }
    }

    fn frame(&mut self, x: i32, y: i32, size: i32, color: Rgb) {
        self.rect(x, y, size, 1, color);
        self.rect(x, y + size - 1, size, 1, color);
        self.rect(x, y, 1, size, color);
        self.rect(x + size - 1, y, 1, size, color);
    }

    /// One character with its top left corner here, on what is already drawn.
    fn letter(&mut self, x: i32, y: i32, font: &Font, letter: u8, color: Rgb) {
        let (cw, ch) = font.cell;
        let width = self.w;
        let pixels = self.pixels.make_mut_slice();
        for row in 0..ch {
            let ink = &font.ink[(row * 95 + usize::from(letter - 32)) * cw..][..cw];
            for (col, share) in ink.iter().enumerate() {
                let (x, y) = (x + col as i32, y + row as i32);
                if *share > 0 && (0..width).contains(&x) && (0..self.h).contains(&y) {
                    let p = &mut pixels[(y * width + x) as usize];
                    let s = u32::from(*share);
                    let mix = |to: u8, from: u8| {
                        ((u32::from(to) * s + u32::from(from) * (255 - s)) / 255) as u8
                    };
                    (p.r, p.g, p.b) = (mix(color[0], p.r), mix(color[1], p.g), mix(color[2], p.b));
                }
            }
        }
    }

    fn image(self) -> Image {
        Image::from_rgba8_premultiplied(self.pixels)
    }
}

struct Font {
    cell: (usize, usize),
    ink: Vec<u8>,
}

impl Font {
    fn new(height: f32) -> windows::core::Result<Self> {
        let cell = ((height * 0.55).round() as usize, height.round() as usize);
        let cell = (cell.0.max(1), cell.1.max(1));
        Ok(Self {
            cell,
            ink: Set::Ascii.ink(cell)?,
        })
    }
}

/// Size in shares of a tile, shift down in tiles, color.
type Tile = (f32, f32, Rgb);

/// One of four patterns that take turns.
fn pattern(which: i32, c: i32, r: i32) -> Tile {
    let hole = match which {
        0 => (c + 2 * r) % 4 == 0,
        1 => (c + r) % 6 == 0,
        2 => false,
        _ => hash(c >> 1, r + 20) < 0.12 || (c > 24 && hash(c, r + 30) < (c - 24) as f32 / 8.0),
    };
    if hole {
        return (DOT, 0.0, REST);
    }
    let shift = if which == 2 {
        let step = ((hash(c >> 1, 50) - 0.5) * 2.0).round() * 0.5;
        step + (hash(c >> 1, 51) - 0.5) * 0.5
    } else {
        0.0
    };
    (1.0, shift, TONES[r as usize])
}

/// The tile at this place: the upper half runs from the left, the lower half
/// from the right.
fn tile(t: f32, share: Option<f32>, done: Option<f32>, ink: Rgb, c: i32, r: i32) -> Tile {
    let at = (if r < 3 { c } else { COLS - 1 - c }) as f32;
    let late = at + hash(r, 1) * 2.0;
    let sweep = |front: f32, new: Tile, old: Tile, long: f32| match front - late {
        d if d < 0.0 => old,
        d if d < long => ((1.0 + 2.0 * d / long) / 3.0, 0.0, ink),
        _ => new,
    };
    let rest = (DOT, 0.0, REST);
    let all = COLS as f32;
    let now = if let Some(share) = share {
        // The full tiles end exactly at the share, the front lies beyond.
        let left = share * all - at;
        if left >= 1.0 {
            let mut tile = pattern([0, 1, 3][(t / 1.6) as usize % 3], c, r);
            let wave = t % 1.6 / 0.5 * (all + 9.0) - late;
            if wave > 0.0 && wave < 4.0 {
                tile.2 = TONES[0];
            }
            tile
        } else if share < 1.0 && left > -5.0 {
            let i = 1.0 - left;
            let beat = (t * 2.5 - i / 6.0).rem_euclid(1.0);
            ((0.98 - 0.12 * i - 0.18 * beat).clamp(DOT, 1.0), 0.0, ink)
        } else {
            rest
        }
    } else {
        const WAVE: f32 = 0.6;
        let k = (t / WAVE) as i32;
        let old = if k == 0 {
            rest
        } else {
            pattern((k + 3) % 4, c, r)
        };
        let front = ease(t % WAVE / (WAVE * 0.8), 2.2) * (all + 9.0);
        sweep(front, pattern(k % 4, c, r), old, 7.0)
    };
    match done {
        Some(d) => sweep(
            d / FILL * (all + 5.0),
            (1.0, 0.0, TONES[r as usize]),
            now,
            3.0,
        ),
        None => now,
    }
}

/// The block for something that takes time, `t` seconds after it appeared.
/// `share` is what is done, if that is known, `done` the seconds since the end.
/// `still` leaves out all movement.
pub fn block(
    t: f32,
    share: Option<f32>,
    done: Option<f32>,
    size: i32,
    ink: Rgb,
    still: bool,
) -> Image {
    let s = size as f32;
    let mut g = Canvas::new(BLOCK.0 * size, BLOCK.1 * size);
    g.rect(0, 0, g.w, g.h, BACKGROUND);
    let open = if still { 1.0 } else { ease(t / 0.25, 2.2) };
    let half = 2.0 + open * 14.4;
    for (r, c) in (0..ROWS).flat_map(|r| (0..COLS).map(move |c| (r, c))) {
        if (c as f32 + 0.5 - COLS as f32 / 2.0).abs() > half - 1.0 {
            continue;
        }
        let (share_of, shift, color) = match (still, share) {
            (false, _) => tile(t, share, done, ink, c, r),
            (true, None) => pattern(1, c, r),
            (true, Some(v)) => {
                let at = if r < 3 { c } else { COLS - 1 - c };
                if v * COLS as f32 - at as f32 >= 1.0 {
                    (1.0, 0.0, TONES[r as usize])
                } else {
                    (DOT, 0.0, REST)
                }
            }
        };
        let side = (((s - 1.0) * share_of).round() as i32).max(1);
        let gap = (size - 1 - side) / 2;
        let y = ((r as f32 + 1.0 + shift) * s).round() as i32;
        g.rect((c + 2) * size + gap, y + gap, side, side, color);
    }
    // The brackets start thick and get thin as they move apart.
    let thick = ((s * (1.0 - open * 0.86)).round() as i32).max(1);
    let foot = thick.max((s * 0.45).round() as i32);
    let (middle, reach) = (g.w / 2, (half * s).round() as i32);
    for (x, left) in [(middle - reach, true), (middle + reach - thick, false)] {
        let inner = if left { x } else { x + thick - foot };
        g.rect(x, 2 * size, thick, 4 * size, TEXT);
        g.rect(inner, 2 * size, foot, thick, TEXT);
        g.rect(inner, 6 * size - thick, foot, thick, TEXT);
    }
    g.image()
}

/// The opening over the whole window: the tiles leave the window behind.
pub struct Opening {
    pub size: (i32, i32),
    tile: i32,
    small: Font,
    large: Font,
}

impl Opening {
    pub fn new(size: (i32, i32), scale: f32) -> windows::core::Result<Self> {
        let tile = (size.0 as f32 / 27.0).clamp(28.0 * scale, 64.0 * scale);
        Ok(Self {
            size,
            tile: tile.round() as i32,
            small: Font::new(tile * 0.6)?,
            large: Font::new(tile * 1.2)?,
        })
    }

    pub fn draw(&self, t: f32, brief: bool, ink: Rgb) -> Image {
        let (w, h) = self.size;
        let s = self.tile;
        let mut g = Canvas::new(w, h);
        let (cols, rows) = ((w + s - 1) / s, (h + s - 1) / s);
        // The hole opens in the middle, where the name was.
        let hole = if brief {
            Some(t / BRIEF)
        } else {
            (t >= 1.58).then(|| (t - 1.58) / (FULL - 1.58))
        };
        let far = (cols as f32 / 2.0).hypot(rows as f32 / 2.0) + 4.0;
        for (y, x) in (0..rows).flat_map(|y| (0..cols).map(move |x| (y, x))) {
            let from =
                (x as f32 + 0.5 - cols as f32 / 2.0).hypot(y as f32 + 0.5 - rows as f32 / 2.0);
            let open = hole.map_or(-1.0, |p| ease(p, 1.4) * far - from - hash(x, y) * 1.4);
            if open < 0.0 {
                g.rect(x * s, y * s, s, s, BACKGROUND);
                if !brief {
                    self.field(&mut g, t, (x, y), (cols, rows), ink);
                }
            } else if open < 2.2 {
                let kind = hash(x, y + 90);
                let gap = (s as f32 * if open < 1.0 { 0.12 } else { 0.03 }).round() as i32;
                let side = s - 1 - 2 * gap;
                if open < 1.0 {
                    g.rect(x * s, y * s, s, s, BACKGROUND);
                }
                let color = if kind < 0.2 {
                    ink
                } else {
                    TONES[2 + (kind * 4.0) as usize]
                };
                if kind < 0.2 && open < 1.0 {
                    g.rect(x * s + gap, y * s + gap, side, side, color);
                } else {
                    g.frame(x * s + gap, y * s + gap, side, color);
                }
            }
        }
        if !brief {
            self.stamp(&mut g, t, ink);
        }
        g.image()
    }

    /// Three single tiles, a pause, then a flood of characters.
    fn field(
        &self,
        g: &mut Canvas,
        t: f32,
        (x, y): (i32, i32),
        (cols, rows): (i32, i32),
        ink: Rgb,
    ) {
        let s = self.tile;
        let part = |n: i32, share: f32| (n as f32 * share) as i32;
        let (ax, ay) = (part(cols, 0.38), part(rows, 0.42));
        let single = t < 0.5
            && ((t >= 0.05 && (x, y) == (ax, ay))
                || (t >= 0.2 && (x, y) == (ax + 1, ay + 1))
                || (t >= 0.33 && (x, y) == (part(cols, 0.74), part(rows, 0.2))));
        let (cw, ch) = self.small.cell;
        let (lx, ly) = (x * s + (s - cw as i32) / 2, y * s + (s - ch as i32) / 2);
        if single {
            g.rect(x * s, y * s, s - 1, s - 1, TEXT);
            g.letter(lx, ly, &self.small, b'+', BACKGROUND);
            return;
        }
        let far = ((cols - ax) as f32).hypot((rows - ay) as f32) + 2.0;
        let front = ease((t - 0.45) / 0.5, 1.5) * far;
        let since = front - ((x - ax) as f32).hypot((y - ay) as f32) - hash(x, y) * 1.6;
        if t < 0.45 || since < 0.0 {
            return;
        }
        if since < 1.3 && front < far {
            g.rect(x * s, y * s, s - 1, s - 1, ink);
            return;
        }
        g.rect(x * s, y * s, s - 1, s - 1, FIELD);
        let away =
            ((x as f32 / cols as f32 - 0.5) * 1.5).hypot((y as f32 / rows as f32 - 0.5) * 1.7);
        let light = (1.1 - away + (hash(x, y + 40) - 0.5) * 0.35).clamp(0.0, 1.0);
        let color = match light {
            l if l > 0.75 => TONES[4],
            l if l > 0.45 => TONES[5],
            _ => REST,
        };
        let letter = b" .:-=+*#%@"[(light * 9.9) as usize];
        g.letter(lx, ly, &self.small, letter, color);
    }

    /// The name: opens, is typed, is deleted, draws together to a block.
    fn stamp(&self, g: &mut Canvas, t: f32, ink: Rgb) {
        if !(0.95..1.62).contains(&t) {
            return;
        }
        let s = self.tile as f32;
        let (cw, ch) = (self.large.cell.0 as i32, self.large.cell.1 as i32);
        let text = cw * NAME.len() as i32;
        let go = ease((t - 1.48) / 0.1, 2.2);
        let up = ((t - 0.95) / 0.08).clamp(0.0, 1.0);
        let w = ((text as f32 + s * 0.9) * (1.0 - 0.55 * go)).round() as i32;
        let h = (s * 1.8 * (0.08 + 0.92 * up) * (1.0 + 0.45 * go)).round() as i32;
        let (x, y) = ((g.w - w) / 2, (g.h - h) / 2);
        g.rect(x, y, w, h, ink);
        if up < 1.0 {
            return;
        }
        // Torn edges, and some crumbs beside it.
        let tear = |n: i32, row: i32| (hash(n, row) * 3.0 * s / 40.0).round() as i32;
        let step = (self.tile / 6).max(2);
        for i in 0..(w + step - 1) / step {
            let (from, wide) = (x + i * step, step.min(w - i * step));
            let (above, below) = (tear(i, 60), tear(i, 61));
            g.rect(from, y - above, wide, above, ink);
            g.rect(from, y + h, wide, below, ink);
        }
        let crumb = (s / 8.0).round() as i32;
        for i in 0..5 {
            let off = 1 + (hash(i, 71) * 9.0 * s / 40.0) as i32;
            let cx = if hash(i, 70) < 0.5 {
                x - off - crumb
            } else {
                x + w + off
            };
            let cy = y + (hash(i, 72) * h as f32 * 0.9) as i32;
            g.rect(cx, cy, crumb, crumb, ink);
        }
        let typed = if t < 1.4 {
            (t - 1.02) / 0.015
        } else {
            NAME.len() as f32 - (t - 1.4) / 0.008
        };
        if go == 0.0 {
            for (i, letter) in NAME.bytes().take(typed.max(0.0) as usize).enumerate() {
                let left = (g.w - text) / 2 + i as i32 * cw;
                g.letter(left, (g.h - ch) / 2, &self.large, letter, BACKGROUND);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INK: Rgb = [255, 0, 0];

    fn pixels(image: &Image) -> Vec<Rgba8Pixel> {
        image.to_rgba8_premultiplied().unwrap().as_slice().to_vec()
    }

    /// Full tiles in the top row and in the bottom row, whose ends are open.
    fn full(share: f32) -> (usize, usize) {
        let image = block(1.0, Some(share), None, 10, INK, true);
        let px = pixels(&image);
        let count = |row: usize| {
            (0..COLS as usize)
                .filter(|c| px[(row * 10 + 1) * 340 + (c + 2) * 10 + 1].r > 0x50)
                .count()
        };
        (count(1), count(6))
    }

    #[test]
    fn block_ends_at_the_true_share() {
        assert_eq!(full(0.0), (0, 0));
        assert_eq!(full(0.5), (15, 15));
        assert_eq!(full(1.0), (30, 30));
        for (c, r) in (0..COLS).flat_map(|c| (0..ROWS).map(move |r| (c, r))) {
            // Moving: nothing beyond the share looks done, only the front.
            let at = if r < 3 { c } else { COLS - 1 - c };
            for t in 0..40 {
                let (_, _, color) = tile(t as f32 * 0.1, Some(0.4), None, INK, c, r);
                assert!(at < 12 || color == INK || color == REST, "{c} {r} {t}");
                assert!(at >= 12 || color != INK, "{c} {r} {t}");
            }
            let (size, _, color) = tile(1.0, None, Some(FILL), INK, c, r);
            assert!(size == 1.0 && color != REST, "{c} {r}");
        }
    }

    #[test]
    fn loop_has_no_seam() {
        for (c, r) in (0..COLS).flat_map(|c| (0..ROWS).map(move |r| (c, r))) {
            assert_eq!(
                tile(2.41, None, None, INK, c, r).2,
                tile(4.81, None, None, INK, c, r).2
            );
        }
    }

    #[test]
    fn opening_covers_and_then_leaves_the_window() {
        for size in [(760, 520), (300, 1300), (2500, 400), (1, 1)] {
            let o = Opening::new(size, 1.0).unwrap();
            for (brief, end) in [(false, FULL), (true, BRIEF)] {
                let first = pixels(&o.draw(0.0, brief, INK));
                assert!(first.iter().all(|p| p.a == 255), "{size:?} {brief}");
                let last = pixels(&o.draw(end, brief, INK));
                assert!(last.iter().all(|p| p.a == 0), "{size:?} {brief}");
                for i in 1..20 {
                    let _ = o.draw(end * i as f32 / 20.0, brief, INK);
                }
            }
        }
    }
}
