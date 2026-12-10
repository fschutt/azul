//! The controls an item's page offers and the writes behind them: which flags show which control,
//! the exact calls, and that a refused write leaves the text where the person typed it.

use std::sync::Arc;

use azul_forge::{
    github::GithubProvider,
    http::Session,
    model::ItemKind,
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
