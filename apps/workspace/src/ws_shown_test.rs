use std::path::PathBuf;

use azul_appkit::sidebar_rules;
use azworkspace_core::{
    admin_model::{sample, Workspace},
    limits::Limits,
    wants::Wants,
};

use super::*;
use crate::{ws::Services, ws_nav::SECTION_COUNT};

fn window_for(wants: &[Want], workspace: Workspace) -> Ws {
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), workspace, Limits::default(), Services::sample(), None);
    ws.workspace.wants = Wants::of(wants);
    ws
}

/// Whoever wants mail and a website: a shop.
static SHOP: &[Want] = &[Want::Office, Want::Website];

fn new_one(wants: &[Want]) -> Ws {
    window_for(wants, Workspace::default())
}

/// The rows of the sidebar as names: a section, and behind a dot the views under it that have a row.
fn rows(ws: &Ws) -> Vec<String> {
    let lines = ws.lines();
    let pages = ws_nav::pages(&[Level::Ok; SECTION_COUNT], |section| ws.views_of(section), str::to_string);
    let name = |row: &Row| match ws_nav::of_tag(row.tag) {
        Some((section, None)) => section.name().to_string(),
        Some((section, Some(number))) => format!("{}.{:?}", section.name(), ws.views_of(section)[number]).to_lowercase(),
        None => "all".to_string(),
    };
    let _words = crate::l10n::in_english();
    listed(ws, &lines, sidebar_rules::tree(&pages, (ws.section.index(), ws.tab), false)).iter().map(name).collect()
}

fn sections(ws: &Ws) -> Vec<&'static str> {
    names(ws)
}

/// The table: what each answer finds in the sidebar of an empty workspace.
#[test]
fn an_empty_workspace_lists_what_fits_the_person() {
    assert_eq!(sections(&new_one(&[])), ["overview", "domains", "settings"]);
    assert_eq!(sections(&new_one(SHOP)), ["overview", "domains", "mail", "pages", "people", "settings"]);
    assert_eq!(sections(&new_one(&[Want::Software])), ["overview", "domains", "pages", "databases", "servers", "runners", "updates", "settings"]);
    assert_eq!(sections(&new_one(&[Want::Everything])).len(), SECTION_COUNT);
}

#[test]
fn a_shop_has_a_short_sidebar() {
    let rows = rows(&new_one(SHOP));
    assert!(rows.len() <= 14, "{rows:?}");
    assert!(rows.iter().any(|row| row == "all"));
    for quiet in ["servers", "runners", "databases", "mail.sending", "domains.names", "pages.sitekeys", "settings.storage"] {
        assert!(!rows.iter().any(|row| row == quiet), "{quiet} in {rows:?}");
    }
}

#[test]
fn whoever_wants_everything_sees_every_row_and_no_row_that_shows_all() {
    let ws = new_one(&[Want::Everything]);
    let all: usize = Section::all().map(|section| ws.views_of(section).len()).sum();
    let rows = rows(&ws);
    assert!(rows.len() >= all, "{} of {all}", rows.len());
    assert!(!rows.iter().any(|row| row == "all"));
}

#[test]
fn an_area_with_something_in_it_is_always_listed() {
    let answers: [&[Want]; 4] = [&[], SHOP, &[Want::Office], &[Want::Software]];
    for wants in answers {
        let listed = sections(&window_for(wants, sample()));
        for area in ["servers", "domains", "mail", "people"] {
            assert!(listed.contains(&area), "{area} for {wants:?}");
        }
    }
}

#[test]
fn a_shop_finds_updates_in_its_sidebar_when_there_are_some() {
    let mut ws = new_one(SHOP);
    assert!(!sections(&ws).contains(&"updates"));
    ws.updates_ready = 2;
    assert!(sections(&ws).contains(&"updates"));
}

#[test]
fn a_link_leads_into_an_area_that_is_not_listed_and_lists_it() {
    let mut ws = new_one(&[Want::Office]);
    ws.open_section(Section::Runners);
    ws.tab = ws.views().iter().position(|view| *view == View::Stores).unwrap_or(0);
    let rows = rows(&ws);
    assert!(rows.iter().any(|row| row == "runners") && rows.iter().any(|row| row == "runners.stores"), "{rows:?}");
}

#[test]
fn what_needs_a_look_is_listed_for_everybody() {
    let mut line = crate::ws_lines::lines(&sample(), 0).into_iter().next().unwrap_or_else(|| Line {
        id: "alert:disk".to_string(),
        level: Level::Fail,
        source: String::new(),
        words: azworkspace_core::words::Words::new("azworkspace-level-fail"),
        fix: None,
        place: Place::Alerts,
    });
    (line.level, line.place) = (Level::Fail, Place::Alerts);
    let ws = new_one(SHOP);
    let alerts = ws.views_of(Section::Overview).iter().position(|view| *view == View::Alerts).unwrap_or(0);
    assert!(!lists_view(&ws, &[], Section::Overview, alerts));
    assert!(lists_view(&ws, &[line.clone()], Section::Overview, alerts));
    line.place = Place::Runners;
    assert!(!lists(&ws, &[], Section::Runners));
    assert!(lists(&ws, &[line], Section::Runners));
}

#[test]
fn show_all_lists_everything_until_it_is_pressed_again() {
    let mut ws = new_one(SHOP);
    let few = rows(&ws).len();
    ws.listed = ws.listed.other();
    let all = rows(&ws);
    assert!(all.len() > few && all.iter().any(|row| row == "servers.versions"));
    assert_eq!(all.last().map(String::as_str), Some("all"), "the way back is at the same place");
    ws.listed = ws.listed.other();
    assert_eq!(rows(&ws).len(), few);
}

#[test]
fn the_row_of_a_section_opens_the_first_view_that_is_listed() {
    let ws = new_one(SHOP);
    let first = |section: Section| ws.views_of(section)[first_view(&ws, section)];
    assert_eq!((first(Section::Settings), first(Section::Updates), first(Section::Mail)), (View::General, View::Updates, View::Mail));
    let ws = new_one(&[Want::Everything]);
    assert_eq!(first_view(&ws, Section::Settings), 0);
}
