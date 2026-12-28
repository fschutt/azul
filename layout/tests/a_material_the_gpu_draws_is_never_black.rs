//! A material on the GPU is shown whole or not at all: whatever state the
//! context is in, whichever texture went, whatever the driver refuses, the
//! window shows the leather - the GPU's, or the CPU's in its place.
//!
//! No server here has a GPU, so the driver is a small GL made of plain
//! functions. It keeps textures, bindings and switches the way GL says, and its
//! "shader" draws the picture the CPU's shader draws of the same surface - if
//! everything the real one reads is there. What the real one does when it is
//! not, it does too: it says nothing and draws black, or nothing.
//!
//! (The real shader is compared with the CPU's pixel by pixel on a Mac:
//! `material_gpu_tests` in `azul-dll`.)

use core::ffi::c_void;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use azul_core::{
    dom::{Dom, DomId},
    geom::LogicalSize,
    gl::{gl, GenericGlContext, GlContextPtr, OptionGlContextPtr},
    resources::{DecodedImage, ImageRef, RendererResources},
    styled_dom::StyledDom,
    window::RendererType,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks, solver3::display_list::DisplayListItem,
    window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// A leather that the shader computes, without textures. `--azul-material-shine: 0` turns off the light, because a
/// window without a GPU draws all materials without it: this way, the pictures of both windows can be compared.
const LEATHER: &str = "width: 200px; height: 60px; background: builtin(leather); --azul-material-shine: 0;";
/// A leather drawn from its tile: from two textures.
const TILED: &str = "width: 200px; height: 60px; background: builtin(leather); --azul-material-shine: 0; \
                     --azul-material-source: tile;";

// -- The driver ---------------------------------------------------------------------------------

/// A texture's pixels, as far as this GL knows them.
#[derive(Clone, PartialEq)]
enum Pixels {
    /// A name nobody gave pixels to.
    None,
    /// Pixels somebody sent, whole.
    Sent,
    /// Pixels sent with the rows somewhere else than they are.
    Torn,
    /// A target: what was drawn into it.
    Drawn { size: [usize; 2], rgba: Vec<u8> },
}

/// What the driver does wrong of its own.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Trouble {
    Nothing,
    /// Every texture is refused its memory.
    OutOfMemory,
    /// Every draw is black, and no error says so.
    DrawsBlack,
}

struct Driver {
    names: u32,
    error: u32,
    textures: BTreeMap<u32, Pixels>,
    units: BTreeMap<u32, u32>,
    active: u32,
    targets: BTreeMap<u32, u32>,
    draw_framebuffer: u32,
    read_framebuffer: u32,
    program: u32,
    vertex_array: u32,
    viewport: [i32; 4],
    on: BTreeSet<u32>,
    colour_mask: [u8; 4],
    unpack_buffer: u32,
    pack_buffer: u32,
    pixel_store: BTreeMap<u32, i32>,
    uniforms: Vec<String>,
    samplers: BTreeMap<String, u32>,
    /// What the shader draws when it finds what it reads.
    picture: Vec<u8>,
    trouble: Trouble,
    /// The longest side of a texture.
    longest_side: i32,
    uploads: usize,
    draws: usize,
}

impl Driver {
    fn new() -> Self {
        Self {
            names: 100,
            error: 0,
            textures: BTreeMap::new(),
            units: BTreeMap::new(),
            active: 0,
            targets: BTreeMap::new(),
            draw_framebuffer: 0,
            read_framebuffer: 0,
            program: 0,
            vertex_array: 0,
            viewport: [0, 0, 1, 1],
            on: BTreeSet::new(),
            colour_mask: [1; 4],
            unpack_buffer: 0,
            pack_buffer: 0,
            pixel_store: BTreeMap::from([(gl::UNPACK_ALIGNMENT, 4), (gl::PACK_ALIGNMENT, 4)]),
            uniforms: Vec::new(),
            samplers: BTreeMap::new(),
            picture: Vec::new(),
            trouble: Trouble::Nothing,
            longest_side: 16_384,
            uploads: 0,
            draws: 0,
        }
    }

    fn bound(&self) -> u32 {
        self.units.get(&self.active).copied().unwrap_or(0)
    }

    fn sampled(&self, sampler: &str) -> Pixels {
        let unit = self.samplers.get(sampler).copied().unwrap_or(0);
        let name = self.units.get(&unit).copied().unwrap_or(0);
        self.textures.get(&name).cloned().unwrap_or(Pixels::None)
    }

    /// The state a renderer has between two frames: everything the draw does
    /// not want is set.
    fn state(
        &self,
    ) -> (
        Vec<u32>,
        [i32; 4],
        BTreeSet<u32>,
        [u8; 4],
        BTreeMap<u32, i32>,
    ) {
        let units = (0..8).map(|unit| self.units.get(&unit).copied().unwrap_or(0));
        let names = units
            .chain([
                self.active,
                self.draw_framebuffer,
                self.read_framebuffer,
                self.program,
                self.vertex_array,
                self.unpack_buffer,
                self.pack_buffer,
            ])
            .collect();
        let store = self
            .pixel_store
            .iter()
            .filter(|(_, value)| **value != 0)
            .map(|(name, value)| (*name, *value))
            .collect();
        (
            names,
            self.viewport,
            self.on.clone(),
            self.colour_mask,
            store,
        )
    }
}

std::thread_local! {
    static DRIVER: RefCell<Driver> = RefCell::new(Driver::new());
}

fn with<R>(f: impl FnOnce(&mut Driver) -> R) -> R {
    DRIVER.with(|driver| f(&mut driver.borrow_mut()))
}

extern "system" fn gen_names(count: i32, out: *mut u32) {
    for i in 0..count.max(0) as usize {
        let name = with(|d| {
            d.names += 1;
            d.names
        });
        // SAFETY: the loader passes room for `count` names.
        unsafe { *out.add(i) = name };
    }
}
extern "system" fn make_name() -> u32 {
    with(|d| {
        d.names += 1;
        d.names
    })
}
extern "system" fn make_shader(_kind: u32) -> u32 {
    make_name()
}
extern "system" fn says_yes(_object: u32, _name: u32, out: *mut i32) {
    // SAFETY: the loader passes at least one int.
    unsafe { *out = 1 };
}
extern "system" fn get_error() -> u32 {
    with(|d| core::mem::take(&mut d.error))
}
extern "system" fn is_texture(name: u32) -> u8 {
    with(|d| u8::from(d.textures.contains_key(&name)))
}
extern "system" fn active_texture(unit: u32) {
    with(|d| d.active = unit.saturating_sub(gl::TEXTURE0));
}
extern "system" fn bind_texture(_target: u32, name: u32) {
    with(|d| {
        d.units.insert(d.active, name);
        if name != 0 {
            d.textures.entry(name).or_insert(Pixels::None);
        }
    });
}
extern "system" fn delete_textures(count: i32, names: *const u32) {
    for i in 0..count.max(0) as usize {
        // SAFETY: the loader passes `count` names.
        let name = unsafe { *names.add(i) };
        with(|d| {
            d.textures.remove(&name);
            for bound in d.units.values_mut().filter(|bound| **bound == name) {
                *bound = 0;
            }
        });
    }
}
#[allow(clippy::too_many_arguments)] // glTexImage2D's
extern "system" fn tex_image(
    _target: u32,
    _level: i32,
    _internal: i32,
    width: i32,
    height: i32,
    _border: i32,
    _format: u32,
    _kind: u32,
    pixels: *const c_void,
) {
    with(|d| {
        let name = d.bound();
        if d.trouble == Trouble::OutOfMemory {
            d.error = gl::OUT_OF_MEMORY;
            return;
        }
        if d.unpack_buffer != 0 {
            // The pointer is a place in the buffer bound, and past its end.
            d.error = gl::INVALID_OPERATION;
            return;
        }
        if width > d.longest_side || height > d.longest_side {
            d.error = gl::INVALID_VALUE;
            return;
        }
        let size = [width.max(0) as usize, height.max(0) as usize];
        let pixels = if pixels.is_null() {
            Pixels::Drawn {
                size,
                rgba: vec![0; size[0] * size[1] * 4],
            }
        } else {
            d.uploads += 1;
            let skips = [
                gl::UNPACK_ROW_LENGTH,
                gl::UNPACK_SKIP_ROWS,
                gl::UNPACK_SKIP_PIXELS,
            ];
            if skips
                .iter()
                .any(|name| d.pixel_store.get(name).copied().unwrap_or(0) != 0)
            {
                Pixels::Torn
            } else {
                Pixels::Sent
            }
        };
        if name != 0 {
            d.textures.insert(name, pixels);
        }
    });
}
extern "system" fn bind_framebuffer(target: u32, name: u32) {
    with(|d| {
        if target != gl::READ_FRAMEBUFFER {
            d.draw_framebuffer = name;
        }
        if target != gl::DRAW_FRAMEBUFFER {
            d.read_framebuffer = name;
        }
    });
}
extern "system" fn attach_texture(_target: u32, _slot: u32, _kind: u32, texture: u32, _level: i32) {
    with(|d| {
        d.targets.insert(d.draw_framebuffer, texture);
    });
}
extern "system" fn framebuffer_status(_target: u32) -> u32 {
    with(|d| {
        let texture = d
            .targets
            .get(&d.draw_framebuffer)
            .and_then(|name| d.textures.get(name));
        match texture {
            Some(Pixels::Drawn { .. }) => gl::FRAMEBUFFER_COMPLETE,
            Some(Pixels::None | Pixels::Sent | Pixels::Torn) | None => {
                gl::FRAMEBUFFER_INCOMPLETE_ATTACHMENT
            }
        }
    })
}
extern "system" fn use_program(name: u32) {
    with(|d| d.program = name);
}
extern "system" fn bind_vertex_array(name: u32) {
    with(|d| d.vertex_array = name);
}
extern "system" fn viewport(x: i32, y: i32, width: i32, height: i32) {
    with(|d| d.viewport = [x, y, width, height]);
}
extern "system" fn enable(name: u32) {
    with(|d| {
        d.on.insert(name);
    });
}
extern "system" fn disable(name: u32) {
    with(|d| {
        d.on.remove(&name);
    });
}
extern "system" fn is_enabled(name: u32) -> u8 {
    with(|d| u8::from(d.on.contains(&name)))
}
extern "system" fn colour_mask(r: u8, g: u8, b: u8, a: u8) {
    with(|d| d.colour_mask = [r, g, b, a]);
}
extern "system" fn bind_buffer(target: u32, name: u32) {
    with(|d| match target {
        gl::PIXEL_UNPACK_BUFFER => d.unpack_buffer = name,
        gl::PIXEL_PACK_BUFFER => d.pack_buffer = name,
        _ => {}
    });
}
extern "system" fn pixel_store(name: u32, value: i32) {
    with(|d| {
        d.pixel_store.insert(name, value);
    });
}
extern "system" fn uniform_location(_program: u32, name: *const i8) -> i32 {
    // SAFETY: the loader passes a C string.
    let name = unsafe { core::ffi::CStr::from_ptr(name.cast()) }
        .to_string_lossy()
        .into_owned();
    with(|d| {
        let at = d.uniforms.iter().position(|known| *known == name);
        at.unwrap_or_else(|| {
            d.uniforms.push(name);
            d.uniforms.len() - 1
        }) as i32
    })
}
extern "system" fn uniform_int(location: i32, value: i32) {
    with(|d| {
        if let Some(name) = d.uniforms.get(location.max(0) as usize).cloned() {
            d.samplers.insert(name, value.max(0) as u32);
        }
    });
}
extern "system" fn draw_arrays(_mode: u32, _first: i32, _count: i32) {
    with(|d| {
        d.draws += 1;
        let whole = |pixels: Pixels| pixels == Pixels::Sent;
        // (0: the tile; the shader reads its two textures then, and only then.)
        let tiled = d.samplers.get("uSource").copied().unwrap_or(0) == 0;
        let reads_what_it_needs = (!tiled
            || whole(d.sampled("uTile")) && whole(d.sampled("uMacro")))
            && d.program != 0
            && d.vertex_array != 0;
        let nothing_arrives = d.colour_mask == [0; 4]
            || d.on.contains(&gl::RASTERIZER_DISCARD)
            || d.on.contains(&gl::SCISSOR_TEST)
            || d.on.contains(&gl::STENCIL_TEST);
        let right = reads_what_it_needs && d.trouble != Trouble::DrawsBlack;
        let picture = d.picture.clone();
        let viewport = d.viewport;
        let Some(target) = d.targets.get(&d.draw_framebuffer).copied() else {
            return;
        };
        let Some(Pixels::Drawn { size, rgba }) = d.textures.get_mut(&target) else {
            return;
        };
        if nothing_arrives || viewport != [0, 0, size[0] as i32, size[1] as i32] {
            return;
        }
        if right && picture.len() == rgba.len() {
            *rgba = picture;
        } else {
            *rgba = [0, 0, 0, 255].repeat(size[0] * size[1]);
        }
    });
}
extern "system" fn read_pixels(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    _format: u32,
    _kind: u32,
    out: *mut c_void,
) {
    with(|d| {
        if d.pack_buffer != 0 {
            // They go into the buffer.
            return;
        }
        let Some(target) = d.targets.get(&d.read_framebuffer) else {
            return;
        };
        let Some(Pixels::Drawn { size, rgba }) = d.textures.get(target) else {
            return;
        };
        for row in 0..height.max(0) as usize {
            for column in 0..width.max(0) as usize {
                let from = ((y as usize + row) * size[0] + x as usize + column) * 4;
                let to = (row * width as usize + column) * 4;
                for byte in 0..4 {
                    // SAFETY: the loader passes room for width x height RGBA pixels.
                    unsafe { *out.cast::<u8>().add(to + byte) = rgba[from + byte] };
                }
            }
        }
    });
}
extern "system" fn get_integer(name: u32, out: *mut i32) {
    let values = with(|d| match name {
        gl::VIEWPORT => d.viewport.to_vec(),
        gl::ACTIVE_TEXTURE => vec![(gl::TEXTURE0 + d.active) as i32],
        gl::TEXTURE_BINDING_2D => vec![d.bound() as i32],
        // (The same number as the binding of the framebuffer drawn into.)
        gl::DRAW_FRAMEBUFFER_BINDING => vec![d.draw_framebuffer as i32],
        gl::READ_FRAMEBUFFER_BINDING => vec![d.read_framebuffer as i32],
        gl::CURRENT_PROGRAM => vec![d.program as i32],
        gl::VERTEX_ARRAY_BINDING => vec![d.vertex_array as i32],
        gl::PIXEL_UNPACK_BUFFER_BINDING => vec![d.unpack_buffer as i32],
        gl::PIXEL_PACK_BUFFER_BINDING => vec![d.pack_buffer as i32],
        gl::MAX_TEXTURE_SIZE => vec![d.longest_side],
        name => vec![d.pixel_store.get(&name).copied().unwrap_or(0)],
    });
    for (i, value) in values.into_iter().enumerate() {
        // SAFETY: the caller passes room for as many ints as `name` has.
        unsafe { *out.add(i) = value };
    }
}
extern "system" fn get_boolean(name: u32, out: *mut u8) {
    if name == gl::COLOR_WRITEMASK {
        for (i, value) in with(|d| d.colour_mask).into_iter().enumerate() {
            // SAFETY: the colour mask is four booleans.
            unsafe { *out.add(i) = value };
        }
    }
}

/// A window's context on the driver above.
fn context() -> GlContextPtr {
    // SAFETY: every field is a function pointer, null is valid for each.
    let mut gl: GenericGlContext = unsafe { core::mem::zeroed() };
    macro_rules! set {
        ($($field:ident = $f:expr, $ty:ty;)*) => {
            $( gl.$field = ($f as $ty) as *const () as *mut _; )*
        };
    }
    set! {
        glGenTextures = gen_names, extern "system" fn(i32, *mut u32);
        glGenFramebuffers = gen_names, extern "system" fn(i32, *mut u32);
        glGenVertexArrays = gen_names, extern "system" fn(i32, *mut u32);
        glCreateShader = make_shader, extern "system" fn(u32) -> u32;
        glCreateProgram = make_name, extern "system" fn() -> u32;
        glGetShaderiv = says_yes, extern "system" fn(u32, u32, *mut i32);
        glGetProgramiv = says_yes, extern "system" fn(u32, u32, *mut i32);
        glGetError = get_error, extern "system" fn() -> u32;
        glIsTexture = is_texture, extern "system" fn(u32) -> u8;
        glActiveTexture = active_texture, extern "system" fn(u32);
        glBindTexture = bind_texture, extern "system" fn(u32, u32);
        glDeleteTextures = delete_textures, extern "system" fn(i32, *const u32);
        glTexImage2D = tex_image, extern "system" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
        glBindFramebuffer = bind_framebuffer, extern "system" fn(u32, u32);
        glFramebufferTexture2D = attach_texture, extern "system" fn(u32, u32, u32, u32, i32);
        glCheckFramebufferStatus = framebuffer_status, extern "system" fn(u32) -> u32;
        glUseProgram = use_program, extern "system" fn(u32);
        glBindVertexArray = bind_vertex_array, extern "system" fn(u32);
        glViewport = viewport, extern "system" fn(i32, i32, i32, i32);
        glEnable = enable, extern "system" fn(u32);
        glDisable = disable, extern "system" fn(u32);
        glIsEnabled = is_enabled, extern "system" fn(u32) -> u8;
        glColorMask = colour_mask, extern "system" fn(u8, u8, u8, u8);
        glBindBuffer = bind_buffer, extern "system" fn(u32, u32);
        glPixelStorei = pixel_store, extern "system" fn(u32, i32);
        glGetUniformLocation = uniform_location, extern "system" fn(u32, *const i8) -> i32;
        glUniform1i = uniform_int, extern "system" fn(i32, i32);
        glDrawArrays = draw_arrays, extern "system" fn(u32, i32, i32);
        glReadPixels = read_pixels, extern "system" fn(i32, i32, i32, i32, u32, u32, *mut c_void);
        glGetIntegerv = get_integer, extern "system" fn(u32, *mut i32);
        glGetBooleanv = get_boolean, extern "system" fn(u32, *mut u8);
    }
    GlContextPtr::new(RendererType::Hardware, Rc::new(gl))
}

// -- The window ---------------------------------------------------------------------------------

/// A window with one surface, laid out.
fn window(surface: &str) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lay_out(&mut lw, surface);
    lw
}

/// `lw` shows `surface` from now on.
fn lay_out(lw: &mut LayoutWindow, surface: &str) {
    let dom = Dom::create_body()
        .with_css("margin: 0px;")
        .with_child(Dom::create_div().with_css(surface));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the div lays out");
}

/// The picture the window's list draws for the leather now.
fn image(lw: &LayoutWindow) -> ImageRef {
    lw.get_layout_result(&DomId::ROOT_ID)
        .expect("laid out")
        .display_list
        .items
        .iter()
        .find_map(|item| match item {
            DisplayListItem::Image { image, .. } => Some(image.clone()),
            _ => None,
        })
        .expect("the leather is in the list")
}

/// What is on the screen where the leather is.
#[derive(Debug, PartialEq, Eq)]
enum Shown {
    /// A texture of the GPU, with these pixels.
    Gpu(Vec<u8>),
    /// Pixels of the CPU.
    Cpu(Vec<u8>),
    /// Nothing a renderer draws.
    Nothing,
}

fn shown(lw: &LayoutWindow) -> Shown {
    let image = image(lw);
    match image.get_data() {
        DecodedImage::Gl(texture) => match with(|d| d.textures.get(&texture.texture_id).cloned()) {
            Some(Pixels::Drawn { rgba, .. }) => Shown::Gpu(rgba),
            Some(Pixels::None | Pixels::Sent | Pixels::Torn) | None => Shown::Nothing,
        },
        DecodedImage::Raw((_, data)) => match data {
            azul_core::resources::ImageData::Raw(bytes) => Shown::Cpu(bytes.as_ref().to_vec()),
            azul_core::resources::ImageData::External(_) => Shown::Nothing,
        },
        DecodedImage::NullImage { .. } | DecodedImage::Callback(_) => Shown::Nothing,
    }
}

/// The surface as the CPU draws it: what its window has to show.
fn on_the_cpu(surface: &str) -> Vec<u8> {
    let mut lw = window(surface);
    lw.prepare_frame_content();
    match shown(&lw) {
        Shown::Cpu(pixels) => pixels,
        other @ (Shown::Gpu(_) | Shown::Nothing) => panic!("the CPU draws it: {other:?}"),
    }
}

/// A new driver whose shader draws `surface`, and a window on it.
fn on_the_gpu(surface: &str) -> (LayoutWindow, OptionGlContextPtr, Vec<u8>) {
    let picture = on_the_cpu(surface);
    with(|d| {
        *d = Driver::new();
        d.picture.clone_from(&picture);
    });
    (window(surface), OptionGlContextPtr::Some(context()), picture)
}

/// The next frame, with every callback image asked again.
fn another_frame(lw: &mut LayoutWindow, gl: &OptionGlContextPtr) {
    lw.invalidate_all_image_callbacks();
    let _ = lw.prepare_frame_gl(gl);
}

#[test]
fn a_leather_is_drawn_by_the_gpu_and_its_textures_are_sent_once() {
    let (mut lw, gl, leather) = on_the_gpu(TILED);
    let _ = lw.prepare_frame_gl(&gl);
    assert_eq!(shown(&lw), Shown::Gpu(leather.clone()));
    let (uploads, draws) = with(|d| (d.uploads, d.draws));
    assert!(
        uploads > 0 && draws == 1,
        "{uploads} uploads, {draws} draws"
    );
    // Nothing changed: nothing is drawn.
    let _ = lw.prepare_frame_gl(&gl);
    assert_eq!(with(|d| (d.uploads, d.draws)), (uploads, draws));
    // Asked again: drawn again, from the same textures.
    another_frame(&mut lw, &gl);
    assert_eq!(shown(&lw), Shown::Gpu(leather));
    assert_eq!(with(|d| (d.uploads, d.draws)), (uploads, draws + 1));
}

#[test]
fn whatever_a_renderer_left_set_the_leather_is_drawn_and_all_of_it_is_put_back() {
    let (mut lw, gl, leather) = on_the_gpu(TILED);
    with(|d| {
        for unit in 0..8 {
            d.textures.insert(10 + unit, Pixels::Sent);
            d.units.insert(unit, 10 + unit);
        }
        d.active = 5;
        d.draw_framebuffer = 21;
        d.read_framebuffer = 22;
        d.program = 23;
        d.vertex_array = 24;
        d.unpack_buffer = 25;
        d.pack_buffer = 26;
        d.viewport = [5, 6, 700, 800];
        d.on = BTreeSet::from([
            gl::BLEND,
            gl::SCISSOR_TEST,
            gl::STENCIL_TEST,
            gl::DEPTH_TEST,
        ]);
        d.colour_mask = [0; 4];
        d.pixel_store = BTreeMap::from([
            (gl::UNPACK_ALIGNMENT, 8),
            (gl::UNPACK_ROW_LENGTH, 512),
            (gl::UNPACK_SKIP_ROWS, 3),
            (gl::PACK_ALIGNMENT, 2),
            (gl::PACK_SKIP_PIXELS, 1),
        ]);
        // An app's canvas did something GL refused, and nobody asked.
        d.error = gl::INVALID_ENUM;
    });
    let before = with(|d| d.state());
    let _ = lw.prepare_frame_gl(&gl);
    assert_eq!(shown(&lw), Shown::Gpu(leather));
    let after = with(|d| d.state());
    assert_eq!(after, before, "the renderer finds what it left");
}

#[test]
fn a_texture_that_went_is_sent_again() {
    let (mut lw, gl, leather) = on_the_gpu(TILED);
    let _ = lw.prepare_frame_gl(&gl);
    let uploads = with(|d| d.uploads);
    // Somebody deleted every texture that was ever sent: another window, by
    // the same numbers, in the wrong context.
    with(|d| d.textures.retain(|_, pixels| *pixels != Pixels::Sent));
    another_frame(&mut lw, &gl);
    assert_eq!(shown(&lw), Shown::Gpu(leather));
    assert_eq!(with(|d| d.uploads), 2 * uploads, "each of them once");
}

#[test]
fn a_texture_that_reads_as_nothing_costs_one_more_draw_not_the_leather() {
    let (mut lw, gl, leather) = on_the_gpu(TILED);
    let _ = lw.prepare_frame_gl(&gl);
    let draws = with(|d| d.draws);
    // The names are there, their pixels are not (a driver that lost them).
    with(|d| {
        for pixels in d
            .textures
            .values_mut()
            .filter(|pixels| **pixels == Pixels::Sent)
        {
            *pixels = Pixels::None;
        }
    });
    another_frame(&mut lw, &gl);
    assert_eq!(shown(&lw), Shown::Gpu(leather));
    assert_eq!(
        with(|d| d.draws),
        draws + 2,
        "the black one, and the leather"
    );
}

#[test]
fn without_memory_the_cpu_draws_the_leather_and_with_it_the_gpu_does_again() {
    let (mut lw, gl, leather) = on_the_gpu(LEATHER);
    with(|d| d.trouble = Trouble::OutOfMemory);
    // For as long as it takes: no memory now is no reason to give the GPU up.
    for _ in 0..6 {
        another_frame(&mut lw, &gl);
        assert_eq!(shown(&lw), Shown::Cpu(leather.clone()));
    }
    with(|d| d.trouble = Trouble::Nothing);
    another_frame(&mut lw, &gl);
    assert_eq!(shown(&lw), Shown::Gpu(leather));
}

/// If the GPU runs out of memory, the CPU draws the leather for the window, with the same light as the surfaces that the
/// GPU still draws. In a window without a GPU, materials have no light.
#[test]
fn a_leather_the_cpu_draws_for_the_gpu_keeps_its_light() {
    let lit = "width: 200px; height: 60px; background: builtin(leather);";
    let (mut lw, gl, even) = on_the_gpu(lit);
    assert_eq!(even, on_the_cpu(LEATHER), "a window without a GPU has no light of its own");
    with(|d| d.trouble = Trouble::OutOfMemory);
    another_frame(&mut lw, &gl);
    match shown(&lw) {
        Shown::Cpu(pixels) => assert_ne!(pixels, even, "the light is there"),
        other @ (Shown::Gpu(_) | Shown::Nothing) => panic!("the CPU draws it: {other:?}"),
    }
}

#[test]
fn a_surface_too_long_for_a_texture_is_the_cpus_and_the_others_stay_the_gpus() {
    let (mut lw, gl, leather) = on_the_gpu(LEATHER);
    with(|d| d.longest_side = 128);
    for _ in 0..6 {
        another_frame(&mut lw, &gl);
        assert_eq!(shown(&lw), Shown::Cpu(leather.clone()));
    }
    let short = "width: 100px; height: 60px; background: builtin(leather); --azul-material-shine: 0;";
    let picture = on_the_cpu(short);
    with(|d| d.picture.clone_from(&picture));
    lay_out(&mut lw, short);
    another_frame(&mut lw, &gl);
    assert_eq!(shown(&lw), Shown::Gpu(picture));
}

#[test]
fn a_driver_that_draws_black_is_not_believed_and_soon_not_asked() {
    let (mut lw, gl, leather) = on_the_gpu(LEATHER);
    with(|d| d.trouble = Trouble::DrawsBlack);
    let _ = lw.prepare_frame_gl(&gl);
    assert_eq!(shown(&lw), Shown::Cpu(leather.clone()));
    for _ in 0..5 {
        another_frame(&mut lw, &gl);
        assert_eq!(shown(&lw), Shown::Cpu(leather.clone()));
    }
    let draws = with(|d| d.draws);
    another_frame(&mut lw, &gl);
    assert_eq!(with(|d| d.draws), draws, "the context was given up");
}

#[test]
fn a_leather_that_was_right_is_not_replaced_by_a_black_one() {
    let (mut lw, gl, leather) = on_the_gpu(LEATHER);
    let _ = lw.prepare_frame_gl(&gl);
    assert_eq!(shown(&lw), Shown::Gpu(leather.clone()));
    with(|d| d.trouble = Trouble::DrawsBlack);
    another_frame(&mut lw, &gl);
    assert_eq!(shown(&lw), Shown::Cpu(leather));
}
