//! The pure rules of AzSheets' root: the range as the File band says it and as the name box reads it, where a defined name points,
//! and what a save covers.

use std::sync::atomic::{AtomicUsize, Ordering};

use azul_storage::{ByteRange, DriveError, ListPage, ListRequest, ObjectInfo};

use super::*;

fn cell(row: u32, column: u32) -> CellGridCellRef {
    CellGridCellRef { row, column }
}

fn book(names: &[&str]) -> Vec<SheetInfo> {
    names
        .iter()
        .map(|n| SheetInfo {
            name: (*n).to_string(),
            color: None,
            hidden: false,
        })
        .collect()
}

#[test]
fn the_band_says_a_range_with_a_colon_and_no_spaces_and_a_cell_alone() {
    assert_eq!(range_text(CellArea::spanning(0, 3, 2, 9, 4)), "B3:D9");
    assert_eq!(range_text(CellArea::cell(CellAddr::new(0, 7, 2))), "B7");
    assert_eq!(range_text(CellArea::spanning(0, 1, 1, 1, 1)), "A1");
}

#[test]
fn the_name_box_reads_the_range_the_band_says_and_the_colon_form() {
    let sheets = book(&["Budget", "Prices"]);
    let expected = Some((0, CellGridRange { first: cell(2, 1), last: cell(8, 3) }));
    assert_eq!(parse_reference("B3:D9", &sheets, 0), expected, "the band's own words");
    assert_eq!(parse_reference("B3:D9", &sheets, 0), expected);
    assert_eq!(parse_reference("  B3 \u{2013} D9 ", &sheets, 0), expected, "an en dash, spaces around");
    assert_eq!(
        parse_reference("Prices!C3 - a1", &sheets, 0),
        Some((1, CellGridRange { first: cell(0, 0), last: cell(2, 2) })),
        "a sheet by name, the corners in any order"
    );
    assert_eq!(parse_reference("B3 - ", &sheets, 0), None);
    assert_eq!(parse_reference("total", &sheets, 0), None, "a name, not a reference");
}

#[test]
fn a_range_the_band_shows_is_a_range_the_name_box_takes_back() {
    let sheets = book(&["Budget"]);
    for area in [CellArea::spanning(0, 3, 2, 9, 4), CellArea::cell(CellAddr::new(0, 7, 2)), CellArea::spanning(0, 1, 1, 20, 30)] {
        let shown = range_text(area);
        let (sheet, range) = parse_reference(&shown, &sheets, 0).expect(&shown);
        assert_eq!(sheet, 0);
        assert_eq!(to_area(0, range), area, "{shown}");
    }
}

#[test]
fn a_defined_name_points_at_the_range_its_formula_names() {
    let sheets = book(&["Budget", "Prices"]);
    assert_eq!(
        name_target("='Budget'!$B$3:$B$9", &sheets, 1),
        Some((0, CellGridRange { first: cell(2, 1), last: cell(8, 1) }))
    );
    assert_eq!(
        name_target("=Prices!$C$2", &sheets, 0),
        Some((1, CellGridRange { first: cell(1, 2), last: cell(1, 2) }))
    );
    assert_eq!(
        name_target("=$A$1", &sheets, 1),
        Some((1, CellGridRange { first: cell(0, 0), last: cell(0, 0) })),
        "no sheet named: the sheet on screen"
    );
    assert_eq!(name_target("=SUM(A1:A3)", &sheets, 0), None, "a calculation");
    assert_eq!(name_target("=0.2", &sheets, 0), None, "a constant");
    assert_eq!(name_target("='Other'!$A$1", &sheets, 0), None, "a sheet that is not there");
}

#[test]
fn a_save_covers_the_changes_sent_before_it_and_not_the_ones_after_it() {
    // message 7 is the save
    assert!(!dirty_after_save(0, 7), "nothing ever changed");
    assert!(!dirty_after_save(5, 7), "the last change went before the save");
    assert!(!dirty_after_save(7, 7), "a save is not its own change");
    assert!(dirty_after_save(8, 7), "a change sent while the write was on its way is still to be written");
}

#[test]
fn the_grid_is_laid_out_at_the_persons_zoom_times_the_systems_text_size() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(PathBuf::from("/tmp/azsheets-test"));
    assert!((s.grid_zoom() - 1.0).abs() < 1e-6, "100 % at the normal text size");
    s.zoom = 150;
    assert!((s.grid_zoom() - 1.5).abs() < 1e-6, "the person's zoom alone");
    s.text_scale = 2.0;
    assert!((s.grid_zoom() - 3.0).abs() < 1e-6, "twice the text size doubles it");
    s.text_scale = 100.0;
    assert!((s.grid_zoom() - 4.5).abs() < 1e-6, "a text size past 3.0 is held to 3.0");
    s.text_scale = 0.0;
    assert!((s.grid_zoom() - 0.75).abs() < 1e-6, "and one under 0.5 to 0.5");
    // the rows the window shows follow the zoom: twice the zoom, half the rows
    let mut a = AppState::new(PathBuf::from("/tmp/azsheets-test"));
    a.window = (1280.0, 800.0);
    let one = a.window_cells();
    a.text_scale = 2.0;
    let two = a.window_cells();
    assert!(two.0 < one.0 && two.1 < one.1, "{one:?} then {two:?}");
}

use crate::engine::SheetEngine;

/// A workbook the engine made and saved: `rows` rows of numbers.
fn workbook_of(rows: i32) -> Vec<u8> {
    let mut engine = IronCalcEngine::new_empty();
    for row in 1..=rows {
        engine.set_cell_input(CellAddr::new(0, row, 1), &row.to_string()).unwrap();
    }
    engine.save_xlsx().unwrap()
}

#[test]
fn a_light_workbook_gets_no_first_picture_and_a_file_that_is_no_workbook_is_refused() {
    let light = workbook_of(20);
    assert!(first_look(&light, None).unwrap().is_none(), "the engine answers before a picture would help");
    assert!(first_look(b"not a zip", None).is_err());
}

#[test]
fn what_a_job_says_it_does_is_named_for_the_status_line() {
    let _words = crate::l10n::in_english();
    let list = Job::List { drive: Arc::new(LocalDrive::new(std::env::temp_dir())) };
    assert_eq!((job_label(&list).0, job_label(&list).2), ("kit-job-opening", job_ui::How::Quiet));
    let import = Job::Import { path: PathBuf::from("/some/where/budget.xlsx"), in_place: false };
    assert_eq!(job_label(&import), ("kit-job-opening", String::from("budget.xlsx"), job_ui::How::Cancellable));
    let write = Job::Write { drive: Arc::new(LocalDrive::new(std::env::temp_dir())), key: String::from("exports/budget.pdf"), bytes: Vec::new() };
    assert_eq!(job_label(&write), ("kit-job-exporting", String::from("budget.pdf"), job_ui::How::Fixed));
}

#[test]
fn a_stopped_job_is_a_sentence_of_the_kit() {
    let _words = crate::l10n::in_english();
    let board = Board::default();
    let (id, token) = board.start("kit-job-opening", "a.xlsx", None);
    assert!(stopped(&token).is_ok());
    board.cancel(id);
    let said = stopped(&token).unwrap_err();
    assert_eq!(said, Text::from(Phrase::new("kit-job-cancelled")));
}

#[test]
fn a_save_is_a_job_that_leaves_the_board_when_its_message_is_answered() {
    let _words = crate::l10n::in_english();
    let mut state = AppState::new(std::env::temp_dir());
    let (job, _) = state.board.start_fixed("kit-job-saving", "book");
    state.engine_jobs.push((7, job));
    assert_eq!(state.board.line().map(|l| l.can_cancel), Some(false));
    state.finish_engine_job(8);
    assert_eq!(state.board.running(), 1, "another message's answer does not end it");
    state.finish_engine_job(7);
    assert_eq!(state.board.running(), 0);
    assert!(state.engine_jobs.is_empty());
}

/// The save stayed on its way for ever, and a workbook waits for its save before it closes.
#[test]
fn a_save_whose_engine_stopped_is_a_failed_one_and_no_longer_on_its_way() {
    let _words = crate::l10n::in_english();
    let (reply, replies) = std::sync::mpsc::channel::<Reply>();
    drop(reply);
    assert!(matches!(answer_to(&replies, 7, Post::None), Answer::Lost { seq: 7 }));

    let mut s = AppState::new(std::path::PathBuf::from("data"));
    s.engine = Some(std::sync::mpsc::channel().0);
    s.doc.title = "Budget".into();
    s.pending = HashMap::from([(6, Pending::Other), (7, Pending::Saved), (8, Pending::Kept)]);
    (s.in_flight, s.saving, s.close_after_save, s.doc.dirty) = (3, 2, true, true);
    s.answer_lost(7);
    assert_eq!((s.in_flight, s.saving, s.save_failed, s.close_after_save), (2, 1, true, false));
    assert!(s.engine.is_none(), "no other message is sent to it");
    assert!(s.message.contains("Budget"), "it can be one that is not on screen: {}", s.message);
    s.answer_lost(7);
    assert_eq!((s.in_flight, s.saving), (2, 1), "one message is counted once");
    s.answer_lost(8);
    s.answer_lost(6);
    assert_eq!((s.in_flight, s.saving, s.doc.dirty), (0, 0, true), "what is not written is still not written");
}

/// What `close_book` asks at `now` for a workbook with changes that nothing can write.
fn close_at(s: &mut AppState, id: &str, now: Instant) -> CloseUnsaved {
    let told = s.still_told(id, now);
    // the write that is tried says that there is no engine
    s.message = t("azsheets-engine-not-running");
    s.close_unsaved(id, told, now)
}

/// The same, long after everything before it.
fn close(s: &mut AppState, id: &str) -> CloseUnsaved {
    let last = s.told_unsaved.as_ref().map_or_else(Instant::now, |told| told.since);
    close_at(s, id, last + READ_IN * 5)
}

/// The message says to close the workbook, and the workbook stayed however often the person did.
#[test]
fn a_workbook_whose_engine_stopped_closes_when_the_person_closes_it_again() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(std::path::PathBuf::from("data"));
    let id = s.doc.id.clone();
    s.doc.title = "Budget".into();
    (s.doc.dirty, s.kept, s.last_change) = (true, 3, 5);
    s.engine = Some(std::sync::mpsc::channel().0);
    for _ in 0..2 {
        assert_eq!(close(&mut s, &id), CloseUnsaved::Stays, "its engine can still save it");
    }
    s.engine = None;
    assert_eq!(close(&mut s, &id), CloseUnsaved::Stays);
    assert!(s.message.contains("Budget"), "{}", s.message);
    assert_eq!(close(&mut s, &id), CloseUnsaved::Goes);
}

#[test]
fn a_second_close_counts_only_while_the_sentence_is_on_screen() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(std::path::PathBuf::from("data"));
    let id = s.doc.id.clone();
    (s.doc.dirty, s.last_change) = (true, 5);
    for other in ["", "another sentence"] {
        assert_eq!(close(&mut s, &id), CloseUnsaved::Stays);
        s.message = other.into();
        assert_eq!(close(&mut s, &id), CloseUnsaved::Stays, "after {other:?}");
        s.message.clear();
    }
    assert_eq!(close(&mut s, &id), CloseUnsaved::Stays);
    assert_eq!(close(&mut s, "another one"), CloseUnsaved::Stays);
    assert_eq!(close(&mut s, &id), CloseUnsaved::Stays, "the last close was for another workbook");
}

/// A double click on Close, and Enter held on it: the second one came before anybody could read the sentence, and the work was gone.
#[test]
fn a_close_that_comes_at_once_is_no_answer_and_a_held_key_never_gets_through() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(std::path::PathBuf::from("data"));
    let id = s.doc.id.clone();
    (s.doc.dirty, s.last_change) = (true, 5);
    let mut now = Instant::now();
    for _ in 0..100 {
        assert_eq!(close_at(&mut s, &id, now), CloseUnsaved::Stays);
        now += READ_IN / 10;
    }
    assert_eq!(close_at(&mut s, &id, now + READ_IN), CloseUnsaved::Goes);
}

/// It was written by itself, and only the file it was opened from is behind: the sentence about lost changes was not true.
#[test]
fn a_workbook_whose_changes_are_in_the_data_folder_closes_at_once() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(std::path::PathBuf::from("data"));
    let id = s.doc.id.clone();
    (s.doc.dirty, s.kept, s.last_change) = (true, 5, 5);
    assert_eq!(close(&mut s, &id), CloseUnsaved::Goes);
    assert!(s.told_unsaved.is_none());
}

#[test]
fn a_load_whose_engine_stopped_leaves_the_board() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(std::path::PathBuf::from("data"));
    let (job, _) = s.board.start_fixed("kit-job-opening", "book");
    s.opening_jobs.push((job, "book".into()));
    s.opening = true;
    s.pending.insert(3, Pending::Opened { id: "book".into(), job: Some(job), note: String::new() });
    s.answer_lost(3);
    assert_eq!((s.board.running(), s.opening_jobs.len(), s.opening), (0, 0, false));
}

#[test]
fn the_grid_has_the_room_the_window_leaves_and_a_cell_far_down_is_in_view_and_selected() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(std::path::PathBuf::from("data"));
    // a desktop window: the chrome above the grid is 136 px (measured); the grid reaches down to the lower edge of the window
    s.window = (1280.0, 800.0);
    assert!(s.grid_viewport_height() >= 800.0 - 136.0, "the viewport is never smaller than the room the grid has");
    let (rows, _) = s.window_cells();
    assert!(rows >= 34, "the rows of a 664 px grid at 20 px each: {rows}");
    // a phone window has more chrome than the floor, so its viewport is larger than its grid
    s.window = (412.0, 915.0);
    assert!(s.grid_viewport_height() >= 915.0 - 200.0);
    // scroll to row 200 and select a cell there
    s.window = (1280.0, 800.0);
    go_to(&mut s, 0, CellGridRange { first: cell(199, 2), last: cell(199, 2) });
    assert_eq!(s.view.active, cell(199, 2), "the cell of row 200 is the active one");
    assert_eq!(a1(s.active()), "C200");
    assert!(
        s.view.top_row <= 199 && 199 < s.view.top_row + u32::try_from(rows).unwrap_or(0),
        "row 200 is in the window in view (top row {})",
        s.view.top_row
    );
    assert!(
        s.view_request().rows.iter().any(|(first, last)| *first <= 200 && 200 <= *last),
        "the engine is asked for row 200"
    );
}

#[test]
fn the_page_view_asks_for_the_whole_sheet_and_the_flow_for_the_window_in_view() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(std::path::PathBuf::from("data"));
    s.window = (1280.0, 800.0);
    let snapshot = worker::Snapshot { extent: (4000, 12), ..worker::Snapshot::default() };
    s.cache = Arc::new(ViewCache::of(snapshot));
    let covers = |s: &AppState, row: i32| s.view_request().rows.iter().any(|(first, last)| *first <= row && row <= *last);
    assert!(!covers(&s, 300), "the flow fetches the window and its overscan, not row 300 of a big sheet");
    s.view_mode = page_layout::ViewMode::Pages;
    assert!(covers(&s, 300), "the pages show every row of the sheet up to the limit of the page view");
    assert!(s.view_request().columns.iter().any(|(first, last)| *first <= 12 && 12 <= *last));
}

fn state_with_chart_at(row: i32) -> AppState {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(std::path::PathBuf::from("data"));
    charts::add(&mut s.charts, 0, (row, 2), (1, 1, 6, 3)).expect("room for a chart");
    s
}

/// What `send` does for `command` once the engine has the message `seq`.
fn on_its_way(s: &mut AppState, command: &Command, seq: u64) {
    s.seq = seq;
    if may_push_steps(command) {
        s.charts_follow(chart_edit(command, 3));
    }
}

#[test]
fn rows_inserted_above_a_chart_move_it_and_undo_puts_it_back_and_redo_moves_it_again() {
    let mut s = state_with_chart_at(8);
    let insert = Command::InsertRows { sheet: 0, row: 2, count: 3 };
    on_its_way(&mut s, &insert, 7);
    assert_eq!(s.charts[0].row, 11, "the chart follows its cell");
    assert!(s.chart_turn(&Command::Undo), "the engine takes its own step back");
    assert_eq!(s.charts[0].row, 8, "and the chart is where it was");
    assert!(s.chart_turn(&Command::Redo));
    assert_eq!(s.charts[0].row, 11);
}

#[test]
fn a_command_that_made_no_step_leaves_the_charts_where_they_were() {
    let mut s = state_with_chart_at(8);
    let insert = Command::InsertRows { sheet: 0, row: 2, count: 3 };
    on_its_way(&mut s, &insert, 7);
    s.charts_settled(7, 0);
    assert_eq!(s.charts[0].row, 8);
    s.charts_settled(7, 0);
    assert_eq!(s.charts[0].row, 8, "a second answer for the same message leaves the chart where it is");
    assert_eq!(s.chart_log.depth(), (0, 0));
}

#[test]
fn a_refusal_leaves_charts_the_person_changed_since() {
    let mut s = state_with_chart_at(8);
    let insert = Command::InsertRows { sheet: 0, row: 2, count: 3 };
    on_its_way(&mut s, &insert, 7);
    s.edit_charts(|charts| charts[0].legend = false);
    s.charts_settled(7, 0);
    assert_eq!(s.charts[0].row, 11, "the chart stays where the later change found it");
}

#[test]
fn a_deleted_chart_comes_back_with_undo_and_the_engine_is_not_asked() {
    let mut s = state_with_chart_at(8);
    let id = s.charts[0].id;
    s.edit_charts(|charts| charts::remove(charts, id));
    assert!(s.charts.is_empty());
    assert!(s.doc.dirty, "a chart taken away is a change of the workbook");
    assert!(!s.chart_turn(&Command::Undo), "no step of the engine belongs to it");
    assert_eq!(s.charts.len(), 1);
    assert!(!s.chart_turn(&Command::Redo));
    assert!(s.charts.is_empty());
}

#[test]
fn undo_goes_back_through_the_steps_in_the_order_they_were_made() {
    let mut s = state_with_chart_at(8);
    on_its_way(&mut s, &Command::SetInput { at: CellAddr::new(0, 1, 1), input: String::from("x") }, 1);
    s.edit_charts(|charts| charts[0].legend = false);
    on_its_way(&mut s, &Command::InsertRows { sheet: 0, row: 1, count: 1 }, 3);
    let steps: Vec<bool> = (0..3).map(|_| s.chart_turn(&Command::Undo)).collect();
    assert_eq!(steps, vec![true, false, true], "the engine, the chart alone, the engine");
    assert_eq!(s.charts[0].row, 8);
    assert!(s.charts[0].legend);
}

#[test]
fn the_view_of_a_chart_closes_when_undo_takes_the_chart_away() {
    let mut s = state_with_chart_at(8);
    s.charts.clear();
    let id = s.edit_charts(|charts| charts::add(charts, 0, (2, 2), (1, 1, 3, 3))).expect("room for a chart");
    s.chart_open = Some(id);
    s.panel = Panel::Chart;
    assert!(!s.chart_turn(&Command::Undo), "a new chart is no step of the engine");
    assert!(s.charts.is_empty());
    assert_eq!(s.chart_open, None);
    assert!(s.panel != Panel::Chart, "the drawer of the chart is closed");
}

#[test]
fn deleting_moving_and_copying_a_sheet_are_what_the_charts_follow() {
    assert_eq!(chart_edit(&Command::DeleteSheet { sheet: 2 }, 4), Some(charts::Edit::SheetDeleted { sheet: 2 }));
    assert_eq!(chart_edit(&Command::MoveSheet { sheet: 1, to: 3 }, 4), Some(charts::Edit::SheetMoved { from: 1, to: 3 }));
    assert_eq!(
        chart_edit(&Command::DuplicateSheet { sheet: 1 }, 4),
        Some(charts::Edit::SheetCopied { from: 1, to: 4 }),
        "the copy is the sheet after the last one"
    );
    assert_eq!(chart_edit(&Command::AddSheet, 4), None);
    let mut s = state_with_chart_at(3);
    s.charts[0].sheet = 2;
    on_its_way(&mut s, &Command::DeleteSheet { sheet: 0 }, 2);
    assert_eq!(s.charts[0].sheet, 1, "the sheets after the deleted one are one nearer the start");
    on_its_way(&mut s, &Command::DeleteSheet { sheet: 1 }, 3);
    assert!(s.charts.is_empty(), "the chart goes with its sheet");
    assert!(s.chart_turn(&Command::Undo));
    assert_eq!(s.charts.len(), 1, "and comes back with it");
}

#[test]
fn a_command_can_push_steps_unless_it_only_looks_writes_or_starts_the_workbook_over() {
    let area = CellArea::spanning(0, 1, 1, 2, 2);
    assert!(!may_push_steps(&Command::Fetch));
    assert!(!may_push_steps(&Command::Undo));
    assert!(!may_push_steps(&Command::Redo));
    assert!(!may_push_steps(&Command::Save));
    assert!(may_push_steps(&Command::AddSheet));
    assert!(may_push_steps(&Command::Clear { areas: vec![area, area, area] }));
}

#[test]
fn the_history_of_a_command_has_as_many_entries_as_the_engine_counted_in_its_reply() {
    let mut s = state_with_chart_at(8);
    let area = CellArea::spanning(0, 1, 1, 2, 2);
    on_its_way(&mut s, &Command::Clear { areas: vec![area, area, area] }, 4);
    assert_eq!(s.chart_log.depth(), (1, 0), "one entry while the engine has not answered");
    s.charts_settled(4, 3);
    assert_eq!(s.chart_log.depth(), (3, 0), "one for each step the engine made");
    on_its_way(&mut s, &Command::ClearFormats { areas: vec![area] }, 5);
    s.charts_settled(5, 0);
    assert_eq!(s.chart_log.depth(), (3, 0), "a command that changed no cell leaves no entry");
}

#[test]
fn the_menu_of_the_sheet_has_a_key_and_the_key_is_listed_with_words_in_both_languages() {
    let listed: Vec<&Shortcut> = SHORTCUTS.iter().filter(|s| s.keys == "Shift+F10").collect();
    assert_eq!(listed.len(), 1, "one entry for the key of the sheet's menu");
    for ftl in [include_str!("../resources/en.ftl"), include_str!("../resources/de.ftl")] {
        for entry in &SHORTCUTS {
            for key in [entry.group, entry.action] {
                assert!(ftl.lines().any(|line| line.starts_with(&format!("{key} ="))), "{key}: the words of the shortcut");
            }
        }
    }
}

#[test]
fn a_name_made_in_the_name_box_is_a_reference_the_engine_takes() {
    let area = CellArea::spanning(0, 3, 2, 6, 3);
    assert_eq!(name_formula("Summary", area), "'Summary'!$B$3:$C$6");
    assert_eq!(name_formula("Q1 'draft'", CellArea::cell(CellAddr::new(0, 1, 1))), "'Q1 ''draft'''!$A$1", "a quote in a sheet's name is doubled");
    let mut engine = IronCalcEngine::new_empty();
    engine
        .add_defined_name("Rent", None, &name_formula("Sheet1", area))
        .expect("the engine takes the reference the name box builds");
    let names = engine.defined_names();
    assert_eq!(names.len(), 1);
    assert_eq!((names[0].name.as_str(), names[0].scope), ("Rent", None));
}

#[test]
fn enter_and_tab_go_on_and_with_shift_go_back_and_stay_on_the_sheet() {
    let at = |row, column| CellGridCellRef { row, column };
    assert_eq!(cell_after(at(3, 2), true, false), at(4, 2));
    assert_eq!(cell_after(at(3, 2), true, true), at(2, 2));
    assert_eq!(cell_after(at(3, 2), false, false), at(3, 3));
    assert_eq!(cell_after(at(3, 2), false, true), at(3, 1));
    assert_eq!(cell_after(at(0, 0), true, true), at(0, 0));
    let last = at(u32::try_from(LAST_ROW - 1).unwrap(), u32::try_from(LAST_COLUMN - 1).unwrap());
    assert_eq!(cell_after(last, true, false), last);
    assert_eq!(cell_after(last, false, false), last);
}

#[test]
fn a_pdf_has_every_column_of_a_wide_table() {
    assert_eq!(pdf_bands(3), [(1, 3)]);
    assert_eq!(pdf_bands(8), [(1, 8)]);
    assert_eq!(pdf_bands(20), [(1, 8), (9, 16), (17, 20)]);
    assert!(pdf_bands(0).is_empty());
}

/// A data folder on a disk that has room for so many writes.
struct Disk {
    folder: LocalDrive,
    room: AtomicUsize,
}

impl Drive for Disk {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.folder.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.folder.get(key)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.folder.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        let left = self.room.load(Ordering::SeqCst).checked_sub(1).ok_or_else(|| DriveError::Io(String::from("no space left")))?;
        self.room.store(left, Ordering::SeqCst);
        self.folder.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.folder.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.folder.head(key)
    }
    fn local_path(&self, key: &str) -> Option<PathBuf> {
        self.folder.local_path(key)
    }
}

/// A window that writes workbooks into a data folder; what it writes was opened from the file `budget.xlsx`.
struct Desk {
    root: PathBuf,
    /// The file the workbook was opened from.
    path: PathBuf,
    drive: Disk,
    seen: Seen,
    written: Written,
    /// The sidecar as the window sends it: the mark of the file is from the day it was opened.
    sidecar: Sidecar,
}

impl Desk {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("azsheets-{name}-{}", storage::new_id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("budget.xlsx");
        std::fs::write(&path, b"as opened").unwrap();
        Self {
            drive: Disk { folder: LocalDrive::new(root.join("data")), room: AtomicUsize::new(usize::MAX) },
            seen: Seen::default(),
            written: Written::default(),
            sidecar: Sidecar {
                origin: Some(path.display().to_string()),
                origin_seen: Some(storage::mark_of(b"as opened")),
                own_title: String::from("budget (from desk, 14:05)"),
                ..Sidecar::titled("budget")
            },
            path,
            root,
        }
    }

    fn write(&self, id: &str, bytes: &[u8], step: OriginStep) -> Posted {
        self.write_as(self.seen.number(), id, bytes, step)
    }

    /// A write that was sent as number `number`, whenever its thread gets to it.
    fn write_as(&self, number: u64, id: &str, bytes: &[u8], step: OriginStep) -> Posted {
        write_book(&self.drive, &self.seen, &self.written, BookWrite { id, number, bytes, sidecar: self.sidecar.clone(), step })
    }

    fn dont_save(&self, id: &str) {
        let number = self.seen.number();
        self.written.lock().unwrap().entry(id.to_string()).or_default().number = number;
        storage::back_to_origin(&self.drive, &self.seen, id, number).unwrap();
    }

    /// Another device saves the workbook `id`: the folder has its two files. Its sidecar says that the workbook came from the file `path` of
    /// this computer, which is as it should be.
    fn elsewhere_from(&self, path: &std::path::Path, id: &str, bytes: &[u8]) {
        let mut theirs = serde_json::to_value(Sidecar::titled("theirs")).unwrap();
        theirs["origin"] = path.display().to_string().into();
        theirs["origin_seen"] = storage::mark_of(&std::fs::read(path).unwrap_or_default()).into();
        theirs["ahead"] = true.into();
        self.drive.folder.put(&storage::xlsx_key(id), bytes).unwrap();
        self.drive.folder.put(&storage::sidecar_key(id), &serde_json::to_vec(&theirs).unwrap()).unwrap();
    }

    fn elsewhere(&self, id: &str, bytes: &[u8]) {
        self.elsewhere_from(&self.path, id, bytes);
    }

    /// The person opens the workbook `id` from the list: the window sends what it read from now on.
    fn open(&mut self, id: &str) {
        let (_, sidecar, marks) = storage::load(&self.drive, id).unwrap();
        storage::shown(&self.seen, id, marks);
        self.sidecar = sidecar;
    }

    fn book(&self, id: &str) -> Vec<u8> {
        storage::load(&self.drive, id).unwrap().0
    }

    fn stored(&self, id: &str) -> Sidecar {
        storage::load(&self.drive, id).unwrap().1
    }

    fn file(&self) -> Vec<u8> {
        std::fs::read(&self.path).unwrap()
    }

    fn books(&self) -> usize {
        storage::list(&self.drive).unwrap().len()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_save_does_not_write_over_what_another_app_put_into_the_file() {
    let desk = Desk::new("origin");
    // a write that comes by itself leaves the file of the person alone
    assert!(desk.write("w", b"draft", OriginStep::Later).io.is_ok());
    assert_eq!(desk.file(), b"as opened");
    assert!(desk.stored("w").ahead, "opened again from the list, it says that its file does not have the draft");
    assert!(desk.write("w", b"first", OriginStep::Write).io.is_ok());
    assert_eq!(desk.file(), b"first");
    assert!(!desk.stored("w").ahead);
    assert!(desk.write("w", b"second", OriginStep::Write).io.is_ok(), "the app's own write is no change of another app");
    std::fs::write(&desk.path, b"from a colleague").unwrap();
    assert!(desk.write("w", b"third", OriginStep::Write).io.is_err_and(|e| e.kept), "only the file was not written");
    assert_eq!(desk.file(), b"from a colleague");
    assert_eq!(desk.book("w"), b"third", "the workbook itself is kept");
    assert!(desk.stored("w").ahead);
    std::fs::remove_file(&desk.path).unwrap();
    assert!(desk.write("w", b"fourth", OriginStep::Write).io.is_ok(), "a file that is gone is written again");
    assert_eq!(desk.books(), 1);
}

/// Two writes of one workbook, each on its thread, the older one last: the newer workbook stays.
#[test]
fn a_write_that_comes_late_leaves_the_newer_workbook_alone() {
    let desk = Desk::new("late");
    let older = desk.seen.number();
    assert!(desk.write("w", b"newer", OriginStep::Later).io.is_ok());
    assert!(desk.write_as(older, "w", b"older", OriginStep::Write).io.is_ok());
    assert_eq!(desk.book("w"), b"newer");
    assert!(desk.stored("w").ahead, "the file has the older one");
    assert_eq!(desk.file(), b"older");
    assert_eq!(desk.stored("w").origin_seen, Some(storage::mark_of(b"older")), "and the app knows that it wrote it");
    assert!(desk.write("w", b"newest", OriginStep::Write).io.is_ok());
    assert_eq!((desk.file(), desk.book("w")), (b"newest".to_vec(), b"newest".to_vec()));
}

#[test]
fn dont_save_takes_back_what_was_written_by_itself() {
    let mut desk = Desk::new("back");
    // what the file held is known from the sidecar in the data folder alone
    desk.sidecar.origin_seen = None;
    assert!(desk.write("w", b"draft", OriginStep::Later).io.is_ok());
    desk.dont_save("w");
    assert_eq!((desk.book("w"), desk.stored("w").ahead), (b"as opened".to_vec(), false));
    // a version the person saved, which the file did not take because a colleague had changed it, stays: they were told it is here
    std::fs::write(&desk.path, b"from a colleague").unwrap();
    assert!(desk.write("w", b"mine", OriginStep::Write).io.is_err_and(|e| e.kept));
    desk.dont_save("w");
    assert_eq!(desk.book("w"), b"mine");
    assert!(desk.write("w", b"mine and more", OriginStep::Later).io.is_ok(), "written by itself since");
    desk.dont_save("w");
    assert_eq!(desk.book("w"), b"mine and more");
    std::fs::remove_file(&desk.path).unwrap();
    assert!(desk.write("w", b"mine", OriginStep::Write).io.is_ok());
    // one whose file is gone has nothing to go back to
    assert!(desk.write("w", b"draft", OriginStep::Later).io.is_ok());
    std::fs::remove_file(&desk.path).unwrap();
    desk.dont_save("w");
    assert_eq!(desk.book("w"), b"draft", "the only copy stays");
    // and neither has a workbook that never had one
    let mut own = Desk::new("own");
    own.sidecar = Sidecar::titled("own");
    assert!(own.write("own", b"draft", OriginStep::Later).io.is_ok());
    own.dont_save("own");
    assert_eq!(own.book("own"), b"draft");
}

/// A Save that had to leave the file alone, because the app cannot write all of it: the only copy is in the data folder, and the person was
/// told so. What is written by itself later and then not wanted must not take it away.
#[test]
fn dont_save_never_takes_a_version_the_person_saved() {
    let desk = Desk::new("told");
    assert!(desk.write("w", b"saved", OriginStep::Told).io.is_ok());
    assert!(!desk.stored("w").ahead, "it was saved: nothing to ask about");
    assert!(desk.write("w", b"saved and more", OriginStep::Later).io.is_ok());
    desk.dont_save("w");
    assert_eq!(desk.book("w"), b"saved and more");
    // the same in a folder of the version that did not know these words: its workbook differs from its file
    storage::save(&desk.drive, &desk.seen, "old", b"saved long ago", &mut desk.sidecar.clone(), desk.seen.number()).unwrap();
    assert!(desk.write("old", b"and more", OriginStep::Later).io.is_ok());
    desk.dont_save("old");
    assert_eq!(desk.book("old"), b"and more");
}

/// Two saves, the older one last: the file keeps the newer one.
#[test]
fn a_save_that_comes_late_leaves_the_file_with_the_newer_one() {
    let desk = Desk::new("two");
    let older = desk.seen.number();
    assert!(desk.write("w", b"newer", OriginStep::Write).io.is_ok());
    assert!(desk.write_as(older, "w", b"older", OriginStep::Write).io.is_ok());
    assert_eq!((desk.file(), desk.book("w")), (b"newer".to_vec(), b"newer".to_vec()));
}

/// Another device saved the workbook while it is open here: whatever writes next, by itself or by the person, both versions are there.
#[test]
fn no_write_goes_over_a_workbook_that_another_device_changed() {
    for step in [OriginStep::Later, OriginStep::Told, OriginStep::Write] {
        let desk = Desk::new("elsewhere");
        assert!(desk.write("w", b"mine", OriginStep::Write).io.is_ok());
        desk.elsewhere("w", b"theirs");
        let posted = desk.write("w", b"mine and more", step);
        let (own, title) = posted.own.expect("a workbook of its own");
        assert_eq!(title, "budget (from desk, 14:05)");
        assert_eq!(posted.io.ok().as_ref(), Some(&own));
        assert_eq!((desk.book("w"), desk.stored("w").title), (b"theirs".to_vec(), String::from("theirs")), "{step:?}");
        assert_eq!((desk.book(&own), desk.stored(&own).title), (b"mine and more".to_vec(), title.clone()), "{step:?}");
        // the file is this device's: a Save writes it, nothing else does
        let expected: &[u8] = if step == OriginStep::Write { b"mine and more" } else { b"mine" };
        assert_eq!(desk.file(), expected, "{step:?}");
        // one that was sent before the window knew makes no third workbook, and is told too
        assert_eq!(desk.write("w", b"even more", step).own, Some((own.clone(), title.clone())), "with the title it has");
        assert_eq!(desk.write(&own, b"the last", step).own, None, "from here on it is a workbook like any other");
        assert_eq!((desk.book(&own), desk.books()), (b"the last".to_vec(), 2));
        // the person was told that it is here
        desk.dont_save(&own);
        assert_eq!(desk.book(&own), b"the last", "{step:?}");
        assert_eq!(desk.book("w"), b"theirs");
    }
}

/// The file on the disk has what the other device wrote into it, and the sidecar of that device says that this is as it should be.
#[test]
fn what_another_device_says_about_the_file_does_not_let_a_save_write_over_it() {
    let desk = Desk::new("their-file");
    assert!(desk.write("w", b"mine", OriginStep::Write).io.is_ok());
    desk.elsewhere("w", b"theirs");
    std::fs::write(&desk.path, b"theirs").unwrap();
    let posted = desk.write("w", b"mine and more", OriginStep::Write);
    assert!(posted.io.is_err_and(|e| e.kept));
    assert_eq!(desk.file(), b"theirs");
    assert_eq!(desk.book(&posted.own.expect("its new id is given with the error too").0), b"mine and more");
}

/// A workbook that arrived in the synced folder says that it came from a file of this computer. Whoever wrote it could name any file: a Save
/// would write over that file, and "Don't Save" would copy it to where they can read it.
#[test]
fn a_workbook_that_arrived_names_no_file_of_this_computer() {
    let mut desk = Desk::new("named");
    let private = desk.root.join("private.txt");
    std::fs::write(&private, b"private").unwrap();
    for (id, step) in [("a", OriginStep::Later), ("b", OriginStep::Told), ("c", OriginStep::Write)] {
        desk.elsewhere_from(&private, id, b"theirs");
        desk.open(id);
        assert_eq!((desk.sidecar.origin.as_deref(), desk.sidecar.ahead), (None, false), "{step:?}");
        desk.dont_save(id);
        assert_eq!(desk.book(id), b"theirs", "{step:?}: closed as it was opened");
        assert!(desk.write(id, b"changed here", step).io.is_ok(), "{step:?}");
        desk.dont_save(id);
        assert_eq!(desk.book(id), b"changed here", "{step:?}: it has no file to go back to");
        assert_eq!(std::fs::read(&private).unwrap(), b"private", "{step:?}");
    }
}

/// The program was closed in between: what this computer knows of the file is still there, and not in the synced folder.
#[test]
fn the_file_of_a_workbook_is_known_again_the_next_day_on_this_computer_alone() {
    let mut desk = Desk::new("next-day");
    assert!(desk.write("w", b"draft", OriginStep::Later).io.is_ok());
    let json = String::from_utf8(desk.drive.get(&storage::sidecar_key("w")).unwrap()).unwrap();
    assert!(!json.contains("budget.xlsx"), "{json}");
    let next_day = |desk: &mut Desk| {
        desk.seen = Seen::default();
        desk.written = Written::default();
        desk.open("w");
    };
    next_day(&mut desk);
    assert_eq!(desk.sidecar.origin, Some(desk.path.display().to_string()));
    assert!(desk.sidecar.ahead && !desk.sidecar.apart, "the file does not have the draft");
    assert!(desk.write("w", b"saved", OriginStep::Write).io.is_ok());
    assert_eq!(desk.file(), b"saved");
    // another device wrote since: its version is not in the file, and "Don't Save" does not put the file over it
    desk.drive.folder.put(&storage::xlsx_key("w"), b"theirs").unwrap();
    next_day(&mut desk);
    assert!(!desk.sidecar.ahead && desk.sidecar.apart);
    assert!(desk.write("w", b"theirs and mine", OriginStep::Later).io.is_ok());
    desk.dont_save("w");
    assert_eq!((desk.book("w"), desk.file()), (b"theirs and mine".to_vec(), b"saved".to_vec()));
    assert!(desk.write("w", b"all of it", OriginStep::Write).io.is_ok());
    assert_eq!(desk.file(), b"all of it", "the person saved");
}

/// The disk is full at one of the writes of a Save that finds the workbook of another device: `own.xlsx` and `own.json`. The window goes on
/// under the new id in every case, so nothing else can be opened under it.
#[test]
fn a_full_disk_while_the_workbooks_part_loses_nothing() {
    for room in 0..3 {
        let desk = Desk::new("full");
        assert!(desk.write("w", b"mine", OriginStep::Write).io.is_ok());
        desk.elsewhere("w", b"theirs");
        desk.drive.room.store(room, Ordering::SeqCst);
        let posted = desk.write("w", b"mine and more", OriginStep::Write);
        assert_eq!(posted.io.is_ok(), room == 2, "room for {room}");
        let (own, _) = posted.own.expect("the window has its new id also when the write failed");
        desk.drive.room.store(usize::MAX, Ordering::SeqCst);
        // "Don't Save" leaves what is here, unless the file has it
        assert!(desk.write(&own, b"typed since", OriginStep::Later).io.is_ok());
        desk.dont_save(&own);
        let expected: &[u8] = if room == 2 { b"mine and more" } else { b"typed since" };
        assert_eq!(desk.book(&own), expected, "room for {room}");
        assert!(desk.write(&own, b"the last", OriginStep::Write).io.is_ok(), "room for {room}: no other app changed the file");
        assert_eq!((desk.file(), desk.book(&own)), (b"the last".to_vec(), b"the last".to_vec()));
        assert_eq!((desk.book("w"), desk.books()), (b"theirs".to_vec(), 2), "room for {room}");
    }
}

/// What this computer knows of the file cannot be written: the Save says so, and the next one goes on. The file is not taken for one that
/// another app changed.
#[test]
fn a_save_goes_on_after_the_word_about_its_file_could_not_be_written() {
    let desk = Desk::new("no-word");
    assert!(desk.write("w", b"one", OriginStep::Write).io.is_ok());
    let word = desk.root.join("data").join(".azlin").join("opened-from");
    let away = desk.root.join("away");
    std::fs::rename(&word, &away).unwrap();
    std::fs::write(&word, b"a file in the place of the folder").unwrap();
    assert!(desk.write("w", b"two", OriginStep::Write).io.is_err_and(|e| !e.kept));
    assert_eq!((desk.book("w"), desk.file()), (b"two".to_vec(), b"one".to_vec()));
    std::fs::remove_file(&word).unwrap();
    std::fs::rename(&away, &word).unwrap();
    assert!(desk.stored("w").apart, "the word is about the workbook before this one");
    assert!(desk.write("w", b"three", OriginStep::Write).io.is_ok());
    assert_eq!((desk.file(), desk.stored("w").ahead), (b"three".to_vec(), false));
}

#[test]
fn dont_save_leaves_the_workbook_of_another_device_alone() {
    let desk = Desk::new("back-elsewhere");
    assert!(desk.write("w", b"draft", OriginStep::Later).io.is_ok());
    desk.elsewhere("w", b"theirs");
    desk.dont_save("w");
    assert_eq!((desk.book("w"), desk.books()), (b"theirs".to_vec(), 1));
}

/// An older write comes last, and in between another device changed the workbook: it goes nowhere, and its Save does not put the older
/// version into a file that has the newer one.
#[test]
fn a_write_that_comes_late_goes_over_nothing_of_another_device() {
    let desk = Desk::new("late-elsewhere");
    let older = desk.seen.number();
    assert!(desk.write("w", b"newer", OriginStep::Write).io.is_ok());
    desk.elsewhere("w", b"theirs");
    assert!(desk.write_as(older, "w", b"older", OriginStep::Write).io.is_ok());
    assert_eq!((desk.book("w"), desk.file(), desk.books()), (b"theirs".to_vec(), b"newer".to_vec(), 1));
    // and one that is older than the workbook of its own leaves that alone
    let older = desk.seen.number();
    let (own, title) = desk.write("w", b"newest", OriginStep::Later).own.unwrap();
    assert_eq!(desk.write_as(older, "w", b"older", OriginStep::Later).own, Some((own.clone(), title)));
    assert_eq!(desk.book(&own), b"newest");
}

#[test]
fn a_workbook_that_is_opened_again_is_written_where_it_is() {
    let desk = Desk::new("reopen");
    assert!(desk.write("w", b"mine", OriginStep::Later).io.is_ok());
    desk.elsewhere("w", b"theirs");
    let (_, _, marks) = storage::load(&desk.drive, "w").unwrap();
    storage::shown(&desk.seen, "w", marks);
    let posted = desk.write("w", b"theirs and mine", OriginStep::Later);
    assert_eq!((posted.io.ok().as_deref(), posted.own), (Some("w"), None));
    assert_eq!((desk.book("w"), desk.books()), (b"theirs and mine".to_vec(), 1));
}

#[test]
fn exports_of_one_title_do_not_replace_each_other() {
    let desk = Desk::new("exports");
    let export = |csv: &str| {
        let reply = Reply {
            seq: 1,
            result: Ok(()),
            snapshot: crate::worker::Snapshot::default(),
            saved: None,
            lossy: Vec::new(),
            csv: Some(csv.to_string()),
            found: None,
            count: None,
            area: None,
            steps: 0,
            elapsed_ms: 0.0,
            provisional: false,
        };
        let post = Post::Csv { drive: Arc::new(LocalDrive::new(desk.root.join("data"))), name: String::from("budget") };
        run_post(post, &reply).unwrap().io.ok().unwrap()
    };
    let first = export("a");
    assert_ne!(export("b"), first);
    assert_eq!(export("a"), first, "the same table is the export that is there");
}

#[test]
fn a_workbook_closes_when_all_of_it_is_in_the_data_folder() {
    assert!(may_close(false, 0, 7), "its write landed");
    assert!(may_close(true, 7, 7), "only its file could not be written");
    assert!(!may_close(true, 6, 7), "the last change is nowhere");
    assert!(!may_close(true, 0, 0), "nothing was ever written: a full disk");
}

#[test]
fn a_chart_alone_is_a_change_that_gets_written() {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(PathBuf::from("data"));
    s.seq = 4;
    s.kept = 4;
    s.edit_charts(|charts| charts::add(charts, 0, (2, 2), (1, 1, 3, 3))).expect("room for a chart");
    assert!(s.doc.dirty);
    assert_eq!(s.unkept_ids(), [s.doc.id.clone()], "it is due to be written");
    assert!(dirty_after_save(s.last_change, 4), "a write that was on its way does not have it");
    assert!(!dirty_after_save(s.last_change, 5), "the next one has");
}

#[test]
fn black_text_is_the_themes_text_on_the_plain_grid_and_black_on_a_fill() {
    let black = CellStyle { font_color: Some(String::from("#000000")), ..CellStyle::default() };
    assert!(matches!(grid_style(&black).ink, OptionColorU::None), "it cannot be read on the dark grid");
    assert!(matches!(grid_style(&CellStyle { fill: Some(String::from("#F2E8DA")), ..black }).ink, OptionColorU::Some(_)));
    let red = CellStyle { font_color: Some(String::from("#C00000")), ..CellStyle::default() };
    assert!(matches!(grid_style(&red).ink, OptionColorU::Some(_)));
}
