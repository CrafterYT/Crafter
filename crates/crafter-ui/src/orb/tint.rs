//! The orb in the colour that the user chose. It was made in red.

use slint::Color;

const CHERRY: [f32; 3] = [227.0, 23.0, 62.0];
/// Errors are dull wine, never the red of the red zone.
const WINE: [f32; 3] = [142.0, 34.0, 64.0];
const HOT: [f32; 3] = [255.0, 188.0, 163.0];
/// Turns the reference's red into cherry (#E3173E), as cosine and sine of the angle.
const HUE: [f32; 2] = [0.987_104, 0.160_079];
/// The turned light is as bright as the colour itself, and never much darker than cherry.
const LEAST_PEAK: f32 = 190.0;
/// More makes everything white.
const MAX_GAIN: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tint {
    pub base: [f32; 3],
    pub error: [f32; 3],
    pub hot: [f32; 3],
    /// How far the graphics card turns the hue, as cosine and sine.
    pub hue: [f32; 2],
    /// How much brighter it makes the light.
    pub gain: f32,
}

impl Default for Tint {
    fn default() -> Self {
        Self {
            base: CHERRY,
            error: WINE,
            hot: HOT,
            hue: HUE,
            gain: 1.0,
        }
    }
}

/// Brightness and the two parts of the colour, as the shader has them.
fn yiq([r, g, b]: [f32; 3]) -> [f32; 3] {
    [
        0.299 * r + 0.587 * g + 0.114 * b,
        0.596 * r - 0.274 * g - 0.322 * b,
        0.211 * r - 0.523 * g + 0.312 * b,
    ]
}

/// The strongest of red, green and blue.
fn peak([y, i, q]: [f32; 3]) -> f32 {
    let all = [
        y + 0.956 * i + 0.621 * q,
        y - 0.272 * i - 0.647 * q,
        y - 1.106 * i + 1.703 * q,
    ];
    all.into_iter().fold(0.0, f32::max)
}

fn towards(from: [f32; 3], to: f32, part: f32) -> [f32; 3] {
    from.map(|light| light + (to - light) * part)
}

impl Tint {
    pub fn of(accent: Color) -> Self {
        let base = [accent.red(), accent.green(), accent.blue()].map(f32::from);
        if base == CHERRY {
            return Self::default();
        }
        let (old, new) = (yiq(CHERRY), yiq(base));
        let turn = new[2].atan2(new[1]) - old[2].atan2(old[1]);
        let (sin, cos) = turn.sin_cos();
        let turned = [
            old[0],
            old[1] * cos - old[2] * sin,
            old[1] * sin + old[2] * cos,
        ];
        Self {
            base,
            error: towards(base, 60.0, 0.55),
            hot: towards(base, 255.0, 0.65),
            hue: [HUE[0] * cos - HUE[1] * sin, HUE[0] * sin + HUE[1] * cos],
            gain: (peak(new).max(LEAST_PEAK) / peak(turned)).clamp(1.0, MAX_GAIN),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn red_stays_and_others_turn() {
        assert_eq!(Tint::of(Color::from_rgb_u8(227, 23, 62)), Tint::default());
        let blue = Tint::of(Color::from_rgb_u8(47, 111, 228));
        assert!(blue.hue[0] < 0.0);
        let [cos, sin] = blue.hue;
        assert!((cos.hypot(sin) - 1.0).abs() < 1e-3);
    }
}
