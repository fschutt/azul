use std::{
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
    time::Duration,
};

use crate::{
    engine::{CellAddr, SheetEngine},
    fake_engine::{FakeEngine, PANICS_WHEN_SHOWN, PANICS_WHEN_TYPED},
    worker::{spawn_engine, Command, EngineMsg, Reply, ViewRequest},
};

/// A window with a workbook of its own: sends a command, waits for the answer.
struct Window {
    engine: Sender<EngineMsg>,
    seq: u64,
    reply: Sender<Reply>,
    replies: Receiver<Reply>,
}

impl Window {
    fn open() -> Self {
        let (reply, replies) = channel();
        Self { engine: spawn_engine(|| Box::new(FakeEngine::new())).expect("the thread"), seq: 0, reply, replies }
    }

    /// The first three rows of A are in view.
    fn ask(&mut self, command: Command) -> Reply {
        self.seq += 1;
        let view = ViewRequest { sheet: 0, rows: vec![(1, 3)], columns: vec![(1, 1)], selection: Vec::new() };
        self.engine.send(EngineMsg { seq: self.seq, command, view, reply: self.reply.clone() }).expect("the engine takes messages");
        let reply = self.replies.recv_timeout(Duration::from_secs(20)).expect("an answer");
        assert_eq!(reply.seq, self.seq);
        reply
    }

    fn type_in(&mut self, row: i32, input: &str) -> Reply {
        self.ask(Command::SetInput { at: CellAddr::new(0, row, 1), input: input.into() })
    }
}

fn shown(reply: &Reply) -> Vec<(i32, String)> {
    reply.snapshot.cells.iter().map(|cell| (cell.row, cell.formatted.clone())).collect()
}

fn cells(expected: &[(i32, &str)]) -> Vec<(i32, String)> {
    expected.iter().map(|(row, text)| (*row, (*text).to_string())).collect()
}

fn file_with(text: &str) -> Arc<Vec<u8>> {
    let mut engine = FakeEngine::new();
    engine.set_cell_input(CellAddr::new(0, 1, 1), text).expect("a cell");
    Arc::new(engine.save_xlsx().expect("a file"))
}

#[test]
fn an_edit_that_makes_the_engine_panic_is_refused_and_the_work_before_it_stays() {
    let mut window = Window::open();
    let bytes = file_with("from the file");
    assert_eq!(window.ask(Command::Load { bytes, name: "book".into(), peek: None, token: None }).result, Ok(()));
    window.type_in(2, "typed");
    // twice: the second engine is behind the same wall
    for _ in 0..2 {
        let refused = window.type_in(3, PANICS_WHEN_TYPED);
        assert!(format!("{:?}", refused.result).contains("azsheets-engine-failed"), "{:?}", refused.result);
        assert_eq!(shown(&refused), cells(&[(1, "from the file"), (2, "typed")]));
    }
    let after = window.type_in(3, "goes on");
    assert_eq!(after.result, Ok(()));
    assert_eq!(shown(&after), cells(&[(1, "from the file"), (2, "typed"), (3, "goes on")]));
}

#[test]
fn the_work_before_and_after_a_save_is_both_there_after_a_panic() {
    let mut window = Window::open();
    window.type_in(1, "before the save");
    assert!(window.ask(Command::Save).saved.is_some());
    window.type_in(2, "after it");
    window.ask(Command::Undo);
    window.type_in(3, "after the undo");
    let refused = window.type_in(1, PANICS_WHEN_TYPED);
    assert_eq!(shown(&refused), cells(&[(1, "before the save"), (3, "after the undo")]));
}

/// The saved file has no steps to undo. With it alone the 100 came back, and the next save wrote it into the file.
#[test]
fn what_was_undone_across_a_save_stays_undone_after_a_panic() {
    let mut window = Window::open();
    window.type_in(1, "stays");
    window.type_in(2, "100");
    assert!(window.ask(Command::Save).saved.is_some());
    assert_eq!(window.ask(Command::Undo).result, Ok(()));
    let refused = window.type_in(3, PANICS_WHEN_TYPED);
    assert_eq!(shown(&refused), cells(&[(1, "stays")]));
}

#[test]
fn what_was_done_again_across_a_save_is_there_after_a_panic() {
    let mut window = Window::open();
    window.type_in(1, "stays");
    window.type_in(2, "100");
    window.ask(Command::Undo);
    assert!(window.ask(Command::Save).saved.is_some());
    assert_eq!(window.ask(Command::Redo).result, Ok(()));
    let refused = window.type_in(3, PANICS_WHEN_TYPED);
    assert_eq!(shown(&refused), cells(&[(1, "stays"), (2, "100")]));
}

/// The command went well and the picture of the cells did not: the edit is not done, and the window can show the workbook again.
#[test]
fn a_cell_that_cannot_be_shown_is_not_written() {
    let mut window = Window::open();
    window.type_in(1, "stays");
    let refused = window.type_in(2, PANICS_WHEN_SHOWN);
    assert!(refused.result.is_err());
    assert_eq!(shown(&refused), cells(&[(1, "stays")]));
}

/// A workbook that came with such a cell: every view of it panics, also the one the answer is made for.
#[test]
fn a_view_that_panics_every_time_is_answered_without_cells_and_the_others_work() {
    let mut window = Window::open();
    window.type_in(1, "stays");
    let bytes = {
        let mut engine = FakeEngine::new();
        engine.set_cell_input(CellAddr::new(0, 9, 1), PANICS_WHEN_SHOWN).expect("a cell");
        Arc::new(engine.save_xlsx().expect("a file"))
    };
    window.ask(Command::Load { bytes, name: "book".into(), peek: None, token: None });
    window.seq += 1;
    let view = ViewRequest { sheet: 0, rows: vec![(8, 9)], columns: vec![(1, 1)], selection: Vec::new() };
    window.engine.send(EngineMsg { seq: window.seq, command: Command::Fetch, view, reply: window.reply.clone() }).expect("sent");
    let refused = window.replies.recv_timeout(Duration::from_secs(20)).expect("an answer");
    assert!(refused.result.is_err());
    assert_eq!(shown(&refused), cells(&[]));
    let first_rows = window.type_in(1, "typed");
    assert_eq!(first_rows.result, Ok(()));
    assert_eq!(shown(&first_rows), cells(&[(1, "typed")]));
}

/// Without this the window would wait for an answer for ever: the thread of the panic sleeps, and it had the way back.
#[test]
fn a_workbook_that_cannot_be_made_again_lets_go_of_its_messages() {
    let made = std::sync::atomic::AtomicUsize::new(0);
    let engine = spawn_engine(move || {
        assert_eq!(made.fetch_add(1, std::sync::atomic::Ordering::SeqCst), 0, "a second engine cannot start");
        Box::new(FakeEngine::new())
    })
    .expect("the thread");
    let (reply, replies) = channel();
    let command = Command::SetInput { at: CellAddr::new(0, 1, 1), input: PANICS_WHEN_TYPED.into() };
    engine.send(EngineMsg { seq: 1, command, view: ViewRequest::default(), reply }).expect("sent");
    assert!(matches!(replies.recv_timeout(Duration::from_secs(20)), Err(std::sync::mpsc::RecvTimeoutError::Disconnected)));
    let (reply, _replies) = channel();
    let mut sent = engine.send(EngineMsg { seq: 2, command: Command::Fetch, view: ViewRequest::default(), reply: reply.clone() });
    for seq in 3..200 {
        if sent.is_err() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
        sent = engine.send(EngineMsg { seq, command: Command::Fetch, view: ViewRequest::default(), reply: reply.clone() });
    }
    assert!(sent.is_err(), "the window hears that there is no engine");
}
