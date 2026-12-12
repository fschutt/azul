use std::sync::Arc;

use azul_forge::{
    error::ForgeError,
    github::GithubProvider,
    http::Session,
    model::{ChangeInfo, Label, Milestone, User},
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

fn ask(kind: ItemKind, state: StateFilter) -> ItemsRequest {
    ItemsRequest {
        repo: RepoPath::new("acme", "payments-api"),
        kind,
        filter: ItemFilter { state, ..ItemFilter::default() },
        page: 1,
        source: Source::Public { host: String::from("github.com"), quota: None },
        now_ms: now(),
    }
}

fn numbers(view: &ItemsView) -> Vec<u64> {
    view.items.iter().map(|i| i.number).collect()
}

fn item(kind: ItemKind, state: ItemState, draft: bool) -> Item {
    Item {
        kind,
        state,
        change: (kind == ItemKind::Change).then(|| ChangeInfo { draft, ..ChangeInfo::default() }),
        ..Item::default()
    }
}

#[test]
fn every_state_has_its_own_icon_and_colour() {
    let issue = |state| state_icon(&item(ItemKind::Issue, state, false));
    assert_eq!(issue(ItemState::Open), (icons::ISSUE_OPEN, colors::OPEN));
    assert_eq!(issue(ItemState::Closed), (icons::ISSUE_CLOSED, colors::DONE));
    let change = |state, draft| state_icon(&item(ItemKind::Change, state, draft));
    assert_eq!(change(ItemState::Open, false), (icons::CHANGE_OPEN, colors::OPEN));
    assert_eq!(change(ItemState::Open, true), (icons::CHANGE_DRAFT, colors::DRAFT));
    assert_eq!(change(ItemState::Merged, false), (icons::CHANGE_MERGED, colors::DONE));
    assert_eq!(change(ItemState::Closed, false), (icons::CHANGE_CLOSED, colors::FAIL));
}

#[test]
fn a_draft_that_was_merged_is_merged() {
    let both = item(ItemKind::Change, ItemState::Merged, true);
    assert_eq!(state_icon(&both).0, icons::CHANGE_MERGED);
}

#[test]
fn ink_follows_the_brightness_of_the_label() {
    assert_eq!(label_colors(Some("d73a4a")), (String::from("#d73a4a"), "#ffffff"));
    assert_eq!(label_colors(Some("#fbca04")), (String::from("#fbca04"), "#000000"));
    assert_eq!(label_colors(Some("FFFFFF")).1, "#000000");
    assert_eq!(label_colors(Some("000000")).1, "#ffffff");
}

#[test]
fn a_colour_that_is_no_colour_is_a_grey_label() {
    let grey = (String::from("#8a8780"), "#ffffff");
    assert_eq!(label_colors(None), grey);
    assert_eq!(label_colors(Some("")), grey);
    assert_eq!(label_colors(Some("red")), grey);
    assert_eq!(label_colors(Some("12345")), grey);
    assert_eq!(label_colors(Some("1234567")), grey);
    assert_eq!(label_colors(Some("gg0000")), grey);
    // Not a char boundary at the cut: no panic, a grey label.
    assert_eq!(label_colors(Some("aaaaaé")), grey);
}

#[test]
fn the_line_under_a_title_for_each_state() {
    let _words = in_english();
    let mut open = item(ItemKind::Issue, ItemState::Open, false);
    open.display_ref = String::from("#412");
    open.author = Some(User { login: String::from("mia-k"), ..User::default() });
    open.created_at = now() - 2 * 24 * 3_600_000;
    assert_eq!(subline(&open, now()), "#412 opened 2 days ago by mia-k");
    open.milestone = Some(Milestone { title: String::from("v1.15"), ..Milestone::default() });
    assert_eq!(subline(&open, now()), "#412 opened 2 days ago by mia-k  -  v1.15");

    let mut merged = item(ItemKind::Change, ItemState::Merged, false);
    merged.display_ref = String::from("!420");
    merged.author = Some(User { login: String::from("mia-k"), ..User::default() });
    merged.closed_at = Some(now() - 9 * 24 * 3_600_000);
    assert_eq!(subline(&merged, now()), "!420 by mia-k was merged 1 week ago");

    let mut closed = item(ItemKind::Issue, ItemState::Closed, false);
    closed.display_ref = String::from("#380");
    closed.updated_at = now() - 3_600_000;
    assert_eq!(subline(&closed, now()), "#380 was closed 1 hour ago");
}

#[test]
fn an_item_without_an_author_does_not_crash_the_line() {
    let _words = in_english();
    let mut open = item(ItemKind::Issue, ItemState::Open, false);
    open.display_ref = String::from("#1");
    assert!(subline(&open, now()).starts_with("#1 opened"));
}

#[test]
fn the_open_issues_of_the_pictures() {
    let view = load_items(&mut provider(), &ask(ItemKind::Issue, StateFilter::Open));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(numbers(&view), vec![412, 409, 401, 398, 391, 377, 366]);
    assert_eq!(view.next_page, None);
    assert!(view.items.iter().all(|i| i.kind == ItemKind::Issue));
    let first = &view.items[0];
    assert_eq!(first.title, "Retry storms when ledger returns 503");
    assert_eq!(first.comment_count, 6);
    assert_eq!(first.assignees.len(), 2);
    assert_eq!(first.milestone.as_ref().map(|m| m.title.as_str()), Some("v1.15"));
    let names: Vec<&str> = first.labels.iter().map(|l: &Label| l.name.as_str()).collect();
    assert_eq!(names, vec!["bug", "k8s"]);
}

#[test]
fn the_closed_issues_and_all_of_them() {
    let closed = load_items(&mut provider(), &ask(ItemKind::Issue, StateFilter::Closed));
    assert_eq!(numbers(&closed), vec![380, 372, 360]);
    assert!(closed.items.iter().all(|i| i.state == ItemState::Closed));
    let all = load_items(&mut provider(), &ask(ItemKind::Issue, StateFilter::All));
    assert_eq!(all.items.len(), 10);
}

#[test]
fn the_pull_requests_have_their_own_states() {
    let open = load_items(&mut provider(), &ask(ItemKind::Change, StateFilter::Open));
    assert_eq!(numbers(&open), vec![431, 430, 428, 427]);
    assert!(open.items.iter().all(|i| i.kind == ItemKind::Change));
    let draft = open.items.iter().find(|i| i.number == 430);
    assert!(draft.and_then(|i| i.change.as_ref()).is_some_and(|c| c.draft));
    let closed = load_items(&mut provider(), &ask(ItemKind::Change, StateFilter::Closed));
    assert_eq!(numbers(&closed), vec![420, 415, 410]);
    let state = |n: u64| closed.items.iter().find(|i| i.number == n).map(|i| i.state);
    assert_eq!(state(420), Some(ItemState::Merged));
    assert_eq!(state(410), Some(ItemState::Closed));
}

#[test]
fn a_label_filter_reaches_the_host() {
    let mut asked = ask(ItemKind::Issue, StateFilter::Open);
    asked.filter.labels = vec![String::from("good first issue")];
    let view = load_items(&mut provider(), &asked);
    assert_eq!(numbers(&view), vec![366]);
}

#[test]
fn the_strip_of_a_live_list_gets_the_quota_and_the_time() {
    let mut asked = ask(ItemKind::Issue, StateFilter::Open);
    asked.source = Source::Live {
        host: String::from("github.com"),
        login: String::from("acme-dev"),
        via_cli: false,
        loaded_ms: 0,
        quota: None,
    };
    let view = load_items(&mut provider(), &asked);
    match view.source {
        Source::Live { loaded_ms, quota, .. } => {
            assert_eq!(loaded_ms, now());
            assert!(quota.is_some());
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_missing_repository_is_an_error_not_an_empty_list() {
    let mut asked = ask(ItemKind::Issue, StateFilter::Open);
    asked.repo = RepoPath::new("acme", "nope");
    let view = load_items(&mut provider(), &asked);
    assert_eq!(view.error, Some(ForgeError::NotFound));
    assert!(view.items.is_empty());
}

#[test]
fn the_next_page_is_added_without_a_repeat() {
    let mut first = load_items(&mut provider(), &ask(ItemKind::Issue, StateFilter::Open));
    let mut more = first.clone();
    more.items.truncate(3);
    more.next_page = Some(3);
    first.append(more);
    assert_eq!(first.items.len(), 7, "a number that is in the list is not added twice");
    assert_eq!(first.next_page, Some(3));
    let mut other = first.clone();
    other.items = vec![Item { number: 9999, ..Item::default() }];
    other.next_page = None;
    first.append(other);
    assert_eq!(first.items.len(), 8);
    assert_eq!(first.next_page, None);
    assert!(!first.loading);
}

#[test]
fn the_icons_are_material_icons() {
    let names: Vec<&str> = material_icons::ALL_ICONS.iter().map(material_icons::icon_to_html_name).collect();
    let mut seen = std::collections::HashSet::new();
    for icon in icons::ALL {
        assert!(names.contains(&icon), "{icon} is no Material icon");
        assert!(seen.insert(icon), "{icon} twice");
    }
}

#[test]
fn the_source_draws_icons_from_the_icons_module() {
    let source = include_str!("items.rs");
    let code = source.split("#[cfg(test)]").next().unwrap_or(source);
    assert!(!code.contains("create_icon(AzString::from(\""), "draw an icon of the icons module");
}
