//! The moving tiles of the window: the opening and the block shown while
//! something is waited for. Everything is a function of time, so the same
//! moment always gives the same picture.

use crate::colors::Paper;
use crate::glyphs::Set;
use crate::letters::Rgb;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

/// Seconds of the full opening and of the short one.
pub const FULL: f32 = 2.0;
pub const BRIEF: f32 = 0.55;
/// When the full opening begins to open.
const HOLE: f32 = 1.6;
/// Seconds in which the block fills up at the end, and then opens.
pub const FILL: f32 = 0.15;
pub const LEAVE: f32 = 0.3;
/// Seconds from the end until the block is full and has rested a moment.
pub const FULL_BLOCK: f32 = FILL + 0.05;
/// Seconds in which the full block becomes the word and shows it.
pub const WORD: f32 = 1.8;
/// Width of a letter, then its openings: left, top, width, height. In quarters
/// of a tile, the letters are 24 high and touch.
type Letter = (i32, &'static [(i32, i32, i32, i32)]);
const E: Letter = (13, &[(5, 5, 8, 3), (5, 16, 8, 3)]);
const COMPLETED: [Letter; 9] = [
    (13, &[(5, 8, 8, 8)]),
    (13, &[(5, 5, 3, 14)]),
    (16, &[(4, 6, 3, 18), (9, 6, 3, 18)]),
    (13, &[(5, 5, 4, 5), (5, 15, 8, 9)]),
    (13, &[(5, 0, 8, 17)]),
    E,
    (13, &[(0, 8, 4, 16), (9, 8, 4, 16)]),
    E,
    (13, &[(4, 6, 5, 12), (11, 0, 2, 3), (11, 21, 2, 3)]),
];
/// Seconds of each of the four movements.
const WAVE: f32 = 0.6;
/// Tiles of the block, and of its picture with the brackets around it.
const COLS: i32 = 30;
const ROWS: i32 = 6;
pub const BLOCK: (i32, i32) = (COLS + 4, ROWS + 2);

/// Size of a tile that is not there yet.
const DOT: f32 = 0.28;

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
        self.fill(x, y, w, h, Rgba8Pixel { r, g, b, a: 255 });
    }

    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: Rgba8Pixel) {
        let (left, right) = (x.clamp(0, self.w), (x + w).clamp(0, self.w));
        let (top, bottom) = (y.clamp(0, self.h), (y + h).clamp(0, self.h));
        if left >= right || top >= bottom {
            return;
        }
        let width = self.w as usize;
        let rows = self.pixels.make_mut_slice().chunks_mut(width);
        for row in rows.take(bottom as usize).skip(top as usize) {
            row[left as usize..right as usize].fill(color);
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

/// A tile at x, y with its width and height, in tiles. The last one says that
/// it touches its neighbor.
type Pose = (f32, f32, f32, f32, Rgb, bool);

/// How far a place is from where its row begins: the upper half runs from the
/// left, the lower half from the right.
fn from_start(c: i32, r: i32) -> f32 {
    (if r < 3 { c } else { COLS - 1 - c }) as f32
}

/// When this group of five columns has its turn.
fn turn(c: i32) -> f32 {
    [0.0, 3.0, 1.0, 5.0, 2.0, 4.0][(c / 5) as usize]
}

/// Where the tile stands in one of the four pictures, None in a hole. The third
/// squeezes together while `q` goes from 0 to 1.
fn pose(k: &Paper, which: i32, c: i32, r: i32, q: f32) -> Option<Pose> {
    let (x, y, color) = (c as f32, r as f32, k.tones[r as usize]);
    match which {
        0 if (c + 2 * r) % 4 == 0 && r != 2 && r != 3 => None,
        1 if (c + r) % 6 == 0 => None,
        3 if hash(c >> 1, r + 20) < 0.12 => None,
        2 => {
            let e = ease((q - turn(c) * 0.07) / 0.5, 2.2);
            if (c + r) % 6 == 0 && e < 0.5 {
                return None;
            }
            let high = 1.0 - 0.16 * (hash(c >> 1, 50) * 3.0).floor() * e;
            let off = (hash(c >> 1, 51) - 0.5) * 2.0 * e;
            let top = 3.0 + (y - 3.0) * high + off * (1.0 - high) * 3.0;
            Some((x, top, 1.0, high, color, false))
        }
        _ => Some((x, y, 1.0, 1.0, color, which != 1)),
    }
}

/// A part of the front that runs over the tiles: small, growing, in ink.
fn front(d: f32, long: f32, k: &Paper) -> (f32, Rgb) {
    ((1.0 + 2.0 * d / long) / 3.0, k.ink)
}

/// The place of the 30 x 6 tiles in a picture.
struct Field {
    g: Canvas,
    size: f32,
    x: f32,
    y: f32,
    k: Paper,
    /// Columns further from the middle are not there yet.
    reach: f32,
}

impl Field {
    fn open(&self, x: f32) -> bool {
        (x + 0.5 - COLS as f32 / 2.0).abs() <= self.reach
    }

    fn put(&mut self, (x, y, w, h, color, fused): Pose) {
        let joint = i32::from(!fused);
        let at = |from: f32, v: f32| (from + v * self.size).round() as i32;
        let (left, top) = (at(self.x, x), at(self.y, y));
        let right = (at(self.x, x + w) - joint).max(left + 1);
        let bottom = (at(self.y, y + h) - joint).max(top + 1);
        let left = left.max(at(self.x, 0.0));
        let right = right.min(at(self.x, COLS as f32));
        self.g.rect(left, top, right - left, bottom - top, color);
    }

    /// A tile in the middle of its place.
    fn dot(&mut self, c: i32, r: i32, size: f32, color: Rgb) {
        let gap = (1.0 - size) / 2.0;
        self.put((c as f32 + gap, r as f32 + gap, size, size, color, false));
    }

    /// Length unknown: four pictures in turn, each with its own movement.
    fn unknown(&mut self, t: f32) {
        let turns = (t / WAVE) as i32;
        let q = t % WAVE / WAVE;
        for r in 0..ROWS {
            match turns % 4 {
                0 => self.shoot(q, r, turns == 0),
                1 => self.glide(q, r),
                now => {
                    for c in (0..COLS)
                        .filter(|c| self.open(*c as f32))
                        .collect::<Vec<_>>()
                    {
                        if now == 2 {
                            if let Some(p) = pose(&self.k, 2, c, r, q) {
                                self.put(p);
                            }
                        } else {
                            self.fuse(q, c, r);
                        }
                    }
                }
            }
        }
    }

    /// Flat tiles shoot in and grow to their height.
    fn shoot(&mut self, q: f32, r: i32, first: bool) {
        let far = ease(q / 0.85, 1.7) * (COLS as f32 + 17.0);
        for c in 0..COLS {
            if !self.open(c as f32) {
                continue;
            }
            let d = far - from_start(c, r) - hash(r, 1) * 2.0;
            let pose = if d < 0.0 {
                if first {
                    self.dot(c, r, DOT, self.k.divider);
                    continue;
                }
                pose(&self.k, 3, c, r, 1.0)
            } else if d < 14.0 {
                let high = 0.34 + 0.6 * d / 14.0;
                let wide = if d < 3.0 { 0.5 + 0.12 * d } else { 1.0 };
                let color = if d < 6.0 {
                    self.k.ink
                } else {
                    self.k.tones[r as usize]
                };
                let (x, y) = (c as f32 + (1.0 - wide) / 2.0, r as f32 + (1.0 - high) / 2.0);
                (d as i32 != 5).then_some((x, y, wide, high, color, d >= 3.0))
            } else {
                pose(&self.k, 0, c, r, 0.0)
            };
            if let Some(p) = pose {
                self.put(p);
            }
        }
    }

    /// The next picture glides over the old one, group after group.
    fn glide(&mut self, q: f32, r: i32) {
        let up = r < 3;
        let at = |c: i32| {
            let group = (c + r) / 6;
            let lead = if up { group } else { 5 - group } as f32;
            let left = (COLS + 2) as f32 * (1.0 - ease((q - lead * 0.05) / 0.62, 2.2));
            c as f32 + if up { left } else { -left }
        };
        let edge = if up { at(0) } else { at(COLS - 1) };
        for c in 0..COLS {
            let x = c as f32;
            let old = if up { x + 1.0 <= edge } else { x >= edge + 1.0 };
            if old
                && self.open(x)
                && let Some(p) = pose(&self.k, 0, c, r, 0.0)
            {
                self.put(p);
            }
        }
        for c in 0..COLS {
            let x = at(c);
            if x > -1.0
                && x < COLS as f32
                && self.open(x)
                && let Some(mut p) = pose(&self.k, 1, c, r, 0.0)
            {
                p.0 = x;
                if from_start(c, r) < 3.0 && q < 0.6 {
                    p.4 = self.k.ink;
                }
                self.put(p);
            }
        }
    }

    /// The squeezed columns spring back and join.
    fn fuse(&mut self, q: f32, c: i32, r: i32) {
        let e = (q - turn(c) * 0.09 - hash(c, r + 60) * 0.12) / 0.2;
        let new = e >= 0.0;
        match pose(&self.k, if new { 3 } else { 2 }, c, r, 1.0) {
            Some(mut p) => {
                if new && e < 1.0 && hash(c, r + 80) < 0.45 {
                    p.4 = self.k.tones[0];
                }
                self.put(p);
            }
            None if !new => self.dot(c, r, DOT, self.k.divider),
            None => {}
        }
    }

    /// Share known: full tiles end exactly there, the front lies beyond it, and
    /// tiles fly to it through the empty part.
    fn known(&mut self, t: f32, share: f32, ends: bool) {
        for (c, r) in places() {
            if !self.open(c as f32) {
                continue;
            }
            let at = from_start(c, r);
            let left = share * COLS as f32 - at;
            let color = self.k.tones[r as usize];
            if share >= 1.0 {
                self.dot(c, r, 1.0, color);
            } else if left >= 1.0 {
                // A pulse travels to the front, the columns give way to it.
                let w = t % 1.8 / 0.8 * (share * COLS as f32 + 6.0) - at;
                let high = if !ends && w > 0.0 && w < 5.0 {
                    1.0 - 0.3 * (w / 5.0 * std::f32::consts::PI).sin()
                } else {
                    1.0
                };
                let light = !ends && w > 1.0 && w < 4.0;
                let top = 3.0 + (r as f32 - 3.0) * high;
                let color = if light { self.k.tones[0] } else { color };
                self.put((c as f32, top, 1.0, high, color, false));
            } else if left > -5.0 {
                let i = 1.0 - left;
                let beat = 0.5 + 0.5 * (std::f32::consts::TAU * (t * 1.25 - i / 6.0)).cos();
                let size = (0.98 - 0.12 * i - 0.16 * beat).clamp(DOT, 1.0);
                self.dot(c, r, size, self.k.ink);
            } else {
                self.dot(c, r, DOT, self.k.divider);
            }
        }
        let (from, to) = (COLS as f32 - 1.0, share * COLS as f32 + 4.0);
        if ends || from - to < 2.0 {
            return;
        }
        for (r, i) in (0..ROWS).flat_map(|r| (0..2).map(move |i| (r, i))) {
            let turns = t / 1.8 + hash(r, 90) + i as f32 / 2.0;
            let u = turns.fract();
            if u > 0.9 || hash(turns as i32, r + i * 9) < 0.2 {
                continue;
            }
            let at = from + (to - from) * ease(u / 0.9, 1.6);
            let x = if r < 3 { at } else { COLS as f32 - 1.0 - at };
            let high = 0.4 + 0.35 * u;
            let color = if u > 0.72 {
                self.k.ink
            } else {
                self.k.tones[5]
            };
            let wide = 1.0 + 1.2 * (1.0 - u);
            if !self.open(x) || !self.open(x + wide - 1.0) {
                continue;
            }
            self.put((x, r as f32 + (1.0 - high) / 2.0, wide, high, color, true));
        }
    }

    /// The end: the front runs once over everything and leaves it full.
    fn fill(&mut self, done: f32) {
        for (c, r) in places() {
            let d = done / FILL * (COLS as f32 + 5.0) - from_start(c, r) - hash(r, 1) * 2.0;
            if d >= 0.0 {
                self.put((c as f32, r as f32, 1.0, 1.0, self.k.back, true));
                let (size, color) = if d < 3.0 {
                    front(d, 3.0, &self.k)
                } else {
                    (1.0, self.k.tones[r as usize])
                };
                self.dot(c, r, size, color);
            }
        }
    }

    /// The full block becomes COMPLETED: its columns squeeze, then the tiles
    /// jump and join group by group, and only the openings of the letters stay
    /// empty. `u` seconds since it was full, `gone` as in `leave`.
    fn word(&mut self, u: f32, gone: f32) {
        for (c, r) in places() {
            if stays(c) <= gone {
                continue;
            }
            let (x, y) = (c as f32, r as f32);
            let e = ease((u - hash(c >> 1, 52) * 0.06) / 0.2, 2.2);
            let high = 1.0 - 0.16 * (hash(c >> 1, 50) * 3.0).floor() * e;
            let off = (hash(c >> 1, 51) - 0.5) * 2.0 * e;
            let top = 3.0 + (y - 3.0) * high + off * (1.0 - high) * 3.0;
            let late = hash(c, r + 500) > 0.92;
            let group = 0.22 + turn(c) * 0.065;
            let go = group + hash(c, r + 60) * 0.1 + if late { 0.12 } else { 0.0 };
            let p = (u - go) / 0.16;
            let color = self.k.tones[r as usize];
            if p < 0.0 {
                if !late || u < group {
                    self.put((x, top, 1.0, high, color, false));
                }
            } else if p < 1.0 {
                let k = ease(p, 2.2);
                let color = if hash(c, r + 80) < 0.25 {
                    self.k.ink
                } else if hash(c, r + 81) < 0.5 {
                    self.k.tones[0]
                } else {
                    color
                };
                let high = high + (1.0 - high) * k;
                self.put((x, top + (y - top) * k, 1.0, high, color, false));
            } else {
                self.put((x, y, 1.0, 1.0, color, true));
                self.openings(c, r);
            }
        }
    }

    /// What is empty in this tile, and the thin joint where a letter begins.
    fn openings(&mut self, c: i32, r: i32) {
        let mut left = 0;
        for (wide, holes) in COMPLETED {
            for (x, y, w, h) in holes {
                let (from, to) = ((left + x).max(c * 4), (left + x + w).min(c * 4 + 4));
                let (top, end) = ((*y).max(r * 4), (y + h).min(r * 4 + 4));
                if from < to && top < end {
                    let [x, y, w, h] = [from, top, to - from, end - top].map(|v| v as f32 / 4.0);
                    self.put((x, y, w, h, self.k.back, true));
                }
            }
            if left > 0 && left / 4 == c {
                let joint = (left as f32 / 4.0, r as f32, 0.09, 1.0, self.k.back, true);
                self.put(joint);
            }
            left += wide;
        }
    }

    /// They start thick in the middle and get thin as they move apart.
    fn brackets(&mut self, open: f32) {
        let s = self.size;
        let thick = ((s * (1.0 - open * 0.86)).round() as i32).max(1);
        let foot = thick.max((s * 0.45).round() as i32);
        let (middle, reach) = (
            (self.x + s * COLS as f32 / 2.0).round() as i32,
            ((2.0 + open * 14.4) * s).round() as i32,
        );
        let (top, size) = (self.y.round() as i32 + s as i32, s as i32);
        for (x, left) in [(middle - reach, true), (middle + reach - thick, false)] {
            let inner = if left { x } else { x + thick - foot };
            self.g.rect(x, top, thick, 4 * size, self.k.tones[0]);
            self.g.rect(inner, top, foot, thick, self.k.tones[0]);
            self.g
                .rect(inner, top + 4 * size - thick, foot, thick, self.k.tones[0]);
        }
    }
}

/// When this column goes as the band opens from the middle.
fn stays(c: i32) -> f32 {
    (c as f32 + 0.5 - COLS as f32 / 2.0).abs() + hash(c, 7) * 2.0
}

fn places() -> impl Iterator<Item = (i32, i32)> {
    (0..ROWS).flat_map(|r| (0..COLS).map(move |c| (c, r)))
}

/// The block for something that takes time, `t` seconds after it appeared.
/// `share` is what is done, if that is known, `done` the seconds since the end.
/// `word`: the end shows COMPLETED. `still` leaves out all movement.
pub fn block(
    t: f32,
    share: Option<f32>,
    done: Option<f32>,
    word: bool,
    size: i32,
    k: &Paper,
    still: bool,
) -> Image {
    let s = size as f32;
    let mut g = Canvas::new(BLOCK.0 * size, BLOCK.1 * size);
    g.rect(0, 0, g.w, g.h, k.back);
    let open = if still { 1.0 } else { ease(t / 0.25, 2.2) };
    let mut field = Field {
        g,
        size: s,
        x: 2.0 * s,
        y: s,
        k: *k,
        reach: 1.0 + open * 14.4,
    };
    let since = done.map_or(-1.0, |d| d - FULL_BLOCK);
    if word && since >= 0.0 {
        field.word(if still { WORD } else { since }, -1.0);
    } else if still {
        for (c, r) in places() {
            let full = match share {
                _ if done.is_some() => true,
                Some(v) => v * COLS as f32 - from_start(c, r) >= 1.0,
                None => (c + r) % 6 != 0,
            };
            if full {
                field.dot(c, r, 1.0, k.tones[r as usize]);
            } else {
                field.dot(c, r, DOT, k.divider);
            }
        }
    } else {
        match share {
            Some(share) => field.known(t, share, done.is_some()),
            None => field.unknown(t),
        }
        // Nothing to fill up if everything was done already.
        if let Some(done) = done
            && share.is_none_or(|s| s < 1.0)
        {
            field.fill(done);
        }
    }
    field.brackets(open);
    field.g.image()
}

/// The full block leaves: its whole band opens from the middle, tile by tile.
/// `p` goes from 0 to 1, `top` is where the block lies in the band.
pub fn leave(p: f32, band: (i32, i32), top: i32, word: bool, size: i32, k: &Paper) -> Image {
    let s = size as f32;
    let half = band.0 as f32 / s / 2.0;
    let gone = ease(p, 1.4) * (half + 3.0);
    let mut g = Canvas::new(band.0, band.1);
    let (middle, wide) = (band.0 / 2, half.ceil() as i32 + 1);
    for (j, i) in (0..=band.1 / size).flat_map(|j| (-wide..wide).map(move |i| (j, i))) {
        if (i as f32 + 0.5).abs() + hash(i, j) * 2.0 > gone {
            g.rect(middle + i * size, j * size, size, size, k.back);
        }
    }
    let mut field = Field {
        g,
        size: s,
        x: (middle - COLS / 2 * size) as f32,
        y: (top + size) as f32,
        k: *k,
        reach: COLS as f32,
    };
    if word {
        field.word(WORD, gone);
    }
    for (c, r) in places() {
        let from = (c as f32 + 0.5 - COLS as f32 / 2.0).abs();
        if !word && stays(c) > gone {
            field.dot(c, r, 1.0, k.tones[r as usize]);
        }
        let e = gone - from - hash(c, r) * 2.0;
        if e > 0.0 && e < 2.0 {
            let color = if hash(c, r + 90) < 0.2 {
                k.ink
            } else {
                k.tones[4]
            };
            let (x, y) = (field.x as i32 + c * size, field.y as i32 + r * size);
            field.g.frame(x + 1, y + 1, (size - 3).max(1), color);
        }
    }
    if gone < 15.0 {
        field.brackets(1.0);
    }
    field.g.image()
}

/// The logo in cells: the post dissolves toward its top, the foot is in ink.
const MARK: [&[u8; 4]; 8] = [
    b"#.#.", b"....", b"#.#.", b"....", b"#.#.", b".#.#", b"#.#.", b".#.#",
];
const MARK_SIZE: (i32, i32) = (10, 14);
const POST: f32 = 4.0;
const FOOT: f32 = 10.0;
/// Between two letters of the name, in cells.
const JOINT: f32 = 0.16;
/// The name beside the post, as high as the foot. Like COMPLETED, but a quarter
/// is here a sixth of a cell of the logo.
const L: Letter = (13, &[(5, 0, 8, 18)]);
const T: Letter = (13, &[(0, 6, 4, 18), (9, 6, 4, 18)]);
const R: Letter = (
    15,
    &[(5, 5, 5, 4), (5, 14, 5, 10), (13, 0, 2, 2), (13, 10, 2, 3)],
);
const NAME: [Letter; 11] = [
    L,
    E,
    T,
    T,
    E,
    R,
    (18, &[(5, 7, 2, 17), (11, 7, 2, 17), (8, 0, 2, 4)]),
    (15, &[(5, 0, 5, 18)]),
    R,
    (
        16,
        &[(5, 6, 6, 4), (5, 15, 6, 9), (0, 0, 3, 3), (13, 0, 3, 3)],
    ),
    L,
];

/// The part of the way from `a` to `b` that is done, from 0 to 1.
fn part(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}

fn mix(a: f32, b: f32, p: f32) -> f32 {
    a + (b - a) * p
}

/// Where the logo stands and how large its cells are, in pixels.
#[derive(Clone, Copy, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub cell: f32,
}

impl Place {
    fn rect(&self, g: &mut Canvas, (x, y, w, h): (f32, f32, f32, f32), color: Rgb) {
        let at = |from: f32, v: f32| (from + v * self.cell).round() as i32;
        let (left, top) = (at(self.x, x), at(self.y, y));
        let wide = (at(self.x, x + w) - left).max(1);
        let high = (at(self.y, y + h) - top).max(1);
        g.rect(left, top, wide, high, color);
    }

    /// The loose squares of the post in this row.
    fn row(&self, g: &mut Canvas, r: i32, color: Rgb) {
        for (c, cell) in MARK[r as usize].iter().enumerate() {
            if *cell == b'#' {
                self.rect(g, (c as f32, r as f32, 1.0, 1.0), color);
            }
        }
    }
}

/// The logo alone, with cells of this many pixels.
pub fn logo(cell: i32, k: &Paper) -> Image {
    let mut g = Canvas::new(MARK_SIZE.0 * cell, MARK_SIZE.1 * cell);
    let spot = Place {
        x: 0.0,
        y: 0.0,
        cell: cell as f32,
    };
    let top = MARK.len() as i32;
    for r in 0..top {
        spot.row(&mut g, r, k.tones[0]);
    }
    let high = (MARK_SIZE.1 - top) as f32;
    spot.rect(&mut g, (0.0, top as f32, POST, high), k.tones[0]);
    let wide = MARK_SIZE.0 as f32 - POST;
    spot.rect(&mut g, (POST, FOOT, wide, 4.0), k.ink);
    g.image()
}

/// The opening over the whole window: the logo comes, shows the name, flies to its
/// place in the window and the tiles leave the window behind from there.
pub struct Opening {
    pub size: (i32, i32),
    pub home: Place,
    tile: i32,
    font: Font,
    /// The last two pictures. The older one is no longer shown, and drawing on it
    /// saves asking for new memory 60 times a second.
    last: [SharedPixelBuffer<Rgba8Pixel>; 2],
}

/// One moment of the logo.
struct Moment {
    /// Logo and name before the flight, and now.
    rest: Place,
    now: Place,
    /// Cells of the foot at the end of the movement across.
    foot: f32,
    /// The name has drawn together to the foot, or is doing so.
    back: bool,
    flies: bool,
}

impl Opening {
    pub fn new(size: (i32, i32), scale: f32, home: Place) -> windows::core::Result<Self> {
        let tile = (size.0 as f32 / 27.0).clamp(28.0 * scale, 64.0 * scale);
        Ok(Self {
            size,
            home,
            tile: tile.round() as i32,
            font: Font::new(tile * 0.6)?,
            last: [(); 2].map(|()| SharedPixelBuffer::new(size.0 as u32, size.1 as u32)),
        })
    }

    /// The short opening is the end of the full one, with the logo alone.
    fn time(t: f32, brief: bool) -> f32 {
        if brief { t + FULL - BRIEF } else { t }
    }

    /// When the hole begins, before that nothing below is seen.
    pub fn opens(t: f32, brief: bool) -> bool {
        Self::time(t, brief) >= HOLE
    }

    fn moment(&self, t: f32, brief: bool) -> Moment {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let (mark, high) = (MARK_SIZE.0 as f32, MARK_SIZE.1 as f32);
        let name = NAME.iter().map(|l| l.0).sum::<i32>() as f32 / 6.0;
        let cell = (self.tile as f32 / 2.0)
            .min(w * 0.86 / (POST + name))
            .min(h * 0.8 / high);
        let wide = if brief { mark } else { POST + name };
        let rest = Place {
            x: ((w - wide * cell) / 2.0).round(),
            y: ((h - high * cell) / 2.0).round(),
            cell,
        };
        let go = ease(part(t, 1.53, 1.82), 2.6);
        let back = if brief {
            1.0
        } else {
            ease(part(t, 1.45, 1.55), 2.2)
        };
        Moment {
            rest,
            now: Place {
                x: mix(rest.x, self.home.x, go),
                y: mix(rest.y, self.home.y, go),
                cell: mix(cell, self.home.cell, go),
            },
            foot: mix(name, mark - POST, back),
            back: back > 0.0,
            flies: go > 0.0,
        }
    }

    pub fn draw(&mut self, t: f32, brief: bool, k: &Paper) -> Image {
        let t = Self::time(t, brief);
        let (w, h) = self.size;
        let s = self.tile;
        self.last.swap(0, 1);
        let pixels = std::mem::replace(&mut self.last[0], SharedPixelBuffer::new(0, 0));
        let mut g = Canvas { w, h, pixels };
        let (cols, rows) = ((w + s - 1) / s, (h + s - 1) / s);
        let m = self.moment(t, brief);
        // The hole opens where the logo has its place.
        let hole = (t >= HOLE).then(|| ease(part(t, HOLE, FULL), 1.4));
        let middle = (
            (self.home.x + 5.0 * self.home.cell) / s as f32,
            (self.home.y + 7.0 * self.home.cell) / s as f32,
        );
        let far = middle
            .0
            .max(cols as f32 - middle.0)
            .hypot(middle.1.max(rows as f32 - middle.1))
            + 4.0;
        for (y, x) in (0..rows).flat_map(|y| (0..cols).map(move |x| (y, x))) {
            let from = (x as f32 + 0.5 - middle.0).hypot(y as f32 + 0.5 - middle.1);
            let open = hole.map_or(-1.0, |p| p * far - from - hash(x, y) * 1.4);
            if open < 0.0 {
                if brief {
                    g.rect(x * s, y * s, s, s, k.back);
                } else {
                    self.field(&mut g, t, (x, y), (cols, rows), &m, k);
                }
            } else if open < 2.2 && t < FULL {
                let kind = hash(x, y + 90);
                let gap = (s as f32 * if open < 1.0 { 0.12 } else { 0.03 }).round() as i32;
                let side = s - 1 - 2 * gap;
                if open < 1.0 {
                    g.rect(x * s, y * s, s, s, k.back);
                } else {
                    g.fill(x * s, y * s, s, s, Rgba8Pixel::default());
                }
                let color = if kind < 0.2 {
                    k.ink
                } else {
                    k.tones[2 + (kind * 4.0) as usize]
                };
                if kind < 0.2 && open < 1.0 {
                    g.rect(x * s + gap, y * s + gap, side, side, color);
                } else {
                    g.frame(x * s + gap, y * s + gap, side, color);
                }
            } else {
                g.fill(x * s, y * s, s, s, Rgba8Pixel::default());
            }
        }
        if t < FULL {
            self.mark(&mut g, t, brief, &m, k);
        }
        self.last[0] = g.pixels.clone();
        g.image()
    }

    /// Three single tiles, a pause, then a flood of characters. The first tile lies
    /// where the post will stand.
    fn field(
        &self,
        g: &mut Canvas,
        t: f32,
        (x, y): (i32, i32),
        (cols, rows): (i32, i32),
        m: &Moment,
        k: &Paper,
    ) {
        let s = self.tile;
        // With the joint to the next ones. Nothing is drawn twice, these are most
        // pixels of the window.
        let mut tile = |color| {
            g.rect(x * s, y * s, s - 1, s - 1, color);
            g.rect(x * s + s - 1, y * s, 1, s, k.back);
            g.rect(x * s, y * s + s - 1, s - 1, 1, k.back);
        };
        let Place {
            x: left,
            y: top,
            cell,
        } = m.rest;
        let (ax, ay) = (
            ((left + cell) / s as f32) as i32,
            ((top + 12.0 * cell) / s as f32) as i32,
        );
        let away = ((cols as f32 * 0.78) as i32, (rows as f32 * 0.2) as i32);
        if t <= 0.32 {
            let on = (t >= 0.04 && (x, y) == (ax, ay))
                || (t >= 0.14 && (x, y) == (ax + 1, ay - 1))
                || (t >= 0.24 && (x, y) == away);
            return tile(if on { k.tones[0] } else { k.back });
        }
        let far = (ax.max(cols - ax) as f32).hypot(ay.max(rows - ay) as f32) + 2.0;
        let front = ease(part(t, 0.32, 0.72), 1.5) * far;
        let since = front - ((x - ax) as f32).hypot((y - ay) as f32) - hash(x, y) * 1.6;
        if since < 0.0 || self.quiet(t, (x, y), m) {
            return tile(k.back);
        }
        if since < 1.3 && front < far {
            return tile(k.ink);
        }
        tile(k.surface);
        let away =
            ((x as f32 / cols as f32 - 0.5) * 1.5).hypot((y as f32 / rows as f32 - 0.5) * 1.7);
        let light = (1.1 - away + (hash(x, y + 40) - 0.5) * 0.35).clamp(0.0, 1.0);
        let color = match light {
            l if l > 0.75 => k.tones[5],
            l if l > 0.45 => k.dark,
            _ => k.divider,
        };
        let letter = b" .:-=+*#%@"[(light * 9.9) as usize];
        let (cw, ch) = self.font.cell;
        let (lx, ly) = (x * s + (s - cw as i32) / 2, y * s + (s - ch as i32) / 2);
        g.letter(lx, ly, &self.font, letter, color);
    }

    /// No characters here: beside logo and name, until these fly away.
    fn quiet(&self, t: f32, (x, y): (i32, i32), m: &Moment) -> bool {
        let Place {
            x: left,
            y: top,
            cell,
        } = m.rest;
        let s = self.tile as f32;
        let (x, y) = (x as f32 * s, y as f32 * s);
        let near = |wide: f32, from: f32| {
            x + s > left - cell
                && x < left + (wide + 1.0) * cell
                && y + s > top + (from - 1.0) * cell
                && y < top + (MARK_SIZE.1 as f32 + 1.0) * cell
        };
        if m.flies {
            false
        } else if m.back {
            near(POST + m.foot, 0.0)
        } else {
            (t > 0.7 && near(POST, 0.0)) || (t > 0.8 && near(POST + m.foot, FOOT))
        }
    }

    /// The post shoots up through the window, sinks and leaves its loose squares
    /// behind; the foot shoots across, is the name, and draws together.
    fn mark(&self, g: &mut Canvas, t: f32, brief: bool, m: &Moment, k: &Paper) {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let Place {
            x: left,
            y: top,
            cell,
        } = m.rest;
        let (color, solid) = (k.tones[0], MARK.len() as f32);
        let up = ease(part(t, 0.62, 0.76), 1.8);
        let low = part(t, 0.76, 0.96);
        let (above, below) = (-top / cell - 1.0, (h - top) / cell);
        if up <= 0.0 {
            return;
        }
        if low <= 0.0 {
            let (wide, high) = (if t < 0.7 { 1.0 } else { POST }, (h / cell + 2.0) * up);
            let post = ((POST - wide) / 2.0, below - high, wide, high);
            m.now.rect(g, post, color);
        } else {
            let from = mix(above, solid, ease(low, 1.8));
            let to = mix(below, MARK_SIZE.1 as f32, ease(low / 0.6, 2.2));
            m.now.rect(g, (0.0, from, POST, to - from), color);
            for r in above.floor() as i32..MARK.len() as i32 {
                if r as f32 + 1.0 > from {
                    break;
                }
                if r >= 0 {
                    m.now.row(g, r, color);
                } else if low < 1.0 && r % 2 == 0 && (r + 20) as f32 / 20.0 > (low - 0.6) * 2.0 {
                    // It was longer than the logo; these go from the top.
                    m.now.rect(g, (0.0, r as f32, 1.0, 1.0), color);
                    m.now.rect(g, (2.0, r as f32, 1.0, 1.0), color);
                }
            }
        }
        let go = ease(part(t, 0.78, 0.88), 2.2);
        if go <= 0.0 {
            return;
        }
        let come = ease(part(t, 0.88, 1.0), 2.2);
        let across = (w - left) / cell - POST;
        let wide = if t < 0.88 {
            across * go
        } else {
            mix(across, m.foot, come)
        };
        let high = if t < 0.84 { 1.0 } else { 4.0 };
        let foot = (POST, FOOT + (4.0 - high) / 2.0, wide, high);
        m.now.rect(g, foot, k.ink);
        if !brief && come >= 1.0 && !m.back {
            self.name(g, t, m, k);
        }
    }

    /// Cuts the openings of the letters into the foot, one after the other.
    fn name(&self, g: &mut Canvas, t: f32, m: &Moment, k: &Paper) {
        let mut x = POST;
        for (i, (wide, holes)) in NAME.iter().enumerate() {
            if t <= 1.0 + i as f32 * 0.012 {
                return;
            }
            for (left, top, w, h) in *holes {
                let [left, top, w, h] = [left, top, w, h].map(|v| *v as f32 / 6.0);
                m.now.rect(g, (x + left, FOOT + top, w, h), k.back);
            }
            m.now.rect(g, (x, FOOT, JOINT, 4.0), k.back);
            x += *wide as f32 / 6.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k() -> Paper {
        Paper {
            ink: [255, 0, 0],
            ..crate::colors::paper(0, false)
        }
    }

    fn pixels(image: &Image) -> Vec<Rgba8Pixel> {
        image.to_rgba8_premultiplied().unwrap().as_slice().to_vec()
    }

    /// The middle of the tile at this place, tiles being 10 pixels.
    fn tile(px: &[Rgba8Pixel], c: i32, r: i32) -> Rgb {
        let p = px[(((r + 1) * 10 + 5) * 340 + (c + 2) * 10 + 5) as usize];
        [p.r, p.g, p.b]
    }

    #[test]
    fn block_ends_at_the_true_share() {
        for still in [true, false] {
            for (share, columns) in [(0.0, 0.0), (0.4, 12.0), (0.5, 15.0), (1.0, 30.0)] {
                for t in 3..40 {
                    let px = pixels(&block(
                        t as f32 * 0.1,
                        Some(share),
                        None,
                        false,
                        10,
                        &k(),
                        still,
                    ));
                    // The rows in the middle, which the pulse does not move away.
                    for (c, r) in (0..COLS).flat_map(|c| [(c, 2), (c, 3)]) {
                        let full = [k().tones[r as usize], k().tones[0]].contains(&tile(&px, c, r));
                        assert_eq!(full, from_start(c, r) < columns, "{share} {t} {c} {r}");
                    }
                    let ink = px.iter().any(|p| [p.r, p.g, p.b] == k().ink);
                    assert!(!ink || (share < 1.0 && !still), "{share} {t}");
                }
            }
        }
    }

    #[test]
    fn nothing_lies_outside_the_opening_brackets() {
        for (t, share) in (0..12).flat_map(|t| [(t, None), (t, Some(0.0)), (t, Some(0.5))]) {
            let t = t as f32 * 0.02;
            let px = pixels(&block(t, share, None, false, 10, &k(), false));
            let reach = (1.0 + ease(t / 0.25, 2.2) * 14.4) * 10.0 + 11.0;
            for (i, p) in px.iter().enumerate() {
                let from = ((i % 340) as f32 - 170.0).abs();
                assert!(from < reach || p.r == k().back[0], "{t} {share:?}");
            }
        }
    }

    #[test]
    fn loop_has_no_seam() {
        for t in [2.41, 3.1, 3.7, 4.3] {
            let at = |t| pixels(&block(t, None, None, false, 10, &k(), false));
            assert!(at(t) == at(t + 4.0 * WAVE), "{t}");
        }
    }

    #[test]
    fn block_fills_up_and_then_leaves() {
        for share in [None, Some(0.3), Some(1.0)] {
            let px = pixels(&block(3.0, share, Some(FULL_BLOCK), false, 10, &k(), false));
            assert!(places().all(|(c, r)| tile(&px, c, r) == k().tones[r as usize]));
        }
        for band in [(340, 124), (2000, 124), (379, 90)] {
            for word in [false, true] {
                let at = |p| pixels(&leave(p, band, 8, word, 10, &k()));
                assert!(at(0.0).iter().all(|p| p.a == 255), "{band:?}");
                assert!(at(0.5).iter().any(|p| p.a == 0), "{band:?}");
                assert!(at(1.0).iter().all(|p| p.a == 0), "{band:?}");
            }
        }
    }

    #[test]
    fn full_block_becomes_the_word() {
        let wide: i32 = COMPLETED.iter().map(|l| l.0).sum();
        assert_eq!(wide, COLS * 4);
        // Tiles of 40 pixels: a quarter is 10.
        for (since, still) in [(1.0, false), (WORD, false), (0.0, true)] {
            let done = Some(FULL_BLOCK + since);
            let px = pixels(&block(9.0, Some(1.0), done, true, 40, &k(), still));
            let mut left = 0;
            for (wide, holes) in COMPLETED {
                for (x, y) in (0..wide).flat_map(|x| (0..24).map(move |y| (x, y))) {
                    let empty = holes
                        .iter()
                        .any(|h| (h.0..h.0 + h.2).contains(&x) && (h.1..h.1 + h.3).contains(&y));
                    let p = px[((40 + y * 10 + 7) * 34 * 40 + 80 + (left + x) * 10 + 7) as usize];
                    let color = if empty {
                        k().back
                    } else {
                        k().tones[y as usize / 4]
                    };
                    assert_eq!([p.r, p.g, p.b], color, "{since} {left} {x} {y}");
                }
                left += wide;
            }
        }
        // Starts as the full block, without a jump.
        let full = |word| {
            pixels(&block(
                9.0,
                Some(1.0),
                Some(FULL_BLOCK),
                word,
                10,
                &k(),
                false,
            ))
        };
        assert!(full(true) == full(false));
    }

    const HOME: Place = Place {
        x: 32.0,
        y: 18.0,
        cell: 2.0,
    };

    #[test]
    fn opening_covers_and_then_leaves_the_window() {
        for size in [(760, 520), (300, 1300), (2500, 400), (1, 1)] {
            let mut o = Opening::new(size, 1.0, HOME).unwrap();
            for (brief, end) in [(false, FULL), (true, BRIEF)] {
                for i in 0..100 {
                    let t = end * i as f32 / 100.0;
                    let covers = pixels(&o.draw(t, brief, &k())).iter().all(|p| p.a == 255);
                    assert!(covers || Opening::opens(t, brief), "{size:?} {brief} {t}");
                }
                let last = pixels(&o.draw(end, brief, &k()));
                assert!(last.iter().all(|p| p.a == 0), "{size:?} {brief}");
                for i in [5, 9, 12, 17, 19] {
                    // Nothing is left of the pictures drawn there before.
                    let t = end * i as f32 / 20.0;
                    let new = Opening::new(size, 1.0, HOME).unwrap().draw(t, brief, &k());
                    assert!(
                        pixels(&o.draw(t, brief, &k())) == pixels(&new),
                        "{size:?} {t}"
                    );
                }
            }
        }
    }

    #[test]
    fn logo_lands_exactly_on_the_one_of_the_window() {
        for cell in [2, 3, 5] {
            let home = Place {
                cell: cell as f32,
                ..HOME
            };
            let still = pixels(&logo(cell, &k()));
            for (brief, end) in [(false, FULL), (true, BRIEF)] {
                let mut o = Opening::new((1180, 800), 1.0, home).unwrap();
                let px = pixels(&o.draw(end - 0.02, brief, &k()));
                for (i, p) in still.iter().enumerate() {
                    let (x, y) = (i % (10 * cell as usize), i / (10 * cell as usize));
                    assert_eq!(*p, px[(y + 18) * 1180 + x + 32], "{cell} {brief} {x} {y}");
                }
            }
        }
    }

    #[test]
    fn foot_becomes_the_name() {
        // Cells of 24 pixels: a sixth is 4.
        let mut o = Opening::new((1300, 900), 1.0, HOME).unwrap();
        let spot = o.moment(1.3, false).rest;
        let px = pixels(&o.draw(1.3, false, &k()));
        assert_eq!(spot.cell, 24.0);
        let mut left = spot.x as i32 + 4 * 24;
        for (wide, holes) in NAME {
            for (x, y) in (0..wide).flat_map(|x| (0..24).map(move |y| (x, y))) {
                let empty = x == 0
                    || holes
                        .iter()
                        .any(|h| (h.0..h.0 + h.2).contains(&x) && (h.1..h.1 + h.3).contains(&y));
                let row = spot.y as i32 + 10 * 24 + y * 4 + 2;
                let p = px[(row * 1300 + left + x * 4 + 2) as usize];
                let color = if empty { k().back } else { k().ink };
                assert_eq!([p.r, p.g, p.b], color, "{left} {x} {y}");
            }
            left += wide * 4;
        }
        assert!(left < 1300 - spot.x as i32 + 4);
    }
}
