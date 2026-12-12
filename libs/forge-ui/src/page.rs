//! The page of one issue or pull request (pictures 10 and 11): the title and who opened it, the
//! description and the conversation as cards, reviews and the end of the item as one grey line
//! each, the merge box of an open pull request, and the fields (reviewers, assignees, labels,
//! milestone). A wide window puts the fields in a column on the right, a narrow one (a phone)
//! puts them under the title.
//!
//! The merge box says what the host's data says and offers no merge: writing needs the write
//! path, which comes with the account's grants.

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
    error::ForgeError,
    model::{
        Check, CheckState, ChangeInfo, Comment, Item, ItemKind, ItemState, MergeState, Review,
        ReviewState, User,
    },
    provider::{Provider, RepoPath},
};

use crate::{
    action::{Action, Bound},
    ago::ago_text,
    change::{checks_dom, commits_dom, files_dom, load_parts, tab_row, ChangeParts, PrTab},
    code::{block_dom, card_css, initials, muted, notice},
    errors::error_text,
    items::{colors, label_chip, state_icon},
    loader::{keep, part, source_after},
    readme,
    strip::{strip_dom, Source},
    write_ui::{edit_dom, write_dom, Offers},
};

/// The most pages of comments one item asks for (30 comments a page). What is left is not shown;
/// the page says so.
pub const MAX_COMMENT_PAGES: u32 = 10;
/// The most comments one page keeps.
pub const MAX_COMMENTS: usize = 300;

/// The Material icons the item page draws.
pub mod icons {
    pub const APPROVED: &str = "check_circle";
    pub const CHANGES: &str = "edit";
    pub const MERGED: &str = "call_merge";
    pub const CLOSED: &str = "cancel";
    pub const REVIEW: &str = "comment";
    pub const WAIT: &str = "schedule";
    pub const BAD: &str = "error";
    pub const BACK: &str = "arrow_back";

    /// Every name above.
    pub static ALL: [&str; 8] = [APPROVED, CHANGES, MERGED, CLOSED, REVIEW, WAIT, BAD, BACK];
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub struct PageView {
    pub source: Source,
    pub kind: ItemKind,
    pub number: u64,
    pub item: Option<Item>,
    /// The conversation, oldest first.
    pub comments: Vec<Comment>,
    /// The reviews of a pull request.
    pub reviews: Vec<Review>,
    /// The checks of the pull request's head commit.
    pub checks: Vec<Check>,
    /// More comments exist than the page keeps.
    pub comments_cut: bool,
    /// The tab of a pull request that is shown.
    pub tab: PrTab,
    /// What the Commits and Files tabs show; empty until their tab is asked for.
    pub parts: ChangeParts,
    /// The path of the file whose diff is shown; `None` is the default file.
    pub file: Option<String>,
    /// The paths the person marked as viewed.
    pub viewed: Vec<String>,
    pub loading: bool,
    pub error: Option<ForgeError>,
    /// The controls that change the item; none for a page read with no sign-in.
    pub offers: Offers,
    /// The comment the person is writing (kept when a write failed).
    pub draft: String,
    /// The label, assignee or reviewer the person is naming (kept when a write failed).
    pub name: String,
}

/// What to ask for.
#[derive(Debug, Clone)]
pub struct PageRequest {
    pub repo: RepoPath,
    pub kind: ItemKind,
    pub number: u64,
    /// The tab of a pull request to load (an issue has only its conversation).
    pub tab: PrTab,
    /// The file whose diff is shown (see [`PageView::file`]), and the paths marked viewed. They
    /// come from the app's state and go back into the view unchanged.
    pub file: Option<String>,
    pub viewed: Vec<String>,
    pub source: Source,
    pub now_ms: i64,
}

/// One item with its conversation, reviews and checks. Blocking: a worker thread calls it. The
/// item itself failing is the whole answer; a part that fails is left out and the first such
/// failure is kept, as in the Code tab.
#[must_use]
pub fn load_page(provider: &mut dyn Provider, request: &PageRequest) -> PageView {
    let mut view = PageView {
        source: request.source.clone(),
        kind: request.kind,
        number: request.number,
        item: None,
        comments: Vec::new(),
        reviews: Vec::new(),
        checks: Vec::new(),
        comments_cut: false,
        tab: if request.kind == ItemKind::Change { request.tab } else { PrTab::Conversation },
        parts: ChangeParts::default(),
        file: request.file.clone(),
        viewed: request.viewed.clone(),
        loading: false,
        error: None,
        offers: Offers::default(),
        draft: String::new(),
        name: String::new(),
    };
    match provider.item(&request.repo, request.kind, request.number) {
        Ok(item) => view.item = Some(item),
        Err(e) => {
            view.error = Some(e);
            view.source = source_after(&request.source, request.now_ms, provider);
            return view;
        }
    }
    let mut error = None;
    let mut page_number = 1;
    while let Some(page) = part(
        provider.comments(&request.repo, request.kind, request.number, page_number),
        &mut error,
    ) {
        for comment in page.items {
            if view.comments.len() >= MAX_COMMENTS {
                view.comments_cut = true;
                break;
            }
            view.comments.push(comment);
        }
        if !page.has_next || view.comments_cut {
            break;
        }
        if page_number >= MAX_COMMENT_PAGES {
            view.comments_cut = true;
            break;
        }
        page_number += 1;
    }
    let head = view
        .item
        .as_ref()
        .and_then(|i| i.change.as_ref())
        .map(|c| c.head.sha.clone())
        .filter(|sha| !sha.is_empty());
    if view.kind == ItemKind::Change {
        view.reviews = part(provider.reviews(&request.repo, request.number), &mut error).unwrap_or_default();
        if let Some(sha) = head {
            view.checks = part(provider.checks(&request.repo, &sha), &mut error).unwrap_or_default();
        }
        view.parts = load_parts(provider, &request.repo, request.number, view.tab, &mut error);
    }
    if let Some(e) = error {
        keep(&mut view.error, e);
    }
    view.source = source_after(&request.source, request.now_ms, provider);
    view
}

/// One entry of the conversation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Entry<'a> {
    Comment(&'a Comment),
    Review(&'a Review),
}

impl Entry<'_> {
    /// When it happened (UTC ms).
    #[must_use]
    pub fn at(&self) -> i64 {
        match self {
            Entry::Comment(c) => c.created_at,
            Entry::Review(r) => r.submitted_at.unwrap_or(i64::MAX),
        }
    }
}

/// The comments and the reviews in one list, oldest first. A review the author has not
/// submitted yet (a pending one) is not part of the conversation.
#[must_use]
pub fn timeline<'a>(comments: &'a [Comment], reviews: &'a [Review]) -> Vec<Entry<'a>> {
    let mut entries: Vec<Entry<'a>> = comments.iter().map(Entry::Comment).collect();
    entries.extend(
        reviews
            .iter()
            .filter(|r| r.state != ReviewState::Pending && r.submitted_at.is_some())
            .map(Entry::Review),
    );
    // A stable sort: two entries of the same moment keep the host's order.
    entries.sort_by_key(Entry::at);
    entries
}

/// Where each reviewer stands: the last review that took a side (approved, asked for changes,
/// or was dismissed, which takes the side back). A comment-only review changes nothing.
/// Reviewers in the order of their first review.
#[must_use]
pub fn stances(reviews: &[Review]) -> Vec<(String, ReviewState)> {
    let mut ordered: Vec<&Review> = reviews.iter().filter(|r| r.state != ReviewState::Pending).collect();
    ordered.sort_by_key(|r| r.submitted_at.unwrap_or(i64::MAX));
    let mut out: Vec<(String, ReviewState)> = Vec::new();
    for review in ordered {
        let Some(who) = review.author.as_ref().map(|u| u.login.clone()) else {
            continue;
        };
        let slot = out.iter().position(|(login, _)| *login == who);
        match (slot, review.state) {
            (Some(_), ReviewState::Commented) => {}
            (Some(i), state) => out[i].1 = state,
            (None, state) => out.push((who, state)),
        }
    }
    out
}

/// How a row of the merge box stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Light {
    Good,
    Wait,
    Bad,
}

/// One answer of the merge box: a title and a line under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRow {
    pub light: Light,
    pub title: String,
    pub sub: String,
}

/// The three questions of the merge box: reviews, checks, conflicts.
#[must_use]
pub fn merge_rows(change: &ChangeInfo, reviews: &[Review], checks: &[Check]) -> Vec<MergeRow> {
    vec![reviews_row(change, reviews), checks_row(checks), conflicts_row(change)]
}

fn count_arg(n: usize) -> Arg {
    Arg::from(n)
}

fn reviews_row(change: &ChangeInfo, reviews: &[Review]) -> MergeRow {
    let stands = stances(reviews);
    let approved = stands.iter().filter(|(_, s)| *s == ReviewState::Approved).count();
    let against = stands.iter().filter(|(_, s)| *s == ReviewState::ChangesRequested).count();
    let required = change.approvals.required;
    if against > 0 {
        return MergeRow {
            light: Light::Bad,
            title: t("azforge-merge-changes"),
            sub: t_args("azforge-merge-changes-sub", &[("count", count_arg(against))]),
        };
    }
    let enough = approved > 0 && required.is_none_or(|r| approved >= r as usize);
    if enough {
        let sub = required.map_or_else(String::new, |r| t_args("azforge-merge-required-met", &[("required", Arg::from(r))]));
        return MergeRow {
            light: Light::Good,
            title: t_args("azforge-merge-approved", &[("count", count_arg(approved))]),
            sub,
        };
    }
    let sub = match required {
        Some(r) => t_args("azforge-merge-required-short", &[("required", Arg::from(r))]),
        None => t("azforge-merge-none-yet"),
    };
    MergeRow {
        light: Light::Wait,
        title: t("azforge-merge-review-needed"),
        sub,
    }
}

fn checks_row(checks: &[Check]) -> MergeRow {
    let total = checks.len();
    if total == 0 {
        return MergeRow {
            light: Light::Wait,
            title: t("azforge-merge-checks-none"),
            sub: t("azforge-merge-checks-none-sub"),
        };
    }
    let failed = checks
        .iter()
        .filter(|c| matches!(c.state, CheckState::Failure | CheckState::TimedOut | CheckState::ActionRequired))
        .count();
    let open = checks.iter().filter(|c| !c.state.is_done()).count();
    if failed > 0 {
        return MergeRow {
            light: Light::Bad,
            title: t("azforge-merge-checks-failed"),
            sub: t_args("azforge-merge-checks-failed-sub", &[("failed", count_arg(failed)), ("total", count_arg(total))]),
        };
    }
    if open > 0 {
        return MergeRow {
            light: Light::Wait,
            title: t("azforge-merge-checks-running"),
            sub: t_args("azforge-merge-checks-running-sub", &[("done", count_arg(total - open)), ("total", count_arg(total))]),
        };
    }
    MergeRow {
        light: Light::Good,
        title: t("azforge-merge-checks-ok"),
        sub: t_args("azforge-merge-checks-ok-sub", &[("count", count_arg(total))]),
    }
}

fn conflicts_row(change: &ChangeInfo) -> MergeRow {
    let base = Arg::from(change.base.name.as_str());
    let with_base = |key: &str| t_args(key, &[("base", base.clone())]);
    if change.draft || change.merge_state == MergeState::Draft {
        return MergeRow {
            light: Light::Wait,
            title: t("azforge-merge-draft"),
            sub: t("azforge-merge-draft-sub"),
        };
    }
    match (change.merge_state, change.mergeable) {
        (MergeState::Conflicts, _) | (_, Some(false)) if change.merge_state != MergeState::Behind => MergeRow {
            light: Light::Bad,
            title: with_base("azforge-merge-conflicts"),
            sub: t("azforge-merge-conflicts-sub"),
        },
        (MergeState::Behind, _) => MergeRow {
            light: Light::Wait,
            title: with_base("azforge-merge-behind"),
            sub: t("azforge-merge-behind-sub"),
        },
        (MergeState::Unknown, None) => MergeRow {
            light: Light::Wait,
            title: t("azforge-merge-unknown"),
            sub: t("azforge-merge-unknown-sub"),
        },
        _ => MergeRow {
            light: Light::Good,
            title: with_base("azforge-merge-clean"),
            sub: t("azforge-merge-clean-sub"),
        },
    }
}

/// The icon and the colour of a light.
#[must_use]
pub fn light_icon(light: Light) -> (&'static str, &'static str) {
    match light {
        Light::Good => (icons::APPROVED, colors::OPEN),
        Light::Wait => (icons::WAIT, "#c98a1a"),
        Light::Bad => (icons::BAD, colors::FAIL),
    }
}

/// The word of a reviewer's standing in the fields column.
fn stance_key(state: ReviewState) -> &'static str {
    match state {
        ReviewState::Approved => "azforge-review-approved",
        ReviewState::ChangesRequested => "azforge-review-changes",
        ReviewState::Dismissed => "azforge-review-dismissed",
        ReviewState::Commented | ReviewState::Pending => "azforge-review-commented",
    }
}

fn who(user: Option<&User>) -> String {
    user.map_or_else(|| t("azforge-someone"), |u| u.login.clone())
}

fn avatar(login: &str, small: bool) -> Dom {
    let mut avatar = Avatar::create(AzString::from(initials(login)));
    avatar.size = if small { AvatarSize::Small } else { AvatarSize::Medium };
    avatar.dom()
}

/// One grey line of the conversation: an icon in a circle and a sentence.
fn event_line(icon: &str, color: &str, text: String) -> Dom {
    pieces::flex_row(
        "margin: 10px 0px 10px 6px; align-items: center;",
        vec![
            Dom::create_icon(AzString::from(icon))
                .with_css(format!("font-size: 20px; color: {color}; margin-right: 12px;")),
            muted(text).with_css("font-size: 12px;"),
        ],
    )
}

fn body_of(text: &str) -> Vec<Dom> {
    readme::blocks(text).iter().map(block_dom).collect()
}

/// A card of the conversation: who, what they did and when, then the text.
fn comment_card(author: &str, verb: String, text: &str, role: Option<String>, reactions: &[(String, u32)]) -> Dom {
    let mut head: Vec<Dom> = vec![
        avatar(author, true),
        pieces::text(author.to_string()).with_css("font-weight: bold; margin: 0px 8px;"),
        muted(verb).with_css("font-size: 12px; flex-grow: 1;"),
    ];
    if let Some(role) = role {
        head.push(
            pieces::text(role).with_css(
                "font-size: 11px; padding: 1px 8px; border-radius: 9px; border: 1px solid system:separator;",
            ),
        );
    }
    let mut body = if text.trim().is_empty() {
        vec![muted(t("azforge-page-no-description")).with_css("font-style: italic;")]
    } else {
        body_of(text)
    };
    if !reactions.is_empty() {
        body.push(pieces::flex_row(
            "margin-top: 8px;",
            reactions
                .iter()
                .map(|(name, n)| {
                    pieces::text(format!("{name}  {n}")).with_css(
                        "font-size: 12px; padding: 1px 8px; margin-right: 6px; border-radius: 10px; border: 1px solid system:separator;",
                    )
                })
                .collect(),
        ));
    }
    Dom::create_div()
        .with_css(format!("{} overflow: hidden; margin: 6px 0px;", card_css()))
        .with_child(pieces::flex_row(
            "padding: 8px 14px; background: system:window-background; border-bottom: 1px solid system:separator; align-items: center;",
            head,
        ))
        .with_child(Dom::create_div().with_css("padding: 8px 16px;").with_children(DomVec::from_vec(body)))
}

fn reactions_of(map: &std::collections::BTreeMap<String, u32>) -> Vec<(String, u32)> {
    map.iter()
        .filter(|(name, n)| **n > 0 && name.as_str() != "total_count")
        .map(|(name, n)| (name.clone(), *n))
        .collect()
}

fn when_arg(now_ms: i64, then_ms: i64) -> Arg {
    Arg::from(ago_text(now_ms, then_ms))
}

fn review_dom(review: &Review, now_ms: i64) -> Vec<Dom> {
    let author = who(review.author.as_ref());
    let at = review.submitted_at.unwrap_or_default();
    let args = [("author", Arg::from(author.as_str())), ("when", when_arg(now_ms, at))];
    let mut out = Vec::new();
    match review.state {
        ReviewState::Approved => out.push(event_line(icons::APPROVED, colors::OPEN, t_args("azforge-event-approved", &args))),
        ReviewState::ChangesRequested => out.push(event_line(icons::CHANGES, colors::FAIL, t_args("azforge-event-changes", &args))),
        ReviewState::Dismissed => out.push(event_line(icons::CLOSED, colors::DRAFT, t_args("azforge-event-dismissed", &args))),
        ReviewState::Commented | ReviewState::Pending => {}
    }
    if !review.body.trim().is_empty() || review.state == ReviewState::Commented {
        let verb = t_args("azforge-event-reviewed", &[("when", when_arg(now_ms, at))]);
        out.push(comment_card(&author, verb, &review.body, None, &[]));
    }
    out
}

fn merge_box(change: &ChangeInfo, reviews: &[Review], checks: &[Check]) -> Dom {
    let rows: Vec<Dom> = merge_rows(change, reviews, checks)
        .into_iter()
        .map(|row| {
            let (icon, color) = light_icon(row.light);
            let mut text = vec![pieces::text(row.title).with_css("font-weight: bold; display: block;")];
            if !row.sub.is_empty() {
                text.push(muted(row.sub).with_css("font-size: 12px; display: block;"));
            }
            pieces::flex_row(
                "padding: 10px 16px; border-bottom: 1px solid system:separator; align-items: center;",
                vec![
                    Dom::create_icon(AzString::from(icon)).with_css(format!("font-size: 24px; color: {color}; margin-right: 14px;")),
                    pieces::column("flex-grow: 1;", text),
                ],
            )
        })
        .collect();
    Dom::create_div()
        .with_css(format!("{} overflow: hidden; margin: 12px 0px;", card_css()))
        .with_children(DomVec::from_vec(rows))
}

/// The title row: the state pill, the title, the number.
fn title_block(item: &Item, now_ms: i64) -> Dom {
    let (icon, color) = state_icon(item);
    let pill = pieces::flex_row(
        &format!("background: {color}; color: #ffffff; border-radius: 14px; padding: 3px 12px; align-items: center; margin-right: 10px;"),
        vec![
            Dom::create_icon(AzString::from(icon)).with_css("font-size: 16px; margin-right: 6px; color: #ffffff;"),
            pieces::text(t(draft_or_state_key(item))).with_css("font-weight: bold; font-size: 12px; color: #ffffff;"),
        ],
    );
    let author = who(item.author.as_ref());
    let line = match (&item.change, item.state) {
        (Some(change), ItemState::Merged) => {
            change_line(("azforge-page-merged", "azforge-page-merged-plain"), change, &author)
        }
        (Some(change), _) => change_line(("azforge-page-wants", "azforge-page-wants-plain"), change, &author),
        (None, _) => t_args(
            "azforge-page-opened-issue",
            &[
                ("author", Arg::from(author.as_str())),
                ("when", when_arg(now_ms, item.created_at)),
                ("count", Arg::from(item.comment_count)),
            ],
        ),
    };
    pieces::column(
        "margin: 8px 0px;",
        vec![
            pieces::flex_row(
                "align-items: center; flex-wrap: wrap;",
                vec![
                    pill,
                    pieces::text(item.title.clone()).with_css("font-size: 20px; font-weight: bold;"),
                    muted(item.display_ref.clone()).with_css("font-size: 20px; margin-left: 10px;"),
                ],
            ),
            muted(line).with_css("font-size: 12px; margin-top: 6px;"),
        ],
    )
}

fn draft_or_state_key(item: &Item) -> &'static str {
    if item.state == ItemState::Open && item.change.as_ref().is_some_and(|c| c.draft) {
        "azforge-state-draft"
    } else {
        crate::code::state_key(item.state)
    }
}

/// "tom-r wants to merge 3 commits into main from tom-r/backoff"; `keys` is the sentence with
/// the commit count and the one without, for a host that does not say how many.
fn change_line(keys: (&str, &str), change: &ChangeInfo, author: &str) -> String {
    let args = [
        ("author", Arg::from(author)),
        ("count", Arg::from(change.commits.unwrap_or(0))),
        ("base", Arg::from(change.base.name.as_str())),
        ("head", Arg::from(change.head.name.as_str())),
    ];
    t_args(if change.commits.is_some() { keys.0 } else { keys.1 }, &args)
}

/// The fields: reviewers, assignees, labels, milestone.
fn fields(view: &PageView, item: &Item) -> Dom {
    let head = |key: &str| pieces::text(t(key)).with_css("font-weight: bold; font-size: 13px; display: block; margin-top: 14px;");
    let none = || muted(t("azforge-field-none")).with_css("font-size: 12px; display: block; margin-top: 4px;");
    let person = |login: &str, note: Option<String>| {
        pieces::flex_row(
            "align-items: center; margin-top: 6px;",
            vec![
                avatar(login, true),
                pieces::text(login.to_string()).with_css("margin-left: 8px;"),
                muted(note.unwrap_or_default()).with_css("margin-left: 8px; font-size: 12px;"),
            ],
        )
    };
    let mut out: Vec<Dom> = Vec::new();
    if item.kind == ItemKind::Change {
        out.push(head("azforge-field-reviewers"));
        let stands = stances(&view.reviews);
        let asked: Vec<&User> = item
            .change
            .as_ref()
            .map(|c| c.requested_reviewers.iter().collect())
            .unwrap_or_default();
        for (login, state) in &stands {
            out.push(person(login, Some(t(stance_key(*state)))));
        }
        for user in asked.iter().filter(|u| !stands.iter().any(|(l, _)| *l == u.login)) {
            out.push(person(&user.login, Some(t("azforge-review-requested"))));
        }
        if stands.is_empty() && asked.is_empty() {
            out.push(none());
        }
    }
    out.push(head("azforge-field-assignees"));
    if item.assignees.is_empty() {
        out.push(none());
    }
    out.extend(item.assignees.iter().map(|u| person(&u.login, None)));
    out.push(head("azforge-field-labels"));
    if item.labels.is_empty() {
        out.push(none());
    } else {
        out.push(pieces::flex_row(
            "flex-wrap: wrap; margin-top: 6px;",
            item.labels.iter().map(|l| label_chip(&l.name, l.color.as_deref())).collect(),
        ));
    }
    out.push(head("azforge-field-milestone"));
    match &item.milestone {
        Some(m) => out.push(pieces::text(m.title.clone()).with_css("display: block; margin-top: 4px;")),
        None => out.push(none()),
    }
    pieces::column("", out)
}

/// The counts on the four tabs: what the host said, and the checks once they are loaded.
fn tab_counts(view: &PageView, item: &Item) -> [Option<u64>; 4] {
    let change = item.change.as_ref();
    [
        None,
        change.and_then(|c| c.commits).map(u64::from),
        (!view.checks.is_empty()).then_some(view.checks.len() as u64),
        change.and_then(|c| c.changed_files).map(u64::from),
    ]
}

/// The page of an issue or a pull request. `wide` is a desktop window.
#[must_use]
pub fn page_dom(view: &PageView, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let back = bound.clickable(
        pieces::flex_row(
            "align-items: center; margin: 6px 0px;",
            vec![
                Dom::create_icon(AzString::from(icons::BACK)).with_css("font-size: 18px; margin-right: 6px;"),
                pieces::text(t(match view.kind {
                    ItemKind::Issue => "azforge-page-back-issues",
                    ItemKind::Change => "azforge-page-back-changes",
                })),
            ],
        ),
        &t("azforge-page-back"),
        AccessibilityRole::PushButton,
        Action::CloseItem,
    );
    let mut page = vec![strip_dom(&view.source, now_ms), back];
    if let Some(error) = &view.error {
        page.push(notice(&error_text(error), bound));
    }
    let Some(item) = &view.item else {
        if view.loading {
            page.push(muted(t("azforge-loading")));
        }
        return pieces::column(if wide { "padding: 10px 16px;" } else { "padding: 8px 12px;" }, page);
    };
    page.push(title_block(item, now_ms));
    if item.kind == ItemKind::Change {
        page.push(tab_row(view.tab, tab_counts(view, item), bound));
        let padding = if wide { "padding: 10px 16px;" } else { "padding: 8px 12px;" };
        match view.tab {
            PrTab::Commits => {
                page.push(commits_dom(&view.parts.commits, view.parts.commits_cut, now_ms));
                return pieces::column(padding, page);
            }
            PrTab::Checks => {
                page.push(checks_dom(&view.checks));
                return pieces::column(padding, page);
            }
            PrTab::Files => {
                page.push(files_dom(&view.parts, view.file.as_deref(), &view.viewed, now_ms, wide, bound));
                return pieces::column(padding, page);
            }
            PrTab::Conversation => {}
        }
    }
    let author = who(item.author.as_ref());
    let mut main: Vec<Dom> = vec![comment_card(
        &author,
        t_args("azforge-event-opened", &[("when", when_arg(now_ms, item.created_at))]),
        &item.body,
        Some(t("azforge-role-author")),
        &reactions_of(&item.reactions.counts),
    )];
    for entry in timeline(&view.comments, &view.reviews) {
        match entry {
            Entry::Comment(c) => {
                let name = who(c.author.as_ref());
                let role = (name == author).then(|| t("azforge-role-author"));
                let verb = t_args("azforge-event-commented", &[("when", when_arg(now_ms, c.created_at))]);
                main.push(comment_card(&name, verb, &c.body, role, &reactions_of(&c.reactions.counts)));
            }
            Entry::Review(r) => main.extend(review_dom(r, now_ms)),
        }
    }
    if view.comments_cut {
        main.push(muted(t_args("azforge-page-cut", &[("count", count_arg(view.comments.len()))])).with_css("margin: 6px 0px;"));
    }
    match (item.state, item.change.as_ref()) {
        (ItemState::Open, Some(change)) => main.push(merge_box(change, &view.reviews, &view.checks)),
        (ItemState::Merged, Some(change)) => {
            let by = change.merged_by.as_ref().map_or_else(|| t("azforge-someone"), |u| u.login.clone());
            let when = item.closed_at.unwrap_or(item.updated_at);
            main.push(event_line(
                icons::MERGED,
                colors::DONE,
                t_args("azforge-event-merged", &[("author", Arg::from(by)), ("when", when_arg(now_ms, when))]),
            ));
        }
        (ItemState::Closed, _) => {
            let when = item.closed_at.unwrap_or(item.updated_at);
            main.push(event_line(
                icons::CLOSED,
                colors::FAIL,
                t_args("azforge-event-closed", &[("when", when_arg(now_ms, when))]),
            ));
        }
        _ => {}
    }
    if let Some(write) = write_dom(view, bound) {
        main.push(write);
    }
    let mut side_rows = vec![fields(view, item)];
    if let Some(edit) = edit_dom(view, bound) {
        side_rows.push(edit);
    }
    let side = pieces::column("", side_rows);
    let body = if wide {
        pieces::flex_row(
            "align-items: flex-start;",
            vec![
                pieces::column("flex-grow: 1; min-width: 0px; margin-right: 24px;", main),
                Dom::create_div().with_css("width: 260px; flex-shrink: 0;").with_child(side),
            ],
        )
    } else {
        pieces::column(
            "",
            vec![
                Dom::create_div()
                    .with_css(format!("{} padding: 4px 14px 12px 14px; margin: 8px 0px;", card_css()))
                    .with_child(side),
                pieces::column("", main),
            ],
        )
    };
    page.push(body);
    pieces::column(if wide { "padding: 10px 16px;" } else { "padding: 8px 12px;" }, page)
}

#[cfg(test)]
#[path = "page_test.rs"]
mod page_test;
