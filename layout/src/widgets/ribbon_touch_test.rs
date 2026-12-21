//! The ribbon's touch pills: the tab row as a scrolling row of 32 px pills with a padded target, the
//! status bar's band around the cutouts, and the flip of the content band.
//!
//! Not compiled by the author (house rule).

use azul_core::{
    display_features::{DisplayFeatures, DisplayPreset},
    dom::{Dom, IdOrClass::Class},
    geom::LogicalSize,
};
use azul_css::AzString;

use super::*;
use crate::widgets::{tab_flip::TabFlip, tab_strip::StatusBarBand, tabs::TabStyle};

const TAB_BAR: &str = "__azul-native-ribbon-tabbar";
const CONTENT: &str = "__azul-native-ribbon-content";
const TAB: &str = "__azul-native-ribbon-tab";
const TAB_SCROLL: &str = "__azul-native-ribbon-tab-scroll";

fn has_class(node: &Dom, name: &str) -> bool {
    node.root
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .any(|c| matches!(c, Class(s) if s.as_str() == name))
}

fn tabs(n: usize) -> RibbonTabVec {
    RibbonTabVec::from_vec(
        (0..n)
            .map(|i| RibbonTab::new(AzString::from(format!("TAB {i}"))))
            .collect(),
    )
}

extern "C" fn on_tab(_: RefAny, _: CallbackInfo, _: usize) -> Update {
    Update::DoNothing
}

fn touch(n: usize) -> Ribbon {
    Ribbon::new(tabs(n))
        .with_tab_style(TabStyle::TouchPills)
        .with_theme(UiTheme::Flat)
}

fn pixel_8_band() -> StatusBarBand {
    let size = LogicalSize {
        width: 360.0,
        height: 720.0,
    };
    StatusBarBand::from_display(
        &DisplayFeatures::simulate(DisplayPreset::Pixel8, size),
        &DisplayPreset::Pixel8.safe_area(size),
        size,
    )
}

fn child_with<'a>(dom: &'a Dom, class: &str) -> &'a Dom {
    dom.children
        .as_ref()
        .iter()
        .find(|c| has_class(c, class))
        .unwrap_or_else(|| panic!("a child with the class {class}"))
}

/// The tabs of a row: its children with the tab class - the children of the scrolling row of the desktop pills, else of the bar.
fn pills_of(bar: &Dom) -> Vec<&Dom> {
    let row = bar
        .children
        .as_ref()
        .iter()
        .find(|c| has_class(c, TAB_SCROLL))
        .unwrap_or(bar);
    row.children
        .as_ref()
        .iter()
        .filter(|c| has_class(c, TAB))
        .collect()
}

#[test]
fn the_touch_pills_are_a_row_of_tabs_with_a_padded_target_and_the_selected_one_a_marker() {
    let dom = touch(4).with_active_tab(1).dom_desktop();
    let bar = child_with(&dom, TAB_BAR);
    let pills = pills_of(bar);
    assert_eq!(pills.len(), 4);
    for (i, pill) in pills.iter().enumerate() {
        // The label, the hit area, and for the selected tab the marker.
        assert_eq!(pill.children.as_ref().len(), if i == 1 { 3 } else { 2 }, "pill {i}");
    }
}

#[test]
fn the_desktop_pills_are_a_scrolling_row_between_the_application_button_and_the_end() {
    use azul_core::dom::{ComponentEventFilter, EventFilter};

    let looks = [(TabStyle::Pills, true), (TabStyle::Rectangular, false), (TabStyle::TouchPills, false)];
    for (style, scrolls) in looks {
        let dom = Ribbon::new(tabs(4))
            .with_tab_style(style)
            .with_theme(UiTheme::Flat)
            .with_app_button(RibbonAppButton::new(AzString::from("FILE")))
            .with_strip_end(Dom::create_div())
            .with_active_tab(2)
            .dom_desktop();
        let bar = child_with(&dom, TAB_BAR);
        let row = bar.children.as_ref().iter().find(|c| has_class(c, TAB_SCROLL));
        assert_eq!(row.is_some(), scrolls, "{style:?}: the desktop pills have a row of their own, no other look does");
        let Some(row) = row else { continue };
        // The tabs, then the filler: the row is what scrolls.
        let kids = row.children.as_ref();
        assert_eq!(kids.len(), 4 + 1, "four tabs and the filler");
        assert!(kids[..4].iter().all(|k| has_class(k, TAB)), "the tabs come first");
        assert!(has_class(&kids[4], "__azul-native-ribbon-tab-filler"), "the filler is the row's last");
        // The selected tab, and only it, carries the marker that brings it into view.
        let marked: Vec<usize> = kids[..4]
            .iter()
            .enumerate()
            .filter(|(_, k)| k.children.as_ref().iter().any(|c| has_class(c, "__azul-tabs-selected-marker")))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(marked, vec![2], "the selected tab, after its label");
        for (i, tab) in kids[..4].iter().enumerate() {
            let label = &tab.children.as_ref()[0];
            assert!(!has_class(label, "__azul-tabs-selected-marker"), "tab {i}: the label stays the first child");
        }
        // The row hears its own resize (a window of another width brings the selected tab into view again).
        let heard = row
            .root
            .get_callbacks()
            .as_ref()
            .iter()
            .filter(|cb| matches!(cb.event, EventFilter::Component(ComponentEventFilter::NodeResized)))
            .count();
        assert_eq!(heard, 1);
        // The button and the end stay in the bar, out of the row: they do not scroll away.
        let in_bar = |class: &str| bar.children.as_ref().iter().any(|c| has_class(c, class));
        assert!(in_bar("__azul-native-ribbon-appbutton"), "the application button");
        assert!(in_bar(RIBBON_STRIP_END_CLASS), "the strip's end");
        assert!(in_bar(TAB_SCROLL), "the row");
        // The row is the one that scrolls, with no bar, and takes the room the button and the end leave.
        // (written as CSS text: `Dom::with_css` keeps it in the node's scoped sheet, `NodeData::set_css` in its own style)
        let own: Vec<&azul_css::props::property::CssProperty> = row
            .css
            .as_slice()
            .iter()
            .chain(core::iter::once(&row.root.style))
            .flat_map(|sheet| sheet.iter_inline_properties().map(|(p, _)| p))
            .collect();
        let has = |want: &dyn Fn(&azul_css::props::property::CssProperty) -> bool| own.iter().any(|p| want(p));
        use azul_css::props::{layout::LayoutOverflow, property::CssProperty as P};
        assert!(has(&|p| matches!(p, P::OverflowX(v) if v.get_property() == Some(&LayoutOverflow::Auto))), "scrolls sideways");
        assert!(has(&|p| matches!(p, P::OverflowY(v) if v.get_property() == Some(&LayoutOverflow::Hidden))), "not up and down");
        assert!(
            has(&|p| matches!(p, P::ScrollbarWidth(v) if v.get_property() == Some(&azul_css::props::style::LayoutScrollbarWidth::None))),
            "no scrollbar"
        );
        assert!(has(&|p| matches!(p, P::FlexGrow(v) if v.get_property().is_some_and(|g| g.inner.get() >= 1.0))), "takes the room");
        assert!(has(&|p| matches!(p, P::MinWidth(_))), "and shrinks below its tabs");
    }
}

#[test]
fn the_other_looks_are_built_as_they_were() {
    for style in [TabStyle::Pills, TabStyle::Rectangular] {
        let dom = Ribbon::new(tabs(3))
            .with_tab_style(style)
            .with_theme(UiTheme::Flat)
            .dom_desktop();
        let bar = child_with(&dom, TAB_BAR);
        for pill in pills_of(bar) {
            assert!(
                pill.children.as_ref().len() <= 1 + 2,
                "{style:?}: a label, at most the curves of a tab"
            );
        }
    }
}

#[test]
fn in_the_status_bars_band_the_row_sits_in_a_header_with_a_cover_over_the_camera() {
    let dom = touch(5).with_status_bar(pixel_8_band()).dom_desktop();
    // The first child of the ribbon is the header of the band: one stretch of leather under the
    // whole row, the row, the fades at the row's two ends, and one cover for the camera's gap.
    let header = &dom.children.as_ref()[0];
    assert!(!has_class(header, TAB_BAR), "the row is inside the header");
    assert_eq!(header.children.as_ref().len(), 1 + 1 + 2 + 1);
    assert!(header.children.as_ref().iter().any(|c| has_class(c, TAB_BAR)));
}

#[test]
fn without_a_band_the_row_is_the_first_child() {
    let dom = touch(5).dom_desktop();
    assert!(has_class(&dom.children.as_ref()[0], TAB_BAR));
}

#[test]
fn a_window_without_a_cutout_or_a_status_bar_has_no_band_to_go_into() {
    let size = LogicalSize {
        width: 900.0,
        height: 700.0,
    };
    let band = StatusBarBand::from_display(
        &DisplayFeatures::none(),
        &azul_css::system::SafeAreaInsets::default(),
        size,
    );
    let dom = touch(3).with_status_bar(band).dom_desktop();
    assert!(has_class(&dom.children.as_ref()[0], TAB_BAR));
}

#[test]
fn the_content_band_flips_with_a_vertical_swipe_when_somebody_is_told() {
    let flipping = touch(3)
        .with_active_tab(1)
        .with_on_tab_click(RefAny::new(1u8), on_tab as RibbonOnTabClickCallbackType)
        .dom_desktop();
    let band = child_with(&flipping, CONTENT);
    // Touch start, move, end, cancel, and the wheel.
    assert_eq!(band.root.get_callbacks().as_ref().len(), 5);
    assert!(band.root.get_dataset().is_some());
    // The chips of the neighbours: tab 0 before, tab 2 after.
    assert!(band.children.as_ref().len() >= 2);
}

#[test]
fn the_band_does_not_flip_without_somebody_to_tell_or_when_off() {
    let silent = touch(3).dom_desktop();
    assert!(child_with(&silent, CONTENT).root.get_callbacks().as_ref().is_empty());
    let off = touch(3)
        .with_on_tab_click(RefAny::new(1u8), on_tab as RibbonOnTabClickCallbackType)
        .with_flip(TabFlip::Off)
        .dom_desktop();
    assert!(child_with(&off, CONTENT).root.get_callbacks().as_ref().is_empty());
    // The desktop pills never flip: the flip is the touch strip's.
    let pills = Ribbon::new(tabs(3))
        .with_tab_style(TabStyle::Pills)
        .with_theme(UiTheme::Flat)
        .with_on_tab_click(RefAny::new(1u8), on_tab as RibbonOnTabClickCallbackType)
        .dom_desktop();
    assert!(child_with(&pills, CONTENT).root.get_callbacks().as_ref().is_empty());
}

#[test]
fn a_ribbon_asks_for_nothing_by_default() {
    let ribbon = Ribbon::new(tabs(2));
    assert!(ribbon.status_bar.is_none());
    assert_eq!(ribbon.flip, TabFlip::AtEdges);
}

#[test]
fn the_touch_ribbons_tab_row_listens_to_its_own_resize() {
    use azul_core::dom::{ComponentEventFilter, EventFilter};

    let dom = touch(4).with_active_tab(1).dom_desktop();
    let bar = child_with(&dom, TAB_BAR);
    let heard = bar
        .root
        .get_callbacks()
        .as_ref()
        .iter()
        .filter(|cb| matches!(cb.event, EventFilter::Component(ComponentEventFilter::NodeResized)))
        .count();
    assert_eq!(heard, 1, "a turn of the phone moves the lanes: the row hears it");
}

// ---- the window's chevron and the fold of the content band ----

/// The first node of `dom` (itself included) with the class `name`.
fn find_class<'a>(dom: &'a Dom, name: &str) -> Option<&'a Dom> {
    if has_class(dom, name) {
        return Some(dom);
    }
    dom.children.as_ref().iter().find_map(|child| find_class(child, name))
}

fn count_class(dom: &Dom, name: &str) -> usize {
    usize::from(has_class(dom, name)) + dom.children.as_ref().iter().map(|c| count_class(c, name)).sum::<usize>()
}

fn shows_nothing(node: &Dom) -> bool {
    use azul_css::props::{
        layout::LayoutDisplay,
        property::{CssProperty, LayoutDisplayValue},
    };
    node.root
        .style
        .iter_inline_properties()
        .any(|(prop, _)| matches!(prop, CssProperty::Display(LayoutDisplayValue::Exact(LayoutDisplay::None))))
}

#[test]
fn a_ribbon_that_asks_for_the_chevron_draws_it_and_folds_its_content_band_with_the_window() {
    use azul_core::callbacks::WindowSizeScope;
    const CHEVRON: &str = "__azul-tab-content-toggle";
    let size = LogicalSize { width: 411.0, height: 914.0 };
    for (style, band) in [(TabStyle::Pills, false), (TabStyle::TouchPills, false), (TabStyle::TouchPills, true)] {
        let build = |toggle: bool| {
            let mut ribbon = Ribbon::new(tabs(3)).with_tab_style(style).with_content_toggle(toggle);
            if band {
                ribbon = ribbon.with_status_bar(pixel_8_band());
            }
            ribbon.dom_desktop()
        };
        let label = format!("{style:?}, band {band}");
        // Asked for: one chevron, and the band shows while the window's content shows ...
        {
            let _scope = WindowSizeScope::enter_with(size, false);
            let dom = build(true);
            assert_eq!(count_class(&dom, CHEVRON), 1, "{label}");
            assert!(!shows_nothing(find_class(&dom, CONTENT).expect("the band")), "{label}: shown");
        }
        // ... and folds away while it is folded; the row stays.
        {
            let _scope = WindowSizeScope::enter_with(size, true);
            let dom = build(true);
            assert_eq!(count_class(&dom, CHEVRON), 1, "{label}");
            assert!(shows_nothing(find_class(&dom, CONTENT).expect("the band")), "{label}: folded");
            assert!(find_class(&dom, TAB).is_some(), "{label}: the tabs stay");
            // Not asked for: no chevron, and the band is not the chevron's.
            let plain = build(false);
            assert_eq!(count_class(&plain, CHEVRON), 0, "{label}: not asked for");
            assert!(!shows_nothing(find_class(&plain, CONTENT).expect("the band")), "{label}: not asked for");
        }
    }
}

#[test]
fn a_ribbon_leaves_room_at_the_left_of_its_content_band_for_a_rail() {
    use azul_css::props::{layout::LayoutMarginLeft, property::CssProperty as P};
    let margin_left = |inset: f32| {
        let dom = Ribbon::new(tabs(3)).with_tab_style(TabStyle::Pills).with_content_inset(inset).dom_desktop();
        find_class(&dom, CONTENT).and_then(|band| {
            band.root.style.iter_inline_properties().find_map(|(prop, _)| match prop {
                P::MarginLeft(value) => value.get_property().map(|m: &LayoutMarginLeft| m.inner.to_pixels_internal(0.0, 16.0, 16.0)),
                _ => None,
            })
        })
    };
    assert_eq!(margin_left(0.0), None, "no inset, no margin");
    assert_eq!(margin_left(18.0), Some(18.0), "the rail's width");
}

/// The row of buttons is chrome: it takes at most 1.3 of the user's text size (`--azul-text-scale-max`, which inherits to the
/// buttons and their icons), as the tab header's rows do. The ribbon's own row did not carry it: AzMail's icon pills (a ribbon
/// with touch pills) had their glyphs cropped at a text size of 2.0 while the tab header's pills were fine.
#[test]
fn the_ribbons_rows_of_buttons_carry_the_chromes_text_size_cap() {
    use azul_css::css::CssDeclaration;

    let carries = |dom: &Dom| {
        dom.root.style.rules.as_ref().iter().any(|rule| {
            rule.declarations.as_ref().iter().any(|declaration| {
                matches!(declaration, CssDeclaration::CustomProperty(property)
                    if property.name.as_str() == "azul-text-scale-max" && property.value.as_str() == "1.3")
            })
        })
    };
    for (style, capped) in [(TabStyle::Pills, true), (TabStyle::TouchPills, true), (TabStyle::Rectangular, false)] {
        let dom = Ribbon::new(tabs(3)).with_tab_style(style).with_theme(UiTheme::Flat).dom_desktop();
        assert_eq!(carries(child_with(&dom, TAB_BAR)), capped, "{style:?}");
    }
}


// ---- the leather: one surface, one golden line ----

/// Whether `node` wears the leather material among its backgrounds.
fn wears_leather(node: &Dom) -> bool {
    use azul_css::props::{property::CssProperty, style::StyleBackgroundContent};
    node.root.style.iter_inline_properties().any(|(prop, _)| match prop {
        CssProperty::BackgroundContent(layers) => layers.get_property().is_some_and(|layers| {
            layers
                .as_ref()
                .iter()
                .any(|layer| matches!(layer, StyleBackgroundContent::Image(name) if name.as_str() == "azul-builtin:leather"))
        }),
        _ => false,
    })
}

/// The left margin of `node`, px.
fn margin_left_of(node: &Dom) -> Option<f32> {
    use azul_css::props::{layout::LayoutMarginLeft, property::CssProperty as P};
    // inline declarations resolve last-wins: a later margin replaces an earlier one
    node.root
        .style
        .iter_inline_properties()
        .filter_map(|(prop, _)| match prop {
            P::MarginLeft(value) => value.get_property().map(|m: &LayoutMarginLeft| m.inner.to_pixels_internal(0.0, 16.0, 16.0)),
            _ => None,
        })
        .last()
}

#[test]
fn a_touch_ribbon_stands_on_one_leather_surface_with_one_golden_line_under_its_band() {
    use crate::widgets::tabs::RULE_CLASS;
    for band in [true, false] {
        let mut ribbon = touch(5).with_theme(UiTheme::Flora);
        if band {
            ribbon = ribbon.with_status_bar(pixel_8_band());
        }
        let dom = ribbon.dom_desktop();
        let label = format!("band {band}");
        assert!(wears_leather(&dom), "{label}: the ribbon's chrome is leather");
        // The header, the band, and the line that closes it: no other child between the header and the band.
        let children = dom.children.as_ref();
        assert_eq!(children.len(), 3, "{label}: header, band, line");
        assert!(has_class(&children[2], RIBBON_RULE_CLASS), "{label}: the line closes the band");
        assert_eq!(count_class(&dom, RIBBON_RULE_CLASS), 1, "{label}: one golden line");
        assert_eq!(count_class(&dom, RULE_CLASS), 0, "{label}: no golden line of the strip's own under the pills");
    }
}

#[test]
fn the_golden_line_of_a_touch_band_starts_where_the_band_does() {
    use azul_core::callbacks::WindowSizeScope;
    let size = LogicalSize { width: 411.0, height: 914.0 };
    let line_inset = |folded: bool| {
        let _scope = WindowSizeScope::enter_with(size, folded);
        let dom = touch(3)
            .with_theme(UiTheme::Flora)
            .with_content_toggle(true)
            .with_content_inset(36.0)
            .dom_desktop();
        margin_left_of(find_class(&dom, RIBBON_RULE_CLASS).expect("the golden line"))
    };
    assert_eq!(line_inset(false), Some(36.0), "beside the rail while the band shows");
    assert_eq!(line_inset(true), None, "the whole width while the band is folded away");
}

/// The left margins of `dom` and of every node under it, px.
fn margins_in(dom: &Dom, out: &mut Vec<f32>) {
    out.extend(margin_left_of(dom));
    for child in dom.children.as_ref() {
        margins_in(child, out);
    }
}

#[test]
fn a_small_command_with_no_icon_starts_its_label_at_the_buttons_own_padding() {
    let style = RibbonStyle::office_2013();
    let margins = |button: RibbonButton| {
        let mut out = Vec::new();
        margins_in(&expand_ribbon_button(button, false, &style, UiTheme::Flora), &mut out);
        out
    };
    let paste = RibbonButton::new(AzString::from(""), AzString::from("Paste"));
    assert!(
        !margins(paste).contains(&5.0),
        "a label alone is not pushed right by the space an icon would leave"
    );
    let copy = RibbonButton::new(AzString::from("content_copy"), AzString::from("Copy"));
    assert!(margins(copy).contains(&5.0), "after an icon the label keeps its 5 px");
}
