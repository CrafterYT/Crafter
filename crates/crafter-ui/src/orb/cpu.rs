// Ported from OpenUltron's `neuralSphere.ts` (Apache License 2.0). See NOTICE.

//! The Lite orb: a cloud of linked nodes drawn by the CPU.
//!
//! Light is added up in one buffer with a channel per colour, then turned into pixels.
//! Everything soft (halo, clouds) is added at a quarter of the size. Nothing here
//! allocates after `new`, apart from the picture itself.

use std::f32::consts::TAU;

use slint::{Rgba8Pixel, SharedPixelBuffer};

use super::states::{Param, Params};
use super::tint::Tint;

pub const SIZE: usize = 256;
const SOFT: usize = SIZE / 4;
const SHELL: usize = 700;
const INNER: usize = 220;
const NODES: usize = SHELL + INNER;
const LINKS: usize = 3;
const SPARKS: usize = 90;
const MAX_IMPULSES: usize = 500;
/// The sphere's radius as a part of the picture.
const RADIUS: f32 = SIZE as f32 * 0.26;
const LINE: f32 = 0.6;

const WHITE: [f32; 3] = [255.0, 255.0, 255.0];
const AMBER: [f32; 3] = [240.0, 170.0, 65.0];

// Channels of the light buffer.
const BASE: usize = 0;
const PEACH: usize = 1;
const LIGHT: usize = 2;
const GOLD: usize = 3;

/// Repeatable random numbers, so the web looks the same every time.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f32 {
        self.0 = self.0 * 16_807 % 2_147_483_647;
        self.0 as f32 / 2_147_483_647.0
    }

    fn below(&mut self, limit: usize) -> usize {
        ((self.next() * limit as f32) as usize).min(limit - 1)
    }
}

struct Impulse {
    from: u16,
    to: u16,
    at: f32,
    speed: f32,
    generations: u8,
}

pub struct Orb {
    points: Vec<[f32; 3]>,
    seeds: Vec<f32>,
    links: Vec<[u16; 2]>,
    neighbours: Vec<Vec<u16>>,
    sparks: Vec<(usize, f32)>,
    impulses: Vec<Impulse>,
    /// The next generation while a frame is drawn. Kept to reuse its memory.
    spawned: Vec<Impulse>,
    flashes: Vec<f32>,
    kick: f32,
    placed: Vec<[f32; 3]>,
    light: Vec<[f32; 4]>,
    soft: Vec<[f32; 4]>,
    mask: Vec<f32>,
    /// The picture on screen and the one before it, which is drawn over next.
    pictures: [SharedPixelBuffer<Rgba8Pixel>; 2],
    random: Random,
}

/// What one frame shows.
pub struct Frame<'a> {
    /// Seconds since the start. Drives the slow movement.
    pub time: f32,
    /// Seconds since the last frame.
    pub step: f32,
    pub params: &'a Params,
    /// How strongly the orb moves, 0 to 1.
    pub level: f32,
    pub tint: Tint,
}

impl Default for Orb {
    fn default() -> Self {
        Self::new()
    }
}

impl Orb {
    pub fn new() -> Self {
        let mut random = Random(7);
        let golden = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
        let mut points = Vec::with_capacity(NODES);
        let mut seeds = Vec::with_capacity(NODES);
        for i in 0..NODES {
            let (y, angle, radius);
            if i < SHELL {
                y = 1.0 - i as f32 / (SHELL - 1) as f32 * 2.0;
                angle = golden * i as f32;
                radius = 0.72 + random.next() * 0.32;
            } else {
                y = random.next() * 2.0 - 1.0;
                angle = random.next() * TAU;
                radius = 0.08 + random.next().powf(0.7) * 0.6;
            }
            let ring = (1.0 - y * y).max(0.0).sqrt();
            points.push([
                angle.cos() * ring * radius,
                y * radius,
                angle.sin() * ring * radius,
            ]);
            seeds.push(random.next() * TAU);
        }
        let links = link(&points);
        let mut neighbours = vec![Vec::new(); NODES];
        for &[a, b] in &links {
            neighbours[a as usize].push(b);
            neighbours[b as usize].push(a);
        }
        let sparks = (0..SPARKS)
            .map(|_| (random.below(links.len()), random.next()))
            .collect();
        let middle = (SIZE - 1) as f32 / 2.0;
        let mask = (0..SIZE * SIZE)
            .map(|i| {
                let (x, y) = ((i % SIZE) as f32 - middle, (i / SIZE) as f32 - middle);
                let from_centre = x.hypot(y) / SIZE as f32;
                ((0.5 - from_centre) / (0.5 - 0.368)).clamp(0.0, 1.0)
            })
            .collect();
        Self {
            points,
            seeds,
            links,
            neighbours,
            sparks,
            impulses: Vec::with_capacity(MAX_IMPULSES),
            spawned: Vec::with_capacity(MAX_IMPULSES),
            flashes: vec![0.0; NODES],
            kick: 0.0,
            placed: vec![[0.0; 3]; NODES],
            light: vec![[0.0; 4]; SIZE * SIZE],
            soft: vec![[0.0; 4]; SOFT * SOFT],
            mask,
            pictures: std::array::from_fn(|_| SharedPixelBuffer::new(SIZE as u32, SIZE as u32)),
            random,
        }
    }

    /// Starts impulses that run along the links and split up.
    pub fn fire(&mut self, count: usize, generations: u8) {
        if count >= 8 {
            self.kick = (self.kick + 0.14).min(0.3);
        }
        for _ in 0..count {
            if self.impulses.len() >= MAX_IMPULSES {
                return;
            }
            let from = self.random.below(NODES);
            let near = &self.neighbours[from];
            if near.is_empty() {
                continue;
            }
            let to = near[self.random.below(near.len())];
            let speed = 0.035 + self.random.next() * 0.03;
            self.impulses.push(Impulse {
                from: from as u16,
                to,
                at: 0.0,
                speed,
                generations,
            });
        }
    }

    /// Now and then something fires by itself, more often while working.
    pub fn stir(&mut self, level: f32, step: f32, busy: bool) {
        let rate = if busy {
            0.45
        } else if level <= 0.05 {
            0.012
        } else {
            0.05 + level
        };
        if self.random.next() < rate * step * 60.0 {
            self.fire(1 + (level * 3.0) as usize, 4);
        }
    }

    pub fn draw(&mut self, frame: &Frame) -> SharedPixelBuffer<Rgba8Pixel> {
        let ms = frame.time * 1000.0;
        let ticks = frame.step * 60.0;
        self.kick *= 0.965_f32.powf(ticks);
        let radius = RADIUS
            * (1.0 + 0.13 * (ms * 33e-5).sin() + 0.05 * (ms * 11e-5 + 1.0).sin() + self.kick);
        let middle = SIZE as f32 / 2.0;
        let centre = [
            middle + radius * 0.05 * (ms * 21e-5).sin(),
            middle + radius * 0.04 * (ms * 17e-5 + 2.0).sin(),
        ];
        self.light.fill([0.0; 4]);
        self.soft.fill([0.0; 4]);

        self.place(ms, radius, centre, frame.level);
        self.add_clouds(ms, radius, centre, frame);
        self.add_links(ms, frame.level);
        self.add_sparks(ms, frame.level);
        self.add_impulses(ticks, frame.level);
        self.add_flashes(ticks);
        self.add_rings(frame, radius, centre);
        self.add_ripples(frame, radius, centre);
        let core = radius * (0.22 + frame.level * 0.25 + 0.02 * (ms / 500.0).sin());
        self.add_core(centre, core);
        self.develop(frame.params, frame.tint)
    }

    /// Kneads, turns and projects every node.
    fn place(&mut self, ms: f32, radius: f32, centre: [f32; 2], level: f32) {
        let turn = ms * 16e-5 + level * 0.4;
        let (tilt_sin, tilt_cos) = (0.35 + (ms * 7e-5).sin() * 0.25).sin_cos();
        let nodes = self.points.iter().zip(&self.seeds);
        for (placed, (&[x, y, z], &seed)) in self.placed.iter_mut().zip(nodes) {
            let swell = 1.0
                + 0.2 * (x * 5.2 + ms * 7e-4).sin() * (y * 4.1 - ms * 55e-5).cos()
                + 0.13 * (z * 6.3 + y * 2.0 + ms * 9e-4).sin()
                + 0.04 * (ms * 0.0013 + seed).sin()
                + level * (0.1 + 0.16 * (ms * 0.011 + seed * 3.0).sin());
            let (sin, cos) = (turn + 0.7 * (ms * 31e-5 + y * 2.4).sin()).sin_cos();
            let (x, y, z) = (x * swell, y * swell, z * swell);
            let (x, z) = (x * cos + z * sin, -x * sin + z * cos);
            let (y, z) = (y * tilt_cos - z * tilt_sin, y * tilt_sin + z * tilt_cos);
            let near = 3.2 / (3.2 - z);
            *placed = [
                centre[0] + x * radius * near,
                centre[1] + y * radius * near,
                z,
            ];
        }
    }

    fn add_clouds(&mut self, ms: f32, radius: f32, centre: [f32; 2], frame: &Frame) {
        let middle = SIZE as f32 / 2.0;
        let halo = radius * 1.25;
        let stops = [(0.0, 0.333), (0.5, 0.094), (1.0, 0.0)];
        self.add_glow([middle, middle], halo, BASE, 1.0, stops);
        let flush = frame.params.get(Param::Flush);
        if flush > 0.01 {
            self.add_glow([middle, middle], halo, GOLD, flush * 0.8, stops);
        }
        for i in 0..7 {
            let f = i as f32;
            let side = if i % 2 == 0 { -1.0 } else { 1.0 };
            let angle = ms * 22e-5 * side + f * 0.9;
            let away = radius * 0.42 * (0.55 + 0.45 * (ms * 4e-4 + f * 1.7).sin());
            let size = radius * (0.42 + 0.18 * (ms * 5e-4 + f * 2.0).sin() + frame.level * 0.15);
            let at = [
                centre[0] + angle.cos() * away,
                centre[1] + angle.sin() * away * 0.8,
            ];
            self.add_glow(
                at,
                size,
                BASE,
                1.0,
                [(0.0, 0.333), (0.55, 0.078), (1.0, 0.0)],
            );
        }
    }

    /// A round gradient in the quarter-size buffer.
    fn add_glow(
        &mut self,
        at: [f32; 2],
        radius: f32,
        channel: usize,
        strength: f32,
        stops: [(f32, f32); 3],
    ) {
        let scale = SOFT as f32 / SIZE as f32;
        let (cx, cy, r) = (at[0] * scale, at[1] * scale, radius * scale);
        let range = |c: f32| {
            let low = (c - r).floor().max(0.0) as usize;
            low..((c + r).ceil().max(0.0) as usize + 1).min(SOFT)
        };
        for y in range(cy) {
            for x in range(cx) {
                let away = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) / r;
                self.soft[y * SOFT + x][channel] += strength * gradient(&stops, away);
            }
        }
    }

    fn add_links(&mut self, ms: f32, level: f32) {
        for &[a, b] in &self.links {
            let (from, to) = (self.placed[a as usize], self.placed[b as usize]);
            let depth = (from[2] + to[2]) / 2.0;
            // Back, middle and front links differ in width and strength.
            let layer = if depth < -0.33 {
                0.0
            } else if depth < 0.33 {
                1.0
            } else {
                2.0
            };
            let wide = (0.1 + layer * 0.12) * (0.8 + level * 0.6) * LINE * (2.2 + layer * 0.8);
            let thin = (0.25 + layer * 0.25) * (0.85 + level * 0.5) * LINE * (0.45 + layer * 0.3);
            let mut light = [wide + thin, 0.0, 0.0, 0.0];
            if layer > 1.5 {
                light = [wide, thin, 0.0, 0.0];
            }
            let seeds = self.seeds[a as usize] * 5.0 + self.seeds[b as usize];
            let bend = 0.32 * (seeds + ms * 6e-4).sin();
            let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
            // The curve's control point, as an offset from the straight middle.
            let (bx, by) = (-dy * bend, dx * bend);
            let steps = dx.hypot(dy).ceil().max(1.0);
            for i in 0..steps as usize {
                let u = (i as f32 + 0.5) / steps;
                let lift = 2.0 * u * (1.0 - u);
                let at = [from[0] + dx * u + bx * lift, from[1] + dy * u + by * lift];
                splat(&mut self.light, at, light);
            }
        }
    }

    fn add_sparks(&mut self, ms: f32, level: f32) {
        let speed = 4e-4 + level * 0.0025;
        for &(link, offset) in &self.sparks {
            let [a, b] = self.links[link].map(|n| self.placed[n as usize]);
            let u = (offset + ms * speed).fract();
            let size = LINE * (1.2 + a[2]);
            if size > 0.0 {
                let light = (0.35 + 0.25 * (a[2] + 1.0)) * size * size * 3.1;
                splat(
                    &mut self.light,
                    between(a, b, u),
                    [0.0, 0.0, light.min(1.5), 0.0],
                );
            }
        }
    }

    fn add_impulses(&mut self, ticks: f32, level: f32) {
        let mut impulses = std::mem::take(&mut self.impulses);
        for mut impulse in impulses.drain(..) {
            impulse.at += impulse.speed * (1.0 + level) * ticks;
            let from = self.placed[impulse.from as usize];
            let to = self.placed[impulse.to as usize];
            let head = impulse.at.min(1.0);
            let tail = (head - 0.8).max(0.0);
            let near = 0.55 + 0.225 * (to[2] + 1.0);
            let length = (to[0] - from[0]).hypot(to[1] - from[1]) * (head - tail);
            let steps = length.ceil().max(1.0);
            for i in 0..steps as usize {
                let u = tail + (head - tail) * (i as f32 + 0.5) / steps;
                let light = [near * 1.2, near * 0.9, 0.0, 0.0];
                splat(&mut self.light, between(from, to, u), light);
            }
            splat(
                &mut self.light,
                between(from, to, head),
                [0.0, 0.0, 3.0, 0.0],
            );

            if impulse.at < 1.0 {
                self.spawned.push(impulse);
                continue;
            }
            self.flashes[impulse.to as usize] = 1.0;
            if impulse.generations == 0 {
                continue;
            }
            let children = if self.random.next() < 0.45 { 2 } else { 1 };
            for _ in 0..children {
                let near = &self.neighbours[impulse.to as usize];
                let next = near[self.random.below(near.len())];
                if next != impulse.from {
                    self.spawned.push(Impulse {
                        from: impulse.to,
                        to: next,
                        at: 0.0,
                        speed: impulse.speed,
                        generations: impulse.generations - 1,
                    });
                }
            }
        }
        self.spawned.truncate(MAX_IMPULSES);
        self.impulses = std::mem::replace(&mut self.spawned, impulses);
    }

    fn add_flashes(&mut self, ticks: f32) {
        let fade = 0.9_f32.powf(ticks);
        for (flash, &[x, y, _]) in self.flashes.iter_mut().zip(&self.placed) {
            if *flash < 0.02 {
                continue;
            }
            let radius = LINE * 9.0 * *flash;
            for_disc([x, y], radius, |i, away| {
                let glow = *flash * (1.0 - away);
                self.light[i][BASE] += glow;
                self.light[i][LIGHT] += glow * (1.0 - away) * 0.8;
            });
            *flash *= fade;
        }
    }

    /// Two rings that turn against each other while tools run.
    fn add_rings(&mut self, frame: &Frame, radius: f32, centre: [f32; 2]) {
        let strength = frame.params.get(Param::Ring);
        if strength < 0.02 {
            return;
        }
        const DOTS: usize = 260;
        for (side, tilt) in [(1.0_f32, 0.42_f32), (-1.0, -0.5)] {
            let (tilt_sin, tilt_cos) = tilt.sin_cos();
            for i in 0..DOTS {
                let part = i as f32 / DOTS as f32;
                let (sin, cos) = (part * TAU).sin_cos();
                let (x, y) = (cos * radius * 1.32, sin * radius * 0.4);
                let at = [
                    centre[0] + x * tilt_cos - y * tilt_sin,
                    centre[1] + x * tilt_sin + y * tilt_cos,
                ];
                // A bright part runs around the ring.
                let run = (part - side * frame.time * 0.35).rem_euclid(1.0);
                let light = strength * (0.16 + 0.9 * run.powi(4)) * (0.7 + 0.3 * sin);
                splat(&mut self.light, at, [light, light * 0.5, 0.0, 0.0]);
            }
        }
    }

    /// Two soft circles that travel outward while the user types.
    fn add_ripples(&mut self, frame: &Frame, radius: f32, centre: [f32; 2]) {
        let strength = frame.params.get(Param::Ripple) * (0.12 + frame.level * 0.4);
        if strength < 0.01 {
            return;
        }
        for offset in [0.0, 0.5] {
            let travelled = (frame.time * 0.6 + offset).fract();
            let size = radius * (0.5 + travelled * 0.95);
            let light = strength * (1.0 - travelled) * 1.6;
            let dots = (size * TAU) as usize;
            for i in 0..dots {
                let (sin, cos) = (i as f32 / dots as f32 * TAU).sin_cos();
                let at = [centre[0] + cos * size, centre[1] + sin * size];
                splat(&mut self.light, at, [light, light * 0.3, 0.0, 0.0]);
            }
        }
    }

    fn add_core(&mut self, centre: [f32; 2], radius: f32) {
        for_disc(centre, radius, |i, away| {
            let light = &mut self.light[i];
            light[LIGHT] += 0.9 * gradient(&[(0.0, 1.0), (0.25, 0.1), (0.6, 0.0)], away);
            light[PEACH] += 0.9 * gradient(&[(0.0, 0.0), (0.25, 0.75), (0.6, 0.0)], away);
            light[BASE] += 0.9 * gradient(&[(0.25, 0.0), (0.6, 0.333), (1.0, 0.0)], away);
        });
    }

    /// Turns light into pixels.
    fn develop(&mut self, params: &Params, tint: Tint) -> SharedPixelBuffer<Rgba8Pixel> {
        let error = params.get(Param::Glitch).clamp(0.0, 1.0);
        let base: [f32; 3] =
            std::array::from_fn(|i| tint.base[i] + (tint.error[i] - tint.base[i]) * error);
        // The reference draws every state at the same strength; idle stays exactly that.
        let gain = 1.0 + (params.get(Param::Bright) - 0.85) * 0.5;
        // What one unit of each kind of light adds to red, green, blue and alpha.
        let ink = [base, tint.hot, WHITE, AMBER].map(|[r, g, b]| [r, g, b, 255.0]);
        let columns: [_; SIZE] = std::array::from_fn(soft_cell);
        self.pictures.swap(0, 1);
        let picture = &mut self.pictures[0];
        let (rows, _) = picture.make_mut_slice().as_chunks_mut::<SIZE>();
        for (y, row) in rows.iter_mut().enumerate() {
            let (y0, y1, fy) = soft_cell(y);
            let soft: [_; SOFT] = std::array::from_fn(|x| {
                mix(self.soft[y0 * SOFT + x], self.soft[y1 * SOFT + x], fy)
            });
            let masks = &self.mask[y * SIZE..][..SIZE];
            let lights = &self.light[y * SIZE..][..SIZE];
            for (x, pixel) in row.iter_mut().enumerate() {
                let mask = masks[x] * gain;
                if mask <= 0.0 {
                    continue; // Always the same pixels, transparent from the start.
                }
                let (x0, x1, fx) = columns[x];
                let soft = mix(soft[x0], soft[x1], fx);
                let mut sum = [0.0_f32; 4];
                for c in 0..4 {
                    let light = (lights[x][c] + soft[c]) * mask;
                    for k in 0..4 {
                        sum[k] += light * ink[c][k];
                    }
                }
                // Colours are already multiplied by the alpha, and never exceed it.
                let [r, g, b, a] = sum.map(whole);
                *pixel = Rgba8Pixel { r, g, b, a };
            }
        }
        picture.clone()
    }
}

fn mix(a: [f32; 4], b: [f32; 4], part: f32) -> [f32; 4] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part)
}

/// Rounds 0 to 255. A plain cast checks every number by itself and takes twice as long:
/// here the addition leaves the whole number in the lowest bits.
fn whole(value: f32) -> u8 {
    (value.min(255.0) + 8_388_608.0).to_bits() as u8
}

/// Links every node to its nearest ones.
fn link(points: &[[f32; 3]]) -> Vec<[u16; 2]> {
    let mut seen = std::collections::HashSet::new();
    let mut links = Vec::with_capacity(NODES * LINKS);
    let mut near = Vec::with_capacity(NODES);
    for (i, a) in points.iter().enumerate() {
        near.clear();
        near.extend(
            points
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(j, b)| -> (f32, usize) { ((0..3).map(|k| (a[k] - b[k]).powi(2)).sum(), j) }),
        );
        let wanted = if i < SHELL { LINKS } else { LINKS + 1 };
        near.select_nth_unstable_by(wanted, |a, b| a.0.total_cmp(&b.0));
        for &(_, j) in &near[..wanted] {
            if seen.insert((i.min(j), i.max(j))) {
                links.push([i as u16, j as u16]);
            }
        }
    }
    links
}

fn between(a: [f32; 3], b: [f32; 3], u: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u]
}

/// Straight lines between `(position, value)` stops; 0 outside them.
fn gradient(stops: &[(f32, f32); 3], at: f32) -> f32 {
    for pair in stops.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if (x0..=x1).contains(&at) {
            return y0 + (y1 - y0) * (at - x0) / (x1 - x0);
        }
    }
    0.0
}

/// Adds one point of light, shared between the four pixels around it.
fn splat(light: &mut [[f32; 4]], at: [f32; 2], amount: [f32; 4]) {
    let (x, y) = (at[0] - 0.5, at[1] - 0.5);
    let edge = (SIZE - 1) as f32;
    if !(0.0..edge).contains(&x) || !(0.0..edge).contains(&y) {
        return;
    }
    let (fx, fy) = (x.fract(), y.fract());
    let i = y as usize * SIZE + x as usize;
    for (offset, part) in [
        (0, (1.0 - fx) * (1.0 - fy)),
        (1, fx * (1.0 - fy)),
        (SIZE, (1.0 - fx) * fy),
        (SIZE + 1, fx * fy),
    ] {
        for (sum, amount) in light[i + offset].iter_mut().zip(amount) {
            *sum += amount * part;
        }
    }
}

/// Calls `paint` with the index and relative distance of every pixel in a disc.
fn for_disc(at: [f32; 2], radius: f32, mut paint: impl FnMut(usize, f32)) {
    let range = |c: f32| {
        let low = (c - radius).floor().max(0.0) as usize;
        low..((c + radius).ceil().max(0.0) as usize + 1).min(SIZE)
    };
    for y in range(at[1]) {
        for x in range(at[0]) {
            let away = (x as f32 + 0.5 - at[0]).hypot(y as f32 + 0.5 - at[1]) / radius;
            if away < 1.0 {
                paint(y * SIZE + x, away);
            }
        }
    }
}

/// The two cells of the quarter-size buffer around a pixel, and how far between them it is.
fn soft_cell(pixel: usize) -> (usize, usize, f32) {
    let at = ((pixel as f32 + 0.5) * SOFT as f32 / SIZE as f32 - 0.5).max(0.0);
    let low = at as usize;
    (low, (low + 1).min(SOFT - 1), at.fract())
}

#[cfg(test)]
mod tests {
    use super::super::states::OrbState;
    use super::*;

    fn draw(state: OrbState, level: f32) -> SharedPixelBuffer<Rgba8Pixel> {
        Orb::new().draw(&Frame {
            time: 4.0,
            step: 1.0 / 24.0,
            params: &Params::at(state),
            level,
            tint: Tint::default(),
        })
    }

    fn at(picture: &SharedPixelBuffer<Rgba8Pixel>, x: usize, y: usize) -> Rgba8Pixel {
        picture.as_slice()[y * SIZE + x]
    }

    #[test]
    fn a_bright_centre_and_nothing_at_the_edge() {
        let picture = draw(OrbState::Idle, 0.05);
        let middle = at(&picture, SIZE / 2, SIZE / 2);
        assert!(middle.a > 200 && middle.r > 200, "{middle:?}");
        for (x, y) in [(0, 0), (SIZE - 1, SIZE / 2), (SIZE / 2, 0)] {
            assert_eq!(at(&picture, x, y).a, 0);
        }
    }

    #[test]
    fn pixels_are_valid_premultiplied_colours() {
        for pixel in draw(OrbState::Hard, 0.65).as_slice() {
            assert!(pixel.r.max(pixel.g).max(pixel.b) <= pixel.a, "{pixel:?}");
        }
    }

    #[test]
    fn every_state_looks_different() {
        let sum = |state| -> [u64; 3] {
            let picture = draw(state, 0.05);
            let mut total = [0; 3];
            for p in picture.as_slice() {
                total[0] += u64::from(p.r);
                total[1] += u64::from(p.g);
                total[2] += u64::from(p.b);
            }
            total
        };
        let looks: std::collections::HashSet<_> = OrbState::ALL.map(sum).into_iter().collect();
        assert_eq!(looks.len(), OrbState::ALL.len());
    }

    #[test]
    fn impulses_stay_within_their_limit() {
        let mut orb = Orb::new();
        let params = Params::at(OrbState::Hard);
        for frame in 0..60 {
            orb.fire(200, 6);
            orb.draw(&Frame {
                time: frame as f32 / 24.0,
                step: 1.0 / 24.0,
                params: &params,
                level: 1.0,
                tint: Tint::default(),
            });
            assert!(orb.impulses.len() <= MAX_IMPULSES);
        }
    }
}
