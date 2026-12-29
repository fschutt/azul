//! The framebuffer a window is drawn into, kept while the image callbacks of a frame run.
//!
//! An image callback draws with the window's own GL context, mostly into a framebuffer of its own: a map that draws its
//! tiles, a 3D view. `WebRender` draws the window into whatever framebuffer is bound when its frame starts. So the binding
//! has to be the window's again after the callbacks: a callback that returns with its own framebuffer still bound would
//! receive the picture of the whole window, and the window itself would stay black.
//!
//! The same holds for the conversion to sRGB on writes (`GL_FRAMEBUFFER_SRGB`): `WebRender` draws with it off and never
//! sets it, so a callback that turns it on would make every colour of the window too bright.
//!
//! Program, textures, buffers and vertex arrays are not in here: `WebRender` binds its own at the start of a frame.

use azul_core::{
    gl::{GlContextPtr, GlType},
    glconst,
};

/// What the window is drawn into and how colours are written to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WindowTarget {
    draw_framebuffer: u32,
    read_framebuffer: u32,
    srgb: SrgbWrites,
}

/// The state of `GL_FRAMEBUFFER_SRGB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SrgbWrites {
    On,
    Off,
    /// OpenGL ES has no such switch: asking for it is an error there.
    NoSwitch,
}

impl WindowTarget {
    /// What is bound now. Called before the callbacks, with the window's context current.
    pub(crate) fn save(gl: &GlContextPtr) -> Self {
        let srgb = match gl.get_type() {
            GlType::Gles => SrgbWrites::NoSwitch,
            GlType::Gl if gl.is_enabled(glconst::FRAMEBUFFER_SRGB) != 0 => SrgbWrites::On,
            GlType::Gl => SrgbWrites::Off,
        };
        Self {
            draw_framebuffer: bound(gl, glconst::DRAW_FRAMEBUFFER_BINDING),
            read_framebuffer: bound(gl, glconst::READ_FRAMEBUFFER_BINDING),
            srgb,
        }
    }

    /// Bind it again. Called after the callbacks, with the same context current.
    pub(crate) fn restore(self, gl: &GlContextPtr) {
        gl.bind_framebuffer(glconst::DRAW_FRAMEBUFFER, self.draw_framebuffer);
        gl.bind_framebuffer(glconst::READ_FRAMEBUFFER, self.read_framebuffer);
        match self.srgb {
            SrgbWrites::On => gl.enable(glconst::FRAMEBUFFER_SRGB),
            SrgbWrites::Off => gl.disable(glconst::FRAMEBUFFER_SRGB),
            SrgbWrites::NoSwitch => {}
        }
    }
}

/// The name of the object bound to `binding` (GL returns names as signed integers).
#[allow(clippy::cast_sign_loss)]
fn bound(gl: &GlContextPtr, binding: u32) -> u32 {
    let mut name = [0_i32];
    gl.get_integer_v(binding, (&mut name[..]).into());
    name[0] as u32
}

#[cfg(test)]
#[path = "window_target_test.rs"]
mod tests;
