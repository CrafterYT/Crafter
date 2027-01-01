//! Draws the ten orb states in every tier on this PC's graphics card, saves them as one
//! picture per tier and says what a frame costs:
//! `cargo run --release -p crafter-ui --example orbs -- target/orbs`.
//!
//! Fails if a state is dark or looks like another one.

#![allow(clippy::unwrap_used)] // A failure here should end the check.
#![allow(dead_code)] // The window's half of the orb is not needed here.
#![allow(unsafe_code)] // Reading pixels back from the graphics card.

#[path = "../src/orb/mod.rs"]
mod orb;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

use glow::HasContext;
use orb::governor::Tier;
use orb::states::{OrbState, Params};
use orb::tint::Tint;
use orb::{cpu, gl};
use slint::{ComponentHandle, RenderingState};

slint::slint! {
    #[edition = "1.19"]
    export component Stage inherits Window {
        title: "Crafter orb check";
        width: 300px;
        height: 60px;
        Text { text: "Checking the orb…"; }
    }
}

const SIZE: u32 = 520;
const COLUMNS: u32 = 5;
/// The page behind the orb in the dark theme.
const PAGE: [f32; 3] = [13.0, 11.0, 14.0];

fn main() {
    let folder = PathBuf::from(std::env::args().nth(1).unwrap_or("target/orbs".into()));
    std::fs::create_dir_all(&folder).unwrap();
    let stage = Stage::new().unwrap();
    let mut opened = None;
    let ok = Rc::new(Cell::new(false));
    let done = ok.clone();
    stage
        .window()
        .set_rendering_notifier(move |step, api| match step {
            RenderingState::RenderingSetup => opened = Some(gl::open(api).unwrap()),
            RenderingState::BeforeRendering => {
                if let Some((gl, card)) = opened.take() {
                    println!("{} (precise: {})", card.name, card.is_precise());
                    for tier in [Tier::Ultra, Tier::High, Tier::Balanced] {
                        check_card(&gl, &card, tier, tier.name(), &folder);
                    }
                    check_card(
                        &gl,
                        &card.rounded(),
                        Tier::Balanced,
                        "Balanced-8-bit",
                        &folder,
                    );
                    check_lite(&folder);
                    done.set(true);
                    slint::quit_event_loop().unwrap();
                }
            }
            _ => {}
        })
        .unwrap();
    stage.run().unwrap();
    assert!(ok.get(), "the check did not run");
}

fn check_card(gl: &Rc<glow::Context>, card: &gl::Card, tier: Tier, name: &str, folder: &Path) {
    let mut costs = Vec::new();
    let pictures = OrbState::ALL.map(|state| {
        let mut orb = gl::Orb::new(gl, card, tier.grains().unwrap()).unwrap();
        let mut texture = None;
        for index in 0..60_u8 {
            let age = f32::from(index) / 30.0;
            let frame = gl::Frame {
                time: 4.0 + f64::from(age),
                step: 1.0 / 30.0,
                params: Params::at(state),
                tint: tint(),
                state_age: age,
                speech: if state == OrbState::Speak { 0.5 } else { 0.0 },
                typing: if state == OrbState::Listen { 0.7 } else { 0.0 },
                since_wake: (state == OrbState::Wake).then_some(0.3),
                since_done: (state == OrbState::Success).then_some(0.3),
            };
            let started = Instant::now();
            texture = orb.draw(SIZE, &frame).unwrap().or(texture);
            gl::finish(gl);
            // The first frames also set things up.
            if index >= 10 {
                costs.push(started.elapsed().as_secs_f32() * 1000.0);
            }
        }
        let pixels = read(gl, &orb.picture().unwrap());
        orb.delete();
        pixels
    });
    costs.sort_by(f32::total_cmp);
    println!(
        "{name}: middle {:.2} ms, slowest twentieth {:.2} ms",
        costs[costs.len() / 2],
        costs[costs.len() * 19 / 20]
    );
    save(&pictures, SIZE, name, folder);
}

/// The colour is the second argument, such as `F2CF1D`.
fn tint() -> Tint {
    let given = std::env::args().nth(2);
    let colour = given.and_then(|hex| u32::from_str_radix(&hex, 16).ok());
    colour.map_or_else(Tint::default, |rgb| {
        Tint::of(slint::Color::from_argb_encoded(0xff00_0000 | rgb))
    })
}

fn check_lite(folder: &Path) {
    let pictures = OrbState::ALL.map(|state| {
        let mut orb = cpu::Orb::new();
        let picture = orb.draw(&cpu::Frame {
            time: 4.0,
            step: 0.0,
            params: &Params::at(state),
            level: 0.4,
            tint: tint(),
        });
        picture
            .as_slice()
            .iter()
            .map(|p| over_page([p.r, p.g, p.b].map(f32::from), f32::from(p.a) / 255.0))
            .collect()
    });
    save(&pictures, cpu::SIZE as u32, "Lite", folder);
}

fn over_page(premultiplied: [f32; 3], alpha: f32) -> [u8; 3] {
    std::array::from_fn(|i| (premultiplied[i] + PAGE[i] * (1.0 - alpha)).min(255.0) as u8)
}

fn read(gl: &glow::Context, texture: &glow::Texture) -> Vec<[u8; 3]> {
    let mut bytes = vec![0; (SIZE * SIZE * 4) as usize];
    // SAFETY: the context is current, the texture is SIZE pixels wide and high, and
    // `bytes` has room for all of them.
    unsafe {
        let before = gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING);
        let buffer = gl.create_framebuffer().unwrap();
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(buffer));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(*texture),
            0,
        );
        gl.read_pixels(
            0,
            0,
            SIZE as i32,
            SIZE as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut bytes)),
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, before);
        gl.delete_framebuffer(buffer);
    }
    bytes
        .as_chunks::<{ (SIZE * 4) as usize }>()
        .0
        .iter()
        .rev() // OpenGL starts at the bottom.
        .flat_map(|row| row.as_chunks::<4>().0)
        .map(|p| {
            let alpha = f32::from(p[3]) / 255.0;
            over_page([p[0], p[1], p[2]].map(|c| f32::from(c) * alpha), alpha)
        })
        .collect()
}

/// Checks the ten pictures and saves them side by side.
fn save(pictures: &[Vec<[u8; 3]>; 10], size: u32, name: &str, folder: &Path) {
    for (index, picture) in pictures.iter().enumerate() {
        let state = OrbState::ALL[index];
        let brightest = picture.iter().flatten().max().unwrap();
        assert!(*brightest > 120, "{name}: {state:?} is dark ({brightest})");
        for other in &pictures[..index] {
            let difference: u64 = picture
                .iter()
                .zip(other)
                .map(|(a, b)| {
                    (0..3)
                        .map(|i| u64::from(a[i].abs_diff(b[i])))
                        .max()
                        .unwrap()
                })
                .sum();
            let average = difference as f32 / picture.len() as f32;
            assert!(average > 0.05, "{name}: {state:?} looks like another state");
        }
    }
    let width = size * COLUMNS;
    let mut sheet = vec![0; (width * size * 2 * 3) as usize];
    for (index, picture) in (0_u32..).zip(pictures) {
        let left = index % COLUMNS * size;
        let top = index / COLUMNS * size;
        for (row, pixels) in (0_u32..).zip(picture.chunks_exact(size as usize)) {
            let start = (((top + row) * width + left) * 3) as usize;
            sheet[start..start + size as usize * 3].copy_from_slice(pixels.as_flattened());
        }
    }
    let file = std::fs::File::create(folder.join(format!("{name}.png"))).unwrap();
    let mut encoder = png::Encoder::new(file, width, size * 2);
    encoder.set_color(png::ColorType::Rgb);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&sheet)
        .unwrap();
}
