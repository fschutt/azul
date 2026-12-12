//! The neutral model: references, defaults that are never invented, and lossless approvals.

use super::*;

#[test]
fn references_follow_each_forge() {
    assert_eq!(display_ref(ForgeKind::Github, ItemKind::Issue, 12), "#12");
    assert_eq!(display_ref(ForgeKind::Github, ItemKind::Change, 12), "#12");
    assert_eq!(display_ref(ForgeKind::Gitlab, ItemKind::Issue, 12), "#12");
    assert_eq!(display_ref(ForgeKind::Gitlab, ItemKind::Change, 12), "!12");
}

#[test]
fn a_missing_field_is_none_not_a_default_value() {
    let thread = Thread::default();
    assert_eq!(thread.resolved, None);
    assert_eq!(thread.outdated, None);
    let approvals = Approvals::default();
    assert_eq!(approvals.required, None);
    let change = ChangeInfo::default();
    assert_eq!(change.mergeable, None);
    assert_eq!(change.merge_state, MergeState::Unknown);
    assert_eq!(change.auto_merge, None);
}

#[test]
fn an_item_round_trips_and_tolerates_missing_fields() {
    let item = Item {
        kind: ItemKind::Change,
        number: 7,
        display_ref: display_ref(ForgeKind::Gitlab, ItemKind::Change, 7),
        title: String::from("Retry on 503"),
        state: ItemState::Merged,
        created_at: 1,
        updated_at: 2,
        change: Some(ChangeInfo {
            draft: true,
            head: BranchEnd { name: String::from("fix"), sha: String::from("abc"), repo: None },
            base: BranchEnd { name: String::from("main"), sha: String::from("def"), repo: None },
            ..ChangeInfo::default()
        }),
        ..Item::default()
    };
    let json = serde_json::to_string(&item).unwrap_or_default();
    let back: Result<Item, _> = serde_json::from_str(&json);
    assert_eq!(back.ok(), Some(item));
    // An old or sparse record: only what has no default.
    let sparse: Result<Item, _> = serde_json::from_str(
        "{\"kind\":\"issue\",\"number\":3,\"display_ref\":\"#3\",\"title\":\"t\",\"state\":\"open\",\"created_at\":0,\"updated_at\":0}",
    );
    assert!(sparse.is_ok(), "{sparse:?}");
}

#[test]
fn a_gitlab_approval_becomes_an_approved_review_and_keeps_the_original() {
    let original = serde_json::json!({"user": {"username": "mia-k"}, "approved_at": "2026-12-01T10:00:00Z"});
    let review = Review::from_approval("a1", User { login: String::from("mia-k"), ..User::default() }, Some(5), original.clone());
    assert_eq!(review.state, ReviewState::Approved);
    assert_eq!(review.author.as_ref().map(|u| u.login.as_str()), Some("mia-k"));
    assert_eq!(review.extra.get("gitlab_approval"), Some(&original));
}

#[test]
fn check_states_know_when_they_are_over() {
    assert!(!CheckState::Queued.is_done());
    assert!(!CheckState::InProgress.is_done());
    for done in [CheckState::Success, CheckState::Failure, CheckState::Skipped, CheckState::Cancelled, CheckState::TimedOut] {
        assert!(done.is_done());
    }
}

#[test]
fn kinds_serialise_as_kebab_case_names() {
    assert_eq!(serde_json::to_string(&ForgeKind::Github).unwrap_or_default(), "\"github\"");
    assert_eq!(serde_json::to_string(&ReviewState::ChangesRequested).unwrap_or_default(), "\"changes-requested\"");
    assert_eq!(serde_json::to_string(&MergeMethod::FastForward).unwrap_or_default(), "\"fast-forward\"");
}

#[test]
fn a_run_is_titled_by_its_commit_when_the_host_says_and_by_its_workflow_when_not() {
    let mut run = Run { name: String::from("CI"), ..Run::default() };
    assert_eq!(run.title(), "CI");
    run.extra.insert(String::from("display_title"), serde_json::json!("fix: retry on 503"));
    assert_eq!(run.title(), "fix: retry on 503");
    run.extra.insert(String::from("display_title"), serde_json::json!(""));
    assert_eq!(run.title(), "CI", "an empty title is no title");
    run.extra.insert(String::from("display_title"), serde_json::json!(7));
    assert_eq!(run.title(), "CI", "a title that is no text is no title");
}
