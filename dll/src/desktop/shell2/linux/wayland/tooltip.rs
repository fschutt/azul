//! Wayland tooltip window implemented as an ungrabbed `xdg_popup`.
//!
//! Uses `xdg_popup` (rather than `wl_subsurface`) so the compositor constrains placement to the
//! screen via [`FloatingPlacement`] without knowing window screen coordinates. The popup takes no
//! pointer/keyboard grab and sets an empty input region so pointer events pass through. The picture
//! (`cpurender::render_tooltip`) goes into a device-resolution ARGB8888 `wl_shm` buffer, scaled to
//! logical size via `wp_viewport`. A protocol has no window opacity: a step of a fade commits the
//! picture again with its pixels scaled down.

use std::{cell::Cell, ffi::c_void, rc::Rc};

use azul_core::geom::LogicalSize;
use azul_layout::{
    cpurender::{render_tooltip, AzulPixmap},
    font_traits::FontManager,
    placement::FloatingPlacement,
    tooltip::TooltipView,
};
use azul_css::props::basic::FontRef;

use super::{super::super::common::debug_server::LogCategory, defines::*, dlopen::Wayland};
use crate::log_error;

/// The tallest a tooltip's text grows when no output's size is known, in
/// logical pixels.
const FALLBACK_MAX_TEXT_HEIGHT_PX: f32 = 1000.0;
/// The buffers a tooltip has: a step of the fade goes into one the compositor does not read. It holds the
/// last one it was given, and may hold the one before it until its next frame.
const SLOTS: usize = 3;
/// What the tooltip popup's listeners need: the buffer to show on the surface
/// once the compositor has configured (and so placed) the popup.
struct PopupState {
    wayland: Rc<Wayland>,
    surface: *mut wl_surface,
    /// The buffer that shows the picture as it is now.
    buffer: Cell<*mut wl_buffer>,
    viewport: Option<*mut wp_viewport>,
    /// The surface's size in logical pixels (the viewport destination).
    logical_size: (i32, i32),
    /// The buffer's size in device pixels.
    device_size: (i32, i32),
    /// The compositor has configured the popup: its surface takes new pictures.
    configured: Cell<bool>,
    /// The compositor dismissed the popup (`popup_done`).
    dismissed: Cell<bool>,
}

/// One shown tooltip: its popup and the objects behind it.
struct TooltipPopup {
    surface: *mut wl_surface,
    xdg_surface: *mut xdg_surface,
    xdg_popup: *mut xdg_popup,
    viewport: Option<*mut wp_viewport>,
    /// Owned; freed after the popup's proxies are gone.
    state: *mut PopupState,
}

/// Tooltip window using an `xdg_popup`
pub struct TooltipWindow {
    wayland: Rc<Wayland>,
    display: *mut wl_display,
    compositor: *mut wl_compositor,
    shm: *mut wl_shm,
    xdg_wm_base: *mut xdg_wm_base,
    /// The parent window's `xdg_surface`, the popup's parent.
    parent_xdg_surface: *mut xdg_surface,
    viewporter: Option<*mut wp_viewporter>,

    /// The popup currently shown, if any.
    popup: Option<TooltipPopup>,
    /// Its picture, at full opacity.
    picture: Option<AzulPixmap>,

    // Shared memory buffer for rendering
    pool: Option<*mut wl_shm_pool>,
    /// One buffer for each slot of the pool; empty without a pool.
    buffers: Vec<*mut wl_buffer>,
    /// The slot the picture was written into last.
    slot: usize,
    /// Bytes from one slot to the next.
    slot_bytes: usize,
    data: Option<*mut u8>,
    mapped_size: usize, // Size of the mmap'd region for proper cleanup
    width: i32,
    height: i32,
    /// Row pitch in bytes of the mapped buffer (`shm::pool_layout`: padded to
    /// 256 bytes) - never `width * 4`.
    stride: i32,

    /// Whether the tooltip is currently mapped/visible.
    is_visible: bool,
}

impl TooltipWindow {
    /// Create a tooltip window anchored to `parent_xdg_surface` (hidden until [`Self::show`]).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        wayland: Rc<Wayland>,
        display: *mut wl_display,
        compositor: *mut wl_compositor,
        shm: *mut wl_shm,
        xdg_wm_base: *mut xdg_wm_base,
        parent_xdg_surface: *mut xdg_surface,
        viewporter: Option<*mut wp_viewporter>,
    ) -> Result<Self, String> {
        if compositor.is_null() {
            return Err("Compositor not available".to_string());
        }
        if shm.is_null() {
            return Err("Shared memory not available".to_string());
        }
        if xdg_wm_base.is_null() || parent_xdg_surface.is_null() {
            return Err("xdg_wm_base or the parent's xdg_surface not available".to_string());
        }
        Ok(Self {
            wayland,
            display,
            compositor,
            shm,
            xdg_wm_base,
            parent_xdg_surface,
            viewporter,
            popup: None,
            picture: None,
            pool: None,
            buffers: Vec::new(),
            slot: 0,
            slot_bytes: 0,
            data: None,
            mapped_size: 0,
            width: 0,
            height: 0,
            stride: 0,
            is_visible: false,
        })
    }

    /// Show `tip`, placed in parent-local logical coordinates, at `dpi_factor`.
    /// Recreates the popup on each call because `xdg_popup` placement is fixed at creation.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss
    )] // buffer pixels
    pub fn show(
        &mut self,
        tip: &TooltipView,
        fonts: &FontManager<FontRef>,
        dpi_factor: f32,
    ) -> Result<(), String> {
        let dpi = dpi_factor;
        self.destroy_popup();

        // The compositor keeps the popup on the screen; the text only has to
        // wrap at the tooltip width and stay within an output's height.
        let max_height = crate::desktop::display::desktop_screens()
            .iter()
            .map(|screen| screen.work_area.size.height)
            .fold(0.0_f32, f32::max);
        let max_height = if max_height > 0.0 {
            max_height
        } else {
            FALLBACK_MAX_TEXT_HEIGHT_PX
        };
        let screen = LogicalSize::new(f32::INFINITY, max_height);
        let pixmap = render_tooltip(fonts, tip, dpi, screen)?;

        let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
        if self.width != width || self.height != height || self.buffers.is_empty() {
            self.allocate_shm_buffer(width, height)?;
        }
        self.picture = Some(pixmap);
        let Some(buffer) = self.fill_next_buffer(tip.opacity) else {
            return Err("no tooltip buffer".to_string());
        };
        let logical_size = (
            ((width as f32 / dpi).ceil() as i32).max(1),
            ((height as f32 / dpi).ceil() as i32).max(1),
        );

        self.popup = Some(self.create_popup(&tip.placement, buffer, logical_size, (width, height))?);
        unsafe {
            (self.wayland.wl_display_flush)(self.display);
        }
        self.is_visible = true;
        Ok(())
    }

    /// One step of the fade, from 0 to 1.
    pub fn set_opacity(&mut self, opacity: f32) {
        let Some(buffer) = self.fill_next_buffer(opacity) else {
            return;
        };
        let Some(popup) = &self.popup else {
            return;
        };
        // SAFETY: the popup's proxies and its state live until `destroy_popup`.
        unsafe {
            let state = &*popup.state;
            state.buffer.set(buffer);
            if state.configured.get() && !state.dismissed.get() {
                show_buffer(state);
                (self.wayland.wl_display_flush)(self.display);
            }
        }
    }

    /// The picture at `opacity` into the next buffer in turn, which is the one to show.
    fn fill_next_buffer(&mut self, opacity: f32) -> Option<*mut wl_buffer> {
        let (data, picture) = (self.data?, self.picture.as_ref()?);
        let slot = (self.slot + 1) % self.buffers.len().max(1);
        let buffer = *self.buffers.get(slot)?;
        let start = slot * self.slot_bytes;
        let room = self.mapped_size.checked_sub(start)?.min(self.slot_bytes);
        let faded = (opacity < 1.0).then(|| faded(picture, opacity)).flatten();
        Self::blit_pixmap(
            // SAFETY: `start` is within the mapping: `room` bytes of it follow.
            unsafe { data.add(start) },
            room,
            self.stride,
            self.width,
            self.height,
            faded.as_ref().unwrap_or(picture),
        );
        self.slot = slot;
        Some(buffer)
    }

    /// Create the popup for a surface of `logical_size` showing `buffer`,
    /// placed by `placement`. The buffer is attached when the compositor
    /// configures the popup.
    fn create_popup(
        &self,
        placement: &FloatingPlacement,
        buffer: *mut wl_buffer,
        logical_size: (i32, i32),
        device_size: (i32, i32),
    ) -> Result<TooltipPopup, String> {
        let wayland = &self.wayland;
        unsafe {
            let positioner = (wayland.xdg_wm_base_create_positioner)(self.xdg_wm_base);
            if positioner.is_null() {
                return Err("Failed to create the tooltip's xdg_positioner".to_string());
            }
            #[allow(clippy::cast_precision_loss)] // logical pixels
            let size = LogicalSize::new(logical_size.0 as f32, logical_size.1 as f32);
            super::configure_positioner(
                wayland,
                positioner,
                placement,
                size,
            );

            let surface = (wayland.wl_compositor_create_surface)(self.compositor);
            if surface.is_null() {
                (wayland.xdg_positioner_destroy)(positioner);
                return Err("Failed to create tooltip surface".to_string());
            }
            // The pointer passes through a tooltip: an empty input region.
            let region = (wayland.wl_compositor_create_region)(self.compositor);
            if !region.is_null() {
                (wayland.wl_surface_set_input_region)(surface, region);
                (wayland.wl_region_destroy)(region);
            }
            let viewport = self
                .viewporter
                .and_then(|vpr| super::wp_viewporter_get_viewport(wayland, vpr, surface));

            let xdg_surface = (wayland.xdg_wm_base_get_xdg_surface)(self.xdg_wm_base, surface);
            if xdg_surface.is_null() {
                if let Some(vp) = viewport {
                    super::wp_viewport_destroy(wayland, vp);
                }
                (wayland.wl_surface_destroy)(surface);
                (wayland.xdg_positioner_destroy)(positioner);
                return Err("Failed to create the tooltip's xdg_surface".to_string());
            }
            let xdg_popup =
                (wayland.xdg_surface_get_popup)(xdg_surface, self.parent_xdg_surface, positioner);
            (wayland.xdg_positioner_destroy)(positioner);
            if xdg_popup.is_null() {
                destroy_xdg_surface(wayland, xdg_surface);
                if let Some(vp) = viewport {
                    super::wp_viewport_destroy(wayland, vp);
                }
                (wayland.wl_surface_destroy)(surface);
                return Err("Failed to create the tooltip's xdg_popup".to_string());
            }

            let state = Box::into_raw(Box::new(PopupState {
                wayland: wayland.clone(),
                surface,
                buffer: Cell::new(buffer),
                viewport,
                logical_size,
                device_size,
                configured: Cell::new(false),
                dismissed: Cell::new(false),
            }));
            // 'static: the proxies keep the listener pointers.
            static TOOLTIP_SURFACE_LISTENER: xdg_surface_listener = xdg_surface_listener {
                configure: tooltip_surface_configure,
            };
            static TOOLTIP_POPUP_LISTENER: xdg_popup_listener = xdg_popup_listener {
                configure: tooltip_popup_configure,
                popup_done: tooltip_popup_done,
            };
            (wayland.xdg_surface_add_listener)(
                xdg_surface,
                &TOOLTIP_SURFACE_LISTENER,
                state.cast::<c_void>(),
            );
            (wayland.xdg_popup_add_listener)(
                xdg_popup,
                &TOOLTIP_POPUP_LISTENER,
                state.cast::<c_void>(),
            );

            // No grab: a tooltip takes neither the pointer nor the keyboard.
            // The first commit carries no buffer; the compositor answers with
            // the configure that shows it.
            (wayland.wl_surface_commit)(surface);

            Ok(TooltipPopup {
                surface,
                xdg_surface,
                xdg_popup,
                viewport,
                state,
            })
        }
    }

    /// Unmap and destroy the shown popup, if any.
    fn destroy_popup(&mut self) {
        let Some(popup) = self.popup.take() else {
            return;
        };
        let wayland = &self.wayland;
        unsafe {
            // Role object, then xdg_surface, then the viewport and the
            // wl_surface, as the protocol orders it.
            (wayland.xdg_popup_destroy)(popup.xdg_popup);
            destroy_xdg_surface(wayland, popup.xdg_surface);
            if let Some(vp) = popup.viewport {
                super::wp_viewport_destroy(wayland, vp);
            }
            (wayland.wl_surface_destroy)(popup.surface);
            // No listener can fire for the destroyed proxies any more.
            drop(Box::from_raw(popup.state));
        }
    }

    /// Hide the tooltip
    pub fn hide(&mut self) -> Result<(), String> {
        self.destroy_popup();
        unsafe {
            (self.wayland.wl_display_flush)(self.display);
        }
        self.is_visible = false;
        Ok(())
    }

    /// Whether the tooltip is currently visible.
    pub fn is_visible(&self) -> bool {
        let dismissed = self
            .popup
            .as_ref()
            .is_some_and(|popup| unsafe { (*popup.state).dismissed.get() });
        self.is_visible && !dismissed
    }

    /// Allocate a shared memory buffer for tooltip rendering, through the one
    /// shm allocator (`shm.rs`: sealed memfd, page-rounded size).
    fn allocate_shm_buffer(&mut self, width: i32, height: i32) -> Result<(), String> {
        self.cleanup_buffer();

        let layout = super::shm::pool_layout(width, height, SLOTS, super::shm::page_size())
            .ok_or_else(|| "tooltip buffer too large".to_string())?;
        let stride = layout.stride; // ARGB8888, tight rows
        let size = layout.pool_bytes as i32;

        let fd = super::shm::create_shm_file("azul-tooltip", layout.pool_bytes)
            .map_err(|e| e.to_string())?;

        unsafe {
            let data = libc::mmap(
                std::ptr::null_mut(),
                size as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            ) as *mut u8;

            if data == libc::MAP_FAILED as *mut u8 {
                libc::close(fd);
                return Err("Failed to mmap shared memory".to_string());
            }

            let pool = (self.wayland.wl_shm_create_pool)(self.shm, fd, size);
            libc::close(fd);

            if pool.is_null() {
                libc::munmap(data as *mut libc::c_void, size as usize);
                return Err("Failed to create shm pool".to_string());
            }

            // Kept from here on, so that `cleanup_buffer` frees what was made when a buffer is refused.
            self.mapped_size = size as usize;
            self.pool = Some(pool);
            self.data = Some(data);
            self.slot_bytes = layout.slot_bytes;
            self.slot = 0;
            for slot in 0..SLOTS {
                let buffer = (self.wayland.wl_shm_pool_create_buffer)(
                    pool,
                    (slot * layout.slot_bytes) as i32,
                    width,
                    height,
                    stride,
                    WL_SHM_FORMAT_ARGB8888,
                );
                if buffer.is_null() {
                    self.cleanup_buffer();
                    return Err("Failed to create buffer".to_string());
                }
                self.buffers.push(buffer);
            }
            self.width = width;
            self.height = height;
            self.stride = stride;
        }

        Ok(())
    }

    /// Copy an RGBA8 [`AzulPixmap`] into the little-endian ARGB8888 (BGRA byte order) `wl_shm`
    /// buffer using the pool's padded row stride.
    fn blit_pixmap(
        data: *mut u8,
        mapped_size: usize,
        stride: i32,
        width: i32,
        height: i32,
        pixmap: &azul_layout::cpurender::AzulPixmap,
    ) {
        // SAFETY: `data` is the live mapping of `mapped_size` bytes owned by
        // this tooltip (allocate_shm_buffer), not aliased while we write.
        let dst = unsafe { core::slice::from_raw_parts_mut(data, mapped_size) };
        let (sw, sh) = (pixmap.width(), pixmap.height());
        crate::desktop::shell2::headless::copy_rgba_rects_into(
            dst,
            stride.max(0) as usize,
            pixmap.data(),
            sw as usize * 4,
            width.max(0) as usize,
            height.max(0) as usize,
            &[(0, 0, sw, sh)],
            true,
        );
    }

    /// Cleanup buffer resources
    fn cleanup_buffer(&mut self) {
        unsafe {
            for buffer in self.buffers.drain(..) {
                (self.wayland.wl_buffer_destroy)(buffer);
            }

            if let Some(pool) = self.pool.take() {
                (self.wayland.wl_shm_pool_destroy)(pool);
            }

            if let Some(data) = self.data.take() {
                // Use the stored mapped_size instead of calculating from current width/height
                // This ensures we unmap the exact size that was originally mapped
                libc::munmap(data as *mut libc::c_void, self.mapped_size);
                self.mapped_size = 0;
            }
        }
    }
}

impl Drop for TooltipWindow {
    fn drop(&mut self) {
        // The popup goes before the buffer it shows.
        self.destroy_popup();
        self.cleanup_buffer();
    }
}

/// `picture` at `opacity`: its pixels are premultiplied, so every channel shrinks alike.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // a share of a byte
fn faded(picture: &AzulPixmap, opacity: f32) -> Option<AzulPixmap> {
    let mut faded = AzulPixmap::new(picture.width(), picture.height())?;
    let opacity = opacity.clamp(0.0, 1.0);
    for (to, from) in faded.data_mut().iter_mut().zip(picture.data()) {
        *to = (f32::from(*from) * opacity).round() as u8;
    }
    Some(faded)
}

/// `xdg_surface.destroy` (opcode 0) + proxy teardown.
unsafe fn destroy_xdg_surface(wayland: &Wayland, xdg_surface: *mut xdg_surface) {
    if xdg_surface.is_null() {
        return;
    }
    type DestroyFn = unsafe extern "C" fn(*mut wl_proxy, u32);
    unsafe {
        let f: DestroyFn = std::mem::transmute(wayland.wl_proxy_marshal);
        f(xdg_surface.cast::<wl_proxy>(), 0);
        (wayland.wl_proxy_destroy)(xdg_surface.cast());
    }
}

/// The compositor configured (placed) the popup: acknowledge it and show the
/// buffer at its logical size.
extern "C" fn tooltip_surface_configure(
    data: *mut c_void,
    xdg_surface: *mut xdg_surface,
    serial: u32,
) {
    if data.is_null() {
        log_error!(LogCategory::Platform, "[tooltip] configure: null data pointer");
        return;
    }
    unsafe {
        let state = &*(data as *const PopupState);
        (state.wayland.xdg_surface_ack_configure)(xdg_surface, serial);
        state.configured.set(true);
        show_buffer(state);
    }
}

/// Attach the buffer as it is now and commit it.
unsafe fn show_buffer(state: &PopupState) {
    unsafe {
        (state.wayland.wl_surface_attach)(state.surface, state.buffer.get(), 0, 0);
        // Buffer is at device resolution; `wp_viewport` scales it to logical size for HiDPI
        // outputs (falls back to 1:1 behavior when viewporter is unavailable).
        if let Some(vp) = state.viewport {
            super::wp_viewport_set_destination(
                &state.wayland,
                vp,
                state.logical_size.0,
                state.logical_size.1,
            );
        }
        (state.wayland.wl_surface_damage)(
            state.surface,
            0,
            0,
            state.device_size.0,
            state.device_size.1,
        );
        (state.wayland.wl_surface_commit)(state.surface);
    }
}

/// The compositor's placement of the popup; the buffer is attached in the
/// `xdg_surface` configure that follows it.
extern "C" fn tooltip_popup_configure(
    _data: *mut c_void,
    _xdg_popup: *mut xdg_popup,
    _x: i32,
    _y: i32,
    _width: i32,
    _height: i32,
) {
}

/// The compositor dismissed the popup.
extern "C" fn tooltip_popup_done(data: *mut c_void, _xdg_popup: *mut xdg_popup) {
    if data.is_null() {
        return;
    }
    unsafe {
        (*(data as *const PopupState)).dismissed.set(true);
    }
}
