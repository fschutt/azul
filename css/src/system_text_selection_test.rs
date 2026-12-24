//! What selected text is painted in ([`SystemStyle::text_selection`]).

use super::{defaults, DarkLightMode, SystemStyle, WindowActivation};
use crate::props::basic::color::{ColorU, OptionColorU};

/// A system that names the colours of selected text is believed, the alpha included, and never answered with the
/// colour of a selected row.
#[test]
fn the_systems_own_text_selection_is_taken_as_it_is() {
    let mut style = defaults::macos_modern_light();
    let row = ColorU::new_rgb(0, 100, 225);
    let text = ColorU::new(179, 215, 255, 200);
    let ink = ColorU::new_rgb(1, 2, 3);
    let grey = ColorU::new(220, 220, 220, 120);
    let grey_ink = ColorU::new_rgb(4, 5, 6);
    style.colors.selection_background = OptionColorU::Some(row);
    style.colors.text_selection_background = OptionColorU::Some(text);
    style.colors.selection_text = OptionColorU::Some(ink);
    style.colors.text_selection_background_inactive = OptionColorU::Some(grey);
    style.colors.selection_text_inactive = OptionColorU::Some(grey_ink);

    let active = style.text_selection(DarkLightMode::Light, WindowActivation::Active);
    assert_eq!((active.background, active.text), (text, OptionColorU::Some(ink)));
    let inactive = style.text_selection(DarkLightMode::Light, WindowActivation::Inactive);
    assert_eq!((inactive.background, inactive.text), (grey, OptionColorU::Some(grey_ink)));
}

/// A system that names none lays its accent over the page: the accent the person chose, half seen through, and the
/// letters keep their colour. Without the keyboard it is the ink of the page.
#[test]
fn a_system_that_names_none_lays_its_accent_over_the_page() {
    let chosen = ColorU::new_rgb(145, 65, 172);
    for (name, mut style, alpha) in [
        ("GNOME", defaults::gnome_adwaita_light(), 77),
        ("Android", defaults::android_material_light(), 102),
        ("iOS", defaults::ios_light(), 51),
    ] {
        style.colors.accent = OptionColorU::Some(chosen);
        let active = style.text_selection(DarkLightMode::Light, WindowActivation::Active);
        assert_eq!(active.background, ColorU { a: alpha, ..chosen }, "{name}");
        assert_eq!(active.text, OptionColorU::None, "{name}: the letters keep their colour");
        let inactive = style.text_selection(DarkLightMode::Light, WindowActivation::Inactive);
        assert_ne!(inactive.background, active.background, "{name}: the two states differ");
        assert!(inactive.background.a > 0 && inactive.background.a < 64, "{name}: {:?}", inactive.background);
        assert_eq!(inactive.text, OptionColorU::None, "{name}");
    }
}

/// A window pinned to the other mode than the desktop's takes no colour of the desktop's palette but the accent.
#[test]
fn a_window_in_the_other_mode_takes_only_the_accent() {
    let style = defaults::macos_modern_dark();
    let paint = style.text_selection(DarkLightMode::Light, WindowActivation::Active);
    let accent = style.colors.accent.into_option().expect("the preset has an accent");
    assert_eq!(paint.background, ColorU { a: 77, ..accent });
    assert_eq!(paint.text, OptionColorU::None, "the white of the dark palette would vanish on a light page");
}

/// Every preset answers for both states of the window, and one sees the selection in both.
#[test]
fn every_preset_shows_a_selection_in_both_states() {
    let presets: [(&str, fn() -> SystemStyle); 10] = [
        ("windows 11", defaults::windows_11_light),
        ("windows 11, dark", defaults::windows_11_dark),
        ("macOS", defaults::macos_modern_light),
        ("macOS, dark", defaults::macos_modern_dark),
        ("GNOME", defaults::gnome_adwaita_light),
        ("GNOME, dark", defaults::gnome_adwaita_dark),
        ("KDE", defaults::kde_breeze_light),
        ("KDE, dark", defaults::kde_breeze_dark),
        ("Android", defaults::android_material_light),
        ("iOS", defaults::ios_light),
    ];
    for (name, preset) in presets {
        let style = preset();
        for window in [WindowActivation::Active, WindowActivation::Inactive] {
            let paint = style.text_selection(style.mode, window);
            assert!(paint.background.a > 0, "{name}, {window:?}");
        }
    }
}
