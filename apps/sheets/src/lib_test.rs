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
