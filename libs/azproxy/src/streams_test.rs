use std::{
    io::{self, Write},
    sync::mpsc,
    thread,
    time::Duration,
};

use super::*;

#[test]
fn another_thread_can_write_to_the_standard_error_stream_while_the_run_holds_the_streams() {
    let (_out, _err) = standard_streams();
    let (done, wait) = mpsc::channel();
    thread::spawn(move || {
        let wrote = io::stderr().write_all(b"").is_ok();
        let _ = done.send(wrote);
    });
    assert_eq!(wait.recv_timeout(Duration::from_secs(20)), Ok(true), "a thread that writes to the standard error stream waits for the program for ever: the streams of the program are locked");
}

#[test]
fn another_thread_can_write_to_the_standard_output_stream_while_the_run_holds_the_streams() {
    let (_out, _err) = standard_streams();
    let (done, wait) = mpsc::channel();
    thread::spawn(move || {
        let wrote = io::stdout().write_all(b"").is_ok();
        let _ = done.send(wrote);
    });
    assert_eq!(wait.recv_timeout(Duration::from_secs(20)), Ok(true), "a thread that writes to the standard output stream waits for the program for ever: the streams of the program are locked");
}

/// The name of a file in a repository, or of a site on a server that a stranger holds, is in many lines that a person reads.
#[test]
fn what_others_wrote_cannot_change_the_terminal_and_a_file_gets_it_as_it_is() {
    let written = |to: To, pieces: &[&[u8]]| {
        let mut out = Shown::new(Vec::new(), to);
        for piece in pieces {
            assert_eq!(out.write(piece).unwrap(), piece.len());
        }
        String::from_utf8_lossy(&out.out).into_owned()
    };
    let bad = "a\u{1b}[2Jb \u{202e}gnp.exe\n\tnext \u{1b}[31mred\u{1b}[0m \u{fc}\r\n";
    assert_eq!(written(To::Terminal, &[bad.as_bytes()]), "a\\u{1b}[2Jb \\u{202e}gnp.exe\n\tnext \u{1b}[31mred\u{1b}[0m \u{fc}\n");
    assert_eq!(written(To::Another, &[bad.as_bytes()]), bad);
    // A letter that comes in two pieces is one letter, and bytes that are none do not stop the rest.
    assert_eq!(written(To::Terminal, &[b"\xe2\x82", b"\xac 5"]), "\u{20ac} 5");
    assert_eq!(written(To::Terminal, &[b"\xff a\xc3", b"\xbc"]), "\u{fffd} a\u{fc}");
}
