use super::*;

const BEN: u64 = 7;
const CLEO: u64 = 9;

fn recording() -> Recordings {
    let mut r = Recordings::default();
    assert_eq!(r.start(5, 1_000, [(BEN, String::from("Ben")), (CLEO, String::from("Cleo"))]), Some(Word::Started(5)));
    r
}

#[test]
fn every_word_comes_back_as_it_was_and_nothing_else_is_one() {
    for word in [Word::Started(1), Word::Ended(u32::MAX), Word::Yes(0), Word::No(258)] {
        assert_eq!(decode(&encode(word)), Some(word));
    }
    for bad in [&[][..], &[13, 1], &[13, 2, 0, 0, 0, 0], &[12, 1, 0, 0, 0, 0], &[13, 1, 0, 0, 0, 0, 0]] {
        assert_eq!(decode(bad), None, "{bad:?}");
    }
}

#[test]
fn nobody_is_in_the_file_without_a_yes_and_no_answer_is_no() {
    let mut r = recording();
    assert!(r.voices().is_empty(), "asked, not answered");
    assert!(r.heard(BEN, Word::Yes(5), 1_500));
    assert_eq!(r.voices(), BTreeSet::from([BEN]));
    assert!(r.heard(CLEO, Word::No(5), 1_600), "the window says that Cleo answered");
    assert_eq!(r.voices(), BTreeSet::from([BEN]));
}

#[test]
fn a_yes_to_another_recording_or_of_a_stranger_counts_for_nothing() {
    let mut r = recording();
    assert!(!r.heard(BEN, Word::Yes(4), 1_500));
    assert!(!r.heard(99, Word::Yes(5), 1_500));
    assert!(r.voices().is_empty());
    let mut idle = Recordings::default();
    assert!(!idle.heard(BEN, Word::Yes(5), 0), "nothing is recorded");
    assert!(idle.voices().is_empty());
}

#[test]
fn a_yes_can_be_taken_back_and_given_again_and_the_times_are_kept() {
    let mut r = recording();
    r.heard(BEN, Word::Yes(5), 2_000);
    r.heard(BEN, Word::No(5), 3_000);
    assert!(r.voices().is_empty());
    r.heard(BEN, Word::Yes(5), 5_000);
    let (own, word) = r.stop(9_000).expect("it ran");
    assert_eq!(word, Word::Ended(5));
    assert_eq!(own.people[&BEN].spans, [(1_000, Some(2_000)), (4_000, Some(8_000))]);
    assert!(own.people[&CLEO].spans.is_empty());
    assert!(r.stop(9_001).is_none());
}

#[test]
fn who_comes_back_or_later_is_told_and_asked_anew() {
    let mut r = recording();
    r.heard(BEN, Word::Yes(5), 2_000);
    r.left(BEN, 3_000);
    assert!(r.voices().is_empty(), "gone");
    assert!(!r.heard(BEN, Word::Yes(5), 3_500), "a word that was still on its way");
    assert_eq!(r.connected(BEN, "Ben"), Some(Word::Started(5)));
    assert!(r.voices().is_empty(), "the yes was given in another window");
    assert_eq!(r.connected(11, "Dan"), Some(Word::Started(5)));
    assert!(r.heard(11, Word::Yes(5), 4_000));
    assert_eq!(r.voices(), BTreeSet::from([11]));
    assert_eq!(Recordings::default().connected(BEN, "Ben"), None);
}

#[test]
fn the_others_side_knows_who_records_until_it_ends_or_they_leave() {
    let mut r = Recordings::default();
    assert!(r.heard(BEN, Word::Started(3), 0));
    assert!(!r.heard(BEN, Word::Started(3), 0), "said twice");
    assert_eq!(r.theirs().collect::<Vec<_>>(), [(BEN, Theirs { number: 3, answer: None })]);
    assert_eq!(r.answer(BEN, true), Some(Word::Yes(3)));
    assert_eq!(r.answer(CLEO, true), None, "Cleo records nothing");
    assert!(r.heard(BEN, Word::Started(4), 0), "a new recording asks again");
    assert_eq!(r.theirs().next(), Some((BEN, Theirs { number: 4, answer: None })));
    assert!(!r.heard(BEN, Word::Ended(3), 0), "the end of the one before");
    assert!(r.heard(BEN, Word::Ended(4), 0));
    assert_eq!(r.theirs().count(), 0);
    r.heard(CLEO, Word::Started(1), 0);
    r.left(CLEO, 0);
    assert_eq!(r.theirs().count(), 0);
}
