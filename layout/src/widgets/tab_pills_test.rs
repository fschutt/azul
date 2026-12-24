//! The touch pills of a tab bar: what `Auto` is on a phone, the strip that scrolls inside the
//! header, the padded hit area, the marker that brings the selected pill into view, the covers
//! over the cutouts in the status bar's band.
//!
//! Not compiled by the author (house rule).

use azul_core::{
    a11y::{AccessibilityRole, AccessibilityState},
    callbacks::Update,
    display_features::{DisplayFeatures, DisplayPreset},
    dom::{Dom, IdOrClass, IdOrClass::Class, NodeType},
    geom::LogicalSize,
    refany::RefAny,
};
use azul_css::{system::SafeAreaInsets, AzString, StringVec};

use super::*;
use crate::widgets::themes::UiTheme;

fn labels(n: usize) -> StringVec {
    StringVec::from_vec((0..n).map(|i| AzString::from(format!("tab {i}"))).collect())
}

fn classes_of(node: &Dom) -> Vec<String> {
    node.root
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .filter_map(|c| match c {
            Class(s) => Some(s.as_str().to_string()),
            IdOrClass::Id(_) => None,
        })
        .collect()
}

fn band_of(
    preset: DisplayPreset,
    width: f32,
    height: f32,
) -> crate::widgets::tab_strip::StatusBarBand {
    let size = LogicalSize { width, height };
    crate::widgets::tab_strip::StatusBarBand::from_display(
        &DisplayFeatures::simulate(preset, size),
        &preset.safe_area(size),
        size,
    )
}

fn touch_header(n: usize, active: usize) -> TabHeader {
    TabHeader::create(labels(n))
        .with_active_tab(active)
        .with_style(TabStyle::TouchPills)
        .with_theme(UiTheme::Flat)
}

/// The scrolling row of a touch header: its child with the strip's class.
fn strip_of(header: &Dom) -> &Dom {
    header
        .children
        .as_ref()
        .iter()
        .find(|c| classes_of(c).iter().any(|c| c == "__azul-native-tabs-touch-strip"))
        .expect("a touch header holds its strip")
}

/// The pills of a touch strip: its children that carry a tab class (not the two spacers).
fn pills_of(strip: &Dom) -> Vec<&Dom> {
    strip
        .children
        .as_ref()
        .iter()
        .filter(|n| {
            let c = classes_of(n);
            c.iter()
                .any(|c| c == TAB_ACTIVE_CLASS_NAME || c == TAB_NOT_ACTIVE_CLASS_NAME)
        })
        .collect()
}

#[test]
fn auto_is_the_buttons_at_touch_sizes_on_a_phone_and_the_buttons_everywhere_else() {
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        assert_eq!(
            TabStyle::Auto.resolved_for(theme, true),
            TabStyle::TouchPills
        );
        assert_eq!(
            TabStyle::Auto.resolved_for(theme, false),
            TabStyle::Auto.resolved(theme)
        );
        // A style the app named stays, on a phone too.
        for named in [
            TabStyle::Rectangular,
            TabStyle::Pills,
            TabStyle::TouchPills,
        ] {
            assert_eq!(named.resolved_for(theme, true), named);
            assert_eq!(named.resolved_for(theme, false), named);
        }
    }
    // One look in every theme: the theme's buttons floating on the leather.
    for theme in [UiTheme::Flat, UiTheme::Flora] {
        assert_eq!(TabStyle::Auto.resolved_for(theme, false), TabStyle::Pills);
    }
}

#[test]
fn a_desktop_build_is_never_a_phone() {
    // Outside a window's build (and on any desktop target) nothing says phone.
    assert!(!phone_build());
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[test]
fn a_build_is_of_compact_height_for_a_touch_window_under_480_dp_and_asks_it_through_the_recorded_queries() {
    use azul_core::{
        callbacks::{take_recorded_size_queries, SizeQueryAxis, SizeQueryOp, WindowSizeScope},
        geom::LogicalSize,
    };
    // (width, height, the window simulates a phone, compact): a phone held sideways is (QA's audit: 865 x 411 on the emulator),
    // and so is the same phone with a status bar and a notch more (915 x 411); one held upright and a desk-sized window are not.
    for (width, height, phone, compact) in [
        (865.0, 411.0, true, true),
        (915.0, 411.0, true, true),
        (852.0, 393.0, true, true),
        (411.0, 914.0, true, false),
        (1280.0, 800.0, true, false),
        (865.0, 480.0, true, false),
        (865.0, 479.5, true, true),
        // A desktop window of any height has the desktop's chrome.
        (1280.0, 400.0, false, false),
        (865.0, 411.0, false, false),
    ] {
        let _ = take_recorded_size_queries();
        let _scope = WindowSizeScope::enter_for_window(LogicalSize::new(width, height), false, phone);
        assert_eq!(compact_height_build(), compact, "{width} x {height}, a phone's preset: {phone}");
        let (queries, overflowed) = take_recorded_size_queries();
        assert!(!overflowed);
        if phone {
            assert!(
                queries.iter().any(|q| q.axis == SizeQueryAxis::Height
                    && q.op == SizeQueryOp::LessThan
                    && (q.threshold_px - crate::tab_fold::COMPACT_HEIGHT_MAX).abs() < f32::EPSILON
                    && q.answer == compact),
                "{width} x {height}: the build asked the height through the recorded channel, so a rotation builds it again: {queries:?}"
            );
        } else {
            assert!(queries.is_empty(), "a desktop build asks nothing of the height: {queries:?}");
        }
    }
    // Outside a window's build there is no window to be short.
    assert!(!compact_height_build());
}

#[test]
fn a_touch_pill_is_a_finger_tall_at_the_house_radius_and_a_target_of_the_whole_row() {
    assert_eq!(PILL_TOUCH.height, 32);
    assert_eq!(PILL_TOUCH.radius, PILL_RADIUS, "the house radius: slightly rounded, no capsule");
    assert_eq!(PILL_TOUCH.radius, PILL_DESKTOP.radius, "one look at two sizes");
    // The target is the pill and 8 px above and below: at least 44 pt / 48 dp.
    assert!(PILL_TOUCH.height + 2 * 8 >= 48);
    assert!(PILL_TOUCH.height > PILL_DESKTOP.height);
}

#[test]
fn the_touch_header_is_a_header_around_one_scrolling_row_of_pills() {
    let dom = touch_header(5, 2).dom();
    assert_eq!(
        classes_of(&dom),
        vec!["__azul-native-tabs-touch-header".to_string()]
    );
    // No band: the leather the row lies on (one stretch, with the golden line at its foot), the row, and
    // the two fades at the ends of the lane.
    assert_eq!(dom.children.as_ref().len(), 1 + 1 + 2);
    let leather = &dom.children.as_ref()[0];
    assert_eq!(leather.children.as_ref().len(), 1, "the golden line along the leather's foot");
    let strip = strip_of(&dom);
    assert_eq!(
        classes_of(strip),
        vec!["__azul-native-tabs-touch-strip".to_string()]
    );
    // The tab list is the row: the tabs are its direct children (two spacers around them).
    assert_eq!(
        strip.root.get_accessibility_info().map(|a| a.role),
        Some(AccessibilityRole::PageTabList)
    );
    assert_eq!(strip.children.as_ref().len(), 5 + 2);
    assert_eq!(pills_of(strip).len(), 5);
}

#[test]
fn every_pill_is_a_tab_with_its_name_and_exactly_the_selected_one_says_so() {
    let dom = touch_header(4, 1).dom();
    let pills = pills_of(strip_of(&dom));
    for (i, pill) in pills.iter().enumerate() {
        let info = pill
            .root
            .get_accessibility_info()
            .expect("a tab has accessibility info");
        assert_eq!(info.role, AccessibilityRole::PageTab);
        assert_eq!(
            info.accessibility_name
                .as_ref()
                .map(|n| n.as_str().to_string()),
            Some(format!("tab {i}")),
            "the name is given: the label is not the node's own text"
        );
        let selected = info.states.as_ref().contains(&AccessibilityState::Selected);
        assert_eq!(selected, i == 1, "pill {i}");
        let classes = classes_of(pill);
        assert!(classes.contains(&"__azul-native-tabs-touch-pill".to_string()));
        assert_eq!(
            classes.contains(&TAB_ACTIVE_CLASS_NAME.to_string()),
            i == 1,
            "the arrow keys find the siblings by these classes"
        );
    }
}

#[test]
fn a_pill_holds_its_label_first_then_the_hit_area_and_only_the_selected_one_the_marker() {
    let dom = touch_header(3, 0).dom();
    let pills = pills_of(strip_of(&dom));
    for (i, pill) in pills.iter().enumerate() {
        let children = pill.children.as_ref();
        // The label comes first, in a block of its own (the hit area and the marker hang on the pill, and a raw text run among
        // the pill's flex items has no box).
        let label = children[0].children.as_ref();
        assert_eq!(label.len(), 1, "pill {i}: the block holds the text");
        match label[0].root.get_node_type() {
            NodeType::Text(text) => assert_eq!(text.as_ref().as_str(), format!("tab {i}")),
            other => panic!("the label comes first, got {other:?}"),
        }
        let expected = if i == 0 { 3 } else { 2 };
        assert_eq!(
            children.len(),
            expected,
            "pill {i}: label, hit area{}",
            if i == 0 { ", marker" } else { "" }
        );
    }
}

#[test]
fn the_marker_is_keyed_by_its_tab_so_a_new_selection_mounts_a_new_one() {
    let at = |active: usize| {
        let dom = touch_header(3, active).dom();
        let pills = pills_of(strip_of(&dom));
        let marker = pills[active]
            .children
            .as_ref()
            .last()
            .expect("the marker")
            .root
            .get_key();
        marker
    };
    assert_ne!(at(0), at(1));
    assert_ne!(at(1), at(2));
    assert_eq!(at(1), at(1));
}

#[test]
fn a_header_with_no_selection_has_no_marker() {
    let dom = touch_header(3, 7).dom();
    for pill in pills_of(strip_of(&dom)) {
        assert_eq!(pill.children.as_ref().len(), 2, "label and hit area only");
    }
}

#[test]
fn with_a_click_callback_every_pill_is_a_tab_stop_candidate_and_takes_the_click_and_the_keys() {
    extern "C" fn on_click(_: RefAny, _: CallbackInfo, _: TabHeaderState) -> Update {
        Update::DoNothing
    }
    let dom = touch_header(3, 1)
        .with_on_click(RefAny::new(0usize), on_click as TabOnClickCallbackType)
        .dom();
    for pill in pills_of(strip_of(&dom)) {
        assert_eq!(
            pill.root.get_callbacks().as_ref().len(),
            2,
            "click and arrow keys"
        );
        assert!(pill.root.get_tab_index().is_some(), "on the tab order");
    }
    // Without one the tabs stay out of the tab order and take nothing.
    let inert = touch_header(3, 1).dom();
    for pill in pills_of(strip_of(&inert)) {
        assert!(pill.root.get_callbacks().as_ref().is_empty());
        assert!(pill.root.get_tab_index().is_none());
    }
}

#[test]
fn in_the_pixel_8_band_the_header_is_the_band_and_covers_the_gap_of_the_camera() {
    let band = band_of(DisplayPreset::Pixel8, 360.0, 720.0);
    let dom = touch_header(6, 0).with_status_bar(band).dom();
    // One leather under the whole row (the camera too), the row, the two fades at the row's ends, and one
    // cover of the same leather for the one gap (the camera and its margins).
    assert_eq!(dom.children.as_ref().len(), 1 + 1 + 2 + 1);
    assert_eq!(pills_of(strip_of(&dom)).len(), 6);
}

#[test]
fn the_row_ends_in_a_fade_and_the_first_and_last_pill_stand_outside_of_it() {
    // A pill that slides out of the row fades out at the row's two ends; beside a camera the leather cover hides it ...
    for preset in [DisplayPreset::Pixel8, DisplayPreset::DoubleHole] {
        let band = band_of(preset, 360.0, 720.0);
        assert_eq!(super::lane_fades_sized(super::LANE_FADE_PX, Some(&band), 48.0, 0.0, 0.0, true).len(), 2, "{preset:?}: a fade at each end of the row");
        // ... and at rest the first and the last pill stand beyond the fade, so it dims nothing.
        let scroll = super::StripScrollData::for_band(Some(&band), Vec::new());
        let first_lane_left = band.lane_spans().first().map_or(0.0, |lane| lane.0);
        let last_lane_right = band.lane_spans().last().map_or(0.0, |lane| lane.1);
        assert!(scroll.lead >= first_lane_left + super::LANE_FADE_PX, "{preset:?}: the first pill is past the fade");
        assert!(
            scroll.trail >= band.width - last_lane_right + super::LANE_FADE_PX,
            "{preset:?}: the last pill is past the fade"
        );
    }
    // The whole row without a band: one lane, two fades.
    assert_eq!(super::lane_fades_sized(super::LANE_FADE_PX, None, 48.0, 0.0, 0.0, true).len(), 2);
}

/// R-097: a row of pills longer than the band cuts its last pill at the row's end, and that cut pill is the hint that the row scrolls.
/// Under the 16 px fade it hardly faded (the eye of AzSheets' phone strip stood dark at the edge), so a row that scrolls fades over
/// [`super::SCROLL_FADE_PX`] at its end, and keeps as much room after its last pill, so scrolled to the end no pill is dimmed.
#[test]
fn a_row_that_scrolls_fades_wide_at_its_end_and_its_last_pill_stands_past_the_fade() {
    assert!(super::end_fade_extra(false).abs() < f32::EPSILON, "a row that fits keeps the lead's fade");
    assert!((super::LANE_FADE_PX + super::end_fade_extra(true) - super::SCROLL_FADE_PX).abs() < f32::EPSILON);
    assert!(super::SCROLL_FADE_PX >= 2.0 * super::LANE_FADE_PX, "wide enough to fade a cut pill visibly");
    let band = band_of(DisplayPreset::Pixel8, 412.0, 915.0);
    let scroll = super::StripScrollData::for_band(Some(&band), Vec::new());
    let last_lane_right = band.lane_spans().last().map_or(0.0, |lane| lane.1);
    assert!(scroll.trail + super::end_fade_extra(true) >= band.width - last_lane_right + super::SCROLL_FADE_PX);
    let header = super::touch_header(Dom::create_div(), &band, UiTheme::Flora, None, super::LANE_FADE_PX, true);
    let plain = super::touch_header(Dom::create_div(), &band, UiTheme::Flora, None, super::LANE_FADE_PX, false);
    assert_eq!(header.children.as_ref().len(), plain.children.as_ref().len(), "the same fades, the end one wider");
}

#[test]
fn a_double_hole_band_covers_both_gaps() {
    let band = band_of(DisplayPreset::DoubleHole, 360.0, 720.0);
    let dom = touch_header(6, 0).with_status_bar(band).dom();
    // One stretch of leather under the whole row (no seams at the cameras, R-027, R-030), the row, the fades at the row's two
    // ends only (beside a camera the cover is the leather), two covers over the gaps.
    assert_eq!(dom.children.as_ref().len(), 1 + 1 + 2 + 2);
}

#[test]
fn a_window_without_a_band_gets_an_ordinary_row_even_if_a_band_was_asked_for() {
    let band = crate::widgets::tab_strip::StatusBarBand::from_display(
        &DisplayFeatures::none(),
        &SafeAreaInsets::default(),
        LogicalSize {
            width: 900.0,
            height: 700.0,
        },
    );
    let dom = touch_header(4, 0).with_status_bar(band).dom();
    // The leather, the row and the two fades of the one lane.
    assert_eq!(dom.children.as_ref().len(), 1 + 1 + 2);
}

#[test]
fn a_band_on_a_style_that_is_not_the_touch_pills_is_ignored() {
    let band = band_of(DisplayPreset::Pixel8, 360.0, 720.0);
    let dom = TabHeader::create(labels(3))
        .with_style(TabStyle::Rectangular)
        .with_theme(UiTheme::Flat)
        .with_status_bar(band)
        .dom();
    // The header of the theme's look: spacer, three tabs, spacer.
    assert_eq!(dom.children.as_ref().len(), 3 + 2);
}

#[test]
fn the_other_styles_are_built_as_they_were() {
    for style in [TabStyle::Rectangular, TabStyle::Pills] {
        let dom = TabHeader::create(labels(3))
            .with_style(style)
            .with_theme(UiTheme::Flat)
            .dom();
        assert!(
            !classes_of(&dom).contains(&"__azul-native-tabs-touch-header".to_string()),
            "{style:?} has no touch header"
        );
    }
}

#[test]
fn a_header_gets_no_band_by_default() {
    assert!(TabHeader::default().status_bar.is_none());
    assert!(TabHeader::create(labels(2)).status_bar.is_none());
}

#[test]
fn the_selected_marker_names_itself_so_a_resize_finds_the_selected_pill_again() {
    let dom = touch_header(5, 3).dom();
    let strip = strip_of(&dom);
    let pills = pills_of(strip);
    for (i, pill) in pills.iter().enumerate() {
        let marked = pill
            .children
            .as_ref()
            .iter()
            .any(|c| classes_of(c).iter().any(|c| c == "__azul-tabs-selected-marker"));
        assert_eq!(marked, i == 3, "pill {i}: only the selected one carries the marker");
    }
}

#[test]
fn the_strip_listens_to_its_own_resize() {
    use azul_core::{dom::ComponentEventFilter, dom::EventFilter};

    let resize = |dom: &Dom| {
        dom.root
            .get_callbacks()
            .as_ref()
            .iter()
            .filter(|cb| {
                matches!(cb.event, EventFilter::Component(ComponentEventFilter::NodeResized))
            })
            .count()
    };
    let dom = touch_header(5, 1).dom();
    assert_eq!(resize(strip_of(&dom)), 1, "a turn of the phone moves the lanes: the strip hears it");
    assert_eq!(resize(&dom), 0, "the header around it is not the strip");
}

#[test]
fn the_leather_of_a_strip_is_lighter_at_its_top_than_at_its_foot_and_has_a_highlight_along_its_top() {
    use azul_css::props::{
        basic::color::ColorU,
        property::CssProperty,
        style::StyleBackgroundContent,
    };
    // the shade: white at 6 percent at the top edge to black at 8 percent at the foot
    let StyleBackgroundContent::LinearGradient(shade) = super::leather_shade() else {
        panic!("the shade is a gradient");
    };
    let stops: Vec<ColorU> = shade.stops.as_ref().iter().map(|stop| stop.color.to_color_u_default()).collect();
    assert_eq!(stops, vec![ColorU::new(255, 255, 255, 15), ColorU::new(0, 0, 0, 20)]);
    let look = super::pill_look(UiTheme::Flora, None);
    let grounds: Vec<Vec<StyleBackgroundContent>> = look
        .header
        .as_ref()
        .iter()
        .filter_map(|p| match &p.property {
            CssProperty::BackgroundContent(v) => v.get_property().map(|layers| layers.as_ref().to_vec()),
            _ => None,
        })
        .collect();
    assert!(!grounds.is_empty());
    for layers in &grounds {
        assert_eq!(layers.last(), Some(&super::leather_shade()), "the shade lies over the leather, by day and by night");
    }
    assert!(
        look.header.as_ref().iter().any(|p| matches!(p.property, CssProperty::BoxShadowBottom(_))),
        "a 1 px highlight along the top edge"
    );
}

/// The layers of a stretch of leather made `how`, by day and by night.
fn leather_layers(how: super::LaneStyle) -> Vec<Vec<azul_css::props::style::StyleBackgroundContent>> {
    use azul_css::props::property::CssProperty;
    let look = super::pill_look(UiTheme::Flora, None);
    let grounds: Vec<_> = super::leather_lane(&look, None, how)
        .root
        .style
        .iter_inline_properties()
        .filter_map(|(p, _)| match p {
            CssProperty::BackgroundContent(v) => v.get_property().map(|layers| layers.as_ref().to_vec()),
            _ => None,
        })
        .collect();
    assert!(!grounds.is_empty());
    grounds
}

#[test]
fn the_stretches_of_a_touch_strip_are_one_leather_without_a_shade_of_their_own() {
    use azul_css::props::style::StyleBackgroundContent;
    for how in [super::LaneStyle::FLAT_OPEN, super::LaneStyle::FLAT_RULED] {
        for layers in leather_layers(how) {
            assert!(
                matches!(layers.as_slice(), [StyleBackgroundContent::Color(_), StyleBackgroundContent::Image(_)]),
                "{how:?}: the leather over its colour and nothing else: {layers:?}"
            );
        }
    }
    for layers in leather_layers(super::LaneStyle::PILLOWED) {
        assert_eq!(layers.last(), Some(&super::leather_shade()), "a desktop's strip is a rounded band");
    }
}

#[cfg(feature = "materials")]
#[test]
fn the_leather_of_a_touch_strip_is_lit_the_same_everywhere() {
    use crate::texture::{materials::MaterialParams, Material};
    let declared = |css: &'static str| {
        move |name: &str| -> Option<String> {
            css.split(';').find_map(|declaration| {
                let (property, value) = declaration.split_once(':')?;
                (property.trim().strip_prefix("--")? == name).then(|| value.trim().to_string())
            })
        }
    };
    let even = MaterialParams::from_custom_properties(Material::Leather, declared(super::EVEN_STRIP_CSS), [0.0; 4]);
    for (x, y) in [(0.0, 0.0), (40.0, 0.0), (40.0, 31.0), (80.0, 62.0)] {
        let light = even.shine.light_at(x, y, 80.0, 62.0);
        assert!((light - 1.0).abs() < 1e-6, "{light} at {x}, {y} of the cover over a camera's gap");
    }
    assert!(even.pillow.width <= 0.0);
    // The strip of a desktop has its light over the middle.
    let strip = MaterialParams::from_custom_properties(Material::Leather, declared(super::PILL_STRIP_CSS), [0.0; 4]);
    assert!(strip.shine.light_at(40.0, 0.0, 80.0, 62.0) > 1.1);
}

#[test]
fn a_pill_dissolves_into_the_colour_the_leather_shows() {
    use azul_css::props::{property::CssProperty, style::StyleBackgroundContent};
    let fades = super::lane_fades_ends(8.0, 44.0, None, 62.0, 0.0, 0.0, false);
    assert_eq!(fades.len(), 2);
    let (light, dark) = super::LEATHER_BASE;
    for fade in &fades {
        let colours: Vec<_> = fade
            .root
            .style
            .iter_inline_properties()
            .filter_map(|(p, _)| match p {
                CssProperty::BackgroundContent(v) => v.get_property(),
                _ => None,
            })
            .flat_map(|layers| layers.as_ref().iter())
            .filter_map(|layer| match layer {
                StyleBackgroundContent::LinearGradient(gradient) => Some(gradient),
                _ => None,
            })
            .flat_map(|gradient| gradient.stops.as_ref().iter())
            .map(|stop| stop.color.to_color_u_default())
            .filter(|colour| colour.a != 0)
            .collect();
        assert_eq!(colours, vec![light, dark], "by day and by night");
    }
}

#[test]
fn the_selected_flora_pill_has_the_gold_edge_and_the_others_have_none_and_the_change_takes_420_ms() {
    use crate::widgets::button::ButtonType;
    use azul_css::props::{basic::color::ColorU, property::CssProperty, style::StyleBorderTopColor};
    assert_eq!(super::PILL_FADE_MS, 420, "the time of the site's selected button");
    // The top of the gold edge, by day and at night.
    let gold = [ColorU::rgb(0xDC, 0xC1, 0x7C), ColorU::rgb(0xCD, 0xB2, 0x6C)];
    let gold_top = |button_type: ButtonType| {
        let css = super::pill_sized(UiTheme::Flora, button_type, &super::PILL_DESKTOP);
        css.as_ref()
            .iter()
            .filter_map(|p| match &p.property {
                CssProperty::BorderTopColor(v) => v.get_property().map(|StyleBorderTopColor { inner }| *inner),
                _ => None,
            })
            .filter(|c| gold.contains(c))
            .count()
    };
    assert!(gold_top(ButtonType::Primary) >= 2, "the selected pill has the gold edge, by day and at night");
    assert_eq!(gold_top(ButtonType::Default), 0, "a pill that is not selected has none");
    let css = super::pill_sized(UiTheme::Flora, ButtonType::Primary, &super::PILL_DESKTOP);
    let edge_width = css.as_ref().iter().rev().find_map(|p| match &p.property {
        CssProperty::BorderTopWidth(v) => v.get_property().map(|w| w.inner.number.get()),
        _ => None,
    });
    assert_eq!(edge_width, Some(1.0), "a 1 px edge");
}

#[test]
fn a_flora_pill_fades_its_face_together_and_its_label_steps_where_both_inks_read_whatever_it_changes_to() {
    use crate::widgets::{button::ButtonType, themes::flora::FloraButtonKind};
    use azul_css::props::property::CssProperty;
    for button_type in [ButtonType::Default, ButtonType::Primary] {
        let ink = FloraButtonKind::of(button_type).label_ink().expect("a pill's label has an ink").light_mode;
        for metrics in [&super::PILL_DESKTOP, &super::PILL_TOUCH] {
            let css = super::pill_sized(UiTheme::Flora, button_type, metrics);
            // The animation that governs the pill at rest: the last one declared with no condition.
            let list = css
                .as_ref()
                .iter()
                .rev()
                .filter(|p| p.apply_if.as_ref().is_empty())
                .find_map(|p| match &p.property {
                    CssProperty::Animation(value) => value.get_property().cloned(),
                    _ => None,
                })
                .expect("the pill declares its fade");
            let entries = list.as_ref();
            let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
            assert!(names.contains(&"color") && names.contains(&"background"), "{button_type:?}: {names:?}");
            for entry in entries {
                if entry.name.as_str() == "color" {
                    // The label does not fade with the face (dark to light ink under a face that goes light to
                    // dark crosses it at one frame): it holds, then takes its new colour at once.
                    assert!(entry.duration.inner <= 5, "{button_type:?}: the label's colour steps: {} ms", entry.duration.inner);
                    assert_eq!(
                        entry.delay.inner,
                        super::PILL_FADE_MS * crate::widgets::themes::flora::FLORA_LABEL_HOLD.permille(ink) / 1000,
                        "{button_type:?}: a {ink:?} label is held for its share of the face's time"
                    );
                } else {
                    assert_eq!(
                        entry.duration.inner,
                        super::PILL_FADE_MS,
                        "{button_type:?}: {} fades over the same time as the rest",
                        entry.name.as_str()
                    );
                }
            }
        }
    }
}

// ---- one rule for the phone's forms: a phone's size, on a phone or a stand-in for one ----

fn is_touch_pills(dom: &azul_core::dom::Dom) -> bool {
    fn has_touch_header(dom: &azul_core::dom::Dom) -> bool {
        dom.root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, azul_core::dom::IdOrClass::Class(n) if n.as_str() == "__azul-native-tabs-touch-header"))
    }
    has_touch_header(dom)
}

#[test]
fn auto_is_the_touch_pills_in_a_window_under_600_dp_that_sits_on_a_phone_and_the_buttons_elsewhere() {
    use azul_core::callbacks::WindowSizeScope;
    // (width in dp, sits on a simulated phone): the phone's forms only for a phone narrower than 600 dp.
    for (width, preset, touch) in [
        (412.0, true, true),     // a phone, portrait
        (599.0, true, true),
        (640.0, true, false),    // a phone on its side (852 dp in life) and a tablet: the desktop form
        (852.0, true, false),
        (1280.0, true, false),
        (412.0, false, false),   // a desktop window that is narrow: never the phone's form
        (1280.0, false, false),
    ] {
        let _scope = WindowSizeScope::enter_for_window(LogicalSize { width, height: 900.0 }, false, preset);
        let dom = TabHeader::create(labels(4)).with_theme(UiTheme::Flora).dom();
        assert_eq!(
            is_touch_pills(&dom),
            touch,
            "{width} dp, preset {preset}: {}",
            if touch { "touch pills" } else { "the desktop form" }
        );
    }
}

// ---- at rest, no pill stands under the camera: the marker's callback writes the room ----

/// A header of four tabs in the Pixel 8's band, laid out in a phone's width: the window, the strip's
/// numbers as the build made them, and the node ids of the strip, the selected pill's marker and the
/// pills. The pills are 96 px wide whatever the machine's fonts are.
struct BandStrip {
    window: crate::window::LayoutWindow,
    data: StripScrollData,
    marker: azul_core::dom::NodeId,
    pills: Vec<azul_core::dom::NodeId>,
}

fn band_strip() -> BandStrip {
    use azul_core::{
        dom::{DomId, NodeId},
        resources::RendererResources,
        styled_dom::StyledDom,
    };
    use rust_fontconfig::FcFontCache;

    use crate::{callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState};

    let size = LogicalSize { width: 411.0, height: 800.0 };
    let band = band_of(DisplayPreset::Pixel8, size.width, size.height);
    let names = StringVec::from_vec(
        ["Documents", "Reviewing", "Insertion", "Viewing"].iter().map(|s| AzString::from(*s)).collect(),
    );
    let header = TabHeader::create(names)
        .with_active_tab(1)
        .with_style(TabStyle::TouchPills)
        .with_theme(UiTheme::Flat)
        .with_status_bar(band.clone());
    let mut dom = Dom::create_body().with_child(header.dom());
    let (css, _) = azul_css::parser2::new_from_str(
        "* { margin: 0; padding: 0; } .__azul-native-tabs-touch-pill { min-width: 96px; }",
    );
    let styled = StyledDom::create(&mut dom, css);
    let mut window = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut state = FullWindowState::default();
    state.size.dimensions = size;
    window.current_window_state = state.clone();
    window
        .layout_and_generate_display_list(
            styled,
            &state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the header lays out");
    let with_class = |class: &str| -> Vec<NodeId> {
        let styled = &window.layout_results[&DomId::ROOT_ID].styled_dom;
        (0..styled.node_data.as_ref().len())
            .map(NodeId::new)
            .filter(|n| {
                styled.node_data.as_container()[*n]
                    .get_ids_and_classes()
                    .iter()
                    .any(|c| matches!(c.as_class(), Some(s) if s == class))
            })
            .collect()
    };
    let marker = with_class(SELECTED_MARKER_CLASS).first().copied().expect("the selected pill carries the marker");
    let pills = with_class("__azul-native-tabs-touch-pill");
    let data = StripScrollData::for_band(
        Some(&band),
        vec![TAB_ACTIVE_CLASS_NAME.to_string(), TAB_NOT_ACTIVE_CLASS_NAME.to_string()],
    );
    BandStrip { window, data, marker, pills }
}

/// What `AfterMount` of the marker `marker` (a node of `window`) asks for, as the shell would apply it: the changes the
/// callback queued, from the strip's numbers `data`.
fn after_mount_changes(
    window: &crate::window::LayoutWindow,
    data: &StripScrollData,
    marker: azul_core::dom::NodeId,
) -> Vec<crate::callbacks::CallbackChange> {
    use std::{collections::BTreeMap, sync::{Arc, Mutex}};

    use azul_core::{
        dom::{DomId, DomNodeId},
        geom::OptionLogicalPosition,
        gl::OptionGlContextPtr,
        refany::OptionRefAny,
        resources::RendererResources,
        styled_dom::NodeHierarchyItemId,
        window::{MonitorVec, RawWindowHandle},
    };
    use azul_css::system::SystemStyle;

    use crate::{
        callbacks::{CallbackChange, CallbackInfo, CallbackInfoRefData, ExternalSystemCallbacks},
        window_state::FullWindowState,
    };

    let renderer_resources = RendererResources::default();
    let previous_window_state: Option<FullWindowState> = None;
    let current_window_state = FullWindowState::default();
    let gl_context = OptionGlContextPtr::None;
    let scroll_states = BTreeMap::new();
    let window_handle = RawWindowHandle::Unsupported;
    let system_callbacks = ExternalSystemCallbacks::rust_internal();
    let ref_data = CallbackInfoRefData {
        layout_window: window,
        renderer_resources: &renderer_resources,
        previous_window_state: &previous_window_state,
        current_window_state: &current_window_state,
        gl_context: &gl_context,
        current_scroll_manager: &scroll_states,
        current_window_handle: &window_handle,
        system_callbacks: &system_callbacks,
        system_style: Arc::new(SystemStyle::default()),
        monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
        #[cfg(feature = "icu")]
        icu_localizer: crate::icu::IcuLocalizerHandle::default(),
        ctx: core::cell::RefCell::new(OptionRefAny::None),
    };
    let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));
    let info = CallbackInfo::new(
        &ref_data,
        &changes,
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(marker)),
        },
        OptionLogicalPosition::None,
        OptionLogicalPosition::None,
    );
    let _ = on_selected_pill_mounted(RefAny::new(data.clone()), info);
    let written = changes.lock().expect("the changes").clone();
    written
}

/// The left margins the marker's `AfterMount` writes on the pills of `strip` (node id, px).
fn margins_written(strip: &BandStrip) -> Vec<(azul_core::dom::NodeId, f32)> {
    after_mount_changes(&strip.window, &strip.data, strip.marker)
        .into_iter()
        .filter_map(|change| match change {
            crate::callbacks::CallbackChange::ChangeNodeCssProperties { node_id, properties, .. } => {
                properties.as_ref().iter().find_map(|p| match p {
                    azul_css::props::property::CssProperty::MarginLeft(v) => {
                        v.get_property().map(|m| (node_id, m.inner.to_pixels_internal(0.0, 0.0, 0.0)))
                    }
                    _ => None,
                })
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_marker_of_the_selected_pill_writes_room_before_the_pill_that_would_stand_under_the_camera() {
    use azul_core::dom::{DomId, DomNodeId};
    use azul_core::styled_dom::NodeHierarchyItemId;

    let strip = band_strip();
    assert_eq!(strip.pills.len(), 4, "the four pills");
    let widths: Vec<f32> = strip
        .pills
        .iter()
        .map(|pill| {
            strip
                .window
                .get_node_layout_rect(DomNodeId {
                    dom: DomId::ROOT_ID,
                    node: NodeHierarchyItemId::from_crate_internal(Some(*pill)),
                })
                .expect("the pill is laid out")
                .size
                .width
        })
        .collect();
    let expected = crate::widgets::tab_strip::room_around_cutouts(
        &widths,
        strip.data.lead,
        strip.data.gap,
        &strip.data.lanes,
        TOUCH_LEAD as f32,
    );
    assert!(
        expected.iter().any(|room| *room > 1.0),
        "harness: a pill of {widths:?} would stand under the camera (lanes {:?}): {expected:?}",
        strip.data.lanes
    );
    let written = margins_written(&strip);
    assert_eq!(written.len(), 4, "one margin for every pill: {written:?}");
    for ((pill, extra), (written_for, written)) in strip.pills.iter().zip(&expected).zip(&written) {
        assert_eq!(pill, written_for, "the margins are written in the order of the pills");
        assert!((extra - written).abs() < 0.01, "pill {pill:?}: wrote {written}, the plan is {extra}");
    }
}

#[test]
fn a_strip_that_places_its_pills_itself_writes_no_room() {
    let mut strip = band_strip();
    strip.data.camera_room = false;
    assert!(margins_written(&strip).is_empty(), "no margin is written for a strip that opted out");
}

#[test]
fn a_strip_with_other_lanes_mounts_a_new_marker_so_that_the_room_is_planned_again() {
    // the same tab on a Pixel 8's band and on an iPhone's island: another phone, another room around the
    // camera, and nothing else changed (the selection, the strip's width) that would tell the strip
    let marker_in = |preset: DisplayPreset| {
        let band = band_of(preset, 411.0, 800.0);
        let dom = touch_header(6, 2).with_status_bar(band).dom();
        let pills = pills_of(strip_of(&dom));
        let key = pills[2].children.as_ref().last().expect("the marker").root.get_key();
        key
    };
    assert_ne!(marker_in(DisplayPreset::Pixel8), marker_in(DisplayPreset::IPhoneDynamicIsland));
    assert_eq!(marker_in(DisplayPreset::Pixel8), marker_in(DisplayPreset::Pixel8));
}

#[test]
fn a_ribbons_row_in_the_same_band_mounts_its_own_marker_not_the_tab_bars() {
    // The ribbon's row takes the place of a tab bar's in the same band, on the same tab: the marker of the
    // one must not be taken for the marker of the other (a keyed node found again is not mounted again,
    // and nothing would plan the room around the camera for the new row).
    let band = band_of(DisplayPreset::Pixel8, 411.0, 800.0);
    let header = StripScrollData::for_band(
        Some(&band),
        vec![TAB_ACTIVE_CLASS_NAME.to_string(), TAB_NOT_ACTIVE_CLASS_NAME.to_string()],
    );
    let ribbon = StripScrollData::for_band(
        Some(&band),
        vec!["__azul-native-ribbon-tab".to_string(), "__azul-native-ribbon-appbutton".to_string()],
    );
    assert_ne!(selected_marker(header.clone(), 0).root.get_key(), selected_marker(ribbon, 0).root.get_key());
    assert_eq!(selected_marker(header.clone(), 0).root.get_key(), selected_marker(header, 0).root.get_key());
}

// ---- a ribbon in the band: the pills keep their boxes through a rebuild that moves the selection ----

/// A body with a ribbon of six tabs in a Pixel 8's status bar band, `active` selected: what the showcase's
/// "Ribbon in the band" shows.
fn ribbon_in_the_band(active: usize) -> Dom {
    use crate::widgets::ribbon::{Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, RibbonTabVec};

    let size = LogicalSize { width: 411.0, height: 800.0 };
    let band = band_of(DisplayPreset::Pixel8, size.width, size.height);
    let tabs: Vec<RibbonTab> = ["Home", "Insert", "Draw", "Design", "Layout", "Review"]
        .iter()
        .map(|name| {
            RibbonTab::new(AzString::from(*name)).with_group(
                RibbonGroup::new(AzString::from("Clipboard")).with_item(RibbonItem::LargeButton(
                    RibbonButton::new(AzString::from("content_paste"), AzString::from("Paste")),
                )),
            )
        })
        .collect();
    let ribbon = Ribbon::new(RibbonTabVec::from_vec(tabs))
        .with_active_tab(active)
        .with_tab_style(TabStyle::TouchPills)
        .with_theme(UiTheme::Flora)
        .with_status_bar(band)
        .dom_desktop();
    Dom::create_body().with_css("margin: 0px;").with_child(ribbon)
}

/// The nodes of `window` that carry `class`, in document order.
fn nodes_with(window: &crate::window::LayoutWindow, class: &str) -> Vec<azul_core::dom::NodeId> {
    let styled = &window.layout_results[&azul_core::dom::DomId::ROOT_ID].styled_dom;
    (0..styled.node_data.as_ref().len())
        .map(azul_core::dom::NodeId::new)
        .filter(|n| {
            styled.node_data.as_container()[*n]
                .get_ids_and_classes()
                .iter()
                .any(|c| matches!(c.as_class(), Some(s) if s == class))
        })
        .collect()
}

/// The laid-out boxes (x, width, height) of the pills of the ribbon in `window`: the tabs, in order.
fn pill_boxes(window: &crate::window::LayoutWindow) -> Vec<Option<(f32, f32, f32)>> {
    use azul_core::{dom::{DomId, DomNodeId}, styled_dom::NodeHierarchyItemId};

    nodes_with(window, "__azul-native-ribbon-tab")
        .into_iter()
        .map(|node| {
            window
                .get_node_layout_rect(DomNodeId {
                    dom: DomId::ROOT_ID,
                    node: NodeHierarchyItemId::from_crate_internal(Some(node)),
                })
                .map(|r| (r.origin.x, r.size.width, r.size.height))
        })
        .collect()
}

#[test]
fn the_pills_of_a_ribbon_in_the_band_keep_their_boxes_when_the_selection_moves() {
    use azul_core::{dom::DomId, resources::RendererResources, task::Instant};
    use rust_fontconfig::FcFontCache;

    use crate::{callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState};

    let size = LogicalSize { width: 411.0, height: 800.0 };
    let band = band_of(DisplayPreset::Pixel8, size.width, size.height);
    let mut state = FullWindowState::default();
    state.size.dimensions = size;
    let mut window = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    window.current_window_state = state.clone();
    let first = window.style_user_dom(ribbon_in_the_band(0));
    window
        .layout_and_generate_display_list(
            first,
            &state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the ribbon lays out");

    let boxed = |stage: &str, window: &LayoutWindow| {
        let boxes = pill_boxes(window);
        assert_eq!(boxes.len(), 6, "{stage}: the six tabs are in the tree");
        for (i, b) in boxes.iter().enumerate() {
            let (x, w, h) = b.unwrap_or_else(|| panic!("{stage}: tab {i} has no laid-out box"));
            assert!(
                x.is_finite() && w > 0.0 && h > 0.0 && x < 4000.0,
                "{stage}: tab {i} stands at x {x} with a box of {w} x {h}: {boxes:?}"
            );
        }
        boxes
    };
    let mounted = |window: &mut LayoutWindow| {
        // The marker of the selected pill mounts: the room around the camera is written as the pills' margins and
        // the window lays out again, as the shells do.
        let marker = nodes_with(window, SELECTED_MARKER_CLASS).first().copied().expect("the selected pill's marker");
        let data = StripScrollData::for_band(
            Some(&band),
            vec!["__azul-native-ribbon-tab".to_string(), "__azul-native-ribbon-appbutton".to_string()],
        );
        for change in after_mount_changes(window, &data, marker) {
            if let crate::callbacks::CallbackChange::ChangeNodeCssProperties { dom_id, node_id, properties } = change {
                let _ = window.apply_content_change_for_host(crate::overlay::ContentChange::NodeCss {
                    dom_id,
                    node_id,
                    props: properties.as_ref().to_vec(),
                    override_only: false,
                });
            }
        }
        let styled = window
            .layout_results
            .remove(&DomId::ROOT_ID)
            .map(|result| result.styled_dom)
            .expect("laid out");
        window
            .layout_and_generate_display_list(
                styled,
                &state,
                &RendererResources::default(),
                &ExternalSystemCallbacks::rust_internal(),
                &mut None,
            )
            .expect("the ribbon lays out again");
    };

    boxed("at first", &window);
    mounted(&mut window);
    boxed("after the first mount", &window);

    // The app rebuilds with the second tab selected, as the shells install a rebuild.
    let mut next = window.style_user_dom(ribbon_in_the_band(1));
    let pending = window.begin_reconciliation(DomId::ROOT_ID, &mut next, Instant::now());
    window
        .layout_new_generation(
            next,
            &state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the next ribbon lays out");
    window.finish_reconciliation(DomId::ROOT_ID, &pending);
    boxed("right after the rebuild", &window);
    for _ in 0..40 {
        let _ = window.tick_animations(1.0 / 60.0);
        let _ = window.serve_animation_frame_work();
    }
    boxed("after the fades", &window);
    mounted(&mut window);
    boxed("after the second mount", &window);
}
