//! The steps a reply counts for a command are the Undos that take the command back: the engine counts what it pushed, and the history
//! of the charts is written from that count (`Reply::steps`, `AppState::charts_settled`).

use std::sync::mpsc::channel;

use super::*;
use crate::{
    engine::{CellArea, CondLook, CondRule, FillTo, StylePatch},
    fake_engine::FakeEngine,
    ironcalc_engine::IronCalcEngine,
    ops::FindOptions,
    worker::{handle_with, EngineMsg, Reply, ViewRequest},
};

fn at(row: i32, column: i32) -> CellAddr {
    CellAddr::new(0, row, column)
}

fn area(r0: i32, c0: i32, r1: i32, c1: i32) -> CellArea {
    CellArea::spanning(0, r0, c0, r1, c1)
}

/// Kinds in column A (a header and six rows) and the numbers 1 to 6 in column B.
fn book(engine: &mut dyn SheetEngine) {
    for (row, kind) in [(1, "Kind"), (2, "a"), (3, "b"), (4, "a"), (5, "c"), (6, "c"), (7, "a")] {
        engine.set_cell_input(at(row, 1), kind).unwrap();
    }
    engine.set_cell_input(at(1, 2), "Count").unwrap();
    for row in 2..=7 {
        engine.set_cell_input(at(row, 2), &(row - 1).to_string()).unwrap();
    }
}

fn send(engine: &mut dyn SheetEngine, command: Command) -> Reply {
    let (tx, _rx) = channel();
    let view = ViewRequest { sheet: 0, rows: vec![(1, 7)], columns: vec![(1, 2)], selection: Vec::new() };
    handle_with(engine, &EngineMsg { seq: 1, command, view, reply: tx }, &mut Origin::default())
}

/// How many Undos the engine has: all of them are done, then all of them again.
fn depth(engine: &mut dyn SheetEngine) -> usize {
    let mut steps = 0;
    while engine.can_undo() {
        engine.undo().unwrap();
        steps += 1;
    }
    for _ in 0..steps {
        engine.redo().unwrap();
    }
    steps
}

/// A command and the commands that make the workbook ready for it.
fn rows() -> Vec<(&'static str, Vec<Command>, Command)> {
    let plain = FindOptions::default();
    let merge = |r0, c0, r1, c1| Command::MergeCenter { area: area(r0, c0, r1, c1) };
    let rule = || Command::AddConditional { area: area(2, 2, 7, 2), rule: CondRule::GreaterThan(String::from("3")), look: CondLook::default() };
    vec![
        ("an input", vec![], Command::SetInput { at: at(1, 3), input: String::from("5") }),
        ("a paste", vec![], Command::Paste { at: at(1, 3), tsv: String::from("1\t2\n3\t4") }),
        ("cells copied", vec![], Command::CopyCells { source: area(2, 1, 3, 1), to: at(2, 3), cut: false }),
        ("cells moved", vec![], Command::CopyCells { source: area(2, 1, 3, 1), to: at(3, 3), cut: true }),
        ("a table sorted", vec![], Command::OnTable { at: at(2, 1), what: crate::worker::TableOp::Sort { descending: true } }),
        ("a table filtered", vec![], Command::OnTable { at: at(2, 1), what: crate::worker::TableOp::Filter }),
        ("three areas cleared", vec![], Command::Clear { areas: vec![area(1, 1, 2, 1), area(2, 2, 3, 2), area(5, 1, 5, 1)] }),
        ("two areas of formats cleared", vec![], Command::ClearFormats { areas: vec![area(1, 1, 2, 1), area(4, 2, 5, 2)] }),
        (
            "two styles on two areas",
            vec![],
            Command::Styles { areas: vec![area(1, 1, 3, 2), area(5, 1, 6, 2)], patches: vec![StylePatch::Bold(true), StylePatch::Italic(true)] },
        ),
        (
            "styles that change no cell",
            vec![],
            Command::Styles { areas: vec![area(1, 1, 3, 2)], patches: vec![StylePatch::Bold(false), StylePatch::Italic(false)] },
        ),
        ("a fill", vec![], Command::Fill { source: area(2, 2, 3, 2), to: FillTo::Row(7) }),
        ("rows inserted", vec![], Command::InsertRows { sheet: 0, row: 2, count: 2 }),
        ("rows deleted", vec![], Command::DeleteRows { sheet: 0, row: 2, count: 2 }),
        ("columns inserted", vec![], Command::InsertColumns { sheet: 0, column: 1, count: 1 }),
        ("columns deleted", vec![], Command::DeleteColumns { sheet: 0, column: 1, count: 1 }),
        ("a column width", vec![], Command::ColumnWidth { sheet: 0, first: 1, last: 2, px: 120.0 }),
        ("a row height", vec![], Command::RowHeight { sheet: 0, first: 1, last: 2, px: 40.0 }),
        ("rows and columns frozen", vec![], Command::Freeze { sheet: 0, rows: 1, columns: 1 }),
        ("a freeze that changes no pane", vec![], Command::Freeze { sheet: 0, rows: 0, columns: 0 }),
        ("the grid lines", vec![], Command::GridLines { sheet: 0, show: false }),
        ("a sort", vec![], Command::Sort { area: area(1, 1, 7, 2), key_column: 1, descending: false, has_header: true }),
        ("duplicates removed", vec![], Command::RemoveDuplicates { area: area(1, 1, 7, 1), has_header: true }),
        ("a filter of several runs", vec![], Command::Filter { area: area(1, 1, 7, 1), column: 1, keep: Some(String::from("a")) }),
        ("a replace", vec![], Command::Replace { at: at(2, 1), needle: String::from("a"), replacement: String::from("z"), opts: plain }),
        ("a replace of all", vec![], Command::ReplaceAll { sheet: 0, needle: String::from("a"), replacement: String::from("z"), opts: plain }),
        ("a merge and center", vec![], merge(1, 1, 2, 2)),
        ("a merge over another merge", vec![merge(1, 1, 2, 2)], merge(2, 2, 3, 3)),
        ("an unmerge", vec![merge(1, 1, 2, 2)], Command::Unmerge { area: area(1, 1, 2, 2) }),
        ("a conditional format", vec![], rule()),
        ("conditional formats cleared", vec![rule()], Command::ClearConditional { area: area(1, 1, 7, 2) }),
        ("a sheet added", vec![], Command::AddSheet),
        ("a sheet renamed", vec![], Command::RenameSheet { sheet: 0, name: String::from("Data") }),
        ("a sheet copied", vec![], Command::DuplicateSheet { sheet: 0 }),
        ("a sheet coloured", vec![], Command::SheetColor { sheet: 0, color: Some(String::from("#FF0000")) }),
        ("a sheet moved", vec![Command::AddSheet], Command::MoveSheet { sheet: 0, to: 1 }),
        ("a sheet deleted", vec![Command::AddSheet], Command::DeleteSheet { sheet: 1 }),
        ("a name defined", vec![], Command::DefineName { name: String::from("Rent"), scope: None, formula: String::from("Sheet1!$B$2") }),
        (
            "a name deleted",
            vec![Command::DefineName { name: String::from("Rent"), scope: None, formula: String::from("Sheet1!$B$2") }],
            Command::DeleteName { name: String::from("Rent"), scope: None },
        ),
        ("a view", vec![], Command::Fetch),
        ("a recalculation", vec![], Command::Evaluate),
    ]
}

fn each_engine(check: impl Fn(&str, &mut dyn SheetEngine)) {
    check("the test engine", &mut FakeEngine::new());
    check("IronCalc", &mut IronCalcEngine::new_empty());
}

#[test]
fn the_steps_a_reply_counts_are_the_undos_that_take_the_command_back() {
    for (what, setup, command) in rows() {
        each_engine(|engine_name, engine| {
            book(engine);
            for step in setup.clone() {
                let ready = send(engine, step);
                assert!(ready.result.is_ok(), "{what} on {engine_name}: the setup is refused: {:?}", ready.result);
            }
            let before = depth(engine);
            let reply = send(engine, command.clone());
            let after = depth(engine);
            assert_eq!(
                reply.steps,
                after - before,
                "{what} on {engine_name}: the reply counts {} steps, Undo takes back {} (result {:?})",
                reply.steps,
                after - before,
                reply.result
            );
        });
    }
}

#[test]
fn a_view_and_a_recalculation_make_no_step() {
    each_engine(|engine_name, engine| {
        book(engine);
        assert_eq!(send(engine, Command::Fetch).steps, 0, "{engine_name}");
        assert_eq!(send(engine, Command::Evaluate).steps, 0, "{engine_name}");
    });
}

#[test]
fn undo_and_redo_make_no_step_and_leave_the_count_of_the_next_command_alone() {
    each_engine(|engine_name, engine| {
        book(engine);
        send(engine, Command::SetInput { at: at(1, 3), input: String::from("5") });
        assert_eq!(send(engine, Command::Undo).steps, 0, "{engine_name}");
        assert_eq!(send(engine, Command::Redo).steps, 0, "{engine_name}");
        assert_eq!(send(engine, Command::SetInput { at: at(2, 3), input: String::from("6") }).steps, 1, "{engine_name}");
    });
}

#[test]
fn a_refused_command_reports_the_steps_it_made_before_it_was_refused() {
    each_engine(|engine_name, engine| {
        book(engine);
        let before = depth(engine);
        let reply = send(engine, Command::Clear { areas: vec![area(1, 1, 2, 1), CellArea::spanning(9, 1, 1, 2, 2)] });
        assert!(reply.result.is_err(), "{engine_name}: the second area is on a sheet that is not there");
        assert_eq!(reply.steps, 1, "{engine_name}: the first area was cleared");
        assert_eq!(depth(engine) - before, 1, "{engine_name}: and Undo takes it back");
    });
}

#[test]
fn a_new_workbook_starts_the_count_over_and_makes_no_step() {
    each_engine(|engine_name, engine| {
        book(engine);
        assert_eq!(send(engine, Command::New { name: String::from("Other") }).steps, 0, "{engine_name}");
        assert_eq!(send(engine, Command::SetInput { at: at(1, 1), input: String::from("x") }).steps, 1, "{engine_name}");
    });
}
