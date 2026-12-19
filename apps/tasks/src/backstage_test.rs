//! The FILE pages inside the frame.

use std::sync::Arc;

use azul_pim::testing::TempDir;
use azul_storage::LocalDrive;

use super::*;
use crate::views::{Smart, View};

/// Every text node under `dom`, in document order.
fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn state() -> (Tasks, TempDir) {
    let dir = TempDir::create();
    let s = Tasks::new(Arc::new(LocalDrive::new(&dir.0)), dir.0.clone(), View::Smart(Smart::All));
    (s, dir)
}

#[test]
fn the_settings_have_four_categories_and_three_week_starts() {
    assert_eq!(
        CATEGORIES,
        ["aztasks-settings-general", "aztasks-settings-reminders", "aztasks-group-appearance", "aztasks-settings-data"]
    );
    assert_eq!(WEEK_STARTS[0].0, Weekday::Mon);
    assert_eq!(Page::ALL.len(), 3);
}

#[test]
fn the_pages_are_the_body_only_while_one_is_open() {
    let (mut s, _dir) = state();
    assert!(!shown(&s), "a window starts in the tasks");
    s.page = Some(Page::About);
    assert!(shown(&s));
}

#[test]
fn a_desktop_lists_settings_shortcuts_and_about_in_order() {
    let _words = crate::l10n::in_english();
    let (s, _dir) = state();
    let mut all = Vec::new();
    texts(&backstage(&s, &RefAny::new(()), Page::About, "flat", false), &mut all);
    let mut at = 0;
    for name in ["Settings", "Keyboard shortcuts", "About"] {
        let found = all[at..].iter().position(|t| t == name).unwrap_or_else(|| panic!("{name} missing or out of order: {all:?}"));
        at += found + 1;
    }
}

#[test]
fn every_page_has_its_own_stable_id() {
    let found: Vec<String> = Page::ALL.iter().map(|p| ids::backstage_page(p.word()).as_str().to_string()).collect();
    assert_eq!(found, ["__aztasks_backstage-settings", "__aztasks_backstage-shortcuts", "__aztasks_backstage-about"]);
}
