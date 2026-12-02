//! Pure `std` OpenGL ES context capability probe for WebRender compatibility.
//!
//! Parses `GL_VERSION` and `GL_RENDERER` strings (detecting software/emulator drivers) and checks
//! for OpenGL ES >= 3.0 with `MAX_TEXTURE_SIZE >= MIN_TEXTURE_SIZE` (2048), matching
//! `webrender/core/src/device/gl.rs` minimums.

/// The smallest `MAX_TEXTURE_SIZE` WebRender's texture cache works with (`create_webrender_instance`).
pub const MIN_TEXTURE_SIZE: i32 = 2048;

/// An OpenGL ES version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GlesVersion {
    /// The major number: 2 or 3.
    pub major: u32,
    /// The minor number.
    pub minor: u32,
}

/// Parses an OpenGL ES `GL_VERSION` string (`OpenGL ES <major>.<minor> ...` or `OpenGL ES-CM/CL 1.x`),
/// returning `None` for desktop GL or unrecognized strings.
#[must_use]
pub fn parse_gles_version(version: &str) -> Option<GlesVersion> {
    let rest = version.trim().strip_prefix("OpenGL ES")?;
    // `-CM` / `-CL` (the ES 1 profiles) follow the name without a space.
    let rest = rest.trim_start_matches(|c: char| c == '-' || c.is_ascii_uppercase());
    let number = rest.split_whitespace().next()?;
    let (major, minor) = number.split_once('.')?;
    Some(GlesVersion {
        major: major.parse().ok()?,
        minor: minor
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok()?,
    })
}

/// What kind of renderer `GL_RENDERER` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RendererClass {
    /// Software CPU rasterizer (SwiftShader, llvmpipe, softpipe, swrast).
    pub software: bool,
    /// Android emulator OpenGL ES translator (`Android Emulator...`, `goldfish`, `ranchu`),
    /// triggering WebRender emulator workarounds.
    pub emulated: bool,
}

/// Classifies `GL_RENDERER`; case does not matter.
#[must_use]
pub fn classify_renderer(renderer: &str) -> RendererClass {
    let lower = renderer.to_lowercase();
    let has = |needle: &str| lower.contains(needle);
    RendererClass {
        software: has("swiftshader")
            || has("llvmpipe")
            || has("softpipe")
            || has("swrast")
            || has("software rasterizer")
            || has("software renderer"),
        emulated: lower.starts_with("android emulator") || has("goldfish") || has("ranchu"),
    }
}

/// What the probe found out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    /// The OpenGL ES version of the context.
    pub version: GlesVersion,
    /// The kind of renderer behind it.
    pub class: RendererClass,
}

/// Checks whether the context is OpenGL ES >= 3.0 with `max_texture_size >= MIN_TEXTURE_SIZE`.
///
/// # Errors
/// Returns a diagnostic message naming the unmet WebRender requirement.
pub fn probe(version: &str, renderer: &str, max_texture_size: i32) -> Result<Probe, String> {
    let Some(parsed) = parse_gles_version(version) else {
        return Err(format!(
            "the context is not OpenGL ES (GL_VERSION is {version:?})"
        ));
    };
    if parsed.major < 3 {
        return Err(format!(
            "OpenGL ES {}.{} is too old: WebRender needs 3.0",
            parsed.major, parsed.minor
        ));
    }
    if max_texture_size < MIN_TEXTURE_SIZE {
        return Err(format!(
            "MAX_TEXTURE_SIZE is {max_texture_size}: WebRender needs {MIN_TEXTURE_SIZE}"
        ));
    }
    Ok(Probe {
        version: parsed,
        class: classify_renderer(renderer),
    })
}

/// Core OpenGL ES 3.0 functions required in the context's function table (using desktop names;
/// `glClearDepth` is omitted because ES clears depth via `glClearBufferfv`).
pub const REQUIRED_FUNCTIONS: &[&str] = &[
    "glGetString",
    "glGetStringi",
    "glGetIntegerv",
    "glGetError",
    "glCreateShader",
    "glShaderSource",
    "glCompileShader",
    "glCreateProgram",
    "glLinkProgram",
    "glUseProgram",
    "glGenVertexArrays",
    "glBindVertexArray",
    "glGenBuffers",
    "glBindBuffer",
    "glBufferData",
    "glBufferSubData",
    "glMapBufferRange",
    "glUnmapBuffer",
    "glFlushMappedBufferRange",
    "glVertexAttribPointer",
    "glVertexAttribIPointer",
    "glVertexAttribDivisor",
    "glDrawElementsInstanced",
    "glDrawElements",
    "glGenTextures",
    "glBindTexture",
    "glTexStorage2D",
    "glTexImage2D",
    "glTexSubImage2D",
    "glTexParameteri",
    "glGenFramebuffers",
    "glBindFramebuffer",
    "glFramebufferTexture2D",
    "glFramebufferRenderbuffer",
    "glBlitFramebuffer",
    "glInvalidateFramebuffer",
    "glClearBufferfv",
    "glClear",
    "glClearColor",
    "glReadPixels",
    "glFenceSync",
    "glClientWaitSync",
    "glProgramBinary",
    "glGetProgramBinary",
];

/// Normalizes a `glGetString` result onto one line by collapsing whitespace and control chars
/// (including trailing NULs, which truncate Android log lines and break exact matching).
#[must_use]
pub fn clean_driver_string(raw: &str) -> String {
    raw.split(|c: char| c.is_control() || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
#[path = "gles_probe_test.rs"]
mod tests;
