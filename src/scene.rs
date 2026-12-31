//! Made-up moving pictures for the prototype, as grids of (character, color).

pub type Cell = [u8; 2];

const RAMP: &[u8] = b" .:-=+*#%@";
pub const WHITE: u8 = 1;
pub const ACCENT: u8 = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// Every cell can change in every frame: the worst case.
    All,
    /// A ball crosses a still background: the usual case.
    Part,
    Still,
}

fn cell(light: f32, color: u8) -> Cell {
    let step = (light.clamp(0.0, 1.0) * (RAMP.len() - 1) as f32).round() as usize;
    [RAMP[step] - 32, color]
}

/// One frame of a loop, `t` from 0 to 1. The last frame leads into the first.
pub fn frame(kind: Kind, cols: usize, rows: usize, t: f32) -> Vec<Cell> {
    let turn = t * std::f32::consts::TAU;
    let wave_time = if kind == Kind::All { turn } else { 0.0 };
    let (w, h) = (cols as f32, rows as f32 * 2.0); // cells are twice as tall as wide
    let radius = w.min(h) * 0.22;
    let (bx, by) = (w * (0.5 + 0.25 * turn.sin()), h * (0.5 + 0.2 * turn.cos()));
    let mut out = Vec::with_capacity(cols * rows);
    for row in 0..rows {
        for col in 0..cols {
            let (x, y) = (col as f32, row as f32 * 2.0);
            let (dx, dy) = ((x - bx) / radius, (y - by) / radius);
            let d = dx * dx + dy * dy;
            out.push(if kind != Kind::Still && d < 1.0 {
                let z = (1.0 - d).sqrt();
                cell(
                    0.15 + 0.85 * (-0.5 * dx - 0.6 * dy + 0.62 * z).max(0.0),
                    ACCENT,
                )
            } else {
                let v = (x * 0.05 + wave_time).sin()
                    + (y * 0.07 - wave_time).sin()
                    + ((x + y) * 0.04 + wave_time * 2.0).sin();
                cell((v + 3.0) / 6.0 * 0.6, WHITE)
            });
        }
    }
    out
}

/// Smallest box (left, top, right, bottom, in cells) around all differences.
pub fn changed(old: &[Cell], new: &[Cell], cols: usize) -> Option<[usize; 4]> {
    let mut found: Option<[usize; 4]> = None;
    for (row, (a, b)) in old.chunks(cols).zip(new.chunks(cols)).enumerate() {
        let Some(first) = a.iter().zip(b).position(|(a, b)| a != b) else {
            continue;
        };
        let last = a.iter().zip(b).rposition(|(a, b)| a != b).unwrap_or(first);
        let r = found.get_or_insert([first, row, last + 1, row + 1]);
        *r = [r[0].min(first), r[1], r[2].max(last + 1), row + 1];
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_box_is_tight() {
        let old = vec![[0, 0]; 10 * 5];
        let mut new = old.clone();
        assert_eq!(changed(&old, &new, 10), None);
        new[2 * 10 + 7] = [1, 0];
        new[3 * 10 + 4] = [0, 1];
        assert_eq!(changed(&old, &new, 10), Some([4, 2, 8, 4]));
    }

    #[test]
    fn frames_fit_the_atlas_and_loop() {
        for kind in [Kind::All, Kind::Part, Kind::Still] {
            let f = frame(kind, 135, 160, 0.3);
            assert_eq!(f.len(), 135 * 160);
            assert!(f.iter().all(|c| c[0] < 95 && (1..=2).contains(&c[1])));
        }
        assert_eq!(
            changed(
                &frame(Kind::Still, 80, 24, 0.1),
                &frame(Kind::Still, 80, 24, 0.6),
                80
            ),
            None
        );
        assert!(
            changed(
                &frame(Kind::Part, 80, 24, 0.1),
                &frame(Kind::Part, 80, 24, 0.6),
                80
            )
            .is_some()
        );
    }
}
