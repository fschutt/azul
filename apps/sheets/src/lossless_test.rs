use std::sync::{mpsc::channel, Arc};

use azoffice::patch::{self, Patch};

use super::*;
use crate::{
    engine::{CellArea, StylePatch},
    ironcalc_engine::IronCalcEngine,
    worker::{handle_with, EngineMsg, Reply, ViewRequest},
};

fn at(row: i32, column: i32) -> CellAddr {
    CellAddr::new(0, row, column)
}

/// A workbook of the engine with two parts the engine does not know: a chart and a picture.
fn workbook_with_a_chart() -> Vec<u8> {
    let mut e = IronCalcEngine::new_empty();
    e.set_cell_input(at(1, 1), "Region").unwrap();
    e.set_cell_input(at(1, 2), "42").unwrap();
    e.set_cell_input(at(2, 1), "=B1*2").unwrap();
    e.set_cell_input(at(3, 1), "north").unwrap();
    let bytes = e.save_xlsx().unwrap();
    let info = patch::listing(&bytes).unwrap();
    let mut extra = Patch::default();
    extra.set("xl/charts/chart1.xml", b"<c:chartSpace/>".to_vec(), &info);
    extra.set("xl/media/image1.png", vec![1, 2, 3, 4], &info);
    patch::apply(&bytes, &extra).unwrap()
}

/// One workbook, one engine thread's state, the messages of a session.
struct Session {
    engine: IronCalcEngine,
    origin: Origin,
    seq: u64,
}

impl Session {
    fn open(bytes: &[u8]) -> Self {
        let mut session = Self { engine: IronCalcEngine::new_empty(), origin: Origin::default(), seq: 0 };
        let reply = session.send(Command::Load { bytes: Arc::new(bytes.to_vec()), name: "book".into(), peek: None, token: None });
        assert!(reply.result.is_ok(), "{:?}", reply.result);
        session
    }

    fn send(&mut self, command: Command) -> Reply {
        self.seq += 1;
        let (tx, _rx) = channel();
        let view = ViewRequest { sheet: 0, rows: vec![(1, 3)], columns: vec![(1, 3)], selection: Vec::new() };
        handle_with(&mut self.engine, &EngineMsg { seq: self.seq, command, view, reply: tx }, &mut self.origin)
    }

    fn set(&mut self, row: i32, column: i32, input: &str) {
        let reply = self.send(Command::SetInput { at: at(row, column), input: input.into() });
        assert!(reply.result.is_ok(), "{:?}", reply.result);
    }

    fn save(&mut self) -> Reply {
        let reply = self.send(Command::Save);
        assert!(reply.result.is_ok(), "{:?}", reply.result);
        reply
    }
}

fn loaded(bytes: &[u8]) -> IronCalcEngine {
    let mut e = IronCalcEngine::new_empty();
    e.load_xlsx(bytes, "back").unwrap();
    e
}

#[test]
fn a_workbook_nobody_changed_is_saved_as_the_file_it_was() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    let reply = session.save();
    assert_eq!(reply.saved.as_deref(), Some(original.as_slice()));
    assert!(reply.lossy.is_empty());
}

#[test]
fn changed_cells_are_patched_in_and_every_other_part_stays_byte_for_byte() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    session.set(1, 2, "43");
    session.set(4, 1, "added by hand");
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
    let saved = reply.saved.unwrap();
    let cmp = patch::compare(&original, &saved).unwrap();
    assert!(cmp.same.contains(&"xl/charts/chart1.xml".to_string()) && cmp.same.contains(&"xl/media/image1.png".to_string()), "{cmp:?}");
    assert!(cmp.changed.iter().any(|p| p.starts_with("xl/worksheets/")), "{cmp:?}");
    assert!(cmp.changed.iter().all(|p| p.starts_with("xl/worksheets/") || p == "xl/calcChain.xml" || p == "[Content_Types].xml" || p.ends_with(".rels")), "{cmp:?}");
    // and the file says what the person typed, with the dependent formula calculated again
    let back = loaded(&saved);
    assert_eq!(back.cell_input(at(1, 2)), "43");
    assert_eq!(back.cell_input(at(4, 1)), "added by hand");
    assert_eq!(back.cell_input(at(1, 1)), "Region");
    assert_eq!(back.cell_formatted(at(2, 1)), "86");
}

#[test]
fn a_cleared_cell_and_a_changed_formula_are_patched_too() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    session.set(3, 1, "");
    session.set(2, 1, "=B1+1");
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
    let saved = reply.saved.unwrap();
    assert!(patch::compare(&original, &saved).unwrap().same.contains(&"xl/charts/chart1.xml".to_string()));
    let back = loaded(&saved);
    assert_eq!(back.cell_input(at(3, 1)), "");
    assert_eq!(back.cell_input(at(2, 1)), "=B1+1");
    assert_eq!(back.cell_formatted(at(2, 1)), "43");
}

#[test]
fn what_a_patch_cannot_write_is_named_and_the_engine_writes_the_file() {
    let original = workbook_with_a_chart();
    for (command, why) in [
        (Command::ClearFormats { areas: vec![CellArea::cell(at(1, 1))] }, "azsheets-lossy-formats"),
        (Command::Styles { areas: vec![CellArea { sheet: 0, row: 1, column: 2, width: 1, height: crate::engine::LAST_ROW }], patches: vec![StylePatch::Bold(true)] }, "azsheets-lossy-formats"),
    ] {
        let mut session = Session::open(&original);
        session.set(1, 2, "50");
        let reply = session.send(command);
        assert!(reply.result.is_ok(), "{:?}", reply.result);
        let saved = session.save();
        assert_eq!(saved.lossy, vec![why]);
        assert!(saved.saved.as_deref().is_some_and(|b| b.starts_with(b"PK")));
        let cmp = patch::compare(&original, saved.saved.as_deref().unwrap()).unwrap();
        assert!(cmp.missing.contains(&"xl/charts/chart1.xml".to_string()), "the engine's file has no chart: {why}");
    }
}

#[test]
fn a_changed_look_is_patched_in_as_a_cell_format_and_the_other_parts_stay() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    for patch in [StylePatch::Bold(true), StylePatch::Fill(Some("#FFFF00".into())), StylePatch::NumberFormat("0.00".into())] {
        let reply = session.send(Command::Styles { areas: vec![CellArea::cell(at(1, 2))], patches: vec![patch] });
        assert!(reply.result.is_ok(), "{:?}", reply.result);
    }
    session.set(1, 2, "43");
    let reply = session.save();
    assert!(reply.lossy.is_empty(), "{:?}", reply.lossy);
    let saved = reply.saved.unwrap();
    let cmp = patch::compare(&original, &saved).unwrap();
    assert!(cmp.same.contains(&"xl/charts/chart1.xml".to_string()), "{cmp:?}");
    assert!(cmp.changed.contains(&"xl/styles.xml".to_string()), "{cmp:?}");
    let back = loaded(&saved);
    let style = back.cell_own_style(at(1, 2));
    assert!(style.bold && style.fill.as_deref() == Some("#FFFF00") && style.num_fmt == "0.00", "{style:?}");
    assert_eq!(back.cell_input(at(1, 2)), "43");
    // the cell next to it did not change
    assert_eq!(back.cell_own_style(at(1, 1)), loaded(&original).cell_own_style(at(1, 1)));
}

#[test]
fn a_look_that_a_patch_cannot_write_is_named() {
    let original = workbook_with_a_chart();
    let mut session = Session::open(&original);
    let reply = session.send(Command::Styles { areas: vec![CellArea::cell(at(1, 1))], patches: vec![StylePatch::Borders { preset: crate::engine::BorderPreset::All, color: "#000000".into() }] });
    assert!(reply.result.is_ok(), "{:?}", reply.result);
    assert_eq!(session.save().lossy, vec!["azsheets-lossy-formats"]);
}

#[test]
fn a_workbook_made_here_has_no_file_to_lose() {
    let mut session = Session { engine: IronCalcEngine::new_empty(), origin: Origin::default(), seq: 0 };
    let reply = session.send(Command::New { name: "fresh".into() });
    assert!(reply.result.is_ok());
    session.set(1, 1, "1");
    let saved = session.save();
    assert!(saved.lossy.is_empty());
    assert!(saved.saved.as_deref().is_some_and(|b| b.starts_with(b"PK")));
}

#[test]
fn every_command_is_classified() {
    // a command that reads changes nothing; the contents of cells are patched; the rest is named
    assert_eq!(classify(&Command::Save), Class::Reads);
    assert_eq!(classify(&Command::Undo), Class::Contents);
}

#[test]
fn a_formula_of_a_german_engine_is_written_the_way_every_file_has_it() {
    assert_eq!(in_the_file("ROUND(A1*1,5;2)", true), "ROUND(A1*1.5,2)");
    assert_eq!(in_the_file("IF(A1=\"a;b,c\";'Jan; Feb'!B2;0)", true), "IF(A1=\"a;b,c\",'Jan; Feb'!B2,0)");
    assert_eq!(in_the_file("SUM({1;2/3;4})/2", true), "SUM({1,2;3,4})/2");
    assert_eq!(in_the_file("IF(A1,1.5,2)", false), "IF(A1,1.5,2)");
}

/// What a heavy workbook shows while its engine is not ready is what the engine shows and reads afterwards.
#[test]
fn a_formula_of_a_file_is_shown_the_way_a_german_engine_reads_it() {
    for (file, window) in [
        ("ROUND(A1*1.5,2)", "ROUND(A1*1,5;2)"),
        ("IF(A1=\"a;b,c 1.5\",'Jan; Feb'!B2,.5)", "IF(A1=\"a;b,c 1.5\";'Jan; Feb'!B2;,5)"),
        ("NORM.S.DIST(1.25,TRUE)", "NORM.S.DIST(1,25;TRUE)"),
        ("SUM({1,2;3,4})/2", "SUM({1;2\\3;4})/2"),
    ] {
        assert_eq!(in_the_window(file, true), window);
        assert_eq!(in_the_file(window, true), file, "and back");
        assert_eq!(in_the_window(file, false), file);
    }
}
