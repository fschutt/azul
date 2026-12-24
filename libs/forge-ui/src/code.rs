//! The Code tab of a repository (picture 01): the source strip, the branch drop-down, the latest
//! commit, the file table, the README, and on a wide window the About column (description,
//! topics, licence, stars, releases, languages). A narrow window (a phone) stacks the same parts
//! in one column and collapses the README to its first line.
//!
//! The view is a function of [`CodeView`], which the app fills from a provider on worker threads
//! (`azul_forge::provider::Provider`): the rows of a folder, the branches, the latest commit, the
//! README's text. A part that has not arrived is `None` or empty and the view shows what it has.

use azul::{
    dom::AccessibilityRole,
    prelude::*,
    str::String as AzString,
    vec::{DomVec, StringVec},
    widgets::{Avatar, AvatarSize, Badge, BadgeKind, Button, ButtonType, Chip, DropDown},
};
use azul_appkit::{
    l10n::{grouped, t, t_args, Arg},
    pieces,
};
use azul_forge::{
    error::ForgeError,
    model::{Commit, ItemState, Release, Repo, TreeKind},
};

use crate::{
    action::{Action, Bound},
    ago::ago_text,
    errors::error_text,
    languages,
    readme::{self, Block},
    strip::{strip_dom, Source},
};

/// The Material icons the Code tab draws (azul registers the whole Material set; a test checks
/// each name against it).
pub mod icons {
    pub const WARNING: &str = "warning";
    pub const FOLDER: &str = "folder";
    pub const FOLDER_UP: &str = "folder_open";
    pub const SUBMODULE: &str = "folder_special";
    pub const LINK: &str = "link";
    pub const FILE: &str = "insert_drive_file";
    pub const README: &str = "article";
    pub const DESCRIPTION: &str = "description";
    pub const LICENCE: &str = "balance";
    pub const STAR: &str = "star";
    pub const TAG: &str = "sell";

    /// Every name above.
    pub static ALL: [&str; 11] = [
        WARNING, FOLDER, FOLDER_UP, SUBMODULE, LINK, FILE, README, DESCRIPTION, LICENCE, STAR, TAG,
    ];
}

/// One line of the file table: the entry and, once known, the commit that last touched it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub kind: TreeKind,
    /// The name inside its folder.
    pub name: String,
    /// The path from the repository's root.
    pub path: String,
    /// The first line of the last commit's message and its time (UTC ms).
    pub last: Option<(String, i64)>,
}

/// What the Code tab shows.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeView {
    pub source: Source,
    pub repo: Repo,
    /// The branch or tag shown.
    pub rev: String,
    pub branches: Vec<String>,
    pub tags: Vec<String>,
    /// The folder shown, from the root; empty at the root.
    pub path: String,
    pub rows: Vec<FileRow>,
    /// The commit at the tip of `rev`.
    pub latest: Option<Commit>,
    /// How many commits `rev` has, when known.
    pub commit_total: Option<u64>,
    /// The README of the folder: its file name and its text.
    pub readme: Option<(String, String)>,
    /// The README is open on a narrow window (it is one line otherwise).
    pub readme_open: bool,
    /// Bytes per language, biggest first.
    pub languages: Vec<(String, u64)>,
    pub release: Option<Release>,
    pub release_total: Option<u64>,
    /// Waiting for the folder.
    pub loading: bool,
    /// What failed last.
    pub error: Option<ForgeError>,
}

/// The first line of a commit message.
#[must_use]
pub fn subject(message: &str) -> &str {
    message.lines().next().unwrap_or("").trim()
}

/// The two letters in an avatar: the first letters of the first two words of a name, or the
/// first two letters of a one-word name (`mia-k` is `MK`, `bot-renovate` is `BR`, `tom` is `TO`).
#[must_use]
pub fn initials(login: &str) -> String {
    let mut words = login.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let first = words.next().unwrap_or("?");
    let letters: String = match words.next() {
        Some(second) => first.chars().take(1).chain(second.chars().take(1)).collect(),
        None => first.chars().take(2).collect(),
    };
    letters.to_uppercase()
}

/// The folder above `path`: empty at the root's children.
#[must_use]
pub fn parent_of(path: &str) -> &str {
    path.trim_matches('/').rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// The Code tab. `wide` is a desktop window; `now_ms` is the time "2 hours ago" counts from.
#[must_use]
pub fn code_dom(view: &CodeView, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let mut main = vec![branch_row(view, bound)];
    if let Some(commit) = &view.latest {
        main.push(latest_bar(view, commit, now_ms, bound));
    }
    main.push(file_table(view, now_ms, bound));
    if let Some((name, text)) = &view.readme {
        main.push(readme_card(name, text, wide || view.readme_open));
    }
    if !wide {
        main.push(about_column(view, bound, false));
    }
    let mut page = vec![strip_dom(&view.source, now_ms)];
    if let Some(error) = &view.error {
        page.push(notice(&error_text(error), bound));
    }
    let main = pieces::column("flex-grow: 1; min-width: 0px;", spaced(main, 10));
    if wide {
        page.push(pieces::flex_row(
            "align-items: flex-start; margin-top: 10px;",
            vec![
                main,
                pieces::column("width: 270px; flex-shrink: 0; margin-left: 24px;", vec![about_column(view, bound, true)]),
            ],
        ));
    } else {
        page.push(pieces::column("margin-top: 10px;", vec![main]));
    }
    pieces::column("padding: 10px 16px;", page)
}

/// Children one under the other with `gap` px between them.
pub(crate) fn spaced(children: Vec<Dom>, gap: u32) -> Vec<Dom> {
    children
        .into_iter()
        .map(|child| Dom::create_div().with_css(format!("margin-bottom: {gap}px;")).with_child(child))
        .collect()
}

pub(crate) fn muted(text: String) -> Dom {
    pieces::text(text).with_css("color: system:secondary-text;")
}

pub(crate) fn card_css() -> &'static str {
    "background: system:control-background; border: 1px solid system:separator; border-radius: 8px;"
}

/// A failed call, with a button that looks again.
pub(crate) fn notice(text: &str, bound: &Bound) -> Dom {
    let retry = Button::create(AzString::from(t("azforge-retry")))
        .with_on_click(bound.data_for(Action::Retry), crate::action::on_click)
        .dom();
    pieces::flex_row(
        "margin-top: 8px; padding: 6px 12px; background: #fbf1dc; border: 1px solid #e3c98b; border-radius: 6px; color: #5c4a14;",
        vec![
            Dom::create_icon(AzString::from(icons::WARNING)).with_css("margin-right: 8px; font-size: 18px;"),
            pieces::text(text.to_string()).with_css("flex-grow: 1; user-select: text;"),
            retry,
        ],
    )
}

/// The branch drop-down (branches, then tags), the counts and the Clone button.
fn branch_row(view: &CodeView, bound: &Bound) -> Dom {
    let mut names: Vec<String> = view.branches.clone();
    names.extend(view.tags.iter().cloned());
    let selected = names.iter().position(|n| *n == view.rev).unwrap_or(0);
    let mut drop = DropDown::create(StringVec::from_vec(
        view.branches.iter().map(|n| AzString::from(n.as_str())).collect(),
    ));
    if !view.tags.is_empty() {
        drop = drop.with_optgroup(
            AzString::from(t("azforge-code-tags-group")),
            StringVec::from_vec(view.tags.iter().map(|n| AzString::from(n.as_str())).collect()),
        );
    }
    let drop = drop
        .with_selected(selected)
        .with_on_choice_change(RefAny::new(Pick { bound: bound.clone(), names }), on_pick)
        .dom();
    let counts = format!(
        "{}   {}",
        t_args("azforge-code-branches", &[("count", Arg::from(view.branches.len()))]),
        t_args("azforge-code-tags", &[("count", Arg::from(view.tags.len()))]),
    );
    let clone = Button::create(AzString::from(t("azforge-code-clone")))
        .with_button_type(ButtonType::Primary)
        .with_on_click(bound.data_for(Action::Clone), crate::action::on_click)
        .dom();
    pieces::flex_row(
        "",
        vec![
            drop,
            muted(counts).with_css("margin-left: 14px; flex-grow: 1;"),
            clone,
        ],
    )
}

/// What a drop-down keeps: where to send the action and what each choice names.
pub(crate) struct Pick {
    pub(crate) bound: Bound,
    pub(crate) names: Vec<String>,
}

pub(crate) extern "C" fn on_pick(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some(pick) = data.downcast_ref::<Pick>() else {
        return Update::DoNothing;
    };
    let Some(name) = pick.names.get(index).cloned() else {
        return Update::DoNothing;
    };
    let mut target = pick.bound.data_for(Action::Switch(name));
    drop(pick);
    Bound::send(&mut target, &mut info)
}

/// The bar over the table: who committed last, the message, the short id, when, how many commits.
fn latest_bar(view: &CodeView, commit: &Commit, now_ms: i64, bound: &Bound) -> Dom {
    let who = commit
        .author
        .as_ref()
        .map_or(commit.author_name.clone(), |u| u.login.clone());
    let mut avatar = Avatar::create(AzString::from(initials(&who)));
    avatar.size = AvatarSize::Small;
    let short: String = commit.sha.chars().take(7).collect();
    let mut tail = format!("{short}  -  {}", ago_text(now_ms, commit.committed_at));
    if let Some(total) = view.commit_total {
        tail.push_str("  -  ");
        tail.push_str(&t_args("azforge-code-commits-total", &[("count", Arg::from(total))]));
    }
    let bar = pieces::flex_row(
        &format!("padding: 8px 14px; {}", card_css()),
        vec![
            avatar.dom(),
            pieces::text(who).with_css("font-weight: bold; margin: 0px 10px;"),
            pieces::text(subject(&commit.message).to_string()).with_css("flex-grow: 1; overflow: hidden;"),
            muted(tail).with_css("font-size: 12px; margin-left: 10px;"),
        ],
    );
    bound.clickable(bar, "azforge-code-open-commits", AccessibilityRole::Link, Action::OpenCommits)
}

fn file_table(view: &CodeView, now_ms: i64, bound: &Bound) -> Dom {
    let mut rows: Vec<Dom> = Vec::new();
    if !view.path.is_empty() {
        let up = file_line(Dom::create_icon(AzString::from(icons::FOLDER_UP)), "..", None, now_ms, true);
        rows.push(bound.clickable(up, "azforge-code-up", AccessibilityRole::ListItem, Action::GoUp));
    }
    for row in &view.rows {
        let icon = match row.kind {
            TreeKind::Dir => icons::FOLDER,
            TreeKind::Submodule => icons::SUBMODULE,
            TreeKind::Symlink => icons::LINK,
            TreeKind::File => icons::FILE,
        };
        let line = file_line(
            Dom::create_icon(AzString::from(icon)),
            &row.name,
            row.last.as_ref(),
            now_ms,
            row.kind == TreeKind::Dir,
        );
        let action = match row.kind {
            TreeKind::Dir => Action::OpenFolder(row.path.clone()),
            _ => Action::OpenFile(row.path.clone()),
        };
        rows.push(bound.clickable(line, &row.name, AccessibilityRole::ListItem, action));
    }
    if rows.is_empty() {
        let text = if view.loading { t("azforge-loading") } else { t("azforge-code-empty-folder") };
        rows.push(muted(text).with_css("padding: 14px;"));
    }
    Dom::create_div()
        .with_css(format!("{} overflow: hidden;", card_css()))
        .with_children(DomVec::from_vec(rows))
}

/// One line of the table: icon, name, last commit's subject, time.
fn file_line(icon: Dom, name: &str, last: Option<&(String, i64)>, now_ms: i64, bold: bool) -> Dom {
    let weight = if bold { "font-weight: bold;" } else { "" };
    let (message, when) = match last {
        Some((message, at)) => (message.clone(), ago_text(now_ms, *at)),
        None => (String::new(), String::new()),
    };
    pieces::flex_row(
        "padding: 5px 14px; border-bottom: 1px solid system:separator; cursor: pointer;",
        vec![
            icon.with_css("margin-right: 10px; font-size: 18px; color: system:secondary-text; flex-shrink: 0;"),
            pieces::text(name.to_string()).with_css(format!("width: 200px; flex-shrink: 0; overflow: hidden; {weight}")),
            muted(message).with_css("flex-grow: 1; overflow: hidden; font-size: 13px;"),
            muted(when).with_css("margin-left: 10px; font-size: 12px; flex-shrink: 0;"),
        ],
    )
}

/// The README as formatted plain text; `open` is false on a phone until it is opened.
fn readme_card(name: &str, text: &str, open: bool) -> Dom {
    let head = pieces::flex_row(
        "padding: 6px 14px; border-bottom: 1px solid system:separator;",
        vec![
            Dom::create_icon(AzString::from(icons::README)).with_css("margin-right: 10px; font-size: 18px;"),
            pieces::text(name.to_string()).with_css("font-weight: bold; flex-grow: 1;"),
            muted(t("azforge-readme-plain")).with_css("font-size: 11px;"),
        ],
    );
    let blocks = readme::blocks(text);
    let shown: Vec<Dom> = if open {
        blocks.iter().map(block_dom).collect()
    } else {
        blocks
            .iter()
            .find_map(|b| match b {
                Block::Paragraph(p) => Some(vec![muted(p.chars().take(120).collect())]),
                _ => None,
            })
            .unwrap_or_default()
    };
    Dom::create_div()
        .with_css(format!("{} overflow: hidden;", card_css()))
        .with_child(head)
        .with_child(Dom::create_div().with_css("padding: 10px 18px;").with_children(DomVec::from_vec(shown)))
}

pub(crate) fn block_dom(block: &Block) -> Dom {
    match block {
        Block::Heading { level, text } => {
            let size = match level {
                1 => 24,
                2 => 20,
                3 => 17,
                _ => 15,
            };
            pieces::text(text.clone()).with_css(format!(
                "display: block; font-size: {size}px; font-weight: bold; margin: 12px 0px 6px 0px;"
            ))
        }
        Block::Paragraph(text) => pieces::text(text.clone()).with_css("display: block; margin: 6px 0px;"),
        Block::Bullet(text) => pieces::text(format!("- {text}")).with_css("display: block; margin: 2px 0px 2px 12px;"),
        Block::Code(lines) => Dom::create_div()
            .with_css("background: system:window-background; border-radius: 6px; padding: 8px 12px; margin: 6px 0px; font-family: monospace; font-size: 13px;")
            .with_children(DomVec::from_vec(
                lines
                    .iter()
                    .map(|l| pieces::text(l.clone()).with_css("display: block; white-space: pre;"))
                    .collect(),
            )),
    }
}

/// The About column: description, topics, licence, stars and forks, releases, languages.
fn about_column(view: &CodeView, bound: &Bound, wide: bool) -> Dom {
    let repo = &view.repo;
    let mut parts: Vec<Dom> = Vec::new();
    parts.push(pieces::text(t("azforge-code-about")).with_css("display: block; font-weight: bold; font-size: 15px; margin-bottom: 6px;"));
    let description = if repo.description.is_empty() { t("azforge-code-no-description") } else { repo.description.clone() };
    parts.push(pieces::text(description).with_css("display: block; margin-bottom: 8px;"));
    if !repo.topics.is_empty() {
        let chips: Vec<Dom> = repo
            .topics
            .iter()
            .map(|topic| Dom::create_div().with_css("margin: 0px 6px 6px 0px;").with_child(Chip::create(AzString::from(topic.as_str())).dom()))
            .collect();
        parts.push(pieces::flex_row("flex-wrap: wrap; margin-bottom: 6px;", chips));
    }
    let mut facts: Vec<(&str, String)> = vec![(icons::DESCRIPTION, t("azforge-readme"))];
    if let Some(licence) = &repo.license {
        facts.push((icons::LICENCE, t_args("azforge-code-licence", &[("name", Arg::from(licence.as_str()))])));
    }
    facts.push((
        icons::STAR,
        format!(
            "{}  -  {}",
            t_args("azforge-code-stars", &[("count", Arg::from(repo.stars))]),
            t_args("azforge-code-forks", &[("count", Arg::from(repo.forks))]),
        ),
    ));
    for (icon, text) in facts {
        parts.push(pieces::flex_row(
            "margin: 3px 0px;",
            vec![
                Dom::create_icon(AzString::from(icon)).with_css("font-size: 16px; margin-right: 10px; color: system:secondary-text;"),
                pieces::text(text).with_css("font-size: 13px;"),
            ],
        ));
    }
    if wide || view.release.is_some() {
        parts.push(releases_part(view, bound));
    }
    if let Some(bar) = languages_part(view) {
        parts.push(bar);
    }
    pieces::column("", parts)
}

fn releases_part(view: &CodeView, bound: &Bound) -> Dom {
    let heading = match view.release_total {
        Some(n) => format!("{}  {}", t("azforge-code-releases"), grouped(n)),
        None => t("azforge-code-releases"),
    };
    let mut parts = vec![pieces::text(heading).with_css("display: block; font-weight: bold; font-size: 15px; margin: 14px 0px 6px 0px;")];
    if let Some(release) = &view.release {
        let tag = pieces::flex_row(
            "",
            vec![
                Dom::create_icon(AzString::from(icons::TAG)).with_css("font-size: 16px; margin-right: 10px; color: #3d9a52;"),
                pieces::text(release.tag.clone()).with_css("font-weight: bold; margin-right: 8px;"),
                Badge::with_kind(AzString::from(t("azforge-code-latest")), BadgeKind::Success).dom(),
            ],
        );
        parts.push(bound.clickable(tag, &release.tag, AccessibilityRole::Link, Action::OpenRelease(release.tag.clone())));
    } else {
        parts.push(muted(t("azforge-code-no-releases")).with_css("font-size: 13px;"));
    }
    pieces::column("", parts)
}

fn languages_part(view: &CodeView) -> Option<Dom> {
    let shares = languages::shares(&view.languages);
    if shares.is_empty() {
        return None;
    }
    let segments: Vec<Dom> = shares
        .iter()
        .map(|s| {
            Dom::create_div().with_css(format!(
                "width: {:.2}%; height: 8px; background: {};",
                s.percent, s.color
            ))
        })
        .collect();
    let legend: Vec<String> = shares
        .iter()
        .map(|s| format!("{} {}%", s.name, languages::percent_text(s.percent)))
        .collect();
    Some(pieces::column(
        "",
        vec![
            pieces::text(t("azforge-code-languages")).with_css("display: block; font-weight: bold; font-size: 15px; margin: 14px 0px 6px 0px;"),
            pieces::flex_row("border-radius: 4px; overflow: hidden; width: 100%;", segments),
            pieces::text(legend.join("   ")).with_css("display: block; font-size: 12px; margin-top: 6px;"),
        ],
    ))
}

/// The state a closed pull request or issue has in a short word (the lists use it).
#[must_use]
pub fn state_key(state: ItemState) -> &'static str {
    match state {
        ItemState::Open => "azforge-state-open",
        ItemState::Closed => "azforge-state-closed",
        ItemState::Merged => "azforge-state-merged",
    }
}

#[cfg(test)]
#[path = "code_test.rs"]
mod code_test;
