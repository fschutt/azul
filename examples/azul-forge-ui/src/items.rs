//! The Issues and Pull requests lists (picture 03): the state switch over the list, and one row
//! per item with its state, title, labels, number, author, milestone, assignees and comment count.
//! A row does not know which forge it came from.

use azul::{
    dom::AccessibilityRole,
    prelude::*,
    str::String as AzString,
    vec::DomVec,
    widgets::{Avatar, AvatarSize, Button},
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_forge::{
    error::ForgeError,
    model::{Item, ItemKind, ItemState},
    provider::{ItemFilter, Provider, RepoPath, StateFilter},
};

use crate::{
    action::{Action, Bound},
    ago::ago_text,
    code::initials,
    errors::error_text,
    loader::source_after,
    strip::{strip_dom, Source},
};

/// The colours of the states (picture 01 to 05).
pub mod colors {
    pub const OPEN: &str = "#2e9e44";
    pub const DONE: &str = "#7a4fb3";
    pub const DRAFT: &str = "#8a8780";
    pub const FAIL: &str = "#c0392b";
}

/// The Material icons the lists draw.
pub mod icons {
    pub const ISSUE_OPEN: &str = "adjust";
    pub const ISSUE_CLOSED: &str = "check_circle";
    pub const CHANGE_OPEN: &str = "call_split";
    pub const CHANGE_MERGED: &str = "call_merge";
    pub const CHANGE_CLOSED: &str = "cancel";
    pub const CHANGE_DRAFT: &str = "edit";
    pub const COMMENTS: &str = "comment";
    pub const WARNING: &str = "warning";

    /// Every name above.
    pub static ALL: [&str; 8] = [
        ISSUE_OPEN,
        ISSUE_CLOSED,
        CHANGE_OPEN,
        CHANGE_MERGED,
        CHANGE_CLOSED,
        CHANGE_DRAFT,
        COMMENTS,
        WARNING,
    ];
}

/// What a list shows.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemsView {
    pub source: Source,
    pub kind: ItemKind,
    pub filter: ItemFilter,
    /// The items loaded so far, in the order the host gave them.
    pub items: Vec<Item>,
    /// The next page to ask for, when the host said there is one.
    pub next_page: Option<u32>,
    pub loading: bool,
    pub error: Option<ForgeError>,
}

impl ItemsView {
    /// Adds the page `more` to this list (the person scrolled to the end). The filter and the
    /// source stay; a number already in the list is not added twice.
    pub fn append(&mut self, more: ItemsView) {
        for item in more.items {
            if !self.items.iter().any(|have| have.number == item.number) {
                self.items.push(item);
            }
        }
        self.next_page = more.next_page;
        self.source = more.source;
        self.error = more.error;
        self.loading = false;
    }
}

/// What to ask for.
#[derive(Debug, Clone)]
pub struct ItemsRequest {
    pub repo: RepoPath,
    pub kind: ItemKind,
    pub filter: ItemFilter,
    /// From 1.
    pub page: u32,
    pub source: Source,
    pub now_ms: i64,
}

/// One page of a list. Blocking: a worker thread calls it.
#[must_use]
pub fn load_items(provider: &mut dyn Provider, request: &ItemsRequest) -> ItemsView {
    let result = provider.items(&request.repo, request.kind, &request.filter, request.page);
    let (items, next_page, error) = match result {
        Ok(page) => (page.items, page.has_next.then(|| request.page.max(1) + 1), None),
        Err(e) => (Vec::new(), None, Some(e)),
    };
    ItemsView {
        source: source_after(&request.source, request.now_ms, provider),
        kind: request.kind,
        filter: request.filter.clone(),
        items,
        next_page,
        loading: false,
        error,
    }
}

/// The icon and colour of an item's state.
#[must_use]
pub fn state_icon(item: &Item) -> (&'static str, &'static str) {
    let draft = item.change.as_ref().is_some_and(|c| c.draft);
    match (item.kind, item.state) {
        (ItemKind::Issue, ItemState::Open) => (icons::ISSUE_OPEN, colors::OPEN),
        (ItemKind::Issue, _) => (icons::ISSUE_CLOSED, colors::DONE),
        (ItemKind::Change, ItemState::Open) if draft => (icons::CHANGE_DRAFT, colors::DRAFT),
        (ItemKind::Change, ItemState::Open) => (icons::CHANGE_OPEN, colors::OPEN),
        (ItemKind::Change, ItemState::Merged) => (icons::CHANGE_MERGED, colors::DONE),
        (ItemKind::Change, ItemState::Closed) => (icons::CHANGE_CLOSED, colors::FAIL),
    }
}

/// `#rrggbb` (with or without the `#`) as three bytes.
fn rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let hex = hex.trim_start_matches('#');
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some((byte(0)?, byte(2)?, byte(4)?))
}

/// The ink on a label of this colour: white on dark, black on light; a colour that is no
/// `rrggbb` gets a grey label with white ink.
#[must_use]
pub fn label_colors(hex: Option<&str>) -> (String, &'static str) {
    match hex.and_then(rgb) {
        Some((r, g, b)) => {
            // The perceived brightness (ITU-R BT.601), 0 to 255.
            let brightness = (299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b)) / 1000;
            let ink = if brightness > 150 { "#000000" } else { "#ffffff" };
            (format!("#{r:02x}{g:02x}{b:02x}"), ink)
        }
        None => (String::from("#8a8780"), "#ffffff"),
    }
}

/// The line under a title: "#412 opened 2 days ago by mia-k", then the milestone.
#[must_use]
pub fn subline(item: &Item, now_ms: i64) -> String {
    let when = |ms: i64| Arg::from(ago_text(now_ms, ms));
    let by = item.author.as_ref().map_or(String::new(), |u| u.login.clone());
    let reference = Arg::from(item.display_ref.as_str());
    let mut line = match item.state {
        ItemState::Merged => t_args(
            "azforge-item-merged",
            &[
                ("ref", reference),
                ("author", Arg::from(by)),
                ("when", when(item.closed_at.unwrap_or(item.updated_at))),
            ],
        ),
        ItemState::Closed => t_args(
            "azforge-item-closed",
            &[("ref", reference), ("when", when(item.closed_at.unwrap_or(item.updated_at)))],
        ),
        ItemState::Open => t_args(
            "azforge-item-opened",
            &[("ref", reference), ("author", Arg::from(by)), ("when", when(item.created_at))],
        ),
    };
    if let Some(milestone) = &item.milestone {
        line.push_str("  -  ");
        line.push_str(&milestone.title);
    }
    line
}

fn label_chip(name: &str, color: Option<&str>) -> Dom {
    let (background, ink) = label_colors(color);
    pieces::text(name.to_string()).with_css(&format!(
        "background: {background}; color: {ink}; font-size: 11px; padding: 1px 8px; \
         border-radius: 9px; margin-left: 6px; flex-shrink: 0;"
    ))
}

fn row(item: &Item, now_ms: i64, bound: &Bound) -> Dom {
    let (icon, color) = state_icon(item);
    let mut head: Vec<Dom> = vec![pieces::text(item.title.clone()).with_css("font-weight: bold; font-size: 15px;")];
    head.extend(item.labels.iter().map(|l| label_chip(&l.name, l.color.as_deref())));
    let body = pieces::column(
        "flex-grow: 1; min-width: 0px;",
        vec![
            pieces::flex_row("flex-wrap: wrap;", head),
            pieces::text(subline(item, now_ms)).with_css("font-size: 12px; color: system:secondary-text; margin-top: 3px;"),
        ],
    );
    let mut tail: Vec<Dom> = item
        .assignees
        .iter()
        .take(3)
        .map(|a| {
            let mut avatar = Avatar::create(AzString::from(initials(&a.login)));
            avatar.size = AvatarSize::Small;
            Dom::create_div().with_css("margin-left: -4px;").with_child(avatar.dom())
        })
        .collect();
    tail.push(
        Dom::create_icon(AzString::from(icons::COMMENTS))
            .with_css("font-size: 16px; margin: 0px 4px 0px 14px; color: system:secondary-text;"),
    );
    tail.push(pieces::text(item.comment_count.to_string()).with_css("font-size: 12px; width: 24px;"));
    let line = pieces::flex_row(
        "padding: 10px 14px; border-bottom: 1px solid system:separator; cursor: pointer;",
        vec![
            Dom::create_icon(AzString::from(icon))
                .with_css(&format!("font-size: 20px; margin-right: 12px; color: {color}; flex-shrink: 0;")),
            body,
            pieces::flex_row("flex-shrink: 0; margin-left: 10px;", tail),
        ],
    );
    bound.clickable(line, &item.title, AccessibilityRole::ListItem, Action::OpenItem(item.number))
}

/// A pill of the state switch; the selected one is filled.
fn state_pill(key: &str, selected: bool, bound: &Bound, state: StateFilter) -> Dom {
    let css = if selected {
        "padding: 5px 14px; margin-right: 6px; border-radius: 14px; font-weight: bold; \
         background: system:accent; color: system:selection-text;"
    } else {
        "padding: 5px 14px; margin-right: 6px; border-radius: 14px; border: 1px solid system:separator;"
    };
    bound.clickable(
        pieces::text(t(key)).with_css(css),
        key,
        AccessibilityRole::PageTab,
        Action::SetState(state),
    )
}

/// The list of issues or of pull requests. `wide` is a desktop window.
#[must_use]
pub fn items_dom(view: &ItemsView, now_ms: i64, wide: bool, bound: &Bound) -> Dom {
    let mut page = vec![strip_dom(&view.source, now_ms)];
    if let Some(error) = &view.error {
        let retry = Button::create(AzString::from(t("azforge-retry")))
            .with_on_click(bound.data_for(Action::Retry), crate::action::on_click)
            .dom();
        page.push(pieces::flex_row(
            "margin-top: 8px; padding: 6px 12px; background: #fbf1dc; border: 1px solid #e3c98b; border-radius: 6px; color: #5c4a14;",
            vec![
                Dom::create_icon(AzString::from(icons::WARNING)).with_css("margin-right: 8px; font-size: 18px;"),
                pieces::text(error_text(error)).with_css("flex-grow: 1;"),
                retry,
            ],
        ));
    }
    let state = view.filter.state;
    let new_key = match view.kind {
        ItemKind::Issue => "azforge-items-new-issue",
        ItemKind::Change => "azforge-items-new-change",
    };
    let new = Button::create(AzString::from(t(new_key)))
        .with_on_click(bound.data_for(Action::NewItem), crate::action::on_click)
        .dom();
    page.push(pieces::flex_row(
        "margin: 12px 0px 8px 0px;",
        vec![
            state_pill("azforge-items-open", state == StateFilter::Open, bound, StateFilter::Open),
            state_pill("azforge-items-closed", state == StateFilter::Closed, bound, StateFilter::Closed),
            state_pill("azforge-items-all", state == StateFilter::All, bound, StateFilter::All),
            Dom::create_div().with_css("flex-grow: 1;"),
            new,
        ],
    ));
    let mut rows: Vec<Dom> = view.items.iter().map(|i| row(i, now_ms, bound)).collect();
    if rows.is_empty() {
        let key = if view.loading {
            "azforge-loading"
        } else if view.kind == ItemKind::Issue {
            "azforge-items-none-issues"
        } else {
            "azforge-items-none-changes"
        };
        rows.push(pieces::text(t(key)).with_css("display: block; padding: 16px; color: system:secondary-text;"));
    }
    page.push(
        Dom::create_div()
            .with_css("background: system:control-background; border: 1px solid system:separator; border-radius: 8px; overflow: hidden;")
            .with_children(DomVec::from_vec(rows)),
    );
    if view.next_page.is_some() {
        page.push(
            Button::create(AzString::from(t("azforge-items-more")))
                .with_on_click(bound.data_for(Action::MoreItems), crate::action::on_click)
                .dom()
                .with_css("margin-top: 10px; align-self: center;"),
        );
    }
    let padding = if wide { "padding: 10px 16px;" } else { "padding: 8px 12px;" };
    pieces::column(padding, page)
}

#[cfg(test)]
#[path = "items_test.rs"]
mod items_test;
