use std::sync::Arc;

use azul_forge::{
    github::GithubProvider,
    http::Session,
    model::{Anchor, Comment, Side, User},
    standin::StandIn,
    time::parse_iso8601_ms,
    transport::ApiRoot,
};

use super::*;
use crate::l10n::in_english;

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn provider() -> GithubProvider {
    let standin = Arc::new(StandIn::payments_api(now()));
    GithubProvider::new(Session::new(Box::new(standin), ApiRoot::github_com()), "github.com")
}

fn repo() -> RepoPath {
    RepoPath::new("acme", "payments-api")
}

fn file(path: &str, status: FileStatus) -> ChangedFile {
    ChangedFile { path: path.to_string(), status, ..ChangedFile::default() }
}

fn thread(path: &str, side: Side, line: Option<u32>, outdated: Option<bool>) -> Thread {
    Thread {
        id: format!("{path}:{line:?}"),
        anchor: Some(Anchor { path: path.to_string(), side, end_line: line, start_line: line, ..Anchor::default() }),
        outdated,
        comments: vec![Comment { id: String::from("c"), author: Some(User { login: String::from("lena-w"), ..User::default() }), ..Comment::default() }],
        ..Thread::default()
    }
}

#[test]
fn the_tabs_in_order_each_with_a_key() {
    assert_eq!(TABS, [PrTab::Conversation, PrTab::Commits, PrTab::Checks, PrTab::Files]);
    let keys: Vec<&str> = TABS.iter().map(|t| t.key()).collect();
    assert_eq!(keys.len(), 4);
    assert!(keys.iter().all(|k| k.starts_with("azforge-pr-tab-")));
    assert_eq!(PrTab::default(), PrTab::Conversation);
}

#[test]
fn the_tree_lists_folders_with_their_files_under_them() {
    let files = [
        file("internal/ledger/client.go", FileStatus::Modified),
        file("internal/ledger/client_test.go", FileStatus::Modified),
        file("go.mod", FileStatus::Modified),
        file("internal/backoff.go", FileStatus::Added),
        file("deploy/charts/values.yaml", FileStatus::Modified),
    ];
    let tree = tree_rows(&files);
    let rows: Vec<(usize, &str, bool)> = tree.iter().map(|r| (r.depth, r.name.as_str(), r.path.is_some())).collect();
    assert_eq!(
        rows,
        vec![
            (0, "deploy", false),
            (1, "charts", false),
            (2, "values.yaml", true),
            (0, "go.mod", true),
            (0, "internal", false),
            (1, "backoff.go", true),
            (1, "ledger", false),
            (2, "client.go", true),
            (2, "client_test.go", true),
        ]
    );
}

#[test]
fn a_file_row_keeps_its_full_path_and_status() {
    let rows = tree_rows(&[file("a/b/c.go", FileStatus::Added)]);
    let last = rows.last().expect("a row");
    assert_eq!(last.path.as_deref(), Some("a/b/c.go"));
    assert_eq!(last.status, Some(FileStatus::Added));
    assert_eq!(rows[0].status, None, "a folder has no status");
}

#[test]
fn an_empty_list_a_blank_path_and_doubled_slashes_make_no_trouble() {
    assert!(tree_rows(&[]).is_empty());
    assert!(tree_rows(&[file("", FileStatus::Added), file("/", FileStatus::Added)]).is_empty());
    let rows = tree_rows(&[file("a//b.go", FileStatus::Modified)]);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].name, "b.go");
}

#[test]
fn the_default_file_is_the_first_with_a_diff() {
    let mut a = file("a.png", FileStatus::Added);
    let mut b = file("b.go", FileStatus::Modified);
    b.patch = Some(String::from("@@ -1 +1 @@\n-x\n+y\n"));
    assert_eq!(default_file(&[a.clone(), b.clone()]).map(|f| f.path.as_str()), Some("b.go"));
    a.patch = None;
    assert_eq!(default_file(&[a]).map(|f| f.path.as_str()), Some("a.png"), "no diff anywhere: the first");
    assert!(default_file(&[]).is_none());
}

#[test]
fn a_thread_goes_under_its_row_and_an_outdated_one_goes_to_the_top() {
    let parsed = azul_forge::diff::parse_patch("@@ -41,2 +41,3 @@\n a\n+b\n c\n");
    let threads = [
        thread("x.go", Side::New, Some(42), Some(false)),
        thread("x.go", Side::New, Some(43), Some(true)),
        thread("x.go", Side::New, Some(900), Some(false)),
        thread("x.go", Side::New, None, None),
        thread("other.go", Side::New, Some(42), Some(false)),
    ];
    let sorted = file_threads(&threads, "x.go", &parsed);
    let rows: Vec<usize> = sorted.anchored.iter().map(|(r, _)| *r).collect();
    assert_eq!(rows, vec![2], "line 42 is the added row");
    assert_eq!(sorted.outdated.len(), 3, "flagged outdated, not in the diff, and no line at all");
}

#[test]
fn threads_come_in_row_order() {
    let parsed = azul_forge::diff::parse_patch("@@ -1,3 +1,3 @@\n a\n b\n c\n");
    let threads = [
        thread("x.go", Side::New, Some(3), None),
        thread("x.go", Side::New, Some(1), None),
        thread("x.go", Side::Old, Some(2), None),
    ];
    let rows: Vec<usize> = file_threads(&threads, "x.go", &parsed).anchored.iter().map(|(r, _)| *r).collect();
    assert_eq!(rows, vec![1, 2, 3]);
}

#[test]
fn a_thread_with_no_anchor_belongs_to_no_file() {
    let loose = Thread { id: String::from("t"), anchor: None, ..Thread::default() };
    let parsed = azul_forge::diff::parse_patch("@@ -1 +1 @@\n+a\n");
    let loose = [loose];
    let sorted = file_threads(&loose, "x.go", &parsed);
    assert!(sorted.anchored.is_empty() && sorted.outdated.is_empty());
}

#[test]
fn the_counts_and_the_letters_of_a_file() {
    let mut f = file("x.go", FileStatus::Modified);
    f.additions = 11;
    f.deletions = 3;
    assert_eq!(counts_text(&f), "+11 -3");
    assert_eq!(status_letter(FileStatus::Modified), None);
    assert_eq!(status_letter(FileStatus::Added).map(|l| l.0), Some("A"));
    assert_eq!(status_letter(FileStatus::Removed).map(|l| l.0), Some("D"));
    assert_eq!(status_letter(FileStatus::Renamed).map(|l| l.0), Some("R"));
    assert_eq!(status_letter(FileStatus::Copied).map(|l| l.0), Some("C"));
}

#[test]
fn the_commits_tab_asks_for_commits_only() {
    let mut error = None;
    let parts = load_parts(&mut provider(), &repo(), 431, PrTab::Commits, &mut error);
    assert!(error.is_none());
    assert_eq!(parts.commits.len(), 3);
    assert!(parts.files.is_empty() && parts.threads.is_empty());
}

#[test]
fn the_files_tab_of_the_picture_has_five_files_and_two_threads() {
    let mut error = None;
    let parts = load_parts(&mut provider(), &repo(), 431, PrTab::Files, &mut error);
    assert!(error.is_none(), "{error:?}");
    let paths: Vec<&str> = parts.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["internal/client.go", "internal/retry.go", "internal/retry_test.go", "docs/backoff.md", "go.mod"]);
    assert_eq!(parts.threads.len(), 2);
    // The thread of the picture sits under line 47 of client.go; the other is outdated.
    let first = default_file(&parts.files).expect("a file");
    let parsed = azul_forge::diff::parse_patch(first.patch.as_deref().unwrap_or(""));
    let sorted = file_threads(&parts.threads, &first.path, &parsed);
    assert_eq!(sorted.anchored.len(), 1);
    assert_eq!(sorted.anchored[0].1.comments.len(), 2, "the question and the answer");
    assert_eq!(sorted.outdated.len(), 1);
}

#[test]
fn the_renamed_file_has_no_diff() {
    let mut error = None;
    let parts = load_parts(&mut provider(), &repo(), 431, PrTab::Files, &mut error);
    let renamed = parts.files.iter().find(|f| f.status == FileStatus::Renamed).expect("a rename");
    assert_eq!(renamed.old_path.as_deref(), Some("docs/retry.md"));
    assert!(renamed.patch.is_none());
}

#[test]
fn the_conversation_and_checks_tabs_load_nothing_more() {
    for tab in [PrTab::Conversation, PrTab::Checks] {
        let mut error = None;
        let parts = load_parts(&mut provider(), &repo(), 431, tab, &mut error);
        assert_eq!(parts, ChangeParts::default());
    }
}

#[test]
fn a_pull_request_that_does_not_exist_leaves_the_tab_empty_without_an_error() {
    let mut error = None;
    let parts = load_parts(&mut provider(), &repo(), 99_999, PrTab::Files, &mut error);
    assert!(parts.files.is_empty() && parts.threads.is_empty());
    assert!(error.is_none(), "not found is a fact");
}

#[test]
fn the_words_of_the_tabs_in_both_languages() {
    let _words = in_english();
    assert_eq!(t(PrTab::Files.key()), "Files changed");
    assert_eq!(
        t_args("azforge-files-summary", &[("count", Arg::from(5_u32)), ("add", Arg::from(64_u32)), ("del", Arg::from(12_u32))]),
        "5 files  +64 -12"
    );
    assert_eq!(t_args("azforge-files-summary", &[("count", Arg::from(1_u32)), ("add", Arg::from(1_u32)), ("del", Arg::from(0_u32))]), "1 file  +1 -0");
    let _language = azul_appkit::l10n::set_locale("de-DE");
    assert_eq!(t(PrTab::Files.key()), "Geänderte Dateien");
    assert_eq!(t("azforge-files-viewed"), "Angesehen");
}

#[test]
fn the_icons_are_material_icons() {
    let names: Vec<&str> = material_icons::ALL_ICONS.iter().map(material_icons::icon_to_html_name).collect();
    for icon in icons::ALL {
        assert!(names.contains(&icon), "{icon} is no Material icon");
    }
}

#[test]
fn the_source_draws_icons_from_the_icons_module() {
    let source = include_str!("change.rs");
    let code = source.split("#[cfg(test)]").next().unwrap_or(source);
    assert!(!code.contains("create_icon(AzString::from(\""), "draw an icon of the icons module");
}
