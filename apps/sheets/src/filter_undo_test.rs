//! One filter is one Undo step and one Redo step, however many runs of rows it hides (the engine takes each run in as a step of its own).

use std::sync::mpsc::channel;

use super::*;
use crate::{
    engine::CellArea,
    fake_engine::FakeEngine,
    ironcalc_engine::IronCalcEngine,
    worker::{handle_with, EngineMsg, Reply, ViewRequest},
};

fn on(row: i32) -> CellAddr {
    CellAddr::new(0, row, 1)
}

/// A header in row 1 and, in rows 2 to 7, the kinds a, b, a, c, c, a: a filter on `a` hides rows 3, 5 and 6 as five runs.
fn kinds(engine: &mut dyn SheetEngine) {
    for (row, kind) in [(1, "Kind"), (2, "a"), (3, "b"), (4, "a"), (5, "c"), (6, "c"), (7, "a")] {
        engine.set_cell_input(on(row), kind).unwrap();
    }
}

fn send(engine: &mut dyn SheetEngine, command: Command) -> Reply {
    let (tx, _rx) = channel();
    let view = ViewRequest { sheet: 0, rows: vec![(1, 7)], columns: vec![(1, 1)], selection: Vec::new() };
    let reply = handle_with(engine, &EngineMsg { seq: 1, command, view, reply: tx }, &mut Origin::default());
    assert!(reply.result.is_ok(), "{:?}", reply.result);
    reply
}

fn keep(text: &str) -> Command {
    Command::Filter { area: CellArea { sheet: 0, row: 1, column: 1, width: 1, height: 7 }, column: 1, keep: Some(text.to_string()) }
}

fn clear_filter() -> Command {
    Command::Filter { area: CellArea { sheet: 0, row: 1, column: 1, width: 1, height: 7 }, column: 1, keep: None }
}

/// The rows 1 to 7 that are hidden.
fn hidden(engine: &dyn SheetEngine) -> Vec<i32> {
    (1..=7).filter(|&row| engine.row_hidden(0, row)).collect()
}

fn both(check: impl Fn(&mut dyn SheetEngine)) {
    check(&mut FakeEngine::new());
    check(&mut IronCalcEngine::new_empty());
}

#[test]
fn a_filter_of_five_runs_is_taken_back_by_one_undo_and_done_again_by_one_redo() {
    both(|engine| {
        kinds(engine);
        let reply = send(engine, keep("a"));
        assert_eq!(reply.count, Some(3));
        assert_eq!(hidden(engine), [3, 5, 6]);
        send(engine, Command::Undo);
        assert_eq!(hidden(engine), Vec::<i32>::new(), "every run is back, not the last one only");
        send(engine, Command::Redo);
        assert_eq!(hidden(engine), [3, 5, 6], "and every run is hidden again");
        send(engine, Command::Undo);
        assert_eq!(hidden(engine), Vec::<i32>::new());
    });
}

#[test]
fn the_step_before_a_filter_is_the_next_undo() {
    both(|engine| {
        kinds(engine);
        send(engine, keep("a"));
        send(engine, Command::Undo);
        send(engine, Command::Undo);
        assert_eq!(engine.cell_input(on(7)), "", "the last cell typed is taken back by the undo after the filter's");
        assert_eq!(engine.cell_input(on(6)), "c");
        send(engine, Command::Redo);
        assert_eq!(engine.cell_input(on(7)), "a");
        assert_eq!(hidden(engine), Vec::<i32>::new(), "the filter is still undone");
        send(engine, Command::Redo);
        assert_eq!(hidden(engine), [3, 5, 6]);
    });
}

#[test]
fn two_filters_one_after_the_other_are_two_steps() {
    both(|engine| {
        kinds(engine);
        send(engine, keep("a"));
        send(engine, keep("c"));
        assert_eq!(hidden(engine), [2, 3, 4, 7]);
        send(engine, Command::Undo);
        assert_eq!(hidden(engine), [3, 5, 6], "the first filter is what stays");
        send(engine, Command::Undo);
        assert_eq!(hidden(engine), Vec::<i32>::new());
        send(engine, Command::Redo);
        send(engine, Command::Redo);
        assert_eq!(hidden(engine), [2, 3, 4, 7]);
    });
}

#[test]
fn clearing_a_filter_is_a_step_of_its_own_and_undoing_it_brings_the_filter_back_whole() {
    both(|engine| {
        kinds(engine);
        send(engine, keep("a"));
        send(engine, clear_filter());
        assert_eq!(hidden(engine), Vec::<i32>::new());
        send(engine, Command::Undo);
        assert_eq!(hidden(engine), [3, 5, 6], "the cleared filter is back");
        send(engine, Command::Undo);
        assert_eq!(hidden(engine), Vec::<i32>::new(), "and the filter itself is taken back whole");
    });
}

#[test]
fn a_change_made_after_a_filter_is_undone_first_and_the_filter_is_not_touched_by_it() {
    both(|engine| {
        kinds(engine);
        send(engine, keep("a"));
        send(engine, Command::SetInput { at: on(2), input: "z".into() });
        send(engine, Command::Undo);
        assert_eq!(engine.cell_input(on(2)), "a", "the cell is back");
        assert_eq!(hidden(engine), [3, 5, 6], "the filter was not undone by that");
    });
}

#[test]
fn a_filter_of_one_run_is_one_step_as_well() {
    both(|engine| {
        kinds(engine);
        // every row is an `a`: a filter on `a` shows them all, a filter on `b` hides them all, each as one run
        for row in 2..=7 {
            engine.set_cell_input(on(row), "a").unwrap();
        }
        send(engine, keep("a"));
        assert_eq!(hidden(engine), Vec::<i32>::new());
        send(engine, keep("b"));
        assert_eq!(hidden(engine), [2, 3, 4, 5, 6, 7], "one run of six rows");
        send(engine, Command::Undo);
        assert_eq!(hidden(engine), Vec::<i32>::new());
    });
}
