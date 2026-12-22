use std::time::{Duration, Instant};

use super::*;

#[test]
fn the_kind_of_an_answer_is_read_and_its_bytes_go_on_unchanged() {
    let answer = b"HTTP/1.1 200 OK\r\nX-A: b\r\ncontent-type:  text/html; charset=utf-8 \r\n\r\n<p>content-type: no</p>";
    for size in [1usize, 3, 20, 500] {
        let mut out = Vec::new();
        let mut look = Look::new(&mut out, Instant::now());
        look.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").unwrap();
        answer.chunks(size).for_each(|part| look.write_all(part).unwrap());
        assert_eq!(look.kind(), Some("text/html; charset=utf-8"), "{size}");
        assert_eq!(out, [&b"HTTP/1.1 100 Continue\r\n\r\n"[..], answer].concat());
    }
    assert_eq!(kind_of(b"HTTP/1.1 200 OK\r\n\r\nContent-Type: text/html\r\n"), None, "the body is no head");
    assert_eq!(kind_of(b""), None);
}

/// A writer that takes a few bytes at a time and is slow, as a visitor far away.
struct Slow(Vec<u8>);

impl std::io::Write for Slow {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        std::thread::sleep(Duration::from_millis(5));
        let count = bytes.len().min(7);
        self.0.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_slow_visitor_does_not_make_the_server_slow() {
    let mut look = Look::new(Slow(Vec::new()), Instant::now());
    look.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n").unwrap();
    look.write_all(&[b'x'; 200]).unwrap();
    assert_eq!(look.kind(), Some("text/html"));
    assert!(look.started.elapsed() > Duration::from_millis(150));
    assert!(look.made_in() < Duration::from_millis(100), "{:?}", look.made_in());
    let none = Look::new(Slow(Vec::new()), Instant::now() - Duration::from_secs(2));
    assert!(none.made_in() >= Duration::from_secs(2), "no answer at all");
}
