//! The chevron of the tab strip: one per window, up while the content shows, down while it is folded;
//! a panel with the toggle shows nothing while it is folded.

use azul_core::{
    a11y::AccessibilityState,
    callbacks::WindowSizeScope,
    dom::{Dom, IdOrClass, NodeType},
    geom::LogicalSize,
};
use azul_css::{
    props::{
        layout::LayoutDisplay,
        property::{CssProperty, LayoutDisplayValue},
    },
    AzString, StringVec,
};

use super::{chevron, CONTENT_TOGGLE_CLASS};
use crate::widgets::{
    tab_strip::StatusBarBand,
    tabs::{TabContent, TabHeader, TabStyle},
    themes::UiTheme,
};

fn labels(n: usize) -> StringVec {
    StringVec::from_vec((0..n).map(|i| AzString::from(format!("Tab {i}"))).collect())
}

fn has_class(dom: &Dom, class: &str) -> bool {
    dom.root
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .any(|c| matches!(c, IdOrClass::Class(name) if name.as_str() == class))
}

/// How many nodes of `dom` are the chevron.
fn chevrons_in(dom: &Dom) -> usize {
    usize::from(has_class(dom, CONTENT_TOGGLE_CLASS)) + dom.children.as_ref().iter().map(chevrons_in).sum::<usize>()
}

/// The chevron under `dom`, wherever the bar hangs it (a row of buttons holds it over the leather).
fn find_chevron(dom: &Dom) -> Option<&Dom> {
    if has_class(dom, CONTENT_TOGGLE_CLASS) {
        return Some(dom);
    }
    dom.children.as_ref().iter().find_map(find_chevron)
}

/// The face of a pill that is not selected, which the chevron wears.
fn face() -> azul_css::dynamic_selector::CssPropertyWithConditionsVec {
    crate::widgets::ribbon::strip_button_style(UiTheme::Flora)
}

fn window() -> LogicalSize {
    LogicalSize { width: 411.0, height: 914.0 }
}

/// The icon of the chevron `node`, in its box or bare.
fn glyph_of(node: &Dom) -> &Dom {
    let first = &node.children.as_ref()[0];
    if matches!(first.root.get_node_type(), NodeType::Icon(_)) {
        first
    } else {
        &first.children.as_ref()[0]
    }
}

fn bar(style: TabStyle) -> TabHeader {
    TabHeader::create(labels(4)).with_style(style).with_theme(UiTheme::Flora).with_content_toggle(true)
}

#[test]
fn a_bar_that_asks_for_the_chevron_draws_it_in_every_style_and_one_that_does_not_draws_none() {
    for style in [TabStyle::Rectangular, TabStyle::Pills, TabStyle::TouchPills] {
        assert_eq!(chevrons_in(&bar(style).dom()), 1, "{style:?}");
        let plain = TabHeader::create(labels(4)).with_style(style).with_theme(UiTheme::Flora);
        assert_eq!(chevrons_in(&plain.dom()), 0, "{style:?}: not asked for");
    }
}

#[test]
fn a_window_has_exactly_one_chevron_whatever_its_page_holds() {
    let _scope = WindowSizeScope::enter(window());
    let first = bar(TabStyle::Pills).dom();
    let second = bar(TabStyle::TouchPills).dom();
    let third = bar(TabStyle::Rectangular).dom();
    assert_eq!(
        chevrons_in(&first) + chevrons_in(&second) + chevrons_in(&third),
        1,
        "the first bar of the build has it"
    );
    assert_eq!(chevrons_in(&first), 1, "and it is the first");
    // A build of its own starts again.
    drop(_scope);
    let _scope = WindowSizeScope::enter(window());
    assert_eq!(chevrons_in(&bar(TabStyle::Pills).dom()), 1, "the next build has its own chevron");
}

#[test]
fn the_chevron_points_up_while_the_content_shows_and_down_while_it_is_folded() {
    // The name is a KEY of the engine's words, said in the window's language by the accessibility tree.
    for (hidden, icon, state, name) in [
        (false, "expand_less", AccessibilityState::Expanded, "azul-tabs-content-hide"),
        (true, "expand_more", AccessibilityState::Collapsed, "azul-tabs-content-show"),
    ] {
        let node = chevron(hidden, 28.0, face(), false);
        let glyph = glyph_of(&node);
        assert!(
            matches!(glyph.root.get_node_type(), NodeType::Icon(name) if name.as_str() == icon),
            "hidden={hidden}: the {icon} glyph"
        );
        let info = node.root.get_accessibility_info().expect("the chevron is named");
        assert_eq!(info.accessibility_name.as_ref().map(AzString::as_str), Some(name));
        assert!(
            info.accessibility_name.as_ref().is_some_and(AzString::is_localizable),
            "hidden={hidden}: the name is a key to translate, not a word of English"
        );
        assert!(info.states.as_ref().contains(&state), "hidden={hidden}: {state:?}");
        assert!(node.root.get_tab_index().is_some(), "it takes the keyboard");
        assert_eq!(node.root.get_callbacks().as_ref().len(), 2, "a click, and Enter or Space");
    }
}

/// The last inline value of the property of `node` that `pick` reads.
fn last_inline<T>(node: &Dom, pick: impl Fn(&CssProperty) -> Option<T>) -> Option<T> {
    node.root.style.iter_inline_properties().filter_map(|(p, _)| pick(p)).last()
}

fn width_of(node: &Dom) -> Option<f32> {
    last_inline(node, |p| match p {
        CssProperty::Width(v) => match v.get_property() {
            Some(azul_css::props::layout::LayoutWidth::Px(px)) => Some(px.number.get()),
            _ => None,
        },
        _ => None,
    })
}

fn height_of(node: &Dom) -> Option<f32> {
    last_inline(node, |p| match p {
        CssProperty::Height(v) => match v.get_property() {
            Some(azul_css::props::layout::LayoutHeight::Px(px)) => Some(px.number.get()),
            _ => None,
        },
        _ => None,
    })
}

fn font_px_of(node: &Dom) -> Option<f32> {
    last_inline(node, |p| match p {
        CssProperty::FontSize(v) => v.get_property().map(|f| f.inner.number.get()),
        _ => None,
    })
}

#[test]
fn a_desktop_chevron_is_a_square_as_tall_as_a_pill_and_a_phones_is_48_wide() {
    use crate::widgets::tabs::{PILL_HEIGHT, TOUCH_PILL_HEIGHT};
    let desktop = chevron(false, 28.0, face(), false);
    let phone = chevron(false, 60.0, face(), true);
    #[allow(clippy::cast_precision_loss)] // a few px
    for (name, node, width, height, glyph) in [
        ("a desktop", &desktop, super::CONTENT_TOGGLE_PX, PILL_HEIGHT as f32, 20.0),
        ("a phone", &phone, super::CONTENT_TOGGLE_PHONE_PX, TOUCH_PILL_HEIGHT as f32, 24.0),
    ] {
        assert!(matches!(glyph_of(node).root.get_node_type(), NodeType::Icon(_)), "{name}: the glyph is in it");
        assert_eq!(width_of(node), Some(width), "{name}: the width of the face");
        assert_eq!(height_of(node), Some(height), "{name}: the height of the pills");
        assert_eq!(font_px_of(node), Some(glyph), "{name}: the glyph's size");
        // The face of a pill that is not selected: an edge and the leather.
        let edge = node.root.style.iter_inline_properties().any(|(p, _)| matches!(p, CssProperty::BorderTopWidth(_)));
        let ground = node.root.style.iter_inline_properties().any(|(p, _)| matches!(p, CssProperty::BackgroundContent(_)));
        assert!(edge && ground, "{name}: the face of a pill that is not selected");
    }
    assert_eq!(width_of(&desktop), height_of(&desktop), "a desktop's is a square");
    assert!(super::CONTENT_TOGGLE_PHONE_PX >= 48.0, "a finger's target on a phone is 48 dp wide");
}

#[test]
fn the_chevron_of_the_build_is_drawn_as_the_windows_flag_says() {
    let hidden_icon = |hidden: bool| {
        let _scope = WindowSizeScope::enter_with(window(), hidden);
        let dom = bar(TabStyle::Pills).dom();
        let found = find_chevron(&dom)
            .map(|c| matches!(glyph_of(c).root.get_node_type(), NodeType::Icon(n) if n.as_str() == "expand_more"))
            .expect("the chevron is in the bar");
        found
    };
    assert!(!hidden_icon(false), "shown: up");
    assert!(hidden_icon(true), "folded: down");
}

#[test]
fn a_desktops_chevron_closes_the_row_and_a_phones_leads_it_over_the_leather() {
    // A row of pills: the chevron is the last node of the header, after the pills' row.
    let with = bar(TabStyle::Pills).dom();
    let without = TabHeader::create(labels(4)).with_style(TabStyle::Pills).with_theme(UiTheme::Flora).dom();
    assert_eq!(chevrons_in(&with), 1);
    assert_eq!(chevrons_in(&without), 0);
    assert_eq!(
        with.children.as_ref().len(),
        without.children.as_ref().len() + 1,
        "one node more in the header: the chevron"
    );
    assert!(has_class(with.children.as_ref().last().expect("a child"), CONTENT_TOGGLE_CLASS), "the last node of the row");
    // A phone's strip in the band: the first lane begins at the window's edge, the chevron stands there, and
    // the pills start after it.
    let band = StatusBarBand::from_display(
        &azul_core::display_features::DisplayFeatures::simulate(
            azul_core::display_features::DisplayPreset::Pixel8,
            window(),
        ),
        &azul_core::display_features::DisplayPreset::Pixel8.safe_area(window()),
        window(),
    );
    let with = bar(TabStyle::TouchPills).with_status_bar(band.clone()).dom();
    let without = TabHeader::create(labels(4))
        .with_style(TabStyle::TouchPills)
        .with_theme(UiTheme::Flora)
        .with_status_bar(band)
        .dom();
    assert_eq!(chevrons_in(&with), 1);
    assert_eq!(
        with.children.as_ref().len(),
        without.children.as_ref().len() + 2,
        "two nodes more in the header: a stretch of leather under the chevron, and the chevron"
    );
}

fn displays_nothing(panel: &Dom) -> bool {
    panel
        .root
        .style
        .iter_inline_properties()
        .any(|(prop, _)| matches!(prop, CssProperty::Display(LayoutDisplayValue::Exact(LayoutDisplay::None))))
}

#[test]
fn a_panel_with_the_toggle_shows_nothing_while_the_content_is_folded() {
    let panel = |toggle: bool| TabContent::new(Dom::create_p_with_text("Home panel")).with_content_toggle(toggle).dom();
    {
        let _scope = WindowSizeScope::enter_with(window(), true);
        assert!(displays_nothing(&panel(true)), "folded: nothing");
        assert!(!displays_nothing(&panel(false)), "a panel that did not ask keeps showing");
    }
    {
        let _scope = WindowSizeScope::enter_with(window(), false);
        assert!(!displays_nothing(&panel(true)), "shown: it shows");
    }
    // Outside a build there is no window to fold for.
    assert!(!displays_nothing(&panel(true)));
}

#[test]
fn a_panel_leaves_room_at_its_left_for_a_rail() {
    use azul_css::props::{layout::LayoutMarginLeft, property::CssProperty as P};
    let margin_left = |inset: f32| {
        TabContent::new(Dom::create_p_with_text("x")).with_content_inset(inset).dom().root.style.iter_inline_properties().find_map(
            |(prop, _)| match prop {
                P::MarginLeft(value) => value.get_property().map(|m: &LayoutMarginLeft| m.inner.to_pixels_internal(0.0, 16.0, 16.0)),
                _ => None,
            },
        )
    };
    assert_eq!(margin_left(0.0), None, "no inset, no margin");
    assert_eq!(margin_left(18.0), Some(18.0), "the rail's width");
}

/// The first node of `dom` (itself or below) of the class `class`.
fn find_class<'a>(dom: &'a Dom, class: &str) -> Option<&'a Dom> {
    if has_class(dom, class) {
        return Some(dom);
    }
    dom.children.as_ref().iter().find_map(|child| find_class(child, class))
}

/// A ribbon of one tab with one group (a large button), the chevron asked for or not.
fn ribbon(toggle: bool) -> crate::widgets::ribbon::Ribbon {
    use crate::widgets::ribbon::{Ribbon, RibbonButton, RibbonGroup, RibbonItem, RibbonTab, RibbonTabVec};
    let group = RibbonGroup::new("Clipboard".into()).with_item(RibbonItem::LargeButton(RibbonButton::new(
        "content_paste".into(),
        "Paste".into(),
    )));
    Ribbon::new(RibbonTabVec::from_vec(vec![RibbonTab::new("Home".into()).with_group(group)]))
        .with_theme(UiTheme::Flora)
        .with_content_toggle(toggle)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[test]
fn a_ribbon_of_a_window_of_compact_height_shows_the_chevron_whether_the_app_asked_or_not() {
    use azul_core::callbacks::take_recorded_size_queries;
    // A phone held sideways (865 x 411 on a preset, the audit's window): the band is the vertical chrome that takes the height,
    // so the ribbon draws the chevron that unfolds it, and the band shows nothing while the window's flag says folded (the engine
    // sets it at the first layout of such a window: `tab_fold`). The flag as it is: folded, and unfolded by a person.
    let built = |width: f32, height: f32, phone: bool, hidden: bool, asked: bool| {
        let _ = take_recorded_size_queries();
        let _scope = WindowSizeScope::enter_for_window(LogicalSize::new(width, height), hidden, phone);
        ribbon(asked).dom_desktop()
    };
    let band_folded = |dom: &Dom| {
        displays_nothing(find_class(dom, "__azul-native-ribbon-content").expect("the ribbon has its band"))
    };

    let folded = built(865.0, 411.0, true, true, false);
    assert_eq!(chevrons_in(&folded), 1, "the app did not ask: the chevron is there all the same");
    assert!(band_folded(&folded), "folded: the band shows nothing, the window keeps its height");
    let unfolded = built(915.0, 411.0, true, false, false);
    assert_eq!(chevrons_in(&unfolded), 1, "a person unfolded it with the chevron");
    assert!(!band_folded(&unfolded), "unfolded: the band shows");

    // Upright, or on a desk: the ribbon is as the app made it, whatever the flag says (a band with no chevron never folds).
    for (width, height, phone) in [
        (411.0, 914.0, true),
        (1280.0, 800.0, true),
        (1280.0, 800.0, false),
        (865.0, 411.0, false),
        (800.0, 450.0, false),
    ] {
        for hidden in [false, true] {
            let dom = built(width, height, phone, hidden, false);
            assert_eq!(chevrons_in(&dom), 0, "{width} x {height}, a phone's preset {phone}: no chevron the app did not ask for");
            assert!(!band_folded(&dom), "{width} x {height}: the band shows");
        }
    }

    // An app that asked keeps what it had in every window.
    let asked = built(1280.0, 800.0, false, true, true);
    assert_eq!(chevrons_in(&asked), 1);
    assert!(band_folded(&asked));
}


#[test]
fn a_desktop_ribbon_has_the_chevron_last_in_its_tab_row_and_a_phones_first() {
    use azul_core::callbacks::WindowSizeScope;
    let size = LogicalSize { width: 1280.0, height: 800.0 };
    let _scope = WindowSizeScope::enter_with(size, false);
    let dom = ribbon(true).with_tab_style(TabStyle::Pills).dom_desktop();
    let row = find_class(&dom, "__azul-native-ribbon-tabbar").expect("the tab row");
    let kids = row.children.as_ref();
    assert!(has_class(kids.last().expect("a child"), CONTENT_TOGGLE_CLASS), "a desktop: the last element of the row");
    assert!(!has_class(&kids[0], CONTENT_TOGGLE_CLASS), "a desktop: not the first");
    drop(_scope);
    let _scope = WindowSizeScope::enter_with(LogicalSize { width: 411.0, height: 914.0 }, false);
    let dom = ribbon(true).with_tab_style(TabStyle::TouchPills).dom_desktop();
    let row = find_class(&dom, "__azul-native-ribbon-tabbar").expect("the tab row");
    assert!(has_class(&row.children.as_ref()[0], CONTENT_TOGGLE_CLASS), "a phone: the first element of the row");
}
