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
