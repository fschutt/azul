use super::*;
use crate::testkit::{english, german};

/// Without a clock in the way: the tests are not optimised and the build host is busy.
fn calm(dictionaries: Vec<Arc<Dictionary>>) -> Session {
    let mut s = Session::new(dictionaries);
    s.set_time(Duration::from_secs(60));
    s
}

fn session() -> Session {
    calm(vec![Arc::new(german()), Arc::new(english())])
}

fn wrong(s: &mut Session, text: &str) -> Vec<String> {
    s.check(&Paragraph { key: 1, text, ..Paragraph::default() }).iter().map(|m| m.word.clone()).collect()
}

fn ids(s: &mut Session, text: &str) -> Vec<(String, u64)> {
    s.check(&Paragraph { key: 1, text, ..Paragraph::default() }).iter().map(|m| (m.word.clone(), m.id.0)).collect()
}

#[test]
fn a_paragraph_gets_marks_at_its_wrong_words() {
    let mut s = session();
    let text = "Die Hausstür ist nicht schön, die Haustür schon.";
    let marks = s.check(&Paragraph { key: 1, text, ..Paragraph::default() }).to_vec();
    let marked: Vec<&str> = marks.iter().map(|m| &text[m.range.clone()]).collect();
    assert_eq!(marked, ["Hausstür", "schon"]);
    assert_eq!(s.language(1), Some("de_DE"));
    assert_eq!(s.marks(1), marks);
    assert!(s.marks(2).is_empty());
    assert!(Session::default().check(&Paragraph { text, ..Paragraph::default() }).is_empty(), "no dictionary, no marks");
}

#[test]
fn a_paragraph_is_checked_in_the_language_that_knows_more_of_it() {
    let mut s = session();
    assert_eq!(wrong(&mut s, "This is the kitchen, and there is a Haustür."), ["Haustür"]);
    assert_eq!(s.language(1), Some("en_US"));
    assert_eq!(wrong(&mut s, "Das ist die Haustür, und hier ist the kitchen."), ["the", "kitchen"]);
    assert_eq!(s.language(1), Some("de_DE"));
    // between equals: the language of before, then the preferred one
    s.forget(1);
    assert!(wrong(&mut s, "").is_empty());
    assert_eq!(s.language(1), Some("de_DE"));
}

#[test]
fn only_what_changed_is_looked_up() {
    let mut s = calm(vec![Arc::new(german())]);
    let _ = wrong(&mut s, "Die Haustür ist neu und die Arbeit ist gut");
    let before = s.looks();
    assert_eq!(before, 8, "nine words, one of them twice");
    let _ = wrong(&mut s, "Die Haustür ist neu und die Arbeit ist gut");
    let _ = wrong(&mut s, "Die Haustür ist neu und die Arbeit");
    assert_eq!(s.looks(), before);
    let _ = wrong(&mut s, "Die Haustür ist rot und die Arbeit");
    assert_eq!(s.looks(), before + 1);
    // another paragraph with the same words
    let _ = s.check(&Paragraph { key: 2, text: "Arbeit und Haustür", ..Paragraph::default() });
    assert_eq!(s.looks(), before + 1);
}

#[test]
fn a_mark_keeps_its_id_while_its_word_stays() {
    let mut s = calm(vec![Arc::new(german())]);
    let first = ids(&mut s, "Hausstür und Kafeetasse und Hausstür");
    assert_eq!(first.len(), 3);
    assert!(first[0].1 != first[1].1 && first[0].1 != first[2].1);
    // text before, between and behind
    assert_eq!(ids(&mut s, "Die Hausstür und Kafeetasse und Hausstür"), first);
    assert_eq!(ids(&mut s, "Die Hausstür und die Kafeetasse und Hausstür sind neu"), first);
    // the word in the middle is corrected: the others stay
    let two = ids(&mut s, "Die Hausstür und die Kaffeetasse und Hausstür sind neu");
    assert_eq!(two, [first[0].clone(), first[2].clone()]);
    // a new mistake gets a new id, never an old one
    let three = ids(&mut s, "Die Hausstür und die Kafeetasse und Hausstür sind neu");
    assert!(first.iter().all(|(_, id)| *id != three[1].1));
    assert_eq!((&three[0], &three[2]), (&first[0], &first[2]));
    // both ends changed at once: the words are still found
    assert_eq!(ids(&mut s, "Nur Hausstür oder Kafeetasse"), [three[0].clone(), three[1].clone()]);
}

#[test]
fn ids_are_never_given_twice() {
    let mut s = calm(vec![Arc::new(german())]);
    let mut dice = crate::testkit::Dice(0x1d5);
    let pool = ["Hausstür", "Haus", "Kafee", "und", "Kafeetasse", "aaa", "aa"];
    for _ in 0..2_000 {
        let text: Vec<&str> = (0..dice.roll(8)).map(|_| pool[dice.roll(pool.len())]).collect();
        let text = text.join(" ");
        let marks = s.check(&Paragraph { key: 1, text: &text, ..Paragraph::default() });
        let mut ids: Vec<u64> = marks.iter().map(|m| m.id.0).collect();
        assert!(marks.iter().all(|m| text.get(m.range.clone()) == Some(m.word.as_str())));
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "{text}");
    }
}

#[test]
fn a_word_is_not_marked_while_it_is_typed() {
    let mut s = calm(vec![Arc::new(german())]);
    let text = "Die Hausst";
    let typing = Paragraph { key: 1, text, typing_at: Some(text.len()), ..Paragraph::default() };
    assert!(s.check(&typing).is_empty());
    // the caret goes on
    let text = "Die Hausst ";
    assert_eq!(s.check(&Paragraph { text, typing_at: Some(text.len()), ..typing }).len(), 1);
    assert_eq!(s.check(&Paragraph { typing_at: None, ..typing }).len(), 1);
    // before the word is not in the word
    assert_eq!(s.check(&Paragraph { typing_at: Some(4), ..typing }).len(), 1);
}

#[test]
fn own_words_and_ignored_words_are_right_at_once() {
    let mut s = session();
    let text = "Azlin ist neu und AZLIN ist gut und Kafee";
    assert_eq!(wrong(&mut s, text), ["Azlin", "Kafee"]);
    let mut own = PersonalWords::default();
    own.add("Azlin", 1).expect("a word");
    s.set_personal(own.clone());
    assert_eq!(wrong(&mut s, text), ["Kafee"]);
    s.ignore("Kafee");
    assert!(wrong(&mut s, text).is_empty());
    own.remove("Azlin", 2).expect("a word");
    s.set_personal(own);
    assert_eq!(wrong(&mut s, text), ["Azlin"]);
    // as a part of a word with hyphens
    s.ignore("Azlin");
    assert!(wrong(&mut s, "Das ist ein Azlin-Computer und die Azlin-Arbeit").is_empty());
    assert_eq!(wrong(&mut s, "Das ist ein Azlin-Computr und die Arbeit"), ["Azlin-Computr"]);
}

#[test]
fn abbreviations_names_of_code_and_skipped_parts() {
    let mut s = calm(vec![Arc::new(german())]);
    assert!(wrong(&mut s, "Haus, Tür usw. und bzw. der Dr. und fileName").is_empty());
    assert_eq!(wrong(&mut s, "usw und so"), ["usw", "so"]);
    s.set_options(WordOptions { capitals: true });
    assert_eq!(wrong(&mut s, "Haus QQQQ"), ["QQQQ"]);
    s.set_options(WordOptions::default());
    assert!(wrong(&mut s, "Haus QQQQ").is_empty());
    let text = "Haus xyzzy Tür";
    let skip = [5..10];
    assert!(s.check(&Paragraph { key: 1, text, skip: &skip, typing_at: None }).is_empty());
    assert_eq!(wrong(&mut s, text), ["xyzzy"]);
    assert!(wrong(&mut s, "Haus- und Gartentür, Obstbäume und -sträucher, US-Wirtschaft").is_empty());
}

#[test]
fn a_mark_has_suggestions_of_its_paragraph_s_language() {
    let mut s = session();
    let marks = s.check(&Paragraph { key: 9, text: "Die Hausstür ist neu", ..Paragraph::default() }).to_vec();
    let limits = SuggestLimits { time: std::time::Duration::from_secs(20), ..SuggestLimits::default() };
    assert_eq!(s.suggest(9, marks[0].id, &limits).first().map(String::as_str), Some("Haustür"));
    assert!(s.suggest(9, MarkId(999), &limits).is_empty());
    assert!(s.suggest(8, marks[0].id, &limits).is_empty());
}

#[test]
fn another_dictionary_is_used_at_once() {
    let mut s = calm(vec![Arc::new(german())]);
    assert_eq!(wrong(&mut s, "the kitchen"), ["the", "kitchen"]);
    s.set_dictionaries(vec![Arc::new(german()), Arc::new(english())]);
    assert!(wrong(&mut s, "the kitchen").is_empty());
    s.set_dictionaries(Vec::new());
    assert!(wrong(&mut s, "the kitchen").is_empty());
}

#[test]
fn a_word_the_dictionary_names_as_a_mistake_is_marked_with_a_hyphen_too() {
    let d = crate::testkit::tiny("FORBIDDENWORD F\n", "3\nfoo\nbar\nfoo-bar/F\n");
    let mut s = calm(vec![Arc::new(d)]);
    assert_eq!(wrong(&mut s, "foo foo-bar bar-foo bar"), ["foo-bar"]);
}

#[test]
fn a_check_ends_with_its_time_and_goes_on_with_the_next_call() {
    let mut s = Session::new(vec![Arc::new(german())]);
    s.set_time(Duration::ZERO);
    let text = "Haus Hausstür Tür Kafeetasse und";
    let p = Paragraph { key: 1, text, ..Paragraph::default() };
    // every call judges one word more
    assert!(s.check(&p).is_empty());
    assert!(!s.is_done(1));
    let first = s.check(&p).to_vec();
    assert_eq!(first.len(), 1, "{first:?}");
    let mut calls = 2;
    while !s.is_done(1) {
        let _ = s.check(&p);
        calls += 1;
        assert!(calls < 20);
    }
    assert_eq!(s.marks(1).len(), 2);
    assert_eq!(s.marks(1)[0], first[0], "the mark that was there keeps its id");
    let looks = s.looks();
    let _ = s.check(&p);
    assert_eq!(s.looks(), looks);
}

#[test]
fn a_word_without_an_end_is_not_kept() {
    let mut s = calm(vec![Arc::new(german())]);
    let long = "a".repeat(200_000);
    assert!(wrong(&mut s, &long).is_empty());
    assert!(s.verdicts.is_empty() && s.is_done(1));
}

#[test]
fn a_long_paragraph_gets_on_with_every_call() {
    let mut s = Session::new(vec![Arc::new(german())]);
    s.set_time(Duration::from_millis(5));
    let mut text = "Haus und Haus ".repeat(4_000);
    for i in 0..400u32 {
        text.push_str(&format!("x{}{} ", char::from(b'a' + (i / 26) as u8), char::from(b'a' + (i % 26) as u8)));
    }
    let p = Paragraph { key: 1, text: &text, ..Paragraph::default() };
    let mut calls = 0;
    loop {
        let _ = s.check(&p);
        calls += 1;
        if s.is_done(1) {
            break;
        }
        assert!(calls < 100, "one word for each call");
    }
}

#[test]
fn a_paragraph_with_more_words_than_are_kept_comes_to_its_end() {
    // two languages: with one the marks reach their cap first
    let mut s = Session::new(vec![Arc::new(german()), Arc::new(english())]);
    // slow enough for several calls, and the words of the first ones must still be known in the last
    s.set_time(Duration::from_millis(100));
    let letter = |n: usize| char::from(b'a' + (n % 26) as u8);
    let text: String = (0..limits::SESSION_WORDS + 1_500).map(|i| format!("{}{}{}{} ", letter(i), letter(i / 26), letter(i / 676), letter(i / 17_576))).collect();
    assert!(text.len() < limits::PARAGRAPH_BYTES);
    let p = Paragraph { key: 1, text: &text, ..Paragraph::default() };
    let start = std::time::Instant::now();
    loop {
        let _ = s.check(&p);
        if s.is_done(1) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(120));
    }
    assert!(s.verdicts.len() > limits::SESSION_WORDS);
    assert_eq!(s.looks(), 2 * s.verdicts.len() as u64, "no word was looked up twice in a language");
    // the next new paragraph makes room
    let _ = s.check(&Paragraph { key: 2, text: "Haus", ..Paragraph::default() });
    assert_eq!(s.verdicts.len(), 1);
}

#[test]
fn an_abbreviation_is_not_marked_when_the_time_ends_in_it() {
    let mut s = Session::new(vec![Arc::new(german())]);
    s.set_time(Duration::ZERO);
    let p = Paragraph { key: 1, text: "Haus usw. und", ..Paragraph::default() };
    for _ in 0..10 {
        assert!(s.check(&p).is_empty());
    }
    assert!(s.is_done(1));
}

#[test]
fn a_known_mark_stays_when_the_time_ends_before_it() {
    let mut s = Session::new(vec![Arc::new(german())]);
    let mut check = |time: Duration, text: &str| {
        s.set_time(time);
        s.check(&Paragraph { key: 1, text, ..Paragraph::default() }).to_vec()
    };
    let before = check(Duration::from_secs(60), "Haus Hausstür");
    assert_eq!(before.len(), 1);
    let after = check(Duration::ZERO, "rot schön neu Hausstür");
    assert_eq!(after.iter().map(|m| m.id).collect::<Vec<_>>(), [before[0].id]);
}

#[test]
fn a_mark_is_found_by_a_place_in_it() {
    let mut s = calm(vec![Arc::new(german())]);
    let _ = wrong(&mut s, "Die Hausst ist");
    for (at, hit) in [(3, false), (4, true), (7, true), (10, true), (11, false)] {
        assert_eq!(s.mark_at(1, at).is_some(), hit, "{at}");
    }
    assert!(s.mark_at(2, 4).is_none());
}

#[test]
fn the_samples_can_be_built() {
    for id in ["de_DE", "en_US"] {
        assert_eq!(crate::sample::dictionary(id).expect("a sample").expect("a dictionary").lang(), id);
    }
    assert!(crate::sample::dictionary("en_GB").is_none());
}
