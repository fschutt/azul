use std::{io::Read, os::fd::FromRawFd};

use super::*;

/// The end that is read, and the end that we write.
fn pipe() -> (std::fs::File, OwnedFd) {
    let mut ends = [0i32; 2];
    assert_eq!(
        unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) },
        0
    );
    unsafe {
        (
            std::fs::File::from_raw_fd(ends[0]),
            OwnedFd::from_raw_fd(ends[1]),
        )
    }
}

const SHORT: Limits = Limits {
    without_progress: Duration::from_millis(50),
    in_all: Duration::from_secs(20),
};

/// Longer than a pipe holds.
const LONG: usize = 300_000;

/// A text longer than the pipe arrives whole, and its end is told.
#[test]
fn a_reader_gets_all_of_it() {
    let (mut reader, writer) = pipe();
    let sent: Vec<u8> = (0..LONG).map(|n| (n % 251) as u8).collect();
    assert_eq!(
        Outgoing::default().serve(writer, sent.clone()),
        Request::Served
    );
    let mut got = Vec::new();
    reader
        .read_to_end(&mut got)
        .expect("the pipe is read to its end");
    assert!(got == sent, "{} of {} bytes", got.len(), sent.len());
}

/// The other program asks for the text and sleeps. The window goes on at once: `serve` comes back while nobody reads.
///
/// Mutation: the bytes are written before `serve` comes back: this test hangs.
#[test]
fn a_reader_that_sleeps_does_not_stop_the_window() {
    let (mut reader, writer) = pipe();
    let pastes = Outgoing::default();
    assert_eq!(
        pastes.serve_within(writer, vec![b'x'; LONG], SHORT),
        Request::Served
    );
    // The thread gives up by itself and closes the pipe.
    while Arc::strong_count(&pastes.running) > 1 {
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut got = Vec::new();
    reader.read_to_end(&mut got).expect("the pipe is closed");
    assert!(got.len() < LONG, "nobody read for longer than the limit");
}

/// Both limits count, and a reader that went away ends it at once.
#[test]
fn the_writing_ends_by_itself() {
    let (reader, writer) = pipe();
    assert_eq!(
        write_to_the_end(&writer, &vec![b'x'; LONG], SHORT),
        Written::TooSlow
    );
    drop(reader);
    assert_eq!(write_to_the_end(&writer, b"more", SHORT), Written::NoReader);

    let (_reader, writer) = pipe();
    let no_time = Limits {
        without_progress: Duration::from_secs(20),
        in_all: Duration::from_millis(50),
    };
    assert_eq!(
        write_to_the_end(&writer, &vec![b'x'; LONG], no_time),
        Written::TooSlow
    );
    assert_eq!(write_to_the_end(&writer, b"", no_time), Written::All);
}

/// A program that asks again and again and never reads gets a limited number of threads.
#[test]
fn a_program_that_only_asks_gets_a_limited_number_of_threads() {
    let pastes = Outgoing::default();
    let mut readers = Vec::new();
    for _ in 0..AT_ONCE {
        let (reader, writer) = pipe();
        assert_eq!(pastes.serve(writer, vec![b'x'; LONG]), Request::Served);
        readers.push(reader);
    }
    let (mut reader, writer) = pipe();
    assert_eq!(pastes.serve(writer, vec![b'x'; LONG]), Request::TooMany);
    let mut got = Vec::new();
    reader
        .read_to_end(&mut got)
        .expect("the pipe is closed at once");
    assert!(got.is_empty());
}
