//! The cells of a date picker are touch targets on a phone: the days, the arrows that turn the month and the weekday names over the days
//! (they keep their column) are at least 48 dp wide on Android and 44 pt on iOS, and the days and the arrows as tall.
//!
//! A day is a 32 x 28 px cell and the cells of a calendar are ADJACENT: a touch always lands on some cell's own pixels, so the engine's touch
//! hit-slop (`layout::hit_slop`: a finger beside a control presses it) has nothing to add here, and a grown accessibility box would only lie
//! over the neighbours. The floor is a property of the cells the picker builds, for those two platforms only: a desktop calendar keeps its size
//! (the 28 px of a day).

use std::sync::Arc;

use azul_core::{
    dom::{Dom, DomId, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_css::system::{defaults, SystemStyle};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    widgets::{date_picker::DatePicker, themes::UiTheme},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const DAY_CLASS: &str = "__azul-native-date-picker-day";
const NAV_CLASS: &str = "__azul-native-date-picker-nav";
const WEEKDAY_CLASS: &str = "__azul-native-date-picker-weekday";
const THEMES: [UiTheme; 2] = [UiTheme::Flat, UiTheme::Flora];

/// The `(width, height)` of every node with `class` in an inline calendar of December 2026 laid out in a 411 x 914 window of `style`.
fn sizes(style: SystemStyle, theme: UiTheme, class: &str) -> Vec<(f32, f32)> {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    lw.set_system_style(Arc::new(style));
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(411.0, 914.0);
    lw.current_window_state = ws.clone();
    let dom = Dom::create_body()
        .with_css("margin: 0; display: flex; flex-direction: column;")
        .with_child(DatePicker::create(2026, 12, 2).with_inline(true).with_theme(theme).dom());
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("layout");
    let lr = &lw.layout_results[&DomId::ROOT_ID];
    (0..lr.styled_dom.node_data.as_ref().len())
        .map(NodeId::new)
        .filter(|n| {
            lr.styled_dom.node_data.as_container()[*n]
                .get_ids_and_classes()
                .iter()
                .any(|c| matches!(c.as_class(), Some(s) if s == class))
        })
        .map(|node| {
            let idx = *lr.layout_tree.dom_to_layout[&node].first().expect("laid out");
            let size = lr.layout_tree.get(idx).expect("layout node").used_size.expect("sized");
            (size.width, size.height)
        })
        .collect()
}

#[test]
fn a_day_and_an_arrow_are_48_dp_in_each_direction_and_a_weekday_name_48_wide_on_android_in_every_theme() {
    for theme in THEMES {
        for class in [DAY_CLASS, NAV_CLASS] {
            let cells = sizes(defaults::android_material_light(), theme, class);
            assert!(!cells.is_empty(), "{theme:?}: a cell of class {class}");
            for (i, (w, h)) in cells.into_iter().enumerate() {
                assert!(w >= 47.9 && h >= 47.9, "{theme:?} {class} {i}: {w} x {h} dp on Android");
            }
        }
        let names = sizes(defaults::android_material_light(), theme, WEEKDAY_CLASS);
        assert_eq!(names.len(), 7, "{theme:?}: seven weekday names");
        for (i, (w, _)) in names.into_iter().enumerate() {
            assert!(w >= 47.9, "{theme:?} weekday {i}: {w} dp wide on Android");
        }
    }
}

#[test]
fn a_day_and_an_arrow_are_44_pt_in_each_direction_and_a_weekday_name_44_wide_on_ios_in_every_theme() {
    for theme in THEMES {
        for class in [DAY_CLASS, NAV_CLASS] {
            for (i, (w, h)) in sizes(defaults::ios_light(), theme, class).into_iter().enumerate() {
                assert!(w >= 43.9 && h >= 43.9, "{theme:?} {class} {i}: {w} x {h} pt on iOS");
            }
        }
        for (i, (w, _)) in sizes(defaults::ios_light(), theme, WEEKDAY_CLASS).into_iter().enumerate() {
            assert!(w >= 43.9, "{theme:?} weekday {i}: {w} pt wide on iOS");
        }
    }
}

#[test]
fn a_desktop_day_keeps_its_size() {
    for theme in THEMES {
        for style in [defaults::macos_modern_light(), defaults::windows_11_light()] {
            for (i, (w, h)) in sizes(style, theme, DAY_CLASS).into_iter().enumerate() {
                assert!(h < 30.0 && w < 40.0, "{theme:?} day {i}: a desktop day does not grow to a finger: {w} x {h}");
            }
        }
    }
}
