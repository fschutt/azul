//! The text of a title bar keeps to its bar at every system text size.
//!
//! The bar is a box of a fixed height in px (28 to 32 on a desktop) and its title is a font size in px: at the largest text size of a phone
//! (iOS accessibility size 5, a factor of 3.1) the title would be three times its size and clipped by the bar. The bar is chrome, so its root
//! caps the text size at the chrome's factor (`chrome_text_cap`, the custom property `--azul-text-scale-max`, which inherits), as the rail of
//! a sidebar and the pills of a tab strip do. The cascade answers it here, with the window's text size set the way a window sets it.

use azul_core::{dom::NodeId, styled_dom::StyledDom};
use azul_css::{accessibility::AccessibilityPreferences, dynamic_selector::DynamicSelectorContext};

use super::*;
use crate::{
    solver3::getters::get_element_font_size,
    widgets::{sidebar_layout::CHROME_TEXT_SCALE_MAX, themes::UiTheme},
};

const SCALES: [f32; 4] = [1.0, 1.3, 2.0, 3.0];
const THEMES: [UiTheme; 2] = [UiTheme::Flat, UiTheme::Flora];

/// The font size, in px, of the first node of `dom` that has the class `class` (the bar's root is the first node), in a window whose user
/// chose the text size `scale`.
fn font_size_of_class(dom: Dom, class: &str, scale: f32) -> f32 {
    let mut styled = StyledDom::create_from_dom(dom);
    let mut preferences = AccessibilityPreferences::default();
    preferences.set_text_scale(scale);
    styled.set_dynamic_selector_context(DynamicSelectorContext {
        preferences,
        ..DynamicSelectorContext::default()
    });
    let node = (0..styled.node_data.as_ref().len())
        .map(NodeId::new)
        .find(|n| {
            styled.node_data.as_container()[*n]
                .get_ids_and_classes()
                .iter()
                .any(|c| matches!(c.as_class(), Some(s) if s == class))
        })
        .unwrap_or_else(|| panic!("a node of class {class}"));
    get_element_font_size(&styled, node, &styled.get_styled_node_state(&node))
}

/// What the bar of `class` draws at each of the text sizes, held against what it draws at 1.0: it follows the user's size up to the chrome's
/// cap, and no further.
fn assert_capped(build: &dyn Fn() -> Dom, class: &str, what: &str) {
    let base = font_size_of_class(build(), class, 1.0);
    assert!(base > 0.0, "{what}: the font size at 1.0: {base}");
    for scale in SCALES {
        let size = font_size_of_class(build(), class, scale);
        let expected = base * scale.min(CHROME_TEXT_SCALE_MAX);
        assert!(
            (size - expected).abs() < 0.01,
            "{what} at the text size {scale}: {size} px, the bar's {base} px grown by at most {CHROME_TEXT_SCALE_MAX} is {expected}"
        );
    }
}

#[test]
fn the_title_of_a_title_only_bar_does_not_grow_past_the_chrome_cap() {
    for theme in THEMES {
        let build = || Titlebar::create(AzString::from("Window")).with_theme(theme).dom();
        assert_capped(&build, "csd-title", &format!("the title, {theme:?}"));
    }
}

#[test]
fn the_title_of_a_bar_with_window_controls_does_not_grow_past_the_chrome_cap() {
    for theme in THEMES {
        for side in [TitlebarButtonSide::Left, TitlebarButtonSide::Right] {
            let build = || {
                Titlebar::create(AzString::from("Window"))
                    .with_theme(theme)
                    .dom_with_buttons(&TitlebarButtons::default(), side)
            };
            assert_capped(&build, "csd-title", &format!("the title with controls on the {side:?}, {theme:?}"));
        }
    }
}

/// The overlay of a window without a title is the controls and nothing else: its root holds the glyphs of the buttons, and the cap is on it.
#[test]
fn the_controls_of_a_bar_without_a_title_do_not_grow_past_the_chrome_cap() {
    for theme in THEMES {
        let build = || {
            Titlebar::create(AzString::from(""))
                .with_theme(theme)
                .dom_controls_only(&TitlebarButtons::default(), TitlebarButtonSide::Right)
        };
        assert_capped(&build, "csd-controls-only", &format!("the controls, {theme:?}"));
    }
}

/// What the bar's own font size does at a text size of 1.0 is what it did before: a window without a preference lays the bar out as it
/// always did.
#[test]
fn a_window_without_a_text_size_preference_draws_the_bar_as_it_did() {
    let bar = Titlebar::create(AzString::from("Window"));
    let size = bar.font_size;
    let drawn = font_size_of_class(bar.dom(), "csd-title", 1.0);
    assert!((drawn - size).abs() < 0.01, "{drawn} px for a title of {size} px");
}
