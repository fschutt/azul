//! Sections as sidebars of their own, one above the other: what folds, what is said of a closed one, the keyboard.

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};

use super::*;
use crate::widgets::roving::test_support as rv;

fn s(text: &'static str) -> AzString {
    AzString::from_const_str(text)
}

fn rows(names: &[&'static str], first_tag: usize, selected: &str) -> SidebarRowVec {
    let rows: Vec<SidebarRow> = names
        .iter()
        .enumerate()
        .map(|(at, name)| SidebarRow::create(s(name)).with_tag(first_tag + at).with_selected(*name == selected))
        .collect();
    SidebarRowVec::from_vec(rows)
}

/// Areas above, the pages of "Mail" below.
fn stack(areas_open: bool, pages_open: bool) -> Sidebar {
    let areas = SidebarSection::create(s("Areas"))
        .with_rows(rows(&["Overview", "Servers", "Mail"], 10, "Mail"))
        .with_collapsible(areas_open)
        .with_dom_id(s("areas"));
    let pages = SidebarSection::create(s("Pages"))
        .with_rows(rows(&["Mailboxes", "Health"], 20, "Health"))
        .with_collapsible(pages_open)
        .with_dom_id(s("pages"));
    Sidebar::create()
        .with_section(areas)
        .with_section(pages)
        .with_section_layout(SidebarSectionLayout::Stacked)
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
}

fn has_class(dom: &Dom, class: &str) -> bool {
    dom.root.has_class(class)
}

fn collect<'a>(dom: &'a Dom, class: &str, out: &mut Vec<&'a Dom>) {
    if has_class(dom, class) {
        out.push(dom);
    }
    for child in dom.children.as_ref() {
        collect(child, class, out);
    }
}

fn all<'a>(dom: &'a Dom, class: &str) -> Vec<&'a Dom> {
    let mut out = Vec::new();
    collect(dom, class, &mut out);
    out
}

/// The names of the rows in `dom`.
fn names(dom: &Dom) -> Vec<String> {
    all(dom, SIDEBAR_ROW_CLASS).iter().map(|row| info(row).accessibility_name.as_ref().map(|n| n.as_str().to_string()).unwrap_or_default()).collect()
}

fn info(dom: &Dom) -> AccessibilityInfo {
    dom.root.get_accessibility_info().map(|info| (*info).clone()).expect("it is named")
}

fn click_event(dom: &Dom) -> Option<SidebarEvent> {
    dom.root.get_callbacks().as_ref().iter().find_map(|cb| {
        let mut data = cb.refany.clone();
        data.downcast_ref::<PartRef>().map(|part| part.event)
    })
}

fn node(idx: usize) -> DomNodeId {
    DomNodeId { dom: DomId::ROOT_ID, node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))) }
}

fn with_class(styled: &StyledDom, class: &str) -> Vec<DomNodeId> {
    let nodes = styled.node_data.as_container();
    (0..nodes.len()).filter(|i| nodes[NodeId::new(*i)].has_class(class)).map(node).collect()
}

#[test]
fn both_open_each_has_its_title_and_its_own_list() {
    let dom = stack(true, true).dom();
    let panes = all(&dom, SIDEBAR_PANE_CLASS);
    assert_eq!(names(panes[0]), ["Overview", "Servers", "Mail"]);
    assert_eq!(names(panes[1]), ["Mailboxes", "Health"]);
    for (pane, name) in panes.iter().zip(["Areas", "Pages"]) {
        assert_eq!(all(pane, SIDEBAR_SECTION_CLASS).len(), 1);
        let lists = all(pane, SIDEBAR_LIST_CLASS);
        let list = info(lists.first().expect("a list of its own"));
        assert_eq!((list.role, list.accessibility_name.as_ref().map(|n| n.as_str())), (AccessibilityRole::Outline, Some(name)));
    }
}

#[test]
fn a_closed_one_is_its_title_and_the_rows_below_keep_their_places() {
    let dom = stack(false, true).dom();
    let panes = all(&dom, SIDEBAR_PANE_CLASS);
    assert!(names(panes[0]).is_empty() && all(panes[0], SIDEBAR_LIST_CLASS).is_empty());
    let events: Vec<(usize, usize)> = all(panes[1], SIDEBAR_ROW_CLASS).iter().filter_map(|row| click_event(row)).map(|e| (e.index, e.tag)).collect();
    assert_eq!(events, [(3, 20), (4, 21)]);
}

#[test]
fn a_title_asks_for_the_other_state_of_its_own_section() {
    let dom = stack(true, false).dom();
    let asked: Vec<_> = all(&dom, SIDEBAR_SECTION_CLASS).iter().filter_map(|title| click_event(title)).map(|e| (e.kind, e.index, e.expand)).collect();
    assert_eq!(asked, [(SidebarEventKind::SectionToggled, 0, false), (SidebarEventKind::SectionToggled, 1, true)]);
}

/// The page in view is never hidden without a sign.
#[test]
fn a_closed_title_says_which_selected_row_is_behind_it() {
    let dom = stack(false, true).dom();
    let titles = all(&dom, SIDEBAR_SECTION_CLASS);
    assert!(has_class(titles[0], SIDEBAR_SECTION_CURRENT_CLASS) && !has_class(titles[1], SIDEBAR_SECTION_CURRENT_CLASS));
    assert_eq!(info(titles[0]).description.as_ref().map(|d| d.as_str()), Some("Mail"));
    assert_eq!(info(titles[1]).description.as_ref().map(|d| d.as_str()), None);
}

#[test]
fn a_title_is_a_button_of_the_keyboard_that_says_open_or_closed() {
    let dom = stack(true, false).dom();
    let states: Vec<_> = all(&dom, SIDEBAR_SECTION_CLASS)
        .iter()
        .map(|title| {
            let info = info(title);
            assert_eq!(info.role, AccessibilityRole::PushButton);
            assert_eq!(title.root.get_tab_index(), Some(TabIndex::Auto));
            info.states.as_ref().to_vec()
        })
        .collect();
    assert_eq!(states, [vec![AccessibilityState::Expanded], vec![AccessibilityState::Collapsed]]);
}

/// Each list is one stop of Tab, on its selected row; a closed one has none.
#[test]
fn every_open_list_has_one_tab_stop() {
    let stops = |sidebar: Sidebar| -> Vec<String> {
        let dom = sidebar.dom();
        all(&dom, SIDEBAR_ROW_CLASS)
            .iter()
            .filter(|row| row.root.get_tab_index() == Some(TabIndex::Auto))
            .filter_map(|row| info(row).accessibility_name.as_ref().map(|n| n.as_str().to_string()))
            .collect()
    };
    assert_eq!(stops(stack(true, true)), ["Mail", "Health"]);
    assert_eq!(stops(stack(false, true)), ["Health"]);
    assert!(stops(stack(false, false)).is_empty());
}

#[test]
fn the_arrows_walk_the_rows_of_one_list_and_stop_at_its_end() {
    let styled = StyledDom::create_from_dom(stack(true, true).dom());
    let rows = with_class(&styled, SIDEBAR_ROW_CLASS);
    let step = |from: usize, key: VirtualKeyCode| rv::press(&styled, rows[from], key, &[]).and_then(|(_, changes)| rv::focus_request(&changes));
    assert_eq!(step(0, VirtualKeyCode::Down), Some(rows[1]));
    assert_eq!(step(2, VirtualKeyCode::Up), Some(rows[1]));
    assert_eq!(step(4, VirtualKeyCode::Home), Some(rows[3]), "the first row of the lower list");
    assert_ne!(step(2, VirtualKeyCode::Down), Some(rows[3]), "the lower list is reached by Tab");
}

#[test]
fn the_dom_ids_and_the_mark_stand_at_the_title() {
    let section = SidebarSection::create(s("Areas")).with_collapsible(false).with_dom_id(s("areas")).with_status(s("warning"), s("Needs a look"));
    let dom = Sidebar::create().with_section(section).with_section_layout(SidebarSectionLayout::Stacked).with_state(SidebarState::Expanded).dom();
    let titles = all(&dom, SIDEBAR_SECTION_CLASS);
    assert!(titles[0].root.has_id("areas"));
    assert_eq!(all(titles[0], SIDEBAR_STATUS_ICON_CLASS).len(), 1);
    assert_eq!(info(titles[0]).description.as_ref().map(|d| d.as_str()), Some("Needs a look"));
}

/// The rail has the buttons of all sections, open or closed.
#[test]
fn the_rail_does_not_care_what_is_closed() {
    let with_icons = |open: bool| {
        let section = SidebarSection::create(s("Areas")).with_row(SidebarRow::create(s("Mail")).with_icon(s("mail"))).with_collapsible(open);
        Sidebar::create().with_section(section).with_section_layout(SidebarSectionLayout::Stacked).with_form(FormFactor::Desktop).dom()
    };
    for open in [true, false] {
        assert_eq!(all(&with_icons(open), SIDEBAR_BUTTON_CLASS).len(), 1);
    }
}

/// A list that was not asked to stack has no pane, no stop at its titles and one list.
#[test]
fn a_list_is_what_it_was() {
    let dom = stack(true, true).with_section_layout(SidebarSectionLayout::List).dom();
    assert!(all(&dom, SIDEBAR_PANE_CLASS).is_empty() && all(&dom, SIDEBAR_STACK_CLASS).is_empty());
    assert_eq!(names(all(&dom, SIDEBAR_LIST_CLASS)[0]), ["Overview", "Servers", "Mail", "Mailboxes", "Health"]);
    assert_eq!(Sidebar::create().section_layout, SidebarSectionLayout::List);
    assert!(all(&dom, SIDEBAR_SECTION_CLASS).iter().all(|title| title.root.get_tab_index().is_none()));
}
