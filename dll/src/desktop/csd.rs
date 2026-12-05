//! Client-Side Decorations (CSD) titlebar and window-controls injection.
//!
//! Wraps [`azul_layout::widgets::titlebar::Titlebar`] with CSD stylesheets from `SystemStyle`
//! depending on `WindowFlags::has_decorations` and `WindowDecorations`. The Linux software
//! menu bar is injected earlier inside the user DOM by `shell2::common::layout::regenerate_layout`.

use azul_core::{dom::Dom, styled_dom::StyledDom, window::WindowDecorations};
use azul_css::system::SystemStyle;
use azul_layout::widgets::titlebar::Titlebar;

// Titlebar creation (delegates to Titlebar)

/// Create a CSD titlebar `StyledDom` with window controls using `SystemStyle`.
///
/// Builds a [`Titlebar`] in full-CSD mode (`dom_with_buttons`),
/// then styles it with the CSD stylesheet from `SystemStyle`.
pub(crate) fn create_titlebar_styled_dom(
    title: &str,
    system_style: &SystemStyle,
    icons: &azul_core::icon::SharedIconProvider,
) -> StyledDom {
    let tm = &system_style.metrics.titlebar;

    let titlebar = Titlebar::from_system_style_csd(title.into(), system_style);

    let mut dom = titlebar.dom_with_buttons(&tm.buttons, tm.button_side);
    // Resolve `<icon>` nodes before the CSS cascade because icon replacement mutates DOM structure
    // (a `StyledDom` cannot add DOM-registered SVG children afterward).
    azul_core::icon::resolve_icons_in_dom(&mut dom, icons, system_style);
    let css = system_style.create_csd_stylesheet();
    StyledDom::create(&mut dom, css)
}

// Public helpers

/// Check if CSD should be injected for a window.
///
/// CSD is injected when:
/// 1. `has_decorations` flag is true, AND
/// 2. `decorations` is set to `None` (frameless window)
#[inline]
pub(crate) fn should_inject_csd(has_decorations: bool, decorations: WindowDecorations) -> bool {
    // Never inject desktop titlebars on mobile; the OS owns system chrome on fullscreen surfaces.
    if cfg!(any(target_os = "ios", target_os = "android")) {
        return false;
    }
    has_decorations && decorations == WindowDecorations::None
}

/// Returns whether this platform requires a software title-only bar for
/// [`WindowDecorations::NoTitleAutoInject`] (currently only macOS natively draws controls
/// without a title; Windows/Linux captions always include title text).
///
/// Follows the active window system rather than OS alone (e.g., X11 on macOS uses Linux rules).
#[inline]
pub(crate) fn auto_injects_software_titlebar() -> bool {
    !(cfg!(any(
        target_os = "windows",
        target_os = "linux",
        target_os = "android",
        target_os = "ios"
    )) || crate::desktop::shell2::common::x11_host::active())
}

/// Returns whether the platform frame can show window controls without a title
/// ([`WindowDecorations::NoTitle`]).
///
/// False on Linux (Motif hints and `xdg-decoration` drop controls together with the title bar),
/// so controls are overlaid in software there.
#[inline]
pub(crate) fn frame_shows_controls_without_title() -> bool {
    !crate::desktop::shell2::common::x11_host::linux_window_rules()
}

/// Returns whether the platform frame can show a title without window controls
/// ([`WindowDecorations::NoControls`]).
///
/// False on Linux (Motif hints draw buttons with the title), so a software title-only bar is used.
#[inline]
pub(crate) fn frame_shows_title_without_controls() -> bool {
    !crate::desktop::shell2::common::x11_host::linux_window_rules()
}

/// Window chrome shape prepended or overlaid on the user DOM, used by `regenerate_layout` to
/// detect structural tree changes when decoration flags change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CsdInjection {
    /// The user's DOM is the window's DOM.
    None,
    /// Full CSD: a titlebar carrying close/minimize/maximize controls.
    Titlebar,
    /// Title-only software bar (no controls) for `NoTitleAutoInject`.
    SoftwareTitleOnly,
    /// Window controls alone overlaid on the user DOM for `NoTitle` where native frames drop them.
    ControlsOnly,
}

/// Computes the [`CsdInjection`] mode for the given decoration flags (shared by injection and
/// layout-skip checks so they stay in sync).
#[inline]
pub(crate) fn csd_injection_for(
    has_decorations: bool,
    decorations: WindowDecorations,
) -> CsdInjection {
    if should_inject_csd(has_decorations, decorations) {
        CsdInjection::Titlebar
    } else if decorations == WindowDecorations::NoTitleAutoInject
        && auto_injects_software_titlebar()
    {
        CsdInjection::SoftwareTitleOnly
    } else if decorations == WindowDecorations::NoTitle && !frame_shows_controls_without_title() {
        CsdInjection::ControlsOnly
    } else if decorations == WindowDecorations::NoControls && !frame_shows_title_without_controls() {
        CsdInjection::SoftwareTitleOnly
    } else {
        CsdInjection::None
    }
}

/// [`csd_injection_for`] for a window that may sit on a simulated device (`WindowFlags::display_preset`): a phone has no window
/// controls, so the overlay of a `NoTitle` window (`ControlsOnly`) is not drawn there. The other modes are the flags' own.
#[inline]
pub(crate) fn csd_injection_for_device(
    has_decorations: bool,
    decorations: WindowDecorations,
    simulates_device: bool,
) -> CsdInjection {
    match csd_injection_for(has_decorations, decorations) {
        CsdInjection::ControlsOnly if simulates_device => CsdInjection::None,
        other => other,
    }
}

/// [`csd_injection_changed`] for windows that may sit on a simulated device (see [`csd_injection_for_device`]).
#[inline]
pub(crate) fn csd_injection_changed_for_device(
    old: (bool, WindowDecorations, bool),
    new: (bool, WindowDecorations, bool),
) -> bool {
    csd_injection_for_device(old.0, old.1, old.2) != csd_injection_for_device(new.0, new.1, new.2)
}

/// Returns `true` if changing decoration flags alters the injected CSD tree structure (the flags alone: what the windows use is
/// [`csd_injection_changed_for_device`]).
#[cfg(test)]
#[inline]
pub(crate) fn csd_injection_changed(
    old_has_decorations: bool,
    old_decorations: WindowDecorations,
    new_has_decorations: bool,
    new_decorations: WindowDecorations,
) -> bool {
    csd_injection_for(old_has_decorations, old_decorations)
        != csd_injection_for(new_has_decorations, new_decorations)
}

/// Builds a controls-only `StyledDom` overlaid on the corner of the user DOM without claiming title width.
pub(crate) fn create_controls_only_styled_dom(
    system_style: &SystemStyle,
    icons: &azul_core::icon::SharedIconProvider,
) -> StyledDom {
    let tm = &system_style.metrics.titlebar;
    let titlebar = Titlebar::from_system_style_csd(String::new().into(), system_style);
    let mut dom = titlebar.dom_controls_only(&tm.buttons, tm.button_side);
    // Resolve icons before the cascade (see create_titlebar_styled_dom).
    azul_core::icon::resolve_icons_in_dom(&mut dom, icons, system_style);
    let css = system_style.create_csd_stylesheet();
    StyledDom::create(&mut dom, css)
}

/// Overlays controls-only chrome on top of the user DOM so `NoTitle` windows retain the full client area.
pub(crate) fn overlay_window_controls(user_dom: StyledDom, controls: StyledDom) -> StyledDom {
    let mut container_dom = Dom::create_html();
    let mut container_styled = StyledDom::create(&mut container_dom, azul_css::css::Css::empty());
    container_styled.append_child(user_dom);
    container_styled.append_child(controls);
    container_styled
}

/// Measures the titlebar area occupied by overlaid controls for `env(titlebar-area-*)`
/// (returns `TitlebarReport::Unmeasured` if measurement fails).
pub(crate) fn drawn_controls_titlebar(
    layout_window: &azul_layout::window::LayoutWindow,
    controls: &StyledDom,
    window: azul_core::geom::LogicalSize,
) -> azul_css::system::TitlebarReport {
    use azul_css::system::{TitlebarGeometry, TitlebarReport};
    layout_window
        .measure_styled_dom_shrink_to_fit(controls, window)
        .map_or(TitlebarReport::Unmeasured, |size| {
            TitlebarReport::Measured(TitlebarGeometry {
                height: size.height,
                left: 0.0,
                right: size.width,
            })
        })
}

pub(crate) fn wrap_user_dom_with_decorations(
    user_dom: StyledDom,
    window_title: &str,
    should_inject_titlebar: bool,
    system_style: &SystemStyle,
    icons: &azul_core::icon::SharedIconProvider,
) -> StyledDom {
    // Return user_dom unchanged when no titlebar is requested (menu bar is already inside `user_dom`).
    if !should_inject_titlebar {
        return user_dom;
    }

    // Use an Html root so we don't get double <body> nesting.
    let mut container_dom = Dom::create_html();
    let mut container_styled = StyledDom::create(&mut container_dom, azul_css::css::Css::empty());

    let titlebar_styled = create_titlebar_styled_dom(window_title, system_style, icons);
    container_styled.append_child(titlebar_styled);

    // Append user's content (which carries the menu bar below the titlebar).
    container_styled.append_child(user_dom);

    container_styled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_should_inject_csd() {
        assert!(should_inject_csd(true, WindowDecorations::None));
        assert!(!should_inject_csd(false, WindowDecorations::None));
        assert!(!should_inject_csd(true, WindowDecorations::Normal));
        assert!(!should_inject_csd(true, WindowDecorations::NoTitle));
        assert!(!should_inject_csd(true, WindowDecorations::NoControls));
    }

    #[test]
    fn the_injection_follows_the_flags() {
        // Mobile owns system chrome; no desktop CSD is prepended.
        let mobile = cfg!(any(target_os = "ios", target_os = "android"));

        assert_eq!(
            csd_injection_for(true, WindowDecorations::Normal),
            CsdInjection::None,
            "a server-decorated window adds nothing"
        );
        assert_eq!(
            csd_injection_for(true, WindowDecorations::None),
            if mobile {
                CsdInjection::None
            } else {
                CsdInjection::Titlebar
            },
            "frameless + has_decorations is the full CSD titlebar"
        );
        assert_eq!(
            csd_injection_for(false, WindowDecorations::None),
            CsdInjection::None,
            "frameless WITHOUT has_decorations is a bare surface by request"
        );
        assert_eq!(
            csd_injection_for(true, WindowDecorations::NoTitleAutoInject),
            if auto_injects_software_titlebar() {
                CsdInjection::SoftwareTitleOnly
            } else {
                CsdInjection::None
            },
        );
    }

    /// Verifies that decoration flips that change tree structure are detected by the pre-cascade check.
    #[test]
    fn a_reshaping_decoration_flip_is_visible() {
        use WindowDecorations::{NoTitle, NoTitleAutoInject, Normal, None as NoDeco};

        // Unchanged flags.
        assert!(!csd_injection_changed(true, Normal, true, Normal));
        assert!(!csd_injection_changed(true, NoDeco, true, NoDeco));
        // Normal -> NoControls reshapes on Linux, where the frame cannot show
        // a title without its buttons and the bar is drawn in software.
        assert_eq!(
            csd_injection_changed(true, Normal, true, WindowDecorations::NoControls),
            cfg!(target_os = "linux"),
        );

        // When a compositor declines SSD, flipping Normal -> None + has_decorations adds the CSD titlebar.
        let flip_to_csd = csd_injection_changed(true, Normal, true, NoDeco);
        #[cfg(any(target_os = "ios", target_os = "android"))]
        assert!(!flip_to_csd, "mobile never grows a desktop titlebar");
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        assert!(
            flip_to_csd,
            "Normal -> None+has_decorations grows the CSD titlebar"
        );

        // ...and flipping back removes it.
        assert_eq!(
            csd_injection_changed(true, NoDeco, true, Normal),
            flip_to_csd
        );

        // NoTitle -> NoTitleAutoInject adds the title-only bar on macOS and drops the controls overlay on Linux.
        let auto_inject_flip = csd_injection_changed(true, NoTitle, true, NoTitleAutoInject);
        #[cfg(target_os = "linux")]
        assert!(
            auto_inject_flip,
            "NoTitle carries a software controls overlay on Linux; NoTitleAutoInject does not"
        );
        #[cfg(any(target_os = "windows", target_os = "android", target_os = "ios"))]
        assert!(
            !auto_inject_flip,
            "the native caption already draws the title here — no software bar, no reshape"
        );
        #[cfg(not(any(
            target_os = "windows",
            target_os = "linux",
            target_os = "android",
            target_os = "ios"
        )))]
        assert!(
            auto_inject_flip,
            "macOS auto-injects the title-only bar, so the tree changes"
        );
    }
}

#[cfg(test)]
mod controls_only_tests {
    //! Tests that `WindowDecorations::NoTitle` and `NoControls` fall back to software chrome on
    //! Linux (where Motif hints and `xdg-decoration` cannot hide title and controls independently).

    use azul_core::window::WindowDecorations;

    use super::{
        csd_injection_for, frame_shows_controls_without_title, frame_shows_title_without_controls,
        CsdInjection,
    };

    #[test]
    fn a_no_title_window_gets_its_controls_drawn_where_the_frame_cannot() {
        let expected = if frame_shows_controls_without_title() {
            // macOS and Windows keep native controls without a title; no overlay needed.
            CsdInjection::None
        } else {
            CsdInjection::ControlsOnly
        };
        assert_eq!(csd_injection_for(true, WindowDecorations::NoTitle), expected);
        // Applies to the frame regardless of `has_decorations`.
        assert_eq!(
            csd_injection_for(false, WindowDecorations::NoTitle),
            expected
        );
    }

    #[test]
    fn linux_is_the_platform_that_cannot() {
        assert_eq!(
            frame_shows_controls_without_title(),
            !cfg!(target_os = "linux")
        );
    }

    #[test]
    fn a_no_controls_window_gets_a_title_bar_without_buttons_where_the_frame_cannot() {
        let expected = if frame_shows_title_without_controls() {
            CsdInjection::None
        } else {
            CsdInjection::SoftwareTitleOnly
        };
        assert_eq!(
            csd_injection_for(true, WindowDecorations::NoControls),
            expected
        );
    }

    #[test]
    fn a_window_on_a_simulated_phone_gets_no_window_controls() {
        use super::{csd_injection_changed_for_device, csd_injection_for_device};
        for has_decorations in [true, false] {
            assert_eq!(
                csd_injection_for_device(has_decorations, WindowDecorations::NoTitle, true),
                CsdInjection::None,
                "a phone has no window controls to overlay"
            );
            assert_eq!(
                csd_injection_for_device(has_decorations, WindowDecorations::NoTitle, false),
                csd_injection_for(has_decorations, WindowDecorations::NoTitle),
                "a desktop window is as the flags say"
            );
        }
        // the other modes do not look at the device
        for d in [
            WindowDecorations::Normal,
            WindowDecorations::NoControls,
            WindowDecorations::None,
            WindowDecorations::NoTitleAutoInject,
        ] {
            assert_eq!(csd_injection_for_device(true, d, true), csd_injection_for(true, d), "{d:?}");
        }
        // putting a window on a simulated phone (or taking it off) reshapes the tree exactly where the overlay was drawn
        let flips = csd_injection_changed_for_device(
            (true, WindowDecorations::NoTitle, false),
            (true, WindowDecorations::NoTitle, true),
        );
        assert_eq!(flips, csd_injection_for(true, WindowDecorations::NoTitle) == CsdInjection::ControlsOnly);
    }

    #[test]
    fn no_other_decoration_mode_grows_a_controls_overlay() {
        for d in [
            WindowDecorations::Normal,
            WindowDecorations::NoControls,
            WindowDecorations::None,
            WindowDecorations::NoTitleAutoInject,
        ] {
            assert_ne!(
                csd_injection_for(true, d),
                CsdInjection::ControlsOnly,
                "{d:?} asked for no such thing"
            );
        }
    }
}

#[cfg(test)]
mod icon_resolution_tests {
    //! Tests that `<icon>` nodes in window controls are resolved on the `Dom` before CSS cascade
    //! (DOM-registered SVG icons require structural replacement, unlike `VirtualView` maximize buttons).

    use azul_core::{dom::NodeType, icon::SharedIconProvider};
    use azul_css::system::SystemStyle;

    use super::{create_controls_only_styled_dom, create_titlebar_styled_dom};

    fn unresolved_icons(styled: &azul_core::styled_dom::StyledDom) -> usize {
        styled
            .node_data
            .as_ref()
            .iter()
            .filter(|n| matches!(n.get_node_type(), NodeType::Icon(_)))
            .count()
    }

    #[test]
    fn the_window_controls_carry_no_unresolved_icon_into_the_cascade() {
        let style = SystemStyle::default();
        let icons = SharedIconProvider::from_handle(azul_core::icon::IconProviderHandle::new());
        assert_eq!(
            unresolved_icons(&create_controls_only_styled_dom(&style, &icons)),
            0,
            "an <icon> that reaches the cascade can never become artwork"
        );
        assert_eq!(
            unresolved_icons(&create_titlebar_styled_dom("t", &style, &icons)),
            0,
            "the full CSD titlebar has the same law"
        );
    }
}
