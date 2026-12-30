use std::io::ErrorKind;
use std::os::fd::AsFd;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

/// What init gives to the store and to the two programs.
fn ends() -> (Lines, Lines) {
    let (mut store, mut programs) = (Lines::default(), Lines::default());
    for name in [LineName::Rows, LineName::Copies] {
        let (one, other) = Line::pair().unwrap();
        store.put(name, one);
        programs.put(name, other);
    }
    (store, programs)
}

#[tokio::test]
async fn a_question_of_the_store_comes_to_the_right_program() {
    let (mut store, mut programs) = ends();
    let beside = Beside::take(&mut store).unwrap();
    let rows = Wires::of(&mut programs, LineName::Rows).unwrap();
    let copies = Wires::of(&mut programs, LineName::Copies).unwrap();
    for (opens, wires, word) in [
        (beside.rows.unwrap(), rows, b"rows"),
        (beside.copies.unwrap(), copies, b"copy"),
    ] {
        let mut asks = opens.open().unwrap();
        asks.write_all(word).await.unwrap();
        let mut answers = wires.next().await.unwrap().unwrap();
        let mut heard = [0u8; 4];
        answers.read_exact(&mut heard).await.unwrap();
        assert_eq!(&heard, word);
    }
}

#[tokio::test]
async fn a_store_without_lines_does_all_of_it_itself() {
    let beside = Beside::take(&mut Lines::default()).unwrap();
    assert!(beside.rows.is_none() && beside.copies.is_none() && beside.keys.is_none());
    let none = Wires::of(&mut Lines::default(), LineName::Rows);
    assert_eq!(none.err().map(|why| why.kind()), Some(ErrorKind::NotFound));
}

/// The question about a key waits on a thread, and the program answers it like the others.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_about_a_key_comes_to_the_program_with_the_keys() {
    let (ours, theirs) = Line::pair().unwrap();
    let (mut store, mut program) = (Lines::default(), Lines::default());
    store.put(LineName::Keys, ours);
    program.put(LineName::Keys, theirs);
    let keys = Beside::take(&mut store).unwrap().keys.unwrap();
    let wires = Wires::of(&mut program, LineName::Keys).unwrap();
    let asks = tokio::task::spawn_blocking(move || {
        let mut wire = keys.connect(Duration::from_secs(10)).unwrap();
        wire.write_all(b"which?").unwrap();
        let mut answer = [0u8; 3];
        wire.read_exact(&mut answer).unwrap();
        answer
    });
    let mut answers = wires.next().await.unwrap().unwrap();
    let mut heard = [0u8; 6];
    answers.read_exact(&mut heard).await.unwrap();
    assert_eq!(&heard, b"which?");
    answers.write_all(b"one").await.unwrap();
    assert_eq!(&asks.await.unwrap(), b"one");
}

/// A store that somebody took over sends what it likes. The program goes on, and the next store is answered.
#[tokio::test]
async fn nonsense_on_the_line_does_not_end_the_program() {
    let (ours, theirs) = Line::pair().unwrap();
    let store = Line::of(ours).unwrap();
    let mut lines = Lines::default();
    lines.put(LineName::Rows, theirs);
    let wires = Wires::of(&mut lines, LineName::Rows).unwrap();

    let file = std::fs::File::open("/dev/null").unwrap();
    store
        .give(b"a word of another length", file.as_fd())
        .unwrap();
    store.give(b"w", file.as_fd()).unwrap();
    let opens: &dyn Opens = &store;
    let mut asks = opens.open().unwrap();
    asks.write_all(b"now").await.unwrap();

    let mut answers = wires.next().await.unwrap().unwrap();
    let mut heard = [0u8; 3];
    answers.read_exact(&mut heard).await.unwrap();
    assert_eq!(&heard, b"now");
}
