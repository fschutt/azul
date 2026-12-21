use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::drain::{DrainContext, DrainOptions};
use crate::github::GithubProvider;
use crate::hasher::CryptoHasher;
use crate::migrate::copy;
use crate::offline::OfflineProvider;
use crate::standin::{GitlabStandIn, StandIn, GITLAB_HOST};
use crate::store::ShardStore;
use crate::testkit::MemRepo;
use crate::time::parse_iso8601_ms;
use crate::transport::ApiRoot;

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

fn standin() -> Arc<GitlabStandIn> {
    Arc::new(GitlabStandIn::payments_api(now()))
}

fn gitlab_on(stand: &Arc<GitlabStandIn>) -> GitlabProvider {
    let root = ApiRoot::gitlab(GITLAB_HOST).expect("host");
    GitlabProvider::new(Session::new(Box::new(stand.clone()), root), GITLAB_HOST)
}

fn gitlab() -> GitlabProvider {
    gitlab_on(&standin())
}

fn github() -> GithubProvider {
    GithubProvider::new(
        Session::new(
            Box::new(Arc::new(StandIn::payments_api(now()))),
            ApiRoot::github_com(),
        ),
        "github.com",
    )
}

fn all_items<P: Provider>(p: &mut P, kind: ItemKind, filter: &ItemFilter) -> Vec<Item> {
    let mut out = Vec::new();
    for page in 1..=10 {
        let got = p.items(&repo(), kind, filter, page).expect("page");
        out.extend(got.items);
        if !got.has_next {
            break;
        }
    }
    out.sort_by_key(|i| i.number);
    out
}

fn state(state: StateFilter) -> ItemFilter {
    ItemFilter {
        state,
        ..ItemFilter::default()
    }
}

fn numbers(items: &[Item]) -> Vec<u64> {
    items.iter().map(|i| i.number).collect()
}

fn label_names(item: &Item) -> Vec<String> {
    let mut n: Vec<String> = item.labels.iter().map(|l| l.name.clone()).collect();
    n.sort();
    n
}

fn logins(users: &[User]) -> Vec<String> {
    let mut n: Vec<String> = users.iter().map(|u| u.login.clone()).collect();
    n.sort();
    n
}

// ---------------------------------------------------------------- the mapping on shapes

#[test]
fn a_user_is_the_username_and_a_token_user_is_a_bot() {
    let user = user_from(
        &json!({"id": 7, "username": "mia-k", "name": "Mia K", "avatar_url": "https://a/7"}),
    )
    .expect("user");
    assert_eq!(user.login, "mia-k");
    assert_eq!(user.id.as_deref(), Some("7"));
    assert_eq!(user.name.as_deref(), Some("Mia K"));
    assert!(!user.bot);
    let bot = user_from(&json!({"id": 8, "username": "project_42_bot_abc123"})).expect("bot");
    assert!(bot.bot);
    let group_bot = user_from(&json!({"id": 9, "username": "group_5_bot_x"})).expect("bot");
    assert!(group_bot.bot);
    let flagged = user_from(&json!({"id": 10, "username": "helper", "bot": true})).expect("bot");
    assert!(flagged.bot);
    assert!(user_from(&json!(null)).is_none(), "a deleted user");
    assert!(user_from(&json!({"id": 1})).is_none());
}

#[test]
fn a_label_is_a_name_or_a_record_with_a_colour() {
    let plain = label_from(&json!("bug")).expect("label");
    assert_eq!(plain.name, "bug");
    assert_eq!(plain.color, None);
    let full = label_from(&json!({"name": "k8s", "color": "#326ce5", "description": "Kubernetes"}))
        .expect("label");
    assert_eq!(full.color.as_deref(), Some("326ce5"), "no # in front");
    assert_eq!(full.description.as_deref(), Some("Kubernetes"));
    assert!(label_from(&json!("")).is_none());
    assert!(label_from(&json!(5)).is_none());
}

#[test]
fn the_entries_of_a_folder_are_trees_blobs_links_and_submodules() {
    let entry = |kind: &str, mode: &str| {
        tree_entry_from(
            &json!({"id": "abc", "name": "x", "path": "d/x", "type": kind, "mode": mode}),
        )
    };
    assert_eq!(entry("tree", "040000").map(|e| e.kind), Some(TreeKind::Dir));
    assert_eq!(
        entry("blob", "100644").map(|e| e.kind),
        Some(TreeKind::File)
    );
    assert_eq!(
        entry("blob", "120000").map(|e| e.kind),
        Some(TreeKind::Symlink)
    );
    assert_eq!(
        entry("commit", "160000").map(|e| e.kind),
        Some(TreeKind::Submodule)
    );
    assert!(entry("other", "0").is_none());
    assert_eq!(
        entry("blob", "100644").map(|e| e.size),
        Some(None),
        "a listing has no sizes"
    );
}

#[test]
fn every_status_of_gitlab_has_a_state() {
    for (status, want) in [
        ("created", CheckState::Queued),
        ("pending", CheckState::Queued),
        ("waiting_for_resource", CheckState::Queued),
        ("preparing", CheckState::Queued),
        ("scheduled", CheckState::Queued),
        ("running", CheckState::InProgress),
        ("canceling", CheckState::InProgress),
        ("success", CheckState::Success),
        ("failed", CheckState::Failure),
        ("canceled", CheckState::Cancelled),
        ("skipped", CheckState::Skipped),
        ("manual", CheckState::ActionRequired),
        ("something new", CheckState::Neutral),
    ] {
        assert_eq!(check_state(status), want, "{status}");
    }
}

#[test]
fn the_merge_state_reads_the_detailed_status_then_the_old_one() {
    let of = |v: serde_json::Value| merge_state(&v);
    assert_eq!(
        of(json!({"detailed_merge_status": "mergeable"})),
        MergeState::Clean
    );
    assert_eq!(
        of(json!({"detailed_merge_status": "conflict"})),
        MergeState::Conflicts
    );
    assert_eq!(
        of(json!({"detailed_merge_status": "need_rebase"})),
        MergeState::Behind
    );
    assert_eq!(
        of(json!({"detailed_merge_status": "ci_must_pass"})),
        MergeState::ChecksFailing
    );
    assert_eq!(
        of(json!({"detailed_merge_status": "not_approved"})),
        MergeState::Blocked
    );
    assert_eq!(
        of(json!({"detailed_merge_status": "requested_changes"})),
        MergeState::Blocked
    );
    assert_eq!(
        of(json!({"detailed_merge_status": "checking"})),
        MergeState::Unknown
    );
    assert_eq!(
        of(json!({"draft": true, "detailed_merge_status": "mergeable"})),
        MergeState::Draft
    );
    assert_eq!(
        of(json!({"merge_status": "can_be_merged"})),
        MergeState::Clean
    );
    assert_eq!(
        of(json!({"merge_status": "cannot_be_merged"})),
        MergeState::Conflicts
    );
    assert_eq!(of(json!({})), MergeState::Unknown);
}

#[test]
fn the_count_of_changed_files_is_text_and_may_be_a_thousand_and_more() {
    assert_eq!(changed_files_of(&json!({"changes_count": "5"})), Some(5));
    assert_eq!(
        changed_files_of(&json!({"changes_count": "1000+"})),
        Some(1000)
    );
    assert_eq!(changed_files_of(&json!({"changes_count": 7})), Some(7));
    assert_eq!(changed_files_of(&json!({"changes_count": null})), None);
    assert_eq!(changed_files_of(&json!({})), None);
}

#[test]
fn a_position_is_a_new_line_or_a_removed_one() {
    let new = anchor_from(&json!({
        "head_sha": "h", "old_path": "a.go", "new_path": "a.go", "old_line": null, "new_line": 47,
        "line_range": {"start": {"new_line": 45, "old_line": null}, "end": {"new_line": 47, "old_line": null}},
    }))
    .expect("anchor");
    assert_eq!(
        (new.side, new.start_line, new.end_line),
        (Side::New, Some(45), Some(47))
    );
    assert_eq!(new.commit, "h");
    let old = anchor_from(&json!({"head_sha": "h", "old_path": "a.go", "new_path": "a.go", "old_line": 12, "new_line": null}))
        .expect("anchor");
    assert_eq!(
        (old.side, old.start_line, old.end_line),
        (Side::Old, Some(12), Some(12))
    );
    assert!(anchor_from(&json!({"head_sha": "h"})).is_none(), "no path");
}

#[test]
fn a_diff_entry_counts_its_lines_and_names_a_rename() {
    let mut notes = Notes::default();
    let edited = changed_file_from(
        &json!({"old_path": "a.go", "new_path": "a.go", "diff": "@@ -1,2 +1,3 @@\n-old\n+new\n+newer\n same\n"}),
        &mut notes,
    )
    .expect("file");
    assert_eq!((edited.additions, edited.deletions), (2, 1));
    assert_eq!(edited.status, FileStatus::Modified);
    assert_eq!(edited.old_path, None);
    let moved = changed_file_from(
        &json!({"old_path": "docs/old.md", "new_path": "docs/new.md", "renamed_file": true, "diff": ""}),
        &mut notes,
    )
    .expect("file");
    assert_eq!(moved.status, FileStatus::Renamed);
    assert_eq!(moved.old_path.as_deref(), Some("docs/old.md"));
    assert_eq!(moved.patch, None, "a pure rename has no hunks");
    let added = changed_file_from(
        &json!({"old_path": "n", "new_path": "n", "new_file": true, "diff": "@@ -0,0 +1 @@\n+x\n"}),
        &mut notes,
    )
    .expect("file");
    assert_eq!(added.status, FileStatus::Added);
    let removed = changed_file_from(&json!({"old_path": "n", "new_path": "n", "deleted_file": true, "diff": "@@ -1 +0,0 @@\n-x\n"}), &mut notes)
        .expect("file");
    assert_eq!(removed.status, FileStatus::Removed);
    let big = changed_file_from(
        &json!({"old_path": "n", "new_path": "n", "too_large": true, "diff": ""}),
        &mut notes,
    )
    .expect("file");
    assert_eq!(big.patch, None);
}

#[test]
fn a_trace_loses_its_colours_and_its_sections_become_groups() {
    let raw = "\u{1b}[0KRunning with gitlab-runner\u{1b}[0;m\n\
        section_start:1733745848:prepare_executor\r\u{1b}[0K\u{1b}[36;1mPreparing the executor\u{1b}[0;m\n\
        Using Docker\n\
        section_end:1733745849:prepare_executor\r\u{1b}[0K\n\
        section_start:1733745850:step_script[collapsed=true]\r\u{1b}[0K\n\
        $ go test\n\
        section_end:1733745856:step_script\r\u{1b}[0K\n\
        \u{1b}[32;1mJob succeeded\u{1b}[0;m\n";
    let clean = clean_trace(raw);
    assert!(!clean.contains('\u{1b}'), "{clean:?}");
    assert!(!clean.contains("section_"), "{clean:?}");
    assert!(!clean.contains('\r'), "{clean:?}");
    let lines: Vec<&str> = clean.lines().collect();
    assert_eq!(lines.first().copied(), Some("Running with gitlab-runner"));
    assert!(
        lines.contains(&"##[group]Preparing the executor"),
        "{lines:?}"
    );
    assert!(lines.contains(&"Using Docker"));
    assert!(
        lines.contains(&"##[group]step_script"),
        "a section without a title keeps its name"
    );
    assert_eq!(lines.iter().filter(|l| **l == "##[endgroup]").count(), 2);
    assert_eq!(lines.last().copied(), Some("Job succeeded"));
}

#[test]
fn a_progress_line_keeps_what_it_was_rewritten_to() {
    assert_eq!(clean_trace("10%\r50%\r100%\n"), "100%\n");
    assert_eq!(clean_trace("plain\n"), "plain\n");
    assert_eq!(clean_trace(""), "");
}

// ---------------------------------------------------------------- the repository

#[test]
fn the_project_is_the_repository_page() {
    let mut p = gitlab();
    let repo = p.repo(&repo()).expect("project");
    assert_eq!(
        (repo.owner.as_str(), repo.name.as_str()),
        ("acme", "payments-api")
    );
    assert_eq!(repo.host, GITLAB_HOST);
    assert!(repo.private);
    assert!(!repo.archived && !repo.fork);
    assert_eq!(repo.default_branch, "main");
    assert_eq!(repo.stars, 318);
    assert_eq!(repo.topics, vec!["go", "k8s", "helm"]);
    assert_eq!(repo.license.as_deref(), Some("Apache License 2.0"));
    assert_eq!(repo.language, None, "a project record names no language");
    assert!(
        repo.clone_https.ends_with("acme/payments-api.git"),
        "{}",
        repo.clone_https
    );
    assert!(repo.clone_ssh.starts_with("git@"));
    assert!(repo.permissions.push && repo.permissions.pull && !repo.permissions.admin);
    assert!(repo.updated_at.is_some());
}

#[test]
fn branches_and_tags_come_with_their_commits() {
    let mut p = gitlab();
    let refs = p.refs(&repo()).expect("refs");
    let mut theirs = github().refs(&repo()).expect("refs");
    let mut ours = refs.clone();
    ours.sort_by(|a, b| (a.kind as u8, &a.name).cmp(&(b.kind as u8, &b.name)));
    theirs.sort_by(|a, b| (a.kind as u8, &a.name).cmp(&(b.kind as u8, &b.name)));
    assert_eq!(
        ours.iter()
            .map(|r| (r.name.clone(), r.kind, r.protected))
            .collect::<Vec<_>>(),
        theirs
            .iter()
            .map(|r| (r.name.clone(), r.kind, r.protected))
            .collect::<Vec<_>>()
    );
    let protected = refs
        .iter()
        .find(|r| r.name == "release/1.14")
        .expect("branch");
    assert!(protected.protected);
    assert_eq!(protected.sha.len(), 40);
}

#[test]
fn folders_and_files_read_as_on_github() {
    let mut p = gitlab();
    let mut g = github();
    for path in ["", "cmd", "internal", "deploy/helm"] {
        let mut ours: Vec<(String, TreeKind)> = p
            .tree(&repo(), "main", path)
            .expect("tree")
            .into_iter()
            .map(|e| (e.path, e.kind))
            .collect();
        let mut theirs: Vec<(String, TreeKind)> = g
            .tree(&repo(), "main", path)
            .expect("tree")
            .into_iter()
            .map(|e| (e.path, e.kind))
            .collect();
        ours.sort_by(|a, b| a.0.cmp(&b.0));
        theirs.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(ours, theirs, "{path:?}");
    }
    let file = p.file(&repo(), "main", "internal/retry.go").expect("file");
    assert_eq!(
        file.bytes,
        g.file(&repo(), "main", "internal/retry.go")
            .expect("file")
            .bytes
    );
    assert!(!file.truncated);
    assert!(matches!(
        p.file(&repo(), "main", "no/such/file.go"),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        p.tree(&repo(), "main", "no/such/dir"),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        p.tree(&repo(), "no-such-branch", ""),
        Err(ForgeError::NotFound)
    ));
}

#[test]
fn the_file_path_is_one_encoded_segment_and_so_is_the_project() {
    let stand = standin();
    let mut p = gitlab_on(&stand);
    p.file(&repo(), "main", "internal/retry.go").expect("file");
    p.repo(&RepoPath::new("acme", "payments-api"))
        .expect("project");
    let asked = stand.asked();
    assert!(
        asked.iter().any(|a| a.starts_with(
            "projects/acme%2Fpayments-api/repository/files/internal%2Fretry.go/raw?ref=main"
        )),
        "{asked:?}"
    );
    // A project in a group inside a group is one segment too.
    let deep = RepoPath::new("group/sub", "proj");
    assert!(matches!(p.repo(&deep), Err(ForgeError::NotFound)));
    assert!(
        stand
            .asked()
            .iter()
            .any(|a| a == "projects/group%2Fsub%2Fproj"),
        "{:?}",
        stand.asked()
    );
}

#[test]
fn the_languages_are_shares_in_hundredths_of_a_percent() {
    let mut p = gitlab();
    let list = p.languages(&repo()).expect("languages");
    assert_eq!(
        list,
        vec![
            (String::from("Go"), 8200),
            (String::from("Dockerfile"), 1100),
            (String::from("Makefile"), 700)
        ]
    );
    let mut g = github();
    let theirs = g.languages(&repo()).expect("languages");
    let share = |list: &[(String, u64)]| -> Vec<(String, u64)> {
        let total: u64 = list.iter().map(|(_, n)| n).sum();
        list.iter()
            .map(|(k, n)| (k.clone(), n * 10_000 / total))
            .collect()
    };
    assert_eq!(share(&list), share(&theirs), "the same shares");
}

#[test]
fn releases_list_their_files() {
    let mut p = gitlab();
    let page = p.releases(&repo(), 1).expect("releases");
    let theirs = github().releases(&repo(), 1).expect("releases");
    assert_eq!(
        page.items.iter().map(|r| r.tag.clone()).collect::<Vec<_>>(),
        theirs
            .items
            .iter()
            .map(|r| r.tag.clone())
            .collect::<Vec<_>>()
    );
    let first = page.items.first().expect("a release");
    assert_eq!(first.body, "Release notes for v1.14.2.");
    assert_eq!(
        first
            .assets
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>(),
        vec!["payments-api_linux_amd64.tar.gz", "checksums.txt"]
    );
    assert!(first.assets.iter().all(|a| !a.url.is_empty()));
    assert!(first.published_at.is_some());
}

#[test]
fn commits_read_as_on_github_and_the_count_is_unknown() {
    let mut p = gitlab();
    let mut g = github();
    let ours = p.commits(&repo(), "main", None, 1).expect("commits");
    let theirs = g.commits(&repo(), "main", None, 1).expect("commits");
    let key = |c: &Commit| {
        (
            c.sha.clone(),
            c.message.trim_end().to_string(),
            c.author_name.clone(),
            c.committed_at,
            c.parents.clone(),
        )
    };
    assert_eq!(
        ours.items.iter().map(key).collect::<Vec<_>>(),
        theirs.items.iter().map(key).collect::<Vec<_>>()
    );
    assert!(
        ours.items.iter().all(|c| c.author.is_none()),
        "GitLab names no account"
    );
    let on_path = p
        .commits(&repo(), "main", Some("go.mod"), 1)
        .expect("commits");
    let theirs = g
        .commits(&repo(), "main", Some("go.mod"), 1)
        .expect("commits");
    assert_eq!(
        on_path
            .items
            .iter()
            .map(|c| c.sha.clone())
            .collect::<Vec<_>>(),
        theirs
            .items
            .iter()
            .map(|c| c.sha.clone())
            .collect::<Vec<_>>()
    );
    assert!(matches!(
        p.commits(&repo(), "no-such-branch", None, 1),
        Err(ForgeError::NotFound)
    ));
    assert_eq!(
        p.commit_count(&repo(), "main").expect("count"),
        None,
        "GitLab sends no total"
    );
    assert!(g.commit_count(&repo(), "main").expect("count").is_some());
}

#[test]
fn a_commit_has_its_files_with_counted_lines() {
    let mut p = gitlab();
    let mut g = github();
    let sha = "1c88d0a";
    let ours = p.commit(&repo(), sha).expect("commit");
    let theirs = g.commit(&repo(), sha).expect("commit");
    assert_eq!(ours.commit.sha, theirs.commit.sha);
    assert!(!ours.files_cut);
    let key = |f: &ChangedFile| {
        (
            f.path.clone(),
            f.status,
            f.additions,
            f.deletions,
            f.patch.clone(),
        )
    };
    assert_eq!(
        ours.files.iter().map(key).collect::<Vec<_>>(),
        theirs.files.iter().map(key).collect::<Vec<_>>()
    );
    assert!(matches!(
        p.commit(&repo(), "0000000"),
        Err(ForgeError::NotFound)
    ));
}

// ---------------------------------------------------------------- issues and merge requests

#[test]
fn the_lists_hold_the_same_items_as_github_with_gitlab_references() {
    let mut p = gitlab();
    let mut g = github();
    for kind in [ItemKind::Issue, ItemKind::Change] {
        let ours = all_items(&mut p, kind, &state(StateFilter::All));
        let theirs = all_items(&mut g, kind, &state(StateFilter::All));
        assert_eq!(numbers(&ours), numbers(&theirs), "{kind:?}");
        for (o, t) in ours.iter().zip(&theirs) {
            let at = format!("{kind:?} {}", t.number);
            assert_eq!(o.kind, t.kind, "{at}");
            assert_eq!(o.title, t.title, "{at}");
            assert_eq!(o.body, t.body, "{at}");
            assert_eq!(o.state, t.state, "{at}");
            assert_eq!(o.comment_count, t.comment_count, "{at}");
            assert_eq!(label_names(o), label_names(t), "{at}");
            assert_eq!(logins(&o.assignees), logins(&t.assignees), "{at}");
            assert_eq!(
                o.author.as_ref().map(|a| a.login.clone()),
                t.author.as_ref().map(|a| a.login.clone()),
                "{at}"
            );
            assert_eq!(
                o.milestone.as_ref().map(|m| m.title.clone()),
                t.milestone.as_ref().map(|m| m.title.clone()),
                "{at}"
            );
            assert_eq!(o.created_at, t.created_at, "{at}");
            let mark = if kind == ItemKind::Change { '!' } else { '#' };
            assert_eq!(o.display_ref, format!("{mark}{}", o.number), "{at}");
            assert!(o.url.contains(GITLAB_HOST), "{}", o.url);
        }
    }
}

#[test]
fn the_labels_of_a_list_have_their_colours() {
    let mut p = gitlab();
    let issues = all_items(&mut p, ItemKind::Issue, &state(StateFilter::All));
    let bug = issues
        .iter()
        .flat_map(|i| i.labels.iter())
        .find(|l| l.name == "bug")
        .expect("a bug label");
    assert_eq!(bug.color.as_deref(), Some("d9534f"));
    assert_eq!(bug.description.as_deref(), Some("Something is not working"));
}

#[test]
fn closed_merge_requests_hold_the_merged_ones() {
    let mut p = gitlab();
    let closed = all_items(&mut p, ItemKind::Change, &state(StateFilter::Closed));
    assert_eq!(numbers(&closed), vec![410, 415, 420]);
    assert_eq!(
        closed
            .iter()
            .filter(|i| i.state == ItemState::Merged)
            .count(),
        2
    );
    let open = all_items(&mut p, ItemKind::Change, &state(StateFilter::Open));
    assert_eq!(numbers(&open), vec![427, 428, 430, 431]);
    let issues = all_items(&mut p, ItemKind::Issue, &state(StateFilter::Closed));
    assert_eq!(numbers(&issues), vec![360, 372, 380]);
}

#[test]
fn the_closed_list_is_in_the_order_asked() {
    let mut p = gitlab();
    let newest_first = p
        .items(&repo(), ItemKind::Change, &state(StateFilter::Closed), 1)
        .expect("page");
    let mut oldest_first = state(StateFilter::Closed);
    oldest_first.ascending = true;
    let reversed = p
        .items(&repo(), ItemKind::Change, &oldest_first, 1)
        .expect("page");
    let a: Vec<u64> = newest_first.items.iter().map(|i| i.number).collect();
    let mut b: Vec<u64> = reversed.items.iter().map(|i| i.number).collect();
    b.reverse();
    assert_eq!(a, b);
    assert!(newest_first
        .items
        .windows(2)
        .all(|w| w[0].created_at >= w[1].created_at));
}

#[test]
fn the_filters_reach_the_host() {
    let stand = standin();
    let mut p = gitlab_on(&stand);
    let filter = ItemFilter {
        labels: vec![String::from("bug"), String::from("k8s")],
        assignee: Some(String::from("lena-w")),
        author: Some(String::from("lena-w")),
        ..ItemFilter::default()
    };
    let got = p.items(&repo(), ItemKind::Issue, &filter, 1).expect("page");
    assert_eq!(numbers(&got.items), vec![391]);
    let asked = stand.asked();
    let request = asked.last().expect("a request");
    for part in [
        "state=opened",
        "labels=bug,k8s",
        "assignee_username=lena-w",
        "author_username=lena-w",
        "order_by=updated_at",
        "sort=desc",
        "with_labels_details=true",
    ] {
        assert!(request.contains(part), "{part} in {request}");
    }
    let by_comments = ItemFilter {
        sort: SortBy::Comments,
        ..ItemFilter::default()
    };
    p.items(&repo(), ItemKind::Issue, &by_comments, 1)
        .expect("page");
    assert!(
        stand
            .asked()
            .last()
            .is_some_and(|r| r.contains("order_by=updated_at")),
        "GitLab cannot sort by comments"
    );
}

#[test]
fn a_page_says_whether_another_follows() {
    let mut p = gitlab();
    let page = p
        .items(&repo(), ItemKind::Issue, &state(StateFilter::All), 1)
        .expect("page");
    assert_eq!(page.items.len(), 10);
    assert!(!page.has_next);
    let past = p
        .items(&repo(), ItemKind::Issue, &state(StateFilter::All), 2)
        .expect("page");
    assert!(past.items.is_empty());
}

#[test]
fn a_merge_request_has_its_branches_its_state_and_its_approvals() {
    let mut p = gitlab();
    let item = p
        .item(&repo(), ItemKind::Change, 431)
        .expect("merge request");
    assert_eq!(item.display_ref, "!431");
    let change = item.change.as_ref().expect("change data");
    assert_eq!(change.head.name, "tom-r/backoff");
    assert_eq!(change.head.sha.len(), 40);
    assert_eq!(change.base.name, "main");
    assert_eq!(change.base.sha.len(), 40);
    assert_eq!(change.head.repo, None, "the same project");
    assert!(!change.draft);
    assert_eq!(change.merge_state, MergeState::Clean);
    assert_eq!(change.mergeable, Some(true));
    assert_eq!(change.changed_files, Some(5));
    assert_eq!(
        (change.additions, change.deletions, change.commits),
        (None, None, None)
    );
    assert_eq!(change.approvals.count, 1);
    assert_eq!(change.approvals.required, Some(1));
    assert_eq!(logins(&change.approvals.by), vec![String::from("lena-w")]);

    let states = |number: u64, p: &mut GitlabProvider| -> (bool, MergeState, ItemState) {
        let item = p
            .item(&repo(), ItemKind::Change, number)
            .expect("merge request");
        let change = item.change.expect("change data");
        (change.draft, change.merge_state, item.state)
    };
    assert_eq!(
        states(430, &mut p),
        (true, MergeState::Draft, ItemState::Open)
    );
    assert_eq!(
        states(427, &mut p),
        (false, MergeState::Behind, ItemState::Open)
    );
    assert_eq!(
        states(428, &mut p),
        (false, MergeState::ChecksFailing, ItemState::Open)
    );
    assert_eq!(
        states(410, &mut p),
        (false, MergeState::Conflicts, ItemState::Closed)
    );
    assert_eq!(states(420, &mut p).2, ItemState::Merged);
    let merged = p.item(&repo(), ItemKind::Change, 420).expect("merged");
    assert!(merged.closed_at.is_some());
    assert!(merged
        .change
        .as_ref()
        .and_then(|c| c.merged_by.as_ref())
        .is_some());
}

#[test]
fn an_issue_is_no_merge_request_and_the_other_way_round() {
    let mut p = gitlab();
    let issue = p.item(&repo(), ItemKind::Issue, 412).expect("issue");
    assert_eq!(issue.display_ref, "#412");
    assert!(issue.change.is_none());
    assert_eq!(issue.comment_count, 6);
    assert!(matches!(
        p.item(&repo(), ItemKind::Change, 412),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        p.item(&repo(), ItemKind::Issue, 431),
        Err(ForgeError::NotFound)
    ));
    assert!(matches!(
        p.item(&repo(), ItemKind::Issue, 9_999),
        Err(ForgeError::NotFound)
    ));
}

#[test]
fn the_conversation_leaves_out_system_notes_and_notes_on_code() {
    let mut p = gitlab();
    let mut g = github();
    for (kind, number) in [
        (ItemKind::Issue, 412),
        (ItemKind::Issue, 409),
        (ItemKind::Change, 431),
    ] {
        let ours = p.comments(&repo(), kind, number, 1).expect("comments");
        let theirs = g
            .comments(&repo(), ItemKind::Issue, number, 1)
            .expect("comments");
        let key = |c: &Comment| {
            (
                c.body.clone(),
                c.author.as_ref().map(|a| a.login.clone()),
                c.created_at,
            )
        };
        assert_eq!(
            ours.items.iter().map(key).collect::<Vec<_>>(),
            theirs.items.iter().map(key).collect::<Vec<_>>(),
            "{number}"
        );
        assert!(!ours.has_next);
    }
    let none = p
        .comments(&repo(), ItemKind::Change, 430, 1)
        .expect("comments");
    assert!(none.items.is_empty());
    assert!(matches!(
        p.comments(&repo(), ItemKind::Issue, 9_999, 1),
        Err(ForgeError::NotFound)
    ));
}

#[test]
fn an_approval_is_a_review_with_its_time_and_its_record() {
    let mut p = gitlab();
    let reviews = p.reviews(&repo(), 431).expect("reviews");
    assert_eq!(reviews.len(), 1);
    let review = reviews.first().expect("one review");
    assert_eq!(review.state, ReviewState::Approved);
    assert_eq!(
        review.author.as_ref().map(|a| a.login.as_str()),
        Some("lena-w")
    );
    assert!(review.submitted_at.is_some());
    assert!(
        review.extra.contains_key("gitlab_approval"),
        "the original record is kept"
    );
    assert!(p.reviews(&repo(), 430).expect("reviews").is_empty());
}

#[test]
fn a_reviewer_who_asked_for_changes_is_a_review_when_the_host_says_so() {
    let asked = requested_changes_from(
        &json!({"id": 5, "username": "ana-p", "state": "requested_changes"}),
    )
    .expect("review");
    assert_eq!(asked.state, ReviewState::ChangesRequested);
    assert_eq!(
        asked.author.as_ref().map(|a| a.login.as_str()),
        Some("ana-p")
    );
    assert!(asked.extra.contains_key("gitlab_reviewer"));
    assert!(
        requested_changes_from(&json!({"id": 5, "username": "ana-p", "state": "unreviewed"}))
            .is_none()
    );
    assert!(requested_changes_from(&json!({"id": 5, "username": "ana-p"})).is_none());
}

#[test]
fn the_threads_are_the_discussions_on_code() {
    let mut p = gitlab();
    let threads = p.threads(&repo(), 431).expect("threads");
    assert_eq!(
        threads.len(),
        2,
        "the two comments of the conversation are no threads"
    );
    let cap = threads
        .iter()
        .find(|t| {
            t.comments
                .first()
                .is_some_and(|c| c.body.contains("cap be configurable"))
        })
        .expect("the thread of the cap");
    assert_eq!(cap.comments.len(), 2);
    assert!(cap
        .comments
        .get(1)
        .is_some_and(|c| c.body.starts_with("A constant for now")));
    assert_eq!(cap.resolved, Some(false));
    assert_eq!(cap.outdated, None, "GitLab does not say");
    let anchor = cap.anchor.as_ref().expect("anchor");
    assert_eq!(anchor.path, "internal/client.go");
    assert_eq!(anchor.side, Side::New);
    assert_eq!((anchor.start_line, anchor.end_line), (Some(47), Some(47)));
    assert_eq!(anchor.commit.len(), 40);
    let other = threads
        .iter()
        .find(|t| {
            t.comments
                .first()
                .is_some_and(|c| c.body.contains("early return"))
        })
        .expect("the other thread");
    assert_eq!(other.resolved, Some(true));

    let theirs = github().threads(&repo(), 431).expect("threads");
    let key = |t: &Thread| {
        let mut bodies: Vec<String> = t.comments.iter().map(|c| c.body.clone()).collect();
        bodies.sort();
        (
            bodies,
            t.anchor.as_ref().map(|a| (a.path.clone(), a.end_line)),
        )
    };
    let mut a: Vec<_> = threads.iter().map(key).collect();
    let mut b: Vec<_> = theirs.iter().map(key).collect();
    a.sort();
    b.sort();
    assert_eq!(a, b);
    assert!(p.threads(&repo(), 430).expect("threads").is_empty());
}

#[test]
fn the_commits_of_a_merge_request_are_oldest_first() {
    let mut p = gitlab();
    let ours = p.change_commits(&repo(), 431, 1).expect("commits");
    let theirs = github().change_commits(&repo(), 431, 1).expect("commits");
    assert_eq!(
        ours.items.iter().map(|c| c.sha.clone()).collect::<Vec<_>>(),
        theirs
            .items
            .iter()
            .map(|c| c.sha.clone())
            .collect::<Vec<_>>()
    );
    assert_eq!(ours.items.len(), 3);
    assert!(!ours.has_next);
    assert!(p
        .change_commits(&repo(), 431, 2)
        .expect("commits")
        .items
        .is_empty());
    assert!(p
        .change_commits(&repo(), 430, 1)
        .expect("commits")
        .items
        .is_empty());
}

#[test]
fn the_files_of_a_merge_request_read_as_on_github() {
    let mut p = gitlab();
    let ours = p.change_files(&repo(), 431, 1).expect("files");
    let theirs = github().change_files(&repo(), 431, 1).expect("files");
    let key = |f: &ChangedFile| {
        (
            f.path.clone(),
            f.old_path.clone(),
            f.status,
            f.patch.clone(),
        )
    };
    assert_eq!(
        ours.items.iter().map(key).collect::<Vec<_>>(),
        theirs.items.iter().map(key).collect::<Vec<_>>()
    );
    let first = ours.items.first().expect("a file");
    assert_eq!(
        (first.additions, first.deletions),
        (4, 1),
        "counted from the hunks"
    );
    assert!(!ours.has_next);
}

// ---------------------------------------------------------------- checks, pipelines, jobs

#[test]
fn the_statuses_of_a_commit_are_its_checks() {
    let mut p = gitlab();
    let mut g = github();
    for sha in ["a3f9c1d", "b7a2e90", "1c88d0a"] {
        let ours = p.checks(&repo(), sha).expect("checks");
        let theirs = g.checks(&repo(), sha).expect("checks");
        assert_eq!(
            ours.iter()
                .map(|c| (c.name.clone(), c.state))
                .collect::<Vec<_>>(),
            theirs
                .iter()
                .map(|c| (c.name.clone(), c.state))
                .collect::<Vec<_>>(),
            "{sha}"
        );
    }
    let failing = p.checks(&repo(), "a3f9c1d").expect("checks");
    assert_eq!(
        failing
            .iter()
            .filter(|c| c.state == CheckState::Failure)
            .count(),
        1
    );
    let bad = failing
        .iter()
        .find(|c| c.state == CheckState::Failure)
        .expect("a failure");
    assert_eq!(
        bad.summary.as_deref(),
        Some("FAIL acme/payments-api/internal/ledger")
    );
    assert!(bad.url.is_some() && bad.completed_at.is_some());
    let running = p.checks(&repo(), "b7a2e90").expect("checks");
    assert!(running
        .iter()
        .any(|c| c.state == CheckState::InProgress && c.completed_at.is_none()));
    assert!(matches!(
        p.checks(&repo(), "ffffff0"),
        Err(ForgeError::NotFound)
    ));
}

#[test]
fn pipelines_are_runs_with_a_name_a_branch_and_a_state() {
    let mut p = gitlab();
    let ours = p.runs(&repo(), None, 1).expect("runs");
    let theirs = github().runs(&repo(), None, 1).expect("runs");
    let key = |r: &Run| {
        (
            r.id.clone(),
            r.name.clone(),
            r.number,
            r.state,
            r.branch.clone(),
            r.sha.clone(),
            r.event.clone(),
        )
    };
    assert_eq!(
        ours.items.iter().map(key).collect::<Vec<_>>(),
        theirs.items.iter().map(key).collect::<Vec<_>>()
    );
    assert!(ours.items.iter().all(|r| r.kind == RunKind::Pipeline));
    assert!(
        ours.items.iter().all(|r| r.stages.is_empty()),
        "the jobs come with the run's page"
    );
    let none = p.runs(&repo(), Some("no-branch"), 1).expect("runs");
    assert!(none.items.is_empty());
    let main = p.runs(&repo(), Some("main"), 1).expect("runs");
    assert_eq!(main.items.len(), ours.items.len());
}

#[test]
fn the_jobs_of_a_pipeline_have_stages_and_no_steps() {
    let mut p = gitlab();
    let jobs = p.run_jobs(&repo(), "9893").expect("jobs");
    let theirs = github().run_jobs(&repo(), "9893").expect("jobs");
    assert_eq!(
        jobs.iter()
            .map(|j| (j.id.clone(), j.name.clone(), j.state))
            .collect::<Vec<_>>(),
        theirs
            .iter()
            .map(|j| (j.id.clone(), j.name.clone(), j.state))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        jobs.iter()
            .map(|j| j.stage.clone().unwrap_or_default())
            .collect::<Vec<_>>(),
        vec!["build", "test", "test", "lint", "scan"]
    );
    assert!(jobs.iter().all(|j| j.steps.is_empty()));
    assert!(jobs
        .iter()
        .all(|j| j.runner.as_deref() == Some("gitlab-runner-1")));
    assert!(jobs
        .iter()
        .all(|j| j.started_at.is_some() && j.url.is_some()));
    assert!(
        theirs.iter().all(|j| j.stage.is_none()),
        "GitHub has no stages"
    );
    assert!(matches!(
        p.run_jobs(&repo(), "abc"),
        Err(ForgeError::Limit(_))
    ));
    assert!(matches!(p.run_jobs(&repo(), ""), Err(ForgeError::Limit(_))));
    assert!(matches!(
        p.run_jobs(&repo(), "1"),
        Err(ForgeError::NotFound)
    ));
}

#[test]
fn a_job_log_is_clean_text_with_groups() {
    let mut p = gitlab();
    let log = p.job_log(&repo(), "98930").expect("log");
    assert!(!log.truncated);
    assert!(!log.text.contains('\u{1b}'), "{:?}", log.text);
    assert!(!log.text.contains("section_start"), "{:?}", log.text);
    assert!(log
        .text
        .contains("##[group]Preparing the \"docker\" executor"));
    assert!(log.text.contains("##[endgroup]"));
    assert!(log.text.contains("Job succeeded"));
    let failing = p.job_log(&repo(), "98931").expect("log");
    assert!(failing.text.contains("--- FAIL: TestClientBackoffCap"));
    assert!(failing.text.contains("ERROR: Job failed: exit code 1"));
    assert!(matches!(
        p.job_log(&repo(), "x1"),
        Err(ForgeError::Limit(_))
    ));
    assert!(matches!(p.job_log(&repo(), "1"), Err(ForgeError::NotFound)));
}

#[test]
fn the_rate_state_reads_the_gitlab_headers() {
    let mut p = gitlab();
    p.repo(&repo()).expect("project");
    let rate = p.rate();
    assert_eq!(rate.limit, Some(5000));
    assert_eq!(rate.remaining, Some(4811));
    assert!(rate.reset_at.is_some());
}

// ---------------------------------------------------------------- the copy of a GitLab project

#[test]
fn a_gitlab_project_is_copied_into_the_refs_and_read_back() {
    let stand = standin();
    let mut p = gitlab_on(&stand);
    let ctx = DrainContext::new(ForgeKind::Gitlab, GITLAB_HOST, repo());
    let mut store = ShardStore::new(MemRepo::new());
    let out = copy(
        &mut p,
        &ctx,
        &mut store,
        &CryptoHasher,
        &DrainOptions::default(),
        2_000,
    )
    .expect("copy");
    assert_eq!(out.failed(), 0);
    assert!(out.stopped().is_none());
    assert_eq!(out.items(), 17);

    let mut offline = OfflineProvider::load(&store, &CryptoHasher, &ctx).expect("load");
    assert_eq!(offline.counts(), (10, 7));
    let mut direct = gitlab_on(&stand);
    for kind in [ItemKind::Issue, ItemKind::Change] {
        let ours = all_items(&mut offline, kind, &state(StateFilter::All));
        let theirs = all_items(&mut direct, kind, &state(StateFilter::All));
        assert_eq!(numbers(&ours), numbers(&theirs), "{kind:?}");
        for (o, t) in ours.iter().zip(&theirs) {
            assert_eq!(
                o.display_ref, t.display_ref,
                "the copy shows ! for a merge request too"
            );
            assert_eq!(o.title, t.title);
            assert_eq!(o.state, t.state);
            assert_eq!(label_names(o), label_names(t));
        }
    }
    let reviews = offline.reviews(&repo(), 431).expect("reviews");
    assert_eq!(reviews.len(), 1);
    assert_eq!(
        reviews.first().map(|r| r.state),
        Some(ReviewState::Approved)
    );
    let threads = offline.threads(&repo(), 431).expect("threads");
    assert_eq!(threads.len(), 2);
    let cap = threads
        .iter()
        .find(|t| {
            t.comments
                .first()
                .is_some_and(|c| c.body.contains("cap be configurable"))
        })
        .expect("thread");
    assert_eq!(cap.resolved, Some(false));
    let other = threads
        .iter()
        .find(|t| {
            t.comments
                .first()
                .is_some_and(|c| c.body.contains("early return"))
        })
        .expect("thread");
    assert_eq!(other.resolved, Some(true), "the resolved state is kept");
    let comments = offline
        .comments(&repo(), ItemKind::Issue, 412, 1)
        .expect("comments");
    assert_eq!(comments.items.len(), 3);
}

#[test]
fn a_project_in_a_group_inside_a_group_keeps_its_state_under_one_ref() {
    // The stand-in has only acme/payments-api; the key is what is tried.
    let ctx = DrainContext::new(
        ForgeKind::Gitlab,
        GITLAB_HOST,
        RepoPath::new("group/sub", "proj"),
    );
    let key = crate::migrate::source_key(&ctx);
    assert_eq!(
        key.ref_name().expect("a ref"),
        "refs/azlin/sources/gitlab.example/group+sub/proj"
    );
}

/// A GitLab project with the number 42 that writes down what it is asked.
struct Asked(Arc<std::sync::Mutex<Vec<String>>>, crate::transport::TransportKind);

impl crate::transport::ApiTransport for Asked {
    fn kind(&self) -> crate::transport::TransportKind {
        self.1
    }
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        self.0.lock().expect("lock").push(request.path.clone());
        Ok(crate::testkit::api_reply(200, &[], "{\"id\": 42}"))
    }
}

#[test]
fn the_token_opens_files_of_this_project_only() {
    let secret = "0123456789abcdef0123456789abcdef";
    let api = format!("https://{GITLAB_HOST}/api/v4/projects");
    let ask = |url: &str, kind| -> Option<String> {
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let root = ApiRoot::gitlab(GITLAB_HOST).expect("host");
        let mut p = GitlabProvider::new(Session::new(Box::new(Asked(Arc::clone(&asked), kind)), root), GITLAB_HOST);
        p.api_file(&repo(), url, 0, 9)?.expect("an answer");
        let last = asked.lock().expect("lock").last().cloned();
        last
    };
    use crate::transport::TransportKind::{Cli, Http};
    for (url, path) in [
        (format!("/uploads/{secret}/a.png"), format!("projects/acme%2Fpayments-api/uploads/{secret}/a.png")),
        (format!("https://{GITLAB_HOST}/-/project/7/uploads/{secret}/a.png"), format!("projects/acme%2Fpayments-api/uploads/{secret}/a.png")),
        (format!("{api}/42/packages/generic/x/1.0/a.zip"), String::from("projects/42/packages/generic/x/1.0/a.zip")),
        (format!("{api}/acme%2Fpayments-api/releases/v1/downloads/a.zip"), String::from("projects/acme%2Fpayments-api/releases/v1/downloads/a.zip")),
    ] {
        assert_eq!(ask(&url, Http), Some(path), "{url}");
    }
    for url in [
        format!("{api}/43/packages/generic/x/1.0/a.zip"),
        format!("{api}/acme%2Fother/releases/v1/downloads/a.zip"),
        format!("{api}/42/repository/files/x/raw?ref=main"),
        format!("{api}/42/variables"),
        format!("{api}/42/releases/../../43/repository/files/x/raw"),
        format!("{api}/42/releases/.%2e/.%2e/43/repository/files/x/raw"),
        format!("{api}/42/releases/%2e./%2E%2E/43/repository/files/x/raw"),
        format!("{api}/42/releases/..%2f..%2f43/x"),
        format!("{api}/42/releases/a%5c..%5cx"),
        format!("https://{GITLAB_HOST}/api/v4/user"),
        String::from("https://evil.example/api/v4/projects/42/packages/generic/x/1.0/a.zip"),
        format!("/uploads/{secret}/../../user"),
    ] {
        assert_eq!(ask(&url, Http), None, "{url}");
    }
    // `glab` follows a redirect wherever it leads.
    assert_eq!(ask(&format!("{api}/42/releases/v1/downloads/a.zip"), Cli), None);
}
