use std::sync::Arc;

use azul_forge::{
    error::ForgeError,
    github::GithubProvider,
    http::Session,
    model::TreeKind,
    standin::StandIn,
    time::parse_iso8601_ms,
    transport::{ApiReply, ApiRequest, ApiRoot, ApiTransport, TransportKind},
};

use super::*;
use crate::strip::Source;

struct Door(Arc<StandIn>);

impl ApiTransport for Door {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.send(request)
    }
}

fn provider() -> GithubProvider {
    let now = parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0);
    let standin = Arc::new(StandIn::payments_api(now));
    GithubProvider::new(Session::new(Box::new(Door(standin)), ApiRoot::github_com()), "github.com")
}

fn request(path: &str) -> CodeRequest {
    CodeRequest {
        repo: RepoPath::new("acme", "payments-api"),
        rev: None,
        path: path.to_string(),
        source: Source::Public { host: String::from("github.com"), quota: None },
        now_ms: parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0),
    }
}

#[test]
fn the_root_page_of_the_pictures() {
    let view = load_code(&mut provider(), &request(""));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.rev, "main");
    assert_eq!(view.branches, vec!["main", "tom-r/backoff", "release/1.14", "lena/grpc-deadline"]);
    assert_eq!(view.tags.len(), 12);
    assert_eq!(view.rows.len(), 9);
    assert_eq!(view.rows[0].name, "cmd");
    assert_eq!(view.rows[0].kind, TreeKind::Dir);
    // Every row has the commit that touched it last: cmd -> the refund worker.
    assert_eq!(view.rows[0].last.as_ref().map(|l| l.0.as_str()), Some("feat: add the refund worker"));
    assert_eq!(view.rows[6].name, "go.mod");
    assert_eq!(view.rows[6].last.as_ref().map(|l| l.0.as_str()), Some("Backoff with jitter on ledger retries (#431)"));
    assert!(view.rows.iter().all(|r| r.last.is_some()));
    assert_eq!(view.latest.as_ref().map(|c| subject(&c.message)), Some("fix: retry on 503 from ledger"));
    assert_eq!(view.commit_total, Some(11));
    assert_eq!(view.readme.as_ref().map(|r| r.0.as_str()), Some("README.md"));
    assert!(view.readme.as_ref().is_some_and(|r| r.1.contains("make run")));
    assert_eq!(view.languages.first().map(|l| l.0.as_str()), Some("Go"));
    assert_eq!(view.release.as_ref().map(|r| r.tag.as_str()), Some("v1.14.2"));
    assert_eq!(view.release_total, Some(14));
    assert_eq!(view.repo.stars, 318);
}

#[test]
fn a_folder_has_its_own_latest_commit_and_no_readme() {
    let view = load_code(&mut provider(), &request("internal"));
    assert!(view.error.is_none(), "{:?}", view.error);
    let names: Vec<&str> = view.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, vec!["ledger", "client.go", "retry.go", "retry_test.go"]);
    assert_eq!(view.rows[1].path, "internal/client.go");
    assert_eq!(view.latest.as_ref().map(|c| subject(&c.message)), Some("fix: retry on 503 from ledger"));
    assert!(view.readme.is_none());
}

#[test]
fn another_branch_and_a_tag() {
    let mut p = provider();
    let mut asked = request("");
    asked.rev = Some(String::from("tom-r/backoff"));
    let view = load_code(&mut p, &asked);
    assert_eq!(view.rev, "tom-r/backoff");
    assert!(view.error.is_none());
    asked.rev = Some(String::from("v1.14.2"));
    assert_eq!(load_code(&mut p, &asked).rev, "v1.14.2");
}

#[test]
fn a_missing_repository_is_the_whole_answer() {
    let mut other = request("");
    other.repo = RepoPath::new("acme", "nope");
    let view = load_code(&mut provider(), &other);
    assert_eq!(view.error, Some(ForgeError::NotFound));
    assert!(view.rows.is_empty() && view.branches.is_empty());
    assert_eq!(view.repo.name, "nope");
}

#[test]
fn a_missing_folder_leaves_the_rest_and_says_nothing_because_not_found_is_a_fact() {
    let view = load_code(&mut provider(), &request("no/such"));
    assert!(view.rows.is_empty());
    assert!(view.error.is_none());
    assert_eq!(view.repo.name, "payments-api");
}

#[test]
fn an_unknown_branch_shows_no_rows() {
    let mut asked = request("");
    asked.rev = Some(String::from("no-such-branch"));
    let view = load_code(&mut provider(), &asked);
    assert!(view.rows.is_empty());
    assert!(view.latest.is_none());
}

#[test]
fn the_strip_gets_the_quota_the_calls_reported() {
    let mut live = request("");
    live.source = Source::Live {
        host: String::from("github.com"),
        login: String::from("acme-dev"),
        via_cli: false,
        loaded_ms: 0,
        quota: None,
    };
    let view = load_code(&mut provider(), &live);
    match view.source {
        Source::Live { loaded_ms, quota: Some((left, limit)), .. } => {
            assert_eq!(loaded_ms, live.now_ms);
            assert_eq!(limit, 5000);
            assert!(left < 4812, "the calls counted down: {left}");
        }
        other => panic!("not a live source: {other:?}"),
    }
    let public = load_code(&mut provider(), &request(""));
    assert!(matches!(public.source, Source::Public { quota: Some((_, 5000)), .. }));
    let mut offline = request("");
    offline.source = Source::Offline { host: String::from("github.com"), drained_ms: None };
    assert!(matches!(load_code(&mut provider(), &offline).source, Source::Offline { .. }));
}
