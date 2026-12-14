//! A row that is expanded, a field that is read only, a column that is sorted: the states the phones have no flag for are told by a word,
//! said in the window's language, and a protected field keeps its text out of the element list.
//!
//! The element list of the iOS and Android shells carried a mixed box's word only. An expanded or collapsed row, a read only or busy
//! element, the direction of a sort and a list of many choices were not told at all. A field marked read only was told as editable, and a
//! field marked protected gave its text to the element list.
#![cfg(feature = "a11y")]

use azul_core::{
    dom::{AccessibilityInfo, AccessibilityRole, AccessibilityState, Dom, NodeType},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_css::AzString;
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    managers::a11y_snapshot::{A11yElement, A11ySnapshot},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

/// A node of `role` named `name`, with `states`.
fn node(name: &'static str, role: AccessibilityRole, states: Vec<AccessibilityState>) -> Dom {
    Dom::create_div().with_accessibility_info(AccessibilityInfo {
        states: states.into(),
        ..AccessibilityInfo::named(AzString::from_const_str(name), role)
    })
}

fn snapshot_of(lw: &mut LayoutWindow, mut dom: Dom) -> A11ySnapshot {
    let styled_dom = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    let mut dbg = Some(Vec::new());
    lw.layout_and_generate_display_list(
        styled_dom,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut dbg,
    )
    .unwrap();
    lw.build_a11y_snapshot()
}

fn named<'a>(snapshot: &'a A11ySnapshot, label: &str) -> &'a A11yElement {
    snapshot
        .elements
        .iter()
        .find(|e| e.label == label)
        .unwrap_or_else(|| panic!("`{label}` is in the element list"))
}

fn the_page() -> Dom {
    use AccessibilityRole::{ColumnHeader, ListItem, OutlineItem, PushButton};
    use AccessibilityState::{Busy, Collapsed, Expanded, Multiselectable, Readonly, SortedAscending, SortedDescending};
    Dom::create_body()
        .with_child(node("Open row", OutlineItem, vec![Expanded]))
        .with_child(node("Closed row", OutlineItem, vec![Collapsed]))
        .with_child(node("Loading", PushButton, vec![Busy]))
        .with_child(node("Name column", ColumnHeader, vec![SortedAscending]))
        .with_child(node("Size column", ColumnHeader, vec![SortedDescending]))
        .with_child(node("Files", AccessibilityRole::List, vec![Multiselectable]))
        .with_child(node("Both", ListItem, vec![Collapsed, Readonly]))
        .with_child(node("Plain", ListItem, vec![]))
}

#[test]
fn each_state_is_told_by_its_word_and_an_element_without_one_has_none() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let snapshot = snapshot_of(&mut lw, the_page());
    for (label, word) in [
        ("Open row", "Expanded"),
        ("Closed row", "Collapsed"),
        ("Loading", "Busy"),
        ("Name column", "Sorted ascending"),
        ("Size column", "Sorted descending"),
        ("Files", "Multiple selection"),
        ("Both", "Collapsed, Read only"),
    ] {
        assert_eq!(named(&snapshot, label).state_word.as_deref(), Some(word), "{label}");
    }
    assert_eq!(named(&snapshot, "Plain").state_word, None);
}

#[test]
fn the_words_are_said_in_the_language_of_the_window() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let _ = lw.set_locale("de");
    let snapshot = snapshot_of(&mut lw, the_page());
    assert_eq!(named(&snapshot, "Open row").state_word.as_deref(), Some("Aufgeklappt"));
    assert_eq!(named(&snapshot, "Name column").state_word.as_deref(), Some("Aufsteigend sortiert"));
    assert_eq!(named(&snapshot, "Both").state_word.as_deref(), Some("Zugeklappt, Schreibgesch\u{00FC}tzt"));
}

#[test]
fn a_field_marked_read_only_is_not_told_as_editable() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let field = |name: &'static str, states: Vec<AccessibilityState>| {
        Dom::create_node(NodeType::Input).with_accessibility_info(AccessibilityInfo {
            states: states.into(),
            ..AccessibilityInfo::named(AzString::from_const_str(name), AccessibilityRole::Text)
        })
    };
    let dom = Dom::create_body()
        .with_child(field("Name", vec![]))
        .with_child(field("Id", vec![AccessibilityState::Readonly]));
    let snapshot = snapshot_of(&mut lw, dom);
    assert!(named(&snapshot, "Name").editable);
    assert!(!named(&snapshot, "Id").editable, "it takes no typing");
    assert_eq!(named(&snapshot, "Id").state_word.as_deref(), Some("Read only"));
}

#[test]
fn a_protected_field_is_flagged_and_gives_its_text_to_nobody() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let field = |name: &'static str, states: Vec<AccessibilityState>| {
        Dom::create_node(NodeType::Input)
            .with_accessibility_info(AccessibilityInfo {
                states: states.into(),
                ..AccessibilityInfo::named(AzString::from_const_str(name), AccessibilityRole::Text)
            })
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("hunter2"))
    };
    let dom = Dom::create_body()
        .with_child(field("User", vec![]))
        .with_child(field("Password", vec![AccessibilityState::Protected]));
    let snapshot = snapshot_of(&mut lw, dom);
    assert!(!named(&snapshot, "User").protected);
    assert_eq!(named(&snapshot, "User").value.as_deref(), Some("hunter2"), "an ordinary field gives its text");
    let password = named(&snapshot, "Password");
    assert!(password.protected);
    assert_eq!(password.value, None, "the text of a protected field is not in the list");
    assert_eq!(password.state_word.as_deref(), Some("Protected"));
}

#[test]
fn an_item_of_a_list_that_builds_a_window_says_its_place_in_the_whole_list() {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let item = |name: &'static str, position: usize, states: Vec<AccessibilityState>| {
        Dom::create_div().with_accessibility_info(AccessibilityInfo {
            states: states.into(),
            position_in_set: Some(position).into(),
            ..AccessibilityInfo::named(AzString::from_const_str(name), AccessibilityRole::ListItem)
        })
    };
    let list = Dom::create_div()
        .with_accessibility_info(AccessibilityInfo {
            size_of_set: Some(100_000).into(),
            ..AccessibilityInfo::named(AzString::from_const_str("Rows"), AccessibilityRole::List)
        })
        .with_child(item("Seventh", 7, vec![]))
        .with_child(item("Eighth", 8, vec![AccessibilityState::Collapsed]));
    let dom = Dom::create_body()
        .with_child(list)
        .with_child(item("Alone", 3, vec![]));
    let snapshot = snapshot_of(&mut lw, dom);
    assert_eq!(named(&snapshot, "Seventh").state_word.as_deref(), Some("7 of 100,000"));
    assert_eq!(named(&snapshot, "Eighth").state_word.as_deref(), Some("Collapsed, 8 of 100,000"));
    assert_eq!(named(&snapshot, "Rows").state_word, None, "the list says nothing of its own place");
    assert_eq!(named(&snapshot, "Alone").state_word, None, "no list declares a size: nothing to say");

    let _ = lw.set_locale("de");
    let snapshot = snapshot_of(
        &mut lw,
        Dom::create_body().with_child(
            Dom::create_div()
                .with_accessibility_info(AccessibilityInfo {
                    size_of_set: Some(12).into(),
                    ..AccessibilityInfo::named(AzString::from_const_str("Zeilen"), AccessibilityRole::List)
                })
                .with_child(item("Dritte", 3, vec![])),
        ),
    );
    assert_eq!(named(&snapshot, "Dritte").state_word.as_deref(), Some("3 von 12"));
}

