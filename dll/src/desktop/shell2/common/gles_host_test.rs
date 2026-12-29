//! Host-side OpenGL ES 3 tests comparing WebRender over surfaceless Mesa EGL (llvmpipe) against
//! the CPU renderer on identical display lists (`mobile_qa.py` tolerances: >24/255 channel delta,
//! <3% differing pixels, <2.0 mean diff; grayscale text).
//!
//! Exercises `egl_gles`, extension-aliased GL functions, GPU probe, `init_webrender`, GLES device
//! paths, and `#version 300 es` shaders without requiring a device emulator.
//!
//! Skips with a message on stderr when `AZ_GLES_HOST_TESTS` is unset or no GLES context exists;
//! set `AZ_REQUIRE_GLES=1` (as `scripts/ci/gles_host.sh` does) to treat missing GLES as a failure.

use std::{
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

use azul_core::{
    dom::{Dom, DomId},
    geom::LogicalSize,
    glconst,
    resources::{RendererResources, TextAntialiasMode},
    styled_dom::StyledDom,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    cpurender::{render, AzulPixmap, RenderOptions, TextAaSettings},
    glyph_cache::GlyphCache,
    window::LayoutWindow,
    window_state::{FullWindowState, WindowCreateOptions},
};
use gl_context_loader::GenericGlContext;
use rust_fontconfig::FcFontCache;
use webrender::render_api::Transaction;

use super::{
    egl_gles::{DisplayKind, EglApi, EglSession, GlesFunctions},
    egl_pure::EGL_PBUFFER_BIT,
    gpu_renderer::{init_webrender, webrender_text_aa, GpuParts, InitParams, GpuTextRendering},
    gpu_select::FailPlan,
};
use crate::desktop::wr_translate2::{generate_frame, wr_translate_document_id, Notifier};

/// A pixel differs when a channel is off by more than this (of 255): `PIXEL_TOLERANCE` of the phone QA.
const PIXEL_TOLERANCE: u8 = 24;
/// The pictures agree below this share of differing pixels: `MAX_DIFFERING_SHARE` of the phone QA.
const MAX_DIFFERING_SHARE: f64 = 0.03;
/// ... and below this mean difference per channel (of 255): `MAX_MEAN_DIFF` of the phone QA.
const MAX_MEAN_DIFF: f64 = 2.0;

/// Pixel-difference ratio limit for the multi-feature showcase (accommodating minor blur and rasterizer differences).
const SHOWCASE_MAX_SHARE: f64 = 0.05;
/// ... and the mean difference per channel.
const SHOWCASE_MAX_MEAN: f64 = 3.0;
/// Pixel-difference ratio limit for text-heavy pages (FreeType vs. CPU outline rasterizer edges are ~3-6%).
const TEXT_PAGE_MAX_SHARE: f64 = 0.08;
/// ... and the mean difference per channel.
const TEXT_PAGE_MAX_MEAN: f64 = 4.0;
/// The rows above the text of such a page (the shapes: boxes, rounded corners, a gradient) differ in at most this share of their pixels.
const SHAPES_MAX_SHARE: f64 = 0.003;

/// The text of a phone: grayscale (the platform default there, and what the CPU picture of these tests is drawn with).
pub(super) fn phone_text() -> GpuTextRendering {
    webrender_text_aa(TextAntialiasMode::Grayscale, true)
}

/// The variable that turns "no OpenGL ES here" from a skip into a failure.
pub(super) const REQUIRE: &str = "AZ_REQUIRE_GLES";

/// Env var enabling GLES host tests (off by default during parallel `cargo test`; `scripts/ci/gles_host.sh` runs each process with it set).
pub(super) const ENABLE: &str = "AZ_GLES_HOST_TESTS";

/// Returns `true` when GLES host tests are enabled via `AZ_GLES_HOST_TESTS` or `AZ_REQUIRE_GLES`.
pub(super) fn enabled() -> bool {
    std::env::var_os(ENABLE).is_some() || std::env::var_os(REQUIRE).is_some()
}

/// Logs a skip notice and returns `true` if GLES host tests were not requested.
pub(super) fn not_asked_for(test: &str) -> bool {
    if enabled() {
        return false;
    }
    eprintln!("SKIPPED {test}: the GLES host tests are off; set {ENABLE}=1 (scripts/ci/gles_host.sh does)");
    true
}

/// An OpenGL ES 3 context on a pbuffer-less surfaceless display, current on this thread.
struct OffscreenGles {
    session: EglSession,
    functions: GlesFunctions,
}

impl OffscreenGles {
    fn open() -> Result<Self, String> {
        let api = EglApi::load(&["libEGL.so.1", "libEGL.so"]).map_err(|e| e.to_string())?;
        let mut session = EglSession::open(api, DisplayKind::SurfacelessMesa, &[EGL_PBUFFER_BIT])
            .map_err(|e| e.to_string())?;
        session.bind_without_window().map_err(|e| e.to_string())?;
        let functions = GlesFunctions::load(&session, &["libGLESv2.so.2", "libGLESv2.so"])?;
        Ok(Self { session, functions })
    }

    fn gl(&self) -> Rc<GenericGlContext> {
        self.functions.context.clone()
    }
}

impl Drop for OffscreenGles {
    fn drop(&mut self) {
        // Where a crash at the end of a test is: here, or in the fields' own drops that follow (the context, the table).
        eprintln!("teardown: EGL context and function table");
    }
}

/// The context of a test, or `None` with the reason on stderr: a machine with no OpenGL ES 3 does not run the test,
/// and does not pretend that it did. With `AZ_REQUIRE_GLES` set the missing context is a failure.
fn gles_or_skip(test: &str) -> Option<OffscreenGles> {
    if not_asked_for(test) {
        return None;
    }
    match OffscreenGles::open() {
        Ok(gles) => Some(gles),
        Err(reason) => {
            assert!(
                std::env::var_os(REQUIRE).is_none(),
                "{test}: {REQUIRE} is set and there is no OpenGL ES 3 context here: {reason}"
            );
            eprintln!(
                "SKIPPED {test}: no OpenGL ES 3 context on this machine ({reason}); set {REQUIRE}=1 to make this a failure"
            );
            None
        }
    }
}

/// Offscreen color + depth framebuffer bound as WebRender's render target.
struct Framebuffer {
    gl: Rc<GenericGlContext>,
    fbo: u32,
    color: u32,
    depth: u32,
}

impl Framebuffer {
    fn new(gl: Rc<GenericGlContext>, width: i32, height: i32) -> Result<Self, String> {
        let fbo = *gl.gen_framebuffers(1).first().ok_or("no framebuffer")?;
        let buffers = gl.gen_renderbuffers(2);
        let (color, depth) = (
            *buffers.first().ok_or("no renderbuffer")?,
            *buffers.get(1).ok_or("no second renderbuffer")?,
        );
        gl.bind_framebuffer(glconst::FRAMEBUFFER, fbo);
        gl.bind_renderbuffer(glconst::RENDERBUFFER, color);
        gl.renderbuffer_storage(glconst::RENDERBUFFER, glconst::RGBA8, width, height);
        gl.framebuffer_renderbuffer(
            glconst::FRAMEBUFFER,
            glconst::COLOR_ATTACHMENT0,
            glconst::RENDERBUFFER,
            color,
        );
        gl.bind_renderbuffer(glconst::RENDERBUFFER, depth);
        gl.renderbuffer_storage(glconst::RENDERBUFFER, glconst::DEPTH_COMPONENT24, width, height);
        gl.framebuffer_renderbuffer(
            glconst::FRAMEBUFFER,
            glconst::DEPTH_ATTACHMENT,
            glconst::RENDERBUFFER,
            depth,
        );
        let status = gl.check_frame_buffer_status(glconst::FRAMEBUFFER);
        let me = Self { gl, fbo, color, depth };
        if status == glconst::FRAMEBUFFER_COMPLETE {
            Ok(me)
        } else {
            Err(format!("the framebuffer is incomplete (0x{status:x})"))
        }
    }

    fn bind(&self) {
        self.gl.bind_framebuffer(glconst::FRAMEBUFFER, self.fbo);
    }

    /// The framebuffer's pixels, top row first, as RGBA.
    fn read(&self, width: u32, height: u32) -> Vec<u8> {
        self.bind();
        self.gl.finish();
        let row = width as usize * 4;
        // `read_pixels_into_buffer` writes into the buffer it is given; `read_pixels` sizes its own at one byte a pixel.
        let mut bottom_up = vec![0; row * height as usize];
        self.gl.read_pixels_into_buffer(
            0,
            0,
            width as i32,
            height as i32,
            glconst::RGBA,
            glconst::UNSIGNED_BYTE,
            &mut bottom_up,
        );
        bottom_up.chunks_exact(row).rev().flatten().copied().collect()
    }
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        self.gl.bind_framebuffer(glconst::FRAMEBUFFER, 0);
        self.gl.delete_renderbuffers(&[self.color, self.depth]);
        self.gl.delete_framebuffers(&[self.fbo]);
    }
}

/// A window the GPU draws, frame after frame: the layout window and WebRender over the OpenGL ES context, every frame read
/// back from the offscreen framebuffer.
struct GpuSession<'a> {
    window: LayoutWindow,
    parts: Option<GpuParts>,
    framebuffer: Option<Framebuffer>,
    new_frame_ready: Arc<(Mutex<bool>, Condvar)>,
    size_px: (u32, u32),
    width: f32,
    height: f32,
    dpi: f32,
    gles: &'a OffscreenGles,
}

impl<'a> GpuSession<'a> {
    fn new(gles: &'a OffscreenGles, width: f32, height: f32, dpi: f32) -> Result<Self, String> {
        let size_px = ((width * dpi) as u32, (height * dpi) as u32);
        let gl = gles.gl();
        let framebuffer = Framebuffer::new(gl.clone(), size_px.0 as i32, size_px.1 as i32)?;
        let new_frame_ready = Arc::new((Mutex::new(false), Condvar::new()));
        let notifier = Notifier {
            new_frame_ready: new_frame_ready.clone(),
            wake: None,
        };
        let mut options = WindowCreateOptions::default();
        options.window_state.background_color =
            azul_css::props::basic::OptionColorU::Some(azul_css::props::basic::ColorU::WHITE);
        let params = InitParams {
            notifier,
            damage: None,
            framebuffer_px: size_px,
            shader_cache_dir: None,
            text: phone_text(),
        };
        let parts = init_webrender(&gl, &options, params, &mut FailPlan::default())
            .map_err(|e| format!("the bring-up failed at {}: {}", e.stage.name(), e.cause))?;
        let mut window = LayoutWindow::new(FcFontCache::build()).map_err(|e| format!("{e:?}"))?;
        window.document_id = parts.document_id;
        window.id_namespace = parts.id_namespace;
        let mut state = FullWindowState::default();
        state.size.dimensions = LogicalSize::new(width, height);
        state.size.dpi = (96.0 * dpi) as u32;
        window.current_window_state = state;
        Ok(Self {
            window,
            parts: Some(parts),
            framebuffer: Some(framebuffer),
            new_frame_ready,
            size_px,
            width,
            height,
            dpi,
            gles,
        })
    }

    fn lay_out(&mut self, dom: Dom) -> Result<(), String> {
        let state = self.window.current_window_state.clone();
        self.window
            .layout_and_generate_display_list(
                StyledDom::create_from_dom(dom),
                &state,
                &RendererResources::default(),
                &ExternalSystemCallbacks::rust_internal(),
                &mut None,
            )
            .map_err(|e| format!("layout failed: {e:?}"))
    }

    /// The next frame, the way a shell makes it after a layout: the display lists are sent, the scene is built, the frame
    /// is drawn and read back.
    fn present(&mut self) -> Result<AzulPixmap, String> {
        std::thread::sleep(Duration::from_millis(30));
        *self.new_frame_ready.0.lock().map_err(|e| e.to_string())? = false;
        // Bound before the image callbacks run and not again after them, as the framebuffer of a desktop window is.
        let framebuffer = self.framebuffer.as_ref().ok_or("no framebuffer")?;
        framebuffer.bind();
        let parts = self.parts.as_mut().ok_or("the renderer is gone")?;
        let mut txn = Transaction::new();
        generate_frame(
            &mut txn,
            &mut self.window,
            &mut parts.render_api,
            true,
            &parts.gl_context_ptr,
        );
        parts
            .render_api
            .send_transaction(wr_translate_document_id(self.window.document_id), txn);
        parts.render_api.flush_scene_builder();
        {
            let (ready, signal) = &*self.new_frame_ready;
            let mut ready = ready.lock().map_err(|e| e.to_string())?;
            while !*ready {
                let (next, timeout) = signal
                    .wait_timeout(ready, Duration::from_secs(60))
                    .map_err(|e| e.to_string())?;
                ready = next;
                if timeout.timed_out() {
                    return Err("WebRender built no frame in 60 s".to_owned());
                }
            }
        }
        std::thread::sleep(Duration::from_millis(30));
        let renderer = &mut parts.renderer;
        renderer.update();
        let size = webrender::api::units::DeviceIntSize::new(self.size_px.0 as i32, self.size_px.1 as i32);
        renderer
            .render(size, 0)
            .map_err(|errors| format!("the frame did not render: {errors:?}"))?;
        let mut pixels =
            AzulPixmap::new(self.size_px.0, self.size_px.1).ok_or("a pixmap of that size")?;
        pixels
            .data_mut()
            .copy_from_slice(&framebuffer.read(self.size_px.0, self.size_px.1));
        Ok(pixels)
    }

    /// The CPU renderer's picture of the window as it is laid out now.
    fn cpu(&self) -> Result<AzulPixmap, String> {
        let display_list = self
            .window
            .get_layout_result(&DomId::ROOT_ID)
            .ok_or("no layout result")?
            .display_list
            .clone();
        render(
            &display_list,
            &self.window.renderer_resources,
            &self.window.font_manager,
            RenderOptions {
                width: self.width,
                height: self.height,
                dpi_factor: self.dpi,
            },
            &mut grayscale_glyph_cache(),
        )
        .map_err(|e| format!("the CPU render failed: {e:?}"))
    }
}

impl Drop for GpuSession<'_> {
    fn drop(&mut self) {
        // The GL objects go while their context is current (it is: the test's `OffscreenGles` outlives this).
        eprintln!("teardown: framebuffer");
        drop(self.framebuffer.take());
        if let Some(parts) = self.parts.take() {
            let GpuParts {
                renderer,
                render_api,
                gl_context_ptr,
                hit_tester,
                ..
            } = parts;
            drop(render_api);
            drop(hit_tester);
            eprintln!("teardown: the engine's GL context");
            drop(gl_context_ptr);
            eprintln!("teardown: renderer");
            renderer.deinit();
        }
        eprintln!("teardown: session done");
        let _ = self.gles;
    }
}

/// What differs between two pictures, with the limits of the phone QA.
#[derive(Debug)]
struct Difference {
    /// The share of pixels with a channel off by more than [`PIXEL_TOLERANCE`].
    share: f64,
    /// Mean absolute difference per color channel (out of 255).
    mean_abs: f64,
    /// The largest difference of any channel.
    max_abs: u8,
    /// The box `(x0, y0, x1, y1)` of the differing pixels.
    bbox: Option<(u32, u32, u32, u32)>,
}

fn difference(a: &AzulPixmap, b: &AzulPixmap) -> Difference {
    assert_eq!((a.width, a.height), (b.width, b.height), "the pictures have one size");
    let (mut differing, mut total, mut max_abs) = (0_u64, 0_u64, 0_u8);
    let mut bbox: Option<(u32, u32, u32, u32)> = None;
    for y in 0..a.height {
        for x in 0..a.width {
            let i = ((y * a.width + x) * 4) as usize;
            let mut worst = 0_u8;
            for c in 0..3 {
                let d = a.data()[i + c].abs_diff(b.data()[i + c]);
                total += u64::from(d);
                worst = worst.max(d);
            }
            max_abs = max_abs.max(worst);
            if worst > PIXEL_TOLERANCE {
                differing += 1;
                bbox = Some(match bbox {
                    Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
                    None => (x, y, x, y),
                });
            }
        }
    }
    let pixels = f64::from(a.width) * f64::from(a.height);
    Difference {
        share: differing as f64 / pixels,
        mean_abs: total as f64 / (pixels * 3.0),
        max_abs,
        bbox,
    }
}

/// The picture the phone QA keeps of a comparison: the CPU picture dimmed to a third, every pixel that differs by more than
/// [`PIXEL_TOLERANCE`] in some channel red.
fn diff_picture(gpu: &AzulPixmap, cpu: &AzulPixmap) -> Option<AzulPixmap> {
    let mut out = AzulPixmap::new(gpu.width, gpu.height)?;
    for i in (0..gpu.data().len().min(cpu.data().len())).step_by(4) {
        let worst = (0..3)
            .map(|c| gpu.data()[i + c].abs_diff(cpu.data()[i + c]))
            .max()
            .unwrap_or(0);
        let dst = &mut out.data_mut()[i..i + 4];
        if worst > PIXEL_TOLERANCE {
            dst.copy_from_slice(&[255, 0, 0, 255]);
        } else {
            dst.copy_from_slice(&[cpu.data()[i] / 3, cpu.data()[i + 1] / 3, cpu.data()[i + 2] / 3, 255]);
        }
    }
    Some(out)
}

/// Writes both frames and their difference into `$AZ_GPU_PIXELS_DIR` when it is set, to look at what a failing test saw.
fn keep(name: &str, gpu: &AzulPixmap, cpu: &AzulPixmap) {
    let Some(dir) = std::env::var_os("AZ_GPU_PIXELS_DIR") else {
        return;
    };
    let diff = diff_picture(gpu, cpu);
    for (backend, pixmap) in [("gles", Some(gpu)), ("cpu", Some(cpu)), ("diff", diff.as_ref())] {
        if let Some(Ok(png)) = pixmap.map(AzulPixmap::encode_png) {
            let _ = std::fs::write(
                std::path::Path::new(&dir).join(format!("{name}-{backend}.png")),
                png,
            );
        }
    }
}

/// The CPU renderer's glyph cache for a phone: grayscale text.
pub(super) fn grayscale_glyph_cache() -> GlyphCache {
    let mut cache = GlyphCache::new();
    let _ = cache.set_text_aa(TextAaSettings::grayscale());
    cache
}

/// The first `rows` rows of a picture.
fn top_rows(picture: &AzulPixmap, rows: u32) -> AzulPixmap {
    let rows = rows.clamp(1, picture.height);
    let mut out = AzulPixmap::new(picture.width, rows).expect("a pixmap");
    let bytes = (picture.width * rows * 4) as usize;
    out.data_mut().copy_from_slice(&picture.data()[..bytes]);
    out
}

/// Asserts that text-page GPU and CPU renders agree within `TEXT_PAGE_MAX_SHARE` /
/// `TEXT_PAGE_MAX_MEAN`, and that the top `shapes_rows` rows match within `SHAPES_MAX_SHARE`.
pub(super) fn assert_same_text_page(name: &str, gpu: &AzulPixmap, cpu: &AzulPixmap, shapes_rows: u32) {
    keep(name, gpu, cpu);
    let d = difference(gpu, cpu);
    let shapes = difference(&top_rows(gpu, shapes_rows), &top_rows(cpu, shapes_rows));
    let within_qa = d.share < MAX_DIFFERING_SHARE && d.mean_abs < MAX_MEAN_DIFF;
    eprintln!(
        "{name}: {:.3} % of the pixels differ by more than {PIXEL_TOLERANCE}/255, mean {:.3}/255, max {}, box {:?} (the QA's limits {} them); \
         the {shapes_rows} rows above the text: {:.4} %, max {}",
        d.share * 100.0,
        d.mean_abs,
        d.max_abs,
        d.bbox,
        if within_qa { "hold for" } else { "do not hold for" },
        shapes.share * 100.0,
        shapes.max_abs
    );
    assert!(
        d.share < TEXT_PAGE_MAX_SHARE && d.mean_abs < TEXT_PAGE_MAX_MEAN,
        "{name}: the OpenGL ES picture and the CPU picture differ: {d:?} (limits {} % and {TEXT_PAGE_MAX_MEAN})",
        TEXT_PAGE_MAX_SHARE * 100.0
    );
    assert!(
        shapes.share < SHAPES_MAX_SHARE,
        "{name}: the shapes above the text differ between the renderers: {shapes:?} (limit {} %)",
        SHAPES_MAX_SHARE * 100.0
    );
}

/// Fails with the numbers when the two pictures are not the same page within the QA's limits.
pub(super) fn assert_same_picture(name: &str, gpu: &AzulPixmap, cpu: &AzulPixmap) {
    assert_same_picture_within(name, gpu, cpu, MAX_DIFFERING_SHARE, MAX_MEAN_DIFF);
}

/// [`assert_same_picture`] with the limits of this comparison (`max_share` of differing pixels, `max_mean` difference per channel); the
/// line it writes says whether the QA's limits would have held too.
pub(super) fn assert_same_picture_within(
    name: &str,
    gpu: &AzulPixmap,
    cpu: &AzulPixmap,
    max_share: f64,
    max_mean: f64,
) {
    keep(name, gpu, cpu);
    let d = difference(gpu, cpu);
    let within_qa = d.share < MAX_DIFFERING_SHARE && d.mean_abs < MAX_MEAN_DIFF;
    eprintln!(
        "{name}: {:.3} % of the pixels differ by more than {PIXEL_TOLERANCE}/255, mean {:.3}/255, max {}, box {:?} (the QA's limits {} them)",
        d.share * 100.0,
        d.mean_abs,
        d.max_abs,
        d.bbox,
        if within_qa { "hold for" } else { "do not hold for" }
    );
    assert!(
        d.share < max_share && d.mean_abs < max_mean,
        "{name}: the OpenGL ES picture and the CPU picture differ: {d:?} (limits {} % and {max_mean})",
        max_share * 100.0
    );
}

/// Three squares, a bordered box with round corners, a gradient and some text on white.
pub(super) fn page() -> Dom {
    let swatch = |colour: &str| {
        Dom::create_div().with_css(format!("width: 60px; height: 60px; background: {colour};").as_str())
    };
    let row = Dom::create_div()
        .with_css("display: flex; gap: 10px; padding: 10px;")
        .with_child(swatch("#d32f2f"))
        .with_child(swatch("#388e3c"))
        .with_child(swatch("#1976d2"))
        .with_child(
            Dom::create_div().with_css(
                "width: 100px; height: 60px; border: 4px solid #6a1b9a; border-radius: 12px; background: #ffe082;",
            ),
        )
        .with_child(
            Dom::create_div().with_css(
                "width: 100px; height: 60px; background: linear-gradient(to right, #ff9800, #3f51b5);",
            ),
        );
    Dom::create_body()
        .with_css("margin: 0px; background: #ffffff;")
        .with_child(row)
        .with_child(
            Dom::create_div_with_text("OpenGL ES, drawn by WebRender")
                .with_css("font-size: 24px; color: #212121; padding: 10px;"),
        )
        .with_child(
            Dom::create_div_with_text("The same page, drawn on the CPU, must look like it.")
                .with_css("font-size: 14px; color: #424242; padding: 10px;"),
        )
}

/// A 64 x 64 checkerboard picture, orange and teal squares of 8 px.
fn checker_image() -> azul_core::resources::ImageRef {
    use azul_core::resources::{ImageRef, RawImage, RawImageData, RawImageFormat};
    let (w, h) = (64_usize, 64_usize);
    let mut pixels = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let orange = (x / 8 + y / 8) % 2 == 0;
            pixels.extend_from_slice(if orange { &[0xff, 0x6f, 0x00, 0xff] } else { &[0x00, 0x69, 0x5c, 0xff] });
        }
    }
    ImageRef::new_rawimage(RawImage {
        pixels: RawImageData::U8(pixels.into()),
        width: w,
        height: h,
        premultiplied_alpha: false,
        data_format: RawImageFormat::RGBA8,
        tag: Vec::new().into(),
    })
    .expect("a well-formed picture")
}

/// Builds a representative mobile UI showcase exercising WebRender's shader families (gradients,
/// rounded clips, box shadows, grayscale text, images, scroll containers, opacity groups, transforms,
/// and blur).
pub(super) fn showcase() -> Dom {
    let chip = |text: &str, colour: &str| {
        Dom::create_div_with_text(text).with_css(
            format!(
                "padding: 6px 14px; border: 2px solid {colour}; border-radius: 18px; color: {colour}; font-size: 13px; background: #ffffff;"
            )
            .as_str(),
        )
    };
    let row = |padding: &str, children: Vec<Dom>| {
        let mut row = Dom::create_div().with_css(
            format!("display: flex; flex-direction: row; gap: 10px; align-items: center; padding: {padding};").as_str(),
        );
        for child in children {
            row = row.with_child(child);
        }
        row
    };
    let rows_of_text = (0..7).fold(Dom::create_div().with_css("padding: 4px;"), |list, i| {
        list.with_child(
            Dom::create_div_with_text(format!("scroll row {i}").as_str())
                .with_css("height: 26px; font-size: 14px; color: #37474f;"),
        )
    });
    Dom::create_body()
        .with_css("margin: 0px; background: #fafafa; display: flex; flex-direction: column; gap: 12px;")
        .with_child(
            Dom::create_div_with_text("Widget Showcase").with_css(
                "padding: 16px; font-size: 22px; font-weight: bold; color: #ffffff; background: linear-gradient(to right, #6200ee, #3700b3);",
            ),
        )
        .with_child(row(
            "0px 12px",
            vec![chip("Filter", "#6200ee"), chip("Sort", "#00897b"), chip("Share", "#c2185b")],
        ))
        .with_child(
            Dom::create_div()
                .with_css("margin: 0px 12px; padding: 12px; border-radius: 12px; background: #ffffff; box-shadow: 0px 6px 16px rgba(0, 0, 0, 0.30);")
                .with_child(Dom::create_div_with_text("Card title").with_css("font-size: 18px; font-weight: bold; color: #212121;"))
                .with_child(Dom::create_div_with_text("The glyph atlas holds four sizes of text.").with_css("font-size: 14px; color: #424242;"))
                .with_child(Dom::create_div_with_text("Twelve pixel secondary text, grey.").with_css("font-size: 12px; color: #757575;"))
                .with_child(Dom::create_div_with_text("28").with_css("font-size: 28px; color: #6200ee;")),
        )
        .with_child(row(
            "0px 12px",
            vec![
                Dom::create_div().with_css("width: 90px; height: 60px; border-radius: 8px; background: linear-gradient(to bottom, #ffeb3b, #f44336);"),
                Dom::create_div().with_css("width: 90px; height: 60px; border-radius: 8px; background: radial-gradient(circle, #ffffff, #1976d2);"),
                Dom::create_image(checker_image()).with_css("width: 60px; height: 60px;"),
            ],
        ))
        .with_child(row(
            "0px 12px",
            vec![
                Dom::create_div()
                    .with_css("width: 150px; height: 90px; overflow: auto; border: 1px solid #90a4ae; background: #ffffff;")
                    .with_child(rows_of_text),
                Dom::create_div()
                    .with_css("width: 110px; height: 90px; opacity: 0.5;")
                    .with_child(Dom::create_div().with_css("width: 70px; height: 70px; background: #d32f2f;"))
                    .with_child(Dom::create_div().with_css("margin-top: -40px; margin-left: 30px; width: 70px; height: 70px; background: #1976d2;")),
            ],
        ))
        .with_child(row(
            "12px",
            vec![
                Dom::create_div_with_text("rotated")
                    .with_css("width: 90px; height: 40px; padding: 8px; transform: rotate(8deg); background: #ffe082; border-radius: 6px; font-size: 14px;"),
                Dom::create_div()
                    .with_css("width: 90px; height: 50px; margin-left: 20px; background: #3f51b5; border-radius: 10px; filter: blur(3px);"),
            ],
        ))
}

/// Verifies WebRender over OpenGL ES 3 matches the CPU render on a basic page with `#version 300 es`
/// shaders and `glClearBufferfv` depth clears.
#[test]
fn webrender_over_gles_draws_the_page_the_cpu_renderer_draws() {
    let Some(gles) = gles_or_skip("webrender_over_gles_draws_the_page_the_cpu_renderer_draws") else {
        return;
    };
    let mut session = GpuSession::new(&gles, 400.0, 200.0, 2.0).expect("a session");
    session.lay_out(page()).expect("laid out");
    let gpu = session.present().expect("a frame");
    let cpu = session.cpu().expect("the CPU frame");
    assert_same_text_page("page", &gpu, &cpu, 2 * 80);

    // The page is not blank, and it is not the white canvas under it: the squares are where they were laid out.
    let at = |x: u32, y: u32| {
        let i = ((y * gpu.width + x) * 4) as usize;
        [gpu.data()[i], gpu.data()[i + 1], gpu.data()[i + 2]]
    };
    let red = at(2 * (10 + 30), 2 * (10 + 30));
    assert!(red[0] > 180 && red[1] < 90 && red[2] < 90, "the first square is red, not {red:?}");
}

/// Verifies WebRender over OpenGL ES 3 matches the CPU render across all showcase shader families;
/// writes comparison images to `AZ_GPU_PIXELS_DIR` when set.
#[test]
fn webrender_over_gles_draws_the_widget_showcase_the_cpu_renderer_draws() {
    let Some(gles) = gles_or_skip("webrender_over_gles_draws_the_widget_showcase_the_cpu_renderer_draws") else {
        return;
    };
    let mut session = GpuSession::new(&gles, 400.0, 560.0, 2.0).expect("a session");
    session.lay_out(showcase()).expect("laid out");
    let gpu = session.present().expect("a frame");
    let cpu = session.cpu().expect("the CPU frame");
    assert_same_picture_within("showcase", &gpu, &cpu, SHOWCASE_MAX_SHARE, SHOWCASE_MAX_MEAN);
}

/// Verifies color and depth targets clear between frames so previous frame state does not leak.
#[test]
fn a_second_frame_shows_its_own_page_and_nothing_of_the_first() {
    let Some(gles) = gles_or_skip("a_second_frame_shows_its_own_page_and_nothing_of_the_first") else {
        return;
    };
    let mut session = GpuSession::new(&gles, 200.0, 100.0, 2.0).expect("a session");
    session
        .lay_out(
            Dom::create_body()
                .with_css("margin: 0px; background: #d32f2f;")
                .with_child(Dom::create_div().with_css("width: 200px; height: 100px; background: #d32f2f;")),
        )
        .expect("laid out");
    let first = session.present().expect("the first frame");
    let first_cpu = session.cpu().expect("the CPU frame");
    assert_same_picture("second-first", &first, &first_cpu);

    session
        .lay_out(
            Dom::create_body()
                .with_css("margin: 0px; background: #ffffff;")
                .with_child(Dom::create_div().with_css("width: 80px; height: 40px; background: #1976d2;")),
        )
        .expect("laid out");
    let second = session.present().expect("the second frame");
    let second_cpu = session.cpu().expect("the CPU frame");
    assert_same_picture("second-second", &second, &second_cpu);

    // The corner the blue square does not cover is white, not the red of the frame before.
    let i = (((second.height - 4) * second.width + second.width - 4) * 4) as usize;
    let corner = [second.data()[i], second.data()[i + 1], second.data()[i + 2]];
    assert!(corner.iter().all(|c| *c > 240), "the corner of the second frame is white, not {corner:?}");
}

/// A 3D view that draws into a framebuffer of its own and returns with that one still bound.
extern "C" fn leaves_its_framebuffer_bound(
    _data: azul_core::refany::RefAny,
    info: azul_layout::callbacks::RenderImageCallbackInfo,
) -> azul_core::resources::ImageRef {
    use azul_core::resources::{ImageRef, RawImageFormat};
    if let Some(gl) = info.get_gl_context().as_ref() {
        let own = gl.gen_framebuffers(1);
        gl.bind_framebuffer(glconst::FRAMEBUFFER, own.get(0).copied().expect("a framebuffer"));
    }
    ImageRef::null_image(40, 40, RawImageFormat::BGRA8, Vec::new())
}

/// The picture of the window goes to the window, also when an image callback left its own framebuffer bound.
#[test]
fn a_page_with_a_callback_that_leaves_its_framebuffer_bound_is_drawn_into_the_window() {
    let Some(gles) = gles_or_skip("a_page_with_a_callback_that_leaves_its_framebuffer_bound_is_drawn_into_the_window")
    else {
        return;
    };
    let view = azul_core::resources::ImageRef::callback(
        azul_layout::callbacks::RenderImageCallback::create(leaves_its_framebuffer_bound).to_core(),
        azul_core::refany::RefAny::new(()),
    );
    let mut session = GpuSession::new(&gles, 200.0, 100.0, 1.0).expect("a session");
    session
        .lay_out(
            Dom::create_body()
                .with_css("margin: 0px; background: #d32f2f;")
                .with_child(Dom::create_image(view).with_css("width: 40px; height: 40px;")),
        )
        .expect("laid out");
    let picture = session.present().expect("a frame");
    // The corner far from the view: the red of the page, or black when the window got no picture.
    let i = (((picture.height - 4) * picture.width + picture.width - 4) * 4) as usize;
    let corner = [picture.data()[i], picture.data()[i + 1], picture.data()[i + 2]];
    assert!(corner[0] > 180 && corner[1] < 90 && corner[2] < 90, "the corner of the page is red, not {corner:?}");
}

/// The programs of the first frame compiled ahead (`Renderer::warm_up_shaders`, what the iOS shell does before its first frame): a budget of nothing compiles one
/// program of the list per call, the list ends, and the frame after it draws the page the CPU renderer draws: the warm-up leaves no GL state behind that the frame trips over.
#[test]
fn the_programs_compiled_ahead_leave_the_first_frame_drawing_the_page() {
    let Some(gles) = gles_or_skip("the_programs_compiled_ahead_leave_the_first_frame_drawing_the_page") else {
        return;
    };
    let mut session = GpuSession::new(&gles, 400.0, 200.0, 2.0).expect("a session");
    session.lay_out(page()).expect("laid out");
    let renderer = &mut session.parts.as_mut().expect("the renderer").renderer;
    let mut calls = 1;
    while !renderer.warm_up_shaders(Duration::ZERO) {
        calls += 1;
        assert!(calls <= 60, "the list of the warm-up does not end");
    }
    assert!(calls >= 10, "a budget of nothing compiles one program per call, and the first frame of a page needs more than {calls}");
    assert!(renderer.warm_up_shaders(Duration::ZERO), "a warm-up that is done stays done");
    let gpu = session.present().expect("a frame");
    let cpu = session.cpu().expect("the CPU frame");
    assert_same_text_page("page-warmed-up", &gpu, &cpu, 2 * 80);
}

/// Verifies `AZ_GPU_FAIL` stage injection reports the failing stage cleanly and leaves the EGL
/// context usable for subsequent initialization attempts.
#[test]
fn a_failure_at_each_stage_of_the_bring_up_names_it_and_leaves_the_context_usable() {
    let Some(gles) = gles_or_skip("a_failure_at_each_stage_of_the_bring_up_names_it") else {
        return;
    };
    let gl = gles.gl();
    let attempt = |fail_at: &str| {
        let notifier = Notifier {
            new_frame_ready: Arc::new((Mutex::new(false), Condvar::new())),
            wake: None,
        };
        let params = InitParams {
            notifier,
            damage: None,
            framebuffer_px: (64, 64),
            shader_cache_dir: None,
            text: phone_text(),
        };
        init_webrender(
            &gl,
            &WindowCreateOptions::default(),
            params,
            &mut FailPlan::parse(Some(fail_at)),
        )
    };
    for stage in ["probe", "renderer", "document", "shaders"] {
        let failure = attempt(stage).expect_err("the stage was made to fail");
        assert_eq!(failure.stage.name(), stage);
        assert!(failure.cause.contains("AZ_GPU_FAIL"), "{failure:?}");
    }
    // Verify the same context initializes WebRender cleanly after four injected failures.
    let parts = attempt("").expect("the bring-up after the failures");
    let GpuParts { renderer, render_api, gl_context_ptr, .. } = parts;
    drop(render_api);
    drop(gl_context_ptr);
    renderer.deinit();
}

/// The probe reads what Mesa answers, and the bring-up keeps what the driver is: an OpenGL ES context of 3.0 or later, a
/// renderer string, a class.
#[test]
fn the_bring_up_reports_the_driver_it_ran_on() {
    let Some(gles) = gles_or_skip("the_bring_up_reports_the_driver_it_ran_on") else {
        return;
    };
    let gl = gles.gl();
    let notifier = Notifier {
        new_frame_ready: Arc::new((Mutex::new(false), Condvar::new())),
        wake: None,
    };
    // A cache directory of this test's own, new every run (the runner keeps programs of other runs in the platform's directory).
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let cache_base = std::env::temp_dir().join(format!("azul-gles-host-{}-{unique}", std::process::id()));
    let params = InitParams {
        notifier,
        damage: None,
        framebuffer_px: (64, 64),
        shader_cache_dir: Some(&cache_base),
        text: phone_text(),
    };
    let parts = init_webrender(
        &gl,
        &WindowCreateOptions::default(),
        params,
        &mut FailPlan::default(),
    )
    .expect("the bring-up");
    eprintln!("driver: {:?}", parts.info);
    assert!(parts.gles.major >= 3, "{:?}", parts.gles);
    assert!(!parts.info.renderer.is_empty() && !parts.info.version.is_empty());
    // Confirm the cache directory was created under `cache_base` and started empty.
    let used = parts.shader_cache.dir.as_ref().expect("the cache directory in use");
    assert!(used.starts_with(&cache_base), "{used:?} is not under {cache_base:?}: {:?}", parts.shader_cache);
    assert_eq!(parts.shader_cache.loaded, 0, "no program was cached yet");
    let GpuParts { renderer, render_api, gl_context_ptr, .. } = parts;
    drop(render_api);
    drop(gl_context_ptr);
    renderer.deinit();
}
