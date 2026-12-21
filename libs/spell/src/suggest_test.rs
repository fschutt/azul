use super::*;
use crate::testkit::{english, german, tiny};

/// Without a clock in the way: the tests are not optimised and the build host is busy.
fn calm() -> SuggestLimits {
    SuggestLimits { time: Duration::from_secs(60), ..SuggestLimits::default() }
}

fn first(d: &Dictionary, word: &str) -> String {
    d.suggest(word, &calm()).into_iter().next().unwrap_or_default()
}

#[test]
fn the_likely_word_comes_first_in_english() {
    let d = english();
    let bad: Vec<String> = [
        ("teh", "the"),
        ("Teh", "The"),
        ("TEH", "THE"),
        ("alot", "a lot"),
        ("fone", "phone"),
        ("adress", "address"),
        ("computr", "computer"),
        ("wrod", "word"),
        ("kitchne", "kitchen"),
        ("houze", "house"),
        ("lettter", "letter"),
        ("seperate", "separate"),
        ("wrting", "writing"),
        ("meetng", "meeting"),
        ("hte", "the"),
        ("dont", "don't"),
        ("mcdonald", "McDonald"),
        ("nato", "NATO"),
        ("nashun", "nation"),
    ]
    .iter()
    .filter(|(typed, want)| first(&d, typed) != *want)
    .map(|(typed, want)| format!("{typed}: {:?}, not {want}", d.suggest(typed, &calm())))
    .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn the_likely_word_comes_first_in_german() {
    let d = german();
    let bad: Vec<String> = [
        ("haus", "Haus"),
        ("Hausstür", "Haustür"),
        ("Haustürschlüsel", "Haustürschlüssel"),
        ("strasse", "Straße"),
        ("Strassenbahn", "Straßenbahn"),
        ("Kueche", "Küche"),
        ("Gruen", "Grün"),
        ("Kafeetasse", "Kaffeetasse"),
        ("Arbeitzeit", "Arbeitszeit"),
        ("Zietung", "Zeitung"),
        ("schoen", "schön"),
        ("nihct", "nicht"),
        ("HAUSSTÜR", "HAUSTÜR"),
        ("Postkarte-Leserr", "Postkarte-Leser"),
    ]
    .iter()
    .filter(|(typed, want)| first(&d, typed) != *want)
    .map(|(typed, want)| format!("{typed}: {:?}, not {want}", d.suggest(typed, &calm())))
    .collect();
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn two_mistakes_are_found_in_the_word_list() {
    let d = english();
    for (typed, want) in [("elefant", "elephant"), ("conputre", "computer"), ("sentances", "sentences"), ("reporrtign", "reporting")] {
        assert!(d.suggest(typed, &calm()).iter().any(|w| w == want), "{typed}: {:?}", d.suggest(typed, &calm()));
    }
}

#[test]
fn every_suggestion_is_right_and_there_are_not_too_many() {
    for (d, words) in [
        (german(), ["Hauss", "Tisc", "Arbet", "Eimerschirn", "xq", "Lampenn"]),
        (english(), ["catt", "tabel", "wrk", "damnn", "opne", "sp"]),
    ] {
        for word in words {
            let list = d.suggest(word, &calm());
            assert!(list.len() <= 8);
            for w in &list {
                assert!(w.split(' ').all(|w| d.check(w) == crate::Verdict::Right), "{word}: {w}");
                assert_eq!(list.iter().filter(|x| *x == w).count(), 1, "{word}: {w} twice");
            }
            assert_eq!(list, d.suggest(word, &calm()), "the same question has the same answer");
        }
    }
    assert_eq!(german().suggest("Hauss", &SuggestLimits { words: 2, ..calm() }).len(), 2);
}

#[test]
fn some_words_are_never_offered() {
    let d = english();
    assert_eq!(d.check("damn"), crate::Verdict::Right);
    assert!(!d.suggest("damnn", &calm()).iter().any(|w| w.eq_ignore_ascii_case("damn")));
    let d = german();
    assert!(!d.suggest("Eimerschirn", &calm()).iter().any(|w| w == "Eimerschirm"));
    assert!(!d.suggest("Misst", &calm()).iter().any(|w| w == "Mist"));
}

#[test]
fn a_right_word_an_empty_one_and_a_long_one_get_none() {
    let d = english();
    for word in ["house", "House", "", &"x".repeat(limits::SUGGEST_CHARS + 1)] {
        assert!(d.suggest(word, &calm()).is_empty(), "{word}");
    }
    assert!(d.suggest("hosue", &SuggestLimits { words: 0, ..calm() }).is_empty());
}

#[test]
fn own_words_are_offered_too() {
    let d = german();
    let own = ["AzWriter", "Zebra"];
    let list = d.suggest_with("AzWritr", own.into_iter(), &calm());
    assert_eq!(list.first().map(String::as_str), Some("AzWriter"));
    assert!(!list.iter().any(|w| w == "Zebra"));
}

#[test]
fn a_neighbour_on_the_keyboard_is_likelier_than_another_letter() {
    let dic = "2\nhat\nhit\n";
    // s lies beside a, not beside i
    assert_eq!(tiny("", dic).suggest("hst", &calm()), ["hat", "hit"]);
    // o lies beside i, not beside a
    assert_eq!(tiny("", dic).suggest("hot", &calm()), ["hit", "hat"]);
    // the dictionary's own keys
    assert_eq!(tiny("KEY oa|xi\n", dic).suggest("hot", &calm()), ["hat", "hit"]);
}

#[test]
fn what_was_found_is_given_when_the_time_is_over() {
    let d = german();
    let start = Instant::now();
    let none = d.suggest("Haustürschlüsel", &SuggestLimits { time: Duration::ZERO, ..SuggestLimits::default() });
    assert!(none.is_empty(), "{none:?}");
    assert!(start.elapsed() < Duration::from_secs(5));
    // the cap on candidates holds without a clock: the swap is an early candidate, the missing letter a late one
    let few = SuggestLimits { candidates: 30, ..calm() };
    assert_eq!(d.suggest("Hasu", &few), ["Haus"]);
    assert!(d.suggest("Haustürschlüsel", &few).is_empty());
}

#[test]
fn the_distance_counts_mistakes() {
    let mut t = Table::default();
    let mut d = |a: &str, b: &str, most: usize| {
        t.distance(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>(), most)
    };
    assert_eq!(d("haus", "haus", 2), Some((0, 0)));
    assert_eq!(d("haus", "hasu", 2), Some((1, 1)));
    assert_eq!(d("haus", "hauses", 2), Some((2, 0)));
    assert_eq!(d("haus", "maus", 2), Some((1, 1)));
    assert_eq!(d("haus", "xyzw", 2), None);
    assert_eq!(d("", "ab", 2), Some((2, 0)));
}

/// The distance written down as in a textbook: the whole table.
fn slow_distance(a: &[char], b: &[char]) -> (usize, usize) {
    let mut t = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            t[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let mut d = (t[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1])).min(t[i - 1][j] + 1).min(t[i][j - 1] + 1);
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    d = d.min(t[i - 2][j - 2] + 1);
                }
                d
            };
        }
    }
    (t[a.len()][b.len()], t[a.len()].iter().copied().min().unwrap_or(0))
}

#[test]
fn the_fast_distance_is_the_slow_one_as_far_as_it_goes() {
    let mut dice = crate::testkit::Dice(0xd157);
    let mut near = 0;
    let mut t = Table::default();
    for _ in 0..20_000 {
        let mut word = |n: usize| -> Vec<char> { (0..dice.roll(n)).map(|_| ['a', 'b', 'c'][dice.roll(3)]).collect() };
        let (a, b) = (word(9), word(9));
        let most = 1 + (a.len() + b.len()) % 3;
        let (whole, part) = slow_distance(&a, &b);
        match t.distance(&a, &b, most) {
            None => assert!(part > most, "{a:?} {b:?} {most}: {part}"),
            Some((w, p)) => {
                near += 1;
                assert_eq!(p, part, "{a:?} {b:?} {most}");
                assert!(if whole <= most { w == whole } else { w > most }, "{a:?} {b:?} {most}: {w}, not {whole}");
            }
        }
    }
    assert!(near > 5_000, "{near}");
}

#[test]
fn a_long_list_of_own_words_ends_with_the_time() {
    let own: Vec<String> = (0..50_000).map(|i| format!("Haus{i}")).collect();
    let limits = SuggestLimits { time: Duration::from_millis(1), ..SuggestLimits::default() };
    let start = Instant::now();
    let _ = german().suggest_with("Hausxyz", own.iter().map(String::as_str), &limits);
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn the_first_letter_is_compared_without_its_case() {
    for (a, b, same) in [("Haus", "haus", true), ("Äpfel", "äpfel", true), ("Öl", "äl", false), ("a", "b", false), ("", "a", false)] {
        assert_eq!(same_start(a.as_bytes(), b.as_bytes()), same, "{a} {b}");
    }
}
