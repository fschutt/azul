use super::*;

fn typed(bytes: &[u8]) -> (Zeroizing<Vec<u8>>, Step) {
    let mut text = Zeroizing::new(Vec::new());
    for byte in bytes {
        match take(&mut text, *byte) {
            Step::More => {}
            end => return (text, end),
        }
    }
    (text, Step::More)
}

#[test]
fn keys_that_correct_and_keys_that_end() {
    assert_eq!(typed(b"abc\x7fd\r"), (Zeroizing::new(b"abd".to_vec()), Step::Done));
    assert_eq!(typed("a\u{fc}\x08b\n".as_bytes()), (Zeroizing::new(b"ab".to_vec()), Step::Done));
    assert_eq!(typed(b"wrong\x15right\n"), (Zeroizing::new(b"right".to_vec()), Step::Done));
    assert_eq!(typed(b"\x7f\x7fa\n"), (Zeroizing::new(b"a".to_vec()), Step::Done));
    for end in [3u8, 4, 27] {
        assert_eq!(typed(&[b'a', end]).1, Step::GaveUp);
    }
    assert_eq!(typed(&vec![b'a'; MOST]).1, Step::More);
    assert_eq!(typed(&vec![b'a'; MOST + 1]).1, Step::TooLong);
}
