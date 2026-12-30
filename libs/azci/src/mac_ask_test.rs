use super::*;

#[test]
fn the_planted_text_counts_only_whole_and_in_its_place() {
    // a program that is signed with `restrict` has its words there and not its environment
    let words = b"\x04\0\0\0/bin/azci\0\0azci\0__mac-ask\0wait\0azci-planted-for-a-try\0";
    assert_eq!((found(words, Where::Words), found(words, Where::Environment)), (Seen::Planted, Seen::Closed));
    let whole = [&words[..], b"PLANTED_BY_AZCI=azci-planted-for-a-try\0"].concat();
    assert_eq!((found(&whole, Where::Words), found(&whole, Where::Environment)), (Seen::Planted, Seen::Planted));
    for other in [&b""[..], b"azci\0PLANTED_BY_AZCI=\0", b"xazci-planted-for-a-try\0", b"xPLANTED_BY_AZCI=azci-planted-for-a-try\0"] {
        assert_eq!((found(other, Where::Words), found(other, Where::Environment)), (Seen::Closed, Seen::Closed));
    }
}

#[test]
fn a_question_that_was_not_asked_is_no_refusal() {
    assert_ne!(Seen::Planted.code(), Seen::Closed.code());
    // 1 and 2 are the codes of an azci that failed
    assert!(![1, 2].contains(&Seen::Closed.code()));
    for no_question in [&[][..], &["x"], &["1", "2"], &["1", "2", "3"]] {
        assert!(command(&no_question.iter().map(|word| (*word).to_string()).collect::<Vec<_>>()).is_err(), "{no_question:?}");
    }
}
