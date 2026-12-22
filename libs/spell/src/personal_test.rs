use super::*;
use crate::testkit::Dice;
use azul_storage::testing::TempDir;

fn list(words: &[(&str, u64)]) -> PersonalWords {
    let mut out = PersonalWords::default();
    for (w, t) in words {
        out.add(w, *t).expect("a word");
    }
    out
}

#[test]
fn a_word_is_accepted_in_its_cases() {
    let l = list(&[("azul", 1), ("Berlin", 1), ("AzWriter", 1), ("Straßenfest", 1)]);
    for w in ["azul", "Azul", "AZUL", "Berlin", "BERLIN", "AzWriter", "AZWRITER", "Berlin's", "Berlin’s", "BERLIN'S", "STRASSENFEST"] {
        assert!(l.accepts(w), "{w}");
    }
    for w in ["berlin", "azwriter", "Azwriter", "aZul", "azu", "", "'s"] {
        assert!(!l.accepts(w), "{w}");
    }
}

#[test]
fn what_is_no_word_is_refused() {
    let mut l = PersonalWords::default();
    for w in ["", " ", "zwei Wörter", "-minus", "#raute", "123", "a\tb", "a\nb", &"a".repeat(101)] {
        assert_eq!(l.add(w, 1), Err(SpellError::Word), "{w:?}");
    }
    assert_eq!(l, PersonalWords::default());
    l.add(" Azlin ", 1).expect("spaces around a word are cut");
    assert_eq!(l.words().collect::<Vec<_>>(), ["Azlin"]);
}

#[test]
fn the_text_is_read_back_as_it_was() {
    let mut l = list(&[("zebra", 5), ("Äpfel", 6), ("azul", 0)]);
    l.remove("zebra", 9).expect("a word");
    assert_eq!(l.write(), "# Azlin words 1\nazul\n-zebra\t9\nÄpfel\t6\n");
    assert_eq!(PersonalWords::read(&l.write()), Ok(l));
    // written by hand, with a comment and a line of a version to come
    let by_hand = "\u{feff}Haus\r\n# meine\nBaum\tmorgen\n!neu 7\n\n";
    let l = PersonalWords::read(by_hand).expect("a list");
    assert_eq!(l.words().collect::<Vec<_>>(), ["Baum", "Haus"]);
    let text = l.write();
    assert!(text.contains("# meine\n") && text.contains("!neu 7\n"), "{text}");
}

#[test]
fn the_later_change_wins_and_a_draw_keeps_the_word() {
    let (a, mut b) = (list(&[("foo", 5)]), list(&[("foo", 5)]));
    b.remove("foo", 6).expect("a word");
    let mut c = a.clone();
    c.merge(&b).expect("two lists");
    assert!(!c.accepts("foo"), "an old copy does not bring a removed word back");
    c.add("foo", 1).expect("a clock that went back");
    b.merge(&c).expect("two lists");
    assert!(b.accepts("foo"));
    let read = |t: &str| PersonalWords::read(t).expect("a list");
    let mut draw = read("-foo\t5\n");
    draw.merge(&a).expect("two lists");
    assert!(draw.accepts("foo"));
    // a time after the year 9999 would win for ever
    let mut far = read("-foo\t18446744073709551615\n");
    far.merge(&a).expect("two lists");
    assert!(far.accepts("foo"));
}

#[test]
fn copies_merge_to_one_list_in_any_order() {
    let mut dice = Dice(0x3e6);
    let pool = ["a1b", "foo", "bar", "Haus", "Tür"];
    for _ in 0..500 {
        let mut make = || {
            let mut l = PersonalWords::default();
            for _ in 0..dice.roll(12) {
                let (w, t) = (pool[dice.roll(pool.len())], dice.roll(6) as u64);
                let _ = if dice.roll(2) == 0 { l.add(w, t) } else { l.remove(w, t) };
            }
            l
        };
        let (a, b, c) = (make(), make(), make());
        let join = |x: &PersonalWords, y: &PersonalWords| {
            let mut x = x.clone();
            x.merge(y).expect("two lists");
            x
        };
        assert_eq!(join(&a, &b).write(), join(&b, &a).write());
        assert_eq!(join(&join(&a, &b), &c), join(&a, &join(&b, &c)));
        assert_eq!(join(&join(&a, &b), &b), join(&a, &b));
    }
}

#[test]
fn a_list_has_an_end() {
    let text: String = (0..=limits::PERSONAL_WORDS).map(|i| format!("w{i}\n")).collect();
    assert!(matches!(PersonalWords::read(&text), Err(SpellError::TooMany { .. })));
    let full: String = (0..limits::PERSONAL_WORDS).map(|i| format!("w{i}\n")).collect();
    let mut l = PersonalWords::read(&full).expect("a full list");
    assert!(matches!(l.add("neu", 1), Err(SpellError::TooMany { .. })));
    assert!(l.remove("w7", 1).is_ok());
    let before = l.clone();
    assert!(l.merge(&list(&[("neu", 1)])).is_err());
    assert_eq!(l, before);
}

fn open(dir: &TempDir) -> PersonalFile {
    PersonalFile::open(dir.path().join("sub/words.txt"), LockDir::new(dir.path().join("locks"))).expect("a list")
}

#[test]
fn two_apps_change_one_file_and_lose_nothing() {
    let dir = TempDir::new("spell-personal");
    // each app has read the empty file; then both write
    let (mut a, mut b) = (open(&dir), open(&dir));
    a.add("Azlin").expect("a word");
    b.add("Azul").expect("a word");
    assert_eq!(open(&dir).words().words().collect::<Vec<_>>(), ["Azlin", "Azul"]);
    assert!(!a.words().accepts("Azul"));
    assert_eq!(a.refresh(), Ok(true));
    assert!(a.words().accepts("Azul"));
    assert_eq!(a.refresh(), Ok(false));
    b.remove("Azlin").expect("a word");
    assert_eq!(a.refresh(), Ok(true));
    assert!(!a.words().accepts("Azlin"));
}

#[test]
fn many_writers_at_once_lose_nothing() {
    let dir = TempDir::new("spell-writers");
    std::thread::scope(|s| {
        for t in 0..4 {
            let mut file = open(&dir);
            s.spawn(move || {
                for i in 0..15 {
                    // a slow disk makes a writer wait longer than it wants to: it is told so, and asks again
                    while let Err(e) = file.add(&format!("wort{t}x{i}")) {
                        assert_eq!(e, SpellError::Busy);
                    }
                }
            });
        }
    });
    assert_eq!(open(&dir).words().words().count(), 60);
}

#[test]
fn a_file_that_is_no_list_is_never_written_over() {
    let dir = TempDir::new("spell-broken");
    let mut file = open(&dir);
    file.add("Azlin").expect("a word");
    let path = dir.path().join("sub/words.txt");
    std::fs::write(&path, b"\xff\xfe\x00").expect("a file");
    assert!(matches!(file.add("Azul"), Err(SpellError::NotText { .. })));
    assert_eq!(std::fs::read(&path).expect("the file"), b"\xff\xfe\x00");
    assert!(file.words().accepts("Azlin") && !file.words().accepts("Azul"));
    assert!(file.refresh().is_err());
    assert!(file.words().accepts("Azlin"));
}

#[cfg(unix)]
#[test]
fn nobody_else_reads_the_list() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("spell-mode");
    open(&dir).add("Azlin").expect("a word");
    let mode = std::fs::metadata(dir.path().join("sub/words.txt")).expect("the file").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn what_a_newer_version_writes_behind_the_time_stays() {
    let text = "# Azlin words 1\nbar\t0\tde\n-foo\t5\tx\ty\n";
    let mut l = PersonalWords::read(text).expect("a list");
    assert_eq!(l.write(), text);
    // the time in front of it counts: the removed word does not come back
    l.merge(&list(&[("foo", 4)])).expect("two lists");
    assert!(!l.accepts("foo"));
    assert_eq!(l.write(), text);
    // two versions of it: the same one wins in any order
    let read = |t: &str| PersonalWords::read(t).expect("a list");
    let (a, b) = (read("foo\t5\ta\n"), read("foo\t5\tb\n"));
    let (mut ab, mut ba) = (a.clone(), b.clone());
    ab.merge(&b).expect("two lists");
    ba.merge(&a).expect("two lists");
    assert_eq!(ab, ba);
}
