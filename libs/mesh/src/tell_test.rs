use super::*;

fn word(origin: &str, boot: u64, first: u64, lines: &[&str]) -> Word {
    Word { origin: Arc::from(origin), boot, first, lines: lines.iter().map(|line| (*line).to_string()).collect() }
}

fn names(news: &News) -> Vec<&str> {
    news.lines.iter().map(|(_, line)| line.as_str()).collect()
}

#[test]
fn a_word_is_read_as_it_was_written() {
    let one = word("s1", 7, 3, &["a t x", "b *"]);
    assert_eq!(one.text(), "changed s1 7 3 4\na t x\nb *\n");
    assert_eq!(Word::parse(&one.text()), Some(one));
    for bad in ["", "changed s1 7 3 4\na\n", "changed s1 7 3 3\na", "changed s1 7 0 0\na\n", "changed s1 7 3 3 9\na\n", "changed s1 7 3 3\n\n", "changed  7 3 3\na\n", "changed s1 7 18446744073709551615 0\na\nb\n", "written 7\n"] {
        assert_eq!(Word::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn a_number_counts_once_and_a_gap_is_found_and_filled() {
    let mut here = Numbers::new("me", 1);
    assert_eq!(names(&here.hear(&word("s1", 7, 1, &["a", "b"]))), ["a", "b"]);
    assert_eq!(names(&here.hear(&word("s1", 7, 2, &["b", "c"]))), ["c"]);
    assert_eq!(names(&here.hear(&word("s1", 7, 6, &["f"]))), ["f"]);
    assert_eq!(here.gaps(), [Gap { origin: Arc::from("s1"), boot: 7, first: 4, last: 5 }]);
    // A thing that is made now knows of the first three only.
    assert_eq!(here.seen(), Seen([(Arc::from("me"), (1, 0)), (Arc::from("s1"), (7, 3))].into()));
    assert_eq!(names(&here.hear(&word("s1", 7, 4, &["d", "e", "f"]))), ["d", "e"]);
    assert!(here.gaps().is_empty() && !here.has_gaps());
    assert!(here.knows(&Number { origin: Arc::from("s1"), boot: 7, number: 6 }));
    // One that was never told is known from what the server says of itself.
    assert_eq!(here.hear_of(&Arc::from("s1"), 7, 8), Turn::Same);
    assert_eq!(here.gaps(), [Gap { origin: Arc::from("s1"), boot: 7, first: 7, last: 8 }]);
    assert!(!here.knows(&Number { origin: Arc::from("s1"), boot: 7, number: 7 }));
}

#[test]
fn who_missed_something_gets_it_from_the_one_who_did_it() {
    let mut there = Numbers::new("s1", 7);
    for number in 0..5_000 {
        there.note(vec![format!("line {}", number + 1)]).expect("a line");
    }
    let gap = |first, last| Gap { origin: Arc::from("s1"), boot: 7, first, last };
    let missed = |gap: Gap| match there.missed(&gap) {
        Missed::Word(word) => word,
        gone => panic!("{gone:?}"),
    };
    let part = missed(gap(4_000, 4_999));
    assert_eq!((part.first, part.lines[0].as_str(), part.last()), (4_000, "line 4000", Some(4_999)));
    assert_eq!(missed(gap(1_000, 5_000)).last(), Some(1_000 + 1_024 - 1), "a long one comes in parts");
    assert_eq!(there.missed(&gap(904, 904)), Missed::Gone, "the oldest are gone");
    assert_eq!(missed(gap(905, 905)).lines, ["line 905"]);
    assert_eq!(there.missed(&Gap { boot: 8, ..gap(4_000, 4_000) }), Missed::Gone, "from before the last start");
    for (first, last) in [(5_000, 5_001), (4_001, 4_000), (0, 4_000)] {
        assert_eq!(there.missed(&gap(first, last)), Missed::NotMine);
    }
    assert_eq!(there.missed(&Gap { origin: Arc::from("s2"), ..gap(4_000, 4_000) }), Missed::NotMine);
    assert_eq!(there.note(Vec::new()), Err(NoWord::Empty));
    assert_eq!(there.note(vec!["x".to_string(); MOST_LINES + 1]), Err(NoWord::TooMany));
    assert_eq!(there.note(vec!["x".to_string(), "two\nlines".to_string()]), Err(NoWord::Line(1)));
    assert_eq!(there.says(), (7, 5_000), "what is no change gets no number");
}

#[test]
fn what_was_missed_for_good_makes_everything_before_old() {
    let mut here = Numbers::new("me", 1);
    let nothing = here.seen();
    assert_eq!(here.since(&nothing), Since::After(vec![(Arc::from("me"), 0)]));
    // A server that is new here and did something before.
    assert_eq!(here.hear_of(&Arc::from("s1"), 7, 4), Turn::Met);
    assert_eq!(here.since(&nothing), Since::Lost);
    let four = here.seen();
    here.hear(&word("s1", 7, 6, &["f"]));
    assert_ne!(here.since(&four), Since::Lost);
    here.give_up(&here.gaps()[0].clone());
    assert_eq!(here.since(&four), Since::Lost);
    let six = here.seen();
    assert_ne!(here.since(&six), Since::Lost);
    // It is started again; the word says so by itself.
    assert_eq!(here.hear(&word("s1", 9, 1, &["a"])).turn, Turn::Again);
    assert_eq!(here.since(&six), Since::Lost);
    assert_eq!(here.since(&nothing), Since::Lost);
    assert_ne!(here.since(&here.seen()), Since::Lost);
}

#[test]
fn a_server_that_left_leaves_nothing_unsure() {
    let mut here = Numbers::new("me", 1);
    here.hear(&word("s1", 7, 1, &["a"]));
    let one = here.seen();
    here.hear_of(&Arc::from("s1"), 7, 3);
    here.keep(|_| true);
    assert!(here.has_gaps());
    here.keep(|id| id != "s1");
    assert!(!here.has_gaps());
    assert_eq!(here.since(&one), Since::Lost);
}

#[test]
fn a_server_cannot_make_another_one_hold_pieces_without_end() {
    let mut here = Numbers::new("me", 1);
    for at in 1..1_000u64 {
        here.hear(&word("s1", 7, at * 2 + 1, &["x"]));
    }
    assert!(here.others["s1"].pieces.len() <= MOST_PIECES);
    assert!(here.has_gaps());
}
