use super::*;
use crate::admin_model::Workspace;

#[test]
fn each_sidebar_opens_and_closes_by_itself() {
    let mut closed = ClosedBars::default();
    assert!(Bar::ALL.iter().all(|bar| closed.fold(*bar) == Fold::Open));
    closed.set(Bar::Pages, Fold::Closed);
    assert_eq!((closed.fold(Bar::Areas), closed.fold(Bar::Pages)), (Fold::Open, Fold::Closed));
    closed.set(Bar::Areas, Fold::Closed);
    closed.set(Bar::Pages, Fold::Open);
    assert_eq!(closed.names(), "areas");
}

#[test]
fn what_is_closed_is_in_the_saved_file_and_an_untouched_sidebar_is_not() {
    let mut workspace = Workspace::default();
    assert!(!serde_json::to_string(&workspace).unwrap_or_default().contains("closed_bars"));
    workspace.closed_bars.set(Bar::Areas, Fold::Closed);
    let text = serde_json::to_string(&workspace).unwrap_or_default();
    let back: Workspace = serde_json::from_str(&text).unwrap_or_default();
    assert_eq!(back.closed_bars.fold(Bar::Areas), Fold::Closed);
    assert_eq!(back.closed_bars, workspace.closed_bars);
}

/// A closed sidebar is no work: a computer that has only it can still take a workspace over.
#[test]
fn a_workspace_with_only_a_closed_sidebar_has_nothing_in_it() {
    let mut workspace = Workspace::default();
    workspace.closed_bars.set(Bar::Areas, Fold::Closed);
    assert!(workspace.is_empty() && workspace.has_nothing());
}
