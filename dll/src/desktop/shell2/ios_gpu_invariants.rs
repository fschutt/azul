//! Source-text invariant tests verifying iOS GPU lifecycle, dynamic `OpenGLES.framework` loading, CPU isolation, and background GL silence.

const GL: &str = include_str!("ios/gl.rs");
const GPU: &str = include_str!("ios/gpu.rs");
const SHELL: &str = include_str!("ios/mod.rs");

/// The text of the function that begins with `signature`: from there to the brace that closes it, comments and
/// string literals skipped.
fn function_body<'a>(source: &'a str, signature: &str) -> &'a str {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` is not in the source"));
    let bytes = source.as_bytes();
    let (mut i, mut depth, mut opened) = (start + signature.len(), 0_i32, false);
    // the signature's own text has no brace; a `{` after it opens the body
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'{' => {
                depth += 1;
                opened = true;
            }
            b'}' => {
                depth -= 1;
                if opened && depth == 0 {
                    return &source[start..=i];
                }
            }
            _ => {}
        }
        i += 1;
    }
    &source[start..]
}

/// The part of `source` between two markers.
fn between<'a>(source: &'a str, from: &str, to: &str) -> &'a str {
    let start = source
        .find(from)
        .unwrap_or_else(|| panic!("`{from}` is not in the source"));
    let rest = &source[start..];
    let end = rest[from.len()..]
        .find(to)
        .map_or(rest.len(), |at| at + from.len());
    &rest[..end]
}

/// Ensures `OpenGLES.framework` is opened via `dlopen` (`ManuallyDrop`) rather than linked or unloaded (`dlclose`).
///
/// Mutation: a `#[link(name = "OpenGLES", kind = "framework")]`; a library that is dropped.
#[test]
fn opengles_is_opened_by_path_and_neither_linked_nor_closed() {
    for (name, text) in [("gl.rs", GL), ("gpu.rs", GPU), ("mod.rs", SHELL)] {
        assert!(
            !text.contains("name = \"OpenGLES\""),
            "{name} links OpenGLES.framework"
        );
        assert!(!text.contains("dlclose"), "{name} closes a library");
    }
    assert!(
        GL.contains("libloading::Library::new(OPENGLES_PATH)"),
        "the framework is opened by its path"
    );
    assert!(
        GL.contains("ManuallyDrop<libloading::Library>"),
        "the opened framework is never dropped (dlclose)"
    );
    assert!(GL.contains("/System/Library/Frameworks/OpenGLES.framework/OpenGLES"));
}

/// The context is OpenGL ES 3.0 only: no other API is asked for, so a device without it falls back instead of
/// handing WebRender a context it cannot run on.
#[test]
fn the_context_is_opengl_es_3_only() {
    assert!(GL.contains("const EAGL_RENDERING_API_OPENGLES3: usize = 3;"));
    assert_eq!(
        GL.matches("msg_send![allocated, initWithAPI:").count(),
        1,
        "one way to make a context, ES 3.0, and no fallback to ES 2.0"
    );
}

/// Ensures every required UIKit lifecycle callback forwards its event to the GPU lifecycle machine.
///
/// Mutation: a handler omitting its lifecycle event.
#[test]
fn the_uikit_lifecycle_reaches_the_machine() {
    for (handler, event) in [
        (
            "extern \"C\" fn app_will_resign_active",
            "gpu_event(gpu_lifecycle::Event::Paused)",
        ),
        (
            "extern \"C\" fn app_did_enter_background",
            "gpu_event(gpu_lifecycle::Event::Backgrounded)",
        ),
        (
            "extern \"C\" fn app_did_become_active",
            "gpu_event(gpu_lifecycle::Event::Resumed)",
        ),
        (
            "extern \"C\" fn app_did_receive_memory_warning",
            "gpu_memory_warning()",
        ),
        (
            "extern \"C\" fn app_will_terminate",
            "gpu_event(gpu_lifecycle::Event::Shutdown)",
        ),
        ("pub fn close", "gpu_event(gpu_lifecycle::Event::Shutdown)"),
        ("extern \"C\" fn layout_subviews", "gpu_resized()"),
    ] {
        assert!(
            function_body(SHELL, handler).contains(event),
            "{handler} must tell the GPU path: {event}"
        );
    }
}

/// Ensures GPU windows skip CPU `displayLayer:` rasterization, Core Animation display requests, and CPU raster passes.
///
/// Mutation: a GPU window whose `displayLayer:` still rasters on the CPU.
#[test]
fn a_gpu_window_is_not_drawn_by_the_cpu_path() {
    let display_layer = function_body(SHELL, "extern \"C\" fn display_layer");
    let guard = display_layer
        .find("window.backend == RenderBackend::Gpu")
        .expect("display_layer names the GPU backend");
    // the frame function (the CPU path's whole work: the web views' pump, the layout, the raster, the blit) is what
    // `displayLayer:` hands the frame to, and the display tick calls it for a CPU window too
    let first_work = display_layer
        .find("present_pending_frame(")
        .expect("display_layer hands the frame to the one frame function");
    assert!(guard < first_work, "the GPU window leaves displayLayer: before any work");
    assert!(
        function_body(SHELL, "fn present_pending_frame").contains("pump_webviews_if_any"),
        "the frame function pumps the web views first"
    );

    let present = function_body(SHELL, "pub fn present");
    let guard = present
        .find("RenderBackend::Gpu")
        .expect("present names the GPU backend");
    let request = present
        .find("request_display(")
        .expect("present asks for a display pass (of the view's layer)");
    assert!(guard < request, "a GPU window asks for no display pass");

    let layout = function_body(SHELL, "pub fn regenerate_layout_inner");
    assert!(layout.contains("self.gpu_send_frame()"), "a GPU window sends its frame");
    assert!(
        layout.contains("if self.backend == RenderBackend::Cpu"),
        "the CPU raster is for the CPU backend"
    );

    let tick = function_body(SHELL, "extern \"C\" fn display_tick");
    assert!(
        tick.contains("window.backend == RenderBackend::Gpu") && tick.contains("window.gpu_tick()"),
        "the display tick draws a GPU window"
    );
}

/// Ensures `Action::AbandonGl` leaks GL objects without issuing GL commands or deallocators.
///
/// Mutation: an `AbandonGl` arm that deletes GL objects.
#[test]
fn abandoning_gl_issues_no_gl_command() {
    let abandon = between(GPU, "Action::AbandonGl => {", "Action::FallBackToCpu");
    for forbidden in [
        ".finish()",
        ".destroy()",
        "deinit_renderer",
        "make_current",
        ".bind(",
        "notify_memory_pressure",
    ] {
        assert!(
            !abandon.contains(forbidden),
            "the AbandonGl arm must not call `{forbidden}`"
        );
    }
    assert!(abandon.contains("std::mem::forget(renderer)"), "the renderer is leaked");
    assert!(abandon.contains(".abandon()"), "the drawable is abandoned");
    assert!(abandon.contains(".leak()"), "the context is leaked");
}

/// Stopping the frames pauses the shell's display link, starting them runs it: the machine's pause is the
/// shell's pause, not a second clock.
#[test]
fn the_machines_frames_are_the_shells_display_link() {
    let stop = between(GPU, "Action::StopFrames => {", "Action::StartFrames");
    assert!(stop.contains("set_display_link_paused(true)"));
    let start = between(GPU, "Action::StartFrames => {", "Action::Finish");
    assert!(start.contains("set_display_link_paused(false)"));
}

/// A GPU frame is drawn only when the machine says so (`Event::Frame` answered by `Present`), never from a
/// handler of UIKit's: the tick asks, and every `Present` goes through the executor.
#[test]
fn a_gpu_frame_is_asked_of_the_machine() {
    let tick = function_body(GPU, "pub(super) fn gpu_tick");
    assert!(tick.contains("self.gpu_event(Event::Frame)"));
    assert!(tick.contains("Phase::Ready"), "nothing is drawn unless the machine is ready");
    // the only caller of the frame is the executor's `Present` arm
    assert_eq!(GPU.matches("self.gpu_draw_frame()").count(), 1);
}

/// Ensures both CPU and GPU render paths record frame presentation in `present_log`.
///
/// Mutation: a renderer presenting without recording to `present_log`.
#[test]
fn both_renderers_note_their_presents() {
    // the CPU present notes in the blit that ends `present_pending_frame` (the GPU path's warm-up picture goes through it too)
    assert!(function_body(SHELL, "fn present_pending_frame").contains("blit_last_frame(window, layer);"));
    assert!(function_body(SHELL, "fn blit_last_frame").contains("present_log.note(None)"));
    assert!(function_body(GPU, "fn gpu_draw_frame").contains("present_log.note(Some(render_us))"));
}

/// The one line the QA harness reads is written by the decision, not composed by hand in the shell.
#[test]
fn the_render_line_comes_from_the_decision() {
    assert!(GPU.contains("decision.render_line()"));
    assert!(GPU.contains("decision.fallback_line()"));
    assert!(
        !GPU.contains("\"[render] backend="),
        "the line's words live in gpu_select::Decision::render_line"
    );
}

/// Ensures `GL_ALLOWED` / `GL_STOPPED` QA markers bracket `gpu_perform_all` in execution order.
///
/// Mutation: markers emitted out of order relative to GL commands.
#[test]
fn the_console_orders_the_gl_commands_around_the_background() {
    let body = function_body(GPU, "pub(super) fn gpu_event");
    let perform = body
        .find("self.gpu_perform_all(actions)")
        .expect("the actions are performed");
    let allowed = body
        .find("[iOS GPU] GL commands allowed again (")
        .expect("the line that allows the commands is written");
    let stopped = body
        .find("[iOS GPU] GL commands stopped (")
        .expect("the line that ends the commands is written");
    assert!(allowed < perform, "`allowed again` comes before the actions that use GL");
    assert!(stopped > perform, "`stopped` comes after the last action that uses GL");
}

/// Ensures `create_webrender_instance` and `renderer.render` are wrapped in `catch_unwind` (when unwinding is enabled) so panics trigger CPU fallback rather than aborting `display_tick`.
///
/// Mutation: either call made without `catch_unwind`.
#[test]
fn a_webrender_panic_is_a_failed_stage_not_the_end_of_the_app() {
    let build = function_body(GPU, "fn gpu_build_renderer");
    assert!(build.contains("catch_unwind"), "create_webrender_instance is not guarded");
    assert!(
        build.find("catch_unwind").unwrap() < build.find("create_webrender_instance").unwrap(),
        "the guard comes before the call"
    );
    let draw = function_body(GPU, "fn gpu_draw_frame");
    assert!(draw.contains("catch_unwind"), "renderer.render is not guarded");
    assert!(
        draw.find("catch_unwind").unwrap() < draw.find("renderer.render(").unwrap(),
        "the guard comes before the call"
    );
}
