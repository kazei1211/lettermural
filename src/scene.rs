//! `lettermural sample`: made-up moving pictures as wallpaper files, to measure
//! what playing costs.

use crate::glyphs::Set;
use crate::pack::{Cell, Info, Writer};
use std::path::Path;

const RAMP: &[u8] = b" .:-=+*#%@";
const WHITE: u8 = 1;
const ACCENT: u8 = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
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
fn frame(kind: Kind, cols: usize, rows: usize, t: f32) -> Vec<Cell> {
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

pub const USAGE: &str = "lettermural sample TO.lpw all|part|still WIDTH HEIGHT [FPS]";

pub fn run(
    args: impl Iterator<Item = String>,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = args.collect();
    let (to, kind, screen) = match args.as_slice() {
        [to, kind, screen @ ..] if (2..=3).contains(&screen.len()) => (to, kind, screen),
        _ => return Err(USAGE.into()),
    };
    let kind = match kind.as_str() {
        "all" => Kind::All,
        "part" => Kind::Part,
        "still" => Kind::Still,
        _ => return Err(USAGE.into()),
    };
    let size = |text: &str| {
        text.parse::<usize>()
            .ok()
            .filter(|v| (64..=16384).contains(v))
            .ok_or(USAGE)
    };
    let (cols, rows) = (
        size(&screen[0])?.div_ceil(8),
        size(&screen[1])?.div_ceil(16),
    );
    let fps = screen.get(2).map_or(Some(15), |t| {
        t.parse().ok().filter(|f| (1..=60).contains(f))
    });
    let fps = fps.ok_or(USAGE)?;
    let info = Info {
        cell: (8, 16),
        cols,
        rows,
        set: Set::Ascii,
        fps,
        frames: 0,
    };
    let mut palette = [[0xEA, 0xEE, 0xF0, 0xFF]; 256];
    palette[0] = [0x0B, 0x0B, 0x0B, 0xFF];
    palette[usize::from(ACCENT)] = [0x4F, 0x38, 0xF0, 0xFF];
    let mut writer = Writer::new(Path::new(to), info, palette)?;
    let count = if kind == Kind::Still { 1 } else { 60 };
    for i in 0..count {
        writer.add(&frame(kind, cols, rows, i as f32 / count as f32))?;
    }
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_fit_the_atlas_and_loop() {
        for kind in [Kind::All, Kind::Part, Kind::Still] {
            let f = frame(kind, 135, 160, 0.3);
            assert_eq!(f.len(), 135 * 160);
            assert!(f.iter().all(|c| c[0] < 95 && (1..=2).contains(&c[1])));
        }
        let at = |kind, t| frame(kind, 80, 24, t);
        assert!(at(Kind::Still, 0.1) == at(Kind::Still, 0.6));
        assert!(at(Kind::Part, 0.1) != at(Kind::Part, 0.6));
    }
}
