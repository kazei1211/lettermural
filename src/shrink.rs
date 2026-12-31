//! Shrinks pictures by exact averaging, so every graphics card gives the same
//! result, and brings turned or mirrored ones upright.

/// Part of a picture, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// How the stored picture has to be turned to be upright.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turn {
    swap: bool,
    flip_x: bool,
    flip_y: bool,
}

impl Turn {
    /// Numbers 1 to 8 as cameras write them; anything else counts as upright.
    pub fn from_exif(number: u16) -> Self {
        let (swap, flip_x, flip_y) = match number {
            2 => (false, true, false),
            3 => (false, true, true),
            4 => (false, false, true),
            5 => (true, false, false),
            6 => (true, false, true),
            7 => (true, true, true),
            8 => (true, true, false),
            _ => (false, false, false),
        };
        Self {
            swap,
            flip_x,
            flip_y,
        }
    }

    /// Size of the stored picture for an upright one, or the other way round.
    pub fn size<T>(self, (w, h): (T, T)) -> (T, T) {
        if self.swap { (h, w) } else { (w, h) }
    }

    pub fn upright<T: Copy>(self, stored: &[T], (w, h): (usize, usize)) -> Vec<T> {
        let (sw, sh) = self.size((w, h));
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (mut u, mut v) = if self.swap { (y, x) } else { (x, y) };
                if self.flip_x {
                    u = sw - 1 - u;
                }
                if self.flip_y {
                    v = sh - 1 - v;
                }
                out.push(stored[v * sw + u]);
            }
        }
        out
    }
}

/// The part of a stored picture that fills an area of shape `width / height`.
/// `focus` (0 to 1 each way) says which part stays visible, `pixel` is the
/// width of a stored pixel relative to its height, `zoom` (1 or more) takes a part
/// that much smaller.
pub fn fill(
    stored: (f64, f64),
    pixel: f64,
    turn: Turn,
    shape: f64,
    focus: (f64, f64),
    zoom: f64,
) -> Crop {
    let real = (stored.0 * pixel, stored.1);
    let (w, h) = turn.size(real);
    let (cw, ch) = if w / h > shape {
        (h * shape, h)
    } else {
        (w, w / shape)
    };
    let (cw, ch) = (cw / zoom, ch / zoom);
    let (x, y) = turn.size(((w - cw) * focus.0, (h - ch) * focus.1));
    let (cw, ch) = turn.size((cw, ch));
    let x = if turn.flip_x { real.0 - x - cw } else { x };
    let y = if turn.flip_y { real.1 - y - ch } else { y };
    Crop {
        x: x / pixel,
        y,
        w: cw / pixel,
        h: ch,
    }
}

/// Takes the rows of a picture one by one, `C` values per pixel.
pub struct Shrink<const C: usize> {
    crop: Crop,
    size: (usize, usize),
    /// For each result column: first and last pixel and the share of both.
    spans: Vec<(usize, usize, f32, f32)>,
    line: Vec<[f32; C]>,
    out: Vec<[f32; C]>,
}

impl<const C: usize> Shrink<C> {
    pub fn new(crop: Crop, width: usize, size: (usize, usize)) -> Self {
        let step = crop.w / size.0 as f64;
        let spans = (0..size.0).map(|i| {
            let (from, to) = (crop.x + i as f64 * step, crop.x + (i + 1) as f64 * step);
            let first = (from.max(0.0) as usize).min(width - 1);
            let last = (to.ceil() as usize).clamp(first + 1, width) - 1;
            let share = |p: usize| (to.min(p as f64 + 1.0) - from.max(p as f64)).max(0.0) as f32;
            (
                first,
                last,
                share(first),
                if last > first { share(last) } else { 0.0 },
            )
        });
        Self {
            crop,
            size,
            spans: spans.collect(),
            line: vec![[0.0; C]; size.0],
            out: vec![[0.0; C]; size.0 * size.1],
        }
    }

    pub fn row(&mut self, y: usize, row: &[u8]) {
        let step = self.crop.h / self.size.1 as f64;
        let (top, bottom) = (y as f64 - self.crop.y, y as f64 + 1.0 - self.crop.y);
        if bottom <= 0.0 || top >= self.crop.h {
            return;
        }
        let row = row.as_chunks::<C>().0;
        for (to, &(first, last, a, b)) in self.line.iter_mut().zip(&self.spans) {
            let mut inner = [0u32; C];
            for pixel in row.get(first + 1..last).unwrap_or_default() {
                for c in 0..C {
                    inner[c] += u32::from(pixel[c]);
                }
            }
            for c in 0..C {
                to[c] =
                    inner[c] as f32 + f32::from(row[first][c]) * a + f32::from(row[last][c]) * b;
            }
        }
        let from = (top / step).max(0.0) as usize;
        for i in from..self.size.1 {
            let share = bottom.min((i + 1) as f64 * step) - top.max(i as f64 * step);
            if share <= 0.0 {
                if i > from {
                    break;
                }
                continue;
            }
            for (out, line) in self.out[i * self.size.0..].iter_mut().zip(&self.line) {
                for c in 0..C {
                    out[c] += line[c] * share as f32;
                }
            }
        }
    }

    pub fn finish(mut self) -> Vec<[f32; C]> {
        let all = self.size.0 as f64 * self.size.1 as f64 / (self.crop.w * self.crop.h);
        self.out.iter_mut().flatten().for_each(|v| *v *= all as f32);
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shrink(picture: &[u8], w: usize, crop: Crop, size: (usize, usize)) -> Vec<f32> {
        let mut s = Shrink::<1>::new(crop, w, size);
        picture
            .chunks(w)
            .enumerate()
            .for_each(|(y, row)| s.row(y, row));
        s.finish().into_iter().flatten().collect()
    }

    #[test]
    fn averages_exactly() {
        let all = |w, h| Crop {
            x: 0.0,
            y: 0.0,
            w,
            h,
        };
        assert_eq!(
            shrink(&[0, 100, 200, 100], 2, all(2.0, 2.0), (1, 1)),
            [100.0]
        );
        // 3 pixels to 2: the middle one counts half for each side.
        let got = shrink(&[30, 60, 90], 3, all(3.0, 1.0), (2, 1));
        assert!(
            (got[0] - 40.0).abs() < 0.01 && (got[1] - 80.0).abs() < 0.01,
            "{got:?}"
        );
        // Enlarging repeats pixels.
        assert_eq!(
            shrink(&[10, 20], 2, all(2.0, 1.0), (4, 2)),
            [10., 10., 20., 20., 10., 10., 20., 20.]
        );
        // An even picture stays even at every odd size and part.
        let even = vec![77u8; 101 * 67];
        for size in [(7, 5), (100, 66), (33, 67), (160, 90)] {
            let crop = Crop {
                x: 3.3,
                y: 1.7,
                w: 90.1,
                h: 60.9,
            };
            assert!(
                shrink(&even, 101, crop, size)
                    .iter()
                    .all(|v| (v - 77.0).abs() < 0.05)
            );
        }
    }

    #[test]
    fn turns_all_eight_ways() {
        // Upright picture: 1 2 3 / 4 5 6. Stored as cameras do for each number.
        let stored: [&[u8]; 8] = [
            &[1, 2, 3, 4, 5, 6],
            &[3, 2, 1, 6, 5, 4],
            &[6, 5, 4, 3, 2, 1],
            &[4, 5, 6, 1, 2, 3],
            &[1, 4, 2, 5, 3, 6],
            &[3, 6, 2, 5, 1, 4],
            &[6, 3, 5, 2, 4, 1],
            &[4, 1, 5, 2, 6, 3],
        ];
        for (i, stored) in stored.iter().enumerate() {
            let turn = Turn::from_exif(i as u16 + 1);
            assert_eq!(
                turn.upright(stored, (3, 2)),
                [1, 2, 3, 4, 5, 6],
                "number {}",
                i + 1
            );
            // The left column of the upright picture, cut out before turning.
            let (sw, sh) = turn.size((3.0, 2.0));
            let crop = fill((sw, sh), 1.0, turn, 0.5, (0.0, 0.0), 1.0);
            let small = shrink(stored, sw as usize, crop, turn.size((1, 2)));
            assert_eq!(
                turn.upright(&small, (1, 2)),
                [1.0, 4.0],
                "part, number {}",
                i + 1
            );
        }
    }

    #[test]
    fn fills_and_keeps_the_chosen_part() {
        let up = Turn::default();
        let crop = |focus| fill((1920.0, 1080.0), 1.0, up, 1.0, focus, 1.0);
        assert_eq!(
            crop((0.5, 0.5)),
            Crop {
                x: 420.0,
                y: 0.0,
                w: 1080.0,
                h: 1080.0
            }
        );
        assert_eq!(crop((1.0, 0.0)).x, 840.0);
        // Pixels twice as wide as high: 960 stored are 1920 shown.
        assert_eq!(
            fill((960.0, 1080.0), 2.0, up, 1920.0 / 1080.0, (0.5, 0.5), 1.0).w,
            960.0
        );
    }
}
