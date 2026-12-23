use super::*;
use crate::help::id;

/// This server is 0, the others are 1 and 2.
fn numbers() -> Numbers {
    Numbers::new(&id(0), 1)
}

fn word(boot: u64, first: u64, lines: &[&str]) -> Word {
    Word { boot, first, lines: lines.iter().map(|line| (*line).to_string()).collect() }
}

fn names(news: &News) -> Vec<&str> {
    news.lines.iter().map(|(_, line)| line.as_str()).collect()
}

#[test]
fn a_word_is_read_as_it_was_written() {
    let one = word(7, 3, &["a t x", "b *"]);
    assert_eq!(one.text(), "numbered 7 3 4\na t x\nb *\n");
    assert_eq!(Word::parse(&one.text()), Some(one));
    for bad in ["", "numbered 7 3 4\na\n", "numbered 7 3 3\na", "numbered 7 0 0\na\n", "numbered 7 3 3 9\na\n", "numbered 7 3 3\n\n", "numbered  7 3\na\n", "numbered 7 18446744073709551615 0\na\nb\n", "written 7\n"] {
        assert_eq!(Word::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn a_number_counts_once_and_a_gap_is_found_and_filled() {
    let mut here = numbers();
    assert_eq!(names(&here.hear(&id(1), &word(7, 1, &["a", "b"])).unwrap()), ["a", "b"]);
    assert_eq!(names(&here.hear(&id(1), &word(7, 2, &["b", "c"])).unwrap()), ["c"]);
    assert_eq!(names(&here.hear(&id(1), &word(7, 6, &["f"])).unwrap()), ["f"]);
    assert_eq!(here.gaps(), [Gap { origin: id(1), boot: 7, first: 4, last: 5 }]);
    // A thing that is made now knows of the first three only.
    assert_eq!(here.seen(), Seen([(id(0), (1, 0)), (id(1), (7, 3))].into()));
    assert_eq!(names(&here.hear(&id(1), &word(7, 4, &["d", "e", "f"])).unwrap()), ["d", "e"]);
    assert!(here.gaps().is_empty() && !here.has_gaps());
    assert!(here.knows(&Number { origin: id(1), boot: 7, number: 6 }));
    // One that was never told is known from what the server says of itself.
    assert_eq!(here.hear_of(&id(1), 7, 8).unwrap(), Turn::Same);
    assert_eq!(here.gaps(), [Gap { origin: id(1), boot: 7, first: 7, last: 8 }]);
    assert!(!here.knows(&Number { origin: id(1), boot: 7, number: 7 }));
}

#[test]
fn who_missed_something_gets_it_from_the_one_who_did_it() {
    let mut there = Numbers::new(&id(1), 7);
    for number in 0..5_000 {
        there.note(vec![format!("line {}", number + 1)]).expect("a line");
    }
    let gap = |first, last| Gap { origin: id(1), boot: 7, first, last };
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
    assert_eq!(there.missed(&Gap { origin: id(2), ..gap(4_000, 4_000) }), Missed::NotMine);
    assert_eq!(there.note(Vec::new()), Err(NoWord::Empty));
    assert_eq!(there.note(vec!["x".to_string(); MOST_LINES + 1]), Err(NoWord::TooMany));
    assert_eq!(there.note(vec!["x".to_string(), "two\nlines".to_string()]), Err(NoWord::Line(1)));
    assert_eq!(there.says(), (7, 5_000), "what is no change gets no number");
}

#[test]
fn what_was_missed_for_good_makes_everything_before_old() {
    let mut here = numbers();
    let nothing = here.seen();
    assert_eq!(here.since(&nothing), Since::After(vec![(id(0), 0)]));
    // A server that is new here and did something before.
    assert_eq!(here.hear_of(&id(1), 7, 4).unwrap(), Turn::Met);
    assert_eq!(here.since(&nothing), Since::Lost);
    let four = here.seen();
    here.hear(&id(1), &word(7, 6, &["f"])).unwrap();
    assert_ne!(here.since(&four), Since::Lost);
    here.give_up(&here.gaps()[0].clone());
    assert_eq!(here.since(&four), Since::Lost);
    let six = here.seen();
    assert_ne!(here.since(&six), Since::Lost);
    // It is started again; the word says so by itself.
    assert_eq!(here.hear(&id(1), &word(9, 1, &["a"])).unwrap().turn, Turn::Again);
    assert_eq!(here.since(&six), Since::Lost);
    assert_eq!(here.since(&nothing), Since::Lost);
    assert_ne!(here.since(&here.seen()), Since::Lost);
}

#[test]
fn a_server_that_left_leaves_nothing_unsure() {
    let mut here = numbers();
    here.hear(&id(1), &word(7, 1, &["a"])).unwrap();
    let one = here.seen();
    here.hear_of(&id(1), 7, 3).unwrap();
    here.keep(|_| true);
    assert!(here.has_gaps());
    here.keep(|server| *server != id(1));
    assert!(!here.has_gaps());
    assert_eq!(here.since(&one), Since::Lost);
}

#[test]
fn a_server_cannot_make_another_one_hold_pieces_without_end() {
    let mut here = numbers();
    for at in 1..1_000u64 {
        here.hear(&id(1), &word(7, at * 2 + 1, &["x"])).unwrap();
    }
    assert!(here.others[&id(1)].pieces.len() <= MOST_PIECES);
    assert!(here.has_gaps() && here.over() > 800);
}

/// A member that says it is another one, or more servers than are remembered.
#[test]
fn a_server_speaks_for_itself_and_the_memory_has_an_end() {
    assert_eq!(Word::parse(&format!("numbered {} 7 1 1\na\n", id(2))), None, "no word says whose it is");
    let mut here = numbers();
    assert_eq!(here.hear(&id(0), &word(7, 1, &["a"])), Err(NotHeard::Own));
    assert_eq!(here.hear_of(&id(0), 7, 1), Err(NotHeard::Own));
    assert_eq!(here.hear(&id(1), &word(7, 0, &["a"])), Err(NotHeard::NoNumbers));
    here.hear(&id(1), &word(7, 1, &["a"])).unwrap();
    let one = here.seen();
    let many = |number: usize| Id::parse(&format!("{number:04x}").repeat(24)).unwrap();
    for number in 1..MOST_OTHERS {
        here.hear_of(&many(0x7000 + number), 1, 0).unwrap();
    }
    assert_ne!(here.since(&one), Since::Lost);
    assert_eq!((here.hear_of(&many(0x6000), 1, 0), here.over(), here.others.len()), (Err(NotHeard::ManyServers), 1, MOST_OTHERS));
    assert_eq!(here.since(&one), Since::Lost, "what a server changes that nobody heard makes everything old");
}

#[test]
fn what_was_seen_is_read_as_it_was_written() {
    let mut here = numbers();
    here.hear_of(&id(1), 7, 40).unwrap();
    let seen = here.seen();
    assert_eq!((seen.text(), Seen::parse(&seen.text())), (format!("{} 1 0 {} 7 40", id(0), id(1)), Some(seen)));
    let me = id(0);
    for bad in [String::new(), format!("{me}"), format!("{me} 1"), format!("{me} 1 x"), " 1 1".to_string(), format!("{me} 1 1 "), format!("{me} 1 1 {me}"), "me 1 1".to_string()] {
        assert_eq!(Seen::parse(&bad), None, "{bad:?}");
    }
}
