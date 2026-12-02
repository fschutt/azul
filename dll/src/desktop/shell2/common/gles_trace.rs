//! Read-only GL context state and pixel sampling helpers for diagnosing black-screen frames.

use azul_core::glconst;
use gl_context_loader::GenericGlContext;

/// The pixel at `(x, y)` of the framebuffer bound for reading, as `#rrggbbaa`.
#[must_use]
pub fn read_pixel(gl: &GenericGlContext, x: u32, y: u32) -> String {
    let mut rgba = [0_u8; 4];
    gl.read_pixels_into_buffer(
        i32::try_from(x).unwrap_or(0),
        i32::try_from(y).unwrap_or(0),
        1,
        1,
        glconst::RGBA,
        glconst::UNSIGNED_BYTE,
        &mut rgba,
    );
    format!("#{:02x}{:02x}{:02x}{:02x}", rgba[0], rgba[1], rgba[2], rgba[3])
}

/// Reads five pixels of the default framebuffer (center and four quarter points) as `#rrggbbaa`
/// after finishing pending GL commands; binds the default framebuffer (`0`) on return.
#[must_use]
pub fn sample_pixels(gl: &GenericGlContext, size: (u32, u32)) -> String {
    gl.bind_buffer(glconst::PIXEL_PACK_BUFFER, 0);
    gl.bind_framebuffer(glconst::FRAMEBUFFER, 0);
    gl.finish();
    let (w, h) = (size.0.max(4), size.1.max(4));
    format!(
        "centre {} quarters {} {} {} {}",
        read_pixel(gl, w / 2, h / 2),
        read_pixel(gl, w / 4, h / 4),
        read_pixel(gl, 3 * w / 4, h / 4),
        read_pixel(gl, w / 4, 3 * h / 4),
        read_pixel(gl, 3 * w / 4, 3 * h / 4)
    )
}

/// Formats current GL draw/read framebuffer bindings, pixel pack buffer, viewport, scissor test,
/// color mask, and framebuffer completeness status.
#[must_use]
pub fn state_line(gl: &GenericGlContext) -> String {
    let ints = |name: u32, n: usize| {
        let mut values = vec![0_i32; n];
        // SAFETY: a query that writes `n` integers into a slice of `n`.
        unsafe { gl.get_integer_v(name, &mut values) };
        values
    };
    let first = |name: u32| ints(name, 1).first().copied().unwrap_or(0);
    let mut mask = [0; 4];
    // SAFETY: a query that writes four booleans into a slice of four.
    unsafe { gl.get_boolean_v(glconst::COLOR_WRITEMASK, &mut mask) };
    format!(
        "draw framebuffer {}, read framebuffer {}, pixel pack buffer {}, viewport {:?}, scissor test {}, colour mask {:?}, framebuffer status 0x{:x}",
        first(glconst::DRAW_FRAMEBUFFER_BINDING),
        first(glconst::READ_FRAMEBUFFER_BINDING),
        first(glconst::PIXEL_PACK_BUFFER_BINDING),
        ints(glconst::VIEWPORT, 4),
        gl.is_enabled(glconst::SCISSOR_TEST) != 0,
        mask,
        gl.check_frame_buffer_status(glconst::FRAMEBUFFER)
    )
}

/// The extensions of the context that WebRender asks about, as present (`+`) or missing (`-`), and how many the driver lists: what the
/// device layer chose its formats, its upload paths and its text rendering from.
#[must_use]
pub fn extensions_line(gl: &GenericGlContext) -> String {
    const ASKED: [&str; 12] = [
        "GL_EXT_color_buffer_float",
        "GL_EXT_color_buffer_half_float",
        "GL_EXT_texture_format_BGRA8888",
        "GL_EXT_blend_func_extended",
        "GL_EXT_buffer_storage",
        "GL_EXT_texture_storage",
        "GL_EXT_copy_image",
        "GL_OES_EGL_image_external_essl3",
        "GL_KHR_blend_equation_advanced",
        "GL_KHR_debug",
        "GL_EXT_disjoint_timer_query",
        "GL_QCOM_tiled_rendering",
    ];
    let mut count = [0_i32];
    // SAFETY: a query that writes one integer into a slice of one.
    unsafe { gl.get_integer_v(glconst::NUM_EXTENSIONS, &mut count) };
    let count = u32::try_from(count[0].max(0)).unwrap_or(0);
    let names: Vec<String> = (0..count)
        .map(|i| super::gles_probe::clean_driver_string(&gl.get_string_i(glconst::EXTENSIONS, i)))
        .collect();
    let marks: Vec<String> = ASKED
        .iter()
        .map(|name| {
            let present = names.iter().any(|n| n == name);
            format!("{}{}", if present { '+' } else { '-' }, name.trim_start_matches("GL_"))
        })
        .collect();
    format!("{} extensions; {}", names.len(), marks.join(" "))
}
