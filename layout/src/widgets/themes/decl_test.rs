//! The bar of a selected row.

use azul_css::{accessibility::SettingState, dynamic_selector::DynamicSelectorContext, system::DarkLightMode};

use super::*;

#[test]
fn a_selected_row_has_a_bar_only_for_who_asked_for_more_than_colour() {
    let shown = |asked: SettingState, mode: DarkLightMode| {
        let mut ctx = DynamicSelectorContext { mode, ..DynamicSelectorContext::default() };
        ctx.preferences.differentiate_without_color = asked;
        selected_mark().iter().filter(|p| p.matches(&ctx)).count()
    };
    assert_eq!(shown(SettingState::Off, DarkLightMode::Light), 0);
    assert_eq!(shown(SettingState::On, DarkLightMode::Light), 1);
    assert_eq!(shown(SettingState::On, DarkLightMode::Dark), 2, "the white one is the later one");
}
