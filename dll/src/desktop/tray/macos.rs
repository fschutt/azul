//! macOS system tray implementation using `NSStatusItem` (main thread only).
//!
//! Because `NSStatusBar` does not retain status items, keeping `Retained<NSStatusItem>`
//! keeps the icon visible in the menu bar and dropping it removes it.

use std::collections::HashMap;

use azul_core::tray::{TrayEvent, TrayEventType, TrayIconData, TrayIconSource};
use objc2::{rc::Retained, AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSBitmapFormat, NSBitmapImageRep, NSCellImagePosition, NSImage, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::{NSPoint, NSSize, NSString};

use super::{queue_tray_event, TrayError};
use crate::desktop::shell2::macos::menu::{
    alloc_menu_tags, take_pending_menu_actions_matching, AzulMenuTarget, MenuState,
};

/// The menu bar is ~22pt tall; 18pt is the conventional artwork box.
const ICON_POINTS: u32 = 18;
/// Render at 2x so the item is sharp on Retina. AppKit downscales for 1x
/// displays, which is always better than upscaling an 18px original.
const ICON_PIXELS: u32 = ICON_POINTS * 2;

pub(super) struct PlatformTray {
    /// Dropping this removes the item from the menu bar. See the module docs.
    item: Retained<NSStatusItem>,
    /// Owns the NSMenu and the tag -> callback map.
    menu: MenuState,
    /// Tags this tray owns, so the shared menu-action queue can be drained
    /// without stealing another window's actions.
    owned_tags: HashMap<isize, ()>,
    /// Tag assigned to the status item button so menu-less clicks route through the menu action queue as `TrayEventType::Activate`.
    activate_tag: isize,
}

impl core::fmt::Debug for PlatformTray {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("PlatformTray")
            .field("owned_tags", &self.owned_tags.len())
            .finish_non_exhaustive()
    }
}

/// Returns `true` when called on the main thread (macOS always has a system menu bar).
pub(super) fn is_available() -> bool {
    MainThreadMarker::new().is_some()
}

impl PlatformTray {
    pub(super) fn new(
        data: &TrayIconData,
        provider: &azul_core::icon::SharedIconProvider,
        font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> Result<Self, TrayError> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Err(TrayError::Platform(
                "NSStatusItem must be created on the main thread".into(),
            ));
        };

        let bar = unsafe { NSStatusBar::systemStatusBar() };
        // Variable rather than square: a square item is exactly `bar.thickness`
        // wide, which clips a wider-than-tall icon. Variable sizes to content
        // and still collapses to roughly square for a square icon.
        let item = unsafe { bar.statusItemWithLength(NSVariableStatusItemLength) };

        let mut this = Self {
            item,
            menu: MenuState::new(),
            owned_tags: HashMap::new(),
            activate_tag: alloc_menu_tags(1),
        };

        // Route icon clicks through the shared menu target so menu-less trays emit `Activate`
        // (when a menu is attached, AppKit opens it on mouse-down instead of firing this action).
        if let Some(button) = unsafe { this.item.button(mtm) } {
            let target = AzulMenuTarget::shared_instance(mtm);
            unsafe {
                button.setTarget(Some(&target));
                button.setAction(Some(objc2::sel!(menuItemAction:)));
            }
            button.setTag(this.activate_tag);
        }

        // `autosaveName` preserves menu bar placement across launches (keyed by stable `data.id`).
        unsafe {
            this.item
                .setAutosaveName(Some(&NSString::from_str(data.id.as_str())));
        }

        this.apply(data, mtm, provider, font_manager)?;
        Ok(this)
    }

    pub(super) fn update(
        &mut self,
        _old: &TrayIconData,
        new: &TrayIconData,
        provider: &azul_core::icon::SharedIconProvider,
        font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> Result<(), TrayError> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Err(TrayError::Platform(
                "NSStatusItem must be updated on the main thread".into(),
            ));
        };
        self.apply(new, mtm, provider, font_manager)
    }

    fn apply(
        &mut self,
        data: &TrayIconData,
        mtm: MainThreadMarker,
        provider: &azul_core::icon::SharedIconProvider,
        font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
    ) -> Result<(), TrayError> {
        use azul_core::tray::TrayStatus;

        // Map `TrayStatus::Passive` to `setVisible(false)` while keeping `item` retained for reactivation.
        unsafe {
            self.item
                .setVisible(!matches!(data.status, TrayStatus::Passive));
        }

        let Some(button) = (unsafe { self.item.button(mtm) }) else {
            // Documented as optional; in practice always present since 10.10.
            return Err(TrayError::Platform("NSStatusItem has no button".into()));
        };

        // Icon
        match rgba_for(data, mtm, provider, font_manager) {
            Some(image) => unsafe {
                button.setImage(Some(&image));
                button.setImagePosition(NSCellImagePosition::ImageOnly);
            },
            None => unsafe { button.setImage(None) },
        }

        // Tooltip
        unsafe {
            match data.tooltip.as_ref() {
                Some(t) => button.setToolTip(Some(&NSString::from_str(t.as_str()))),
                None => button.setToolTip(None),
            }
        }

        // Menu: when attached, AppKit opens it on mouse-down and does not fire the button action (`Activate`).
        match data.menu.as_ref() {
            Some(menu) => {
                if self.menu.update_if_changed(menu, mtm) {
                    self.owned_tags.clear();
                    // Record which tags are ours BEFORE any click can arrive,
                    // so the filtered drain never misses one.
                    for tag in self.menu.known_tags() {
                        self.owned_tags.insert(tag, ());
                    }
                }
                unsafe { self.item.setMenu(self.menu.get_nsmenu().map(|m| &**m)) };
            }
            None => {
                unsafe { self.item.setMenu(None) };
                self.owned_tags.clear();
            }
        }

        Ok(())
    }

    /// Drains pending menu and button actions owned by this tray and emits `TrayEvent`s / callbacks.
    pub(super) fn pump(&mut self) -> Vec<azul_core::menu::CoreMenuCallback> {
        // Dispatch callback items via `to_invoke` (matching window menu behavior) and queue plain items for polling.
        let mut to_invoke = Vec::new();
        let activate_tag = self.activate_tag;
        for tag in take_pending_menu_actions_matching(|t| {
            t == activate_tag || self.owned_tags.contains_key(&t)
        }) {
            if tag == activate_tag {
                // A click on the icon: the tray's own callback hears it.
                queue_tray_event(TrayEvent::simple(TrayEventType::Activate));
                continue;
            }
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let command = tag as u32;
            match self.menu_callback(command) {
                Some(cb) => to_invoke.push(cb.clone()),
                None => queue_tray_event(TrayEvent::menu_item(command)),
            }
        }
        to_invoke
    }

    /// Returns the callback registered for `command` so the caller can invoke it with a window `CallbackInfo`.
    pub(super) fn menu_callback(&self, command: u32) -> Option<&azul_core::menu::CoreMenuCallback> {
        self.menu.get_callback_for_tag(command as isize)
    }
}

/// Build an `NSImage` for the tray, or `None` if the data carries no icon.
fn rgba_for(
    data: &TrayIconData,
    mtm: MainThreadMarker,
    provider: &azul_core::icon::SharedIconProvider,
    font_manager: &azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>,
) -> Option<Retained<NSImage>> {
    let (w, h, rgba) = match data.icon {
        TrayIconSource::None => return None,
        TrayIconSource::Rgba(ref v) => {
            let img = data.best_icon(ICON_PIXELS).into_option()?;
            let _ = v;
            (img.width, img.height, img.rgba.as_ref().to_vec())
        }
        TrayIconSource::Named(ref spec) => {
            let rendered = crate::desktop::tray::render_named_icon(
                spec.as_str(),
                ICON_PIXELS,
                provider,
                font_manager,
            )?;
            (rendered.width, rendered.height, rendered.rgba)
        }
    };

    let image = nsimage_from_rgba(&rgba, w, h, ICON_POINTS, mtm)?;

    // Mark as template so AppKit tints the alpha mask for light/dark menu bars (color channels are ignored).
    unsafe { image.setTemplate(true) };
    Some(image)
}

/// Wraps straight RGBA8 pixels in an `NSImage` sized to `points` square (giving Retina 2x at `ICON_PIXELS`).
pub(crate) fn nsimage_from_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    points: u32,
    _mtm: MainThreadMarker,
) -> Option<Retained<NSImage>> {
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() != expected {
        return None;
    }

    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            // Pass NULL so AppKit allocates and owns the backing buffer instead of aliasing a Rust slice.
            core::ptr::null_mut(),
            width as isize,
            height as isize,
            8,  // bitsPerSample
            4,  // samplesPerPixel: R,G,B,A
            true,  // hasAlpha
            false, // isPlanar (interleaved)
            // Use NSDeviceRGB rather than NSCalibratedRGB to avoid color shifts on modern displays.
            objc2_app_kit::NSDeviceRGBColorSpace,
            // Straight alpha, R first in memory. Setting neither AlphaFirst nor
            // an endian flag means byte-order RGBA, which is what our renderer
            // produces.
            NSBitmapFormat::AlphaNonpremultiplied,
            (width as isize) * 4, // bytesPerRow
            32,                   // bitsPerPixel
        )
    }?;

    unsafe {
        let dst = rep.bitmapData();
        if dst.is_null() {
            return None;
        }
        core::ptr::copy_nonoverlapping(rgba.as_ptr(), dst, rgba.len());
    }

    #[allow(clippy::cast_precision_loss)] // icon sizes are small
    let pts = points as f64;
    let image = unsafe { NSImage::initWithSize(NSImage::alloc(), NSSize::new(pts, pts)) };
    unsafe { image.addRepresentation(&rep) };
    Some(image)
}
