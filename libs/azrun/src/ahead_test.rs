use std::{sync::Arc, thread, time::Duration};

use super::*;
use crate::{
    bodies::{Bodies, MostBytes, OnDisk},
    testkit::Scratch,
};

const MIB: u64 = 1024 * 1024;

fn ahead(scratch: &Scratch, of_a_site: u64) -> Ahead {
    let most = MostBytes { of_all_sites: 100 * MIB, of_a_site, stay_free: 0 };
    Ahead::new(scratch.path().join("spool"), "answer".to_string(), 1000, Bodies::default().space(&Arc::new(OnDisk::default()), most))
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(20)
}

/// All bytes until the end, and the end.
fn rest(ahead: &Ahead) -> (Vec<u8>, End) {
    let (mut all, mut buffer) = (Vec::new(), Vec::new());
    loop {
        match ahead.next(&mut buffer).unwrap() {
            Next::Bytes => all.extend_from_slice(&buffer),
            Next::End(end) => return (all, end),
        }
    }
}

/// 300,000 numbered bytes in pieces of all lengths.
fn write_all(app: &mut FromTheApp<'_>) -> Vec<u8> {
    let bytes: Vec<u8> = (0..300_000u32).map(|at| (at % 251) as u8).collect();
    let mut left = bytes.as_slice();
    let mut size = 1;
    while !left.is_empty() {
        let (piece, behind) = left.split_at(size.min(left.len()));
        app.write_all(piece).unwrap();
        left = behind;
        size = size * 3 % 7919 + 1;
    }
    bytes
}

#[test]
fn an_app_has_written_its_answer_before_the_visitor_reads_the_first_byte() {
    let scratch = Scratch::new("ahead");
    let ahead = ahead(&scratch, 100 * MIB);
    let mut app = ahead.from_the_app(soon());
    let bytes = write_all(&mut app);
    app.is_whole();
    assert_eq!(fs::read_dir(scratch.path().join("spool")).unwrap().count(), 0, "the file has no name");
    let (read, end) = rest(&ahead);
    assert!(read == bytes, "{} of {}", read.len(), bytes.len());
    assert_eq!((end, ahead.pace()), (End::Whole, Pace::OfTheApp));
}

#[test]
fn a_visitor_who_reads_beside_the_app_gets_the_same_bytes() {
    let scratch = Scratch::new("ahead-beside");
    let ahead = ahead(&scratch, 100 * MIB);
    let (bytes, (read, end)) = thread::scope(|scope| {
        let app = scope.spawn(|| {
            let mut app = ahead.from_the_app(soon());
            // The answer ends without a word, as when the app breaks off.
            write_all(&mut app)
        });
        let visitor = scope.spawn(|| rest(&ahead));
        (app.join().unwrap(), visitor.join().unwrap())
    });
    assert!(read == bytes, "{} of {}", read.len(), bytes.len());
    assert_eq!(end, End::Broken);
}

/// Without room on the disk the app waits, and goes on when the visitor has read.
#[test]
fn an_app_waits_for_the_visitor_only_where_there_is_no_room() {
    let scratch = Scratch::new("ahead-full");
    let ahead = ahead(&scratch, 0);
    let mut app = ahead.from_the_app(Instant::now() + Duration::from_millis(200));
    app.write_all(&[1; 1000]).unwrap();
    assert_eq!(app.write_all(&[2; 10]).unwrap_err().kind(), io::ErrorKind::TimedOut);
    assert_eq!(ahead.pace(), Pace::OfTheVisitor);
    let mut buffer = Vec::new();
    assert_eq!((ahead.next(&mut buffer).unwrap(), buffer.len()), (Next::Bytes, 1000));
    app.write_all(&[2; 10]).unwrap();
    drop(app);
    assert_eq!(rest(&ahead), (vec![2; 10], End::Broken));
}

#[test]
fn an_app_hears_with_its_next_bytes_that_the_visitor_is_gone() {
    let scratch = Scratch::new("ahead-gone");
    let ahead = ahead(&scratch, 100 * MIB);
    let mut app = ahead.from_the_app(soon());
    write_all(&mut app);
    ahead.visitor_is_gone();
    assert_eq!(app.write_all(b"x").unwrap_err().kind(), io::ErrorKind::BrokenPipe);
}
