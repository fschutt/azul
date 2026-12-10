//! The pictures of the surfaces of a window's transient windows.
//!
//! On a desktop a popover and a sheet are windows of their own
//! ([`crate::transient::WindowPresentation::Windows`]). The frame of the window that opened them is the
//! page behind them. A picture made from that frame alone shows the page without the sheet. The screen
//! shows the sheet.
//!
//! A shell that cannot capture the screen gives the window the pixels of each surface. The headless
//! backend does it: every transient window is a window of its own there, with a CPU frame. The window
//! keeps the pictures in its [`crate::transient::TransientWindowManager`].
//! [`crate::callbacks::CallbackInfo::render_screenshot`] paints them over the frame of the page. Each
//! one stands where the window stands on the screen. The window opened last is on top.
//!
//! A window with one surface (a phone) needs none of this. Its popups are boxes inside its own frame.

use alloc::{sync::Arc, vec::Vec};

use azul_core::{dom::DomId, geom::LogicalPosition};

/// The most pictures one window keeps. A window opens a few popups at a time. The rest is cut off,
/// and the cut is said once ([`crate::transient::TransientWindowManager::set_surface_pictures`]).
pub const MAX_SURFACE_PICTURES: usize = 64;

/// The most pixels one picture has along a side. A surface is as big as a screen.
pub const MAX_SURFACE_SIDE: u32 = 16_384;

/// The pixels one surface showed in its last frame, and where it stands.
#[derive(Clone)]
pub struct SurfacePicture {
    /// The transient window of the window that shows the picture, which this picture belongs to. The
    /// picture of a window nested in a popup (a list that hangs off a sheet) belongs to the popup. The
    /// picture is shown while that window is open.
    pub owner: DomId,
    /// The top left of the surface in logical pixels of the window that shows the picture.
    pub origin: LogicalPosition,
    /// Width in device pixels.
    pub width: u32,
    /// Height in device pixels.
    pub height: u32,
    /// The frame: premultiplied RGBA, `width * height * 4` bytes. Shared, so passing the picture on to
    /// the window above copies nothing.
    pub rgba: Arc<Vec<u8>>,
}

/// Prints no pixels. A mailbox that is printed would print megabytes.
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
    /// A picture of `width` x `height` device pixels at `origin`. `None` if the frame is empty, if a
    /// side is over [`MAX_SURFACE_SIDE`], or if the bytes do not match the size.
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

    /// The same pixels for the window one level up. There they belong to `owner`. The window they
    /// hung from has its top left at `by` in that window.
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

/// Paints `pictures` over `pixmap`, in order. `dpi_factor` is the device pixels per logical pixel of
/// the window the pixmap shows. A picture that reaches past the pixmap is cut at its edge.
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
