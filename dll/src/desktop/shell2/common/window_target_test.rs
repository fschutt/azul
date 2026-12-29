//! An image callback that leaves the GL context as it needed it does not take the window's picture. The driver is a
//! table of functions that remembers what is bound, so the tests run without a GPU; the same case over a real OpenGL ES
//! context is in `gles_host_test.rs`.

use core::cell::Cell;
use std::rc::Rc;

use azul_core::{
    dom::Dom,
    geom::LogicalSize,
    gl::{GlContextPtr, OptionGlContextPtr},
    glconst,
    refany::RefAny,
    resources::{ImageRef, RawImageFormat, RendererResources},
    styled_dom::StyledDom,
    window::RendererType,
};
use azul_layout::{
    callbacks::{ExternalSystemCallbacks, RenderImageCallback, RenderImageCallbackInfo},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use gl_context_loader::GenericGlContext;
use rust_fontconfig::FcFontCache;

use super::WindowTarget;
use crate::desktop::wr_translate2::prepare_frame_content_gl;

/// The framebuffer of the window in these tests. It is not 0: a window on iOS has a framebuffer of its own.
const OF_THE_WINDOW: u32 = 7;
/// The framebuffer the callback made for itself.
const OF_THE_CALLBACK: u32 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Driver {
    draw: u32,
    read: u32,
    srgb: bool,
    /// A call that OpenGL ES answers with an error was made.
    asked_for_srgb: bool,
    version: &'static core::ffi::CStr,
}

const DESKTOP: &core::ffi::CStr = c"4.1 fake";
const PHONE: &core::ffi::CStr = c"OpenGL ES 3.0 fake";

std::thread_local! {
    static DRIVER: Cell<Driver> = const {
        Cell::new(Driver { draw: 0, read: 0, srgb: false, asked_for_srgb: false, version: DESKTOP })
    };
}

fn change(f: impl FnOnce(&mut Driver)) {
    DRIVER.with(|driver| {
        let mut now = driver.get();
        f(&mut now);
        driver.set(now);
    });
}

fn driver() -> Driver {
    DRIVER.with(Cell::get)
}

extern "system" fn get_integer(name: u32, out: *mut i32) {
    let value = match name {
        glconst::DRAW_FRAMEBUFFER_BINDING => driver().draw,
        glconst::READ_FRAMEBUFFER_BINDING => driver().read,
        _ => 0,
    };
    // SAFETY: the loader passes a buffer of at least one GLint.
    unsafe { *out = i32::try_from(value).expect("a small name") };
}

extern "system" fn bind_framebuffer(target: u32, name: u32) {
    change(|driver| match target {
        glconst::DRAW_FRAMEBUFFER => driver.draw = name,
        glconst::READ_FRAMEBUFFER => driver.read = name,
        _ => {
            driver.draw = name;
            driver.read = name;
        }
    });
}

fn switch(cap: u32, on: bool) {
    if cap == glconst::FRAMEBUFFER_SRGB {
        change(|driver| {
            driver.srgb = on;
            driver.asked_for_srgb = true;
        });
    }
}

extern "system" fn enable(cap: u32) {
    switch(cap, true);
}

extern "system" fn disable(cap: u32) {
    switch(cap, false);
}

extern "system" fn is_enabled(cap: u32) -> u8 {
    if cap != glconst::FRAMEBUFFER_SRGB {
        return 0;
    }
    change(|driver| driver.asked_for_srgb = true);
    u8::from(driver().srgb)
}

extern "system" fn get_string(_name: u32) -> *const u8 {
    driver().version.as_ptr().cast()
}

/// A context over the driver above, with the window's framebuffer bound.
fn context(version: &'static core::ffi::CStr, srgb: bool) -> GlContextPtr {
    DRIVER.with(|driver| {
        driver.set(Driver { draw: OF_THE_WINDOW, read: OF_THE_WINDOW, srgb, asked_for_srgb: false, version });
    });
    // SAFETY: every field is a function pointer, null is valid for each.
    let mut gl: GenericGlContext = unsafe { core::mem::zeroed() };
    // `_`: the crate of the table has its own `c_void` on macOS and takes the one of Rust on Linux.
    gl.glGetIntegerv = get_integer as extern "system" fn(u32, *mut i32) as *const () as *mut _;
    gl.glBindFramebuffer = bind_framebuffer as extern "system" fn(u32, u32) as *const () as *mut _;
    gl.glEnable = enable as extern "system" fn(u32) as *const () as *mut _;
    gl.glDisable = disable as extern "system" fn(u32) as *const () as *mut _;
    gl.glIsEnabled = is_enabled as extern "system" fn(u32) -> u8 as *const () as *mut _;
    gl.glGetString = get_string as extern "system" fn(u32) -> *const u8 as *const () as *mut _;
    let gl = GlContextPtr::new(RendererType::Software, Rc::new(gl));
    // Making the context may ask the driver; the tests look at what happens after it.
    change(|driver| driver.asked_for_srgb = false);
    gl
}

/// A 3D view that binds its framebuffer, turns the conversion to sRGB on and returns without putting either back.
extern "C" fn careless_view(_data: RefAny, info: RenderImageCallbackInfo) -> ImageRef {
    if let Some(gl) = info.get_gl_context().as_ref() {
        gl.bind_framebuffer(glconst::FRAMEBUFFER, OF_THE_CALLBACK);
        gl.enable(glconst::FRAMEBUFFER_SRGB);
    }
    ImageRef::null_image(4, 4, RawImageFormat::BGRA8, Vec::new())
}

#[test]
fn a_callback_that_leaves_its_framebuffer_bound_does_not_take_the_picture_of_the_window() {
    let gl = context(DESKTOP, false);
    let view = ImageRef::callback(
        RenderImageCallback::create(careless_view).to_core(),
        RefAny::new(()),
    );
    let page = Dom::create_body()
        .with_css("margin: 0px;")
        .with_child(Dom::create_image(view).with_css("width: 40px; height: 30px;"));
    let mut window = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(100.0, 100.0);
    window.current_window_state = state.clone();
    window
        .layout_and_generate_display_list(
            StyledDom::create_from_dom(page),
            &state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("laid out");

    // The harness: run on its own, the callback leaves its framebuffer bound.
    let _ = window.prepare_frame_gl(&OptionGlContextPtr::Some(gl.clone()));
    assert_eq!((driver().draw, driver().read), (OF_THE_CALLBACK, OF_THE_CALLBACK), "the callback ran");
    assert!(driver().srgb, "the callback turned the conversion on");

    // The way a frame of a window runs it.
    let gl = context(DESKTOP, false);
    window.image_callback_inputs.clear();
    let _ = prepare_frame_content_gl(&mut window, &OptionGlContextPtr::Some(gl));
    assert_eq!((driver().draw, driver().read), (OF_THE_WINDOW, OF_THE_WINDOW), "the window's framebuffer is bound");
    assert!(!driver().srgb, "colours are written as the window writes them");
}

#[test]
fn the_window_gets_back_the_framebuffers_it_had() {
    let gl = context(DESKTOP, true);
    bind_framebuffer(glconst::READ_FRAMEBUFFER, 9);
    let target = WindowTarget::save(&gl);
    bind_framebuffer(glconst::FRAMEBUFFER, OF_THE_CALLBACK);
    disable(glconst::FRAMEBUFFER_SRGB);
    target.restore(&gl);
    assert_eq!((driver().draw, driver().read), (OF_THE_WINDOW, 9), "each of the two is put back by itself");
    assert!(driver().srgb, "a conversion that was on is on again");
}

#[test]
fn opengl_es_is_not_asked_for_the_switch_it_does_not_have() {
    let gl = context(PHONE, false);
    let target = WindowTarget::save(&gl);
    bind_framebuffer(glconst::FRAMEBUFFER, OF_THE_CALLBACK);
    target.restore(&gl);
    assert_eq!((driver().draw, driver().read), (OF_THE_WINDOW, OF_THE_WINDOW));
    assert!(!driver().asked_for_srgb, "GL_FRAMEBUFFER_SRGB is an error on OpenGL ES");
}
