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
    for word in [Word::Started(1), Word::Ended(u32::MAX), Word::Yes(0), Word::No(258), Word::In(7), Word::Out(65_536, Stays::Nothing), Word::Out(6, Stays::WhatWasSaid), Word::Seen(9)] {
        assert_eq!(decode(&encode(word)), Some(word));
    }
    for bad in [&[][..], &[15, 1], &[15, 5, 0, 0, 0, 0], &[16, 3, 0, 0, 0, 0], &[14, 1, 0, 0, 0, 0], &[15, 1, 0, 0, 0, 0, 0]] {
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
    r.heard(BEN, Word::No(5), 3_500);
    assert!(r.voices().is_empty());
    r.heard(BEN, Word::Yes(5), 5_000);
    let (own, word) = r.stop(9_000).expect("it ran");
    assert_eq!(word, Word::Ended(5));
    assert_eq!(own.people[&BEN].spans, [(3_000, Some(3_500)), (6_000, Some(9_000))], "what the call still had to play was said before the yes");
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
    assert_eq!(r.connected(BEN, "Ben", 3_600), Some(Word::Started(5)));
    assert!(r.voices().is_empty(), "the yes was given in another window");
    assert_eq!(r.connected(11, "Dan", 3_700), Some(Word::Started(5)));
    assert!(r.heard(11, Word::Yes(5), 4_000));
    assert_eq!(r.voices(), BTreeSet::from([11]));
    assert_eq!(Recordings::default().connected(BEN, "Ben", 0), None);
}

#[test]
fn the_others_side_knows_who_records_until_it_ends_or_they_leave() {
    let mut r = Recordings::default();
    assert!(r.heard(BEN, Word::Started(3), 0));
    assert!(!r.heard(BEN, Word::Started(3), 0), "said twice");
    assert_eq!(r.theirs().collect::<Vec<_>>(), [(BEN, Theirs { number: 3, turn: 1, ..Theirs::default() })]);
    assert_eq!(r.answer(BEN, Answer::Yes), Some(Word::Yes(3)));
    assert_eq!(r.answer(CLEO, Answer::Yes), None, "Cleo records nothing");
    assert!(r.heard(BEN, Word::Started(4), 0), "a new recording asks again");
    assert_eq!(r.theirs().next(), Some((BEN, Theirs { number: 4, turn: 2, ..Theirs::default() })));
    assert!(r.heard(BEN, Word::Ended(5), 0), "Ben records one thing at a time: whatever ended, he records no more");
    assert_eq!(r.theirs().count(), 0);
    assert!(!r.heard(BEN, Word::Ended(5), 0));
    r.heard(CLEO, Word::Started(1), 0);
    r.left(CLEO, 0);
    assert_eq!(r.theirs().count(), 0);
}

#[test]
fn a_voice_counts_as_in_until_who_records_says_it_is_out() {
    let mut r = Recordings::default();
    r.heard(BEN, Word::Started(3), 0);
    let ben = |r: &Recordings| r.theirs().next().expect("Ben records").1;
    r.answer(BEN, Answer::Yes);
    assert!(ben(&r).maybe_in && !ben(&r).is_leaving());
    r.answer(BEN, Answer::No);
    assert!(ben(&r).is_leaving());
    r.heard(BEN, Word::In(3), 0);
    assert!(ben(&r).is_leaving(), "the answer to the yes, before the one to the no");
    assert!(!r.heard(BEN, Word::Out(2, Stays::Nothing), 0), "of an earlier recording");
    assert!(r.heard(BEN, Word::Out(3, Stays::WhatWasSaid), 0));
    assert!(!ben(&r).maybe_in && !ben(&r).is_leaving());
}

#[test]
fn a_yes_taken_back_before_the_voice_came_in_leaves_no_trace() {
    let mut r = recording();
    r.heard(BEN, Word::Yes(5), 2_000);
    assert_eq!(r.reply(BEN), Some(Word::In(5)));
    r.heard(BEN, Word::No(5), 2_100);
    assert_eq!(r.reply(BEN), Some(Word::Out(5, Stays::Nothing)), "his window does not say that something of him stays");
    let (own, _) = r.stop(9_000).expect("it ran");
    assert!(own.people[&BEN].spans.is_empty());
}

/// Ben comes back before the end of his old connection was noticed.
#[test]
fn a_new_connection_ends_the_yes_of_the_old_one() {
    let mut r = recording();
    r.heard(BEN, Word::Yes(5), 2_000);
    assert_eq!(r.connected(BEN, "Ben", 6_000), Some(Word::Started(5)));
    assert!(r.voices().is_empty(), "his window asks him again");
    let (own, _) = r.stop(9_000).expect("it ran");
    assert_eq!(own.people[&BEN].spans, [(3_000, Some(6_000))]);
}

#[test]
fn the_window_says_that_what_was_said_before_stays_in_the_file() {
    let mut r = Recordings::default();
    r.heard(BEN, Word::Started(3), 0);
    let keeps_some = |r: &Recordings| r.theirs().next().expect("Ben records").1.keeps_some();
    r.answer(BEN, Answer::No);
    r.heard(BEN, Word::Out(3, Stays::Nothing), 0);
    assert!(!keeps_some(&r), "never in it");
    r.answer(BEN, Answer::Yes);
    r.heard(BEN, Word::In(3), 0);
    assert!(!keeps_some(&r), "still in it");
    r.answer(BEN, Answer::No);
    r.heard(BEN, Word::Out(3, Stays::Nothing), 0);
    assert!(!keeps_some(&r), "taken back before the voice came in");
    r.answer(BEN, Answer::Yes);
    r.answer(BEN, Answer::No);
    r.heard(BEN, Word::Out(3, Stays::WhatWasSaid), 0);
    assert!(keeps_some(&r), "also when the In before it was never heard");
    r.heard(BEN, Word::Started(3), 0);
    assert!(keeps_some(&r), "the same recording, asked again after a gap");
    r.heard(BEN, Word::Started(4), 0);
    assert!(!keeps_some(&r), "another one");
}

#[test]
fn who_records_is_told_whose_window_does_not_show_it() {
    let mut r = recording();
    assert_eq!(r.unaware(2_999).count(), 0, "they have a moment");
    assert!(r.heard(BEN, Word::Seen(5), 100));
    assert!(!r.heard(BEN, Word::Seen(5), 200) && !r.heard(CLEO, Word::Seen(4), 200));
    assert_eq!(r.unaware(3_000).map(|said| said.name.as_str()).collect::<Vec<_>>(), ["Cleo"]);
    r.heard(CLEO, Word::No(5), 3_100);
    assert_eq!(r.unaware(3_200).count(), 0, "who answers has seen it");
    r.connected(BEN, "Ben", 4_000);
    assert_eq!((r.unaware(6_999).count(), r.unaware(7_000).count()), (0, 1), "a new window says it anew");
    r.left(BEN, 8_000);
    assert_eq!(r.unaware(9_000).count(), 0);
}

#[test]
fn who_records_says_whether_something_of_a_voice_stays() {
    let mut r = recording();
    assert_eq!(r.reply(BEN), Some(Word::Out(5, Stays::Nothing)));
    r.heard(BEN, Word::Yes(5), 2_000);
    r.heard(BEN, Word::No(5), 3_500);
    assert_eq!(r.reply(BEN), Some(Word::Out(5, Stays::WhatWasSaid)));
    r.heard(BEN, Word::Yes(5), 5_000);
    r.heard(BEN, Word::No(5), 5_100);
    assert_eq!(r.reply(BEN), Some(Word::Out(5, Stays::WhatWasSaid)), "the first time stays");
}
