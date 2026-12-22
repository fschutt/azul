//! X11 override-redirect tooltip window: the picture of `cpurender::render_tooltip`, uploaded with
//! `XPutImage` and positioned using `azul_layout::placement` on the anchor's XRandR monitor.
//!
//! The rounded corners are cut out with XShape, and the window's input shape is empty: the pointer
//! passes through. A fade is `_NET_WM_WINDOW_OPACITY`, which a compositing manager follows.

use std::{
    ffi::{c_char, c_int, c_uint, c_void},
    rc::Rc,
    sync::Arc,
};

use azul_core::geom::{LogicalRect, LogicalSize};
use azul_layout::{
    cpurender::{alpha_shape_rects, render_tooltip, AzulPixmap},
    placement::{floating_frame, screen_for_anchor, ScreenSize, WindowToScreen},
    tooltip::TooltipView,
};
use rust_fontconfig::FcFontCache;

use super::{
    defines::*,
    dlopen::{Xext, Xlib},
};

const TOOLTIP_INITIAL_WIDTH: u32 = 200;
const TOOLTIP_INITIAL_HEIGHT: u32 = 30;
/// The alpha from which on a pixel of a rounded corner belongs to the window.
const SHAPE_THRESHOLD: u8 = 128;
/// `ZPixmap`: the image format of 32-bit BGRA rows.
const Z_PIXMAP: i32 = 2;

/// Wrapper for an X11 tooltip window
pub struct TooltipWindow {
    /// Xlib function pointers
    xlib: Rc<Xlib>,
    /// X11 display connection
    display: *mut super::dlopen::Display,
    /// Tooltip window handle
    window: super::dlopen::Window,
    /// Graphics context the text image is put with
    gc: super::dlopen::GC,
    /// The fonts the tooltip's text is shaped with
    fc_cache: Arc<FcFontCache>,
    /// XShape, where the server and the library have it; without, the corners are square
    xext: Option<Rc<Xext>>,
    /// Is tooltip currently visible
    is_visible: bool,
}

impl TooltipWindow {
    /// Creates an unmapped override-redirect X11 tooltip window.
    pub fn new(
        xlib: Rc<Xlib>,
        display: *mut super::dlopen::Display,
        fc_cache: Arc<FcFontCache>,
    ) -> Result<Self, String> {
        unsafe {
            // Get screen and root window
            let screen = (xlib.XDefaultScreen)(display);
            let root = (xlib.XRootWindow)(display, screen);

            // Create window attributes for override-redirect
            let mut attributes: super::dlopen::XSetWindowAttributes = std::mem::zeroed();
            attributes.override_redirect = 1; // Don't let WM manage this window

            // The default visual and depth (CopyFromParent from the root), the
            // ones the text image is created in.
            let window = (xlib.XCreateWindow)(
                display,
                root,
                0,
                0,
                TOOLTIP_INITIAL_WIDTH,
                TOOLTIP_INITIAL_HEIGHT,
                0, // The rule around it is part of the picture
                CopyFromParent as i32,
                InputOutput as u32,
                std::ptr::null_mut(),
                CWOverrideRedirect,
                &mut attributes,
            );

            if window == 0 {
                return Err("Failed to create tooltip window".to_string());
            }

            let gc = (xlib.XCreateGC)(display, window, 0, std::ptr::null_mut());
            if gc.is_null() {
                (xlib.XDestroyWindow)(display, window);
                return Err("Failed to create graphics context".to_string());
            }

            let xext = Xext::new().ok().filter(|xext| {
                let (mut event_base, mut error_base) = (0, 0);
                (xext.XShapeQueryExtension)(display, &mut event_base, &mut error_base) != 0
            });
            if let Some(xext) = &xext {
                // No rectangle at all: the pointer goes to what is under the tooltip.
                (xext.XShapeCombineRectangles)(
                    display,
                    window,
                    ShapeInput,
                    0,
                    0,
                    std::ptr::null_mut(),
                    0,
                    ShapeSet,
                    YXBanded,
                );
            }

            Ok(Self {
                xlib,
                display,
                window,
                gc,
                fc_cache,
                xext,
                is_visible: false,
            })
        }
    }

    /// Show `tip`, placed in the logical coordinates of the window that `window` maps onto the root.
    /// If the tooltip is already visible, its text and place are updated.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss
    )] // screen pixels
    pub fn show(
        &mut self,
        tip: &TooltipView,
        window: WindowToScreen,
    ) -> Result<(), String> {
        let screens = window.screens(&crate::desktop::display::desktop_screens());
        let screen = screen_for_anchor(tip.placement.anchor, &screens);

        let screen_size = screen
            .map_or(LogicalSize::new(f32::INFINITY, f32::INFINITY), |screen| screen.size);
        let pixmap = render_tooltip(&self.fc_cache, tip, window.scale, screen_size)
            .ok_or_else(|| "no font to draw the tooltip's text with".to_string())?;

        let (width, height) = (pixmap.width(), pixmap.height());
        let size = window.window_size(ScreenSize::new(width as f32, height as f32));
        let frame = match screen {
            Some(work_area) => floating_frame(&tip.placement, size, work_area),
            None => LogicalRect::new(tip.placement.preferred_origin(size), size),
        };
        // The frame on the root, in physical pixels.
        let frame = window.rect(frame);
        let shown_height = (frame.size.height.round() as u32).clamp(1, height.max(1));

        // RGBA rows to the BGRA of a 24/32-bit TrueColor visual.
        let mut bgra: Vec<u8> = pixmap
            .data()
            .chunks_exact(4)
            .take(width as usize * shown_height as usize)
            .flat_map(|px| [px[2], px[1], px[0], px[3]])
            .collect();

        unsafe {
            (self.xlib.XMoveResizeWindow)(
                self.display,
                self.window,
                frame.origin.x.round() as i32,
                frame.origin.y.round() as i32,
                width.max(1),
                shown_height,
            );

            self.cut_corners(&pixmap);

            // Map and `XSync` before drawing; X11 discards output to unmapped windows and this
            // window selects no `ExposureMask`.
            if !self.is_visible {
                (self.xlib.XMapWindow)(self.display, self.window);
                (self.xlib.XSync)(self.display, 0);
                self.is_visible = true;
            }

            let screen_number = (self.xlib.XDefaultScreen)(self.display);
            let visual = (self.xlib.XDefaultVisual)(self.display, screen_number);
            let depth = (self.xlib.XDefaultDepth)(self.display, screen_number) as c_uint;
            let image = (self.xlib.XCreateImage)(
                self.display,
                visual.cast::<c_void>(),
                depth,
                Z_PIXMAP,
                0,
                bgra.as_mut_ptr().cast::<c_char>(),
                width,
                shown_height,
                32, // bitmap_pad
                0,  // bytes_per_line (0 = width * 4)
            );
            if !image.is_null() {
                (self.xlib.XPutImage)(
                    self.display,
                    self.window,
                    self.gc,
                    image,
                    0,
                    0,
                    0,
                    0,
                    width,
                    shown_height,
                );
                // The pixels are ours (`bgra`), not Xlib's to free.
                (*image).data = std::ptr::null_mut();
                (self.xlib.XDestroyImage)(image);
            }

            (self.xlib.XFlush)(self.display);
        }

        Ok(())
    }

    /// Give the window the outline of `picture`: what is transparent there is not part of it.
    fn cut_corners(&self, picture: &AzulPixmap) {
        let Some(xext) = &self.xext else {
            return;
        };
        let mut outline: Vec<XRectangle> = alpha_shape_rects(picture, SHAPE_THRESHOLD)
            .iter()
            .map(|r| XRectangle {
                x: i16::try_from(r.x).unwrap_or(i16::MAX),
                y: i16::try_from(r.y).unwrap_or(i16::MAX),
                width: u16::try_from(r.width).unwrap_or(u16::MAX),
                height: u16::try_from(r.height).unwrap_or(u16::MAX),
            })
            .collect();
        let count = c_int::try_from(outline.len()).unwrap_or(c_int::MAX);
        // SAFETY: the display and the window are this tooltip's own, and `outline` lives through the
        // call, which copies it.
        unsafe {
            (xext.XShapeCombineRectangles)(
                self.display,
                self.window,
                ShapeBounding,
                0,
                0,
                outline.as_mut_ptr(),
                count,
                ShapeSet,
                YXBanded,
            );
        }
    }

    /// One step of the fade, from 0 to 1. Before the first `show` maps the window it already counts.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a share of `u32::MAX`
    pub fn set_opacity(&mut self, opacity: f32) {
        // A CARDINAL of 32 bits is handed to Xlib as an array of `long`.
        let value = (f64::from(opacity.clamp(0.0, 1.0)) * f64::from(u32::MAX)) as std::os::raw::c_ulong;
        // SAFETY: as above; the property's data is copied by the call.
        unsafe {
            let property = (self.xlib.XInternAtom)(
                self.display,
                c"_NET_WM_WINDOW_OPACITY".as_ptr(),
                0,
            );
            let cardinal = (self.xlib.XInternAtom)(self.display, c"CARDINAL".as_ptr(), 0);
            (self.xlib.XChangeProperty)(
                self.display,
                self.window,
                property,
                cardinal,
                32,
                PropModeReplace,
                (&raw const value).cast::<u8>(),
                1,
            );
            (self.xlib.XFlush)(self.display);
        }
    }

    /// Unmaps the tooltip window without destroying it so it can be shown again.
    pub fn hide(&mut self) -> Result<(), String> {
        if !self.is_visible {
            return Ok(());
        }

        unsafe {
            (self.xlib.XUnmapWindow)(self.display, self.window);
            (self.xlib.XFlush)(self.display);
            self.is_visible = false;
        }

        Ok(())
    }

    /// Check if tooltip is currently visible
    pub fn is_visible(&self) -> bool {
        self.is_visible
    }
}

impl Drop for TooltipWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.gc.is_null() {
                (self.xlib.XFreeGC)(self.display, self.gc);
            }
            if self.window != 0 {
                (self.xlib.XDestroyWindow)(self.display, self.window);
            }
            (self.xlib.XFlush)(self.display);
        }
    }
}
