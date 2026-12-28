//! macOS eyedropper via `NSColorSampler` (10.15+).
//!
//! Uses AppKit's system color picker instead of `CGDisplayCreateImage` so no Screen Recording
//! permission (which requires an app restart) is needed. The sampler self-retains during the
//! session, and its completion block delivers the color to [`EyedropperChannel`] and wakes all windows.

use azul_css::props::basic::color::ColorU;
use azul_layout::managers::eyedropper::EyedropperChannel;
use block2::RcBlock;
use objc2_app_kit::{NSColor, NSColorSampler, NSColorSpace};

/// Start a sampling session for `request_id`, answering on the app's `channel`. Returns
/// `false` when the class is missing (pre-10.15), so the caller can fall back.
#[must_use]
pub fn start(request_id: u64, channel: &EyedropperChannel) -> bool {
    use objc2::{class, msg_send, runtime::AnyClass};
    // `NSColorSampler` is 10.15+: probe the class before touching it, the
    // way the rest of the macOS backend treats newer AppKit.
    let Some(_cls) = AnyClass::get(c"NSColorSampler") else {
        crate::plog_warn!("[eyedropper] macos: NSColorSampler unavailable (macOS < 10.15)");
        return false;
    };
    let sampler: objc2::rc::Retained<NSColorSampler> = unsafe {
        let alloc: objc2::rc::Allocated<NSColorSampler> = msg_send![class!(NSColorSampler), alloc];
        NSColorSampler::init(alloc)
    };
    let channel = channel.clone();
    let handler = RcBlock::new(move |color: *mut NSColor| {
        let picked = if color.is_null() {
            None
        } else {
            // SAFETY: AppKit passes a live NSColor (or nil, handled above).
            unsafe { srgb_components(&*color) }
        };
        crate::plog_info!("[eyedropper] macos: sampler finished: {:?}", picked);
        super::finish(&channel, request_id, picked);
        crate::desktop::shell2::macos::wake_all_windows();
    });
    unsafe {
        sampler.showSamplerWithSelectionHandler(&handler);
    }
    true
}

/// Converts `color` from its display color space to 8-bit sRGB channels.
pub(in crate::desktop) unsafe fn srgb_components(color: &NSColor) -> Option<ColorU> {
    let srgb = unsafe { NSColorSpace::sRGBColorSpace() };
    let c = unsafe { color.colorUsingColorSpace(&srgb) }?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=1 clamped
    let ch = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    unsafe {
        Some(ColorU {
            r: ch(c.redComponent()),
            g: ch(c.greenComponent()),
            b: ch(c.blueComponent()),
            a: 255,
        })
    }
}
