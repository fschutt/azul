//! What the sidebar lists: the open workbooks with their save dots and icons, the sheets, the names and the rail's quick access, and
//! the tags that tell the rows apart.

use std::path::PathBuf;

use azul::widgets::SidebarCollab;

use super::*;

fn state() -> AppState {
    let _words = crate::l10n::in_english();
    AppState::new(PathBuf::from("data"))
}

fn titles(sidebar: &Sidebar) -> Vec<String> {
    sidebar.sections.as_slice().iter().map(|s| s.title.as_str().to_string()).collect()
}

fn rows_of(sidebar: &Sidebar, section: usize) -> Vec<SidebarRow> {
    sidebar.sections.as_slice()[section].rows.as_slice().to_vec()
}

fn sheets(names: &[&str]) -> Vec<crate::engine::SheetInfo> {
    names
        .iter()
        .map(|n| crate::engine::SheetInfo {
            name: (*n).to_string(),
            color: None,
            hidden: false,
        })
        .collect()
}

#[test]
fn the_sidebar_starts_with_the_open_workbooks_and_their_new_row_and_nothing_else_before_a_snapshot() {
    let _words = crate::l10n::in_english();
    let sidebar = build(&state(), &RefAny::new(()));
    assert_eq!(titles(&sidebar), vec!["Open documents"]);
    let rows = rows_of(&sidebar, 0);
    assert_eq!(rows.len(), 2, "the blank workbook and the New row");
    assert_eq!(rows[1].label.as_str(), "New or open");
    assert_eq!(rows[1].tag, docs::NEW_TAG);
    assert_eq!(rows[0].tag, docs::doc_tag(0));
    assert!(rows[0].selected, "the workbook on screen is the selected row");
}

#[test]
fn every_open_workbook_is_a_row_and_only_news_is_marked_on_it() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.doc.title = "Budget".to_string();
    s.blank = false;
    assert!(s.make_room("prices", || Ok(std::sync::mpsc::channel().0)));
    s.doc.title = "Prices".to_string();
    s.blank = false;
    s.set_collab("prices", true);
    let rows = rows_of(&build(&s, &RefAny::new(())), 0);
    assert_eq!(rows.len(), 3, "two workbooks and the New row");
    assert_eq!(rows[0].label.as_str(), "Budget");
    assert_eq!(rows[1].label.as_str(), "Prices");
    assert!(!rows[0].selected && rows[1].selected);
    assert!(rows[0].has_pie() && rows[1].has_pie(), "a saved workbook carries the green dot on its icon");
    assert!(rows[0].pie_tone == azul::widgets::PieTone::Good && rows[1].pie_tone == azul::widgets::PieTone::Good);
    assert_eq!(rows[0].collab, SidebarCollab::None, "a workbook that is not shared carries no invitation");
    assert_eq!(rows[1].collab, SidebarCollab::On, "a shared one carries the people glyph");
    assert!(rows[0].tooltip.as_str().starts_with("Budget, "), "the state stays in the name the rail and a long press say: {}", rows[0].tooltip.as_str());
    assert!(rows[0].is_rail_button() && rows[1].is_rail_button(), "the rail keeps the workbooks' icons");
}

#[test]
fn the_sheets_of_the_shown_workbook_are_a_section_with_the_shown_sheet_selected_and_hidden_ones_left_out() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let mut book = sheets(&["Budget", "Prices", "Archive"]);
    book[1].hidden = true;
    let snapshot = crate::worker::Snapshot {
        sheets: book,
        ..crate::worker::Snapshot::default()
    };
    s.cache = std::sync::Arc::new(crate::ViewCache::of(snapshot));
    s.sheet = 2;
    let sidebar = build(&s, &RefAny::new(()));
    assert_eq!(titles(&sidebar), vec!["Open documents", "Sheets"]);
    let rows = rows_of(&sidebar, 1);
    let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(labels, vec!["Budget", "Archive", "New sheet"], "the shown workbook's sheets, and the row that adds one");
    assert_eq!(rows[0].tag, sheet_tag(0));
    assert_eq!(rows[1].tag, sheet_tag(2), "a row keeps the sheet's own index");
    assert_eq!(rows[2].tag, NEW_SHEET_TAG);
    assert!(!rows[0].selected && rows[1].selected && !rows[2].selected);
}

#[test]
fn the_defined_names_are_a_section_of_their_own() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let snapshot = crate::worker::Snapshot {
        sheets: sheets(&["Budget"]),
        names: vec![crate::engine::DefinedName {
            name: "total".to_string(),
            scope: None,
            formula: "='Budget'!$B$9".to_string(),
        }],
        ..crate::worker::Snapshot::default()
    };
    s.cache = std::sync::Arc::new(crate::ViewCache::of(snapshot));
    let sidebar = build(&s, &RefAny::new(()));
    assert_eq!(titles(&sidebar), vec!["Open documents", "Sheets", "Names"]);
    let rows = rows_of(&sidebar, 2);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label.as_str(), "total");
    assert_eq!(rows[0].tag, name_tag(0));
}

#[test]
fn the_tags_of_the_documents_the_sheets_and_the_names_never_meet() {
    assert_eq!(sheet_of_tag(sheet_tag(0)), Some(0));
    assert_eq!(sheet_of_tag(sheet_tag(MAX_ROWS - 1)), Some(MAX_ROWS - 1));
    assert_eq!(sheet_of_tag(sheet_tag(MAX_ROWS)), None, "one past the cap is nobody's");
    assert_eq!(name_of_tag(name_tag(3)), Some(3));
    assert_eq!(name_of_tag(sheet_tag(3)), None);
    assert_eq!(sheet_of_tag(name_tag(3)), None);
    assert_eq!(sheet_of_tag(docs::doc_tag(0)), None);
    assert_eq!(name_of_tag(docs::NEW_TAG), None);
    assert!(sheet_tag(MAX_ROWS - 1) < name_tag(0), "the sheets end before the names begin");
}

#[test]
fn the_rails_quick_access_ends_with_the_chart_nearest_the_thumb() {
    let _words = crate::l10n::in_english();
    let sidebar = build(&state(), &RefAny::new(()));
    let quick = sidebar.quick_access.as_slice();
    assert_eq!(quick.len(), 5, "fill, percent, undo, the function catalogue and the chart");
    assert_eq!(quick.len(), QUICK.len());
    assert_eq!(quick.first().map(|q| q.label.as_str()), Some("Fill color"));
    assert_eq!(quick.last().map(|q| q.label.as_str()), Some("Chart"));
    assert!(quick.iter().all(|q| q.tag < 1000), "tags below the limit");
}

#[test]
fn only_the_fill_shows_the_colour_it_applies_under_its_icon() {
    let _words = crate::l10n::in_english();
    let sidebar = build(&state(), &RefAny::new(()));
    for (quick, action) in QUICK.iter().zip(sidebar.quick_access.as_slice()) {
        assert_eq!(action.swatch.into_option().is_some(), quick.swatch().is_some(), "{quick:?}");
    }
    assert!(Quick::Fill.swatch().is_some());
    assert!(Quick::Percent.swatch().is_none());
}

#[test]
fn every_quick_action_has_its_own_tag_runs_the_ribbons_command_and_is_decoded_back() {
    for (i, a) in QUICK.iter().enumerate() {
        assert_eq!(Quick::of_tag(a.tag()), Some(*a));
        assert!(a.key().starts_with("azsheets-quick-"));
        for b in &QUICK[i + 1..] {
            assert_ne!(a.tag(), b.tag());
        }
    }
    assert_eq!(Quick::of_tag(0), None);
    assert_eq!(Quick::Undo.action(), Action::Undo);
    assert_eq!(Quick::Chart.action(), Action::Chart);
    assert_eq!(Quick::Percent.action(), Action::FormatPercent);
    assert_eq!(Quick::Fill.action(), Action::FillYellow);
    assert_eq!(Quick::Function.action(), Action::InsertFunction, "the function catalogue left the band for the rail");
}

#[test]
fn nothing_stands_twice_on_one_screen_no_quick_action_runs_the_sum_of_the_bands_quadrant() {
    assert!(QUICK.iter().all(|quick| quick.action() != Action::AutoSum));
}

#[test]
fn a_short_phone_keeps_the_last_quick_buttons_and_the_chart_stays_at_every_height() {
    let _words = crate::l10n::in_english();
    let note = azul_appkit::rail_budget_rules::RailNote::default();
    let names = |budget: usize| -> Vec<String> {
        azul_appkit::rail_budget::fit_to(build(&state(), &RefAny::new(())), 0, budget, "AzSheets", &note)
            .quick_access
            .as_slice()
            .iter()
            .map(|q| q.label.as_str().to_string())
            .collect()
    };
    assert_eq!(names(5).len(), 5, "a Pixel 8 (five): all");
    assert_eq!(names(3), ["Undo", "Insert function", "Chart"]);
    assert_eq!(names(1), ["Chart"]);
    assert!(names(0).is_empty());
}

#[test]
fn the_shown_workbooks_save_is_the_dot_on_its_icon_and_there_is_no_status_slot() {
    use azul::widgets::PieTone;
    let _words = crate::l10n::in_english();
    let mut s = state();
    let sidebar = build(&s, &RefAny::new(()));
    assert!(sidebar.statuses.as_slice().is_empty(), "the save is not a status beside the list");
    let tone = |s: &AppState| rows_of(&build(s, &RefAny::new(())), 0)[0].pie_tone;
    assert_eq!(tone(&s), PieTone::Good, "saved: green");
    s.doc.dirty = true;
    assert_eq!(tone(&s), PieTone::Warning, "changes waiting: yellow");
    s.saving = 1;
    assert_eq!(tone(&s), PieTone::Warning, "being written: yellow");
    s.saving = 0;
    s.save_failed = true;
    assert_eq!(tone(&s), PieTone::Danger, "the write failed: red");
}

#[test]
fn the_sidebar_starts_where_the_state_says() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.sidebar = SidebarState::Expanded;
    assert_eq!(build(&s, &RefAny::new(())).state, SidebarState::Expanded);
    s.sidebar = SidebarState::Rail;
    assert_eq!(build(&s, &RefAny::new(())).state, SidebarState::Rail);
}

#[test]
fn the_drawer_of_a_phone_closes_after_a_choice_and_a_desktops_sidebar_stays() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.sidebar = SidebarState::Expanded;
    s.phone = true;
    after_choice(&mut s);
    assert_eq!(s.sidebar, SidebarState::Rail);
    s.sidebar = SidebarState::Expanded;
    s.phone = false;
    after_choice(&mut s);
    assert_eq!(s.sidebar, SidebarState::Expanded);
}

#[test]
fn the_sheets_end_with_the_row_that_adds_one_and_each_sheet_has_a_pen_that_opens_its_quick_actions() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let snapshot = crate::worker::Snapshot { sheets: sheets(&["Budget", "Prices"]), ..crate::worker::Snapshot::default() };
    s.cache = std::sync::Arc::new(crate::ViewCache::of(snapshot));
    for phone in [false, true] {
        s.phone = phone;
        let rows = rows_of(&build(&s, &RefAny::new(())), 1);
        assert_eq!(rows.len(), 3, "the sheets and the new-sheet row, phone {phone}");
        assert_eq!(rows[2].label.as_str(), "New sheet");
        assert_eq!(rows[2].tag, NEW_SHEET_TAG);
        assert_eq!(rows[2].icon.as_str(), "add", "the plus is the row's icon");
        assert!(!rows[2].is_rail_button(), "the rail keeps the workbooks, not a plus");
        for row in &rows[..2] {
            assert_eq!(row.status_icon.as_str(), "edit", "each sheet has a pen");
            assert_eq!(row.status_tip.as_str(), "Edit sheet");
        }
    }
    assert!(sheet_of_tag(NEW_SHEET_TAG).is_none() && name_of_tag(NEW_SHEET_TAG).is_none(), "no sheet and no name has that tag");
}
