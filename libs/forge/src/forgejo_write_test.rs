//! Tests of the writes of Forgejo: what goes out, on a scripted door. The same calls ran against a real
//! Forgejo in [`crate::forgejo_live_test`].

use std::sync::Arc;

use super::*;
use crate::http::Session;
use crate::testkit::{api_reply, ScriptedApi};
use crate::transport::{ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind};
use crate::write::ReviewComment;

struct Shared(Arc<ScriptedApi>);
impl ApiTransport for Shared {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.send(request)
    }
}

fn provider(answers: &[(u16, Value)]) -> (Arc<ScriptedApi>, ForgejoProvider) {
    let api = Arc::new(ScriptedApi::new(TransportKind::Http));
    for (status, body) in answers {
        let text = if body.is_null() { String::new() } else { body.to_string() };
        api.push(Ok(api_reply(*status, &[], &text)));
    }
    let root = ApiRoot::forgejo("codeberg.org").expect("root");
    let session = Session::new(Box::new(Shared(Arc::clone(&api))), root);
    (api, ForgejoProvider::new(session, "codeberg.org"))
}

fn sent(api: &ScriptedApi) -> Vec<(String, Value)> {
    api.requests()
        .iter()
        .map(|r| {
            let body = r.body.as_deref().and_then(|b| serde_json::from_slice(b).ok()).unwrap_or(Value::Null);
            (format!("{} {}", r.method.as_str(), r.path), body)
        })
        .collect()
}

fn repo() -> RepoPath {
    RepoPath::new("mia", "shop")
}

fn issue(number: u64) -> Value {
    json!({"number": number, "title": "T", "state": "open", "created_at": "2026-01-01T00:00:00Z", "pull_request": null})
}

#[test]
fn a_new_issue_gets_its_labels_by_name_and_is_never_reported_as_not_made() {
    let new = NewIssue {
        title: String::from("T"),
        labels: vec![String::from("bug")],
        ..NewIssue::default()
    };
    let (api, mut p) = provider(&[(201, issue(7)), (200, json!([])), (200, issue(7))]);
    assert_eq!(p.create_issue(&repo(), &new).expect("made").number, 7);
    let calls = sent(&api);
    assert_eq!(calls[0].0, "POST repos/mia/shop/issues");
    assert!(calls[0].1.get("labels").is_none(), "the call for a new issue takes ids only");
    assert_eq!(calls[1], (String::from("PUT repos/mia/shop/issues/7/labels"), json!({"labels": ["bug"]})));
    // The label is refused: the issue is there all the same.
    let (_, mut p) = provider(&[(201, issue(8)), (422, json!({"message": "no such label"}))]);
    assert_eq!(p.create_issue(&repo(), &new).expect("made").number, 8);
    assert!(!Provider::notes(&p).is_empty());
}

#[test]
fn a_draft_is_a_word_in_the_title() {
    for (title, draft, wanted) in [
        ("Fix", true, Some("WIP: Fix")),
        ("WIP: Fix", false, Some("Fix")),
        ("[wip] Fix", false, Some("Fix")),
        ("WIP: Fix", true, None),
        ("Fix", false, None),
        ("Wipe the disk", false, None),
    ] {
        let (api, mut p) = provider(&[(200, json!({ "title": title })), (201, issue(3))]);
        p.set_draft(&repo(), 3, draft).expect("set");
        let title = sent(&api).get(1).map(|(_, b)| b["title"].as_str().unwrap_or_default().to_string());
        assert_eq!(title.as_deref(), wanted);
    }
}

#[test]
fn a_review_names_lines_of_the_new_or_the_old_file() {
    let (api, mut p) = provider(&[(200, json!({}))]);
    let comment = |line, start_line, side| ReviewComment {
        path: String::from("a.rs"),
        line,
        start_line,
        side,
        body: String::from("x"),
    };
    let review = NewReview {
        verdict: ReviewState::ChangesRequested,
        body: String::from("no"),
        commit_sha: None,
        comments: vec![comment(5, None, Side::New), comment(9, Some(7), Side::Old)],
    };
    p.submit_review(&repo(), 3, &review).expect("sent");
    let (call, body) = sent(&api).remove(0);
    assert_eq!((call.as_str(), body["event"].as_str()), ("POST repos/mia/shop/pulls/3/reviews", Some("REQUEST_CHANGES")));
    assert_eq!(
        body["comments"],
        json!([
            {"path": "a.rs", "body": "x", "new_position": 5, "old_position": 0},
            {"path": "a.rs", "body": "x", "new_position": 0, "old_position": 9, "extra_lines_count": 2},
        ])
    );
}

#[test]
fn a_merge_is_sent_with_the_head_the_person_saw_and_says_what_happened() {
    let sha = "a".repeat(40);
    let how = MergeRequest {
        method: MergeMethod::Squash,
        expected_head: Some(sha.clone()),
        ..MergeRequest::default()
    };
    let (api, mut p) = provider(&[(200, Value::Null), (200, json!({"merged": true, "merge_commit_sha": "c1"}))]);
    assert_eq!(p.merge(&repo(), 3, &how).expect("merged"), MergeOutcome::Merged { sha: Some(String::from("c1")) });
    assert_eq!(sent(&api)[0].1, json!({"Do": "squash", "head_commit_id": sha}));
    let later = MergeRequest {
        when_checks_pass: true,
        ..how
    };
    let (_, mut p) = provider(&[(201, Value::Null), (200, json!({"merged": false}))]);
    assert_eq!(p.merge(&repo(), 3, &later).expect("queued"), MergeOutcome::Queued);
    // A push since then: the host says no, and so does this.
    let (_, mut p) = provider(&[(409, json!({"message": "head out of date"}))]);
    assert!(matches!(p.merge(&repo(), 3, &later), Err(ForgeError::Status { status: 409, .. })));
}
