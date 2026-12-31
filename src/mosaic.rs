//! Characters drawn smaller than on the screen. Each one is shrunk once and then
//! only added, and of a new picture only what changed is drawn.

use crate::pack::{Cell, Palette};

/// Borders between characters lie on this part of a pixel, so few sizes exist.
const PART: usize = 4;

/// What stays the same while a video plays or colors change.
#[derive(Clone, PartialEq)]
pub struct Plan {
    pub cell: (usize, usize),
    pub cols: usize,
    /// Pixels of the screen, and of the picture drawn here.
    pub screen: (usize, usize),
    pub size: (usize, usize),
}

/// Where each column or row of characters begins, in parts of a pixel.
fn borders(count: usize, cell: usize, screen: usize, size: usize) -> Vec<usize> {
    let at = |i: usize| (i * cell * size * PART + screen / 2) / screen;
    (0..=count).map(at).collect()
}

/// For each pixel a character touches, the shares of its ink lines in it. The
/// shares of all pixels and lines are 1 / size of the character in sum.
fn shares(from: usize, to: usize, lines: usize) -> Vec<Vec<f32>> {
    let (from, long) = (
        (from % PART) as f32 / PART as f32,
        (to - from) as f32 / PART as f32,
    );
    let step = long / lines as f32;
    let pixels = (from + long).ceil() as usize;
    let overlap = |p: usize, l: usize| {
        let (a, b) = (from + l as f32 * step, from + (l + 1) as f32 * step);
        (b.min(p as f32 + 1.0) - a.max(p as f32)).max(0.0)
    };
    (0..pixels)
        .map(|p| (0..lines).map(|l| overlap(p, l)).collect())
        .collect()
}

pub struct Mosaic {
    plan: Plan,
    ink: Vec<u8>,
    count: usize,
    x: Vec<usize>,
    y: Vec<usize>,
    /// Character by start and length in both directions: its pixels, 256 is full.
    small: std::collections::HashMap<(u8, [usize; 4]), Box<[i32]>>,
    shown: Vec<Cell>,
    palette: Palette,
    /// Red, green, blue, times 256.
    sums: Vec<[i32; 3]>,
}

impl Mosaic {
    /// `ink` holds `count` characters side by side.
    pub fn new(plan: Plan, ink: Vec<u8>, count: usize) -> Self {
        let (cell, screen, size) = (plan.cell, plan.screen, plan.size);
        Self {
            x: borders(plan.cols, cell.0, screen.0, size.0),
            y: borders(screen.1.div_ceil(cell.1), cell.1, screen.1, size.1),
            plan,
            ink,
            count,
            small: Default::default(),
            shown: Vec::new(),
            palette: [[0; 4]; 256],
            sums: Vec::new(),
        }
    }

    pub fn fits(&self, plan: &Plan, ink: &[u8]) -> bool {
        self.plan == *plan && self.ink == ink
    }

    fn shrink(&self, letter: u8, [left, right, top, bottom]: [usize; 4]) -> Box<[i32]> {
        let (cw, ch) = self.plan.cell;
        let (across, down) = (shares(left, right, cw), shares(top, bottom, ch));
        let line = |y: usize| {
            let start = (y * self.count + usize::from(letter)) * cw;
            &self.ink[start..start + cw]
        };
        let mut out = Vec::with_capacity(across.len() * down.len());
        for v in &down {
            for h in &across {
                let mut sum = 0.0;
                for (y, v) in v.iter().enumerate().filter(|(_, v)| **v > 0.0) {
                    let row: f32 = line(y).iter().zip(h).map(|(i, h)| f32::from(*i) * h).sum();
                    sum += row * v;
                }
                out.push((sum * 256.0 / 255.0).round() as i32);
            }
        }
        out.into()
    }

    /// Red, green, blue of the whole picture.
    pub fn draw(&mut self, cells: &[Cell], palette: &Palette) -> Vec<u8> {
        let (w, h) = self.plan.size;
        let back = palette[0];
        if self.shown.len() != cells.len() || self.palette != *palette {
            self.palette = *palette;
            self.shown = vec![[0, 0]; cells.len()];
            self.sums = vec![[2, 1, 0].map(|c| i32::from(back[c]) * 256 + 128); w * h];
        }
        for i in 0..cells.len() {
            let (old, new) = (self.shown[i], cells[i]);
            if old == new {
                continue;
            }
            self.shown[i] = new;
            self.add(i, old, -1);
            self.add(i, new, 1);
        }
        let byte = |v: i32| (v >> 8).clamp(0, 255) as u8;
        self.sums.iter().flat_map(|p| p.map(byte)).collect()
    }

    fn add(&mut self, i: usize, [letter, color]: Cell, sign: i32) {
        // The first character is empty, and so is the background color.
        if letter == 0 || color == 0 {
            return;
        }
        let (w, h) = self.plan.size;
        let (col, row) = (i % self.plan.cols, i / self.plan.cols);
        let (left, top) = (self.x[col], self.y[row]);
        let (right, bottom) = (self.x[col + 1], self.y[row + 1]);
        let key = [
            left % PART,
            left % PART + right - left,
            top % PART,
            top % PART + bottom - top,
        ];
        if !self.small.contains_key(&(letter, key)) {
            let small = self.shrink(letter, key);
            self.small.insert((letter, key), small);
        }
        let small = &self.small[&(letter, key)];
        let wide = key[1].div_ceil(PART);
        let (x, y) = (left / PART, top / PART);
        let front = self.palette[usize::from(color)];
        let more = [2, 1, 0].map(|c| (i32::from(front[c]) - i32::from(self.palette[0][c])) * sign);
        // The last ones stick out of the screen.
        for (line, shares) in small
            .chunks(wide.max(1))
            .enumerate()
            .take(h.saturating_sub(y))
        {
            let start = (y + line) * w + x.min(w);
            let end = (start + wide).min((y + line + 1) * w);
            for (p, share) in self.sums[start..end].iter_mut().zip(shares) {
                (0..3).for_each(|c| p[c] += share * more[c]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (usize, usize) = (160, 90);

    /// Two characters: empty, and full.
    fn mosaic(size: (usize, usize)) -> Mosaic {
        let ink = [[0u8; 8], [255; 8]].concat().repeat(16);
        let plan = Plan {
            cell: (8, 16),
            cols: 20,
            screen: SCREEN,
            size,
        };
        Mosaic::new(plan, ink, 2)
    }

    #[test]
    fn full_characters_leave_no_seams_and_changes_leave_no_traces() {
        let mut palette = [[0; 4]; 256];
        (palette[0], palette[1]) = ([10, 20, 30, 0], [200, 150, 100, 0]);
        for size in [(160, 90), (93, 52), (41, 23), (7, 3)] {
            let mut m = mosaic(size);
            let empty = m.draw(&[[0, 1]; 120], &palette);
            assert!(empty.chunks(3).all(|p| p == [30, 20, 10]), "{size:?}");
            let full = m.draw(&[[1, 1]; 120], &palette);
            assert_eq!(full.len(), size.0 * size.1 * 3);
            for p in full.chunks(3) {
                assert!((98..=101).contains(&p[0]) && p[2] >= 197, "{size:?} {p:?}");
            }
            assert_eq!(m.draw(&[[0, 1]; 120], &palette), empty);
        }
    }

    #[test]
    fn characters_are_where_they_belong() {
        let mut palette = [[0; 4]; 256];
        palette[1] = [255; 4];
        let mut cells = [[0, 1]; 120];
        cells[20 + 10] = [1, 1];
        // Half as large: the cell from 80, 16 to 88, 32 is now 40, 8 to 44, 16.
        let out = mosaic((80, 45)).draw(&cells, &palette);
        for (i, p) in out.chunks(3).enumerate() {
            let inside = (40..44).contains(&(i % 80)) && (8..16).contains(&(i / 80));
            assert_eq!(p[0] > 250, inside, "{i}");
            assert_eq!(p[0] < 5, !inside, "{i}");
        }
    }
}
