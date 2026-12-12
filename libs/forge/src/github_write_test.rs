//! The GitHub writes: the exact method, path and JSON each call sends, what a refusal does, and
//! that nothing is sent when the input is wrong.

use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::model::ItemState;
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

fn provider() -> (GithubProvider, Arc<ScriptedApi>) {
    let api = Arc::new(ScriptedApi::new(TransportKind::Http));
    let session = Session::new(Box::new(Shared(api.clone())), ApiRoot::github_com());
    (GithubProvider::new(session, "github.com"), api)
}

fn reply(api: &ScriptedApi, status: u16, body: &Value) {
    api.push(Ok(api_reply(status, &[], &body.to_string())));
}

fn empty(api: &ScriptedApi, status: u16) {
    api.push(Ok(api_reply(status, &[], "")));
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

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

fn item_json(number: u64, title: &str) -> Value {
    json!({
        "number": number, "title": title, "state": "open", "created_at": "2026-12-09T12:00:00Z",
        "updated_at": "2026-12-09T12:00:00Z", "body": "", "html_url": "https://github.com/acme/payments-api/issues/1",
        "user": {"login": "ada", "id": 1}
    })
}

fn comment_json(id: u64, body: &str) -> Value {
    json!({"id": id, "body": body, "created_at": "2026-12-09T12:00:00Z", "user": {"login": "ada", "id": 1},
           "html_url": "https://github.com/acme/payments-api/issues/1#issuecomment-1"})
}

#[test]
fn an_issue_is_opened_with_its_labels_assignees_and_milestone() {
    let (mut p, api) = provider();
    reply(&api, 201, &item_json(12, "Crash on start"));
    let issue = p
        .create_issue(
            &repo(),
            &NewIssue {
                title: String::from("Crash on start"),
                body: String::from("It crashes."),
                labels: vec![String::from("bug")],
                assignees: vec![String::from("ada")],
                milestone: Some(3),
            },
        )
        .expect("issue");
    assert_eq!((issue.number, issue.title.as_str()), (12, "Crash on start"));
    assert_eq!(
        sent(&api),
        vec![(
            ApiMethod::Post,
            String::from("repos/acme/payments-api/issues"),
            Some(json!({"title": "Crash on start", "body": "It crashes.", "labels": ["bug"], "assignees": ["ada"], "milestone": 3}))
        )]
    );
}

#[test]
fn an_issue_with_nothing_but_a_title_sends_no_empty_lists() {
    let (mut p, api) = provider();
    reply(&api, 201, &item_json(1, "t"));
    p.create_issue(&repo(), &NewIssue { title: String::from("t"), ..NewIssue::default() }).expect("issue");
    assert_eq!(sent(&api)[0].2, Some(json!({"title": "t", "body": ""})));
}

#[test]
fn a_text_over_the_cap_is_refused_before_anything_is_sent() {
    let (mut p, api) = provider();
    let too_long = NewIssue { title: "x".repeat(300), ..NewIssue::default() };
    assert!(matches!(p.create_issue(&repo(), &too_long), Err(ForgeError::Limit(_))));
    assert!(matches!(
        p.comment(&repo(), ItemKind::Issue, 1, &"x".repeat(65_537)),
        Err(ForgeError::Limit(_))
    ));
    assert!(matches!(p.comment(&repo(), ItemKind::Issue, 1, "  "), Err(ForgeError::Limit(_))));
    assert!(api.requests().is_empty());
}

#[test]
fn a_pull_request_is_opened_as_a_draft_when_asked() {
    let (mut p, api) = provider();
    reply(&api, 201, &item_json(7, "Add login"));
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
            String::from("repos/acme/payments-api/pulls"),
            Some(json!({"title": "Add login", "body": "Closes #3", "head": "login", "base": "main", "draft": true}))
        )
    );
}

#[test]
fn an_edit_sends_only_what_changed_and_reads_the_item_again() {
    let (mut p, api) = provider();
    reply(&api, 200, &item_json(5, "New title"));
    let mut after = item_json(5, "New title");
    after["state"] = json!("closed");
    reply(&api, 200, &after);
    let item = p
        .edit_item(
            &repo(),
            ItemKind::Issue,
            5,
            &ItemEdit {
                title: Some(String::from("New title")),
                state: Some(Openness::Closed),
                labels: Some(vec![String::from("wontfix")]),
                milestone: Some(None),
                ..ItemEdit::default()
            },
        )
        .expect("item");
    assert_eq!(item.state, ItemState::Closed);
    let calls = sent(&api);
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0],
        (
            ApiMethod::Patch,
            String::from("repos/acme/payments-api/issues/5"),
            Some(json!({"title": "New title", "state": "closed", "labels": ["wontfix"], "milestone": null}))
        )
    );
    assert_eq!((calls[1].0, calls[1].1.as_str()), (ApiMethod::Get, "repos/acme/payments-api/issues/5"));
}

#[test]
fn a_pull_request_is_edited_through_its_issue_and_read_as_a_pull_request() {
    let (mut p, api) = provider();
    reply(&api, 200, &item_json(9, "t"));
    reply(&api, 200, &item_json(9, "t"));
    p.edit_item(
        &repo(),
        ItemKind::Change,
        9,
        &ItemEdit { body: Some(String::from("more")), ..ItemEdit::default() },
    )
    .expect("item");
    let calls = sent(&api);
    assert_eq!(calls[0].1, "repos/acme/payments-api/issues/9");
    assert_eq!(calls[1].1, "repos/acme/payments-api/pulls/9");
}

#[test]
fn an_empty_edit_sends_nothing() {
    let (mut p, api) = provider();
    assert!(matches!(
        p.edit_item(&repo(), ItemKind::Issue, 1, &ItemEdit::default()),
        Err(ForgeError::Limit(_))
    ));
    assert!(api.requests().is_empty());
}

#[test]
fn a_comment_is_added_edited_and_deleted_at_the_issue_comment_paths() {
    let (mut p, api) = provider();
    reply(&api, 201, &comment_json(77, "Looks good"));
    let made = p.comment(&repo(), ItemKind::Change, 4, "Looks good").expect("comment");
    assert_eq!(made.id, "77");
    reply(&api, 200, &comment_json(77, "Looks fine"));
    let edited = p.edit_comment(&repo(), ItemKind::Change, 4, "77", "Looks fine").expect("comment");
    assert_eq!(edited.body, "Looks fine");
    empty(&api, 204);
    p.delete_comment(&repo(), ItemKind::Change, 4, "77").expect("deleted");
    assert_eq!(
        sent(&api),
        vec![
            (ApiMethod::Post, String::from("repos/acme/payments-api/issues/4/comments"), Some(json!({"body": "Looks good"}))),
            (ApiMethod::Patch, String::from("repos/acme/payments-api/issues/comments/77"), Some(json!({"body": "Looks fine"}))),
            (ApiMethod::Delete, String::from("repos/acme/payments-api/issues/comments/77"), None),
        ]
    );
}

#[test]
fn a_comment_id_that_is_not_a_number_never_reaches_a_path() {
    let (mut p, api) = provider();
    for bad in ["77/../1", "", "7a"] {
        assert!(p.edit_comment(&repo(), ItemKind::Issue, 1, bad, "x").is_err());
        assert!(p.delete_comment(&repo(), ItemKind::Issue, 1, bad).is_err());
    }
    assert!(api.requests().is_empty());
}

#[test]
fn a_review_goes_in_one_call_with_its_comments_on_lines_and_ranges() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"id": 1}));
    p.submit_review(
        &repo(),
        4,
        &NewReview {
            verdict: ReviewState::ChangesRequested,
            body: String::from("Two things."),
            commit_sha: Some(String::from("abc1234")),
            comments: vec![
                ReviewComment { path: String::from("src/a.rs"), line: 10, start_line: None, side: Side::New, body: String::from("one") },
                ReviewComment { path: String::from("src/b.rs"), line: 20, start_line: Some(15), side: Side::Old, body: String::from("two") },
            ],
        },
    )
    .expect("review");
    assert_eq!(
        sent(&api)[0],
        (
            ApiMethod::Post,
            String::from("repos/acme/payments-api/pulls/4/reviews"),
            Some(json!({
                "event": "REQUEST_CHANGES", "body": "Two things.", "commit_id": "abc1234",
                "comments": [
                    {"path": "src/a.rs", "line": 10, "side": "RIGHT", "body": "one"},
                    {"path": "src/b.rs", "line": 20, "side": "LEFT", "body": "two", "start_line": 15, "start_side": "LEFT"}
                ]
            }))
        )
    );
}

#[test]
fn an_approval_and_a_plain_comment_use_their_events() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"id": 1}));
    reply(&api, 200, &json!({"id": 2}));
    let review = |verdict, body: &str| NewReview { verdict, body: body.to_string(), commit_sha: None, comments: Vec::new() };
    p.submit_review(&repo(), 4, &review(ReviewState::Approved, "")).expect("approve");
    p.submit_review(&repo(), 4, &review(ReviewState::Commented, "note")).expect("comment");
    let calls = sent(&api);
    assert_eq!(calls[0].2, Some(json!({"event": "APPROVE", "body": ""})));
    assert_eq!(calls[1].2, Some(json!({"event": "COMMENT", "body": "note"})));
}

#[test]
fn reviewers_are_requested_by_login() {
    let (mut p, api) = provider();
    reply(&api, 201, &json!({}));
    p.request_reviewers(&repo(), 4, &[String::from("ada"), String::from("grace")]).expect("requested");
    assert_eq!(
        sent(&api)[0],
        (
            ApiMethod::Post,
            String::from("repos/acme/payments-api/pulls/4/requested_reviewers"),
            Some(json!({"reviewers": ["ada", "grace"]}))
        )
    );
    assert!(p.request_reviewers(&repo(), 4, &[]).is_err());
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn a_merge_sends_the_method_the_texts_and_the_head_it_expects() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"merged": true, "sha": "deadbeef", "message": "Pull Request successfully merged"}));
    let outcome = p
        .merge(
            &repo(),
            4,
            &MergeRequest {
                method: MergeMethod::Squash,
                title: Some(String::from("Add login (#4)")),
                message: Some(String::from("Body")),
                expected_head: Some(String::from("abc1234")),
                when_checks_pass: false,
            },
        )
        .expect("merge");
    assert_eq!(outcome, MergeOutcome::Merged { sha: Some(String::from("deadbeef")) });
    assert_eq!(
        sent(&api)[0],
        (
            ApiMethod::Put,
            String::from("repos/acme/payments-api/pulls/4/merge"),
            Some(json!({"merge_method": "squash", "commit_title": "Add login (#4)", "commit_message": "Body", "sha": "abc1234"}))
        )
    );
}

#[test]
fn a_merge_the_host_refuses_is_an_error_not_a_success() {
    let (mut p, api) = provider();
    reply(&api, 405, &json!({"message": "Pull Request is not mergeable"}));
    let refused = p.merge(&repo(), 4, &MergeRequest::default());
    assert!(matches!(refused, Err(ForgeError::Status { status: 405, .. })), "{refused:?}");
    // A 200 that says merged:false is the same refusal.
    reply(&api, 200, &json!({"merged": false, "message": "Head branch was modified"}));
    let again = p.merge(&repo(), 4, &MergeRequest::default());
    assert!(matches!(again, Err(ForgeError::Status { status: 405, .. })), "{again:?}");
}

#[test]
fn a_write_is_sent_once_even_when_the_host_fails() {
    let (mut p, api) = provider();
    reply(&api, 502, &json!({"message": "Bad Gateway"}));
    assert!(p.comment(&repo(), ItemKind::Issue, 1, "hello").is_err());
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn fast_forward_is_refused_because_github_has_none() {
    let (mut p, api) = provider();
    let how = MergeRequest { method: MergeMethod::FastForward, ..MergeRequest::default() };
    assert!(matches!(p.merge(&repo(), 4, &how), Err(ForgeError::Limit(_))));
    assert!(api.requests().is_empty());
}

#[test]
fn auto_merge_reads_the_node_id_then_asks_graphql() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"node_id": "PR_kwDOabc", "draft": false}));
    reply(&api, 200, &json!({"data": {"enablePullRequestAutoMerge": {"pullRequest": {"autoMergeRequest": {"enabledAt": "x"}}}}}));
    let how = MergeRequest { method: MergeMethod::Rebase, when_checks_pass: true, ..MergeRequest::default() };
    assert_eq!(p.merge(&repo(), 4, &how).expect("queued"), MergeOutcome::Queued);
    let calls = sent(&api);
    assert_eq!((calls[0].0, calls[0].1.as_str()), (ApiMethod::Get, "repos/acme/payments-api/pulls/4"));
    assert_eq!((calls[1].0, calls[1].1.as_str()), (ApiMethod::Post, "graphql"));
    let body = calls[1].2.clone().expect("body");
    assert!(body["query"].as_str().is_some_and(|q| q.contains("enablePullRequestAutoMerge")));
    assert_eq!(body["variables"], json!({"id": "PR_kwDOabc", "method": "REBASE"}));
}

#[test]
fn a_graphql_error_with_status_200_is_a_refusal() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"node_id": "PR_x", "draft": false}));
    reply(&api, 200, &json!({"errors": [{"message": "Auto merge is not allowed for this repository"}]}));
    let how = MergeRequest { when_checks_pass: true, ..MergeRequest::default() };
    match p.merge(&repo(), 4, &how) {
        Err(ForgeError::Status { message, .. }) => assert!(message.contains("Auto merge")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_branch_is_deleted_by_its_ref_with_the_slashes_kept() {
    let (mut p, api) = provider();
    empty(&api, 204);
    p.delete_branch(&repo(), "feature/login-page").expect("deleted");
    assert_eq!(
        sent(&api)[0],
        (ApiMethod::Delete, String::from("repos/acme/payments-api/git/refs/heads/feature/login-page"), None)
    );
    assert!(p.delete_branch(&repo(), "a/../b").is_err());
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn ready_for_review_and_back_to_draft_go_through_graphql_and_skip_a_no_op() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"node_id": "PR_x", "draft": true}));
    reply(&api, 200, &json!({"data": {}}));
    p.set_draft(&repo(), 4, false).expect("ready");
    let ready = sent(&api);
    assert!(ready[1].2.as_ref().and_then(|b| b["query"].as_str()).is_some_and(|q| q.contains("markPullRequestReadyForReview")));
    reply(&api, 200, &json!({"node_id": "PR_x", "draft": false}));
    reply(&api, 200, &json!({"data": {}}));
    p.set_draft(&repo(), 4, true).expect("draft");
    let back = sent(&api);
    assert!(back[3].2.as_ref().and_then(|b| b["query"].as_str()).is_some_and(|q| q.contains("convertPullRequestToDraft")));
    // Already a draft: only the read.
    reply(&api, 200, &json!({"node_id": "PR_x", "draft": true}));
    p.set_draft(&repo(), 4, true).expect("no-op");
    assert_eq!(api.requests().len(), 5);
}

#[test]
fn a_run_is_run_again_in_full_or_failed_jobs_only_and_can_be_cancelled() {
    let (mut p, api) = provider();
    empty(&api, 201);
    empty(&api, 201);
    empty(&api, 202);
    p.rerun(&repo(), "9001", Rerun::All).expect("all");
    p.rerun(&repo(), "9001", Rerun::Failed).expect("failed");
    p.cancel_run(&repo(), "9001").expect("cancel");
    let paths: Vec<String> = sent(&api).into_iter().map(|(_, path, _)| path).collect();
    assert_eq!(
        paths,
        vec![
            "repos/acme/payments-api/actions/runs/9001/rerun",
            "repos/acme/payments-api/actions/runs/9001/rerun-failed-jobs",
            "repos/acme/payments-api/actions/runs/9001/cancel",
        ]
    );
    assert!(p.rerun(&repo(), "9001/../x", Rerun::All).is_err());
    assert!(p.cancel_run(&repo(), "x").is_err());
    assert_eq!(api.requests().len(), 3);
}

#[test]
fn a_thread_is_resolved_and_opened_again_by_its_graphql_id() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"data": {}}));
    reply(&api, 200, &json!({"data": {}}));
    p.set_thread_resolved(&repo(), 4, "PRRT_kwDOabc", true).expect("resolved");
    p.set_thread_resolved(&repo(), 4, "PRRT_kwDOabc", false).expect("opened");
    let calls = sent(&api);
    let query = |n: usize| calls[n].2.as_ref().and_then(|b| b["query"].as_str()).map(str::to_string).unwrap_or_default();
    assert!(query(0).contains("resolveReviewThread") && !query(0).contains("unresolve"));
    assert!(query(1).contains("unresolveReviewThread"));
    assert_eq!(calls[0].2.as_ref().map(|b| b["variables"].clone()), Some(json!({"id": "PRRT_kwDOabc"})));
    assert!(p.set_thread_resolved(&repo(), 4, "bad id!", true).is_err());
    assert!(p.set_thread_resolved(&repo(), 4, "", true).is_err());
    assert_eq!(api.requests().len(), 2);
}

#[test]
fn a_forbidden_write_says_which_scope_it_needed() {
    let (mut p, api) = provider();
    api.push(Ok(api_reply(
        403,
        &[("x-accepted-oauth-scopes", "repo, public_repo")],
        r#"{"message": "Resource not accessible by personal access token"}"#,
    )));
    match p.create_issue(&repo(), &NewIssue { title: String::from("t"), ..NewIssue::default() }) {
        Err(ForgeError::Forbidden { needed }) => assert_eq!(needed.as_deref(), Some("repo, public_repo")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_provider_hands_out_its_writes_its_extras_and_its_keys() {
    let (mut p, _) = provider();
    assert!(Provider::writer(&mut p).is_some());
    assert!(Provider::extras(&mut p).is_some());
    assert!(Provider::ssh_keys(&mut p).is_some());
}

fn thread_nodes() -> Value {
    json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
        "pageInfo": {"hasNextPage": false, "endCursor": null},
        "nodes": [
            {"id": "PRRT_kwDOone", "isResolved": true, "isOutdated": false, "comments": {"nodes": [{"databaseId": 10}]}},
            {"id": "PRRT_kwDOtwo", "isResolved": false, "isOutdated": true, "comments": {"nodes": [{"databaseId": 20}]}}
        ]}}}}})
}

#[test]
fn threads_read_through_rest_learn_resolved_and_outdated_from_graphql() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!([
        {"id": 10, "user": {"login": "ada", "id": 1}, "body": "Why?", "created_at": "2026-12-06T10:00:00Z", "path": "a.go", "commit_id": "h1", "side": "RIGHT", "line": 40},
        {"id": 20, "user": {"login": "ada", "id": 1}, "body": "And?", "created_at": "2026-12-06T11:00:00Z", "path": "b.go", "commit_id": "h1", "side": "RIGHT", "line": 3},
        {"id": 30, "user": {"login": "ada", "id": 1}, "body": "Not listed", "created_at": "2026-12-06T12:00:00Z", "path": "c.go", "commit_id": "h1", "side": "RIGHT", "line": 5}
    ]));
    reply(&api, 200, &thread_nodes());
    let threads = Provider::threads(&mut p, &repo(), 4).expect("threads");
    assert_eq!((threads[0].resolved, threads[0].outdated), (Some(true), Some(false)));
    assert_eq!((threads[1].resolved, threads[1].outdated), (Some(false), Some(true)));
    assert_eq!(threads[2].resolved, None, "GraphQL does not list it: REST's answer stays");
    let query = sent(&api)[1].2.clone().expect("body");
    assert_eq!(query["variables"], json!({"owner": "acme", "name": "payments-api", "number": 4, "after": null}));
}

#[test]
fn a_thread_is_resolved_by_the_id_of_its_first_comment_too() {
    let (mut p, api) = provider();
    reply(&api, 200, &thread_nodes());
    reply(&api, 200, &json!({"data": {}}));
    p.set_thread_resolved(&repo(), 4, "20", true).expect("resolved");
    let calls = sent(&api);
    assert_eq!(calls[1].2.as_ref().map(|b| b["variables"].clone()), Some(json!({"id": "PRRT_kwDOtwo"})));
    // A comment that is in no thread is not found; nothing is resolved.
    reply(&api, 200, &thread_nodes());
    assert!(matches!(p.set_thread_resolved(&repo(), 4, "99", true), Err(ForgeError::NotFound)));
    assert_eq!(api.requests().len(), 3);
}

#[test]
fn threads_over_several_graphql_pages_are_all_read() {
    let (mut p, api) = provider();
    reply(&api, 200, &json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
        "pageInfo": {"hasNextPage": true, "endCursor": "c1"},
        "nodes": [{"id": "PRRT_a", "isResolved": true, "isOutdated": false, "comments": {"nodes": [{"databaseId": 1}]}}]}}}}}));
    reply(&api, 200, &json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
        "pageInfo": {"hasNextPage": false, "endCursor": null},
        "nodes": [{"id": "PRRT_b", "isResolved": false, "isOutdated": false, "comments": {"nodes": [{"databaseId": 2}]}}]}}}}}));
    let (session, _) = p.parts_mut();
    let nodes = review_threads(session, &repo(), 4).expect("nodes");
    assert_eq!(nodes.len(), 2);
    assert_eq!(sent(&api)[1].2.as_ref().map(|b| b["variables"]["after"].clone()), Some(json!("c1")));
}
