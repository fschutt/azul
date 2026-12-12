//! The commits of a branch (picture 05): the branch picker, the filters (author, time, a search
//! text), and one row per commit with its message, who and when, the result of its checks, the
//! short id (a click copies it) and a button that opens the files at that commit. Rows are grouped
//! by day ("Commits on Dec 9, 2026").
//!
//! The filters work on the commits loaded so far: the host's commit list has no author or text
//! filter that every forge shares, and one page is 30 commits, so "Show more" loads the next page
//! and the filters apply to it too. The first rows ask for their checks (one call each, a bounded
//! number, [`CHECKS_FOR`]); a row past that shows no result rather than costing a request.

use std::collections::BTreeMap;

use azul::{
    dom::AccessibilityRole,
    prelude::*,
    str::String as AzString,
    vec::{DomVec, StringVec},
    widgets::{Avatar, AvatarSize, Button, DropDown},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_forge::{
    error::ForgeError,
    model::{Check, CheckState, Commit, RefKind},
    provider::{Provider, RepoPath},
};

use crate::{
    action::{Action, Bound, Field},
    actions::state_icon,
    ago::ago_text,
    code::{card_css, initials, muted, notice, on_pick, subject, Pick},
    day::{day_number, day_text},
    errors::error_text,
    loader::{keep, part, source_after},
    strip::{strip_dom, Source},
};

/// How many of the first commits ask for their checks.
pub const CHECKS_FOR: usize = 12;
/// The most commits the list keeps (ten pages of 30 on GitHub); older ones are not loaded.
pub const MAX_COMMITS: usize = 3000;

/// How far back the time filter reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Since {
    #[default]
    Any,
    Day,
    Week,
    Month,
}

impl Since {
    /// Every choice in the order of the drop-down.
    pub const ALL: [Since; 4] = [Since::Any, Since::Day, Since::Week, Since::Month];

    /// The key of the choice's name.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Since::Any => "azforge-commits-any-time",
            Since::Day => "azforge-commits-last-day",
            Since::Week => "azforge-commits-last-week",
            Since::Month => "azforge-commits-last-month",
        }
    }

    /// The oldest time a commit may have, or `None` for no limit.
    #[must_use]
    pub fn cutoff(self, now_ms: i64) -> Option<i64> {
        let day = 86_400_000;
        match self {
            Since::Any => None,
            Since::Day => Some(now_ms.saturating_sub(day)),
            Since::Week => Some(now_ms.saturating_sub(7 * day)),
            Since::Month => Some(now_ms.saturating_sub(30 * day)),
        }
    }
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitsView {
    pub source: Source,
    /// The branch, tag or commit the list starts at.
    pub rev: String,
    pub branches: Vec<String>,
    pub tags: Vec<String>,
    /// The commits loaded so far, newest first.
    pub commits: Vec<Commit>,
    /// The result of the checks of a commit, for the commits that asked.
    pub checks: BTreeMap<String, CheckState>,
    /// The next page to ask for, when the host said there is one.
    pub next_page: Option<u32>,
    /// Only the commits of this person (login or name); `None` is everyone.
    pub user: Option<String>,
    pub since: Since,
    /// Only the commits whose message, author or id holds this text (any case).
    pub search: String,
    pub loading: bool,
    pub error: Option<ForgeError>,
}

/// What to ask for.
#[derive(Debug, Clone)]
pub struct CommitsRequest {
    pub repo: RepoPath,
    /// A branch, tag or commit; `None` is the repository's default branch.
    pub rev: Option<String>,
    /// From 1. Page 1 also reads the branches and tags and the checks of the first commits.
    pub page: u32,
    pub source: Source,
    pub now_ms: i64,
}

/// Who made a commit: the account's login, else the name in the commit.
#[must_use]
pub fn author_of(commit: &Commit) -> String {
    commit
        .author
        .as_ref()
        .map(|u| u.login.clone())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| commit.author_name.clone())
}

/// The one result of a commit's checks: a failure if any failed, else running if any is, else
/// passed. `None` when no check ran.
#[must_use]
pub fn check_summary(checks: &[Check]) -> Option<CheckState> {
    if checks.is_empty() {
        return None;
    }
    let failed = |s: CheckState| {
        matches!(
            s,
            CheckState::Failure | CheckState::TimedOut | CheckState::ActionRequired
        )
    };
    if checks.iter().any(|c| failed(c.state)) {
        Some(CheckState::Failure)
    } else if checks.iter().any(|c| !c.state.is_done()) {
        Some(CheckState::InProgress)
    } else {
        Some(CheckState::Success)
    }
}

impl CommitsView {
    /// Adds the page `more` to this list (the person asked for more). The filters and the branches
    /// stay; a commit already in the list is not added twice; the list stops at [`MAX_COMMITS`].
    pub fn append(&mut self, more: CommitsView) {
        for commit in more.commits {
            if self.commits.len() >= MAX_COMMITS {
                break;
            }
            if !self.commits.iter().any(|have| have.sha == commit.sha) {
                self.commits.push(commit);
            }
        }
        self.checks.extend(more.checks);
        self.next_page = if self.commits.len() >= MAX_COMMITS {
            None
        } else {
            more.next_page
        };
        self.source = more.source;
        self.error = more.error;
        self.loading = false;
    }

    /// The people who made the commits loaded so far, once each, sorted.
    #[must_use]
    pub fn authors(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .commits
            .iter()
            .map(author_of)
            .filter(|n| !n.is_empty())
            .collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        names
    }

    /// The commits the filters let through, in order.
    #[must_use]
    pub fn visible(&self, now_ms: i64) -> Vec<&Commit> {
        let cutoff = self.since.cutoff(now_ms);
        let needle = self.search.trim().to_lowercase();
        self.commits
            .iter()
            .filter(|c| cutoff.is_none_or(|from| c.committed_at >= from))
            .filter(|c| self.user.as_ref().is_none_or(|u| author_of(c) == *u))
            .filter(|c| {
                needle.is_empty()
                    || c.message.to_lowercase().contains(&needle)
                    || author_of(c).to_lowercase().contains(&needle)
                    || c.sha.to_lowercase().starts_with(&needle)
            })
            .collect()
    }
}

/// One page of the list. Blocking: a worker thread calls it.
#[must_use]
pub fn load_commits(provider: &mut dyn Provider, request: &CommitsRequest) -> CommitsView {
    let mut error: Option<ForgeError> = None;
    let first = request.page <= 1;
    let (rev, branches, tags) = match request.rev.clone().filter(|r| !r.is_empty()) {
        Some(rev) if !first => (rev, Vec::new(), Vec::new()),
        known => {
            let default = match known {
                Some(rev) => rev,
                None => match provider.repo(&request.repo) {
                    Ok(repo) => repo.default_branch,
                    Err(e) => {
                        return CommitsView {
                            source: source_after(&request.source, request.now_ms, provider),
                            rev: String::new(),
                            branches: Vec::new(),
                            tags: Vec::new(),
                            commits: Vec::new(),
                            checks: BTreeMap::new(),
                            next_page: None,
                            user: None,
                            since: Since::Any,
                            search: String::new(),
                            loading: false,
                            error: Some(e),
                        };
                    }
                },
            };
            let refs = part(provider.refs(&request.repo), &mut error).unwrap_or_default();
            let names = |kind: RefKind| -> Vec<String> {
                refs.iter()
                    .filter(|r| r.kind == kind)
                    .map(|r| r.name.clone())
                    .collect()
            };
            (default, names(RefKind::Branch), names(RefKind::Tag))
        }
    };
    // The list is what the page is for: a branch that is not there is an error here, not a fact.
    let (commits, next_page) = match provider.commits(&request.repo, &rev, None, request.page.max(1)) {
        Ok(page) => {
            let next = page.has_next.then(|| request.page.max(1) + 1);
            (page.items, next)
        }
        Err(e) => {
            keep(&mut error, e);
            (Vec::new(), None)
        }
    };
    let mut checks = BTreeMap::new();
    if first {
        for commit in commits.iter().take(CHECKS_FOR) {
            if let Some(list) = part(provider.checks(&request.repo, &commit.sha), &mut error) {
                if let Some(state) = check_summary(&list) {
                    checks.insert(commit.sha.clone(), state);
                }
            }
        }
    }
    CommitsView {
        source: source_after(&request.source, request.now_ms, provider),
        rev,
        branches,
        tags,
        commits,
        checks,
        next_page,
        user: None,
        since: Since::Any,
        search: String::new(),
        loading: false,
        error,
    }
}

/// The Material icons the page draws.
pub mod icons {
    pub const BROWSE: &str = "folder";
    pub const SEARCH: &str = "search";
}

/// What the author drop-down keeps: where to send the choice and what each index means.
struct UserPick {
    bound: Bound,
    names: Vec<Option<String>>,
}

extern "C" fn on_user(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some(pick) = data.downcast_ref::<UserPick>() else {
        return Update::DoNothing;
    };
    let Some(choice) = pick.names.get(index).cloned() else {
        return Update::DoNothing;
    };
    let mut target = pick.bound.data_for(Action::SetCommitUser(choice));
    drop(pick);
    Bound::send(&mut target, &mut info)
}

/// What the time drop-down keeps.
struct SincePick {
    bound: Bound,
}

extern "C" fn on_since(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some(pick) = data.downcast_ref::<SincePick>() else {
        return Update::DoNothing;
    };
    let Some(since) = Since::ALL.get(index).copied() else {
        return Update::DoNothing;
    };
    let mut target = pick.bound.data_for(Action::SetCommitSince(since));
    drop(pick);
    Bound::send(&mut target, &mut info)
}

fn branch_drop(view: &CommitsView, bound: &Bound) -> Dom {
    let mut branches: Vec<String> = view.branches.clone();
    // A commit id or a branch the list did not name still shows as the choice.
    if !branches.contains(&view.rev) && !view.tags.contains(&view.rev) {
        branches.insert(0, view.rev.clone());
    }
    let mut drop = DropDown::create(StringVec::from_vec(
        branches
            .iter()
            .map(|n| AzString::from(n.as_str()))
            .collect(),
    ));
    if !view.tags.is_empty() {
        drop = drop.with_optgroup(
            AzString::from(t("azforge-code-tags-group")),
            StringVec::from_vec(
                view.tags
                    .iter()
                    .map(|n| AzString::from(n.as_str()))
                    .collect(),
            ),
        );
    }
    let mut names = branches;
    names.extend(view.tags.iter().cloned());
    let selected = names.iter().position(|n| *n == view.rev).unwrap_or(0);
    drop.with_selected(selected)
        .with_on_choice_change(
            RefAny::new(Pick {
                bound: bound.clone(),
                names,
            }),
            on_pick,
        )
        .dom()
}

fn user_drop(view: &CommitsView, bound: &Bound) -> Dom {
    let authors = view.authors();
    let mut labels = vec![AzString::from(t("azforge-commits-all-users"))];
    labels.extend(authors.iter().map(|a| AzString::from(a.as_str())));
    let mut choices: Vec<Option<String>> = vec![None];
    choices.extend(authors.iter().cloned().map(Some));
    let selected = view
        .user
        .as_ref()
        .and_then(|u| authors.iter().position(|a| a == u))
        .map_or(0, |i| i + 1);
    DropDown::create(StringVec::from_vec(labels))
        .with_selected(selected)
        .with_on_choice_change(
            RefAny::new(UserPick {
                bound: bound.clone(),
                names: choices,
            }),
            on_user,
        )
        .dom()
}

fn since_drop(view: &CommitsView, bound: &Bound) -> Dom {
    let labels: Vec<AzString> = Since::ALL
        .iter()
        .map(|s| AzString::from(t(s.key())))
        .collect();
    let selected = Since::ALL
        .iter()
        .position(|s| *s == view.since)
        .unwrap_or(0);
    DropDown::create(StringVec::from_vec(labels))
        .with_selected(selected)
        .with_on_choice_change(
            RefAny::new(SincePick {
                bound: bound.clone(),
            }),
            on_since,
        )
        .dom()
}

fn filter_row(view: &CommitsView, bound: &Bound, wide: bool) -> Dom {
    let search = pieces::flex_row(
        "flex-grow: 1; min-width: 160px;",
        vec![
            Dom::create_div()
                .with_css("flex-grow: 1;")
                .with_child(bound.text_input(
                    Field::CommitSearch,
                    false,
                    &t("azforge-commits-search"),
                )),
            Button::create(AzString::from(t("azforge-commits-search-go")))
                .with_on_click(
                    bound.data_for(Action::ApplyCommitSearch),
                    crate::action::on_click,
                )
                .dom()
                .with_css("margin-left: 6px;"),
        ],
    );
    let drops = [
        branch_drop(view, bound),
        user_drop(view, bound),
        since_drop(view, bound),
    ];
    let mut parts: Vec<Dom> = drops
        .into_iter()
        .map(|d| {
            Dom::create_div()
                .with_css("margin: 0px 8px 6px 0px;")
                .with_child(d)
        })
        .collect();
    parts.push(search);
    let css = if wide {
        "flex-wrap: wrap; align-items: center; margin: 10px 0px;"
    } else {
        "flex-wrap: wrap; margin: 8px 0px;"
    };
    pieces::flex_row(css, parts)
}

fn pill_css() -> &'static str {
    "font-family: monospace; font-size: 12px; padding: 3px 10px; border: 1px solid system:separator; border-radius: 6px; margin-left: 12px; cursor: pointer;"
}

fn commit_row(commit: &Commit, state: Option<CheckState>, now_ms: i64, bound: &Bound) -> Dom {
    let who = author_of(commit);
    let mut avatar = Avatar::create(AzString::from(initials(&who)));
    avatar.size = AvatarSize::Small;
    let title = bound.clickable(
        pieces::text(subject(&commit.message).to_string())
            .with_css("font-weight: bold; display: block;"),
        subject(&commit.message),
        AccessibilityRole::Link,
        Action::OpenCommit(commit.sha.clone()),
    );
    let meta = pieces::flex_row(
        "margin-top: 3px;",
        vec![
            avatar.dom(),
            muted(t_args(
                "azforge-commits-by",
                &[
                    ("author", Arg::from(who.as_str())),
                    ("when", Arg::from(ago_text(now_ms, commit.committed_at))),
                ],
            ))
            .with_css("font-size: 12px; margin-left: 6px;"),
        ],
    );
    let mut tail: Vec<Dom> = Vec::new();
    if let Some(state) = state {
        let (icon, color) = state_icon(state);
        tail.push(
            Dom::create_icon(AzString::from(icon))
                .with_css(format!("font-size: 20px; color: {color};")),
        );
    }
    let short: String = commit.sha.chars().take(7).collect();
    tail.push(bound.clickable(
        pieces::text(short).with_css(pill_css()),
        &t("azforge-commits-copy"),
        AccessibilityRole::PushButton,
        Action::CopySha(commit.sha.clone()),
    ));
    tail.push(
        bound.clickable(
            Dom::create_icon(AzString::from(icons::BROWSE))
                .with_css("font-size: 20px; margin-left: 12px; cursor: pointer;"),
            &t("azforge-commits-browse"),
            AccessibilityRole::Link,
            Action::BrowseAt(commit.sha.clone()),
        ),
    );
    pieces::flex_row(
        "padding: 10px 14px; border-bottom: 1px solid system:separator; align-items: center;",
        vec![
            pieces::column("flex-grow: 1; min-width: 0px;", vec![title, meta]),
            pieces::flex_row(
                "flex-shrink: 0; margin-left: 10px; align-items: center;",
                tail,
            ),
        ],
    )
}

fn day_header(ms: i64) -> Dom {
    muted(t_args("azforge-commits-on", &[("day", Arg::from(day_text(ms)))])).with_css(
        "display: block; padding: 6px 14px; font-size: 12px; font-weight: bold; background: system:window-background; \
         border-bottom: 1px solid system:separator;",
    )
}

/// The page: the heading with the branch, the filters, the rows by day, and "Show more".
#[must_use]
pub fn commits_dom(view: &CommitsView, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let mut page = vec![strip_dom(&view.source, now_ms)];
    if let Some(error) = &view.error {
        page.push(notice(&error_text(error), bound));
    }
    page.push(pieces::flex_row(
        "margin-top: 10px; align-items: center;",
        vec![
            pieces::text(t("azforge-commits-title")).with_css("font-size: 22px; font-weight: bold;"),
            pieces::text(view.rev.clone())
                .with_css("margin-left: 10px; padding: 2px 10px; border-radius: 10px; background: system:window-background; font-size: 12px;"),
        ],
    ));
    page.push(filter_row(view, bound, wide));
    let visible = view.visible(now_ms);
    let mut rows: Vec<Dom> = Vec::new();
    let mut last_day: Option<i64> = None;
    for commit in &visible {
        let day = day_number(commit.committed_at);
        if last_day != Some(day) {
            rows.push(day_header(commit.committed_at));
            last_day = Some(day);
        }
        rows.push(commit_row(
            commit,
            view.checks.get(&commit.sha).copied(),
            now_ms,
            bound,
        ));
    }
    if rows.is_empty() {
        let key = if view.loading {
            "azforge-loading"
        } else if view.commits.is_empty() {
            "azforge-commits-empty"
        } else {
            "azforge-commits-no-match"
        };
        rows.push(muted(t(key)).with_css("display: block; padding: 16px;"));
    }
    page.push(
        Dom::create_div()
            .with_css(format!("{} overflow: hidden;", card_css()))
            .with_children(DomVec::from_vec(rows)),
    );
    if view.next_page.is_some() {
        page.push(
            Button::create(AzString::from(t("azforge-items-more")))
                .with_on_click(bound.data_for(Action::MoreCommits), crate::action::on_click)
                .dom()
                .with_css("margin-top: 10px; align-self: center;"),
        );
    }
    let padding = if wide {
        "padding: 10px 16px;"
    } else {
        "padding: 8px 12px;"
    };
    pieces::column(padding, page)
}

#[cfg(test)]
#[path = "commits_test.rs"]
mod commits_test;
