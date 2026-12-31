//! Turns shrunken pictures into characters and color numbers.

use crate::glyphs::Set;
use crate::media::Samples;
use crate::pack::{Cell, Palette};

pub type Rgb = [u8; 3];

/// Color number of plain text; 0 is the background.
const TEXT: u8 = 1;
const BAYER: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];

/// A part of the wallpaper in which one color is replaced by another.
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub pick: Rgb,
    /// 0 only the same color, 1 every color.
    pub tolerance: f32,
    pub accent: Rgb,
    /// Left, top, width, height as shares of the wallpaper.
    pub area: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Colors {
    Mono,
    Original,
    /// The first zone that contains a cell decides.
    Selective(Vec<Zone>),
}

#[derive(Clone)]
pub struct Look {
    pub set: Set,
    pub colors: Colors,
    /// 1 leaves the picture as it is.
    pub contrast: f32,
    pub text: Rgb,
    pub background: Rgb,
}

/// Lightness and two color directions, made so that distances match the eye
/// (Oklab by Björn Ottosson).
fn oklab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|v| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// Distance that hardly counts light and shadow: a red coat stays red in the
/// shade. Divided by lightness, a shaded color keeps its place.
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let flat = |c: [f32; 3]| [c[1] / c[0].max(0.2), c[2] / c[0].max(0.2)];
    let (p, q) = (flat(a), flat(b));
    (p[0] - q[0]).hypot(p[1] - q[1]) + 0.2 * (a[0] - b[0]).abs()
}

fn unit(rgb: Rgb) -> [f32; 3] {
    rgb.map(|v| f32::from(v) / 255.0)
}

fn entry([r, g, b]: Rgb) -> [u8; 4] {
    [b, g, r, 255]
}

/// The characters themselves already are light and dark. A color as dark as in
/// the picture on top of that would nearly vanish, so it is lifted.
fn lifted(rgb: [f32; 3]) -> Rgb {
    let top = rgb.iter().copied().fold(0.02, f32::max);
    rgb.map(|v| (v * top.powf(-0.65) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// Splits all colors into up to `count` groups of similar ones (median cut)
/// and returns their averages.
fn choose_colors(mut colors: Vec<Rgb>, count: usize) -> Vec<Rgb> {
    let spread = |c: &[Rgb]| {
        let range = |i: usize| {
            let (low, high) = c
                .iter()
                .fold((255, 0), |(l, h), p| (p[i].min(l), p[i].max(h)));
            u32::from(high.max(low) - low)
        };
        (0..3).map(|i| (range(i), i)).max().unwrap_or_default()
    };
    colors.sort_unstable();
    let mut groups = vec![colors];
    while groups.len() < count {
        // Wide groups first; the size counts less, or small bright spots lose
        // their color to large dull areas.
        let rate = |g: &Vec<Rgb>| f64::from(spread(g).0) * (g.len() as f64).powf(0.3);
        let Some(widest) =
            (0..groups.len()).max_by(|a, b| rate(&groups[*a]).total_cmp(&rate(&groups[*b])))
        else {
            break;
        };
        let mut group = groups.swap_remove(widest);
        let (range, axis) = spread(&group);
        if range == 0 {
            groups.push(group);
            break;
        }
        group.sort_unstable_by_key(|c| c[axis]);
        // Never between two equal values, so both halves get smaller.
        let middle = group[group.len() / 2][axis];
        let mut cut = group.partition_point(|c| c[axis] < middle);
        if cut == 0 {
            cut = group.partition_point(|c| c[axis] <= middle);
        }
        groups.push(group.split_off(cut));
        groups.push(group);
    }
    let average = |g: &Vec<Rgb>| {
        let sum = g
            .iter()
            .fold([0u64; 3], |s, c| [0, 1, 2].map(|i| s[i] + u64::from(c[i])));
        sum.map(|s| (s / g.len() as u64) as u8)
    };
    groups
        .iter()
        .filter(|g| !g.is_empty())
        .map(average)
        .collect()
}

fn gap(a: Rgb, b: Rgb) -> i32 {
    let d = [0, 1, 2].map(|i| i32::from(a[i]) - i32::from(b[i]));
    2 * d[0] * d[0] + 4 * d[1] * d[1] + 3 * d[2] * d[2]
}

pub struct Painter {
    look: Look,
    cols: usize,
    /// Ink of each character in the 8 parts of its cell, 0 to 1.
    ink: Vec<[f32; 8]>,
    low: f32,
    gain: f32,
    picks: Vec<[f32; 3]>,
    /// For each cell the zone that decides, 255 for none.
    zone: Vec<u8>,
    colors: Vec<Rgb>,
    /// Nearest entry of `colors` for each color with 5 bits per part.
    nearest: Vec<u8>,
    seen: Vec<[u8; 8]>,
    last: Vec<Cell>,
}

impl Painter {
    /// `survey` is a selection of pictures of the whole video: brightness and
    /// colors are chosen once, so nothing pumps while it plays.
    pub fn new(
        look: Look,
        (cols, rows): (usize, usize),
        cell: (usize, usize),
        survey: &[Samples],
    ) -> windows::core::Result<Self> {
        let ink = if look.set == Set::Ascii {
            measure(&look.set.ink(cell)?, cell)
        } else {
            vec![]
        };
        let mut light: Vec<f32> = survey.iter().flat_map(|s| &s.light).copied().collect();
        // The value a sorted list would hold there, without sorting it.
        let mut at = |share: f32| {
            let i = (light.len() as f32 * share) as usize;
            (i < light.len()).then(|| *light.select_nth_unstable_by(i, f32::total_cmp).1)
        };
        let (low, high) = (at(0.02).unwrap_or(0.0), at(0.98).unwrap_or(1.0));
        // A nearly even picture would only show its noise.
        let (low, high) = if high - low > 0.05 {
            (low, high)
        } else {
            (0.0, 1.0)
        };

        let mut colors = Vec::new();
        let mut nearest = Vec::new();
        if look.colors == Colors::Original {
            // Every so many are enough and keep the choice quick.
            let every = (survey.len() * cols * rows / 60_000).max(1);
            let all = survey
                .iter()
                .flat_map(|s| &s.color)
                .step_by(every)
                .map(|c| lifted(*c));
            let all = all.collect();
            colors = choose_colors(all, 254);
            nearest = (0..1 << 15)
                .map(|i| {
                    let c = [i >> 10, i >> 5 & 31, i & 31].map(|v| (v * 255 / 31) as u8);
                    (0..colors.len())
                        .min_by_key(|k| gap(colors[*k], c))
                        .unwrap_or(0) as u8
                })
                .collect();
        }
        let (mut picks, mut zone) = (Vec::new(), vec![255; cols * rows]);
        if let Colors::Selective(zones) = &look.colors {
            picks = zones.iter().map(|z| oklab(unit(z.pick))).collect();
            for (i, to) in zone.iter_mut().enumerate() {
                let x = ((i % cols) as f32 + 0.5) / cols as f32;
                let y = ((i / cols) as f32 + 0.5) / rows as f32;
                let inside = |z: &Zone| {
                    let [left, top, w, h] = z.area;
                    (left..left + w).contains(&x) && (top..top + h).contains(&y)
                };
                *to = zones.iter().position(inside).map_or(255, |z| z as u8);
            }
        }
        Ok(Self {
            gain: 1.0 / (high - low),
            low,
            look,
            cols,
            ink,
            picks,
            zone,
            colors,
            nearest,
            seen: vec![[0; 8]; cols * rows],
            last: vec![[0, TEXT]; cols * rows],
        })
    }

    pub fn palette(&self) -> Palette {
        let mut palette = [entry(self.look.text); 256];
        palette[0] = entry(self.look.background);
        let more = match &self.look.colors {
            Colors::Selective(zones) => zones.iter().map(|z| z.accent).collect(),
            _ => self.colors.clone(),
        };
        for (to, color) in palette[2..].iter_mut().zip(more) {
            *to = entry(color);
        }
        palette
    }

    /// Characters for one picture. Keeps what it chose for the last one unless
    /// something else is clearly better, so that still things stay still.
    pub fn paint(&mut self, samples: &Samples) -> &[Cell] {
        let ascii = self.look.set == Set::Ascii;
        let light: Vec<f32> = samples
            .light
            .iter()
            .map(|v| {
                let v = (v - self.low) * self.gain;
                ((v - 0.5) * self.look.contrast + 0.5).clamp(0.0, 1.0)
            })
            .collect();
        for i in 0..self.last.len() {
            let [letter, color] = self.last[i];
            let letter = if ascii {
                let zones = blend(crisp(&light, self.cols, i), i % self.cols, i / self.cols);
                let key = zones.map(|v| (v * 31.0).round() as u8);
                if key == self.seen[i] {
                    letter
                } else {
                    self.seen[i] = key;
                    self.letter(&zones, letter)
                }
            } else {
                pattern(&light, self.cols, i, letter)
            };
            // Without ink the color is invisible; always the same packs better.
            let color = if letter == 0 {
                TEXT
            } else {
                self.color(samples.color[i], i, color)
            };
            self.last[i] = [letter, color];
        }
        &self.last
    }

    fn letter(&self, zones: &[f32; 8], old: u8) -> u8 {
        let miss = |ink: &[f32; 8]| {
            ink.iter()
                .zip(zones)
                .map(|(a, b)| (a - b) * (a - b))
                .sum::<f32>()
        };
        let (mut best, mut least) = (0, f32::MAX);
        for (i, ink) in self.ink.iter().enumerate() {
            let m = miss(ink);
            if m < least {
                (best, least) = (i as u8, m);
            }
        }
        if miss(&self.ink[usize::from(old)]) < least * 1.25 + 0.01 {
            old
        } else {
            best
        }
    }

    fn color(&self, rgb: [f32; 3], i: usize, old: u8) -> u8 {
        match &self.look.colors {
            Colors::Mono => TEXT,
            Colors::Original => {
                let c = lifted(rgb);
                let far = |k: u8| gap(self.colors[usize::from(k)], c);
                let [r, g, b] = c.map(|v| usize::from(v >> 3));
                let new = self.nearest[r << 10 | g << 5 | b];
                if old > TEXT && far(old - 2) <= far(new) + 150 {
                    old
                } else {
                    new + 2
                }
            }
            Colors::Selective(zones) => {
                let z = self.zone[i];
                let Some(zone) = zones.get(usize::from(z)) else {
                    return TEXT;
                };
                let limit = if old == z + 2 {
                    zone.tolerance * 1.1
                } else {
                    zone.tolerance
                };
                let hit = zone.tolerance >= 1.0
                    || distance(oklab(rgb), self.picks[usize::from(z)]) <= limit;
                if hit { z + 2 } else { TEXT }
            }
        }
    }
}

/// The 8 values of a cell, each pushed down when a neighbor is brighter, also
/// across the border of the cell. That makes outlines crisp.
fn crisp(light: &[f32], cols: usize, i: usize) -> [f32; 8] {
    let (w, h) = (cols * 2, light.len() / (cols * 2));
    let (left, top) = (i % cols * 2, i / cols * 4);
    std::array::from_fn(|k| {
        let (x, y) = (left + k % 2, top + k / 2);
        let v = light[y * w + x];
        let mut most = v;
        for line in y.saturating_sub(1)..(y + 2).min(h) {
            for v in &light[line * w + x.saturating_sub(1)..line * w + (x + 2).min(w)] {
                most = most.max(*v);
            }
        }
        if most > 0.0 { v * v / most } else { 0.0 }
    })
}

/// Shifts each cell a little by a fixed pattern. Between two letters that are
/// alike in brightness, soft areas then mix them instead of forming bands.
fn blend(zones: [f32; 8], col: usize, row: usize) -> [f32; 8] {
    let shift = (f32::from(BAYER[row % 4 * 4 + col % 4]) + 0.5) / 16.0 - 0.5;
    zones.map(|v| (v * (1.0 + 0.5 * shift)).min(1.0))
}

/// Which of the 2 x 4 dots are lit, with a fixed threshold pattern.
fn pattern(light: &[f32], cols: usize, i: usize, old: u8) -> u8 {
    let (left, top) = (i % cols * 2, i / cols * 4);
    (0..8).fold(0, |bits, k| {
        let (x, y) = (left + k % 2, top + k / 2);
        // Half of the dots lit looks lighter than middle gray, so fewer are.
        let v = light[y * cols * 2 + x].powf(1.6);
        let threshold = (f32::from(BAYER[y % 4 * 4 + x % 4]) + 0.5) / 16.0;
        let margin = if old >> k & 1 == 1 { -0.015 } else { 0.015 };
        bits | u8::from(v > threshold + margin) << k
    })
}

fn measure(ink: &[u8], (cw, ch): (usize, usize)) -> Vec<[f32; 8]> {
    let count = ink.len() / (cw * ch);
    let mut all = vec![[0.0f32; 8]; count];
    for (i, v) in ink.iter().enumerate() {
        let (x, y) = (i % (cw * count), i / (cw * count));
        all[x / cw][y * 4 / ch * 2 + x % cw * 2 / cw] += f32::from(*v);
    }
    let most: [f32; 8] = std::array::from_fn(|k| all.iter().map(|z| z[k]).fold(1.0, f32::max));
    all.iter_mut()
        .for_each(|z| (0..8).for_each(|k| z[k] /= most[k]));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERYWHERE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

    fn look(set: Set, colors: Colors) -> Look {
        Look {
            set,
            colors,
            contrast: 1.0,
            text: [255; 3],
            background: [0; 3],
        }
    }

    fn even(cells: usize, light: f32, rgb: Rgb) -> Samples {
        Samples {
            light: vec![light; cells * 8],
            color: vec![unit(rgb); cells],
        }
    }

    fn painter(look: Look, survey: &[Samples]) -> Painter {
        Painter::new(look, (4, 2), (8, 16), survey).unwrap()
    }

    #[test]
    fn letters_follow_the_shape() {
        let mut p = painter(look(Set::Ascii, Colors::Mono), &[]);
        let mut s = even(8, 0.0, [0; 3]);
        // First cell: only the right half lit. Second: only the lowest quarter.
        for y in 0..4 {
            s.light[y * 8 + 1] = 1.0;
        }
        (s.light[3 * 8 + 2], s.light[3 * 8 + 3]) = (0.6, 0.6);
        let cells = p.paint(&s).to_vec();
        let ink = p.ink[usize::from(cells[0][0])];
        assert!(
            ink[1] + ink[3] + ink[5] > 1.5 * (ink[0] + ink[2] + ink[4]),
            "{}",
            cells[0][0]
        );
        assert!(
            b"_.,".contains(&(cells[1][0] + 32)),
            "{}",
            (cells[1][0] + 32) as char
        );
        assert_eq!(cells[7], [0, TEXT]);
    }

    #[test]
    fn dots_light_up_step_by_step_and_do_not_swarm() {
        for set in [Set::Blocks, Set::Dots] {
            let mut p = painter(look(set, Colors::Mono), &[]);
            let mut lit = |v| {
                p.paint(&even(8, v, [0; 3]))
                    .iter()
                    .map(|c| c[0].count_ones())
                    .sum::<u32>()
            };
            assert_eq!((lit(0.0), lit(1.0)), (0, 64));
            let steps: Vec<u32> = (0..=20).map(|i| lit(i as f32 / 20.0)).collect();
            assert!(
                steps.is_sorted() && steps[10] > 10 && steps[10] < 40,
                "{steps:?}"
            );
            let still = lit(0.5);
            assert!((0..20).all(|i| lit(0.5 + 0.003 * (i % 3) as f32) == still));
        }
    }

    #[test]
    fn selective_color_takes_shades_but_not_other_colors() {
        let zone = |pick, accent, area| Zone {
            pick,
            tolerance: 0.25,
            accent,
            area,
        };
        let red = [200, 30, 30];
        let colors = Colors::Selective(vec![zone(red, [0, 0, 255], EVERYWHERE)]);
        let mut p = painter(look(Set::Blocks, colors), &[]);
        let mut hit = |rgb| p.paint(&even(8, 1.0, rgb))[0][1] == 2;
        assert!(hit(red) && hit([110, 14, 14]) && hit([235, 60, 55]));
        for other in [
            [30, 200, 30],
            [30, 30, 200],
            [200, 200, 200],
            [90, 90, 90],
            [220, 200, 40],
        ] {
            assert!(!hit(other), "{other:?}");
        }
        assert_eq!(p.palette()[2], [255, 0, 0, 255]);

        // Zones: the first one wins, outside stays plain, 1 takes every color.
        let mut all = zone([0, 255, 0], [9, 9, 9], [0.0, 0.0, 0.75, 1.0]);
        all.tolerance = 1.0;
        let zones = vec![zone(red, [1, 1, 1], [0.0, 0.0, 0.25, 1.0]), all];
        let mut p = painter(look(Set::Blocks, Colors::Selective(zones)), &[]);
        let colors: Vec<u8> = p.paint(&even(8, 1.0, red))[..4]
            .iter()
            .map(|c| c[1])
            .collect();
        assert_eq!(colors, [2, 3, 3, 1]);
    }

    #[test]
    fn original_colors_stay_close() {
        let colors: Vec<[f32; 3]> = (0..4096)
            .map(|i| [i >> 8, i >> 4 & 15, i & 15].map(|v| v as f32 / 15.0))
            .collect();
        let survey = Samples {
            light: vec![1.0; 4096 * 8],
            color: colors.clone(),
        };
        let mut p = Painter::new(
            look(Set::Blocks, Colors::Original),
            (64, 64),
            (8, 16),
            &[survey],
        )
        .unwrap();
        let cells = p
            .paint(&Samples {
                light: vec![1.0; 4096 * 8],
                color: colors.clone(),
            })
            .to_vec();
        let palette = p.palette();
        let off = |i: usize| {
            let [b, g, r, _] = palette[usize::from(cells[i][1])];
            let c = lifted(colors[i]);
            (0..3).map(|k| c[k].abs_diff([r, g, b][k])).max().unwrap()
        };
        let mean = (0..4096).map(|i| f32::from(off(i))).sum::<f32>() / 4096.0;
        assert!(mean < 25.0, "{mean}");
    }

    #[test]
    fn few_colors_are_kept_exactly() {
        let mut got = choose_colors(
            [vec![[10, 20, 30]; 900], vec![[200, 0, 0]; 3]].concat(),
            254,
        );
        got.sort_unstable();
        assert_eq!(got, [[10, 20, 30], [200, 0, 0]]);
        assert!(choose_colors(vec![], 254).is_empty());
    }
}
