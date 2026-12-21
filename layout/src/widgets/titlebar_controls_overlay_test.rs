//! The window controls laid over the corner of a frameless window stand on the strip of the app under them: the overlay paints no
//! band of its own (the theme's band is the fill of a whole bar, and as a block at the corner it read as a second, dark title bar),
//! in either theme and either mode. A whole bar keeps its band.

use azul_css::system::{defaults, TitlebarButtonSide, TitlebarButtons};

use super::*;
use crate::widgets::themes::{theme_checks as tc, UiTheme};

const ALL: TitlebarButtons = TitlebarButtons {
    has_close: true,
    has_minimize: true,
    has_maximize: true,
    has_fullscreen: false,
};

fn bar(theme: UiTheme) -> Titlebar {
    Titlebar::from_system_style_csd("Title".into(), &defaults::gnome_adwaita_light()).with_theme(theme)
}

#[test]
fn the_overlay_of_window_controls_has_no_band_of_its_own_in_any_theme_or_mode() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        for side in [TitlebarButtonSide::Left, TitlebarButtonSide::Right] {
            let overlay = bar(theme).dom_controls_only(&ALL, side);
            for dark in [false, true] {
                assert_eq!(
                    tc::resolve(&overlay, CssPropertyType::BackgroundContent, dark, None),
                    None,
                    "{theme:?} {side:?} dark={dark}: no band under the controls"
                );
            }
        }
    }
}

#[test]
fn a_whole_bar_keeps_its_band() {
    let whole = bar(UiTheme::Flora).dom_with_buttons(&ALL, TitlebarButtonSide::Right);
    assert!(
        tc::resolve(&whole, CssPropertyType::BackgroundContent, false, None).is_some(),
        "a bar that spans the window is painted"
    );
}

#[test]
fn the_controls_take_the_ink_of_the_window_text_so_that_they_read_on_the_strip() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let overlay = bar(theme).dom_controls_only(&ALL, TitlebarButtonSide::Right);
        for dark in [false, true] {
            assert!(
                tc::resolve(&overlay, CssPropertyType::TextColor, dark, None).is_some(),
                "{theme:?} dark={dark}: the controls have an ink"
            );
        }
    }
}

#[test]
fn the_controls_over_a_dark_page_take_its_ink_at_rest_in_every_theme() {
    let ink = ColorU::new_rgb(0xec, 0xee, 0xf0);
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        let overlay = bar(theme).dom_controls_only_in(&ALL, TitlebarButtonSide::Right, Some(ink));
        let buttons = overlay.children.as_ref()[0].children.as_ref();
        assert_eq!(buttons.len(), 3, "{theme:?}");
        for node in std::iter::once(&overlay).chain(buttons) {
            for dark in [false, true] {
                let color = tc::resolve(node, CssPropertyType::TextColor, dark, None);
                assert!(
                    matches!(&color, Some(CssProperty::TextColor(c)) if c.get_property().map(|c| c.inner) == Some(ink)),
                    "{theme:?} dark={dark}: {color:?}"
                );
            }
        }
    }
}
