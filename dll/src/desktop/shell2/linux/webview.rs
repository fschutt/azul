//! Composited `<webview>` backend on Linux (X11 and Wayland) using WPE `WebKit` via `dlopen`.
//!
//! Libraries load lazily on the first web view so apps without web views pay no startup cost and
//! machines without WPE `WebKit` still run (rendering an install hint). WPE `WebKit` renders
//! into `WPEBackend-fdo` shared-memory buffers composited as window images, avoiding GTK widget
//! embedding issues under X11/Wayland.
//!
//! `WpeWebViews` forwards ops to the `azul-webview` thread (`super::wpe_thread`), which owns
//! all `WebKit` objects on GLib's main context. EGL export, page IME, and custom cursors are
//! not implemented yet.

use azul_core::{
    events::{KeyModifiers, MouseButton},
    geom::LogicalPosition,
    resources::{ImageRef, RawImage, RawImageData, RawImageFormat},
    webview::WebViewConfig,
};
use azul_css::AzString;
use azul_layout::managers::webview::{
    WebViewId, WebViewInput, WebViewOp, WebViewPlacement, WebViewPlatform, WebViewReport,
    WebViewTransform,
};

pub use super::wpe::WPE_WEBKIT;
use super::{
    wpe,
    wpe_thread::{self, Command, Mail, Mailbox},
};
use std::ffi::CString;

use crate::desktop::{
    platform_settings::PlatformEnv,
    shell2::common::{webview::WebViewBackend, DlError},
};

/// `wl_shm` format `ARGB8888`: B, G, R, A in memory, premultiplied.
pub const SHM_FORMAT_ARGB8888: u32 = 0;
/// `wl_shm` format `XRGB8888`: B, G, R and an undefined fourth byte.
pub const SHM_FORMAT_XRGB8888: u32 = 1;

/// What a Linux window (X11 or Wayland) does with a `<webview>`: composite
/// it - WPE `WebKit` is loaded at the first one.
#[must_use]
pub const fn platform() -> WebViewPlatform {
    WebViewPlatform::Composited
}

/// What a web view shows (and `WebViewLoadFailed` says) when WPE `WebKit`
/// did not load: one line, the libraries or the function that were missing
/// and what to install - not the loader's own error text.
#[must_use]
pub fn unavailable_reason(error: &DlError) -> String {
    match error {
        DlError::LibraryNotFound { tried, .. } => format!(
            "This web view needs WPE WebKit, which did not load (tried {}). Install it: \
             libwpewebkit-2.0-1 and libwpebackend-fdo-1.0-1 on Debian and Ubuntu, wpewebkit \
             and wpebackend-fdo on Fedora and Arch.",
            tried.join(", ")
        ),
        DlError::SymbolNotFound {
            symbol, library, ..
        } => format!(
            "This web view needs WPE WebKit, but {library} has no {symbol}: it is older than \
             azul supports (WPE WebKit 2.22 or newer)."
        ),
        other => format!(
            "This web view needs WPE WebKit, which did not load: {}",
            other.to_string().replace('\n', " ")
        ),
    }
}

/// Converts a `wl_shm` frame (`ARGB8888` or `XRGB8888`, forcing opaque alpha for XRGB) into tightly packed premultiplied BGRA bytes; returns `None` on unsupported formats or short buffers.
#[must_use]
pub fn bgra_from_shm(
    width: usize,
    height: usize,
    stride: usize,
    format: u32,
    data: &[u8],
) -> Option<Vec<u8>> {
    let row = width.checked_mul(4)?;
    let opaque = match format {
        SHM_FORMAT_ARGB8888 => false,
        SHM_FORMAT_XRGB8888 => true,
        _ => return None,
    };
    if stride < row || data.len() < stride.checked_mul(height.checked_sub(1)?)? + row {
        return None;
    }
    let mut out = Vec::with_capacity(row * height);
    for y in 0..height {
        out.extend_from_slice(&data[y * stride..y * stride + row]);
    }
    if opaque {
        for pixel in out.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }
    Some(out)
}

/// A page point (CSS px) in the device pixels WPE's input events carry.
#[must_use]
#[allow(clippy::cast_possible_truncation)]
pub fn device_point(at: LogicalPosition, scale: f32) -> (i32, i32) {
    ((at.x * scale).floor() as i32, (at.y * scale).floor() as i32)
}

/// WPE's number for a button: 1 left, 2 right, 3 middle (the evdev order).
#[must_use]
pub const fn wpe_button(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 3,
        MouseButton::Other(n) => n as u32,
    }
}

/// WPE's modifier mask (`enum wpe_input_modifier`): the keys held and the
/// buttons held (button N is bit 19 + N).
#[must_use]
pub fn wpe_modifiers(keys: KeyModifiers, buttons: &[MouseButton]) -> u32 {
    let mut mask = 0;
    if keys.ctrl {
        mask |= 1 << 0;
    }
    if keys.shift {
        mask |= 1 << 1;
    }
    if keys.alt {
        mask |= 1 << 2;
    }
    if keys.meta {
        mask |= 1 << 3;
    }
    for button in buttons {
        let n = wpe_button(*button);
        if (1..=5).contains(&n) {
            mask |= 1 << (19 + n);
        }
    }
    mask
}

/// A wheel `delta` (logical px, positive `y` scrolls the content up - the
/// page down) as WPE's smooth 2D axes: device pixels, positive towards the
/// page's top-left.
#[must_use]
pub fn wheel_axes(delta: LogicalPosition, scale: f32) -> (f64, f64) {
    (-f64::from(delta.x * scale), -f64::from(delta.y * scale))
}

/// Returns `true` for cancelled navigations (`WEBKIT_NETWORK_ERROR_CANCELLED` / `FRAME_LOAD_INTERRUPTED_BY_POLICY_CHANGE`) rather than real load errors.
#[must_use]
pub fn is_quiet_failure(domain: &str, code: i32) -> bool {
    matches!((domain, code), ("WebKitNetworkError", 302) | ("WebKitPolicyError", 102))
}

/// The web views of one Linux window: the ops go to the `azul-webview`
/// thread, its reports and frames come back through the window's mail.
pub struct WpeWebViews {
    mailbox: Mailbox,
    scale: f32,
    /// The thread knows this window's scale.
    scale_sent: bool,
    /// The app's persistent web data and cache directories, handed to the thread when this
    /// window is the first to start it.
    directories: (CString, CString),
}

impl WpeWebViews {
    /// Creates a webview backend at `scale` without loading WPE `WebKit` until the first view is created.
    #[must_use]
    pub fn new(scale: f32, env: &PlatformEnv) -> Self {
        Self {
            mailbox: Mailbox::default(),
            scale,
            scale_sent: false,
            directories: wpe_thread::persistent_directories(env),
        }
    }

    /// The window's scale changed (it moved to another monitor).
    pub fn set_scale(&mut self, scale: f32) {
        if (scale - self.scale).abs() > f32::EPSILON {
            self.scale = scale;
            if self.scale_sent {
                wpe_thread::send(&self.mailbox, Command::Scale(scale));
            }
        }
    }

    fn op(&self, op: WebViewOp) {
        wpe_thread::send(&self.mailbox, Command::Op(op));
    }

    fn take<T>(&self, part: impl FnOnce(&mut Mail) -> T) -> Option<T> {
        self.mailbox.lock().ok().map(|mut mail| part(&mut mail))
    }
}

impl WebViewBackend for WpeWebViews {
    fn create(&mut self, id: WebViewId, config: WebViewConfig, src: &str) -> Result<(), String> {
        wpe::wpe().map_err(|e| unavailable_reason(&e))?;
        wpe_thread::start(self.directories.clone())?;
        if !self.scale_sent {
            self.scale_sent = true;
            wpe_thread::send(&self.mailbox, Command::Scale(self.scale));
        }
        self.op(WebViewOp::Create {
            id,
            config,
            src: AzString::from(src),
        });
        Ok(())
    }
    fn place(&mut self, id: WebViewId, placement: &WebViewPlacement) {
        self.op(WebViewOp::Place {
            id,
            placement: *placement,
        });
    }
    fn transform(&mut self, id: WebViewId, transform: &WebViewTransform) {
        self.op(WebViewOp::Transform {
            id,
            transform: *transform,
        });
    }
    fn input(&mut self, id: WebViewId, input: &WebViewInput) {
        self.op(WebViewOp::Input {
            id,
            input: input.clone(),
        });
    }
    fn navigate(&mut self, id: WebViewId, url: &str) {
        self.op(WebViewOp::Navigate {
            id,
            url: AzString::from(url),
        });
    }
    fn reload(&mut self, id: WebViewId) {
        self.op(WebViewOp::Reload { id });
    }
    fn go_back(&mut self, id: WebViewId) {
        self.op(WebViewOp::GoBack { id });
    }
    fn decide_navigation(&mut self, id: WebViewId, request: u64, allow: bool) {
        wpe_thread::send(&self.mailbox, Command::Decide { id, request, allow });
    }
    fn destroy(&mut self, id: WebViewId) {
        self.op(WebViewOp::Destroy { id });
    }
    fn poll_reports(&mut self) -> Vec<WebViewReport> {
        self.take(|mail| core::mem::take(&mut mail.reports)).unwrap_or_default()
    }
    fn poll_frames(&mut self) -> Vec<(WebViewId, ImageRef)> {
        let frames = self
            .take(|mail| core::mem::take(&mut mail.frames))
            .unwrap_or_default();
        frames
            .into_iter()
            .filter_map(|(id, frame)| {
                ImageRef::new_rawimage(RawImage {
                    pixels: RawImageData::U8(frame.pixels.into()),
                    width: frame.width,
                    height: frame.height,
                    premultiplied_alpha: true,
                    data_format: RawImageFormat::BGRA8,
                    tag: Vec::new().into(),
                })
                .map(|image| (id, image))
            })
            .collect()
    }
}

impl Drop for WpeWebViews {
    fn drop(&mut self) {
        // The window's views go with it, on the thread that owns them.
        wpe_thread::send(&self.mailbox, Command::Forget);
    }
}
