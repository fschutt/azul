//! The materials drawn by the GPU: the material shader (`shader.glsl`) run
//! over the rect's device pixels into a texture of its own, which the frame
//! then shows like any GL texture image.
//!
//! The CPU draws the same surface (`shade`); the GPU is what makes a
//! material that changes with every frame cheap. Everything the shader
//! samples besides the frame - the material's colourless tile, its mottling,
//! the wallpaper - is uploaded once per GL context and kept as plain texture
//! names; a shape's distance field is uploaded with the frame that needs it.
//! The frames themselves are not kept here: the window remembers each one
//! with what it was drawn from, and drops it with its own GL images.
//!
//! A context whose driver does not compile the shader (or a GLSL version
//! without what it needs) answers [`NotHere`] once and for good, and the
//! caller draws on the CPU.
//!
//! A GL that cannot do what it is asked says nothing: a texture that is not
//! there reads as black, a draw into a target that is not whole leaves it
//! empty. So a frame is an answer ([`MaterialDraw`]), and [`MaterialDraw::Frame`]
//! is given out only after GL reported no error AND a small block of the
//! finished picture was compared with the same block drawn by the CPU's
//! shader. Whatever went wrong, and for whatever reason, a black surface is
//! not a frame.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use azul_core::{
    geom::PhysicalSize,
    gl::{gl, GenericGlContext, GlContextPtr, Texture},
    resources::ImageRef,
};
use azul_css::props::basic::ColorU;

use super::{
    colourless_tile, material_index, metal_of, prepare, shade, with_shader, BevelFollow,
    MaterialParams, MaterialSource, SurfaceScene,
};
use crate::texture::Material;

const FRAGMENT: &str = include_str!("shader.glsl");

/// A full-screen triangle from the vertex id alone: no buffers.
const VERTEX: &str = "#version 150
void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

/// What became of a surface the GPU was asked to draw.
#[derive(Debug)]
#[cfg_attr(not(test), allow(dead_code))] // the caller asks whether, the tests ask why
pub(super) enum MaterialDraw {
    /// The finished picture: drawn whole, and looked at.
    Frame(ImageRef),
    /// This context draws no materials: the CPU does.
    NotHere(NotHere),
    /// It does, and this time it did not, twice: the CPU draws this frame.
    Failed(DrawFault),
}

/// Why a context draws no materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotHere {
    /// No GL a shader compiles on.
    NoGl,
    /// `#version 100` (GLES 2) has no `gl_VertexID`, no `textureLod` in a
    /// fragment shader and no `out` variables.
    OldGlsl,
    /// A side of the surface is nothing, or more than a texture's.
    Size,
    /// The driver does not compile the material shader.
    NoProgram,
    /// It failed [`FAULTS_ALLOWED`] times in a row.
    GivenUp,
}

/// What went wrong with a draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DrawFault {
    /// GL gave no name for a texture or a framebuffer.
    NoName,
    /// A texture did not take its pixels (the GL error).
    Upload(u32),
    /// The frame's texture is no target to draw into (its status).
    Framebuffer(u32),
    /// GL refused something on the way (the GL error).
    Gl(u32),
    /// It was drawn, and what it shows is not the material: the mean colour
    /// of the block looked at, and the CPU's of the same block (RGBA).
    NotTheMaterial { drawn: [u8; 4], wanted: [u8; 4] },
}

/// How many surfaces in a row may fail before a context is asked no more:
/// each one costs two draws on top of the CPU's.
const FAULTS_ALLOWED: u8 = 3;

/// Whether a context draws materials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Program {
    /// The linked program, and an empty vertex array (core profiles draw
    /// nothing without one).
    Linked { program: u32, vertex_array: u32 },
    /// It does not compile here.
    DoesNotCompile,
    /// It failed too often in a row.
    GivenUp,
}

/// What one GL context keeps for the materials.
struct ContextState {
    /// The context this state belongs to. Weak: it does not keep a closed
    /// window's context alive, and while it exists no other context can be
    /// made at the same address, so a state is never taken for another
    /// context's.
    context: Weak<GenericGlContext>,
    /// The program that draws them.
    program: Program,
    /// The textures it samples.
    kept: KeptTextures,
    /// The surfaces that failed since the last one that did not.
    faults_in_a_row: u8,
    /// Whether the first fault was reported.
    said: bool,
}

/// The textures of a context the shader samples again and again, by name (0 =
/// not uploaded yet). A name is asked for before each use: whoever deletes a
/// texture by a wrong number costs one more upload, not the material.
#[derive(Default)]
struct KeptTextures {
    /// Each material's colourless tile and its mottling.
    tiles: [u32; 4],
    macros: [u32; 4],
    /// A one-pixel texture bound where a sampler has nothing to read.
    blank: u32,
    /// The wallpaper uploaded last: its id and texture.
    wallpaper: Option<(u64, u32)>,
}

/// What a renderer keeps for the GPU: the state of each GL context it has
/// drawn in. The objects of a GL context are its own, so each context has a
/// state of its own. The contexts are bound to the thread that made them, and
/// so is this: it lives in the renderer's handle, which stays on the window's
/// thread (the worker thread draws on the CPU and never reaches it).
#[derive(Default)]
pub(super) struct GpuStates {
    states: RefCell<Vec<ContextState>>,
}

/// The surface to draw.
#[derive(Clone, Copy)]
pub(super) struct Surface<'a> {
    pub(super) material: Material,
    /// Device px.
    pub(super) size: [u32; 2],
    pub(super) dpr: f32,
    pub(super) params: &'a MaterialParams,
    pub(super) scene: &'a SurfaceScene,
}

impl GpuStates {
    /// `surface` drawn by the GPU of `gl_ptr` as a GL texture image. The CPU's
    /// shader draws the block the frame is compared with, its grain from
    /// `grain`.
    pub(super) fn render(
        &self,
        gl_ptr: &GlContextPtr,
        grain: &shade::GrainCache,
        surface: Surface<'_>,
    ) -> MaterialDraw {
        let [width, height] = surface.size;
        if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
            return MaterialDraw::NotHere(NotHere::Size);
        }
        let version = gl_ptr.get_usable_glsl_version();
        let version = match glsl_version(gl_ptr, version.as_str()) {
            Ok(version) => version,
            Err(why) => return MaterialDraw::NotHere(why),
        };
        let gl: Rc<GenericGlContext> = gl_ptr.get().clone();
        // Before anything is compiled, uploaded or bound: what the frame path
        // had set up is put back after the draw.
        let saved = SavedGlState::save(&gl, version);
        let answer = {
            let mut states = self.states.borrow_mut();
            let index = state_index(&mut states, &gl, version);
            states[index].render(gl_ptr, &gl, grain, surface)
        };
        saved.restore(&gl);
        answer
    }

    /// Whether the material shader compiles and links on `gl_ptr`'s context
    /// (tests ask, to know the GPU path is the one being compared).
    pub(super) fn shader_compiles(&self, gl_ptr: &GlContextPtr) -> bool {
        let version = gl_ptr.get_usable_glsl_version();
        let Ok(version) = glsl_version(gl_ptr, version.as_str()) else {
            return false;
        };
        let gl = gl_ptr.get().clone();
        // Linking the program binds things.
        let saved = SavedGlState::save(&gl, version);
        let compiles = {
            let mut states = self.states.borrow_mut();
            let index = state_index(&mut states, &gl, version);
            match states[index].program {
                Program::Linked { .. } => true,
                Program::DoesNotCompile | Program::GivenUp => false,
            }
        };
        saved.restore(&gl);
        compiles
    }
}

/// The GLSL version the material shader is compiled at on `gl_ptr`, from the
/// one its context said it can use.
fn glsl_version<'a>(gl_ptr: &GlContextPtr, usable: &'a str) -> Result<&'a str, NotHere> {
    if !gl_ptr.is_gl_usable() {
        return Err(NotHere::NoGl);
    }
    match usable.trim() {
        "" => Err(NotHere::NoGl),
        "100" => Err(NotHere::OldGlsl),
        version => Ok(version),
    }
}

/// The index of `gl`'s state, made now if it has none; states of contexts
/// that are gone are dropped first (their GL objects went with them).
fn state_index(states: &mut Vec<ContextState>, gl: &Rc<GenericGlContext>, version: &str) -> usize {
    states.retain(|s| s.context.strong_count() > 0);
    if let Some(i) = states
        .iter()
        .position(|s| s.context.upgrade().is_some_and(|c| Rc::ptr_eq(&c, gl)))
    {
        return i;
    }
    states.push(ContextState::new(gl, version));
    states.len() - 1
}

/// `src` with its first line swapped for `#version <version>`.
fn with_version(src: &str, version: &str) -> Vec<u8> {
    let body = src.split_once('\n').map_or("", |(_, rest)| rest);
    format!("#version {version}\n{body}").into_bytes()
}

fn compile(gl: &GenericGlContext, kind: u32, src: &[u8]) -> Result<u32, String> {
    let shader = gl.create_shader(kind);
    gl.shader_source(shader, &[src]);
    gl.compile_shader(shader);
    let mut status = [0_i32];
    // SAFETY: one int is what COMPILE_STATUS writes.
    unsafe { gl.get_shader_iv(shader, gl::COMPILE_STATUS, &mut status) };
    if status[0] == gl::TRUE as i32 {
        Ok(shader)
    } else {
        let log = gl.get_shader_info_log(shader);
        gl.delete_shader(shader);
        Err(log)
    }
}

fn link(gl: &GenericGlContext, version: &str) -> Result<u32, String> {
    let vs = compile(gl, gl::VERTEX_SHADER, &with_version(VERTEX, version))?;
    let fs = match compile(gl, gl::FRAGMENT_SHADER, &with_version(FRAGMENT, version)) {
        Ok(fs) => fs,
        Err(e) => {
            gl.delete_shader(vs);
            return Err(e);
        }
    };
    let program = gl.create_program();
    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    gl.delete_shader(vs);
    gl.delete_shader(fs);
    let mut status = [0_i32];
    // SAFETY: one int is what LINK_STATUS writes.
    unsafe { gl.get_program_iv(program, gl::LINK_STATUS, &mut status) };
    if status[0] == gl::TRUE as i32 {
        Ok(program)
    } else {
        let log = gl.get_program_info_log(program);
        gl.delete_program(program);
        Err(log)
    }
}

/// The shader's number for `material` (`surf` in shader.glsl: 0 leather,
/// 1 aluminium, 2 denim, else vellum) - not the tile tables' index, which
/// orders denim before aluminium.
const fn shader_material(material: Material) -> i32 {
    match material {
        Material::Leather => 0,
        Material::Aluminium => 1,
        Material::BlueJeans => 2,
        Material::Vellum => 3,
    }
}

/// A texture of `rgba` bytes (`width` x `height`, rows from the top).
fn upload(
    gl: &GenericGlContext,
    width: usize,
    height: usize,
    rgba: &[u8],
    repeat: bool,
    mips: bool,
) -> Result<u32, DrawFault> {
    if width == 0 || height == 0 || rgba.len() != width * height * 4 {
        return Err(DrawFault::Upload(gl::INVALID_VALUE));
    }
    let id = gl.gen_textures(1).first().copied().unwrap_or(0);
    if id == 0 {
        return Err(DrawFault::NoName);
    }
    gl.bind_texture(gl::TEXTURE_2D, id);
    gl.tex_image_2d(
        gl::TEXTURE_2D,
        0,
        gl::RGBA as i32,
        width as i32,
        height as i32,
        0,
        gl::RGBA,
        gl::UNSIGNED_BYTE,
        Some(rgba),
    );
    let wrap = if repeat { gl::REPEAT } else { gl::CLAMP_TO_EDGE };
    gl.tex_parameter_i(gl::TEXTURE_2D, gl::TEXTURE_WRAP_S, wrap as i32);
    gl.tex_parameter_i(gl::TEXTURE_2D, gl::TEXTURE_WRAP_T, wrap as i32);
    gl.tex_parameter_i(gl::TEXTURE_2D, gl::TEXTURE_MAG_FILTER, gl::LINEAR as i32);
    if mips {
        gl.generate_mipmap(gl::TEXTURE_2D);
        gl.tex_parameter_i(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR_MIPMAP_LINEAR as i32);
    } else {
        gl.tex_parameter_i(gl::TEXTURE_2D, gl::TEXTURE_MIN_FILTER, gl::LINEAR as i32);
    }
    match gl.get_error() {
        gl::NO_ERROR => Ok(id),
        error => {
            // A texture without pixels reads as black: it is not kept.
            gl.delete_textures(&[id]);
            Err(DrawFault::Upload(error))
        }
    }
}

/// Whether `name` is a texture of the current context still.
fn is_there(gl: &GenericGlContext, name: u32) -> bool {
    name != 0 && gl.is_texture(name) != 0
}

/// GL keeps an error until somebody asks: the ones of an app's canvas or of
/// the renderer are not this draw's. (A context that is lost answers one for
/// ever: the asks are counted.)
fn forget_old_errors(gl: &GenericGlContext) {
    for _ in 0..32 {
        if gl.get_error() == gl::NO_ERROR {
            return;
        }
    }
}

/// The texture units the material shader samples: its tile, its mottling, a
/// shape's distance field and the wallpaper.
const SAMPLER_UNITS: usize = 4;

/// The switches a draw or an upload depends on. All of them are off for the
/// draw: it writes every pixel of its picture as the shader says.
const SWITCHES: [u32; 6] = [
    gl::BLEND,
    gl::SCISSOR_TEST,
    gl::DEPTH_TEST,
    gl::STENCIL_TEST,
    gl::CULL_FACE,
    gl::RASTERIZER_DISCARD,
];

/// How pixels go to a texture and come back, and what the uploads and the look
/// at the finished picture need: rows one after another, nothing skipped.
const PIXEL_STORE: [(u32, i32); 8] = [
    (gl::UNPACK_ALIGNMENT, 1),
    (gl::UNPACK_ROW_LENGTH, 0),
    (gl::UNPACK_SKIP_ROWS, 0),
    (gl::UNPACK_SKIP_PIXELS, 0),
    (gl::PACK_ALIGNMENT, 1),
    (gl::PACK_ROW_LENGTH, 0),
    (gl::PACK_SKIP_ROWS, 0),
    (gl::PACK_SKIP_PIXELS, 0),
];

/// The context's state a material draw changes, saved before it and put back
/// after. The draw runs in the middle of the GL frame path - after an app's
/// canvas callbacks, before `WebRender` - and each of them finds the state it
/// left, and none of it reaches the draw: a buffer left bound for uploads
/// turns the next texture's pixels into an offset, a colour mask left closed
/// draws nothing.
struct SavedGlState {
    /// The framebuffers drawn into and read from.
    draw_framebuffer: i32,
    read_framebuffer: i32,
    /// The program in use.
    program: i32,
    /// The vertex array bound.
    vertex_array: i32,
    /// The viewport: x, y, width, height.
    viewport: [i32; 4],
    /// The active texture unit (`GL_TEXTURE0 + n`).
    active_texture: i32,
    /// The 2D texture bound to each unit the shader samples.
    textures: [i32; SAMPLER_UNITS],
    /// Which of [`SWITCHES`] are on.
    switches: [bool; SWITCHES.len()],
    /// Whether what is drawn is turned into sRGB: desktop GL has a switch for
    /// it, `None` where it has none.
    srgb: Option<bool>,
    /// Which channels a draw writes.
    colour_mask: [u8; 4],
    /// The buffers pixels are read from and written to instead of memory.
    unpack_buffer: i32,
    pack_buffer: i32,
    /// The values of [`PIXEL_STORE`].
    pixel_store: [i32; PIXEL_STORE.len()],
}

impl SavedGlState {
    /// What the context has now; after it, it is what a material draw needs.
    fn save(gl: &GenericGlContext, version: &str) -> Self {
        let one = |name: u32| {
            let mut value = [0_i32];
            // SAFETY: each query writes one int.
            unsafe { gl.get_integer_v(name, &mut value) };
            value[0]
        };
        let mut viewport = [0_i32; 4];
        // SAFETY: the viewport is four ints.
        unsafe { gl.get_integer_v(gl::VIEWPORT, &mut viewport) };
        let mut colour_mask = [1_u8; 4];
        // SAFETY: the colour mask is four booleans.
        unsafe { gl.get_boolean_v(gl::COLOR_WRITEMASK, &mut colour_mask) };
        let active_texture = one(gl::ACTIVE_TEXTURE);
        let mut textures = [0_i32; SAMPLER_UNITS];
        for (unit, bound) in textures.iter_mut().enumerate() {
            gl.active_texture(gl::TEXTURE0 + unit as u32);
            *bound = one(gl::TEXTURE_BINDING_2D);
        }
        gl.active_texture(active_texture as u32);
        // "300 es": GL ES has no such switch.
        let has_srgb_switch = !version.ends_with("es");
        let saved = Self {
            draw_framebuffer: one(gl::DRAW_FRAMEBUFFER_BINDING),
            read_framebuffer: one(gl::READ_FRAMEBUFFER_BINDING),
            program: one(gl::CURRENT_PROGRAM),
            vertex_array: one(gl::VERTEX_ARRAY_BINDING),
            viewport,
            active_texture,
            textures,
            switches: SWITCHES.map(|switch| gl.is_enabled(switch) != 0),
            srgb: has_srgb_switch.then(|| gl.is_enabled(gl::FRAMEBUFFER_SRGB) != 0),
            colour_mask,
            unpack_buffer: one(gl::PIXEL_UNPACK_BUFFER_BINDING),
            pack_buffer: one(gl::PIXEL_PACK_BUFFER_BINDING),
            pixel_store: PIXEL_STORE.map(|(name, _)| one(name)),
        };
        for switch in SWITCHES {
            gl.disable(switch);
        }
        if has_srgb_switch {
            gl.disable(gl::FRAMEBUFFER_SRGB);
        }
        gl.color_mask(true, true, true, true);
        gl.bind_buffer(gl::PIXEL_UNPACK_BUFFER, 0);
        gl.bind_buffer(gl::PIXEL_PACK_BUFFER, 0);
        for (name, value) in PIXEL_STORE {
            gl.pixel_store_i(name, value);
        }
        saved
    }

    fn restore(&self, gl: &GenericGlContext) {
        let switch = |name: u32, on: bool| {
            if on {
                gl.enable(name);
            } else {
                gl.disable(name);
            }
        };
        for (name, on) in SWITCHES.into_iter().zip(self.switches) {
            switch(name, on);
        }
        if let Some(on) = self.srgb {
            switch(gl::FRAMEBUFFER_SRGB, on);
        }
        let [r, g, b, a] = self.colour_mask.map(|written| written != 0);
        gl.color_mask(r, g, b, a);
        gl.bind_buffer(gl::PIXEL_UNPACK_BUFFER, self.unpack_buffer as u32);
        gl.bind_buffer(gl::PIXEL_PACK_BUFFER, self.pack_buffer as u32);
        for ((name, _), value) in PIXEL_STORE.into_iter().zip(self.pixel_store) {
            gl.pixel_store_i(name, value);
        }
        for (unit, &bound) in self.textures.iter().enumerate() {
            gl.active_texture(gl::TEXTURE0 + unit as u32);
            gl.bind_texture(gl::TEXTURE_2D, bound as u32);
        }
        gl.active_texture(self.active_texture as u32);
        gl.bind_framebuffer(gl::DRAW_FRAMEBUFFER, self.draw_framebuffer as u32);
        gl.bind_framebuffer(gl::READ_FRAMEBUFFER, self.read_framebuffer as u32);
        gl.use_program(self.program as u32);
        gl.bind_vertex_array(self.vertex_array as u32);
        gl.viewport(self.viewport[0], self.viewport[1], self.viewport[2], self.viewport[3]);
    }
}

/// The part of a surface that is looked at: a few pixels, device px from its
/// top-left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Block {
    at: [usize; 2],
    size: [usize; 2],
}

impl Block {
    /// A side of the block, device px.
    const SIDE: usize = 8;

    /// The block around `share` (0..1 of the width and the height) of a
    /// surface of `size` whose top-left lies at `origin` in the window. It lies
    /// inside one tile of the grain where the surface has the room, so the CPU
    /// has one tile to compute for it.
    fn around(share: [f32; 2], size: [usize; 2], origin: [i32; 2]) -> Self {
        let mut block = Self {
            at: [0; 2],
            size: [0; 2],
        };
        for axis in 0..2 {
            let side = Self::SIDE.min(size[axis]);
            let tile = shade::TILE as i64;
            let wanted = (size[axis] as f32 * share[axis]) as i64;
            let in_window = i64::from(origin[axis]) + wanted;
            let middle_of_tile = wanted - in_window.rem_euclid(tile) + (tile - side as i64) / 2;
            block.at[axis] = middle_of_tile.clamp(0, (size[axis] - side) as i64) as usize;
            block.size[axis] = side;
        }
        block
    }
}

/// Where a surface is looked at: the middle, or the first of the others that
/// is not cut away by its shape or its corners.
const LOOKED_AT: [[f32; 2]; 5] = [[0.5, 0.5], [0.25, 0.5], [0.75, 0.5], [0.5, 0.25], [0.5, 0.75]];

/// The mean colour of RGBA pixels.
fn mean(pixels: &[u8]) -> [u8; 4] {
    let mut sum = [0_usize; 4];
    for pixel in pixels.chunks_exact(4) {
        for (total, value) in sum.iter_mut().zip(pixel) {
            *total += usize::from(*value);
        }
    }
    let count = (pixels.len() / 4).max(1);
    sum.map(|total| (total / count) as u8)
}

/// Whether a block with the mean colour `drawn` is the material whose block has
/// the mean colour `wanted`.
///
/// The two shaders agree to a few levels. What is told apart here is a picture
/// that was not drawn, or was drawn from textures that are not there: it is
/// black, or empty. So a matte surface may differ by a third of its brightness
/// and four levels (a dark leather is dark, and black is still not it), a
/// metal, whose reflection the two sample differently, by more.
fn is_the_material(drawn: [u8; 4], wanted: [u8; 4], metal: bool) -> bool {
    if drawn[3].abs_diff(wanted[3]) > 8 {
        return false;
    }
    let brightness = |c: [u8; 4]| (f32::from(c[0]) + f32::from(c[1]) + f32::from(c[2])) / 3.0;
    let (drawn, wanted) = (brightness(drawn), brightness(wanted));
    let allowed = if metal {
        4.0 + wanted * 0.6
    } else {
        4.0 + wanted * 0.35
    };
    (drawn - wanted).abs() <= allowed
}

impl ContextState {
    fn new(gl: &Rc<GenericGlContext>, version: &str) -> Self {
        let program = match link(gl, version) {
            Ok(program) => Program::Linked {
                program,
                vertex_array: gl.gen_vertex_arrays(1).first().copied().unwrap_or(0),
            },
            Err(log) => {
                eprintln!(
                    "azul: the material shader does not compile on this GPU (GLSL {version}); \
                     materials are drawn on the CPU: {log}"
                );
                Program::DoesNotCompile
            }
        };
        Self {
            context: Rc::downgrade(gl),
            program,
            kept: KeptTextures::default(),
            faults_in_a_row: 0,
            said: false,
        }
    }

    /// `surface` drawn, and drawn once more from textures uploaded anew if the
    /// first picture is not the material.
    fn render(
        &mut self,
        gl_ptr: &GlContextPtr,
        gl: &GenericGlContext,
        grain: &shade::GrainCache,
        surface: Surface<'_>,
    ) -> MaterialDraw {
        let (program, vertex_array) = match self.program {
            Program::Linked {
                program,
                vertex_array,
            } => (program, vertex_array),
            Program::DoesNotCompile => return MaterialDraw::NotHere(NotHere::NoProgram),
            Program::GivenUp => return MaterialDraw::NotHere(NotHere::GivenUp),
        };
        let attempt = |kept: &mut KeptTextures| {
            forget_old_errors(gl);
            kept.draw(gl_ptr, gl, [program, vertex_array], grain, surface)
        };
        let first = match attempt(&mut self.kept) {
            Ok(frame) => {
                self.faults_in_a_row = 0;
                return MaterialDraw::Frame(frame);
            }
            Err(fault) => fault,
        };
        self.kept.delete(gl);
        let second = attempt(&mut self.kept);
        if !self.said {
            self.said = true;
            let then = match &second {
                Ok(_) => "drawn anew, it is right",
                Err(_) => "the CPU draws it",
            };
            eprintln!(
                "azul: a {:?} surface of {} x {} came out wrong on the GPU ({first:?}); {then}",
                surface.material, surface.size[0], surface.size[1],
            );
        }
        match second {
            Ok(frame) => {
                self.faults_in_a_row = 0;
                MaterialDraw::Frame(frame)
            }
            Err(fault) => {
                self.kept.delete(gl);
                self.faults_in_a_row += 1;
                if self.faults_in_a_row >= FAULTS_ALLOWED {
                    self.program = Program::GivenUp;
                }
                MaterialDraw::Failed(fault)
            }
        }
    }
}

impl KeptTextures {
    /// Delete every texture kept here: the next draw uploads what it needs.
    fn delete(&mut self, gl: &GenericGlContext) {
        let kept = core::mem::take(self);
        let names: Vec<u32> = kept
            .tiles
            .into_iter()
            .chain(kept.macros)
            .chain([kept.blank])
            .chain(kept.wallpaper.map(|(_, name)| name))
            .filter(|name| is_there(gl, *name))
            .collect();
        if !names.is_empty() {
            gl.delete_textures(&names);
        }
    }

    /// The one-pixel texture for a sampler with nothing to read.
    fn blank_texture(&mut self, gl: &GenericGlContext) -> Result<u32, DrawFault> {
        if !is_there(gl, self.blank) {
            self.blank = 0;
            self.blank = upload(gl, 1, 1, &[128, 128, 128, 255], true, false)?;
        }
        Ok(self.blank)
    }

    /// The material's tile and mottling textures, uploaded on first use, and
    /// the mottling's period (0 = none).
    fn tile_textures(
        &mut self,
        gl: &GenericGlContext,
        material: Material,
    ) -> Result<(u32, u32, f32), DrawFault> {
        let blank = self.blank_texture(gl)?;
        let i = material_index(material);
        let Some(tile) = colourless_tile(material) else {
            return Ok((blank, blank, 0.0));
        };
        if !is_there(gl, self.tiles[i]) {
            self.tiles[i] = 0;
            let bytes: Vec<u8> = tile.rgba.iter().flatten().copied().collect();
            self.tiles[i] = upload(gl, tile.side, tile.side, &bytes, true, false)?;
        }
        if tile.macro_side == 0 {
            return Ok((self.tiles[i], blank, 0.0));
        }
        if !is_there(gl, self.macros[i]) {
            self.macros[i] = 0;
            let bytes: Vec<u8> = tile.macro_q.iter().flat_map(|&q| [q, q, q, 255]).collect();
            self.macros[i] = upload(gl, tile.macro_side, tile.macro_side, &bytes, true, false)?;
        }
        Ok((self.tiles[i], self.macros[i], tile.macro_period))
    }

    /// The wallpaper `w` as a mipmapped texture (the last one is kept).
    fn wallpaper_texture(
        &mut self,
        gl: &GenericGlContext,
        w: &crate::texture::environment::Wallpaper,
    ) -> Result<u32, DrawFault> {
        if let Some((id, tex)) = self.wallpaper.take() {
            if is_there(gl, tex) {
                if id == w.id {
                    self.wallpaper = Some((id, tex));
                    return Ok(tex);
                }
                gl.delete_textures(&[tex]);
            }
        }
        let tex = upload(gl, w.base_size[0], w.base_size[1], &w.base_rgba, false, true)?;
        self.wallpaper = Some((w.id, tex));
        Ok(tex)
    }

    /// One picture of `surface`, from an empty texture to the look at the
    /// finished one. The caller saved the context's state and puts it back.
    #[allow(clippy::too_many_lines)] // one uniform a line
    fn draw(
        &mut self,
        gl_ptr: &GlContextPtr,
        gl: &GenericGlContext,
        [program, vertex_array]: [u32; 2],
        grain: &shade::GrainCache,
        surface: Surface<'_>,
    ) -> Result<ImageRef, DrawFault> {
        let Surface {
            material,
            size: [width, height],
            dpr,
            params,
            scene,
        } = surface;
        let u = prepare(material, [width, height], dpr, params, scene);
        let blank = self.blank_texture(gl)?;
        let (tile_tex, macro_tex, macro_period) = self.tile_textures(gl, material)?;
        let source = match params.source {
            MaterialSource::Tile if colourless_tile(material).is_some() => 0,
            MaterialSource::Smooth => 2,
            _ => 1,
        };
        let shape = if params.bevel.follow == BevelFollow::Shape {
            scene.shape.as_deref()
        } else {
            None
        };
        let wallpaper = scene.environment.wallpaper_at(scene.desktop_origin).cloned();
        let env_tex = match wallpaper.as_ref() {
            Some(w) => Some(self.wallpaper_texture(gl, w)?),
            None => None,
        };

        // (A handle that goes unused puts its texture down with the context.)
        let texture = Texture::allocate_rgba8(
            gl_ptr.clone(),
            PhysicalSize { width, height },
            ColorU::TRANSPARENT,
        );
        if texture.texture_id == 0 {
            return Err(DrawFault::NoName);
        }
        match gl.get_error() {
            gl::NO_ERROR => {}
            error => return Err(DrawFault::Upload(error)),
        }
        // Only this frame's: deleted below, whatever comes of the draw.
        let shape_tex = match shape {
            Some(f) => {
                let bytes: Vec<u8> = f.data.iter().flat_map(|&q| [q, q, q, 255]).collect();
                Some(upload(gl, f.width, f.height, &bytes, false, false)?)
            }
            None => None,
        };

        let fbo = gl.gen_framebuffers(1).first().copied().unwrap_or(0);
        let status = if fbo == 0 {
            Err(DrawFault::NoName)
        } else {
            gl.bind_framebuffer(gl::FRAMEBUFFER, fbo);
            gl.framebuffer_texture_2d(
                gl::FRAMEBUFFER,
                gl::COLOR_ATTACHMENT0,
                gl::TEXTURE_2D,
                texture.texture_id,
                0,
            );
            match gl.check_frame_buffer_status(gl::FRAMEBUFFER) {
                gl::FRAMEBUFFER_COMPLETE => Ok(()),
                status => Err(DrawFault::Framebuffer(status)),
            }
        };
        if status.is_ok() {
            gl.viewport(0, 0, width as i32, height as i32);
            gl.use_program(program);
            gl.bind_vertex_array(vertex_array);
            let p = program;
            let loc = |name: &str| gl.get_uniform_location(p, name);
            let f1 = |name: &str, v: f32| gl.uniform_1f(loc(name), v);
            let f2 = |name: &str, v: [f32; 2]| gl.uniform_2f(loc(name), v[0], v[1]);
            let f3 = |name: &str, v: [f32; 3]| gl.uniform_3f(loc(name), v[0], v[1], v[2]);
            let f4 = |name: &str, v: [f32; 4]| gl.uniform_4f(loc(name), v[0], v[1], v[2], v[3]);
            let i1 = |name: &str, v: i32| gl.uniform_1i(loc(name), v);
            f2("uSize", [width as f32, height as f32]);
            f1("uDpr", u.dpr);
            f2("uOriginPx", [u.origin_px[0] as f32, u.origin_px[1] as f32]);
            f4("uRadii", params.radii);
            i1("uShape", i32::from(shape.is_some()));
            f1("uShapeRange", shape.map_or(1.0, super::ShapeField::range));
            f4("uBevel", u.bevel);
            i1("uMat", shader_material(material));
            i1("uSource", source);
            f1("uTileNormal", if material == Material::Leather { 1.0 } else { 0.0 });
            f1("uMacroPeriod", macro_period);
            f3("uTint", params.tint);
            f2("uRough", params.roughness);
            f1("uRelief", u.relief);
            f1("uVariation", params.variation);
            f1("uMetal", u.metal);
            f1("uAniso", if u.aniso { 1.0 } else { 0.0 });
            f1("uScale", params.scale.max(0.01));
            f3("uL", u.sun);
            f3("uLightColor", u.light_color);
            f1("uAmbient", scene.ambient);
            f4("uEnvRect", u.env_rect);
            f3("uEnvFlat", scene.environment.flat_colour());
            f1("uEnvMode", if env_tex.is_some() { 1.0 } else { 0.0 });
            f1("uGrain", params.grain);
            f2("uCushion", u.cushion);
            f2("uPillow", u.pillow);
            f1("uPillowFoot", u.pillow_foot);
            f4("uGlow", u.glow);
            f4("uShine", u.shine);
            f1("uShineK", u.shine_k);
            i1("uLightMode", i32::from(u.point.is_some()));
            f3("uLightPos", u.point.unwrap_or([0.0, 0.0, 1.0]));
            f2("uDesktopOrigin", scene.desktop_origin);
            let samplers = [
                ("uTile", tile_tex),
                ("uMacro", macro_tex),
                ("uShapeTex", shape_tex.unwrap_or(blank)),
                ("uEnv", env_tex.unwrap_or(blank)),
            ];
            for (unit, &(name, tex)) in samplers.iter().enumerate() {
                gl.active_texture(gl::TEXTURE0 + unit as u32);
                gl.bind_texture(gl::TEXTURE_2D, tex);
                i1(name, unit as i32);
            }
            gl.draw_arrays(gl::TRIANGLES, 0, 3);
        }
        let drawn = status.and_then(|()| match gl.get_error() {
            gl::NO_ERROR => look_at_the_picture(gl, grain, surface, u.origin_px),
            error => Err(DrawFault::Gl(error)),
        });

        // The frame's framebuffer is unbound before it goes: the caller puts
        // back the one the frame path had bound.
        gl.bind_framebuffer(gl::FRAMEBUFFER, 0);
        if fbo != 0 {
            gl.delete_framebuffers(&[fbo]);
        }
        if let Some(tex) = shape_tex {
            gl.delete_textures(&[tex]);
        }
        drawn.map(|()| ImageRef::new_gltexture(texture))
    }
}

/// Compare a block of the picture in the bound framebuffer with the one the
/// CPU's shader draws for `surface` there ([`is_the_material`]).
///
/// The picture is read back, which waits for the GPU: for one small draw, when
/// something the material is drawn from has changed.
fn look_at_the_picture(
    gl: &GenericGlContext,
    grain: &shade::GrainCache,
    surface: Surface<'_>,
    origin_px: [i32; 2],
) -> Result<(), DrawFault> {
    let size = surface.size.map(|side| side as usize);
    let (block, wanted) = with_shader(
        grain,
        surface.material,
        surface.size,
        surface.dpr,
        surface.params,
        surface.scene,
        |shader| {
            let looked_at = LOOKED_AT.map(|share| Block::around(share, size, origin_px));
            for block in looked_at {
                let wanted = shader.block(block.at, block.size);
                if mean(&wanted)[3] >= 250 {
                    return (block, wanted);
                }
            }
            let [middle, ..] = looked_at;
            (middle, shader.block(middle.at, middle.size))
        },
    );
    let mut drawn = vec![0_u8; block.size[0] * block.size[1] * 4];
    gl.read_pixels_into_buffer(
        block.at[0] as i32,
        block.at[1] as i32,
        block.size[0] as i32,
        block.size[1] as i32,
        gl::RGBA,
        gl::UNSIGNED_BYTE,
        &mut drawn,
    );
    match gl.get_error() {
        gl::NO_ERROR => {}
        error => return Err(DrawFault::Gl(error)),
    }
    let (drawn, wanted) = (mean(&drawn), mean(&wanted));
    let (metal, _) = metal_of(surface.material);
    if is_the_material(drawn, wanted, metal > 0.0) {
        Ok(())
    } else {
        Err(DrawFault::NotTheMaterial { drawn, wanted })
    }
}

#[cfg(test)]
#[path = "gpu_test.rs"]
mod gpu_test;
