//! The form for a new issue or pull request: when it can be sent, where typed text goes, the exact
//! calls, and that a refusal leaves the form as it was typed.

use std::sync::Arc;

use azul_forge::{
    github::GithubProvider,
    http::Session,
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
    Source::Live {
        host: String::from("github.com"),
        login: String::from("mia-k"),
        via_cli: false,
        loaded_ms: 0,
        quota: None,
    }
}

fn request(form: Composer) -> CreateRequest {
    CreateRequest {
        page: PageRequest {
            repo: RepoPath::new("acme", "payments-api"),
            kind: form.kind,
            number: 0,
            tab: crate::change::PrTab::Conversation,
            file: None,
            viewed: Vec::new(),
            source: live(),
            now_ms: 1_800_000_000_000,
        },
        form,
    }
}

fn item(number: u64, title: &str) -> String {
    format!(
        r#"{{"number": {number}, "title": "{title}", "state": "open", "created_at": "2026-12-09T12:00:00Z",
           "updated_at": "2026-12-09T12:00:00Z", "body": "", "user": {{"login": "mia-k", "id": 2}}}}"#
    )
}

fn push(api: &ScriptedApi, status: u16, body: &str) {
    api.push(Ok(api_reply(status, &[], body)));
}

fn body_text(request: &ApiRequest) -> String {
    String::from_utf8_lossy(request.body.as_deref().unwrap_or_default()).into_owned()
}

#[test]
fn an_issue_needs_a_title_and_a_pull_request_needs_both_branches_too() {
    let mut form = Composer::new(ItemKind::Issue, "main");
    assert!(!form.ready(), "no title");
    assert!(form.set(Field::NewTitle, "   "));
    assert!(!form.ready(), "a title of blanks is none");
    assert!(form.set(Field::NewTitle, "Crash on start"));
    assert!(form.ready());

    let mut change = Composer::new(ItemKind::Change, "main");
    assert!(change.set(Field::NewTitle, "Fix the crash"));
    assert!(!change.ready(), "no branch with the work");
    assert!(change.set(Field::NewHead, " fix-crash "));
    assert_eq!(change.head, "fix-crash", "the name is trimmed");
    assert!(change.ready());
    assert!(change.set(Field::NewBase, ""));
    assert!(!change.ready(), "no branch to go into");
}

#[test]
fn the_form_keeps_its_own_fields_and_leaves_the_others_alone() {
    let mut form = Composer::new(ItemKind::Issue, "trunk");
    assert_eq!(form.base, "trunk", "the default branch is the start");
    assert!(form.set(Field::NewBody, "It crashes.\nEvery time."));
    assert_eq!(form.body, "It crashes.\nEvery time.");
    assert!(!form.set(Field::Comment, "not mine"));
    assert!(!form.set(Field::Token, "not mine"));
    assert_eq!((form.title.as_str(), form.head.as_str()), ("", ""));
}

#[test]
fn an_issue_is_created_and_its_page_is_read() {
    let (mut p, api) = provider();
    push(&api, 201, &item(13, "Crash on start"));
    push(&api, 200, &item(13, "Crash on start"));
    push(&api, 200, "[]");
    let mut form = Composer::new(ItemKind::Issue, "main");
    form.set(Field::NewTitle, " Crash on start ");
    form.set(Field::NewBody, "It crashes.");
    let created = create_then_load(&mut p, &request(form)).expect("created");
    assert_eq!((created.kind, created.number), (ItemKind::Issue, 13));
    assert_eq!(created.page.number, 13);
    assert!(created.page.item.is_some(), "{:?}", created.page.error);
    let sent = api.requests();
    assert!(matches!(sent[0].method, ApiMethod::Post));
    assert_eq!(sent[0].path, "repos/acme/payments-api/issues");
    let body = body_text(&sent[0]);
    assert!(body.contains(r#""title":"Crash on start""#) && body.contains(r#""body":"It crashes.""#), "{body}");
    assert_eq!(sent[1].path, "repos/acme/payments-api/issues/13");
}

#[test]
fn a_pull_request_goes_from_one_branch_into_the_other_and_can_be_a_draft() {
    let (mut p, api) = provider();
    push(&api, 201, &item(14, "Fix the crash"));
    let mut form = Composer::new(ItemKind::Change, "main");
    form.set(Field::NewTitle, "Fix the crash");
    form.set(Field::NewHead, "fix-crash");
    form.draft = true;
    let created = create_then_load(&mut p, &request(form)).expect("created");
    assert_eq!((created.kind, created.number), (ItemKind::Change, 14));
    let sent = api.requests();
    assert!(matches!(sent[0].method, ApiMethod::Post));
    assert_eq!(sent[0].path, "repos/acme/payments-api/pulls");
    let body = body_text(&sent[0]);
    assert!(
        body.contains(r#""head":"fix-crash""#) && body.contains(r#""base":"main""#) && body.contains(r#""draft":true"#),
        "{body}"
    );
}

#[test]
fn a_refusal_of_the_host_is_the_error_and_nothing_else_is_read() {
    let (mut p, api) = provider();
    push(&api, 422, r#"{"message": "Validation Failed"}"#);
    let mut form = Composer::new(ItemKind::Issue, "main");
    form.set(Field::NewTitle, "Crash on start");
    let error = create_then_load(&mut p, &request(form)).expect_err("refused");
    assert!(!matches!(error, ForgeError::Limit(_)), "{error:?}");
    assert_eq!(api.requests().len(), 1, "the page of an item that does not exist is not read");
}

#[test]
fn a_title_that_cannot_be_sent_is_refused_before_anything_is_sent() {
    let (mut p, api) = provider();
    let mut form = Composer::new(ItemKind::Issue, "main");
    form.set(Field::NewTitle, &"x".repeat(300));
    let error = create_then_load(&mut p, &request(form)).expect_err("too long");
    assert!(matches!(error, ForgeError::Limit(_)), "{error:?}");
    assert!(api.requests().is_empty());
}

#[test]
fn the_form_builds_for_an_issue_and_for_a_pull_request_with_a_refusal_under_the_fields() {
    let _words = crate::l10n::in_english();
    let app = RefAny::new(0_u8);
    let bound = Bound::new(&app, |_, _, _| Update::DoNothing);
    let now = 1_800_000_000_000;
    let mut issue = Composer::new(ItemKind::Issue, "main");
    let _ = compose_dom(&issue, &live(), now, &bound);
    issue.set(Field::NewTitle, "Crash on start");
    issue.error = Some(ForgeError::Limit(String::from("the title is too long")));
    let _ = compose_dom(&issue, &live(), now, &bound);
    issue.busy = true;
    let _ = compose_dom(&issue, &live(), now, &bound);
    let mut change = Composer::new(ItemKind::Change, "main");
    change.draft = true;
    let _ = compose_dom(&change, &live(), now, &bound);
}

