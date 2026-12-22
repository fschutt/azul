//! macOS tooltip: a borderless panel with a wrapping text field on a rounded layer.
//!
//! AppKit's built-in `NSView` tooltips require pre-registered view rects and
//! private hover timing, whereas azul decides in one place for every desktop what a
//! tooltip says, when it opens and where it stands (`azul_layout::tooltip`); this panel
//! shows what it is told, in the colours of the window's theme.

use azul_core::geom::{LogicalRect, LogicalSize};
use azul_css::props::basic::ColorU;
use azul_layout::{
    placement::{floating_frame, screen_for_anchor, tooltip_text_width, WindowToScreen},
    tooltip::{TooltipLook, TooltipView},
};
use objc2::{
    encode::{Encoding, RefEncode},
    msg_send,
    rc::Retained,
    runtime::AnyObject,
};
use objc2_app_kit::{
    NSBorderlessWindowMask, NSColor, NSFont, NSPanel, NSTextField, NSUtilityWindowMask,
    NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString};

/// How tall the text may grow when no screen is known, in points.
const FALLBACK_MAX_TEXT_HEIGHT: f64 = 600.0;

/// Wrapper for a macOS tooltip panel
pub(super) struct TooltipWindow {
    /// Tooltip panel (borderless utility window)
    panel: Retained<NSPanel>,
    /// The wrapping label showing the text; it also measures it
    text_field: Retained<NSTextField>,
    /// The look the panel wears, and the text it shows
    worn: Option<TooltipLook>,
    /// Is tooltip currently visible
    is_visible: bool,
}

impl TooltipWindow {
    /// Create the tooltip panel, hidden until [`Self::show`].
    pub(super) fn new(mtm: MainThreadMarker) -> Result<Self, String> {
        unsafe {
            // Create panel with utility window style and no title bar
            let style_mask = NSBorderlessWindowMask.0 | NSUtilityWindowMask.0;

            let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
                mtm.alloc(),
                NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, 30.0)),
                NSWindowStyleMask(style_mask),
                objc2_app_kit::NSBackingStoreType::Buffered,
                false,
            );

            // Configure panel appearance
            panel.setFloatingPanel(true);
            panel.setHidesOnDeactivate(false);
            // Transparent around the layer that draws the chip: the window server casts the shadow of
            // what is drawn, rounded corners included.
            panel.setOpaque(false);
            panel.setBackgroundColor(Some(&NSColor::clearColor()));
            panel.setLevel(objc2_app_kit::NSPopUpMenuWindowLevel);
            // A tooltip never takes the pointer: under it, the window below
            // would hear the pointer leave the control the tooltip explains.
            panel.setIgnoresMouseEvents(true);

            // A label that wraps its text at its width.
            let text_field = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
            text_field.setDrawsBackground(false);
            text_field.setSelectable(false);

            if let Some(content_view) = panel.contentView() {
                content_view.setWantsLayer(true);
                content_view.addSubview(&text_field);
            }

            Ok(Self {
                panel,
                text_field,
                worn: None,
                is_visible: false,
            })
        }
    }

    /// Show `tip`, placed in the logical coordinates of the window that `window` maps onto the
    /// screen. If the tooltip is already visible, its text and place are updated.
    pub(super) fn show(&mut self, tip: &TooltipView, window: WindowToScreen) -> Result<(), String> {
        self.wear(&tip.look);
        let screens = window.screens(&crate::desktop::display::desktop_screens());
        let screen = screen_for_anchor(tip.placement.anchor, &screens);
        // One point per logical px: the text field's points are the window's px.
        let size = self.measure(tip.text.as_str(), &tip.look, screen);
        let frame = match screen {
            Some(work_area) => floating_frame(&tip.placement, size, work_area),
            None => LogicalRect::new(tip.placement.preferred_origin(size), size),
        };
        // The frame on the screen, in global top-down points.
        let frame = window.rect(frame);
        let (width, height) = (f64::from(frame.size.width), f64::from(frame.size.height));

        // The text fills the panel less its insets; the panel's content view
        // is bottom-up, so the bottom inset is the y origin.
        let (inset_x, inset_y) = (f64::from(tip.look.padding_x), f64::from(tip.look.padding_y));
        unsafe {
            self.text_field.setFrame(NSRect::new(
                NSPoint::new(inset_x, inset_y),
                NSSize::new(
                    (width - 2.0 * inset_x).max(1.0),
                    (height - 2.0 * inset_y).max(1.0),
                ),
            ));
        }

        // AppKit takes the frame's bottom-left in bottom-up coordinates,
        // anchored at the bottom of the primary screen (`NSScreen.screens[0]`).
        let primary_height = super::primary_screen_height().unwrap_or(0.0);
        let bottom_left = NSPoint::new(
            f64::from(frame.origin.x),
            primary_height - f64::from(frame.origin.y) - height,
        );
        unsafe {
            self.panel.setAlphaValue(f64::from(tip.opacity));
            self.panel
                .setFrame_display(NSRect::new(bottom_left, NSSize::new(width, height)), true);
            self.panel.orderFront(None);
            // The window server keeps the shadow of the panel's first size otherwise.
            self.panel.invalidateShadow();
        }
        self.is_visible = true;

        Ok(())
    }

    /// Put `look` on the panel: the chip is the content view's layer.
    fn wear(&mut self, look: &TooltipLook) {
        if self.worn.as_ref() == Some(look) {
            return;
        }
        self.worn = Some(*look);
        unsafe {
            self.text_field.setTextColor(Some(&ns_color(look.text)));
            self.text_field
                .setFont(Some(&NSFont::systemFontOfSize(f64::from(look.font_size))));
            self.panel.setHasShadow(look.shadow);
            let Some(content_view) = self.panel.contentView() else {
                return;
            };
            let layer: Option<Retained<AnyObject>> = msg_send![&*content_view, layer];
            let Some(layer) = layer else {
                return;
            };
            let background = ns_color(look.background);
            let border = ns_color(look.border);
            // `CGColor` answers a CoreGraphics reference the colour object owns; the layer keeps its own.
            let background: *const CgColor = msg_send![&*background, CGColor];
            let border: *const CgColor = msg_send![&*border, CGColor];
            let _: () = msg_send![&*layer, setBackgroundColor: background];
            let _: () = msg_send![&*layer, setBorderColor: border];
            let _: () = msg_send![&*layer, setBorderWidth: f64::from(look.border_width)];
            let _: () = msg_send![&*layer, setCornerRadius: f64::from(look.radius)];
        }
    }

    /// The panel size `text` needs, measured by the text field: as wide as its
    /// longest line up to the tooltip width (less on a narrow screen), as tall
    /// as its lines wrapped at that width (at most the screen's height).
    #[allow(clippy::cast_possible_truncation)] // a tooltip's size in points
    fn measure(&self, text: &str, look: &TooltipLook, screen: Option<LogicalRect>) -> LogicalSize {
        unsafe { self.text_field.setStringValue(&NSString::from_str(text)) };
        let (inset_x, inset_y) = (f64::from(look.padding_x), f64::from(look.padding_y));
        let screen_width = screen.map_or(f32::INFINITY, |s| s.size.width);
        let max_width = f64::from(tooltip_text_width(screen_width, look.padding_x));
        let max_height = screen.map_or(FALLBACK_MAX_TEXT_HEIGHT, |s| {
            (f64::from(s.size.height) - 2.0 * inset_y).max(1.0)
        });
        let (text_width, text_height) = match unsafe { self.text_field.cell() } {
            Some(cell) => {
                // The text on one line, then wrapped at the width it may take.
                let natural = unsafe { cell.cellSize() };
                let width = natural.width.min(max_width).ceil();
                let wrapped = unsafe {
                    cell.cellSizeForBounds(NSRect::new(
                        NSPoint::new(0.0, 0.0),
                        NSSize::new(width, max_height),
                    ))
                };
                (width, wrapped.height.min(max_height).ceil())
            }
            None => (max_width, 16.0),
        };
        LogicalSize::new(
            (text_width + 2.0 * inset_x) as f32,
            (text_height + 2.0 * inset_y) as f32,
        )
    }

    /// One step of the fade, from 0 to 1.
    pub(super) fn set_opacity(&self, opacity: f32) {
        unsafe { self.panel.setAlphaValue(f64::from(opacity)) };
    }

    /// Hide the tooltip panel without destroying it so `show()` can reuse it.
    pub(super) fn hide(&mut self) -> Result<(), String> {
        if !self.is_visible {
            return Ok(());
        }

        unsafe {
            self.panel.orderOut(None);
            self.is_visible = false;
        }

        Ok(())
    }

    /// Check if tooltip is currently visible
    pub(super) fn is_visible(&self) -> bool {
        self.is_visible
    }
}

/// CoreGraphics' `CGColor`, known only by reference. A type of its own and not `c_void`: a debug build
/// checks the types of every message, and ends the program for one that differs from the method's.
#[repr(C)]
struct CgColor {
    _opaque: [u8; 0],
}

// SAFETY: the type code the runtime gives a `CGColorRef`, `^{CGColor=}`.
unsafe impl RefEncode for CgColor {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
}

/// `color` in the sRGB space it is written in.
fn ns_color(color: ColorU) -> Retained<NSColor> {
    let part = |value: u8| f64::from(value) / 255.0;
    unsafe {
        NSColor::colorWithSRGBRed_green_blue_alpha(
            part(color.r),
            part(color.g),
            part(color.b),
            part(color.a),
        )
    }
}

impl Drop for TooltipWindow {
    fn drop(&mut self) {
        unsafe {
            self.panel.close();
        }
    }
}
