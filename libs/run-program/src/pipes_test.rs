use super::*;

fn read(from: &'static [u8], cap: Cap) -> Printed {
    Reader::start(from, Stream::Out, cap, LastWord::new(), None).unwrap().take(Instant::now() + Duration::from_secs(10))
}

#[test]
fn a_cap_keeps_the_first_or_the_last_bytes_and_counts_the_others() {
    assert_eq!(read(b"abcdef", Cap::first(6)), Printed { bytes: b"abcdef".to_vec(), rest: Rest::Complete });
    assert_eq!(read(b"abcdef", Cap::first(4)), Printed { bytes: b"abcd".to_vec(), rest: Rest::Dropped(2) });
    assert_eq!(read(b"abcdef", Cap::last(4)), Printed { bytes: b"cdef".to_vec(), rest: Rest::Dropped(2) });
    assert_eq!(read(b"abcdef", Cap::first(0)), Printed { bytes: Vec::new(), rest: Rest::Dropped(6) });
}

#[test]
fn the_last_bytes_are_right_over_several_pieces() {
    let mut kept = Kept { cap: Cap::last(3), bytes: VecDeque::new(), dropped: 0 };
    for piece in [&b"ab"[..], b"cdefg", b"h", b""] {
        kept.add(piece);
    }
    assert_eq!((kept.bytes.into_iter().collect::<Vec<u8>>(), kept.dropped), (b"fgh".to_vec(), 5));
}

#[test]
fn a_listener_that_panics_does_not_look_like_a_whole_output() {
    let heard: Heard = Arc::new(|_, _| panic!("on purpose"));
    let printed = Reader::start(&b"abc"[..], Stream::Out, Cap::first(9), LastWord::new(), Some(heard)).unwrap().take(Instant::now() + Duration::from_secs(10));
    assert_eq!(printed, Printed { bytes: b"abc".to_vec(), rest: Rest::Broken(io::ErrorKind::Other) });
}
