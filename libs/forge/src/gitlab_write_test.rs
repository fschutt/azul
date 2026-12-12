//! The GitLab writes: the exact method, path and JSON each call sends, how logins become ids, how
//! a review becomes its parts, and what GitLab cannot do.

use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::model::ItemState;
use crate::http::Session;
use crate::testkit::{api_reply, ScriptedApi};
use crate::transport::{ApiReply, ApiRoot, ApiTransport, TransportKind};
use crate::write::ReviewComment;

/// A door that lets the test read what the provider sent.
struct Shared(Arc<ScriptedApi>);

impl ApiTransport for Shared {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.send(request)
    }
}

fn provider() -> (GitlabProvider, Arc<ScriptedApi>) {
    let api = Arc::new(ScriptedApi::new(TransportKind::Http));
    let root = ApiRoot::gitlab("gitlab.com").expect("root");
    let session = Session::new(Box::new(Shared(api.clone())), root);
    (GitlabProvider::new(session, "gitlab.com"), api)
}

fn reply(api: &ScriptedApi, status: u16, body: &Value) {
    api.push(Ok(api_reply(status, &[], &body.to_string())));
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

const BASE: &str = "projects/acme%2Fpayments-api";

/// Method, path and parsed body of every request so far.
fn sent(api: &ScriptedApi) -> Vec<(ApiMethod, String, Option<Value>)> {
    api.requests()
        .into_iter()
        .map(|r| {
            let body = r.body.as_deref().and_then(|b| serde_json::from_slice(b).ok());
            (r.method, r.path, body)
        })
        .collect()
}

fn item_json(iid: u64, title: &str) -> Value {
    json!({
        "iid": iid, "title": title, "state": "opened", "created_at": "2026-12-09T12:00:00Z",
        "updated_at": "2026-12-09T12:00:00Z", "description": "", "web_url": "https://gitlab.com/acme/payments-api/-/issues/1",
        "author": {"username": "ada", "id": 1}
    })
}

fn users(id: u64) -> Value {
    json!([{"id": id, "username": "ada"}])
}

#[test]
fn draft_markers_come_off_in_every_spelling() {
    assert_eq!(strip_draft("Draft: Add login"), "Add login");
    assert_eq!(strip_draft("draft:Add login"), "Add login");
    assert_eq!(strip_draft("[Draft] Add login"), "Add login");
    assert_eq!(strip_draft("(draft) Add login"), "Add login");
    assert_eq!(strip_draft("Draft: [Draft] Add login"), "Add login");
    assert_eq!(strip_draft("Add a Draft: mode"), "Add a Draft: mode");
    assert_eq!(strip_draft("  Plain"), "Plain");
}

#[test]
fn an_issue_is_opened_with_labels_joined_and_logins_turned_into_ids() {
    let (mut p, api) = provider();
    reply(&api, 200, &users(42));
    reply(&api, 201, &item_json(12, "Crash on start"));
    let issue = p
        .create_issue(
            &repo(),
            &NewIssue {
                title: String::from("Crash on start"),
                body: String::from("It crashes."),
                labels: vec![String::from("bug"), String::from("ui")],
                assignees: vec![String::from("ada")],
                milestone: Some(3),
            },
        )
        .expect("issue");
    assert_eq!((issue.number, issue.kind), (12, ItemKind::Issue));
    assert_eq!(
        sent(&api),
        vec![
            (ApiMethod::Get, String::from("users?username=ada"), None),
            (
                ApiMethod::Post,
                format!("{BASE}/issues"),
                Some(json!({"title": "Crash on start", "description": "It crashes.", "labels": "bug,ui", "assignee_ids": [42], "milestone_id": 3}))
            ),
        ]
    );
}

#[test]
fn a_login_the_host_does_not_know_stops_the_write() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!([]));
    let result = p.create_issue(
        &repo(),
        &NewIssue { title: String::from("t"), assignees: vec![String::from("nobody")], ..NewIssue::default() },
    );
    assert!(matches!(result, Err(ForgeError::Limit(_))), "{result:?}");
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn a_login_with_odd_characters_is_encoded_in_the_query() {
    let (mut p, api) = provider();
    reply(&api, 200, &users(5));
    reply(&api, 201, &item_json(1, "t"));
    p.create_issue(
        &repo(),
        &NewIssue { title: String::from("t"), assignees: vec![String::from("a b&c")], ..NewIssue::default() },
    )
    .expect("issue");
    assert_eq!(sent(&api)[0].1, "users?username=a%20b%26c");
}

#[test]
fn a_merge_request_is_opened_as_a_draft_with_a_title_prefix() {
    let (mut p, api) = provider();
    let mut mr = item_json(7, "Draft: Add login");
    mr["source_branch"] = json!("login");
    reply(&api, 201, &mr);
    let change = p
        .create_change(
            &repo(),
            &NewChange {
                title: String::from("Add login"),
                body: String::from("Closes #3"),
                head: String::from("login"),
                base: String::from("main"),
                draft: true,
            },
        )
        .expect("change");
    assert_eq!(change.kind, ItemKind::Change);
    assert_eq!(
        sent(&api)[0],
        (
            ApiMethod::Post,
            format!("{BASE}/merge_requests"),
            Some(json!({"source_branch": "login", "target_branch": "main", "title": "Draft: Add login", "description": "Closes #3"}))
        )
    );
}

#[test]
fn a_draft_title_is_not_marked_twice_and_a_fork_is_refused() {
    let (mut p, api) = provider();
    reply(&api, 201, &item_json(7, "Draft: Add login"));
    p.create_change(
        &repo(),
        &NewChange { title: String::from("Draft: Add login"), head: String::from("login"), base: String::from("main"), draft: true, ..NewChange::default() },
    )
    .expect("change");
    assert_eq!(sent(&api)[0].2.as_ref().map(|b| b["title"].clone()), Some(json!("Draft: Add login")));
    let fork = NewChange { title: String::from("t"), head: String::from("someone:login"), base: String::from("main"), ..NewChange::default() };
    assert!(matches!(p.create_change(&repo(), &fork), Err(ForgeError::Limit(_))));
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn an_issue_edit_uses_state_events_and_reads_the_item_again() {
    let (mut p, api) = provider();
    reply(&api, 200, &item_json(5, "New"));
    let mut closed = item_json(5, "New");
    closed["state"] = json!("closed");
    reply(&api, 200, &closed);
    let item = p
        .edit_item(
            &repo(),
            ItemKind::Issue,
            5,
            &ItemEdit {
                title: Some(String::from("New")),
                state: Some(Openness::Closed),
                labels: Some(vec![String::from("a"), String::from("b")]),
                milestone: Some(None),
                ..ItemEdit::default()
            },
        )
        .expect("item");
    assert_eq!(item.state, ItemState::Closed);
    let calls = sent(&api);
    assert_eq!(
        calls[0],
        (
            ApiMethod::Put,
            format!("{BASE}/issues/5"),
            Some(json!({"title": "New", "state_event": "close", "labels": "a,b", "milestone_id": 0}))
        )
    );
    assert_eq!((calls[1].0, calls[1].1.clone()), (ApiMethod::Get, format!("{BASE}/issues/5")));
}

#[test]
fn reopening_and_clearing_labels_and_assignees() {
    let (mut p, api) = provider();
    reply(&api, 200, &item_json(5, "t"));
    reply(&api, 200, &item_json(5, "t"));
    p.edit_item(
        &repo(),
        ItemKind::Issue,
        5,
        &ItemEdit {
            state: Some(Openness::Open),
            labels: Some(Vec::new()),
            assignees: Some(Vec::new()),
            ..ItemEdit::default()
        },
    )
    .expect("item");
    assert_eq!(
        sent(&api)[0].2,
        Some(json!({"state_event": "reopen", "labels": "", "assignee_ids": []}))
    );
}

#[test]
fn a_text_over_the_cap_is_refused_before_anything_is_sent() {
    let (mut p, api) = provider();
    assert!(matches!(
        p.comment(&repo(), ItemKind::Change, 1, &"x".repeat(65_537)),
        Err(ForgeError::Limit(_))
    ));
    assert!(matches!(
        p.edit_item(&repo(), ItemKind::Issue, 1, &ItemEdit::default()),
        Err(ForgeError::Limit(_))
    ));
    assert!(api.requests().is_empty());
}

fn note_json(id: u64, body: &str) -> Value {
    json!({"id": id, "body": body, "created_at": "2026-12-09T12:00:00Z", "author": {"username": "ada", "id": 1}})
}

#[test]
fn a_note_is_added_edited_and_deleted_under_the_items_own_segment() {
    let (mut p, api) = provider();
    reply(&api, 201, &note_json(77, "Looks good"));
    let made = p.comment(&repo(), ItemKind::Change, 4, "Looks good").expect("note");
    assert_eq!(made.id, "77");
    reply(&api, 200, &note_json(77, "Looks fine"));
    p.edit_comment(&repo(), ItemKind::Change, 4, "77", "Looks fine").expect("edited");
    api.push(Ok(api_reply(204, &[], "")));
    p.delete_comment(&repo(), ItemKind::Issue, 9, "78").expect("deleted");
    assert_eq!(
        sent(&api),
        vec![
            (ApiMethod::Post, format!("{BASE}/merge_requests/4/notes"), Some(json!({"body": "Looks good"}))),
            (ApiMethod::Put, format!("{BASE}/merge_requests/4/notes/77"), Some(json!({"body": "Looks fine"}))),
            (ApiMethod::Delete, format!("{BASE}/issues/9/notes/78"), None),
        ]
    );
    assert!(p.delete_comment(&repo(), ItemKind::Issue, 9, "7/8").is_err());
    assert_eq!(api.requests().len(), 3);
}

#[test]
fn a_review_is_its_parts_in_order_discussions_then_the_note_then_the_approval() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"diff_refs": {"base_sha": "b0", "start_sha": "s0", "head_sha": "h0"}}));
    reply(&api, 201, &json!({"id": "d1"}));
    reply(&api, 201, &json!({"id": "d2"}));
    reply(&api, 201, &note_json(5, "Summary"));
    reply(&api, 201, &json!({}));
    p.submit_review(
        &repo(),
        4,
        &NewReview {
            verdict: ReviewState::Approved,
            body: String::from("Summary"),
            commit_sha: Some(String::from("abc1234")),
            comments: vec![
                ReviewComment { path: String::from("src/a.rs"), line: 10, start_line: None, side: Side::New, body: String::from("one") },
                ReviewComment { path: String::from("src/b.rs"), line: 20, start_line: None, side: Side::Old, body: String::from("two") },
            ],
        },
    )
    .expect("review");
    let mr = format!("{BASE}/merge_requests/4");
    let position = |path: &str, key: &str, line: u32| {
        json!({"position_type": "text", "base_sha": "b0", "start_sha": "s0", "head_sha": "h0", "old_path": path, "new_path": path, (key): line})
    };
    assert_eq!(
        sent(&api),
        vec![
            (ApiMethod::Get, mr.clone(), None),
            (ApiMethod::Post, format!("{mr}/discussions"), Some(json!({"body": "one", "position": position("src/a.rs", "new_line", 10)}))),
            (ApiMethod::Post, format!("{mr}/discussions"), Some(json!({"body": "two", "position": position("src/b.rs", "old_line", 20)}))),
            (ApiMethod::Post, format!("{mr}/notes"), Some(json!({"body": "Summary"}))),
            (ApiMethod::Post, format!("{mr}/approve"), Some(json!({"sha": "abc1234"}))),
        ]
    );
}

#[test]
fn a_bare_approval_is_one_call_and_a_plain_note_is_one_call() {
    let (mut p, api) = provider();
    reply(&api, 201, &json!({}));
    reply(&api, 201, &note_json(5, "note"));
    let review = |verdict, body: &str| NewReview { verdict, body: body.to_string(), commit_sha: None, comments: Vec::new() };
    p.submit_review(&repo(), 4, &review(ReviewState::Approved, "")).expect("approve");
    p.submit_review(&repo(), 4, &review(ReviewState::Commented, "note")).expect("comment");
    assert_eq!(
        sent(&api),
        vec![
            (ApiMethod::Post, format!("{BASE}/merge_requests/4/approve"), Some(json!({}))),
            (ApiMethod::Post, format!("{BASE}/merge_requests/4/notes"), Some(json!({"body": "note"}))),
        ]
    );
}

#[test]
fn asking_for_changes_is_refused_with_a_reason_and_sends_nothing() {
    let (mut p, api) = provider();
    let review = NewReview { verdict: ReviewState::ChangesRequested, body: String::from("No."), commit_sha: None, comments: Vec::new() };
    match p.submit_review(&repo(), 4, &review) {
        Err(ForgeError::Limit(why)) => assert!(why.contains("GitLab"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(api.requests().is_empty());
}

#[test]
fn a_review_that_stops_in_the_middle_leaves_the_earlier_parts_and_says_so() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"diff_refs": {"base_sha": "b0", "start_sha": "s0", "head_sha": "h0"}}));
    reply(&api, 201, &json!({"id": "d1"}));
    reply(&api, 400, &json!({"message": "line_code is invalid"}));
    let result = p.submit_review(
        &repo(),
        4,
        &NewReview {
            verdict: ReviewState::Commented,
            body: String::new(),
            commit_sha: None,
            comments: vec![
                ReviewComment { path: String::from("a.rs"), line: 1, start_line: None, side: Side::New, body: String::from("one") },
                ReviewComment { path: String::from("a.rs"), line: 999, start_line: None, side: Side::New, body: String::from("two") },
            ],
        },
    );
    assert!(matches!(result, Err(ForgeError::Status { status: 400, .. })), "{result:?}");
    assert_eq!(api.requests().len(), 3);
}

#[test]
fn a_merge_request_without_diff_refs_cannot_take_comments_on_code() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"title": "t"}));
    let review = NewReview {
        verdict: ReviewState::Commented,
        body: String::new(),
        commit_sha: None,
        comments: vec![ReviewComment { path: String::from("a.rs"), line: 1, start_line: None, side: Side::New, body: String::from("x") }],
    };
    assert!(matches!(p.submit_review(&repo(), 4, &review), Err(ForgeError::Parse(_))));
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn reviewers_keep_the_ones_already_asked() {
    let (mut p, api) = provider();
    reply(&api, 200, &users(30));
    reply(&api, 200, &json!({"reviewers": [{"id": 10}, {"id": 30}]}));
    reply(&api, 200, &json!({}));
    p.request_reviewers(&repo(), 4, &[String::from("ada")]).expect("asked");
    assert_eq!(
        sent(&api),
        vec![
            (ApiMethod::Get, String::from("users?username=ada"), None),
            (ApiMethod::Get, format!("{BASE}/merge_requests/4"), None),
            (ApiMethod::Put, format!("{BASE}/merge_requests/4"), Some(json!({"reviewer_ids": [10, 30]}))),
        ]
    );
    assert!(p.request_reviewers(&repo(), 4, &[]).is_err());
}

#[test]
fn a_new_reviewer_is_added_after_the_old_ones() {
    let (mut p, api) = provider();
    reply(&api, 200, &users(31));
    reply(&api, 200, &json!({"reviewers": [{"id": 10}]}));
    reply(&api, 200, &json!({}));
    p.request_reviewers(&repo(), 4, &[String::from("grace")]).expect("asked");
    assert_eq!(sent(&api)[2].2, Some(json!({"reviewer_ids": [10, 31]})));
}

#[test]
fn a_merge_sends_squash_the_commit_text_and_the_head_it_expects() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"state": "merged", "squash_commit_sha": "cafe123"}));
    let outcome = p
        .merge(
            &repo(),
            4,
            &MergeRequest {
                method: MergeMethod::Squash,
                title: Some(String::from("Add login (!4)")),
                message: Some(String::from("Body")),
                expected_head: Some(String::from("abc1234")),
                when_checks_pass: false,
            },
        )
        .expect("merge");
    assert_eq!(outcome, MergeOutcome::Merged { sha: Some(String::from("cafe123")) });
    assert_eq!(
        sent(&api)[0],
        (
            ApiMethod::Put,
            format!("{BASE}/merge_requests/4/merge"),
            Some(json!({
                "squash": true, "auto_merge": false, "merge_when_pipeline_succeeds": false,
                "squash_commit_message": "Add login (!4)\n\nBody", "sha": "abc1234"
            }))
        )
    );
}

#[test]
fn a_plain_merge_uses_the_merge_commit_message() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"state": "merged", "merge_commit_sha": "beef456"}));
    let how = MergeRequest { message: Some(String::from("Merge it")), ..MergeRequest::default() };
    assert_eq!(p.merge(&repo(), 4, &how).expect("merge"), MergeOutcome::Merged { sha: Some(String::from("beef456")) });
    assert_eq!(
        sent(&api)[0].2,
        Some(json!({"squash": false, "auto_merge": false, "merge_when_pipeline_succeeds": false, "merge_commit_message": "Merge it"}))
    );
}

#[test]
fn merge_when_the_pipeline_passes_is_queued() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"state": "opened", "merge_when_pipeline_succeeds": true}));
    let how = MergeRequest { when_checks_pass: true, ..MergeRequest::default() };
    assert_eq!(p.merge(&repo(), 4, &how).expect("queued"), MergeOutcome::Queued);
    let body = sent(&api)[0].2.clone().expect("body");
    assert_eq!((body["auto_merge"].clone(), body["merge_when_pipeline_succeeds"].clone()), (json!(true), json!(true)));
}

#[test]
fn a_merge_that_did_not_happen_is_an_error_and_a_refusal_is_the_hosts() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"state": "opened"}));
    assert!(matches!(p.merge(&repo(), 4, &MergeRequest::default()), Err(ForgeError::Status { status: 405, .. })));
    reply(&api, 405, &json!({"message": "405 Method Not Allowed"}));
    assert!(matches!(p.merge(&repo(), 4, &MergeRequest::default()), Err(ForgeError::Status { status: 405, .. })));
    reply(&api, 409, &json!({"message": "SHA does not match HEAD of source branch"}));
    assert!(matches!(p.merge(&repo(), 4, &MergeRequest::default()), Err(ForgeError::Status { status: 409, .. })));
}

#[test]
fn rebase_is_not_a_choice_of_the_client() {
    let (mut p, api) = provider();
    let how = MergeRequest { method: MergeMethod::Rebase, ..MergeRequest::default() };
    assert!(matches!(p.merge(&repo(), 4, &how), Err(ForgeError::Limit(_))));
    assert!(api.requests().is_empty());
}

#[test]
fn a_branch_is_deleted_by_its_encoded_name() {
    let (mut p, api) = provider();
    api.push(Ok(api_reply(204, &[], "")));
    p.delete_branch(&repo(), "feature/login").expect("deleted");
    assert_eq!(
        sent(&api)[0],
        (ApiMethod::Delete, format!("{BASE}/repository/branches/feature%2Flogin"), None)
    );
    assert!(p.delete_branch(&repo(), "a/../b").is_err());
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn draft_is_a_title_prefix_set_and_removed_and_a_no_op_is_not_written() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"title": "Add login"}));
    reply(&api, 200, &json!({}));
    p.set_draft(&repo(), 4, true).expect("draft");
    reply(&api, 200, &json!({"title": "[Draft] Add login"}));
    reply(&api, 200, &json!({}));
    p.set_draft(&repo(), 4, false).expect("ready");
    reply(&api, 200, &json!({"title": "Add login"}));
    p.set_draft(&repo(), 4, false).expect("no-op");
    let calls = sent(&api);
    assert_eq!(calls[1], (ApiMethod::Put, format!("{BASE}/merge_requests/4"), Some(json!({"title": "Draft: Add login"}))));
    assert_eq!(calls[3], (ApiMethod::Put, format!("{BASE}/merge_requests/4"), Some(json!({"title": "Add login"}))));
    assert_eq!(calls.len(), 5);
}

#[test]
fn a_pipeline_is_retried_or_cancelled_and_both_reruns_are_a_retry() {
    let (mut p, api) = provider();
    for _ in 0..3 {
        reply(&api, 201, &json!({"id": 9001}));
    }
    p.rerun(&repo(), "9001", Rerun::All).expect("retry");
    p.rerun(&repo(), "9001", Rerun::Failed).expect("retry");
    p.cancel_run(&repo(), "9001").expect("cancel");
    let paths: Vec<(ApiMethod, String)> = sent(&api).into_iter().map(|(m, path, _)| (m, path)).collect();
    assert_eq!(
        paths,
        vec![
            (ApiMethod::Post, format!("{BASE}/pipelines/9001/retry")),
            (ApiMethod::Post, format!("{BASE}/pipelines/9001/retry")),
            (ApiMethod::Post, format!("{BASE}/pipelines/9001/cancel")),
        ]
    );
    assert!(p.rerun(&repo(), "9/../1", Rerun::All).is_err());
    assert_eq!(api.requests().len(), 3);
}

#[test]
fn a_discussion_is_resolved_and_opened_again_by_its_hex_id() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({}));
    reply(&api, 200, &json!({}));
    let id = "6a9c1750b37d513a43987b574953fceb50d03e3b";
    p.set_thread_resolved(&repo(), 4, id, true).expect("resolved");
    p.set_thread_resolved(&repo(), 4, id, false).expect("opened");
    assert_eq!(
        sent(&api),
        vec![
            (ApiMethod::Put, format!("{BASE}/merge_requests/4/discussions/{id}"), Some(json!({"resolved": true}))),
            (ApiMethod::Put, format!("{BASE}/merge_requests/4/discussions/{id}"), Some(json!({"resolved": false}))),
        ]
    );
    assert!(p.set_thread_resolved(&repo(), 4, "a/b", true).is_err());
    assert!(p.set_thread_resolved(&repo(), 4, "", true).is_err());
    assert_eq!(api.requests().len(), 2);
}

#[test]
fn a_write_is_sent_once_even_when_the_host_fails() {
    let (mut p, api) = provider();
    reply(&api, 502, &json!({"message": "Bad Gateway"}));
    assert!(p.comment(&repo(), ItemKind::Issue, 1, "hello").is_err());
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn the_provider_hands_out_its_writes_its_extras_and_its_keys() {
    let (mut p, _) = provider();
    assert!(Provider::writer(&mut p).is_some());
    assert!(Provider::extras(&mut p).is_some());
    assert!(Provider::ssh_keys(&mut p).is_some());
}
