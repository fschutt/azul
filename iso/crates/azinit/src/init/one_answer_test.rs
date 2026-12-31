use std::io::Write as _;

use super::*;

const LIMITS: Limits = Limits {
    bytes: 64 << 10,
    time: Duration::from_secs(120),
};

#[test]
fn an_answer_ends_with_its_line_and_not_before() {
    let (line, mut theirs) = UnixStream::pair().unwrap();
    let program = std::thread::spawn(move || {
        theirs.write_all(b"one").unwrap();
        std::thread::sleep(Duration::from_millis(50));
        theirs.write_all(b" two").unwrap();
    });
    assert_eq!(up_to_the_end(line, LIMITS).unwrap(), b"one two");
    program.join().unwrap();
}

/// A program that says a word now and then would hold init up for good, if each word began the time again.
#[test]
fn a_line_that_does_not_end_is_given_up() {
    let (line, mut theirs) = UnixStream::pair().unwrap();
    let program = std::thread::spawn(move || {
        while theirs.write_all(b".").is_ok() {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let since = Instant::now();
    let short = Limits {
        time: Duration::from_millis(200),
        ..LIMITS
    };
    let error = up_to_the_end(line, short).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    let took = since.elapsed();
    assert!(took < Duration::from_secs(20), "{took:?}");
    program.join().unwrap();
}

#[test]
fn more_than_an_answer_is_not_kept() {
    let (line, mut theirs) = UnixStream::pair().unwrap();
    let program = std::thread::spawn(move || while theirs.write_all(&[b'x'; 4096]).is_ok() {});
    let error = up_to_the_end(line, LIMITS).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    program.join().unwrap();
}
