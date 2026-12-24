use super::*;
use crate::admin_model::Workspace;

#[test]
fn a_new_workspace_asks_and_an_answer_ends_the_question() {
    assert!(Workspace::default().who.is_open());
    assert!(Who::ANSWERS.iter().all(|who| !who.is_open()));
}

#[test]
fn the_answer_is_in_the_saved_file_and_an_open_question_is_not() {
    for who in Who::ANSWERS {
        let workspace = Workspace { who, ..Workspace::default() };
        let text = serde_json::to_string(&workspace).unwrap_or_default();
        assert!(text.contains("\"who\""), "{}", who.name());
        let back: Workspace = serde_json::from_str(&text).unwrap_or_default();
        assert_eq!(back.who, who);
    }
    let text = serde_json::to_string(&Workspace::default()).unwrap_or_default();
    assert!(!text.contains("\"who\""));
}

/// The answer is no work: a computer that has only it can still take a workspace over.
#[test]
fn a_workspace_with_only_an_answer_has_nothing_in_it() {
    let workspace = Workspace { who: Who::Business, ..Workspace::default() };
    assert!(workspace.is_empty() && workspace.has_nothing());
}
