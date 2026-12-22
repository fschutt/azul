//! The pure rules of AzSheets' root: the range as the File band says it and as the name box reads it, where a defined name points,
//! and what a save covers.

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

#[test]
fn a_save_does_not_write_over_what_another_app_put_into_the_file() {
    let root = std::env::temp_dir().join(format!("azsheets-origin-{}", storage::new_id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("budget.xlsx");
    std::fs::write(&path, b"as opened").unwrap();
    let drive = LocalDrive::new(root.join("data"));
    let opened = Sidecar { origin: Some(path.display().to_string()), origin_seen: Some(storage::mark_of(b"as opened")), ..Sidecar::titled("budget") };
    let write = |bytes: &[u8], step: OriginStep| write_book(&drive, "w", bytes, &mut opened.clone(), step, false);
    let ahead = || storage::load(&drive, "w").unwrap().1.ahead;
    // a write that comes by itself leaves the file of the person alone
    assert!(write(b"draft", OriginStep::Later).is_ok());
    assert_eq!(std::fs::read(&path).unwrap(), b"as opened");
    assert!(ahead(), "opened again from the list, it says that its file does not have the draft");
    assert!(write(b"first", OriginStep::Write).is_ok());
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    assert!(!ahead());
    assert!(write(b"second", OriginStep::Write).is_ok(), "the app's own write is no change of another app");
    std::fs::write(&path, b"from a colleague").unwrap();
    assert!(write(b"third", OriginStep::Write).is_err_and(|e| e.kept), "only the file was not written");
    assert_eq!(std::fs::read(&path).unwrap(), b"from a colleague");
    assert_eq!(storage::load(&drive, "w").unwrap().0, b"third", "the workbook itself is kept");
    assert!(ahead());
    std::fs::remove_file(&path).unwrap();
    assert!(write(b"fourth", OriginStep::Write).is_ok(), "a file that is gone is written again");
    let _ = std::fs::remove_dir_all(&root);
}

/// Two writes of one workbook, each on its thread, the older one last: the newer workbook stays.
#[test]
fn a_write_that_comes_late_leaves_the_newer_workbook_alone() {
    let root = std::env::temp_dir().join(format!("azsheets-late-{}", storage::new_id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("budget.xlsx");
    std::fs::write(&path, b"as opened").unwrap();
    let drive = LocalDrive::new(root.join("data"));
    let mut sidecar = Sidecar { origin: Some(path.display().to_string()), origin_seen: Some(storage::mark_of(b"as opened")), ..Sidecar::titled("budget") };
    assert!(write_book(&drive, "w", b"newer", &mut sidecar.clone(), OriginStep::Later, false).is_ok());
    assert!(write_book(&drive, "w", b"older", &mut sidecar, OriginStep::Write, true).is_ok());
    let (bytes, stored) = loaded_parts(&drive, "w");
    assert_eq!(bytes, b"newer");
    assert!(stored.ahead, "the file has the older one");
    assert_eq!(std::fs::read(&path).unwrap(), b"older");
    assert_eq!(stored.origin_seen, Some(storage::mark_of(b"older")), "and the app knows that it wrote it");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dont_save_takes_back_what_was_written_by_itself() {
    let root = std::env::temp_dir().join(format!("azsheets-back-{}", storage::new_id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("budget.xlsx");
    std::fs::write(&path, b"as opened").unwrap();
    let drive = LocalDrive::new(root.join("data"));
    let sidecar = Sidecar { origin: Some(path.display().to_string()), ..Sidecar::titled("budget") };
    assert!(write_book(&drive, "w", b"draft", &mut sidecar.clone(), OriginStep::Later, false).is_ok());
    storage::back_to_origin(&drive, "w").unwrap();
    let (bytes, stored) = loaded_parts(&drive, "w");
    assert_eq!((bytes.as_slice(), stored.ahead), (b"as opened".as_slice(), false));
    // a version the person saved, which the file did not take because a colleague had changed it, stays: they were told it is here
    std::fs::write(&path, b"from a colleague").unwrap();
    assert!(write_book(&drive, "w", b"mine", &mut sidecar.clone(), OriginStep::Write, false).is_err_and(|e| e.kept));
    storage::back_to_origin(&drive, "w").unwrap();
    assert_eq!(loaded_parts(&drive, "w").0, b"mine");
    assert!(write_book(&drive, "w", b"mine and more", &mut sidecar.clone(), OriginStep::Later, false).is_ok(), "written by itself since");
    storage::back_to_origin(&drive, "w").unwrap();
    assert_eq!(loaded_parts(&drive, "w").0, b"mine and more");
    std::fs::remove_file(&path).unwrap();
    assert!(write_book(&drive, "w", b"mine", &mut sidecar.clone(), OriginStep::Write, false).is_ok());
    // a workbook without a file has nothing to go back to
    assert!(write_book(&drive, "own", b"draft", &mut Sidecar::titled("own"), OriginStep::Later, false).is_ok());
    storage::back_to_origin(&drive, "own").unwrap();
    assert_eq!(loaded_parts(&drive, "own").0, b"draft");
    // and neither has one whose file is gone
    assert!(write_book(&drive, "w", b"draft", &mut sidecar.clone(), OriginStep::Later, false).is_ok());
    std::fs::remove_file(&path).unwrap();
    storage::back_to_origin(&drive, "w").unwrap();
    assert_eq!(loaded_parts(&drive, "w").0, b"draft", "the only copy stays");
    let _ = std::fs::remove_dir_all(&root);
}

/// A Save that had to leave the file alone, because the app cannot write all of it: the only copy is in the data folder, and the person was
/// told so. What is written by itself later and then not wanted must not take it away.
#[test]
fn dont_save_never_takes_a_version_the_person_saved() {
    let root = std::env::temp_dir().join(format!("azsheets-told-{}", storage::new_id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("budget.xlsx");
    std::fs::write(&path, b"as opened").unwrap();
    let drive = LocalDrive::new(root.join("data"));
    let sidecar = Sidecar { origin: Some(path.display().to_string()), origin_seen: Some(storage::mark_of(b"as opened")), ..Sidecar::titled("budget") };
    assert!(write_book(&drive, "w", b"saved", &mut sidecar.clone(), OriginStep::Told, false).is_ok());
    assert!(!loaded_parts(&drive, "w").1.ahead, "it was saved: nothing to ask about");
    assert!(write_book(&drive, "w", b"saved and more", &mut sidecar.clone(), OriginStep::Later, false).is_ok());
    storage::back_to_origin(&drive, "w").unwrap();
    assert_eq!(loaded_parts(&drive, "w").0, b"saved and more");
    // the same in a folder of the version that did not know these words: its workbook differs from its file
    storage::save(&drive, "old", b"saved long ago", &sidecar).unwrap();
    assert!(write_book(&drive, "old", b"and more", &mut sidecar.clone(), OriginStep::Later, false).is_ok());
    storage::back_to_origin(&drive, "old").unwrap();
    assert_eq!(loaded_parts(&drive, "old").0, b"and more");
    let _ = std::fs::remove_dir_all(&root);
}

/// Two saves, the older one last: the file keeps the newer one.
#[test]
fn a_save_that_comes_late_leaves_the_file_with_the_newer_one() {
    let root = std::env::temp_dir().join(format!("azsheets-two-{}", storage::new_id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("budget.xlsx");
    std::fs::write(&path, b"as opened").unwrap();
    let drive = LocalDrive::new(root.join("data"));
    let sidecar = Sidecar { origin: Some(path.display().to_string()), origin_seen: Some(storage::mark_of(b"as opened")), ..Sidecar::titled("budget") };
    assert!(write_book(&drive, "w", b"newer", &mut sidecar.clone(), OriginStep::Write, false).is_ok());
    assert!(write_book(&drive, "w", b"older", &mut sidecar.clone(), OriginStep::Write, true).is_ok());
    assert_eq!(std::fs::read(&path).unwrap(), b"newer");
    assert_eq!(loaded_parts(&drive, "w").0, b"newer");
    let _ = std::fs::remove_dir_all(&root);
}

/// The bytes and the sidecar of a workbook in the data folder.
fn loaded_parts(drive: &LocalDrive, id: &str) -> (Vec<u8>, Sidecar) {
    let loaded = storage::load(drive, id).unwrap();
    (loaded.0, loaded.1)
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
    let mut s = AppState::new(PathBuf::from("data"));
    s.seq = 4;
    s.kept = 4;
    s.edit_charts(|charts| charts::add(charts, 0, (2, 2), (1, 1, 3, 3))).expect("room for a chart");
    assert!(s.doc.dirty);
    assert_eq!(s.unkept_ids(), [s.doc.id.clone()], "it is due to be written");
    assert!(dirty_after_save(s.last_change, 4), "a write that was on its way does not have it");
    assert!(!dirty_after_save(s.last_change, 5), "the next one has");
}
