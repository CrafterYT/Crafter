// Ported from OpenUltron's `neuralOrb.ts` (Apache License 2.0). See NOTICE.

//! The web of neurons inside the orb: where they are and which are linked. The graphics
//! card moves them.

use std::f32::consts::TAU;

use super::random::Mulberry;

const NEURONS: usize = 230;
const LINKS_EACH: usize = 3;
const MAX_LENGTH: f32 = 0.45;
/// Numbers per link, in the order `web.vert` reads them.
pub const LINK_FLOATS: usize = 20;

pub struct Web {
    pub links: Vec<f32>,
    /// Every neuron, written as a link that starts there.
    pub neurons: Vec<f32>,
}

impl Web {
    pub fn new() -> Self {
        let mut random = Mulberry::new(7);
        let places: Vec<[f32; 3]> = (0..NEURONS)
            .map(|_| {
                let radius = 0.25 + 0.72 * random.next().powf(0.6);
                let tilt = (random.next() * 2.0 - 1.0).acos();
                let turn = random.next() * TAU;
                [
                    radius * tilt.sin() * turn.cos(),
                    radius * tilt.cos(),
                    radius * tilt.sin() * turn.sin(),
                ]
            })
            .collect();
        let pairs = pairs(&places);
        // The reference draws its numbers list by list, so the order matters.
        let count = pairs.len();
        let offsets: Vec<f32> = (0..count).map(|_| random.next()).collect();
        let speeds: Vec<f32> = (0..count)
            .map(|_| 1.0 + (random.next() * 3.0).floor())
            .collect();
        let ranks: Vec<f32> = (0..count).map(|_| random.next()).collect();
        let bends: Vec<f32> = (0..count).map(|_| random.gauss() * 0.18).collect();
        let turned: Vec<bool> = (0..count).map(|_| random.next() >= 0.5).collect();
        let seeds: Vec<f32> = (0..NEURONS).map(|_| random.next() * TAU).collect();
        let jitter: Vec<[f32; 3]> = (0..NEURONS)
            .map(|_| [random.gauss(), random.gauss(), random.gauss()])
            .collect();

        let mut links = Vec::with_capacity(count * LINK_FLOATS);
        for (index, &(a, b)) in pairs.iter().enumerate() {
            let (from, to) = if turned[index] { (b, a) } else { (a, b) };
            links.extend(places[from]);
            links.push(seeds[from]);
            links.extend(places[to]);
            links.push(seeds[to]);
            links.extend(jitter[from]);
            links.push(offsets[index]);
            links.extend(jitter[to]);
            links.push(speeds[index]);
            links.extend([ranks[index], bends[index], index as f32, 0.0]);
        }
        let mut neurons = Vec::with_capacity(NEURONS * LINK_FLOATS);
        for neuron in 0..NEURONS {
            neurons.extend(places[neuron]);
            neurons.push(seeds[neuron]);
            neurons.extend([0.0; 4]);
            neurons.extend(jitter[neuron]);
            neurons.extend([0.0; 9]);
        }
        Self { links, neurons }
    }
}

/// Links every neuron to its nearest few, each pair once.
fn pairs(places: &[[f32; 3]]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for (index, from) in places.iter().enumerate() {
        let mut near: Vec<(f32, usize)> = places
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(other, to)| {
                let square: f32 = from.iter().zip(to).map(|(a, b)| (a - b).powi(2)).sum();
                (square.sqrt(), other)
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for &(length, other) in &near[..LINKS_EACH] {
            let pair = (index.min(other), index.max(other));
            if length < MAX_LENGTH && !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_web_has_the_reference_shape() {
        let web = Web::new();
        assert_eq!(web.neurons.len(), NEURONS * LINK_FLOATS);
        assert_eq!(web.links.len(), 446 * LINK_FLOATS); // The reference has 446 links.
        assert!((web.links[11] - 0.510_368_5).abs() < 1e-5); // Its first impulse offset.
        assert!(
            web.links
                .iter()
                .chain(&web.neurons)
                .all(|value| value.is_finite())
        );
    }
}
