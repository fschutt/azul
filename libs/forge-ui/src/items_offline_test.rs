//! The lists and the pull request page read the copy in the repository's own refs through the same
//! loaders as the host's answers. What the refs do not hold is a fact of the page, not an error.

use std::sync::Arc;

use azul_forge::{
    drain::{DrainContext, DrainOptions},
    error::ForgeError,
    github::GithubProvider,
    hasher::CryptoHasher,
    http::Session,
    migrate::copy,
    model::{ForgeKind, ItemState},
    offline::OfflineProvider,
    standin::StandIn,
    store::ShardStore,
    testkit::MemRepo,
    time::parse_iso8601_ms,
    transport::ApiRoot,
};

use super::*;
use crate::change::PrTab;
use crate::page::{load_page, PageRequest};

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn ctx() -> DrainContext {
    DrainContext::new(ForgeKind::Github, "github.com", RepoPath::new("acme", "payments-api"))
}

/// The stand-in copied into a store and read back.
fn copied() -> OfflineProvider {
    let standin = Arc::new(StandIn::payments_api(now()));
    let mut host = GithubProvider::new(Session::new(Box::new(standin), ApiRoot::github_com()), "github.com");
    let mut store = ShardStore::new(MemRepo::new());
    copy(&mut host, &ctx(), &mut store, &CryptoHasher, &DrainOptions::default(), 2_000).expect("copy");
    OfflineProvider::load(&store, &CryptoHasher, &ctx()).expect("load")
}

fn offline_source(drained_ms: Option<i64>) -> Source {
    Source::Offline { host: String::from("github.com"), drained_ms }
}

fn ask(kind: ItemKind, state: StateFilter, source: Source) -> ItemsRequest {
    ItemsRequest {
        repo: RepoPath::new("acme", "payments-api"),
        kind,
        filter: ItemFilter { state, ..ItemFilter::default() },
        page: 1,
        source,
        now_ms: now(),
    }
}

fn ask_page(kind: ItemKind, number: u64, tab: PrTab) -> PageRequest {
    PageRequest {
        repo: RepoPath::new("acme", "payments-api"),
        kind,
        number,
        tab,
        file: None,
        viewed: Vec::new(),
        source: offline_source(Some(2_000)),
        now_ms: now(),
    }
}

#[test]
fn the_issue_list_reads_the_copy_and_keeps_the_offline_strip() {
    let mut offline = copied();
    let view = load_items(&mut offline, &ask(ItemKind::Issue, StateFilter::Open, offline_source(Some(2_000))));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.items.len(), 7);
    assert_eq!(view.next_page, None);
    assert_eq!(view.source, offline_source(Some(2_000)), "the strip stays the strip of the copy");
    let closed = load_items(&mut offline, &ask(ItemKind::Change, StateFilter::Closed, offline_source(None)));
    assert_eq!(closed.items.len(), 3, "two merged and one closed");
    assert!(closed.items.iter().any(|i| i.state == ItemState::Merged));
}

#[test]
fn a_pull_request_page_shows_the_conversation_without_an_error() {
    let mut offline = copied();
    let view = load_page(&mut offline, &ask_page(ItemKind::Change, 431, PrTab::Conversation));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.item.as_ref().map(|i| i.number), Some(431));
    assert_eq!(view.comments.len(), 2);
    assert_eq!(view.reviews.len(), 1);
    assert!(view.checks.is_empty(), "the refs hold no checks, and that is no failure");
    assert_eq!(view.source, offline_source(Some(2_000)));
}

#[test]
fn the_files_tab_has_the_threads_and_no_files() {
    let mut offline = copied();
    let view = load_page(&mut offline, &ask_page(ItemKind::Change, 431, PrTab::Files));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert!(view.parts.files.is_empty());
    assert_eq!(view.parts.threads.len(), 2);
    let commits = load_page(&mut offline, &ask_page(ItemKind::Change, 431, PrTab::Commits));
    assert!(commits.error.is_none(), "{:?}", commits.error);
    assert!(commits.parts.commits.is_empty());
}

#[test]
fn an_issue_page_reads_its_comments() {
    let mut offline = copied();
    let view = load_page(&mut offline, &ask_page(ItemKind::Issue, 412, PrTab::Conversation));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.comments.len(), 3);
}

#[test]
fn an_item_the_copy_lacks_is_the_error_of_the_page() {
    let mut offline = copied();
    let view = load_page(&mut offline, &ask_page(ItemKind::Issue, 9_999, PrTab::Conversation));
    assert!(view.item.is_none());
    assert!(matches!(view.error, Some(ForgeError::NotFound)));
}
