//! The colors of the window: a dark and a light set, both slightly tinted by the
//! chosen preset, and one ink.

use crate::letters::Rgb;
use crate::settings::{BACKGROUND, RED, TEXT};

/// Name, ink and tint. All but Red and White are pairs from Sanzo Wada's "A
/// Dictionary of Color Combinations", 1933; the number says which.
pub const PRESETS: [(&str, Rgb, Option<Rgb>); 8] = [
    ("Red", RED, None),
    // 2-34: Night Green, Vandyke Brown.
    ("Green", [0x87, 0xC5, 0x40], Some([0x4B, 0x33, 0x17])),
    // 2-36: Calamine Blue, Deep Slate Green.
    ("Blue", [0x78, 0xCD, 0xD0], Some([0x11, 0x2F, 0x2C])),
    // 43: Aconite Violet, Corinthian Pink.
    ("Violet", [0xA3, 0x6A, 0xA5], Some([0xF8, 0xB6, 0xBA])),
    ("White", TEXT, None),
    // 288: Yellow Orange, Sepia.
    ("Orange", [0xF9, 0x9D, 0x1B], Some([0x64, 0x4B, 0x1E])),
    // 323: Citron Yellow, Madder Brown.
    ("Yellow", [0xB2, 0xB7, 0x3E], Some([0x76, 0x2C, 0x19])),
    // 204: Rosolane Purple, Light Glaucous Blue.
    ("Pink", [0xB7, 0x3F, 0x74], Some([0xA5, 0xC8, 0xD1])),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    pub back: Rgb,
    pub surface: Rgb,
    pub hover: Rgb,
    pub divider: Rgb,
    /// From the text to the edge of a control.
    pub tones: [Rgb; 6],
    /// Characters that hardly show.
    pub dark: Rgb,
    pub muted: Rgb,
    pub danger: Rgb,
    pub ink: Rgb,
}

const DARK: Paper = Paper {
    back: BACKGROUND,
    surface: [0x16, 0x15, 0x13],
    hover: [0x1E, 0x1C, 0x1A],
    divider: [0x34, 0x31, 0x2D],
    tones: [
        TEXT,
        [0xD8, 0xD4, 0xCD],
        [0xC0, 0xBB, 0xB3],
        [0xA8, 0xA3, 0x9A],
        [0x91, 0x8C, 0x83],
        [0x7A, 0x75, 0x6D],
    ],
    dark: [0x5F, 0x5B, 0x54],
    muted: [0xA3, 0x9E, 0x96],
    danger: [0xFF, 0xB4, 0x54],
    ink: RED,
};

const LIGHT: Paper = Paper {
    back: [0xF3, 0xF0, 0xE8],
    surface: [0xE8, 0xE4, 0xD9],
    hover: [0xDD, 0xD8, 0xCB],
    divider: [0xCF, 0xC9, 0xBB],
    tones: [
        [0x16, 0x15, 0x13],
        [0x2F, 0x2C, 0x28],
        [0x45, 0x41, 0x3B],
        [0x5B, 0x56, 0x4E],
        [0x6B, 0x66, 0x5D],
        [0x7A, 0x75, 0x6D],
    ],
    dark: [0x98, 0x93, 0x8A],
    muted: [0x5B, 0x56, 0x4E],
    danger: [0x8A, 0x4B, 0x00],
    ink: [0xC2, 0x18, 0x34],
};

fn mix(a: Rgb, b: Rgb, share: f32) -> Rgb {
    [0, 1, 2].map(|i| (f32::from(a[i]) * (1.0 - share) + f32::from(b[i]) * share).round() as u8)
}

/// How well one color reads on the other, 1 to 21.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let light = |c: Rgb| {
        let [r, g, b] = c.map(|v| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    };
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

/// The colors of a preset. Its ink moves towards the text until it can be read, on
/// paper first with less gray in it, or it would look dull.
pub fn paper(preset: usize, light: bool) -> Paper {
    let base = if light { LIGHT } else { DARK };
    let (name, ink, tint) = PRESETS[preset.min(PRESETS.len() - 1)];
    let own = |c| tint.map_or(c, |t| mix(c, t, 0.06));
    let mut p = Paper {
        back: own(base.back),
        surface: own(base.surface),
        hover: own(base.hover),
        divider: own(base.divider),
        ..base
    };
    let gray = ink.iter().min().map_or(0, |v| v / 5 * 3);
    let ink = if light { ink.map(|v| v - gray) } else { ink };
    p.ink = match name {
        "Red" => base.ink,
        "White" => p.tones[0],
        _ => (0..=20)
            .map(|i| mix(ink, p.tones[0], i as f32 / 20.0))
            .find(|c| contrast(*c, p.back) >= 4.5 && contrast(*c, p.surface) >= 4.5)
            .unwrap_or(p.tones[0]),
    };
    if matches!(name, "Orange" | "Yellow") {
        // Amber would look like the ink.
        p.danger = if light {
            [0xB3, 0x26, 0x1E]
        } else {
            [0xFF, 0x9A, 0x90]
        };
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_can_be_read() {
        for (i, light) in (0..PRESETS.len()).flat_map(|i| [(i, false), (i, true)]) {
            let p = paper(i, light);
            for (what, c) in [
                ("text", p.tones[0]),
                ("muted", p.muted),
                ("ink", p.ink),
                ("danger", p.danger),
            ] {
                let least = contrast(c, p.back).min(contrast(c, p.surface));
                assert!(least >= 4.5, "{} {light} {what}: {least}", PRESETS[i].0);
            }
            assert!(contrast(p.tones[5], p.surface) >= 3.0, "{i} {light}");
        }
        assert_eq!(paper(0, false), DARK);
    }
}
