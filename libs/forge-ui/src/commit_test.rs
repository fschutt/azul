use std::sync::Arc;

use azul_forge::{
    github::GithubProvider, http::Session, standin::StandIn, time::parse_iso8601_ms,
    transport::ApiRoot,
};

use super::*;
use crate::l10n::in_english;

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn provider() -> GithubProvider {
    let standin = Arc::new(StandIn::payments_api(now()));
    GithubProvider::new(
        Session::new(Box::new(standin), ApiRoot::github_com()),
        "github.com",
    )
}

fn ask(sha: &str) -> CommitRequest {
    CommitRequest {
        repo: RepoPath::new("acme", "payments-api"),
        sha: sha.to_string(),
        source: Source::Public {
            host: String::from("github.com"),
            quota: None,
        },
        now_ms: now(),
    }
}

fn file(path: &str, additions: u32, deletions: u32) -> ChangedFile {
    ChangedFile {
        path: path.to_string(),
        additions,
        deletions,
        ..ChangedFile::default()
    }
}

fn check(state: CheckState) -> Check {
    Check {
        name: String::from("x"),
        state,
        ..Check::default()
    }
}

#[test]
fn the_body_is_what_follows_the_subject() {
    assert_eq!(
        body_of("fix: retry\n\nAfter the second 503 the client waited.\nMore."),
        "After the second 503 the client waited.\nMore."
    );
    assert_eq!(body_of("fix: retry"), "");
    assert_eq!(body_of("fix: retry\n"), "");
    assert_eq!(body_of("fix: retry\n\n\n  \n"), "");
    assert_eq!(body_of(""), "");
}

#[test]
fn the_totals_add_up_and_do_not_overflow() {
    assert_eq!(totals(&[]), (0, 0));
    assert_eq!(totals(&[file("a", 6, 2), file("b", 8, 1)]), (14, 3));
    assert_eq!(
        totals(&[file("a", u32::MAX, u32::MAX), file("b", u32::MAX, 1)]),
        (2 * u64::from(u32::MAX), u64::from(u32::MAX) + 1)
    );
}

#[test]
fn the_checks_say_passed_failed_or_running_with_their_count() {
    let _words = in_english();
    assert_eq!(checks_line(&[]), None);
    let ok = [
        check(CheckState::Success),
        check(CheckState::Success),
        check(CheckState::Skipped),
    ];
    assert_eq!(
        checks_line(&ok),
        Some((String::from("3 checks passed"), CheckState::Success))
    );
    assert_eq!(
        checks_line(&ok[..1]),
        Some((String::from("1 check passed"), CheckState::Success))
    );
    let bad = [
        check(CheckState::Success),
        check(CheckState::Failure),
        check(CheckState::TimedOut),
    ];
    assert_eq!(
        checks_line(&bad),
        Some((String::from("2 checks failed"), CheckState::Failure))
    );
    let running = [
        check(CheckState::Success),
        check(CheckState::InProgress),
        check(CheckState::Queued),
    ];
    assert_eq!(
        checks_line(&running),
        Some((String::from("2 checks are running"), CheckState::InProgress))
    );
    assert_eq!(
        checks_line(&running[1..2]),
        Some((String::from("1 check is running"), CheckState::InProgress))
    );
}

#[test]
fn a_commit_loads_with_its_files_and_the_checks_of_its_id() {
    let mut p = provider();
    let view = load_commit(&mut p, &ask("a3f9c1d"));
    assert!(view.error.is_none(), "{:?}", view.error);
    let detail = view.detail.as_ref().expect("the commit");
    assert!(detail.commit.message.starts_with("fix: retry on 503"));
    assert_eq!(detail.files.len(), 2);
    assert_eq!(view.checks.len(), 6, "the stand-in's checks");
    assert_eq!(check_summary(&view.checks), Some(CheckState::Failure));
    assert_eq!(view.sha, "a3f9c1d");
    assert!(!view.loading);
}

#[test]
fn a_commit_the_host_does_not_have_is_the_pages_error_and_no_commit() {
    let mut p = provider();
    let view = load_commit(&mut p, &ask("0000000"));
    assert!(view.detail.is_none());
    assert_eq!(view.error, Some(ForgeError::NotFound));
    assert!(view.checks.is_empty());
}

#[test]
fn a_parent_of_the_commit_can_be_opened_in_turn() {
    let mut p = provider();
    let view = load_commit(&mut p, &ask("a3f9c1d"));
    let parent = view
        .detail
        .as_ref()
        .and_then(|d| d.commit.parents.first().cloned())
        .expect("a parent");
    let next = load_commit(&mut p, &ask(&parent));
    assert!(next.error.is_none(), "{:?}", next.error);
    assert!(next.detail.is_some());
}
