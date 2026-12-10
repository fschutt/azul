//! The pictures of the surfaces of a window's transient windows.
//!
//! On a desktop a popover, a sheet and a menu are windows of their own
//! ([`crate::transient::WindowPresentation::Windows`]). The frame of the window that opened them is the
//! page behind them. A picture of the window that holds only that frame shows a page with the sheet
//! missing, although the screen shows the sheet.
//!
//! A shell that has no screen to capture gives the window the pixels of each surface instead: the
//! headless backend, where every transient window is a window of its own with a CPU frame. The pictures
//! sit in the window's [`crate::transient::TransientWindowManager`]. A picture of the window
//! ([`crate::callbacks::CallbackInfo::render_screenshot`]) paints them over the frame of the page, at
//! the place the window stands on the screen, in the order the app opened them: the last on top.
//!
//! A window with ONE surface (a phone) needs none of this. Its popups are boxes inside its own frame.

use alloc::{sync::Arc, vec::Vec};

use azul_core::{dom::DomId, geom::LogicalPosition};

/// The most surfaces one window keeps a picture of. A window opens a few popups at a time. More is
/// cut off and the cut is said once ([`crate::transient::TransientWindowManager::set_surface_pictures`]).
pub const MAX_SURFACE_PICTURES: usize = 64;

/// The most pixels one picture has along a side. A surface is as big as a screen.
pub const MAX_SURFACE_SIDE: u32 = 16_384;

/// The pixels one surface showed in its last frame, and where it stands.
#[derive(Clone)]
pub struct SurfacePicture {
    /// The transient window of the window that shows the picture, which the picture belongs to. A
    /// window nested in a popup (a list that hangs off a sheet) belongs to the window it hangs from in
    /// the window that opened that one. The picture is shown while that window is open.
    pub owner: DomId,
    /// The top left of the surface in logical pixels of the window that shows the picture.
    pub origin: LogicalPosition,
    /// Width in device pixels.
    pub width: u32,
    /// Height in device pixels.
    pub height: u32,
    /// The frame: premultiplied RGBA, `width * height * 4` bytes. Shared, so a window that passes the
    /// picture on to the window it hangs from copies nothing.
    pub rgba: Arc<Vec<u8>>,
}

/// Without the pixels: a mailbox or a window that is printed would print megabytes.
impl core::fmt::Debug for SurfacePicture {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SurfacePicture")
            .field("owner", &self.owner)
            .field("origin", &self.origin)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bytes", &self.rgba.len())
            .finish()
    }
}

impl SurfacePicture {
    /// A picture of `width` x `height` device pixels at `origin`. `None` for a frame that is empty,
    /// bigger than [`MAX_SURFACE_SIDE`] on a side, or has not the bytes its size says.
    #[must_use]
    pub fn new(
        owner: DomId,
        origin: LogicalPosition,
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
    ) -> Option<Self> {
        let bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|pixels| pixels.checked_mul(4))?;
        if width == 0
            || height == 0
            || width > MAX_SURFACE_SIDE
            || height > MAX_SURFACE_SIDE
            || rgba.len() != bytes
        {
            return None;
        }
        Some(Self {
            owner,
            origin,
            width,
            height,
            rgba,
        })
    }

    /// The same pixels for the window one level up: they belong to `owner` there, and the top left
    /// of the window they hung from is `by` in it.
    #[must_use]
    pub fn handed_up(&self, owner: DomId, by: LogicalPosition) -> Self {
        Self {
            owner,
            origin: LogicalPosition::new(self.origin.x + by.x, self.origin.y + by.y),
            width: self.width,
            height: self.height,
            rgba: Arc::clone(&self.rgba),
        }
    }
}

/// Paints `pictures` over `pixmap`, in order. `dpi_factor` is device pixels per logical pixel of the
/// window the pixmap is a picture of. A picture that reaches past the pixmap is cut at its edge.
#[cfg(feature = "cpurender")]
pub fn paint_surface_pictures<'a>(
    pixmap: &mut crate::cpurender::AzulPixmap,
    dpi_factor: f32,
    pictures: impl IntoIterator<Item = &'a SurfacePicture>,
) {
    for picture in pictures {
        // `as` saturates, and a NaN is 0.
        #[allow(clippy::cast_possible_truncation)]
        let (x, y) = (
            (picture.origin.x * dpi_factor).round() as i32,
            (picture.origin.y * dpi_factor).round() as i32,
        );
        crate::cpurender::blit_buffer(pixmap, &picture.rgba, picture.width, picture.height, x, y);
    }
}

/// Says that surfaces were cut off, on stderr.
pub(crate) fn say_surfaces_were_cut(kept: usize, offered: usize) {
    std::eprintln!(
        "[azul] a window keeps the pictures of {kept} transient windows at most, {offered} were \
         offered: the last ones are not in its screenshot"
    );
}

#[cfg(test)]
#[path = "transient_surface_test.rs"]
mod transient_surface_test;
