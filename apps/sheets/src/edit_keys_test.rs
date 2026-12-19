//! R-095: while a cell is edited, a desktop has a small ✓ and ✗ in front of the formula bar (Enter and Escape for the mouse and a touch
//! laptop); a phone has them in its quadrant, and nothing is edited, nothing stands there.

use std::path::PathBuf;

use super::*;

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.get_ids_and_classes().as_ref().iter().any(|c| matches!(c, azul::dom::IdOrClass::Id(name) if name.as_str() == id))
        || dom.children.as_ref().iter().any(|c| has_id(c, id))
}

#[test]
fn a_desktop_editing_a_cell_has_the_check_and_the_cross_in_front_of_the_formula_and_nothing_else_has() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(PathBuf::from("data"));
    let app = RefAny::new(());
    let (commit, cancel) = (ids::FORMULA_COMMIT, ids::FORMULA_CANCEL);
    let (commit, cancel) = (commit.as_str(), cancel.as_str());
    let idle = band(&s, &app, false, 1280.0);
    assert!(!has_id(&idle, commit) && !has_id(&idle, cancel), "nothing is edited");
    s.view.edit_mode = CellGridEditMode::Edit;
    let desktop = band(&s, &app, false, 1280.0);
    assert!(has_id(&desktop, commit) && has_id(&desktop, cancel), "a desktop editing a cell");
    let phone = band(&s, &app, true, 412.0);
    assert!(!has_id(&phone, commit) && !has_id(&phone, cancel), "a phone has Enter and Cancel in its quadrant");
}

#[test]
fn the_check_commits_and_the_cross_cancels() {
    let _words = crate::l10n::in_english();
    assert_eq!(edit_keys(&RefAny::new(())).len(), 2);
    let editing: Vec<Action> = quadrant_actions(true).iter().map(|(_, _, action)| *action).take(2).collect();
    assert_eq!(editing, [Action::CommitEdit, Action::CancelEdit], "the same two commands as the phone's quadrant");
}
