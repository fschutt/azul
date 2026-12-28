use super::*;

#[test]
fn the_word_counts_only_as_a_whole_variable() {
    assert_eq!(found(b"\x02\0\0\0/bin/azci\0\0azci\0__mac-ask\0AZCI_PLANTED=azci-planted-for-a-try\0"), Seen::Planted);
    for other in [&b""[..], b"azci\0AZCI_PLANTED=\0", b"xAZCI_PLANTED=azci-planted-for-a-try\0", b"azci-planted-for-a-try\0"] {
        assert_eq!(found(other), Seen::Closed);
    }
}

#[test]
fn a_question_that_was_not_asked_is_no_refusal() {
    assert_ne!(Seen::Planted.code(), Seen::Closed.code());
    // 1 and 2 are the codes of an azci that failed
    assert!(![1, 2].contains(&Seen::Closed.code()));
    assert!(command(&["x".to_string()]).is_err() && command(&["1".to_string(), "2".to_string()]).is_err());
}
