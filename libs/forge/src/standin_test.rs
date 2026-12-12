//! The stand-in GitHub: what it serves, read back through the real provider (so the data and the
//! mapping are tested against each other), and the transport behaviour a provider relies on.

use std::sync::Arc;

use super::*;
use crate::error::ForgeError;
use crate::github::GithubProvider;
use crate::http::Session;
use crate::model::{
    CheckState, ItemKind, ItemState, MergeState, RefKind, ReviewState, RunKind, TreeKind,
};
use crate::provider::{pick_readme, ItemFilter, Provider, RepoPath, StateFilter};
use crate::time::parse_iso8601_ms;
use crate::transport::{ApiMethod, ApiRoot};

/// A door that lets the test read what was asked.
struct Door(Arc<StandIn>);

impl ApiTransport for Door {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.send(request)
    }
}

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn setup() -> (GithubProvider, Arc<StandIn>) {
    let standin = Arc::new(StandIn::payments_api(now()));
    let session = Session::new(Box::new(Door(standin.clone())), ApiRoot::github_com());
    (GithubProvider::new(session, "github.com"), standin)
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

fn numbers(items: &[crate::model::Item]) -> Vec<u64> {
    items.iter().map(|i| i.number).collect()
}

fn ask(standin: &StandIn, path: &str) -> ApiReply {
    standin.send(&ApiRequest::get(path)).expect("a reply")
}

#[test]
fn the_repository_is_the_one_of_the_pictures() {
    let (mut p, _) = setup();
    let r = p.repo(&repo()).expect("repo");
    assert_eq!((r.stars, r.forks, r.open_issues), (318, 41, 49));
    assert_eq!(r.license.as_deref(), Some("Apache-2.0"));
    assert_eq!(r.topics, vec!["go", "k8s", "helm"]);
    assert!(r.private && r.permissions.push && !r.permissions.admin);
    assert_eq!(r.default_branch, "main");
    assert_eq!(r.updated_at, Some(now() - 2 * 3_600_000), "times are relative to the given now");
}

#[test]
fn four_branches_and_twelve_tags() {
    let (mut p, _) = setup();
    let refs = p.refs(&repo()).expect("refs");
    let branches: Vec<&str> = refs.iter().filter(|r| r.kind == RefKind::Branch).map(|r| r.name.as_str()).collect();
    assert_eq!(branches, vec!["main", "tom-r/backoff", "release/1.14", "lena/grpc-deadline"]);
    assert_eq!(refs.iter().filter(|r| r.kind == RefKind::Tag).count(), 12);
    assert!(refs.iter().any(|r| r.name == "release/1.14" && r.protected));
}

#[test]
fn the_root_lists_folders_first_and_has_a_readme() {
    let (mut p, _) = setup();
    let entries = p.tree(&repo(), "main", "").expect("tree");
    let names: Vec<&str> = entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(names, vec!["cmd", "deploy", "internal", "pkg", ".golangci.yml", "Dockerfile", "go.mod", "Makefile", "README.md"]);
    assert!(entries[..4].iter().all(|e| e.kind == TreeKind::Dir));
    assert_eq!(pick_readme(&entries).map(|e| e.path.as_str()), Some("README.md"));
    let inner = p.tree(&repo(), "main", "internal").expect("folder");
    let inner: Vec<&str> = inner.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(inner, vec!["internal/ledger", "internal/client.go", "internal/retry.go", "internal/retry_test.go"]);
}

#[test]
fn a_file_is_read_raw_and_a_missing_path_or_ref_is_not_found() {
    let (mut p, standin) = setup();
    let file = p.file(&repo(), "main", "README.md").expect("file");
    assert!(String::from_utf8_lossy(&file.bytes).contains("The HTTP and gRPC front of the payment service."));
    assert_eq!(p.tree(&repo(), "main", "no/such/folder"), Err(ForgeError::NotFound));
    assert_eq!(p.tree(&repo(), "no-such-branch", ""), Err(ForgeError::NotFound));
    assert!(standin.asked().iter().any(|a| a.contains("ref=no-such-branch")));
    // A tag and a short commit id are refs too.
    assert!(p.tree(&repo(), "v1.14.2", "").is_ok());
    assert!(p.tree(&repo(), "a3f9c1d", "").is_ok());
}

#[test]
fn a_file_as_json_has_base64_content() {
    let (_, standin) = setup();
    let reply = ask(&standin, "repos/acme/payments-api/contents/go.mod?ref=main");
    let v: Value = serde_json::from_slice(&reply.body).expect("json");
    assert_eq!(v["type"], "file");
    assert_eq!(v["encoding"], "base64");
    assert_eq!(v["content"], base64(b"module acme/payments-api\n\ngo 1.23\n\nrequire google.golang.org/grpc v1.68.0\n"));
    for (input, expected) in [("", ""), ("M", "TQ=="), ("Ma", "TWE="), ("Man", "TWFu"), ("Many", "TWFueQ==")] {
        assert_eq!(base64(input.as_bytes()), expected);
    }
}

#[test]
fn languages_releases_and_the_latest_release_with_assets() {
    let (mut p, _) = setup();
    let languages = p.languages(&repo()).expect("languages");
    assert_eq!(languages.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), vec!["Go", "Dockerfile", "Makefile"]);
    let releases = p.releases(&repo(), 1).expect("releases");
    assert_eq!(releases.items.len(), 14);
    assert!(!releases.has_next);
    assert_eq!(releases.items[0].tag, "v1.14.2");
    assert_eq!(releases.items[0].assets.len(), 2);
}

#[test]
fn commits_come_newest_first_and_filter_by_path() {
    let (mut p, _) = setup();
    let all = p.commits(&repo(), "main", None, 1).expect("commits");
    assert_eq!(all.items.len(), 11);
    assert_eq!(all.items[0].message, "fix: retry on 503 from ledger");
    assert_eq!(all.items[0].author.as_ref().map(|u| u.login.as_str()), Some("mia-k"));
    assert_eq!(all.items[0].sha.len(), 40);
    assert!(all.items[0].sha.starts_with("a3f9c1d"));
    let gomod = p.commits(&repo(), "main", Some("go.mod"), 1).expect("commits");
    assert_eq!(gomod.items.len(), 2);
    let folder = p.commits(&repo(), "main", Some("internal"), 1).expect("commits");
    assert_eq!(folder.items.len(), 3);
    assert_eq!(p.commits(&repo(), "nope", None, 1), Err(ForgeError::NotFound));
}

#[test]
fn the_open_issues_are_the_seven_of_the_list_picture_in_its_order() {
    let (mut p, _) = setup();
    let page = p.items(&repo(), ItemKind::Issue, &ItemFilter::default(), 1).expect("issues");
    assert_eq!(numbers(&page.items), vec![412, 409, 401, 398, 391, 377, 366]);
    assert!(page.items.iter().all(|i| i.kind == ItemKind::Issue && i.state == ItemState::Open));
    let first = &page.items[0];
    assert_eq!(first.title, "Retry storms when ledger returns 503");
    assert_eq!(first.labels.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), vec!["bug", "k8s"]);
    assert_eq!(first.assignees.len(), 2);
    assert_eq!(first.milestone.as_ref().map(|m| m.title.as_str()), Some("v1.15"));
    assert_eq!(first.comment_count, 6);
}

#[test]
fn issue_filters_sorting_and_closed_items() {
    let (mut p, _) = setup();
    let bugs = ItemFilter { labels: vec![String::from("bug")], ..ItemFilter::default() };
    let page = p.items(&repo(), ItemKind::Issue, &bugs, 1).expect("issues");
    assert_eq!(numbers(&page.items), vec![412, 409, 391]);
    let closed = ItemFilter { state: StateFilter::Closed, ..ItemFilter::default() };
    let page = p.items(&repo(), ItemKind::Issue, &closed, 1).expect("issues");
    assert_eq!(numbers(&page.items), vec![380, 372, 360]);
    assert!(page.items.iter().all(|i| i.state == ItemState::Closed));
    let by_comments = ItemFilter { sort: crate::provider::SortBy::Comments, ..ItemFilter::default() };
    let page = p.items(&repo(), ItemKind::Issue, &by_comments, 1).expect("issues");
    assert_eq!(numbers(&page.items)[..2], [391, 401]);
    let mine = ItemFilter { assignee: Some(String::from("ana-p")), ..ItemFilter::default() };
    assert_eq!(numbers(&p.items(&repo(), ItemKind::Issue, &mine, 1).expect("issues").items), vec![377]);
    let oldest = ItemFilter { ascending: true, ..ItemFilter::default() };
    assert_eq!(numbers(&p.items(&repo(), ItemKind::Issue, &oldest, 1).expect("issues").items)[0], 366);
}

#[test]
fn pull_requests_have_their_states_and_merge_states() {
    let (mut p, _) = setup();
    let open = p.items(&repo(), ItemKind::Change, &ItemFilter::default(), 1).expect("pulls");
    assert_eq!(numbers(&open.items), vec![431, 430, 428, 427]);
    assert!(open.items[1].change.as_ref().is_some_and(|c| c.draft));
    let all = ItemFilter { state: StateFilter::Closed, ..ItemFilter::default() };
    let closed = p.items(&repo(), ItemKind::Change, &all, 1).expect("pulls");
    let states: Vec<(u64, ItemState)> = closed.items.iter().map(|i| (i.number, i.state)).collect();
    assert_eq!(states, vec![(420, ItemState::Merged), (415, ItemState::Merged), (410, ItemState::Closed)]);
    for (number, expected) in [
        (431, MergeState::Clean), (430, MergeState::Draft), (428, MergeState::ChecksFailing),
        (427, MergeState::Behind), (410, MergeState::Conflicts),
    ] {
        let item = p.item(&repo(), ItemKind::Change, number).expect("pull");
        assert_eq!(item.change.expect("change").merge_state, expected, "#{number}");
    }
}

#[test]
fn pull_request_431_is_the_one_of_the_picture() {
    let (mut p, _) = setup();
    let item = p.item(&repo(), ItemKind::Change, 431).expect("pull");
    assert_eq!(item.title, "Backoff with jitter on ledger retries");
    let change = item.change.expect("change");
    assert_eq!((change.head.name.as_str(), change.base.name.as_str()), ("tom-r/backoff", "main"));
    assert_eq!((change.additions, change.deletions, change.changed_files), (Some(120), Some(14), Some(5)));
    assert_eq!(change.mergeable, Some(true));
    let files = p.change_files(&repo(), 431, 1).expect("files");
    assert_eq!(files.items.len(), 5);
    assert!(files.items.iter().any(|f| f.old_path.as_deref() == Some("docs/retry.md")));
    let reviews = p.reviews(&repo(), 431).expect("reviews");
    assert_eq!(reviews.len(), 1);
    assert_eq!((reviews[0].state, reviews[0].author.as_ref().map(|a| a.login.as_str())), (ReviewState::Approved, Some("lena-w")));
    let comments = p.comments(&repo(), ItemKind::Change, 431, 1).expect("comments");
    assert_eq!(comments.items.len(), 2);
}

#[test]
fn review_threads_group_replies_and_mark_the_outdated() {
    let (mut p, _) = setup();
    let threads = p.threads(&repo(), 431).expect("threads");
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[0].comments.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), vec!["8001", "8002"]);
    assert_eq!(threads[0].outdated, Some(false));
    assert_eq!(threads[0].resolved, None);
    assert_eq!(threads[1].outdated, Some(true));
    assert!(p.threads(&repo(), 427).expect("threads").is_empty());
}

#[test]
fn checks_follow_the_commit_asked_for() {
    let (mut p, _) = setup();
    let ok = p.checks(&repo(), &full("9d41c07")).expect("checks");
    assert_eq!(ok.len(), 6);
    assert!(ok.iter().all(|c| c.state == CheckState::Success));
    let main = p.checks(&repo(), &full("a3f9c1d")).expect("checks");
    assert_eq!(main.iter().filter(|c| c.state == CheckState::Failure).count(), 1);
    assert_eq!(main[1].summary.as_deref(), Some("FAIL acme/payments-api/internal/ledger"));
    let running = p.checks(&repo(), &full("b7a2e90")).expect("checks");
    assert_eq!(running.iter().filter(|c| c.state == CheckState::InProgress).count(), 1);
    assert_eq!(p.checks(&repo(), "deadbeef"), Err(ForgeError::NotFound));
}

#[test]
fn workflow_runs_and_their_jobs() {
    let (mut p, _) = setup();
    let page = p.runs(&repo(), None, 1).expect("runs");
    assert_eq!(page.items.len(), 5);
    let top = &page.items[0];
    assert_eq!((top.id.as_str(), top.number, top.state, top.kind), ("9893", Some(1893), CheckState::Failure, RunKind::Workflow));
    assert_eq!(top.name, "CI");
    assert_eq!(top.extra.get("display_title").and_then(Value::as_str), Some("fix: retry on 503 from ledger"));
    assert_eq!(page.items[4].state, CheckState::Skipped);
    assert_eq!(p.runs(&repo(), Some("main"), 1).expect("runs").items.len(), 5);
    assert!(p.runs(&repo(), Some("other"), 1).expect("runs").items.is_empty());
    let jobs = p.run_jobs(&repo(), "9893").expect("jobs");
    assert_eq!(jobs.len(), 5);
    assert_eq!(jobs[1].state, CheckState::Failure);
    assert_eq!(jobs[1].steps.len(), 2);
    assert_eq!(p.run_jobs(&repo(), "1"), Err(ForgeError::NotFound));
}

#[test]
fn a_list_pages_with_a_link_header_that_the_session_follows() {
    let (_, standin) = setup();
    let first = ask(&standin, "repos/acme/payments-api/tags?per_page=5");
    assert_eq!(
        first.header("link"),
        Some("<https://api.github.com/repos/acme/payments-api/tags?per_page=5&page=2>; rel=\"next\", <https://api.github.com/repos/acme/payments-api/tags?per_page=5&page=3>; rel=\"last\"")
    );
    let last = ask(&standin, "repos/acme/payments-api/tags?per_page=5&page=3");
    assert_eq!(last.header("link"), None);
    assert_eq!(serde_json::from_slice::<Vec<Value>>(&last.body).expect("json").len(), 2);
    // The session walks the three pages to the end.
    let mut session = Session::new(Box::new(Door(standin.clone())), ApiRoot::github_com());
    let pages = session.get_pages(&ApiRequest::get("repos/acme/payments-api/tags?per_page=5")).expect("pages");
    assert_eq!(pages.items.len(), 12);
    assert!(!pages.capped);
}

#[test]
fn rate_headers_count_down_and_an_etag_gives_a_304() {
    let (_, standin) = setup();
    let first = ask(&standin, "repos/acme/payments-api");
    assert_eq!(first.header("x-ratelimit-limit"), Some("5000"));
    assert_eq!(first.header("x-ratelimit-remaining"), Some("4811"));
    let second = ask(&standin, "repos/acme/payments-api/languages");
    assert_eq!(second.header("x-ratelimit-remaining"), Some("4810"));
    let tag = first.header("etag").expect("an etag").to_string();
    let again = standin
        .send(&ApiRequest::get("repos/acme/payments-api").with_header("If-None-Match", &tag))
        .expect("a reply");
    assert_eq!(again.status, 304);
    assert!(again.body.is_empty());
    let other = standin
        .send(&ApiRequest::get("repos/acme/payments-api/languages").with_header("If-None-Match", &tag))
        .expect("a reply");
    assert_eq!(other.status, 200, "an ETag of another answer does not match");
}

#[test]
fn a_session_over_the_stand_in_reuses_the_cached_answer() {
    let (mut p, standin) = setup();
    let first = p.repo(&repo()).expect("repo");
    let second = p.repo(&repo()).expect("repo");
    assert_eq!(first, second);
    assert_eq!(standin.asked().len(), 2);
    assert_eq!(p.session().rate().remaining, Some(4810));
}

#[test]
fn the_user_endpoint_reports_the_account_and_its_scopes() {
    let (_, standin) = setup();
    let reply = ask(&standin, "user");
    let v: Value = serde_json::from_slice(&reply.body).expect("json");
    assert_eq!(v["login"], SIGNED_IN_AS);
    assert_eq!(reply.header("x-oauth-scopes"), Some("repo, read:org"));
    let orgs: Vec<Value> = serde_json::from_slice(&ask(&standin, "user/orgs?per_page=100").body).expect("json");
    assert_eq!(orgs[0]["login"], "acme");
}

#[test]
fn nothing_can_be_written_and_a_bad_path_is_refused() {
    let (_, standin) = setup();
    let mut post = ApiRequest::get("repos/acme/payments-api/issues");
    post.method = ApiMethod::Post;
    post.body = Some(b"{}".to_vec());
    assert_eq!(standin.send(&post).expect("a reply").status, 404);
    assert_eq!(ask(&standin, "repos/acme/other").status, 404);
    assert_eq!(ask(&standin, "nonsense").status, 404);
    assert!(matches!(standin.send(&ApiRequest::get("https://evil.example/x")), Err(ForgeError::Limit(_))));
}

#[test]
fn query_values_are_percent_decoded() {
    let q = Query::parse("ref=feature%2Fx&labels=good%20first%20issue,bug&flag");
    assert_eq!(q.get("ref"), Some("feature/x"));
    assert_eq!(q.get("labels"), Some("good first issue,bug"));
    assert_eq!(q.get("flag"), Some(""));
    assert_eq!(q.number("per_page", 30), 30);
    assert_eq!(decode("100%"), "100%");
    assert_eq!(decode("%zz"), "%zz");
}

#[test]
fn the_commit_count_comes_from_the_stand_in_too() {
    let (mut p, _) = setup();
    assert_eq!(p.commit_count(&repo(), "main"), Ok(Some(11)));
}

#[test]
fn the_log_of_the_failing_job_has_the_failure_of_the_pictures() {
    let (mut p, _) = setup();
    let jobs = p.run_jobs(&repo(), "9893").expect("jobs");
    let failing = jobs.iter().find(|j| j.state == CheckState::Failure).expect("a failing job");
    let log = p.job_log(&repo(), &failing.id).expect("log");
    assert!(!log.truncated);
    assert!(log.text.contains("client_test.go:88: delay 41s exceeds cap 30s"), "{}", log.text);
    assert!(log.text.contains("##[error]Process completed with exit code 1."));
    assert!(log.text.lines().all(|l| l.starts_with("2026-12-09T12:04:")), "every line has GitHub's timestamp");
}

#[test]
fn a_passing_job_has_a_short_passing_log_and_an_unknown_job_is_not_found() {
    let (mut p, _) = setup();
    let log = p.job_log(&repo(), "98930").expect("log");
    assert!(log.text.contains("PASS") && !log.text.contains("FAIL"));
    assert_eq!(p.job_log(&repo(), "1"), Err(ForgeError::NotFound));
    assert_eq!(p.job_log(&repo(), "98935"), Err(ForgeError::NotFound), "a run has five jobs");
}

#[test]
fn a_job_id_that_is_no_number_never_reaches_the_wire() {
    let (mut p, standin) = setup();
    let before = standin.asked().len();
    assert!(matches!(p.job_log(&repo(), "1/../x"), Err(ForgeError::Limit(_))));
    assert!(matches!(p.job_log(&repo(), ""), Err(ForgeError::Limit(_))));
    assert_eq!(standin.asked().len(), before);
}

#[test]
fn the_three_commits_of_pull_request_431_are_listed_through_the_provider() {
    let (mut p, _) = setup();
    let page = p.change_commits(&repo(), 431, 1).expect("commits");
    assert_eq!(page.items.len(), 3);
    assert!(!page.has_next);
    assert_eq!(page.items[0].message, "feat: exponential backoff with full jitter");
    assert!(page.items[2].sha.starts_with("9d41c07"), "the head of the branch");
    assert_eq!(page.items[2].sha.len(), 40);
}

#[test]
fn another_pull_request_has_no_commits_in_the_stand_in() {
    let (mut p, _) = setup();
    assert!(p.change_commits(&repo(), 430, 1).expect("page").items.is_empty());
}
