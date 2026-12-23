use super::*;

#[test]
fn a_piece_of_a_log_comes_out_as_it_went_in() {
    let long = "the same line again\n".repeat(4000).into_bytes();
    for (piece, pack) in [(&long, true), (&long, false), (&b"short".to_vec(), true), (&Vec::new(), true)] {
        let sent = packed(piece, pack);
        assert_eq!(&unpacked(&sent).unwrap(), piece);
        assert!(sent.len() <= piece.len() + 1, "it never gets longer than its mark");
    }
    assert!(packed(&long, true).len() < long.len() / 10);
}

#[test]
fn a_piece_that_is_too_long_or_of_another_kind_is_refused() {
    let bomb = packed(&vec![0; LOG_PIECE + 1], true);
    assert!(bomb.len() < 1000);
    assert!(unpacked(&bomb).is_err(), "more than a piece may have");
    assert!(unpacked(&[&[PLAIN][..], &vec![b'x'; LOG_PIECE + 1]].concat()).is_err());
    assert!(unpacked(&[]).is_err() && unpacked(&[9, 1, 2]).unwrap_err().contains("does not know"));
    assert!(unpacked(&[PACKED, 1, 2, 3]).is_err());
}

/// The questions of `azlin-mesh` have their own reasons: whether a question can have come stays true in them.
#[test]
fn a_question_that_never_left_is_never_told_as_one_that_may_have_come() {
    assert!(matches!(Failed::from(NoAnswer::never(Why::NoAddress, "no address")), Failed::NoAddress));
    assert!(matches!(Failed::from(NoAnswer::never(Why::Busy, "full")), Failed::NoLink(_)));
    assert!(matches!(Failed::from(NoAnswer::maybe(Net::TimedOut, "silent")), Failed::NoAnswer(_)));
}

#[test]
fn a_reason_says_who_does_not_know_whom() {
    for (fault, why) in [
        (Fault::NotMember, Why::NotInList),
        // a connection that only ends is no word about the list: a machine that leaves would take it for "you are out"
        (Fault::TurnedAway, Why::Net(Net::LinkLost)),
        (Fault::MemberNotKnown, Why::NoList),
        (Fault::OtherServer, Why::NotProven),
        (Fault::OtherVersion, Why::OtherVersion),
        (Fault::Late, Why::Net(Net::TimedOut)),
        (Fault::Broken, Why::Net(Net::LinkLost)),
    ] {
        assert_eq!(why_of(&fault), why, "{fault:?}");
    }
}
