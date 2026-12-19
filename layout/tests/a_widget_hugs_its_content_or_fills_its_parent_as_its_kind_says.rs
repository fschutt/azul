#![cfg(feature = "text_layout")]
//! A widget stands in a plain block parent, the stage of the widgets page: a pill (badge, chip) and a
//! calendar are as wide as their content and no wider, an input that has a field (a drop-down) fills the
//! parent's content box. `align-self: start` hugs only on a flex parent's cross axis, so a pill that
//! relied on it alone stretched over the whole line in a block parent.

use azul_core::{
    app_theme::ThemeScope,
    dom::{Dom, DomId, DomNodeId, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::NodeHierarchyItemId,
    window::{DarkLightMode, OptionDarkLightMode},
};
use azul_css::AzString;
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    widgets::{
        badge::{Badge, BadgeKind},
        chip::{Chip, ChipKind},
        date_picker::{DatePicker, DatePickerState},
        date_range_picker::{DateRangePicker, DateRangePickerView},
        datetime_local::DateTimeLocalPicker,
        drop_down::DropDown,
        time_picker::TimePicker,
    },
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const STAGE: f32 = 544.0;
const MARGIN: f32 = 8.0;

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// A laid-out window: the widget stands alone in a block of `STAGE` px.
struct Stage {
    lw: LayoutWindow,
}

impl Stage {
    fn rects_of(&self, class: &str) -> Vec<(f32, f32, f32, f32)> {
        let result = self.lw.get_layout_result(&DomId::ROOT_ID).expect("laid out");
        let nodes = result.styled_dom.node_data.as_container();
        (0..nodes.internal.len())
            .filter(|i| nodes.internal[*i].has_class(class))
            .filter_map(|i| {
                let id = DomNodeId {
                    dom: DomId::ROOT_ID,
                    node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
                };
                self.lw.get_node_layout_rect(id)
            })
            .map(|r| (r.origin.x, r.origin.y, r.size.width, r.size.height))
            .collect()
    }

    /// The box of the widget's root: the one child of the stage block.
    fn root(&self) -> (f32, f32, f32, f32) {
        let id = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(2))),
        };
        let r = self.lw.get_node_layout_rect(id).expect("the widget is laid out");
        (r.origin.x, r.origin.y, r.size.width, r.size.height)
    }
}

fn stand(theme: &str, build: impl Fn() -> Dom) -> Stage {
    let widget = {
        let _scope = ThemeScope::enter(AzString::from(theme));
        build()
    };
    let page = Dom::create_body()
        .with_css(&format!("margin: 0; padding: {MARGIN}px; background: system:window-background;"))
        .with_child(
            Dom::create_div()
                .with_css(&format!("position: relative; width: {STAGE}px;"))
                .with_child(widget),
        );
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    lw.app_theme = AzString::from(theme);
    lw.mode = OptionDarkLightMode::Some(DarkLightMode::Light);
    let mut ws = FullWindowState { mode: DarkLightMode::Light, ..FullWindowState::default() };
    ws.size.dimensions = LogicalSize::new(STAGE + 2.0 * MARGIN, 400.0);
    lw.current_window_state = ws.clone();
    let styled = lw.style_user_dom_for(page, &ws);
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the stage lays out");
    Stage { lw }
}

const LOOKS: [&str; 2] = ["flora", "flat"];

#[test]
fn a_badge_is_as_wide_as_its_text_in_a_block_parent() {
    for look in LOOKS {
        let stage = stand(look, || Badge::with_kind(s("Online"), BadgeKind::Success).dom());
        let (_, _, width, _) = stage.root();
        assert!(width > 20.0 && width < 120.0, "{look}: a badge of one word is {width} px wide");
    }
}

#[test]
fn a_chip_is_as_wide_as_its_label_and_cross_in_a_block_parent() {
    for look in LOOKS {
        let stage = stand(look, || {
            Chip::with_kind(s("Design"), ChipKind::Primary).with_removable(true).dom()
        });
        let (_, _, width, _) = stage.root();
        assert!(width > 40.0 && width < 160.0, "{look}: a chip of one word is {width} px wide");
    }
}

#[test]
fn a_calendar_is_as_wide_as_its_day_grid_and_no_wider_than_its_parent() {
    for look in LOOKS {
        let stage = stand(look, || DatePicker::create(2026, 12, 18).with_inline(true).dom());
        let (_, _, width, _) = stage.root();
        assert!(width > 150.0 && width < 360.0, "{look}: a calendar is {width} px wide, not the {STAGE} px of its parent");
    }
}

#[test]
fn a_drop_down_fills_the_content_box_of_a_block_parent() {
    for look in LOOKS {
        let stage = stand(look, || {
            DropDown::new(vec![s("English"), s("German"), s("French")].into()).with_selected(1).dom()
        });
        let (x, _, width, _) = stage.root();
        assert!((x - MARGIN).abs() < 0.5, "{look}: it starts at the parent's left edge");
        assert!((width - STAGE).abs() < 0.5, "{look}: it is {width} px wide, the parent {STAGE} px");
    }
}

#[test]
fn a_time_picker_is_one_line_with_the_arrows_beside_the_numbers() {
    for look in LOOKS {
        let stage = stand(look, || TimePicker::create(7, 45).with_pm(true).dom());
        let (_, _, _, height) = stage.root();
        assert!(height < 48.0, "{look}: the picker is {height} px high, one line");
        let displays = stage.rects_of("__azul-native-time-picker-display");
        let arrows = stage.rects_of("__azul-native-time-picker-arrow");
        assert_eq!(displays.len(), 2, "{look}: the hour and the minute");
        assert_eq!(arrows.len(), 4, "{look}: an up and a down arrow for each");
        for (n, arrow) in arrows.iter().enumerate() {
            let number = displays[n / 2];
            assert!(arrow.0 >= number.0 + number.2 - 1.0, "{look}: arrow {n} stands right of its number");
        }
        for pair in arrows.chunks(2) {
            assert!(pair[1].1 >= pair[0].1 + pair[0].3 - 1.0, "{look}: the down arrow is under the up arrow");
        }
    }
}

#[test]
fn a_date_time_picker_is_one_line_high() {
    for look in LOOKS {
        let stage = stand(look, || DateTimeLocalPicker::create(2026, 12, 18, 14, 30).dom());
        let (_, _, _, height) = stage.root();
        assert!(height < 60.0, "{look}: the field and the time are {height} px high, one line");
    }
}

#[test]
fn a_range_picker_shows_one_calendar() {
    for look in LOOKS {
        let stage = stand(look, || {
            let today = DatePickerState { year: 2026, month: 12, day: 5 };
            DateRangePicker::create(DateRangePickerView::create(2026, 12), today).dom()
        });
        assert_eq!(stage.rects_of("__azul-native-date-range-month").len(), 1, "{look}");
    }
}
