use std::thread;

use super::*;

const WAIT: Duration = Duration::from_secs(5);

fn pipe() -> Arc<Pipe> {
    Pipe::new(Vec::new(), false, Box::new(|| {}), Box::new(()))
}

/// Everything that comes out of an answer: the parts of the head as text, the body, and how it ended.
fn all(text: &[&[u8]], head_only: bool, room: usize) -> (usize, Vec<u8>, bool) {
    let (pipe, mut parsed) = (pipe(), Parsed::new(head_only));
    let (mut heads, mut body) = (0, Vec::new());
    let mut take = |parsed: &mut Parsed| loop {
        match parsed.step(&pipe, room) {
            Step::Nothing => return None,
            Step::Broken => return Some(false),
            Step::Head { ends, .. } => {
                heads += 1;
                if ends {
                    return Some(true);
                }
            }
            Step::Body { bytes, ends } => {
                assert!(bytes.len() <= room);
                body.extend_from_slice(&bytes);
                if ends {
                    return Some(true);
                }
            }
        }
    };
    let mut end = None;
    for part in text {
        pipe.write(part, WAIT).unwrap();
        end = end.or_else(|| take(&mut parsed));
    }
    pipe.finish();
    let end = end.or_else(|| take(&mut parsed)).unwrap();
    (heads, body, end)
}

#[test]
fn an_answer_ends_by_its_length_by_its_chunks_or_with_the_thread() {
    let whole = |text: &[u8]| {
        // As one piece, and byte by byte.
        let once = all(&[text], false, 3);
        let bytes: Vec<&[u8]> = text.chunks(1).collect();
        assert_eq!(all(&bytes, false, 1_000), once, "{}", String::from_utf8_lossy(text));
        once
    };
    assert_eq!(whole(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"), (1, b"hello".to_vec(), true));
    assert_eq!(whole(b"HTTP/1.1 200 OK\r\n\r\nhello"), (1, b"hello".to_vec(), true));
    assert_eq!(whole(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nhel\r\n2;x=y\r\nlo\r\n0\r\n\r\n"), (1, b"hello".to_vec(), true));
    assert_eq!(whole(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nx"), (1, b"x".to_vec(), true));
    assert_eq!(whole(b"HTTP/1.1 304 Not Modified\r\nContent-Length: 7\r\n\r\n"), (1, Vec::new(), true));
    assert_eq!(whole(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n"), (1, Vec::new(), true));
    assert_eq!(all(&[b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\n"], true, 9), (1, Vec::new(), true));
}

#[test]
fn an_answer_that_breaks_off_is_broken_and_not_short() {
    for text in [&b""[..], b"HTTP/1.1 200", b"nonsense\r\n\r\n", b"HTTP/1.1 200 OK\r\nContent-Length: x\r\n\r\n", b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhel", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhel", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n", b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nhel\r\n"] {
        assert!(!all(&[text], false, 1_000).2, "{}", String::from_utf8_lossy(text));
    }
}

#[test]
fn a_thread_waits_for_a_client_that_is_slow_and_not_for_ever() {
    let pipe = pipe();
    let large = vec![0u8; MOST_WAITING];
    assert_eq!(pipe.write(&large, WAIT).unwrap(), MOST_WAITING);
    assert_eq!(pipe.write(b"x", Duration::from_millis(30)).unwrap_err().kind(), io::ErrorKind::TimedOut);
    thread::scope(|scope| {
        let waits = scope.spawn(|| pipe.write(b"x", WAIT));
        thread::sleep(Duration::from_millis(30));
        pipe.give_up();
        assert_eq!(waits.join().unwrap().unwrap_err().kind(), io::ErrorKind::BrokenPipe);
    });
    assert_eq!(pipe.read_by(&mut [0; 4], Instant::now() + WAIT).unwrap_err().kind(), io::ErrorKind::ConnectionReset);
    let silent = Pipe::new(Vec::new(), true, Box::new(|| {}), Box::new(()));
    assert_eq!(silent.read_by(&mut [0; 4], Instant::now() + Duration::from_millis(20)).unwrap_err().kind(), io::ErrorKind::TimedOut);
}

/// The place of the thread goes with the bytes of its answer: many answers that nobody takes would fill the memory while no thread is busy.
#[test]
fn what_a_request_holds_is_let_go_of_when_nothing_of_it_is_left() {
    let held = Arc::new(());
    let pipe = Pipe::new(Vec::new(), false, Box::new(|| {}), Box::new(Arc::clone(&held)));
    let thread = Arc::clone(&pipe);
    thread.write(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nx", Duration::ZERO).unwrap();
    thread.finish();
    drop(thread);
    assert_eq!(Arc::strong_count(&held), 2, "the thread is gone, the answer is not");
    drop(pipe);
    assert_eq!(Arc::strong_count(&held), 1);
}

/// The connection gives the place to the next request in the moment in which it counts this one as done: that one must not find it taken.
#[test]
fn a_request_that_both_sides_are_done_with_holds_nothing_also_while_its_thread_still_has_the_pipe() {
    let held = Arc::new(());
    let pipe = Pipe::new(Vec::new(), false, Box::new(|| {}), Box::new(Arc::clone(&held)));
    let thread = Arc::clone(&pipe);
    assert!(!pipe.is_over());
    assert_eq!(Arc::strong_count(&held), 2);
    thread.finish();
    assert!(pipe.is_over());
    assert_eq!(Arc::strong_count(&held), 1);
    drop(thread);
}

/// An app that takes the body more slowly than the client sends it: what was read goes.
#[test]
fn a_body_goes_through_and_does_not_pile_up() {
    let pipe = Pipe::new(Vec::new(), true, Box::new(|| {}), Box::new(()));
    let piece = vec![1u8; 16_384];
    let mut buffer = vec![0u8; 16_384];
    pipe.body(&piece, false);
    for _ in 0..500 {
        pipe.body(&piece, false);
        assert_eq!(pipe.read_by(&mut buffer, Instant::now()).unwrap(), piece.len());
    }
    let state = pipe.lock();
    assert!(state.input.len() < 200_000, "{} bytes are held of eight million", state.input.len());
}

/// A thread that writes in pieces where the connection waits for more: it hears of each of them.
#[test]
fn a_connection_that_found_too_little_hears_of_the_next_byte() {
    let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = Arc::clone(&woken);
    let pipe = Pipe::new(Vec::new(), false, Box::new(move || { count.fetch_add(1, std::sync::atomic::Ordering::SeqCst); }), Box::new(()));
    let mut parsed = Parsed::new(false);
    let heard = || woken.load(std::sync::atomic::Ordering::SeqCst);
    pipe.write(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n", Duration::ZERO).unwrap();
    assert!(matches!(parsed.step(&pipe, 100), Step::Head { .. }));
    assert_eq!(parsed.step(&pipe, 100), Step::Body { bytes: b"a".to_vec(), ends: false });
    assert_eq!(parsed.step(&pipe, 100), Step::Nothing, "the end of the chunk is there, the size of the next one is not");
    let before = heard();
    pipe.write(b"1\r\nb\r\n0\r\n\r\n", Duration::ZERO).unwrap();
    assert_eq!(heard(), before + 1);
    assert_eq!(parsed.step(&pipe, 100), Step::Body { bytes: b"b".to_vec(), ends: false });
}
