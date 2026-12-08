//! The app bar of a window pushed over another one, on a shell with ONE surface (a phone).
//!
//! A second window of the app is a full-screen view pushed over the first
//! ([`crate::transient::WindowPresentation`]). A window the OS frames has a title bar and a close
//! box; a view has neither, so the engine draws what the window asked for
//! ([`azul_core::window::WindowDecorations`]):
//!
//! - `Normal` (the default): a bar with a back button and the title of the window;
//! - `NoControls`: the bar with the title;
//! - every other style: nothing. The app draws its own header, or none.
//!
//! The bar is a `position: fixed` band over the top of the window, as high as the top inset: the
//! status bar's band, and under it a row of [`VIEW_BAR_HEIGHT`] px. The row's height is part of that
//! inset ([`crate::window::LayoutWindow::effective_safe_area_insets`]), so the page of the view is
//! laid out below the bar like it is below the status bar: its DOM and its style are the app's own.
//! A fixed box is placed against the viewport the page is laid out in, which is the window less its
//! safe area: the band reaches out of it over the insets ([`ViewBarBand`]).
//!
//! The back button closes the view like the system's BACK does (the app's `CloseRequested`
//! callbacks hear it first and may keep the view). The bar is the last child of the page, so the
//! first control of the page takes the initial focus, not the back button.
//!
//! The Dom pass is idempotent: the shell runs it where the DOM is made and the styling runs it
//! again, and a bar that is in the DOM already is left as it is.

use azul_core::window::WindowDecorations;

use crate::{window::LayoutWindow, window_state::FullWindowState};

/// The height of the bar's row, under the status bar's band, in logical px (Material's top app bar).
pub const VIEW_BAR_HEIGHT: f32 = 48.0;
/// The class of the bar.
pub const VIEW_BAR_CLASS: &str = "__azul-view-bar";
/// The class of the back button.
pub const VIEW_BAR_BACK_CLASS: &str = "__azul-view-bar-back";
/// The class of the title.
pub const VIEW_BAR_TITLE_CLASS: &str = "__azul-view-bar-title";

/// Whether a pushed view of a window with these decorations shows the bar.
#[must_use]
pub const fn shows_bar(decorations: WindowDecorations) -> bool {
    matches!(
        decorations,
        WindowDecorations::Normal | WindowDecorations::NoControls
    )
}

/// Whether the bar of a window with these decorations has a back button: the OS's title bar of a
/// window without controls has no close box either.
#[must_use]
pub const fn has_back_button(decorations: WindowDecorations) -> bool {
    matches!(decorations, WindowDecorations::Normal)
}

/// Where the bar stands against the viewport the page is laid out in. A fixed box is placed against
/// that viewport - the window less its safe area - so the band that covers the status bar's band too
/// reaches out of it over the insets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewBarBand {
    /// The band's height in px: the top inset with the bar's row in it.
    pub height: f32,
    /// How far the band reaches over the top edge of the page's viewport (the root's top inset), px.
    pub reach_top: f32,
    /// The same over the left edge, px.
    pub reach_left: f32,
    /// The same over the right edge, px.
    pub reach_right: f32,
}

impl LayoutWindow {
    /// The height of the bar's row ([`VIEW_BAR_HEIGHT`]) when this window is a pushed view that
    /// shows one, else 0: the room the top inset gains ([`Self::effective_safe_area_insets`]).
    #[must_use]
    pub const fn view_bar_height(&self, window_state: &FullWindowState) -> f32 {
        if self.transient_windows.is_pushed_view() && shows_bar(window_state.flags.decorations) {
            VIEW_BAR_HEIGHT
        } else {
            0.0
        }
    }
}

#[cfg(feature = "widgets")]
mod dom {
    use alloc::{format, string::String};

    use azul_core::{
        a11y::{AccessibilityInfo, AccessibilityRole},
        callbacks::Update,
        dom::{Dom, EventFilter, HoverEventFilter, IdOrClass, TabIndex},
        refany::RefAny,
    };
    use azul_css::{props::property::CssProperty, AzString};

    use super::{ViewBarBand, VIEW_BAR_BACK_CLASS, VIEW_BAR_CLASS, VIEW_BAR_TITLE_CLASS};
    use crate::{
        callbacks::{Callback, CallbackInfo},
        transient_overlay::{append_sheet, OVERLAY_Z_INDEX},
    };

    /// The band over the top of the window: out of the flow, over the page and under the popups, reaching
    /// out of the page's viewport over the insets the page is laid out inside.
    fn band_style(band: ViewBarBand) -> String {
        format!(
            "position: fixed; top: {top}px; left: {left}px; right: {right}px; height: {height}px; \
             box-sizing: border-box; display: flex; flex-direction: column; justify-content: flex-end; \
             cursor: default; background: system:window-background; color: system:text; \
             border-bottom: 1px solid system:separator;",
            top = -band.reach_top,
            left = -band.reach_left,
            right = -band.reach_right,
            height = band.height,
        )
    }

    /// The row of the bar, under the status bar's band: the back button and the title in a line.
    const ROW_STYLE: &str = "box-sizing: border-box; display: flex; flex-direction: row; \
         align-items: center; height: 48px; flex-shrink: 0; padding-left: 0px; padding-right: 16px;";

    /// The back button: a 48 px square a finger can hit, the arrow (an icon) in the middle.
    const BACK_STYLE: &str = "box-sizing: border-box; display: flex; align-items: center; \
         justify-content: center; width: 48px; height: 48px; flex-shrink: 0; margin: 0px; \
         font-size: 24px; cursor: pointer; user-select: none;";

    /// The title: the rest of the row, one line, cut with an ellipsis.
    const TITLE_STYLE: &str = "flex-grow: 1; flex-shrink: 1; min-width: 0px; margin: 0px; \
         font-size: 18px; font-weight: 600; white-space: nowrap; overflow: hidden; \
         text-overflow: ellipsis;";

    /// What a title takes when there is no back button before it.
    const TITLE_NO_BACK_STYLE: &str = "margin-left: 16px;";

    const fn class(name: &'static str) -> IdOrClass {
        IdOrClass::Class(AzString::from_const_str(name))
    }

    /// A press on the back button: the user closes the view, as the system's BACK does.
    extern "C" fn back_pressed(_data: RefAny, mut info: CallbackInfo) -> Update {
        info.close_window();
        Update::DoNothing
    }

    /// Is a node of `dom`'s root children the bar?
    fn has_bar(dom: &Dom) -> bool {
        dom.children.as_ref().iter().any(|child| {
            child
                .root
                .get_ids_and_classes()
                .iter()
                .any(|c| c.as_class() == Some(VIEW_BAR_CLASS))
        })
    }

    fn bar_node(title: &str, back: bool, band: ViewBarBand) -> Dom {
        let mut row = Dom::create_div().with_css(ROW_STYLE);
        if back {
            row = row.with_child(
                // The arrow is an icon of the icon font: U+2190 is in no face an app bundles, and a text
                // that holds it makes the layout wait for the system's fonts.
                Dom::create_icon(AzString::from_const_str("arrow_back"))
                    .with_ids_and_classes(alloc::vec![class(VIEW_BAR_BACK_CLASS)].into())
                    .with_css(BACK_STYLE)
                    .with_tab_index(TabIndex::Auto)
                    .with_accessibility_info(AccessibilityInfo {
                        role: AccessibilityRole::PushButton,
                        accessibility_name: Some(AzString::from_const_str("Back")).into(),
                        ..Default::default()
                    })
                    .with_callback(
                        EventFilter::Hover(HoverEventFilter::Click),
                        RefAny::new(()),
                        Callback::from_ptr(back_pressed).to_core(),
                    ),
            );
        }
        if !title.is_empty() {
            // A bar without a back button keeps the inset the button would have.
            let style = if back {
                String::from(TITLE_STYLE)
            } else {
                format!("{TITLE_STYLE} {TITLE_NO_BACK_STYLE}")
            };
            row = row.with_child(
                crate::widgets::widget_p_with_text(AzString::from(String::from(title)))
                .with_ids_and_classes(alloc::vec![class(VIEW_BAR_TITLE_CLASS)].into())
                .with_css(&style),
            );
        }

        let name: Option<AzString> =
            (!title.is_empty()).then(|| AzString::from(String::from(title)));
        let mut bar = Dom::create_div()
            .with_ids_and_classes(alloc::vec![class(VIEW_BAR_CLASS)].into())
            .with_accessibility_info(AccessibilityInfo {
                role: AccessibilityRole::Toolbar,
                accessibility_name: name.into(),
                ..Default::default()
            })
            .with_child(row);
        bar.root.upsert_inline_css_property(CssProperty::const_position(
            azul_css::props::layout::LayoutPosition::Fixed,
        ));
        bar.root.upsert_inline_css_property(CssProperty::const_z_index(
            azul_css::props::layout::LayoutZIndex::Integer(OVERLAY_Z_INDEX - 1),
        ));
        // The band's geometry is the node's own (inline), over whatever the app's sheets say. The
        // numbers are of this pass: the DOM is made again when the insets move (the shell asks for
        // a pass), and the Dom pass runs on that DOM.
        append_sheet(&mut bar.root, &band_style(band));
        bar
    }

    /// Adds the bar to the end of `dom` unless it is there. Returns whether it added it.
    pub fn present_view_bar(dom: &mut Dom, title: &str, back: bool, band: ViewBarBand) -> bool {
        dom.expand_flat();
        if has_bar(dom) {
            return false;
        }
        dom.add_child(bar_node(title, back, band));
        true
    }
}

#[cfg(feature = "widgets")]
pub use dom::present_view_bar;

#[cfg(feature = "widgets")]
impl LayoutWindow {
    /// The Dom pass of the bar of a pushed view: adds it to the end of `dom` when this window is a
    /// view that shows one ([`Self::view_bar_height`]). Returns whether it added it. Idempotent.
    pub fn present_view_bar(
        &self,
        dom: &mut azul_core::dom::Dom,
        window_state: &FullWindowState,
    ) -> bool {
        if self.view_bar_height(window_state) <= 0.0 {
            return false;
        }
        // The page is laid out inside the root's insets: the band reaches out of that viewport over them.
        let [reach_top, _bottom, reach_left, reach_right] = self.root_insets(window_state);
        let band = ViewBarBand {
            height: Self::safe_area_px(&self.effective_safe_area_insets(window_state))[0],
            reach_top,
            reach_left,
            reach_right,
        };
        present_view_bar(
            dom,
            window_state.title.as_str(),
            has_back_button(window_state.flags.decorations),
            band,
        )
    }
}

#[cfg(test)]
#[path = "view_bar_test.rs"]
mod view_bar_test;

#[cfg(all(test, feature = "widgets"))]
#[path = "view_bar_back_icon_test.rs"]
mod view_bar_back_icon_test;
