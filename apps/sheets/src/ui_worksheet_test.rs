//! The quick actions of a worksheet: which are offered to which sheet, what each runs, and that only a phone has an action sheet for
//! them (a desktop has the menu at the pen). No window.

use std::{path::PathBuf, sync::Arc};

use super::*;

/// A state whose workbook holds sheets named `names`.
fn state(names: &[&str]) -> AppState {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(PathBuf::from("data"));
    let sheets = names
        .iter()
        .map(|n| crate::engine::SheetInfo {
            name: (*n).to_string(),
            color: None,
            hidden: false,
        })
        .collect();
    let snapshot = crate::worker::Snapshot {
        sheets,
        ..crate::worker::Snapshot::default()
    };
    s.cache = Arc::new(crate::ViewCache::of(snapshot));
    s
}

#[test]
fn every_quick_action_has_its_own_tag_and_a_tag_names_its_action() {
    for (i, a) in ALL.iter().enumerate() {
        assert_ne!(a.tag(), 0, "tag 0 is no row");
        assert_eq!(Quick::of_tag(a.tag()), Some(*a));
        for b in &ALL[i + 1..] {
            assert_ne!(a.tag(), b.tag(), "two actions share a tag");
        }
    }
    assert_eq!(Quick::of_tag(0), None);
    assert_eq!(Quick::of_tag(99), None);
}

#[test]
fn each_quick_action_runs_the_command_of_the_ribbons_button_of_the_same_name() {
    assert_eq!(Quick::Rename.action(), Action::RenameSheet);
    assert_eq!(Quick::Duplicate.action(), Action::DuplicateSheet);
    assert_eq!(Quick::Left.action(), Action::SheetLeft);
    assert_eq!(Quick::Right.action(), Action::SheetRight);
    assert_eq!(Quick::Color.action(), Action::TabColor);
    assert_eq!(Quick::Delete.action(), Action::DeleteSheet);
}

#[test]
fn every_quick_action_has_words_and_an_icon() {
    let _words = crate::l10n::in_english();
    for quick in ALL {
        assert!(!quick.icon().is_empty());
        let said = label(quick.key());
        assert_ne!(said.as_str(), quick.key(), "{:?} has no words", quick);
    }
    assert_eq!(label(Quick::Duplicate.key()).as_str(), "Duplicate sheet");
}

#[test]
fn the_first_sheet_cannot_move_left_the_last_cannot_move_right_and_the_only_sheet_cannot_go() {
    let s = state(&["Summary", "Monthly", "Assumptions"]);
    assert_eq!(offered(&s, 0), vec![Quick::Rename, Quick::Duplicate, Quick::Right, Quick::Color, Quick::Delete]);
    assert_eq!(ALL.len(), offered(&s, 1).len(), "a sheet in the middle has them all");
    assert_eq!(offered(&s, 2), vec![Quick::Rename, Quick::Duplicate, Quick::Left, Quick::Color, Quick::Delete]);
    let alone = state(&["Summary"]);
    assert_eq!(offered(&alone, 0), vec![Quick::Rename, Quick::Duplicate, Quick::Color]);
}

#[test]
fn a_desktop_has_no_action_sheet_and_a_phone_has_one_only_while_a_pen_was_pressed_on_a_sheet_that_is_there() {
    let _words = crate::l10n::in_english();
    let mut s = state(&["Summary", "Monthly"]);
    let app = RefAny::new(());
    assert!(sheet(&s, &app, true).is_none(), "no pen was pressed");
    s.sheet_menu = Some(1);
    assert!(sheet(&s, &app, false).is_none(), "a desktop has the menu at the pen");
    assert!(sheet(&s, &app, true).is_some());
    s.sheet_menu = Some(7);
    assert!(sheet(&s, &app, true).is_none(), "a sheet that is not there");
}
