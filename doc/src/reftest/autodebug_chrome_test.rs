//! How we learn the port of a Chrome that we started.

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use super::cdp::debug_port;

#[test]
fn the_port_is_read_from_a_line_that_comes_in_pieces() {
    let (tell, messages) = mpsc::channel();
    for piece in [
        "[1229/ERROR] no bus\nDevTools listening on ws://127.",
        "0.0.1:43",
        "817/devtools/browser/4f",
    ] {
        tell.send(piece.as_bytes().to_vec()).unwrap();
    }
    assert_eq!(
        debug_port(&messages, Duration::from_secs(5), || true),
        Ok(43817)
    );
}

#[test]
fn a_chrome_that_says_nothing_is_given_up_after_the_limit() {
    let (_tell, messages) = mpsc::channel::<Vec<u8>>();
    let began = Instant::now();
    let said = debug_port(&messages, Duration::from_millis(300), || true).unwrap_err();
    assert!(said.contains("within 300ms"), "{said}");
    assert!(began.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_chrome_that_ends_is_told_with_its_last_words() {
    let (tell, messages) = mpsc::channel();
    tell.send(b"libnss3.so: cannot open shared object file\n".to_vec())
        .unwrap();
    let said = debug_port(&messages, Duration::from_secs(60), || false).unwrap_err();
    assert!(said.contains("libnss3.so"), "{said}");
}
