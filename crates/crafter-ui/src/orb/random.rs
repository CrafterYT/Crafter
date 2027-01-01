//! Repeatable random numbers, the same as the reference's.

use std::f32::consts::TAU;

pub struct Mulberry(u32);

impl Mulberry {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    /// From 0 up to 1.
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        (f64::from(t ^ (t >> 14)) / 4_294_967_296.0) as f32
    }

    /// Normally distributed around 0.
    pub fn gauss(&mut self) -> f32 {
        let size = (-2.0 * self.next().max(1e-9).ln()).sqrt();
        size * (TAU * self.next()).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPECTED: [f32; 3] = [0.011_704_753, 0.061_958_26, 0.976_907_6];

    #[test]
    fn numbers_match_the_reference() {
        // `mulberry32(7)` of the reference, first three numbers.
        let mut random = Mulberry::new(7);
        for expected in EXPECTED {
            assert!((random.next() - expected).abs() < 1e-6);
        }
    }
}
