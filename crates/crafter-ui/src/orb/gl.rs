// Ported from OpenUltron's `neuralOrb.ts` (Apache License 2.0). See NOTICE.

//! The orb drawn by the graphics card: a cloud of grains and a web of neurons, added up
//! as light, blurred for the glow and turned into colours.
//!
//! This is the only file that talks to OpenGL. Slint owns the context; every function here
//! that takes `&glow::Context` must run while that context is current, which is only so
//! inside the window's rendering notifier.
#![allow(unsafe_code)] // OpenGL is a C interface.

use std::collections::HashMap;
use std::f32::consts::TAU;
use std::f64;
use std::num::NonZeroU32;
use std::rc::Rc;

use glow::HasContext;
use slint::{BorrowedOpenGLTextureBuilder, BorrowedOpenGLTextureOrigin, GraphicsAPI, Image};

use super::random::Mulberry;
use super::states::{Param, Params};
use super::tint::Tint;
use super::web::{LINK_FLOATS, Web};

/// The movement repeats after this many seconds.
const LOOP: f64 = 24.2;
/// Light per area of the reference, which was tuned with 288,000 grains at 1080 pixels.
const GRAIN_DENSITY: f32 = 288_000.0 / (1080.0 * 1080.0);
const DUST_DENSITY: f32 = 12_000.0 / (1080.0 * 1080.0);
const GRAINS_PER_DUST: usize = 24;
const GRAIN_FLOATS: usize = 12;
/// Light is stored this much darker in 8-bit buffers, which end at 1.
const EIGHT_BIT_SCALE: f32 = 1.0 / 8.0;

const MOTION: &str = include_str!("shaders/motion.glsl");
const GRAIN: &str = include_str!("shaders/grain.vert");
const WEB: &str = include_str!("shaders/web.vert");
const LIGHT: &str = include_str!("shaders/light.frag");
const QUAD: &str = include_str!("shaders/quad.vert");
const COPY: &str = include_str!("shaders/copy.frag");
const BLUR: &str = include_str!("shaders/blur.frag");
const COMPOSITE: &str = include_str!("shaders/composite.frag");

/// What one picture shows. Times are seconds since the moment, if it was recent.
#[derive(Debug, Clone)]
pub struct Frame {
    pub time: f64,
    pub step: f32,
    pub params: Params,
    pub tint: Tint,
    pub state_age: f32,
    /// Loudness of speech, 0 to 1.
    pub speech: f32,
    /// How fast the user types, 0 to 1.
    pub typing: f32,
    pub since_wake: Option<f32>,
    pub since_done: Option<f32>,
}

/// What a graphics card must offer. `None` means the processor draws the orb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    shader_version: &'static str,
    float_targets: bool,
}

impl Card {
    /// Light can be added up without rounding, which the finer tiers need.
    pub fn is_precise(&self) -> bool {
        self.float_targets
    }

    /// The same card without precise light, to check how that looks.
    #[allow(dead_code)] // Only `examples/orbs.rs` asks.
    pub fn rounded(&self) -> Self {
        Self {
            float_targets: false,
            ..self.clone()
        }
    }
}

/// Opens the window's own OpenGL functions, if they are new enough and really run on a
/// graphics card.
pub fn open(api: &GraphicsAPI) -> Result<(Rc<glow::Context>, Card), String> {
    let GraphicsAPI::NativeOpenGL { get_proc_address } = api else {
        return Err("the window is not drawn with OpenGL".into());
    };
    // SAFETY: Slint hands out the loader of the context that is current now, and the
    // functions are only used while that context is current.
    let gl = unsafe { glow::Context::from_loader_function_cstr(|name| get_proc_address(name)) };
    // SAFETY: the context is current; this only reads strings and numbers.
    let name = unsafe { gl.get_parameter_string(glow::RENDERER) };
    let version = gl.version();
    let shader_version = match (version.is_embedded, version.major, version.minor) {
        (true, 3.., _) => "#version 300 es\nprecision highp float;\n",
        (false, 3, 3..) | (false, 4.., _) => "#version 330 core\n",
        _ => {
            return Err(format!(
                "{name} offers only OpenGL {}.{}",
                version.major, version.minor
            ));
        }
    };
    let lower = name.to_lowercase();
    if [
        "basic render",
        "llvmpipe",
        "swiftshader",
        "software",
        "gdi generic",
    ]
    .iter()
    .any(|word| lower.contains(word))
    {
        return Err(format!("{name} runs on the processor"));
    }
    let gl = Rc::new(gl);
    let float_targets = {
        let _state = SavedState::new(&gl);
        Target::new(&gl, 8, true)
            .map(|probe| probe.delete(&gl))
            .is_ok()
    };
    let card = Card {
        name,
        shader_version,
        float_targets,
    };
    Ok((gl, card))
}

/// Waits until the graphics card has finished, to measure what a frame really costs.
pub fn finish(gl: &glow::Context) {
    // SAFETY: called with the context current; `glFinish` has no arguments to get wrong.
    unsafe { gl.finish() }
}

struct Program {
    id: glow::Program,
    uniforms: HashMap<String, glow::UniformLocation>,
}

impl Program {
    fn new(
        gl: &glow::Context,
        card: &Card,
        vertex: &[&str],
        fragment: &str,
    ) -> Result<Self, String> {
        // SAFETY: the context is current, and only names created here are used.
        unsafe {
            let id = gl.create_program()?;
            for (kind, parts) in [
                (glow::VERTEX_SHADER, vertex),
                (glow::FRAGMENT_SHADER, &[fragment]),
            ] {
                let shader = gl.create_shader(kind)?;
                gl.shader_source(
                    shader,
                    &format!("{}{}", card.shader_version, parts.concat()),
                );
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader));
                }
                gl.attach_shader(id, shader);
                // It goes away together with the program.
                gl.delete_shader(shader);
            }
            gl.link_program(id);
            if !gl.get_program_link_status(id) {
                return Err(gl.get_program_info_log(id));
            }
            let uniforms = (0..gl.get_active_uniforms(id))
                .filter_map(|index| gl.get_active_uniform(id, index))
                .filter_map(|uniform| {
                    let location = gl.get_uniform_location(id, &uniform.name)?;
                    Some((uniform.name, location))
                })
                .collect();
            Ok(Self { id, uniforms })
        }
    }

    /// The next `set` and draw calls use this program.
    fn use_on<'a>(&'a self, gl: &'a glow::Context) -> Active<'a> {
        // SAFETY: the context is current and the program was linked in `new`.
        unsafe { gl.use_program(Some(self.id)) };
        Active { gl, program: self }
    }
}

struct Active<'a> {
    gl: &'a glow::Context,
    program: &'a Program,
}

impl Active<'_> {
    /// A name the shader does not use has no location, and OpenGL ignores it.
    fn at(&self, name: &str) -> Option<&glow::UniformLocation> {
        self.program.uniforms.get(name)
    }

    fn set(&self, values: &[(&str, f32)]) {
        for (name, value) in values {
            // SAFETY: the program is in use and the location is its own.
            unsafe { self.gl.uniform_1_f32(self.at(name), *value) };
        }
    }

    fn set_pair(&self, name: &str, [x, y]: [f32; 2]) {
        // SAFETY: as in `set`.
        unsafe { self.gl.uniform_2_f32(self.at(name), x, y) };
    }

    fn set_index(&self, name: &str, value: i32) {
        // SAFETY: as in `set`.
        unsafe { self.gl.uniform_1_i32(self.at(name), value) };
    }

    fn read(&self, unit: u32, name: &str, from: &Target) {
        // SAFETY: as in `set`; the texture is alive because its target is borrowed.
        unsafe {
            self.gl.active_texture(glow::TEXTURE0 + unit);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(from.texture));
        }
        self.set_index(name, unit as i32);
    }
}

/// A square picture that can be drawn into.
struct Target {
    texture: glow::Texture,
    buffer: glow::Framebuffer,
    size: u32,
}

impl Target {
    fn new(gl: &glow::Context, size: u32, float: bool) -> Result<Self, String> {
        let (inside, kind) = if float {
            (glow::RGBA16F, glow::HALF_FLOAT)
        } else {
            (glow::RGBA8, glow::UNSIGNED_BYTE)
        };
        // SAFETY: the context is current, only names created here are used, and no pixels
        // are passed.
        unsafe {
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                inside as i32,
                size as i32,
                size as i32,
                0,
                glow::RGBA,
                kind,
                glow::PixelUnpackData::Slice(None),
            );
            for (name, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
            }
            let buffer = gl.create_framebuffer()?;
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(buffer));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture),
                0,
            );
            let target = Self {
                texture,
                buffer,
                size,
            };
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                target.delete(gl);
                return Err("the graphics card cannot draw into this kind of picture".into());
            }
            Ok(target)
        }
    }

    fn draw_into(&self, gl: &glow::Context) {
        // SAFETY: the context is current and the framebuffer is alive.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.buffer));
            gl.viewport(0, 0, self.size as i32, self.size as i32);
        }
    }

    fn delete(self, gl: &glow::Context) {
        // SAFETY: the context is current, and `self` was the only user of both names.
        unsafe {
            gl.delete_framebuffer(self.buffer);
            gl.delete_texture(self.texture);
        }
    }
}

struct Targets {
    light: Target,
    half: [Target; 3],
    quarter: [Target; 3],
    picture: Target,
}

impl Targets {
    fn new(gl: &glow::Context, size: u32, float: bool) -> Result<Self, String> {
        let three = |size: u32| -> Result<[Target; 3], String> {
            Ok([
                Target::new(gl, size, float)?,
                Target::new(gl, size, float)?,
                Target::new(gl, size, float)?,
            ])
        };
        Ok(Self {
            light: Target::new(gl, size, float)?,
            half: three(size / 2)?,
            quarter: three(size / 4)?,
            picture: Target::new(gl, size, false)?,
        })
    }

    fn delete(self, gl: &glow::Context) {
        for target in [self.light, self.picture]
            .into_iter()
            .chain(self.half)
            .chain(self.quarter)
        {
            target.delete(gl);
        }
    }
}

/// Points or links with their values, stored on the graphics card.
struct Mesh {
    array: glow::VertexArray,
    buffer: glow::Buffer,
    count: i32,
}

impl Mesh {
    /// `values` holds groups of four numbers, `groups` per point. With `shared`, all the
    /// points of one drawing call read the same groups.
    fn new(
        gl: &glow::Context,
        values: &[f32],
        groups: usize,
        shared: bool,
    ) -> Result<Self, String> {
        let stride = groups * 4 * size_of::<f32>();
        let bytes: Vec<u8> = values
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        // SAFETY: the context is current, only names created here are used, and the
        // pointers stay inside the buffer: `count` points of `stride` bytes.
        unsafe {
            let array = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(array));
            let buffer = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            for group in 0..groups {
                let index = group as u32;
                gl.enable_vertex_attrib_array(index);
                gl.vertex_attrib_pointer_f32(
                    index,
                    4,
                    glow::FLOAT,
                    false,
                    stride as i32,
                    (group * 16) as i32,
                );
                if shared {
                    gl.vertex_attrib_divisor(index, 1);
                }
            }
            Ok(Self {
                array,
                buffer,
                count: (values.len() / (groups * 4)) as i32,
            })
        }
    }

    fn draw(&self, gl: &glow::Context) {
        // SAFETY: the context is current and the buffer holds `count` points.
        unsafe {
            gl.bind_vertex_array(Some(self.array));
            gl.draw_arrays(glow::POINTS, 0, self.count);
        }
    }

    /// Draws `points` points for each link.
    fn draw_links(&self, gl: &glow::Context, mode: u32, points: i32) {
        // SAFETY: as in `draw`; the values advance once per link.
        unsafe {
            gl.bind_vertex_array(Some(self.array));
            gl.draw_arrays_instanced(mode, 0, points, self.count);
        }
    }

    fn delete(self, gl: &glow::Context) {
        // SAFETY: the context is current, and `self` was the only user of both names.
        unsafe {
            gl.delete_vertex_array(self.array);
            gl.delete_buffer(self.buffer);
        }
    }
}

/// Where the movement has got to. Every value wraps where the shaders repeat, so an orb
/// that runs for days stays smooth.
#[derive(Default)]
struct Motion {
    yaw: f32,
    field: f32,
    pulse: f32,
    ring: f32,
    swirl: f32,
}

impl Motion {
    fn advance(&mut self, params: &Params, step: f32) {
        let move_on = |value: &mut f32, speed: f32, wrap: f32| {
            *value = (*value + speed * step).rem_euclid(wrap);
        };
        let spin = params.get(Param::Spin);
        move_on(&mut self.yaw, spin * 0.55, 2.0 * TAU);
        move_on(&mut self.field, params.get(Param::Flow) * 0.32, 2.0);
        move_on(&mut self.pulse, params.get(Param::Pulse), 1.0);
        move_on(&mut self.ring, params.get(Param::Ring) * 1.2, 1.0);
        move_on(&mut self.swirl, spin * 0.3, 1.0);
    }
}

pub struct Orb {
    gl: Rc<glow::Context>,
    float: bool,
    grain: Program,
    web: Program,
    copy: Program,
    blur: Program,
    composite: Program,
    grains: Mesh,
    dust: Mesh,
    links: Mesh,
    neurons: Mesh,
    /// OpenGL wants one even where a shader needs no values.
    nothing: glow::VertexArray,
    targets: Option<Targets>,
    motion: Motion,
}

impl Orb {
    pub fn new(gl: &Rc<glow::Context>, card: &Card, grains: usize) -> Result<Self, String> {
        let _state = SavedState::new(gl);
        let mut random = Mulberry::new(11);
        let grain_values = grain_values(&mut random, grains);
        let dust_values = dust_values(&mut random, grains / GRAINS_PER_DUST);
        let web = Web::new();
        let program = |vertex: &[&str], fragment| Program::new(gl, card, vertex, fragment);
        Ok(Self {
            float: card.float_targets,
            grain: program(&[MOTION, GRAIN], LIGHT)?,
            web: program(&[MOTION, WEB], LIGHT)?,
            copy: program(&[QUAD], COPY)?,
            blur: program(&[QUAD], BLUR)?,
            composite: program(&[QUAD], COMPOSITE)?,
            grains: Mesh::new(gl, &grain_values, GRAIN_FLOATS / 4, false)?,
            dust: Mesh::new(gl, &dust_values, GRAIN_FLOATS / 4, false)?,
            links: Mesh::new(gl, &web.links, LINK_FLOATS / 4, true)?,
            neurons: Mesh::new(gl, &web.neurons, LINK_FLOATS / 4, false)?,
            // SAFETY: the context is current.
            nothing: unsafe { gl.create_vertex_array()? },
            targets: None,
            motion: Motion::default(),
            gl: gl.clone(),
        })
    }

    /// Draws one frame. Returns a new picture when the size changed; otherwise the last
    /// one shows the new frame.
    pub fn draw(&mut self, size: u32, frame: &Frame) -> Result<Option<Image>, String> {
        let gl = self.gl.clone();
        let _state = SavedState::new(&gl);
        let mut resized = None;
        if self
            .targets
            .as_ref()
            .is_none_or(|old| old.picture.size != size)
        {
            if let Some(old) = self.targets.take() {
                old.delete(&gl);
            }
            let targets = Targets::new(&gl, size, self.float)?;
            resized = NonZeroU32::new(targets.picture.texture.0.get()).map(|name| {
                // SAFETY: the texture is an RGBA picture of this size in the context that
                // Slint draws with. It lives until the next resize or `delete`, and both
                // are followed by a new picture.
                unsafe {
                    BorrowedOpenGLTextureBuilder::new_gl_2d_rgba_texture(name, [size, size].into())
                }
                .origin(BorrowedOpenGLTextureOrigin::BottomLeft)
                .build()
            });
            self.targets = Some(targets);
        }
        self.motion
            .advance(&frame.params, frame.step.clamp(0.0, 0.1));
        if let Some(targets) = &self.targets {
            self.draw_frame(&gl, targets, frame);
        }
        Ok(resized)
    }

    fn draw_frame(&self, gl: &glow::Context, targets: &Targets, frame: &Frame) {
        let of = |param| frame.params.get(param);
        let size = targets.light.size as f32;
        let turn = (frame.time.rem_euclid(LOOP) / LOOP * f64::consts::TAU) as f32;
        let time = frame.time.rem_euclid(f64::consts::TAU) as f32;
        let breathe = (10.0 * turn).sin();
        let speech = frame.speech.clamp(0.0, 1.0);
        let heat = of(Param::Heat);
        // A moment that lasts `length` seconds, as a part of it; -1 when it is over.
        let part = |since: Option<f32>, length: f32| {
            since
                .filter(|since| *since <= length)
                .map_or(-1.0, |since| since / length)
        };
        let wake = part(frame.since_wake, 0.6);
        let pop = if wake < 0.0 {
            0.0
        } else {
            (std::f32::consts::PI * wake).sin() * 0.12
        };
        let flash = frame
            .since_done
            .filter(|since| *since < 1.7)
            .map_or(0.0, |since| {
                smooth(since / 0.18) * (-(since - 0.18).max(0.0) / 0.35).exp()
            });
        let radius =
            size * 0.24 * (1.0 + 0.02 * breathe + 0.1 * speech + pop + 0.04 * heat - 0.05 * flash);
        let age = frame.state_age;
        let scale = if self.float { 1.0 } else { EIGHT_BIT_SCALE };
        let motion = &self.motion;

        let common = [
            ("uTh", turn),
            ("uPhi", TAU * motion.field),
            ("uYaw", motion.yaw),
            ("uPitch", 0.42 + 0.12 * turn.sin()),
            ("uAmp", speech),
            ("uMorph", of(Param::Morph)),
            ("uRing", of(Param::Ring)),
            ("uHeat", heat),
            ("uScatter", of(Param::Scatter)),
            ("uR", radius),
            ("uScale", scale),
        ];
        targets.light.draw_into(gl);
        // SAFETY: the context is current and the framebuffer is complete.
        unsafe {
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE);
        }

        let grain = self.grain.use_on(gl);
        grain.set(&common);
        grain.set(&[
            ("uRingAng", motion.ring * TAU),
            ("uSwirl", motion.swirl),
            ("uTime", time),
            ("uVl", frame.typing.clamp(0.0, 1.0)),
            ("uWk", wake),
            ("uBreathe", breathe),
            ("uBright", of(Param::Bright)),
            ("uRipple", of(Param::Ripple)),
            ("uEnergy", of(Param::Energy)),
            ("uFlush", of(Param::Flush)),
            ("uEmber", of(Param::Ember)),
            ("uEmberPhase", (16.0 * frame.time / LOOP).fract() as f32),
            ("uPS", 1.0),
        ]);
        grain.set_pair("uC", [size / 2.0; 2]);
        grain.set_pair("uRes", [size; 2]);
        let area = size * size;
        let dust = self.dust.count as f32;
        for (kind, mesh, gain) in [
            (
                0,
                &self.grains,
                GRAIN_DENSITY * area / self.grains.count as f32,
            ),
            (1, &self.dust, DUST_DENSITY * area / dust),
            (2, &self.dust, (12_000.0 / dust).sqrt()),
        ] {
            if kind < 2 || of(Param::Ember) > 0.01 {
                grain.set_index("uKind", kind);
                grain.set(&[("uGain", gain)]);
                mesh.draw(gl);
            }
        }

        let web = self.web.use_on(gl);
        web.set(&common);
        web.set(&[
            ("uFire", of(Param::Fire) + 0.3 * speech + 0.8 * flash),
            ("uPulse", motion.pulse),
            ("uSettle", 0.07 * (-age / 0.55).exp() * (age * 7.5).sin()),
        ]);
        web.set_pair("uC", [size / 2.0; 2]);
        web.set_pair("uRes", [size; 2]);
        // The point counts match WIRE_STEPS and TAIL_STEPS in web.vert.
        for (kind, mode, points) in [
            (0, glow::LINE_STRIP, 17),
            (1, glow::LINE_STRIP, 13),
            (2, glow::POINTS, 2),
        ] {
            web.set_index("uKind", kind);
            self.links.draw_links(gl, mode, points);
        }
        web.set_index("uKind", 3);
        self.neurons.draw(gl);
        // SAFETY: the context is current.
        unsafe { gl.disable(glow::BLEND) };

        let detail = size / 1080.0;
        let [half, half_between, half_soft] = &targets.half;
        let [quarter, quarter_between, quarter_soft] = &targets.quarter;
        self.copy_into(gl, &targets.light, half);
        self.blur_into(gl, [half, half_between, half_soft], 2.75 * detail);
        self.copy_into(gl, half, quarter);
        self.blur_into(gl, [quarter, quarter_between, quarter_soft], 10.0 * detail);

        targets.picture.draw_into(gl);
        let composite = self.composite.use_on(gl);
        composite.read(0, "uA", &targets.light);
        composite.read(1, "uM", half_soft);
        composite.read(2, "uW", quarter_soft);
        composite.set(&[
            ("uR", radius),
            ("uSC", detail),
            ("uScale", scale),
            ("uHeat", heat),
            ("uBreathe", breathe),
            ("uAmp", speech),
            ("uCore", of(Param::Core) + 1.4 * speech + 2.5 * flash),
            ("uGlitch", of(Param::Glitch)),
            ("uTime", time),
            ("uWakeU", part(frame.since_wake, 0.9)),
            ("uDoneU", part(frame.since_done, 0.9)),
            ("uGain", frame.tint.gain),
        ]);
        composite.set_pair("uRes", [size; 2]);
        composite.set_pair("uC", [size / 2.0; 2]);
        composite.set_pair("uHue", frame.tint.hue);
        self.fill(gl);
    }

    fn copy_into(&self, gl: &glow::Context, from: &Target, to: &Target) {
        to.draw_into(gl);
        self.copy.use_on(gl).read(0, "uT", from);
        self.fill(gl);
    }

    /// Blurs sideways into `between`, then up and down into `to`.
    fn blur_into(&self, gl: &glow::Context, [from, between, to]: [&Target; 3], sigma: f32) {
        let texel = 1.0 / from.size as f32;
        for (source, target, direction) in
            [(from, between, [texel, 0.0]), (between, to, [0.0, texel])]
        {
            target.draw_into(gl);
            let blur = self.blur.use_on(gl);
            blur.read(0, "uT", source);
            blur.set(&[("uSigma", sigma)]);
            blur.set_pair("uDir", direction);
            self.fill(gl);
        }
    }

    /// Runs the program in use for every pixel of the target.
    fn fill(&self, gl: &glow::Context) {
        // SAFETY: the context is current; the shader makes its own three corners.
        unsafe {
            gl.bind_vertex_array(Some(self.nothing));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }

    /// The texture that holds the last frame.
    #[allow(dead_code)] // Only `examples/orbs.rs` asks.
    pub fn picture(&self) -> Option<glow::Texture> {
        self.targets.as_ref().map(|targets| targets.picture.texture)
    }

    /// Frees everything on the graphics card. The picture must not be shown any more.
    pub fn delete(self) {
        let gl = &self.gl;
        for program in [self.grain, self.web, self.copy, self.blur, self.composite] {
            // SAFETY: the context is current, and `self` was the only user.
            unsafe { gl.delete_program(program.id) };
        }
        for mesh in [self.grains, self.dust, self.links, self.neurons] {
            mesh.delete(gl);
        }
        // SAFETY: as above.
        unsafe { gl.delete_vertex_array(self.nothing) };
        if let Some(targets) = self.targets {
            targets.delete(gl);
        }
    }
}

/// Slint draws with the same context and expects it as it left it. This remembers
/// everything the orb changes and puts it back when dropped.
struct SavedState<'a> {
    gl: &'a glow::Context,
    program: Option<glow::Program>,
    array: Option<glow::VertexArray>,
    buffer: Option<glow::Buffer>,
    framebuffer: Option<glow::Framebuffer>,
    viewport: [i32; 4],
    clear: [f32; 4],
    blend: [i32; 4],
    switches: [(u32, bool); 5],
    unit: i32,
    textures: [Option<glow::Texture>; 3],
}

impl<'a> SavedState<'a> {
    fn new(gl: &'a glow::Context) -> Self {
        let mut viewport = [0; 4];
        let mut clear = [0.0; 4];
        // SAFETY: the context is current; this reads its state and switches off what would
        // cut the orb's drawing.
        unsafe {
            gl.get_parameter_i32_slice(glow::VIEWPORT, &mut viewport);
            gl.get_parameter_f32_slice(glow::COLOR_CLEAR_VALUE, &mut clear);
            let unit = gl.get_parameter_i32(glow::ACTIVE_TEXTURE);
            let state = Self {
                gl,
                program: gl.get_parameter_program(glow::CURRENT_PROGRAM),
                array: gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING),
                buffer: gl.get_parameter_buffer(glow::ARRAY_BUFFER_BINDING),
                framebuffer: gl.get_parameter_framebuffer(glow::FRAMEBUFFER_BINDING),
                viewport,
                clear,
                blend: [
                    glow::BLEND_SRC_RGB,
                    glow::BLEND_DST_RGB,
                    glow::BLEND_SRC_ALPHA,
                    glow::BLEND_DST_ALPHA,
                ]
                .map(|name| gl.get_parameter_i32(name)),
                switches: [
                    glow::BLEND,
                    glow::SCISSOR_TEST,
                    glow::STENCIL_TEST,
                    glow::CULL_FACE,
                    glow::DEPTH_TEST,
                ]
                .map(|name| (name, gl.is_enabled(name))),
                unit,
                textures: [0, 1, 2].map(|unit| {
                    gl.active_texture(glow::TEXTURE0 + unit);
                    gl.get_parameter_texture(glow::TEXTURE_BINDING_2D)
                }),
            };
            for (name, _) in state.switches {
                gl.disable(name);
            }
            state
        }
    }
}

impl Drop for SavedState<'_> {
    fn drop(&mut self) {
        let gl = self.gl;
        // SAFETY: the context is still current; these are the values it had.
        unsafe {
            for (unit, texture) in (0..).zip(self.textures) {
                gl.active_texture(glow::TEXTURE0 + unit);
                gl.bind_texture(glow::TEXTURE_2D, texture);
            }
            gl.active_texture(self.unit as u32);
            for (name, on) in self.switches {
                if on {
                    gl.enable(name);
                } else {
                    gl.disable(name);
                }
            }
            let [from, to, from_alpha, to_alpha] = self.blend.map(|value| value as u32);
            gl.blend_func_separate(from, to, from_alpha, to_alpha);
            let [red, green, blue, alpha] = self.clear;
            gl.clear_color(red, green, blue, alpha);
            let [x, y, width, height] = self.viewport;
            gl.bind_framebuffer(glow::FRAMEBUFFER, self.framebuffer);
            gl.viewport(x, y, width, height);
            gl.bind_vertex_array(self.array);
            gl.bind_buffer(glow::ARRAY_BUFFER, self.buffer);
            gl.use_program(self.program);
        }
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * x * (x * (6.0 * x - 15.0) + 10.0)
}

fn grain_values(random: &mut Mulberry, count: usize) -> Vec<f32> {
    let mut values = Vec::with_capacity(count * GRAIN_FLOATS);
    for index in 0..count {
        let [x, y, z] = [random.gauss(), random.gauss(), random.gauss()];
        let length = (x * x + y * y + z * z).sqrt().max(1e-6);
        values.extend([x / length, y / length, z / length]);
        values.push(random.next().powi(3) * 0.1); // Depth under the surface.
        values.push(random.next().powi(2) * 0.9 + 0.1); // Brightness.
        values.push(random.next().powi(3)); // How far it trails behind.
        values.extend([random.next(), random.next()]);
        values.push(if index % 2 == 0 { 1.0 } else { 0.0 }); // Which ring.
        values.extend([random.next(), random.gauss(), random.gauss()]);
    }
    values
}

fn dust_values(random: &mut Mulberry, count: usize) -> Vec<f32> {
    let mut values = Vec::with_capacity(count * GRAIN_FLOATS);
    for _ in 0..count {
        values.push(random.next().sqrt());
        values.push((random.next() * 2.0 - 1.0).acos());
        values.push(random.next() * TAU);
        values.push(if random.next() < 0.5 { -1.0 } else { 1.0 });
        values.extend([random.next(), 0.6 + random.next() * 1.1]);
        values.extend([0.0; GRAIN_FLOATS - 6]);
    }
    values
}
