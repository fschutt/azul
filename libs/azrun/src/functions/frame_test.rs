use std::io::Cursor;

use super::*;

#[test]
fn a_frame_comes_back_as_it_was_written() {
    let mut bytes = Vec::new();
    write(&mut bytes, Kind::Call, b"{\"name\":\"a\"}").unwrap();
    write(&mut bytes, Kind::Body, &vec![7u8; 200_000]).unwrap();
    let mut from = Cursor::new(bytes);
    assert_eq!(read(&mut from, 1024).unwrap(), Frame { kind: Kind::Call, body: b"{\"name\":\"a\"}".to_vec() });
    assert_eq!(read(&mut from, 200_000).unwrap().body.len(), 200_000);
    assert!(matches!(read(&mut from, 10), Err(Broken::Closed)));
}

#[test]
fn a_length_over_the_cap_is_refused_before_the_body_is_read() {
    let mut from = Cursor::new(vec![b'A', 0xff, 0xff, 0xff, 0xff]);
    assert!(matches!(read(&mut from, 1024), Err(Broken::TooLarge(4_294_967_295))));
}

#[test]
fn a_length_without_its_body_makes_no_memory_and_ends() {
    let mut from = Cursor::new(vec![b'A', 0x7f, 0xff, 0xff, 0xff, b'x']);
    assert!(matches!(read(&mut from, usize::MAX), Err(Broken::Closed)));
}

#[test]
fn what_is_no_frame_is_refused() {
    let mut from = Cursor::new(b"Warning: something\n".to_vec());
    assert!(matches!(read(&mut from, 1024), Err(Broken::Garbage)));
}

#[test]
fn what_a_program_prints_before_it_is_ready_is_kept_apart() {
    let mut bytes = b"running 1 test\n\0azl-fn 2\n".to_vec();
    bytes.extend_from_slice(MAGIC);
    write(&mut bytes, Kind::Ready, b"").unwrap();
    write(&mut bytes, Kind::Answer, b"{}").unwrap();
    let mut from = Cursor::new(bytes);
    assert_eq!(read_ready(&mut from).unwrap(), b"running 1 test\n\0azl-fn 2\n");
    // The next frame is untouched.
    assert_eq!(read(&mut from, 10).unwrap().kind, Kind::Answer);
}

#[test]
fn a_program_that_never_gets_ready_gives_what_it_printed() {
    let (broken, noise) = read_ready(&mut Cursor::new(b"PHP Parse error: x".to_vec())).unwrap_err();
    assert!(matches!(broken, Broken::Closed));
    assert_eq!(noise, b"PHP Parse error: x");
    let (broken, noise) = read_ready(&mut Cursor::new(vec![b'x'; MOST_NOISE * 2])).unwrap_err();
    assert!(matches!(broken, Broken::TooLarge(_)));
    assert!(noise.len() <= MOST_NOISE + MAGIC.len());
}
