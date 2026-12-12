//! The GitHub provider: the path and page each call asks for, and the mapping of recorded shapes
//! of answers to the neutral model, including what is missing, null or cut.

use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::testkit::{api_reply, ScriptedApi};
use crate::transport::{ApiReply, ApiRoot, ApiTransport, TransportKind};

/// A door that lets the test read what the provider asked.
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

fn ok(api: &ScriptedApi, body: &serde_json::Value) {
    api.push(Ok(api_reply(200, &[], &body.to_string())));
}

fn ok_with(api: &ScriptedApi, headers: &[(&str, &str)], body: &serde_json::Value) {
    api.push(Ok(api_reply(200, headers, &body.to_string())));
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

fn paths(api: &ScriptedApi) -> Vec<String> {
    api.requests().into_iter().map(|r| r.path).collect()
}

fn user(login: &str) -> serde_json::Value {
    json!({"login": login, "id": 7, "avatar_url": "https://avatars.example/7", "type": "User"})
}

#[test]
fn a_repository_is_mapped_with_its_counts_licence_and_permissions() {
    let (mut p, api) = provider();
    ok(&api, &json!({
        "name": "payments-api", "full_name": "acme/payments-api", "owner": {"login": "acme"},
        "description": "Payment API of the platform team.", "default_branch": "main",
        "private": true, "archived": false, "fork": false, "html_url": "https://github.com/acme/payments-api",
        "clone_url": "https://github.com/acme/payments-api.git", "ssh_url": "git@github.com:acme/payments-api.git",
        "stargazers_count": 318, "forks_count": 41, "open_issues_count": 49, "topics": ["go", "k8s"],
        "license": {"spdx_id": "Apache-2.0", "name": "Apache License 2.0"}, "language": "Go",
        "pushed_at": "2026-12-09T12:00:00Z", "updated_at": "2026-12-01T00:00:00Z",
        "permissions": {"admin": false, "push": true, "pull": true}
    }));
    let r = p.repo(&repo()).expect("repo");
    assert_eq!((r.host.as_str(), r.owner.as_str(), r.name.as_str()), ("github.com", "acme", "payments-api"));
    assert_eq!((r.stars, r.forks, r.open_issues), (318, 41, 49));
    assert_eq!(r.topics, vec!["go", "k8s"]);
    assert_eq!(r.license.as_deref(), Some("Apache-2.0"));
    assert_eq!(r.updated_at, parse_iso8601_ms("2026-12-09T12:00:00Z"));
    assert_eq!(r.permissions, Permissions { admin: false, push: true, pull: true });
    assert!(r.private && !r.archived && !r.fork);
    assert_eq!(paths(&api), vec!["repos/acme/payments-api"]);
}

#[test]
fn a_repository_without_a_licence_or_with_none_asserted_has_none() {
    let mut notes = Notes::default();
    let none = repo_from(&json!({"name": "x", "owner": {"login": "o"}, "license": null}), "github.com", &mut notes).expect("repo");
    assert_eq!(none.license, None);
    let noassert = repo_from(&json!({"name": "x", "owner": {"login": "o"}, "license": {"spdx_id": "NOASSERTION", "name": "Other"}}), "github.com", &mut notes).expect("repo");
    assert_eq!(noassert.license, None);
    assert!(repo_from(&json!({"owner": {"login": "o"}}), "github.com", &mut notes).is_err());
    // The owner can come from full_name.
    let from_full = repo_from(&json!({"name": "x", "full_name": "o2/x"}), "github.com", &mut notes).expect("repo");
    assert_eq!(from_full.owner, "o2");
}

#[test]
fn branches_then_tags_are_listed_with_their_commits() {
    let (mut p, api) = provider();
    ok(&api, &json!([{"name": "main", "commit": {"sha": "a1"}, "protected": true}, {"name": "dev", "commit": {"sha": "b2"}, "protected": false}]));
    ok(&api, &json!([{"name": "v1.14.2", "commit": {"sha": "c3"}}]));
    let refs = p.refs(&repo()).expect("refs");
    assert_eq!(refs.len(), 3);
    assert_eq!((refs[0].name.as_str(), refs[0].kind, refs[0].protected), ("main", RefKind::Branch, true));
    assert_eq!((refs[2].name.as_str(), refs[2].kind, refs[2].sha.as_str()), ("v1.14.2", RefKind::Tag, "c3"));
    assert_eq!(paths(&api), vec!["repos/acme/payments-api/branches?per_page=100", "repos/acme/payments-api/tags?per_page=100"]);
}

#[test]
fn a_folder_is_listed_and_a_file_in_its_place_is_an_error() {
    let (mut p, api) = provider();
    ok(&api, &json!([
        {"name": "cmd", "path": "cmd", "type": "dir", "sha": "s1"},
        {"name": "go.mod", "path": "go.mod", "type": "file", "sha": "s2", "size": 412},
        {"name": "link", "path": "link", "type": "symlink", "sha": "s3"},
        {"name": "vendor", "path": "vendor", "type": "submodule", "sha": "s4"},
        {"name": "odd", "path": "odd", "type": "something-new", "sha": "s5"}
    ]));
    let entries = p.tree(&repo(), "main", "").expect("tree");
    assert_eq!(entries.len(), 4, "an unknown type is left out");
    assert_eq!(entries[0].kind, TreeKind::Dir);
    assert_eq!((entries[1].kind, entries[1].size), (TreeKind::File, Some(412)));
    assert_eq!(entries[3].kind, TreeKind::Submodule);
    ok(&api, &json!({"name": "go.mod", "type": "file", "content": "aGk="}));
    assert!(matches!(p.tree(&repo(), "main", "go.mod"), Err(ForgeError::Parse(_))));
}

#[test]
fn paths_and_revisions_are_encoded_into_the_request() {
    let (mut p, api) = provider();
    ok(&api, &json!([]));
    ok(&api, &json!([]));
    p.tree(&repo(), "feature/new thing", "docs/My Dir/").expect("tree");
    p.tree(&repo(), "main", "").expect("root");
    assert_eq!(
        paths(&api),
        vec![
            "repos/acme/payments-api/contents/docs/My%20Dir?ref=feature%2Fnew%20thing",
            "repos/acme/payments-api/contents?ref=main"
        ]
    );
    // Every request path passes the door's own check.
    assert!(api.requests().iter().all(|r| r.validate().is_ok()));
}

#[test]
fn a_file_is_read_raw_and_cut_at_the_cap() {
    let (mut p, api) = provider();
    api.push(Ok(api_reply(200, &[], "module acme/payments\n")));
    let file = p.file(&repo(), "main", "go.mod").expect("file");
    assert_eq!(file.bytes, b"module acme/payments\n");
    assert!(!file.truncated);
    let requests = api.requests();
    assert!(requests[0].headers.iter().any(|(n, v)| n == "Accept" && v == "application/vnd.github.raw+json"));
    api.push(Ok(api_reply(200, &[], &"x".repeat(MAX_FILE_VIEW + 10))));
    let big = p.file(&repo(), "main", "big.bin").expect("file");
    assert!(big.truncated);
    assert_eq!(big.bytes.len(), MAX_FILE_VIEW);
    assert_eq!(big.size, (MAX_FILE_VIEW + 10) as u64);
    assert!(p.notes().0.iter().any(|n| n.what == "file bytes"));
}

#[test]
fn languages_come_biggest_first() {
    let (mut p, api) = provider();
    ok(&api, &json!({"Makefile": 70, "Go": 8200, "Dockerfile": 1100}));
    let langs = p.languages(&repo()).expect("languages");
    assert_eq!(langs, vec![(String::from("Go"), 8200), (String::from("Dockerfile"), 1100), (String::from("Makefile"), 70)]);
}

#[test]
fn releases_have_assets_and_a_next_page_is_noticed() {
    let (mut p, api) = provider();
    ok_with(
        &api,
        &[("Link", "<https://api.github.com/repositories/1/releases?page=2>; rel=\"next\"")],
        &json!([{"tag_name": "v1.14.2", "name": "1.14.2", "body": "Fixes.", "draft": false, "prerelease": false,
                 "created_at": "2026-12-01T10:00:00Z", "published_at": "2026-12-01T11:00:00Z",
                 "html_url": "https://github.com/acme/payments-api/releases/tag/v1.14.2",
                 "assets": [{"name": "api.tar.gz", "size": 1234, "browser_download_url": "https://dl.example/api.tar.gz"}]}]),
    );
    let page = p.releases(&repo(), 1).expect("releases");
    assert!(page.has_next);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].tag, "v1.14.2");
    assert_eq!(page.items[0].assets[0].size, 1234);
    assert_eq!(paths(&api), vec!["repos/acme/payments-api/releases?per_page=30&page=1"]);
}

#[test]
fn commits_carry_the_committer_date_parents_and_a_missing_author() {
    let (mut p, api) = provider();
    ok(&api, &json!([
        {"sha": "a3f9c1d", "html_url": "https://github.com/acme/payments-api/commit/a3f9c1d",
         "commit": {"message": "fix: retry on 503 from ledger\n\nbody", "author": {"name": "Mia K", "date": "2026-12-09T10:00:00Z"},
                    "committer": {"name": "GitHub", "date": "2026-12-09T10:00:05Z"}},
         "author": user("mia-k"), "parents": [{"sha": "p1"}, {"sha": "p2"}]},
        {"sha": "b4", "commit": {"message": "bot commit", "author": {"name": "Ghost", "date": "2026-12-08T00:00:00Z"}},
         "author": null, "parents": []}
    ]));
    let page = p.commits(&repo(), "release/1.x", Some("cmd/main.go"), 2).expect("commits");
    assert_eq!(page.items.len(), 2);
    assert_eq!(page.items[0].committed_at, parse_iso8601_ms("2026-12-09T10:00:05Z").expect("date"));
    assert_eq!(page.items[0].parents, vec!["p1", "p2"]);
    assert_eq!(page.items[0].author.as_ref().map(|u| u.login.as_str()), Some("mia-k"));
    assert_eq!(page.items[1].author, None);
    assert_eq!(page.items[1].author_name, "Ghost");
    assert_eq!(
        paths(&api),
        vec!["repos/acme/payments-api/commits?sha=release%2F1.x&per_page=30&page=2&path=cmd%2Fmain.go"]
    );
}

fn issue(number: u64, title: &str) -> serde_json::Value {
    json!({"number": number, "title": title, "state": "open", "user": user("mia-k"),
           "labels": [{"name": "bug", "color": "d9534f", "description": null}],
           "assignees": [user("dev-1")], "milestone": {"title": "v2", "number": 3, "due_on": "2027-01-01T00:00:00Z", "state": "open"},
           "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-02T00:00:00Z", "closed_at": null,
           "body": "It breaks.", "comments": 4, "locked": false, "html_url": "https://github.com/acme/payments-api/issues/9",
           "reactions": {"url": "x", "total_count": 3, "+1": 2, "heart": 1, "laugh": 0}})
}

#[test]
fn the_issues_list_leaves_pull_requests_out_and_asks_with_filters() {
    let (mut p, api) = provider();
    let mut pr = issue(10, "A pull request in the issues list");
    pr["pull_request"] = json!({"url": "x", "merged_at": null});
    ok_with(&api, &[("Link", "<https://api.github.com/repositories/1/issues?page=2>; rel=\"next\"")], &json!([issue(9, "Bug"), pr]));
    let filter = ItemFilter {
        state: StateFilter::Closed,
        labels: vec![String::from("good first issue"), String::from("bug")],
        assignee: Some(String::from("dev-1")),
        author: Some(String::from("mia-k")),
        sort: SortBy::Comments,
        ascending: true,
    };
    let page = p.items(&repo(), ItemKind::Issue, &filter, 1).expect("issues");
    assert!(page.has_next);
    assert_eq!(page.items.len(), 1);
    let item = &page.items[0];
    assert_eq!((item.kind, item.number, item.display_ref.as_str()), (ItemKind::Issue, 9, "#9"));
    assert_eq!(item.labels[0].name, "bug");
    assert_eq!(item.assignees[0].login, "dev-1");
    assert_eq!(item.milestone.as_ref().map(|m| (m.title.as_str(), m.open, m.number)), Some(("v2", true, Some(3))));
    assert_eq!(item.reactions.counts.get("+1"), Some(&2));
    assert_eq!(item.reactions.counts.get("laugh"), None, "a zero count is not kept");
    assert_eq!(item.comment_count, 4);
    assert!(item.change.is_none());
    assert_eq!(
        paths(&api),
        vec!["repos/acme/payments-api/issues?state=closed&sort=comments&direction=asc&per_page=30&page=1&labels=good%20first%20issue,bug&assignee=dev-1&creator=mia-k"]
    );
}

fn pull(number: u64, merged: bool, draft: bool) -> serde_json::Value {
    json!({"number": number, "title": "Retry on 503", "state": if merged { "closed" } else { "open" },
           "draft": draft, "user": user("mia-k"), "labels": [], "assignees": [], "milestone": null,
           "created_at": "2026-12-05T00:00:00Z", "updated_at": "2026-12-06T00:00:00Z",
           "closed_at": if merged { json!("2026-12-07T00:00:00Z") } else { json!(null) },
           "merged_at": if merged { json!("2026-12-07T00:00:00Z") } else { json!(null) },
           "body": null, "html_url": "https://github.com/acme/payments-api/pull/12",
           "head": {"ref": "fix/retry", "sha": "h1", "repo": {"full_name": "mia-k/payments-api"}},
           "base": {"ref": "main", "sha": "b1", "repo": {"full_name": "acme/payments-api"}},
           "requested_reviewers": [user("dev-1")], "auto_merge": {"merge_method": "squash"}})
}

#[test]
fn pull_requests_are_changes_with_head_base_state_and_draft() {
    let (mut p, api) = provider();
    ok(&api, &json!([pull(12, false, true), pull(13, true, false)]));
    let page = p.items(&repo(), ItemKind::Change, &ItemFilter::default(), 1).expect("pulls");
    assert_eq!(page.items.len(), 2);
    let open = &page.items[0];
    assert_eq!((open.kind, open.state, open.display_ref.as_str()), (ItemKind::Change, ItemState::Open, "#12"));
    let change = open.change.as_ref().expect("change");
    assert!(change.draft);
    assert_eq!(change.merge_state, MergeState::Draft);
    assert_eq!(change.head.name, "fix/retry");
    assert_eq!(change.head.repo.as_deref(), Some("mia-k/payments-api"), "a fork names its repository");
    assert_eq!(change.base.repo, None, "the base is the repository itself");
    assert_eq!(change.auto_merge, Some(MergeMethod::Squash));
    assert_eq!(change.requested_reviewers[0].login, "dev-1");
    assert_eq!(page.items[1].state, ItemState::Merged);
    assert_eq!(open.body, "", "a null body is empty");
    assert_eq!(paths(&api), vec!["repos/acme/payments-api/pulls?state=open&sort=updated&direction=desc&per_page=30&page=1"]);
}

#[test]
fn the_pulls_list_is_filtered_here_for_what_the_host_cannot_filter() {
    let (mut p, api) = provider();
    let mut labelled = pull(14, false, false);
    labelled["labels"] = json!([{"name": "Breaking"}]);
    ok(&api, &json!([pull(12, false, false), labelled]));
    let filter = ItemFilter { labels: vec![String::from("breaking")], ..ItemFilter::default() };
    let page = p.items(&repo(), ItemKind::Change, &filter, 1).expect("pulls");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].number, 14);
}

#[test]
fn one_pull_request_has_its_merge_state_and_sizes() {
    for (raw, expected) in [
        ("clean", MergeState::Clean), ("dirty", MergeState::Conflicts), ("blocked", MergeState::Blocked),
        ("behind", MergeState::Behind), ("unstable", MergeState::ChecksFailing), ("draft", MergeState::Draft),
        ("has_hooks", MergeState::Unknown), ("unknown", MergeState::Unknown),
    ] {
        let (mut p, api) = provider();
        let mut v = pull(12, false, false);
        v["mergeable_state"] = json!(raw);
        v["mergeable"] = json!(raw == "clean");
        v["additions"] = json!(120);
        v["deletions"] = json!(4);
        v["changed_files"] = json!(3);
        ok(&api, &v);
        let item = p.item(&repo(), ItemKind::Change, 12).expect("pull");
        let change = item.change.expect("change");
        assert_eq!(change.merge_state, expected, "{raw}");
        assert_eq!((change.additions, change.deletions, change.changed_files), (Some(120), Some(4), Some(3)));
        assert_eq!(paths(&api), vec!["repos/acme/payments-api/pulls/12"]);
    }
    // Not computed yet: mergeable null.
    let (mut p, api) = provider();
    let mut v = pull(12, false, false);
    v["mergeable"] = json!(null);
    ok(&api, &v);
    assert_eq!(p.item(&repo(), ItemKind::Change, 12).expect("pull").change.expect("change").mergeable, None);
}

#[test]
fn an_entry_without_a_number_or_a_date_is_unreadable_and_counted_not_fatal() {
    let (mut p, api) = provider();
    ok(&api, &json!([issue(9, "Good"), {"title": "no number"}, {"number": 3, "title": "no date"}]));
    let page = p.items(&repo(), ItemKind::Issue, &ItemFilter::default(), 1).expect("issues");
    assert_eq!(page.items.len(), 1);
    let unreadable = p.notes().0.iter().filter(|n| n.what == "unreadable items").count();
    assert_eq!(unreadable, 2);
}

#[test]
fn comments_map_reactions_replies_and_the_page() {
    let (mut p, api) = provider();
    ok(&api, &json!([{"id": 501, "user": user("dev-1"), "body": "LGTM", "created_at": "2026-12-06T10:00:00Z",
                      "updated_at": "2026-12-06T10:05:00Z", "html_url": "https://github.com/x#c501",
                      "reactions": {"total_count": 1, "heart": 1}, "in_reply_to_id": 500}, {"id": "n1", "body": "x"}]));
    let page = p.comments(&repo(), ItemKind::Change, 12, 3).expect("comments");
    assert_eq!(page.items.len(), 1, "a comment with no date is left out");
    assert_eq!(page.items[0].id, "501");
    assert_eq!(page.items[0].in_reply_to.as_deref(), Some("500"));
    assert_eq!(page.items[0].reactions.counts.get("heart"), Some(&1));
    assert_eq!(paths(&api), vec!["repos/acme/payments-api/issues/12/comments?per_page=30&page=3"]);
}

#[test]
fn changed_files_map_status_rename_and_cut_long_patches() {
    let (mut p, api) = provider();
    ok(&api, &json!([
        {"filename": "a.go", "status": "added", "additions": 10, "deletions": 0, "patch": "@@ -0,0 +1 @@\n+x"},
        {"filename": "new.go", "previous_filename": "old.go", "status": "renamed", "additions": 0, "deletions": 0},
        {"filename": "huge.go", "status": "modified", "additions": 1, "deletions": 1, "patch": "x".repeat(MAX_PATCH + 5)},
        {"filename": "gone.go", "status": "removed", "additions": 0, "deletions": 9},
        {"filename": "mode.sh", "status": "changed", "additions": 0, "deletions": 0}
    ]));
    let page = p.change_files(&repo(), 12, 1).expect("files");
    assert_eq!(page.items.len(), 5);
    assert_eq!(page.items[0].status, FileStatus::Added);
    assert_eq!(page.items[1].status, FileStatus::Renamed);
    assert_eq!(page.items[1].old_path.as_deref(), Some("old.go"));
    assert_eq!(page.items[1].patch, None);
    assert_eq!(page.items[2].patch.as_ref().map(String::len), Some(MAX_PATCH));
    assert_eq!(page.items[3].status, FileStatus::Removed);
    assert_eq!(page.items[4].status, FileStatus::Modified);
    assert!(p.notes().0.iter().any(|n| n.what == "a diff"));
}

#[test]
fn reviews_map_their_states_and_the_commit_they_saw() {
    let (mut p, api) = provider();
    ok(&api, &json!([
        {"id": 1, "user": user("dev-1"), "state": "APPROVED", "body": "", "submitted_at": "2026-12-06T12:00:00Z", "commit_id": "h1"},
        {"id": 2, "user": user("dev-2"), "state": "CHANGES_REQUESTED", "body": "no", "submitted_at": "2026-12-06T13:00:00Z"},
        {"id": 3, "user": user("dev-3"), "state": "COMMENTED"}, {"id": 4, "user": user("dev-4"), "state": "DISMISSED"},
        {"id": 5, "user": user("dev-5"), "state": "PENDING"}
    ]));
    let reviews = p.reviews(&repo(), 12).expect("reviews");
    let states: Vec<ReviewState> = reviews.iter().map(|r| r.state).collect();
    assert_eq!(states, vec![ReviewState::Approved, ReviewState::ChangesRequested, ReviewState::Commented, ReviewState::Dismissed, ReviewState::Pending]);
    assert_eq!(reviews[0].commit.as_deref(), Some("h1"));
    assert_eq!(paths(&api), vec!["repos/acme/payments-api/pulls/12/reviews?per_page=100"]);
}

#[test]
fn review_comments_become_threads_by_what_they_answer() {
    let (mut p, api) = provider();
    ok(&api, &json!([
        {"id": 10, "user": user("dev-1"), "body": "Why?", "created_at": "2026-12-06T10:00:00Z", "path": "a.go",
         "commit_id": "h1", "side": "RIGHT", "line": 40, "start_line": 38},
        {"id": 12, "user": user("mia-k"), "body": "Later reply", "created_at": "2026-12-06T12:00:00Z", "in_reply_to_id": 10, "path": "a.go", "line": 40},
        {"id": 11, "user": user("mia-k"), "body": "Because.", "created_at": "2026-12-06T11:00:00Z", "in_reply_to_id": 10, "path": "a.go", "line": 40},
        {"id": 20, "user": user("dev-2"), "body": "On the old side", "created_at": "2026-12-06T09:00:00Z", "path": "b.go",
         "commit_id": "h0", "side": "LEFT", "line": null, "original_line": 7}
    ]));
    let threads = p.threads(&repo(), 12).expect("threads");
    assert_eq!(threads.len(), 2);
    assert_eq!(threads[0].id, "10");
    let ids: Vec<&str> = threads[0].comments.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec!["10", "11", "12"], "oldest first");
    let anchor = threads[0].anchor.as_ref().expect("anchor");
    assert_eq!((anchor.path.as_str(), anchor.side, anchor.start_line, anchor.end_line), ("a.go", Side::New, Some(38), Some(40)));
    assert_eq!(threads[0].resolved, None, "REST does not say");
    assert_eq!(threads[0].outdated, Some(false));
    assert_eq!(threads[1].outdated, Some(true), "a line that is gone is outdated");
    assert_eq!(threads[1].anchor.as_ref().map(|a| (a.side, a.end_line)), Some((Side::Old, Some(7))));
}

#[test]
fn check_states_follow_status_then_conclusion() {
    assert_eq!(check_state(Some("queued"), None), CheckState::Queued);
    assert_eq!(check_state(Some("waiting"), None), CheckState::Queued);
    assert_eq!(check_state(Some("in_progress"), None), CheckState::InProgress);
    for (conclusion, expected) in [
        ("success", CheckState::Success), ("failure", CheckState::Failure), ("startup_failure", CheckState::Failure),
        ("skipped", CheckState::Skipped), ("cancelled", CheckState::Cancelled), ("timed_out", CheckState::TimedOut),
        ("action_required", CheckState::ActionRequired), ("neutral", CheckState::Neutral), ("stale", CheckState::Neutral),
    ] {
        assert_eq!(check_state(Some("completed"), Some(conclusion)), expected, "{conclusion}");
    }
    assert_eq!(check_state(Some("completed"), None), CheckState::Neutral);
}

#[test]
fn checks_of_a_commit_come_from_the_check_runs_object() {
    let (mut p, api) = provider();
    ok(&api, &json!({"total_count": 2, "check_runs": [
        {"name": "build", "status": "completed", "conclusion": "success", "html_url": "https://x/1",
         "started_at": "2026-12-06T10:00:00Z", "completed_at": "2026-12-06T10:05:00Z", "output": {"summary": "All good"}},
        {"name": "lint", "status": "in_progress", "conclusion": null}
    ]}));
    let checks = p.checks(&repo(), "h1").expect("checks");
    assert_eq!(checks.len(), 2);
    assert_eq!((checks[0].state, checks[0].summary.as_deref()), (CheckState::Success, Some("All good")));
    assert_eq!(checks[1].state, CheckState::InProgress);
    assert_eq!(paths(&api), vec!["repos/acme/payments-api/commits/h1/check-runs?per_page=100"]);
}

#[test]
fn workflow_runs_map_and_ask_for_a_branch() {
    let (mut p, api) = provider();
    ok_with(
        &api,
        &[("Link", "<https://api.github.com/repositories/1/actions/runs?page=2>; rel=\"next\"")],
        &json!({"total_count": 1, "workflow_runs": [{"id": 9001, "name": "CI", "run_number": 77, "status": "completed",
            "conclusion": "failure", "head_branch": "main", "head_sha": "a3f9c1d", "event": "push", "actor": user("mia-k"),
            "created_at": "2026-12-09T10:00:00Z", "run_started_at": "2026-12-09T10:00:05Z", "updated_at": "2026-12-09T10:07:00Z",
            "html_url": "https://github.com/acme/payments-api/actions/runs/9001"}]}),
    );
    let page = p.runs(&repo(), Some("feature/x"), 1).expect("runs");
    assert!(page.has_next);
    let run = &page.items[0];
    assert_eq!((run.id.as_str(), run.number, run.state, run.kind), ("9001", Some(77), CheckState::Failure, RunKind::Workflow));
    assert_eq!(run.event, "push");
    assert!(run.stages.is_empty(), "jobs come with run_jobs");
    assert_eq!(paths(&api), vec!["repos/acme/payments-api/actions/runs?per_page=30&page=1&branch=feature%2Fx"]);
}

#[test]
fn jobs_have_steps_and_a_run_id_must_be_a_number() {
    let (mut p, api) = provider();
    ok(&api, &json!({"jobs": [{"id": 1, "name": "build", "status": "completed", "conclusion": "success", "runner_name": "ubuntu-1",
        "started_at": "2026-12-09T10:00:10Z", "completed_at": "2026-12-09T10:03:00Z", "html_url": "https://x/j1",
        "steps": [{"name": "Set up job", "status": "completed", "conclusion": "success", "number": 1},
                  {"name": "Test", "status": "completed", "conclusion": "failure", "number": 2}]}]}));
    let jobs = p.run_jobs(&repo(), "9001").expect("jobs");
    assert_eq!(jobs[0].steps.len(), 2);
    assert_eq!((jobs[0].steps[1].state, jobs[0].steps[1].number), (CheckState::Failure, 2));
    assert_eq!(jobs[0].runner.as_deref(), Some("ubuntu-1"));
    assert!(matches!(p.run_jobs(&repo(), "9001/../../x"), Err(ForgeError::Limit(_))));
    assert!(matches!(p.run_jobs(&repo(), ""), Err(ForgeError::Limit(_))));
    assert_eq!(single_stage(Vec::new()), Vec::new());
    assert_eq!(single_stage(jobs).len(), 1);
}

#[test]
fn a_missing_repository_is_not_found_and_a_long_text_is_cut_with_a_note() {
    let (mut p, api) = provider();
    api.push(Ok(api_reply(404, &[], r#"{"message":"Not Found"}"#)));
    assert_eq!(p.repo(&repo()), Err(ForgeError::NotFound));
    let mut notes = Notes::default();
    let long = "y".repeat(MAX_BODY_LEN + 50);
    let mut v = issue(9, "Bug");
    v["body"] = json!(long);
    let item = item_from(&v, ItemKind::Issue, &mut notes).expect("item");
    assert_eq!(item.body.len(), MAX_BODY_LEN);
    assert!(notes.0.iter().any(|n| n.what == "a text" && n.limit == MAX_BODY_LEN as u64));
}

#[test]
fn a_list_that_is_no_array_is_a_parse_error() {
    let (mut p, api) = provider();
    ok(&api, &json!({"message": "surprise"}));
    assert!(matches!(p.commits(&repo(), "main", None, 1), Err(ForgeError::Parse(_))));
}

#[test]
fn the_page_number_is_never_zero() {
    let (mut p, api) = provider();
    ok(&api, &json!([]));
    p.releases(&repo(), 0).expect("releases");
    assert!(paths(&api)[0].ends_with("page=1"));
}

#[test]
fn the_same_path_as_a_folder_and_as_raw_bytes_does_not_share_a_cache_entry() {
    let (mut p, api) = provider();
    ok_with(&api, &[("ETag", "\"abc\"")], &json!([{"name": "a", "path": "docs", "type": "dir", "sha": "s"}]));
    p.tree(&repo(), "main", "").expect("tree");
    api.push(Ok(api_reply(200, &[("ETag", "\"def\"")], "raw bytes")));
    let file = p.file(&repo(), "main", "").expect("file");
    assert_eq!(file.bytes, b"raw bytes");
    let requests = api.requests();
    assert!(
        requests[1].headers.iter().all(|(n, _)| !n.eq_ignore_ascii_case("if-none-match")),
        "the raw request carries no ETag of the JSON answer"
    );
}

#[test]
fn the_commit_count_is_the_last_page_of_a_list_of_one_per_page() {
    let (mut p, api) = provider();
    ok_with(
        &api,
        &[("Link", "<https://api.github.com/repositories/1/commits?sha=main&per_page=1&page=2>; rel=\"next\", <https://api.github.com/repositories/1/commits?sha=main&per_page=1&page=412>; rel=\"last\"")],
        &json!([{"sha": "a"}]),
    );
    assert_eq!(p.commit_count(&repo(), "release/1.x"), Ok(Some(412)));
    assert_eq!(paths(&api), vec!["repos/acme/payments-api/commits?sha=release%2F1.x&per_page=1&page=1"]);
    ok(&api, &json!([{"sha": "a"}]));
    assert_eq!(p.commit_count(&repo(), "main"), Ok(Some(1)), "one page, one commit");
    ok(&api, &json!([]));
    assert_eq!(p.commit_count(&repo(), "empty"), Ok(Some(0)));
}

#[test]
fn the_page_number_of_a_url() {
    assert_eq!(page_number("https://api.github.com/x?per_page=1&page=412"), Some(412));
    assert_eq!(page_number("https://api.github.com/x?page=3&per_page=1"), Some(3));
    assert_eq!(page_number("https://api.github.com/x?per_page=1"), None);
    assert_eq!(page_number("https://api.github.com/x"), None);
    assert_eq!(page_number("https://api.github.com/x?page=abc"), None);
}

#[test]
fn a_pull_request_says_how_many_commits_it_holds() {
    let mut notes = Notes::default();
    let mut v = pull(431, false, false);
    v["commits"] = json!(3);
    let item = item_from(&v, ItemKind::Change, &mut notes).expect("item");
    assert_eq!(item.change.as_ref().and_then(|c| c.commits), Some(3));
    v.as_object_mut().map(|o| o.remove("commits"));
    let item = item_from(&v, ItemKind::Change, &mut notes).expect("item");
    assert_eq!(item.change.as_ref().and_then(|c| c.commits), None);
}

#[test]
fn a_thread_keeps_where_its_first_comment_was_made() {
    let (mut p, api) = provider();
    ok(&api, &json!([
        {"id": 10, "user": user("dev-1"), "body": "Why?", "created_at": "2026-12-06T10:00:00Z", "path": "a.go",
         "commit_id": "h2", "original_commit_id": "h1", "side": "RIGHT", "line": 44, "start_line": 42,
         "original_line": 40, "original_start_line": 38},
        {"id": 20, "user": user("dev-2"), "body": "Old host", "created_at": "2026-12-06T11:00:00Z", "path": "b.go",
         "commit_id": "h2", "side": "RIGHT", "line": 3}
    ]));
    let threads = p.threads(&repo(), 12).expect("threads");
    let origin = threads[0].origin.as_ref().expect("origin");
    assert_eq!(
        (origin.commit.as_str(), origin.path.as_str(), origin.start_line, origin.end_line),
        ("h1", "a.go", Some(38), Some(40))
    );
    let now = threads[0].anchor.as_ref().expect("anchor");
    assert_eq!((now.commit.as_str(), now.start_line, now.end_line), ("h2", Some(42), Some(44)));
    assert_eq!(threads[1].origin, None, "a host that does not say has no origin");
}
