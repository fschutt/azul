use std::sync::Arc;

use azul_forge::{
    github::GithubProvider, http::Session, model::User, standin::StandIn, time::parse_iso8601_ms,
    transport::ApiRoot,
};

use super::*;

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

fn ask(rev: Option<&str>, page: u32) -> CommitsRequest {
    CommitsRequest {
        repo: RepoPath::new("acme", "payments-api"),
        rev: rev.map(str::to_string),
        page,
        source: Source::Public {
            host: String::from("github.com"),
            quota: None,
        },
        now_ms: now(),
    }
}

fn commit(sha: &str, message: &str, login: Option<&str>, name: &str, ago_hours: i64) -> Commit {
    Commit {
        sha: sha.to_string(),
        message: message.to_string(),
        author: login.map(|l| User {
            login: l.to_string(),
            ..User::default()
        }),
        author_name: name.to_string(),
        committed_at: now() - ago_hours * 3_600_000,
        ..Commit::default()
    }
}

fn view_of(commits: Vec<Commit>) -> CommitsView {
    CommitsView {
        source: Source::Public {
            host: String::from("github.com"),
            quota: None,
        },
        rev: String::from("main"),
        branches: vec![String::from("main")],
        tags: Vec::new(),
        commits,
        checks: BTreeMap::new(),
        next_page: None,
        user: None,
        since: Since::Any,
        search: String::new(),
        loading: false,
        error: None,
    }
}

fn shas(commits: &[&Commit]) -> Vec<String> {
    commits.iter().map(|c| c.sha.clone()).collect()
}

fn sample() -> CommitsView {
    view_of(vec![
        commit("aaa1111", "fix: retry on 503", Some("mia-k"), "Mia K", 2),
        commit("bbb2222", "test: golden file", Some("tom-r"), "Tom R", 30),
        commit("ccc3333", "docs: the worker", None, "Ana P", 24 * 10),
        commit(
            "ddd4444",
            "chore(deps): grpc",
            Some("bot-renovate"),
            "renovate",
            24 * 40,
        ),
    ])
}

#[test]
fn the_time_choices_reach_back_a_day_a_week_a_month_or_not_at_all() {
    let day = 86_400_000;
    assert_eq!(Since::Any.cutoff(1_000 * day), None);
    assert_eq!(Since::Day.cutoff(1_000 * day), Some(999 * day));
    assert_eq!(Since::Week.cutoff(1_000 * day), Some(993 * day));
    assert_eq!(Since::Month.cutoff(1_000 * day), Some(970 * day));
    assert_eq!(
        Since::Month.cutoff(i64::MIN),
        Some(i64::MIN),
        "no overflow near the end of time"
    );
    let mut keys: Vec<&str> = Since::ALL.iter().map(|s| s.key()).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 4);
    assert_eq!(Since::default(), Since::Any);
}

#[test]
fn an_author_is_the_login_then_the_name_in_the_commit() {
    let c = commit("a", "m", Some("mia-k"), "Mia K", 1);
    assert_eq!(author_of(&c), "mia-k");
    let c = commit("a", "m", None, "Ana P", 1);
    assert_eq!(author_of(&c), "Ana P");
    let c = commit("a", "m", Some(""), "Ana P", 1);
    assert_eq!(
        author_of(&c),
        "Ana P",
        "an account with no login is no account"
    );
}

fn check(state: CheckState) -> Check {
    Check {
        name: String::from("x"),
        state,
        ..Check::default()
    }
}

#[test]
fn the_result_of_many_checks_is_one_state() {
    assert_eq!(check_summary(&[]), None);
    assert_eq!(
        check_summary(&[check(CheckState::Success)]),
        Some(CheckState::Success)
    );
    assert_eq!(
        check_summary(&[
            check(CheckState::Success),
            check(CheckState::Skipped),
            check(CheckState::Neutral)
        ]),
        Some(CheckState::Success)
    );
    assert_eq!(
        check_summary(&[check(CheckState::Success), check(CheckState::InProgress)]),
        Some(CheckState::InProgress)
    );
    assert_eq!(
        check_summary(&[check(CheckState::Queued), check(CheckState::Success)]),
        Some(CheckState::InProgress)
    );
    for bad in [
        CheckState::Failure,
        CheckState::TimedOut,
        CheckState::ActionRequired,
    ] {
        assert_eq!(
            check_summary(&[
                check(CheckState::Success),
                check(CheckState::InProgress),
                check(bad)
            ]),
            Some(CheckState::Failure),
            "a failure wins over a check that is still running: {bad:?}"
        );
    }
}

#[test]
fn the_filters_work_on_what_is_loaded_and_agree_with_each_other() {
    let mut view = sample();
    assert_eq!(shas(&view.visible(now())).len(), 4);

    view.user = Some(String::from("mia-k"));
    assert_eq!(shas(&view.visible(now())), vec!["aaa1111"]);
    view.user = Some(String::from("Ana P"));
    assert_eq!(shas(&view.visible(now())), vec!["ccc3333"]);
    view.user = None;

    view.since = Since::Day;
    assert_eq!(shas(&view.visible(now())), vec!["aaa1111"]);
    view.since = Since::Week;
    assert_eq!(shas(&view.visible(now())), vec!["aaa1111", "bbb2222"]);
    view.since = Since::Month;
    assert_eq!(
        shas(&view.visible(now())),
        vec!["aaa1111", "bbb2222", "ccc3333"]
    );
    view.since = Since::Any;

    view.search = String::from("  GRPC ");
    assert_eq!(
        shas(&view.visible(now())),
        vec!["ddd4444"],
        "any case, trimmed"
    );
    view.search = String::from("tom");
    assert_eq!(shas(&view.visible(now())), vec!["bbb2222"], "by author");
    view.search = String::from("ccc33");
    assert_eq!(
        shas(&view.visible(now())),
        vec!["ccc3333"],
        "by the start of the id"
    );
    view.search = String::from("c3333");
    assert!(
        view.visible(now()).is_empty(),
        "not by the middle of the id"
    );

    view.search = String::from("fix");
    view.user = Some(String::from("tom-r"));
    assert!(view.visible(now()).is_empty(), "all filters at once");
}

#[test]
fn the_authors_are_listed_once_sorted_without_regard_to_case() {
    let mut view = sample();
    view.commits
        .push(commit("eee5555", "more", Some("mia-k"), "Mia K", 5));
    assert_eq!(
        view.authors(),
        vec!["Ana P", "bot-renovate", "mia-k", "tom-r"]
    );
    assert!(view_of(Vec::new()).authors().is_empty());
}

#[test]
fn more_commits_are_added_without_doubles_and_the_filters_stay() {
    let mut view = sample();
    view.user = Some(String::from("mia-k"));
    view.search = String::from("fix");
    view.next_page = Some(2);
    let mut more = view_of(vec![
        commit(
            "ddd4444",
            "chore(deps): grpc",
            Some("bot-renovate"),
            "renovate",
            24 * 40,
        ),
        commit("fff6666", "ci: vet", Some("mia-k"), "Mia K", 24 * 50),
    ]);
    more.checks
        .insert(String::from("fff6666"), CheckState::Success);
    more.next_page = None;
    more.error = None;
    view.append(more);
    assert_eq!(view.commits.len(), 5);
    assert_eq!(view.next_page, None);
    assert_eq!(view.user.as_deref(), Some("mia-k"));
    assert_eq!(view.search, "fix");
    assert_eq!(view.checks.get("fff6666"), Some(&CheckState::Success));
    assert!(!view.loading);
}

#[test]
fn the_list_stops_at_its_bound() {
    let mut view = view_of(
        (0..MAX_COMMITS - 1)
            .map(|i| commit(&format!("s{i}"), "m", Some("a"), "a", 1))
            .collect(),
    );
    let more = view_of(vec![
        commit("x1", "m", None, "a", 1),
        commit("x2", "m", None, "a", 1),
    ]);
    let mut more = more;
    more.next_page = Some(9);
    view.append(more);
    assert_eq!(view.commits.len(), MAX_COMMITS);
    assert_eq!(view.next_page, None, "no page past the bound");
}

#[test]
fn the_first_page_names_the_branch_the_refs_and_the_checks_of_the_first_commits() {
    let mut p = provider();
    let view = load_commits(&mut p, &ask(None, 1));
    assert_eq!(view.rev, "main", "the default branch");
    assert!(view.error.is_none(), "{:?}", view.error);
    assert!(view.branches.contains(&String::from("main")));
    assert!(!view.tags.is_empty());
    assert!(!view.commits.is_empty());
    assert!(view.commits[0].message.starts_with("fix: retry on 503"));
    assert!(view.checks.len() <= CHECKS_FOR);
    let first = &view.commits[0].sha;
    assert_eq!(
        view.checks.get(first),
        Some(&CheckState::Failure),
        "the stand-in fails its first commit"
    );
    let second = &view.commits[1].sha;
    assert_eq!(view.checks.get(second), Some(&CheckState::Success));
    assert!(view
        .checks
        .keys()
        .all(|k| view.commits.iter().any(|c| c.sha == *k)));
    assert_eq!(
        (view.user.clone(), view.since, view.search.as_str()),
        (None, Since::Any, "")
    );
}

#[test]
fn a_later_page_reads_commits_only() {
    let mut p = provider();
    let view = load_commits(&mut p, &ask(Some("main"), 2));
    assert!(view.branches.is_empty() && view.tags.is_empty());
    assert!(view.checks.is_empty());
    assert_eq!(view.rev, "main");
}

#[test]
fn a_branch_that_is_not_there_is_an_error_and_an_empty_list() {
    let mut p = provider();
    let view = load_commits(&mut p, &ask(Some("no-such-branch"), 1));
    assert!(view.commits.is_empty());
    assert_eq!(view.error, Some(ForgeError::NotFound));
    assert_eq!(view.next_page, None);
}

#[test]
fn a_tag_or_a_commit_id_is_a_fine_starting_point() {
    let mut p = provider();
    let by_id = load_commits(&mut p, &ask(Some("a3f9c1d"), 1));
    assert!(by_id.error.is_none(), "{:?}", by_id.error);
    assert_eq!(by_id.rev, "a3f9c1d");
    assert!(!by_id.commits.is_empty());
}
