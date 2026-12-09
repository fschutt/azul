//! The inner tabs of a pull request page (pictures 11 and 12): the commits of the change, the
//! checks of its head commit, and the files changed with their diffs and review threads. The
//! Conversation tab is `page.rs`.
//!
//! A wide window shows the files as a tree on the left and one diff on the right. A narrow one
//! (a phone) shows the files as an accordion: the selected file opens under its name.

use azul::{
    dom::AccessibilityRole,
    prelude::*,
    str::String as AzString,
    vec::DomVec,
    widgets::{Avatar, AvatarSize},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_forge::{
    diff::{parse_patch, Parsed, RowKind},
    error::ForgeError,
    model::{Check, Commit, Thread},
    provider::{ChangedFile, FileStatus, Provider, RepoPath},
};

use crate::{
    action::{Action, Bound},
    actions::{duration_text, state_icon},
    ago::ago_text,
    code::{card_css, initials, muted, subject},
    items::colors,
    loader::part,
};

/// The most pages of commits one tab asks for (30 a page).
pub const MAX_COMMIT_PAGES: u32 = 10;
/// The most pages of files one tab asks for (100 a page): 300 files.
pub const MAX_FILE_PAGES: u32 = 3;

/// The Material icons these tabs draw.
pub mod icons {
    pub const VIEWED: &str = "check_box";
    pub const NOT_VIEWED: &str = "check_box_outline_blank";
    pub const FOLDER: &str = "folder";
    pub const FILE: &str = "insert_drive_file";
    pub const OPEN: &str = "expand_more";
    pub const CLOSED: &str = "chevron_right";
    pub const COMMENT: &str = "comment";

    /// Every name above.
    pub static ALL: [&str; 7] = [VIEWED, NOT_VIEWED, FOLDER, FILE, OPEN, CLOSED, COMMENT];
}

/// The four tabs of a pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrTab {
    #[default]
    Conversation,
    Commits,
    Checks,
    Files,
}

/// Every tab, in the order of the row.
pub static TABS: [PrTab; 4] = [PrTab::Conversation, PrTab::Commits, PrTab::Checks, PrTab::Files];

impl PrTab {
    /// The key of the tab's name.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            PrTab::Conversation => "azforge-pr-tab-conversation",
            PrTab::Commits => "azforge-pr-tab-commits",
            PrTab::Checks => "azforge-pr-tab-checks",
            PrTab::Files => "azforge-pr-tab-files",
        }
    }
}

/// What the tabs other than Conversation need.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangeParts {
    pub commits: Vec<Commit>,
    pub commits_cut: bool,
    pub files: Vec<ChangedFile>,
    pub files_cut: bool,
    pub threads: Vec<Thread>,
}

/// Loads what `tab` shows. The first failure other than "not found" goes to `error`.
pub fn load_parts(
    provider: &mut dyn Provider,
    repo: &RepoPath,
    number: u64,
    tab: PrTab,
    error: &mut Option<ForgeError>,
) -> ChangeParts {
    let mut parts = ChangeParts::default();
    match tab {
        PrTab::Commits => {
            for page in 1..=MAX_COMMIT_PAGES {
                let Some(list) = part(provider.change_commits(repo, number, page), error) else {
                    break;
                };
                parts.commits.extend(list.items);
                if !list.has_next {
                    break;
                }
                if page == MAX_COMMIT_PAGES {
                    parts.commits_cut = true;
                }
            }
        }
        PrTab::Files => {
            for page in 1..=MAX_FILE_PAGES {
                let Some(list) = part(provider.change_files(repo, number, page), error) else {
                    break;
                };
                parts.files.extend(list.items);
                if !list.has_next {
                    break;
                }
                if page == MAX_FILE_PAGES {
                    parts.files_cut = true;
                }
            }
            parts.threads = part(provider.threads(repo, number), error).unwrap_or_default();
        }
        PrTab::Conversation | PrTab::Checks => {}
    }
    parts
}

/// The file shown when none was picked: the first with a diff, else the first.
#[must_use]
pub fn default_file(files: &[ChangedFile]) -> Option<&ChangedFile> {
    files.iter().find(|f| f.patch.is_some()).or_else(|| files.first())
}

/// One row of the file tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub depth: usize,
    pub name: String,
    /// The path of a file; `None` for a folder.
    pub path: Option<String>,
    pub status: Option<FileStatus>,
}

/// The files as a tree: folders with their files under them, in path order. A folder that holds
/// one folder only is not merged with it; each level is one row.
#[must_use]
pub fn tree_rows(files: &[ChangedFile]) -> Vec<TreeRow> {
    let mut sorted: Vec<&ChangedFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut rows = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    for file in sorted {
        let parts: Vec<&str> = file.path.split('/').filter(|p| !p.is_empty()).collect();
        let Some((name, dirs)) = parts.split_last() else {
            continue;
        };
        let common = open.iter().zip(dirs).take_while(|(a, b)| a == b).count();
        open.truncate(common);
        for (depth, dir) in dirs.iter().enumerate().skip(common) {
            rows.push(TreeRow { depth, name: (*dir).to_string(), path: None, status: None });
            open.push(*dir);
        }
        rows.push(TreeRow {
            depth: dirs.len(),
            name: (*name).to_string(),
            path: Some(file.path.clone()),
            status: Some(file.status),
        });
    }
    rows
}

/// The threads of one file: those that sit under a row of its diff, and the outdated ones (their
/// line is no longer in the diff, or the host says so).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileThreads<'a> {
    /// `(row index, thread)`, in row order.
    pub anchored: Vec<(usize, &'a Thread)>,
    pub outdated: Vec<&'a Thread>,
}

/// Sorts the threads of `path` against its parsed diff.
#[must_use]
pub fn file_threads<'a>(threads: &'a [Thread], path: &str, parsed: &Parsed) -> FileThreads<'a> {
    let mut out = FileThreads::default();
    for thread in threads {
        let Some(anchor) = thread.anchor.as_ref().filter(|a| a.path == path) else {
            continue;
        };
        let line = anchor.end_line.or(anchor.start_line);
        let row = line.and_then(|l| parsed.row_of(anchor.side, l));
        match row {
            Some(row) if thread.outdated != Some(true) => out.anchored.push((row, thread)),
            _ => out.outdated.push(thread),
        }
    }
    out.anchored.sort_by_key(|(row, _)| *row);
    out
}

/// "+11 -3" for a file.
#[must_use]
pub fn counts_text(file: &ChangedFile) -> String {
    format!("+{} -{}", file.additions, file.deletions)
}

/// The letter of a status in the tree.
#[must_use]
pub const fn status_letter(status: FileStatus) -> Option<(&'static str, &'static str)> {
    match status {
        FileStatus::Added => Some(("A", colors::OPEN)),
        FileStatus::Removed => Some(("D", colors::FAIL)),
        FileStatus::Renamed => Some(("R", colors::DONE)),
        FileStatus::Copied => Some(("C", colors::DONE)),
        FileStatus::Modified => None,
    }
}

// ---- the Dom

fn count_arg(n: usize) -> Arg {
    Arg::from(n)
}

/// The row of the four tabs with their counts.
#[must_use]
pub fn tab_row(selected: PrTab, counts: [Option<u64>; 4], bound: &Bound) -> Dom {
    let pills: Vec<Dom> = TABS
        .iter()
        .zip(counts)
        .map(|(tab, count)| {
            let name = t(tab.key());
            let label = count.map_or_else(|| name.clone(), |n| format!("{name} {n}"));
            let css = if *tab == selected {
                "padding: 5px 14px; margin-right: 6px; border-radius: 14px; font-weight: bold; background: system:accent; color: system:selection-text;"
            } else {
                "padding: 5px 14px; margin-right: 6px; border-radius: 14px; border: 1px solid system:separator;"
            };
            bound.clickable(pieces::text(label.clone()).with_css(css), &label, AccessibilityRole::PageTab, Action::SetPrTab(*tab))
        })
        .collect();
    pieces::flex_row("flex-wrap: wrap; margin: 6px 0px 10px 0px;", pills)
}

/// The Commits tab.
#[must_use]
pub fn commits_dom(commits: &[Commit], cut: bool, now_ms: i64) -> Dom {
    let mut rows: Vec<Dom> = commits
        .iter()
        .map(|c| {
            let who = c.author.as_ref().map_or_else(|| c.author_name.clone(), |u| u.login.clone());
            let mut avatar = Avatar::create(AzString::from(initials(&who)));
            avatar.size = AvatarSize::Small;
            let short: String = c.sha.chars().take(7).collect();
            pieces::flex_row(
                "padding: 8px 14px; border-bottom: 1px solid system:separator;",
                vec![
                    pieces::column(
                        "flex-grow: 1; min-width: 0px;",
                        vec![
                            pieces::text(subject(&c.message).to_string()).with_css("font-weight: bold; display: block;"),
                            pieces::flex_row(
                                "margin-top: 2px;",
                                vec![
                                    avatar.dom(),
                                    muted(t_args(
                                        "azforge-commits-by",
                                        &[("author", Arg::from(who.as_str())), ("when", Arg::from(ago_text(now_ms, c.committed_at)))],
                                    ))
                                    .with_css("font-size: 12px; margin-left: 6px;"),
                                ],
                            ),
                        ],
                    ),
                    pieces::text(short).with_css(
                        "font-family: monospace; font-size: 12px; padding: 2px 10px; border: 1px solid system:separator; border-radius: 6px;",
                    ),
                ],
            )
        })
        .collect();
    if commits.is_empty() {
        rows.push(muted(t("azforge-commits-none")).with_css("display: block; padding: 12px;"));
    }
    if cut {
        rows.push(muted(t("azforge-commits-cut")).with_css("display: block; padding: 8px 14px;"));
    }
    Dom::create_div()
        .with_css(&format!("{} overflow: hidden;", card_css()))
        .with_children(DomVec::from_vec(rows))
}

/// The Checks tab.
#[must_use]
pub fn checks_dom(checks: &[Check]) -> Dom {
    let mut rows: Vec<Dom> = checks
        .iter()
        .map(|c| {
            let (icon, color) = state_icon(c.state);
            let mut line = vec![
                Dom::create_icon(AzString::from(icon)).with_css(&format!("font-size: 20px; margin-right: 12px; color: {color};")),
                pieces::column(
                    "flex-grow: 1;",
                    {
                        let mut text = vec![pieces::text(c.name.clone()).with_css("font-weight: bold; display: block;")];
                        if let Some(summary) = c.summary.as_ref().filter(|s| !s.trim().is_empty()) {
                            text.push(muted(summary.clone()).with_css("font-size: 12px; display: block;"));
                        }
                        text
                    },
                ),
            ];
            if let (Some(start), Some(end)) = (c.started_at, c.completed_at) {
                line.push(muted(duration_text((end - start) / 1000)).with_css("font-size: 12px;"));
            }
            pieces::flex_row("padding: 8px 14px; border-bottom: 1px solid system:separator;", line)
        })
        .collect();
    if checks.is_empty() {
        rows.push(muted(t("azforge-checks-none")).with_css("display: block; padding: 12px;"));
    }
    Dom::create_div()
        .with_css(&format!("{} overflow: hidden;", card_css()))
        .with_children(DomVec::from_vec(rows))
}

fn thread_dom(thread: &Thread, outdated: bool, now_ms: i64) -> Dom {
    let mut cards: Vec<Dom> = Vec::new();
    if outdated {
        cards.push(
            pieces::text(t("azforge-thread-outdated"))
                .with_css("font-size: 11px; color: #5c4a14; background: #fbf1dc; padding: 1px 8px; border-radius: 8px; display: block; margin-bottom: 4px;"),
        );
    }
    for comment in &thread.comments {
        let who = comment.author.as_ref().map_or_else(|| t("azforge-someone"), |u| u.login.clone());
        let mut avatar = Avatar::create(AzString::from(initials(&who)));
        avatar.size = AvatarSize::Small;
        cards.push(pieces::column(
            "margin: 4px 0px;",
            vec![
                pieces::flex_row(
                    "",
                    vec![
                        avatar.dom(),
                        pieces::text(who).with_css("font-weight: bold; margin: 0px 8px;"),
                        muted(ago_text(now_ms, comment.created_at)).with_css("font-size: 11px;"),
                    ],
                ),
                pieces::text(comment.body.clone()).with_css("display: block; margin: 4px 0px 0px 32px;"),
            ],
        ));
    }
    if thread.resolved == Some(true) {
        cards.push(muted(t("azforge-thread-resolved")).with_css("font-size: 11px; display: block;"));
    }
    Dom::create_div()
        .with_css("margin: 4px 12px 8px 80px; padding: 8px 12px; background: system:control-background; border: 1px solid #b9a35a; border-radius: 8px;")
        .with_children(DomVec::from_vec(cards))
}

fn diff_row_dom(row: &azul_forge::diff::Row) -> Dom {
    let (background, gutter, marker) = match row.kind {
        RowKind::Add => ("#e6f4e8", "#cfe8d3", "+"),
        RowKind::Delete => ("#fbe5e2", "#f5cfc9", "-"),
        RowKind::Hunk => ("#e9edf6", "#d9dfee", " "),
        RowKind::Context | RowKind::Note => ("transparent", "#f1eee4", " "),
    };
    let number = |n: Option<u32>| {
        pieces::text(n.map_or_else(String::new, |n| n.to_string()))
            .with_css("width: 38px; text-align: right; color: #777777; padding-right: 6px; flex-shrink: 0;")
    };
    let text = if row.kind == RowKind::Hunk || row.kind == RowKind::Note {
        row.text.clone()
    } else {
        format!("{marker}{}", row.text.replace('\t', "    "))
    };
    pieces::flex_row(
        &format!("background: {background}; font-family: monospace; font-size: 12px; align-items: flex-start;"),
        vec![
            Dom::create_div()
                .with_css(&format!("background: {gutter}; display: flex; flex-direction: row; flex-shrink: 0;"))
                .with_child(number(row.old))
                .with_child(number(row.new)),
            pieces::text(text).with_css("white-space: pre; margin-left: 8px;"),
        ],
    )
}

/// The diff of one file with its threads under their rows.
#[must_use]
pub fn diff_dom(file: &ChangedFile, threads: &[Thread], now_ms: i64) -> Dom {
    let Some(patch) = file.patch.as_ref() else {
        return muted(t("azforge-files-no-diff")).with_css("display: block; padding: 12px;");
    };
    let parsed = parse_patch(patch);
    let sorted = file_threads(threads, &file.path, &parsed);
    let mut out: Vec<Dom> = sorted.outdated.iter().map(|th| thread_dom(th, true, now_ms)).collect();
    for (index, row) in parsed.rows.iter().enumerate() {
        out.push(diff_row_dom(row));
        out.extend(sorted.anchored.iter().filter(|(at, _)| *at == index).map(|(_, th)| thread_dom(th, false, now_ms)));
    }
    if parsed.cut {
        out.push(muted(t("azforge-files-diff-cut")).with_css("display: block; padding: 8px 12px;"));
    }
    Dom::create_div().with_children(DomVec::from_vec(out))
}

fn file_header(file: &ChangedFile, viewed: bool, bound: &Bound) -> Dom {
    let name = match &file.old_path {
        Some(old) if file.status == FileStatus::Renamed => {
            t_args("azforge-files-renamed", &[("from", Arg::from(old.as_str())), ("to", Arg::from(file.path.as_str()))])
        }
        _ => file.path.clone(),
    };
    let icon = if viewed { icons::VIEWED } else { icons::NOT_VIEWED };
    let toggle = bound.clickable(
        pieces::flex_row(
            "margin-left: 12px; cursor: pointer;",
            vec![
                Dom::create_icon(AzString::from(icon)).with_css("font-size: 18px; margin-right: 4px;"),
                pieces::text(t("azforge-files-viewed")).with_css("font-size: 12px;"),
            ],
        ),
        &t("azforge-files-viewed"),
        AccessibilityRole::CheckButton,
        Action::ToggleViewed(file.path.clone()),
    );
    pieces::flex_row(
        "padding: 8px 12px; background: #f1eee4; border-bottom: 1px solid system:separator;",
        vec![
            pieces::text(name).with_css("font-family: monospace; font-weight: bold; flex-grow: 1;"),
            muted(counts_text(file)).with_css("font-size: 12px;"),
            toggle,
        ],
    )
}

fn tree_dom(files: &[ChangedFile], selected: Option<&str>, bound: &Bound) -> Dom {
    let additions: u32 = files.iter().map(|f| f.additions).sum();
    let deletions: u32 = files.iter().map(|f| f.deletions).sum();
    let mut rows: Vec<Dom> = vec![pieces::text(t_args(
        "azforge-files-summary",
        &[("count", count_arg(files.len())), ("add", Arg::from(additions)), ("del", Arg::from(deletions))],
    ))
    .with_css("font-weight: bold; font-size: 12px; display: block; padding: 8px 12px;")];
    for row in tree_rows(files) {
        let indent = 12 + 14 * row.depth;
        let is_selected = row.path.as_deref() == selected && selected.is_some();
        let background = if is_selected { "background: system:selection-background;" } else { "" };
        let icon = if row.path.is_some() { icons::FILE } else { icons::FOLDER };
        let mut parts = vec![
            Dom::create_icon(AzString::from(icon)).with_css("font-size: 16px; margin-right: 6px;"),
            pieces::text(row.name.clone()).with_css(if is_selected { "font-weight: bold; flex-grow: 1;" } else { "flex-grow: 1;" }),
        ];
        if let Some((letter, color)) = row.status.and_then(status_letter) {
            parts.push(pieces::text(letter.to_string()).with_css(&format!("color: {color}; font-weight: bold; font-size: 11px;")));
        }
        let line = pieces::flex_row(&format!("padding: 4px 12px 4px {indent}px; {background}"), parts);
        rows.push(match row.path {
            Some(path) => bound.clickable(line, &row.name, AccessibilityRole::ListItem, Action::SelectFile(path)),
            None => line,
        });
    }
    Dom::create_div()
        .with_css(&format!("{} overflow: hidden; width: 240px; flex-shrink: 0; margin-right: 12px;", card_css()))
        .with_children(DomVec::from_vec(rows))
}

/// The Files changed tab.
#[must_use]
pub fn files_dom(parts: &ChangeParts, selected: Option<&str>, viewed: &[String], now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    if parts.files.is_empty() {
        return muted(t("azforge-files-none")).with_css("display: block; padding: 12px;");
    }
    let picked = selected
        .and_then(|p| parts.files.iter().find(|f| f.path == p))
        .or_else(|| default_file(&parts.files));
    let mut notes: Vec<Dom> = Vec::new();
    if parts.files_cut {
        notes.push(muted(t_args("azforge-files-cut", &[("count", count_arg(parts.files.len()))])).with_css("display: block; margin: 6px 0px;"));
    }
    let body = if wide {
        let shown = picked.map_or_else(
            || muted(t("azforge-files-none")),
            |file| {
                Dom::create_div()
                    .with_css(&format!("{} overflow: hidden; flex-grow: 1; min-width: 0px;", card_css()))
                    .with_child(file_header(file, viewed.contains(&file.path), bound))
                    .with_child(diff_dom(file, &parts.threads, now_ms))
            },
        );
        pieces::flex_row(
            "align-items: flex-start;",
            vec![tree_dom(&parts.files, picked.map(|f| f.path.as_str()), bound), shown],
        )
    } else {
        let items: Vec<Dom> = parts
            .files
            .iter()
            .map(|file| {
                let open = picked.is_some_and(|p| p.path == file.path);
                let icon = if open { icons::OPEN } else { icons::CLOSED };
                let head = pieces::flex_row(
                    "padding: 8px 12px; background: #f1eee4; border-bottom: 1px solid system:separator;",
                    vec![
                        Dom::create_icon(AzString::from(icon)).with_css("font-size: 18px; margin-right: 6px;"),
                        pieces::text(file.path.clone()).with_css("font-family: monospace; font-size: 12px; font-weight: bold; flex-grow: 1;"),
                        muted(counts_text(file)).with_css("font-size: 11px;"),
                    ],
                );
                let head = bound.clickable(head, &file.path, AccessibilityRole::PushButton, Action::SelectFile(file.path.clone()));
                let mut card = Dom::create_div()
                    .with_css(&format!("{} overflow: hidden; margin-bottom: 8px;", card_css()))
                    .with_child(head);
                if open {
                    card.add_child(file_header(file, viewed.contains(&file.path), bound));
                    card.add_child(diff_dom(file, &parts.threads, now_ms));
                }
                card
            })
            .collect();
        pieces::column("", items)
    };
    let mut all = notes;
    all.push(body);
    pieces::column("", all)
}

#[cfg(test)]
#[path = "change_test.rs"]
mod change_test;
