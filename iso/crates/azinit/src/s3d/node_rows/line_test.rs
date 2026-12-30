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
async fn a_store_without_lines_does_both_itself() {
    let beside = Beside::take(&mut Lines::default()).unwrap();
    assert!(beside.rows.is_none() && beside.copies.is_none());
    let none = Wires::of(&mut Lines::default(), LineName::Rows);
    assert_eq!(none.err().map(|why| why.kind()), Some(ErrorKind::NotFound));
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
