//! The section headers of a thumbnail strip: the pen that asks for a new title (a button with a name and a place in the Tab order,
//! there when the app changes titles), and the indent of the items under a header, also in a window that starts below one.

use azul_core::{
    a11y::AccessibilityRole,
    dom::{DomId, DomNodeId, NodeId, TabIndex},
    events::{EventFilter, HoverEventFilter},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};

use super::*;
use crate::widgets::{
    roving::test_support as rv,
    themes::{theme_blocks::checks, theme_checks},
};

type Log = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

extern "C" fn record(mut data: RefAny, _: CallbackInfo, e: ThumbnailStripEvent) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(format!("{:?} {} {}", e.kind, e.index, e.target));
    }
    Update::RefreshDom
}

fn log() -> Log {
    std::sync::Arc::new(std::sync::Mutex::new(Vec::new()))
}

fn item(n: usize) -> ThumbnailItem {
    ThumbnailItem::create(
        Dom::create_div(),
        AzString::from(format!("{}", n + 1)),
        AzString::from(format!("Slide {}", n + 1)),
    )
}

fn id(n: NodeId) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(n)),
    }
}

/// The strip's direct children's node ids, in order.
fn children(styled: &StyledDom) -> Vec<NodeId> {
    let hierarchy = styled.node_hierarchy.as_ref();
    let mut out = Vec::new();
    let mut next = hierarchy[0].first_child_id(NodeId::new(0));
    while let Some(n) = next {
        out.push(n);
        next = hierarchy[n.index()].next_sibling_id();
    }
    out
}

/// Four slides with a section "Intro" at the first.
fn strip(log: &Log) -> ThumbnailStrip {
    ThumbnailStrip::create(ThumbnailItemVec::from_vec(vec![
        item(0).with_section(AzString::from("Intro")),
        item(1),
        item(2),
        item(3),
    ]))
    .with_theme(UiTheme::Flat)
    .with_on_event(RefAny::new(log.clone()), record as ThumbnailStripOnEventCallbackType)
}

fn has_class(styled: &StyledDom, node: NodeId, class: &str) -> bool {
    styled.node_data.as_ref()[node.index()]
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .any(|c| c.as_class() == Some(class))
}

/// The pen of the first header: the part after the chevron.
fn pen_of(styled: &StyledDom) -> NodeId {
    let header = children(styled)[0];
    let hierarchy = styled.node_hierarchy.as_ref();
    let chevron = hierarchy[header.index()].first_child_id(header).expect("the chevron");
    hierarchy[chevron.index()].next_sibling_id().expect("the pen after the chevron")
}

#[test]
fn the_pen_of_a_header_asks_for_a_new_title_and_the_section_does_not_fold() {
    let log = log();
    let styled = StyledDom::create_from_dom(strip(&log).with_rename_sections(true).dom());
    let pen = pen_of(&styled);
    assert!(has_class(&styled, pen, SECTION_PEN_CLASS), "the second part of the header is the pen");
    rv::fire(&styled, id(pen), EventFilter::Hover(HoverEventFilter::Click)).expect("the pen");
    assert_eq!(
        *log.lock().expect("log"),
        vec![String::from("SectionRename 0 0")],
        "one report for the pen; the header's fold is not reported with it"
    );
}

#[test]
fn the_pen_is_a_button_with_a_name_and_a_place_in_the_tab_order() {
    let styled = StyledDom::create_from_dom(strip(&log()).with_rename_sections(true).dom());
    let data = &styled.node_data.as_ref()[pen_of(&styled).index()];
    let info = data.get_accessibility_info().expect("an accessible name");
    assert_eq!(info.role, AccessibilityRole::PushButton);
    assert_eq!(info.accessibility_name.as_ref().map(|n| n.as_str()), Some("azul-thumbnails-section-rename"), "a key of the engine's words");
    assert_eq!(data.get_tab_index(), Some(TabIndex::Auto), "the keyboard reaches it (Enter and Space are the synthetic click)");
}

#[test]
fn a_strip_whose_app_does_not_change_titles_has_no_pen() {
    let styled = StyledDom::create_from_dom(strip(&log()).dom());
    let header = children(&styled)[0];
    let hierarchy = styled.node_hierarchy.as_ref();
    let mut parts = Vec::new();
    let mut next = hierarchy[header.index()].first_child_id(header);
    while let Some(n) = next {
        parts.push(n);
        next = hierarchy[n.index()].next_sibling_id();
    }
    assert_eq!(parts.len(), 2, "the chevron and the title");
    assert!(parts.iter().all(|n| !has_class(&styled, *n, SECTION_PEN_CLASS)));
}

#[test]
fn the_items_of_a_section_stand_in_from_the_left_in_a_column_and_the_others_do_not() {
    let margin = CssProperty::const_margin_left(LayoutMarginLeft::const_px(SECTION_INDENT_PX));
    let dom = ThumbnailStrip::create(ThumbnailItemVec::from_vec(vec![
        item(0),
        item(1).with_section(AzString::from("A")),
        item(2),
    ]))
    .with_on_event(RefAny::new(log()), record as ThumbnailStripOnEventCallbackType)
    .with_theme(UiTheme::Flat)
    .dom();
    let kids = dom.children.as_ref();
    assert_eq!(kids.len(), 4, "item 1, the header, items 2 and 3");
    assert!(!checks::live_properties(&kids[0]).contains(&margin), "before the first section: no indent");
    assert!(checks::live_properties(&kids[2]).contains(&margin), "in the section: indented");
    assert!(checks::live_properties(&kids[3]).contains(&margin));
    let grid = ThumbnailStrip::create(ThumbnailItemVec::from_vec(vec![item(0).with_section(AzString::from("A")), item(1)]))
        .with_layout(ThumbnailStripLayout::Grid)
        .with_theme(UiTheme::Flat)
        .dom();
    assert!(!checks::live_properties(&grid.children.as_ref()[2]).contains(&margin), "a grid has no indent");
}

#[test]
fn a_window_that_starts_below_a_header_stands_in_from_the_left_like_the_items_around_it() {
    let margin = CssProperty::const_margin_left(LayoutMarginLeft::const_px(SECTION_INDENT_PX));
    let window = |headers_above: usize| {
        ThumbnailStrip::create(ThumbnailItemVec::from_vec(vec![item(5), item(6)]))
            .with_window(5, 20, 1)
            .with_headers_outside(headers_above, 0)
            .with_theme(UiTheme::Flat)
            .dom()
    };
    let indented = |dom: &Dom| {
        dom.children
            .as_ref()
            .iter()
            .filter(|kid| theme_checks::has_class(kid, ITEM_CLASS))
            .map(|kid| checks::live_properties(kid).contains(&margin))
            .collect::<Vec<_>>()
    };
    assert_eq!(indented(&window(1)), vec![true, true], "the header that holds them is above the window");
    assert_eq!(indented(&window(0)), vec![false, false], "no header above: the items are not in a section");
}
