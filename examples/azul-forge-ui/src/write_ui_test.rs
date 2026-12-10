//! The controls an item's page offers and the writes behind them: which flags show which control,
//! the exact calls, and that a refused write leaves the text where the person typed it.

use std::sync::Arc;

use azul_forge::{
    github::GithubProvider,
    http::Session,
    model::{ItemKind, Run},
    provider::RepoPath,
    testkit::{api_reply, ScriptedApi},
    transport::{ApiMethod, ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind},
};
use super::*;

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

fn live() -> Source {
    Source::Live { host: String::from("github.com"), login: String::from("mia-k"), via_cli: false, loaded_ms: 0, quota: None }
}

fn request(kind: ItemKind, number: u64, op: WriteOp, text: &str) -> WriteRequest {
    WriteRequest {
        page: PageRequest {
            repo: RepoPath::new("acme", "payments-api"),
            kind,
            number,
            tab: crate::change::PrTab::Conversation,
            file: None,
            viewed: Vec::new(),
            source: live(),
            now_ms: 1_800_000_000_000,
        },
        op,
        text: text.to_string(),
        head: None,
    }
}

fn item(number: u64) -> String {
    format!(
        r#"{{"number": {number}, "title": "Crash", "state": "open", "created_at": "2026-12-09T12:00:00Z",
           "updated_at": "2026-12-09T12:00:00Z", "body": "", "user": {{"login": "ada", "id": 1}}}}"#
    )
}

/// The body of a request as text.
fn body_text(request: &ApiRequest) -> String {
    String::from_utf8_lossy(request.body.as_deref().unwrap_or_default()).into_owned()
}

fn push(api: &ScriptedApi, status: u16, body: &str) {
    api.push(Ok(api_reply(status, &[], body)));
}

fn sent(api: &ScriptedApi) -> Vec<(ApiMethod, String)> {
    api.requests().into_iter().map(|r| (r.method, r.path)).collect()
}

#[test]
fn the_controls_follow_the_sign_in_and_the_hosts_flags() {
    let github = Offers::of(ForgeKind::Github, &live(), true);
    assert!(github.comment && github.close_reopen && github.ready && github.approve && github.merge && github.squash);
    let gitlab = Offers::of(ForgeKind::Gitlab, &live(), true);
    assert!(gitlab.comment && gitlab.merge && gitlab.any());
    let public = Source::Public { host: String::from("github.com"), quota: None };
    assert_eq!(Offers::of(ForgeKind::Github, &public, true), Offers::default());
    let offline = Source::Offline { host: String::from("github.com"), drained_ms: None };
    assert_eq!(Offers::of(ForgeKind::Github, &offline, true), Offers::default());
    assert_eq!(Offers::of(ForgeKind::Github, &live(), false), Offers::default());
    assert!(!Offers::default().any());
}

#[test]
fn a_comment_is_posted_and_the_page_is_read_again_with_an_empty_field() {
    let (mut p, api) = provider();
    push(&api, 201, r#"{"id": 5, "body": "Fixed in #9", "created_at": "2026-12-09T13:00:00Z", "user": {"login": "mia-k", "id": 2}}"#);
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let view = write_then_load(&mut p, &request(ItemKind::Issue, 12, WriteOp::Comment, "Fixed in #9"));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.draft, "");
    assert_eq!(
        sent(&api),
        vec![
            (ApiMethod::Post, String::from("repos/acme/payments-api/issues/12/comments")),
            (ApiMethod::Get, String::from("repos/acme/payments-api/issues/12")),
            (ApiMethod::Get, String::from("repos/acme/payments-api/issues/12/comments?per_page=30&page=1")),
        ]
    );
    assert_eq!(body_text(&api.requests()[0]), r#"{"body":"Fixed in #9"}"#);
}

#[test]
fn a_refused_comment_keeps_its_text_and_says_why() {
    let (mut p, api) = provider();
    push(&api, 403, r#"{"message":"Resource not accessible by integration"}"#);
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let view = write_then_load(&mut p, &request(ItemKind::Issue, 12, WriteOp::Comment, "My long text"));
    assert!(matches!(view.error, Some(ForgeError::Forbidden { .. })), "{:?}", view.error);
    assert_eq!(view.draft, "My long text");
    assert!(view.item.is_some(), "the page is still read");
}

#[test]
fn an_empty_comment_is_refused_before_it_is_sent() {
    let (mut p, api) = provider();
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let view = write_then_load(&mut p, &request(ItemKind::Issue, 12, WriteOp::Comment, "   "));
    assert!(matches!(view.error, Some(ForgeError::Limit(_))));
    assert!(sent(&api).iter().all(|(m, _)| *m == ApiMethod::Get), "nothing was written");
}

#[test]
fn close_and_reopen_edit_the_state() {
    let (mut p, api) = provider();
    push(&api, 200, &item(12));
    push(&api, 200, &item(12));
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let view = write_then_load(&mut p, &request(ItemKind::Issue, 12, WriteOp::Close, ""));
    assert!(view.error.is_none(), "{:?}", view.error);
    let first = &api.requests()[0];
    assert_eq!((first.method, first.path.as_str()), (ApiMethod::Patch, "repos/acme/payments-api/issues/12"));
    assert_eq!(first.body.as_deref(), Some(br#"{"state":"closed"}"#.as_slice()));
    push(&api, 200, &item(12));
    push(&api, 200, &item(12));
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let _ = write_then_load(&mut p, &request(ItemKind::Issue, 12, WriteOp::Reopen, ""));
    assert_eq!(api.requests()[4].body.as_deref(), Some(br#"{"state":"open"}"#.as_slice()));
}

#[test]
fn a_merge_carries_the_head_the_person_looked_at() {
    let (mut p, api) = provider();
    push(&api, 200, r#"{"merged": true, "sha": "deadbeef"}"#);
    let mut asked = request(ItemKind::Change, 7, WriteOp::Merge(MergeMethod::Squash), "");
    asked.head = Some(String::from("abc1234"));
    let _ = write_then_load(&mut p, &asked);
    let first = &api.requests()[0];
    assert_eq!((first.method, first.path.as_str()), (ApiMethod::Put, "repos/acme/payments-api/pulls/7/merge"));
    let body = body_text(first);
    assert!(body.contains(r#""merge_method":"squash""#) && body.contains(r#""sha":"abc1234""#), "{body}");
}

#[test]
fn ready_and_approve_use_the_pull_request_calls() {
    let (mut p, api) = provider();
    push(&api, 200, r#"{"node_id": "PR_x", "draft": true}"#);
    push(&api, 200, r#"{"data": {}}"#);
    let _ = write_then_load(&mut p, &request(ItemKind::Change, 7, WriteOp::Ready, ""));
    assert_eq!(sent(&api)[1], (ApiMethod::Post, String::from("graphql")));
    let (mut p, api) = provider();
    push(&api, 200, r#"{"id": 1}"#);
    let _ = write_then_load(&mut p, &request(ItemKind::Change, 7, WriteOp::Approve, ""));
    let first = &api.requests()[0];
    assert_eq!(first.path, "repos/acme/payments-api/pulls/7/reviews");
    let body = body_text(first);
    assert!(body.contains(r#""event":"APPROVE""#), "{body}");
}

fn run(id: &str, state: CheckState) -> Run {
    Run { id: id.to_string(), name: String::from("CI"), state, ..Run::default() }
}

fn run_request(op: RunOp) -> RunWrite {
    RunWrite {
        actions: ActionsRequest {
            repo: RepoPath::new("acme", "payments-api"),
            branch: None,
            run: Some(String::from("77")),
            job: None,
            source: live(),
            now_ms: 1_800_000_000_000,
        },
        run_id: String::from("77"),
        op,
    }
}

#[test]
fn the_run_controls_follow_the_hosts_flags_and_gitlab_has_no_rerun_of_all() {
    let github = Offers::of(ForgeKind::Github, &live(), true);
    assert!(github.rerun_all && github.rerun_failed && github.cancel && github.any_run());
    let gitlab = Offers::of(ForgeKind::Gitlab, &live(), true);
    assert!(!gitlab.rerun_all && gitlab.rerun_failed && gitlab.cancel, "GitLab retries what failed");
    assert!(!Offers::default().any_run());
    let public = Source::Public { host: String::from("github.com"), quota: None };
    assert!(!Offers::of(ForgeKind::Github, &public, true).any_run(), "no sign-in, no buttons");
}

#[test]
fn a_run_is_started_again_and_the_runs_are_read_again() {
    let (mut p, api) = provider();
    push(&api, 201, "");
    push(&api, 200, r#"{"workflow_runs": []}"#);
    let view = run_then_load(&mut p, &run_request(RunOp::RerunAll));
    let calls = sent(&api);
    assert_eq!(calls[0], (ApiMethod::Post, String::from("repos/acme/payments-api/actions/runs/77/rerun")));
    assert!(calls[1].1.starts_with("repos/acme/payments-api/actions/runs?"), "{calls:?}");
    assert!(view.error.is_none());
    let (mut p, api) = provider();
    push(&api, 201, "");
    push(&api, 200, r#"{"workflow_runs": []}"#);
    let _ = run_then_load(&mut p, &run_request(RunOp::RerunFailed));
    assert_eq!(sent(&api)[0].1, "repos/acme/payments-api/actions/runs/77/rerun-failed-jobs");
    let (mut p, api) = provider();
    push(&api, 202, "");
    push(&api, 200, r#"{"workflow_runs": []}"#);
    let _ = run_then_load(&mut p, &run_request(RunOp::Cancel));
    assert_eq!(sent(&api)[0].1, "repos/acme/payments-api/actions/runs/77/cancel");
}

#[test]
fn a_refused_rerun_says_why_on_the_runs() {
    let (mut p, api) = provider();
    push(&api, 403, r#"{"message":"Resource not accessible by integration"}"#);
    push(&api, 200, r#"{"workflow_runs": []}"#);
    let view = run_then_load(&mut p, &run_request(RunOp::RerunAll));
    assert!(view.error.is_some());
}

#[test]
fn the_buttons_of_a_run_depend_on_its_state() {
    let _words = crate::l10n::in_english();
    let github = Offers::of(ForgeKind::Github, &live(), true);
    let view = |state| {
        let mut v = ActionsView {
            source: live(),
            runs: vec![run("77", state)],
            next_page: None,
            run: Some(String::from("77")),
            jobs: Vec::new(),
            job: None,
            log: crate::actions::LogState::None,
            toggled: Vec::new(),
            loading: false,
            error: None,
            offers: github.clone(),
        };
        v.run = Some(String::from("77"));
        v
    };
    let app = RefAny::new(0_u8);
    let bound = Bound::new(&app, |_, _, _| Update::DoNothing);
    assert!(run_dom(&view(CheckState::Success), &bound).is_some(), "a finished run can start again");
    assert!(run_dom(&view(CheckState::InProgress), &bound).is_some(), "a run going on can be stopped");
    let mut none = view(CheckState::Success);
    none.offers = Offers::default();
    assert!(run_dom(&none, &bound).is_none(), "no flag, no buttons");
    let mut cannot_cancel = view(CheckState::InProgress);
    cannot_cancel.offers.cancel = false;
    assert!(run_dom(&cannot_cancel, &bound).is_none());
}

#[test]
fn a_review_that_asks_for_changes_is_sent_with_the_typed_reason_and_kept_when_refused() {
    let github = Offers::of(ForgeKind::Github, &live(), true);
    assert!(github.request_changes);
    let gitlab = Offers::of(ForgeKind::Gitlab, &live(), true);
    assert!(!gitlab.request_changes, "GitLab has no such verdict");
    let (mut p, api) = provider();
    push(&api, 200, r#"{"id": 1}"#);
    let _ = write_then_load(&mut p, &request(ItemKind::Change, 7, WriteOp::RequestChanges, "Please split this"));
    let first = &api.requests()[0];
    assert_eq!(first.path, "repos/acme/payments-api/pulls/7/reviews");
    let body = body_text(first);
    assert!(body.contains(r#""event":"REQUEST_CHANGES""#) && body.contains("Please split this"), "{body}");
    let (mut p, api) = provider();
    push(&api, 422, r#"{"message":"Unprocessable"}"#);
    push(&api, 200, &item(7));
    let view = write_then_load(&mut p, &request(ItemKind::Change, 7, WriteOp::RequestChanges, "Please split this"));
    assert!(view.error.is_some());
    assert_eq!(view.draft, "Please split this", "the reason stays in the field");
}

fn item_with(number: u64, labels: &str, assignees: &str) -> String {
    format!(
        r#"{{"number": {number}, "title": "Crash", "state": "open", "created_at": "2026-12-09T12:00:00Z",
           "updated_at": "2026-12-09T12:00:00Z", "body": "", "user": {{"login": "ada", "id": 1}},
           "labels": {labels}, "assignees": {assignees}}}"#
    )
}

#[test]
fn a_label_is_added_to_the_list_the_host_has_now_and_taken_off_by_name() {
    let (mut p, api) = provider();
    push(&api, 200, &item_with(12, r#"[{"name": "bug", "color": "d73a4a"}]"#, "[]"));
    // The change, the item read back, then the page: its item and its conversation.
    push(&api, 200, &item(12));
    push(&api, 200, &item(12));
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let view = write_then_load(&mut p, &request(ItemKind::Issue, 12, WriteOp::AddLabel, " ui "));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.name, "", "a success empties the box");
    let first = api.requests();
    assert!(matches!(first[0].method, ApiMethod::Get), "the labels are read before they are changed");
    assert_eq!(first[0].path, "repos/acme/payments-api/issues/12");
    assert!(matches!(first[1].method, ApiMethod::Patch));
    assert_eq!(body_text(&first[1]), r#"{"labels":["bug","ui"]}"#);

    let (mut p, api) = provider();
    push(&api, 200, &item_with(12, r#"[{"name": "bug"}, {"name": "ui"}]"#, "[]"));
    push(&api, 200, &item(12));
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let _ = write_then_load(&mut p, &request(ItemKind::Issue, 12, WriteOp::RemoveLabel, "bug"));
    assert_eq!(body_text(&api.requests()[1]), r#"{"labels":["ui"]}"#);
}

#[test]
fn a_person_is_assigned_and_unassigned_by_login() {
    let (mut p, api) = provider();
    push(&api, 200, &item_with(12, "[]", r#"[{"login": "ada", "id": 1}]"#));
    push(&api, 200, &item(12));
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let _ = write_then_load(&mut p, &request(ItemKind::Issue, 12, WriteOp::AddAssignee, "mia-k"));
    assert_eq!(body_text(&api.requests()[1]), r#"{"assignees":["ada","mia-k"]}"#);

    let (mut p, api) = provider();
    push(&api, 200, &item_with(12, "[]", r#"[{"login": "ada", "id": 1}, {"login": "mia-k", "id": 2}]"#));
    push(&api, 200, &item(12));
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let _ = write_then_load(&mut p, &request(ItemKind::Issue, 12, WriteOp::RemoveAssignee, "ada"));
    assert_eq!(body_text(&api.requests()[1]), r#"{"assignees":["mia-k"]}"#);
}

#[test]
fn a_reviewer_is_asked_for_and_a_refused_name_stays_in_the_box() {
    let (mut p, api) = provider();
    push(&api, 201, r#"{"number": 7}"#);
    let _ = write_then_load(&mut p, &request(ItemKind::Change, 7, WriteOp::RequestReviewer, "ada"));
    let first = &api.requests()[0];
    assert_eq!(first.path, "repos/acme/payments-api/pulls/7/requested_reviewers");
    assert_eq!(body_text(first), r#"{"reviewers":["ada"]}"#);

    let (mut p, api) = provider();
    push(&api, 422, r#"{"message": "Review cannot be requested from pull request author."}"#);
    push(&api, 200, &item(7));
    push(&api, 200, "[]");
    let view = write_then_load(&mut p, &request(ItemKind::Change, 7, WriteOp::RequestReviewer, "ada"));
    assert!(view.error.is_some());
    assert_eq!(view.name, "ada");
    assert_eq!(view.draft, "");
}

#[test]
fn the_fields_box_follows_the_hosts_flags_and_the_kind_of_item() {
    let github = Offers::of(ForgeKind::Github, &live(), true);
    assert!(github.edit_labels && github.edit_assignees && github.request_reviewers && github.create_issue);
    assert!(github.any_edit(ItemKind::Issue) && github.any_edit(ItemKind::Change));
    let only_reviews = Offers { request_reviewers: true, ..Offers::default() };
    assert!(only_reviews.any_edit(ItemKind::Change));
    assert!(!only_reviews.any_edit(ItemKind::Issue), "an issue has no reviewers");
    assert!(!Offers::default().any_edit(ItemKind::Change));
    let public = Source::Public { host: String::from("github.com"), quota: None };
    assert!(!Offers::of(ForgeKind::Github, &public, true).any_edit(ItemKind::Change));
}

#[test]
fn which_operations_take_the_typed_name() {
    for op in [
        WriteOp::AddLabel,
        WriteOp::RemoveLabel,
        WriteOp::AddAssignee,
        WriteOp::RemoveAssignee,
        WriteOp::RequestReviewer,
    ] {
        assert!(op.is_named(), "{op:?}");
    }
    for op in [WriteOp::Comment, WriteOp::Close, WriteOp::Approve, WriteOp::Merge(MergeMethod::Merge)] {
        assert!(!op.is_named(), "{op:?}");
    }
}

#[test]
fn the_checkout_needs_no_sign_in_and_no_host_flag() {
    let only = Offers { checkout: true, ..Offers::default() };
    assert!(only.any());
    assert!(!Offers::of(ForgeKind::Github, &live(), true).checkout, "the place sets it from its folder");
}

#[test]
fn the_boxes_of_the_item_page_build_only_for_a_page_that_offers_something() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(0_u8);
    let bound = Bound::new(&app, |_, _, _| Update::DoNothing);
    let (mut p, api) = provider();
    push(&api, 200, &item(12));
    push(&api, 200, "[]");
    let mut view = load_page(&mut p, &request(ItemKind::Issue, 12, WriteOp::Comment, "").page);
    assert!(view.item.is_some(), "{:?}", view.error);
    assert!(edit_dom(&view, &bound).is_none() && write_dom(&view, &bound).is_none(), "no flags, no boxes");
    view.offers = Offers::of(ForgeKind::Github, &live(), true);
    assert!(edit_dom(&view, &bound).is_some());
    assert!(write_dom(&view, &bound).is_some());
    view.offers = Offers { checkout: true, ..Offers::default() };
    assert!(edit_dom(&view, &bound).is_none());
    assert!(write_dom(&view, &bound).is_none(), "an issue is not checked out");
}

