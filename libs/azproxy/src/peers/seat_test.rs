use azul_storage::testing::TempDir;

use super::*;

const APP: &str = "blog.example.org";

fn id(letter: char) -> String {
    letter.to_string().repeat(FINGERPRINT_DIGITS)
}

fn seat(number: u64, letter: char) -> Seat {
    Seat { number, server: id(letter), said: Said::Network }
}

#[test]
fn a_seat_is_written_down_once_and_only_a_higher_number_takes_its_place() {
    let dir = TempDir::new("seats");
    assert_eq!((Seat::read(&Store::new(dir.path()), APP), all(&Store::new(dir.path()))), (Ok(None), Ok(BTreeMap::new())));
    assert_eq!(take(&Store::new(dir.path()), APP, &seat(1, 'b')), Ok(seat(1, 'b')));
    assert_eq!(Seat::read(&Store::new(dir.path()), APP), Ok(Some(seat(1, 'b'))));
    // The same number: the lower id, in whatever order they come.
    assert_eq!(take(&Store::new(dir.path()), APP, &seat(1, 'c')), Ok(seat(1, 'b')));
    assert_eq!(take(&Store::new(dir.path()), APP, &seat(1, 'a')), Ok(seat(1, 'a')));
    // A person moves it, and what others still say of before is no news.
    assert_eq!(set(&Store::new(dir.path()), APP, &id('c'), Said::Network), Ok(seat(2, 'c')));
    assert_eq!(take(&Store::new(dir.path()), APP, &seat(1, 'a')), Ok(seat(2, 'c')));
    assert_eq!(take(&Store::new(dir.path()), APP, &seat(5, 'b')), Ok(seat(5, 'b')));
    assert_eq!(all(&Store::new(dir.path())).unwrap(), BTreeMap::from([(APP.to_string(), Ok(seat(5, 'b')))]));
}

#[test]
fn what_a_server_that_was_alone_was_told_takes_the_app_from_nobody_and_is_not_taken_from_it() {
    let dir = TempDir::new("seats");
    let here = set(&Store::new(dir.path()), APP, &id('b'), Said::Alone).unwrap();
    assert_eq!(Seat::read(&Store::new(dir.path()), APP), Ok(Some(here.clone())));
    for theirs in [seat(1, 'a'), seat(9, 'a')] {
        assert!(!theirs.beats(&here) && !here.beats(&theirs) && here.clashes(&theirs));
        assert_eq!(take(&Store::new(dir.path()), APP, &theirs), Ok(here.clone()));
    }
    // A person says it to every server: no clash any more.
    let said = set(&Store::new(dir.path()), APP, &id('a'), Said::Network).unwrap();
    assert!(!said.clashes(&seat(1, 'a')) && said.beats(&seat(1, 'a')));
}

/// A server came back without a seat, and a person says there that its files count. The others still have the seat of the rule, number 1 too.
#[test]
fn what_a_person_said_comes_before_the_rule_with_the_same_number() {
    let dir = TempDir::new("seats");
    let rule = Seat { said: Said::Given, ..seat(1, 'a') };
    let person = set(&Store::new(dir.path()), APP, &id('b'), Said::Network).unwrap();
    assert_eq!(person, seat(1, 'b'));
    assert_eq!(take(&Store::new(dir.path()), APP, &rule), Ok(person.clone()));
    assert!(person.beats(&rule) && !rule.beats(&person));
    assert!(!Seat { number: 2, ..rule }.clashes(&person));
}

#[test]
fn a_file_that_cannot_be_read_is_not_the_same_as_none() {
    let dir = TempDir::new("seats");
    for text in ["", "azproxy-seat 2\nnumber 1\nserver x\n", "azproxy-seat 1\nnumber 1\nserver x\nsaid network\n", "azproxy-seat 1\nnumber 0\nserver 0\nsaid network\n", "azproxy-seat 1\n"] {
        fs::create_dir_all(file(&Store::new(dir.path()), APP).parent().unwrap()).unwrap();
        perm::write_file(&file(&Store::new(dir.path()), APP), text.as_bytes(), 0o600, true).unwrap();
        assert!(Seat::read(&Store::new(dir.path()), APP).is_err(), "{text:?}");
        assert!(all(&Store::new(dir.path())).unwrap()[APP].is_err());
    }
    // What the others know puts it right.
    assert_eq!(take(&Store::new(dir.path()), APP, &seat(4, 'b')), Ok(seat(4, 'b')));
    assert_eq!(Seat::read(&Store::new(dir.path()), APP), Ok(Some(seat(4, 'b'))));
}

#[test]
fn a_word_reads_back_and_one_that_leaves_no_room_for_a_move_is_none() {
    let alone = Seat { said: Said::Alone, ..seat(7, 'f') };
    assert_eq!([Seat::parse(&seat(7, 'f').to_word()), Seat::parse(&alone.to_word())], [Some(seat(7, 'f')), Some(alone)]);
    let given = Seat { said: Said::Given, ..seat(1, 'e') };
    assert_eq!(Seat::parse(&given.to_word()), Some(given.clone()));
    let dir = TempDir::new("seats");
    assert_eq!((take(&Store::new(dir.path()), APP, &given), Seat::read(&Store::new(dir.path()), APP)), (Ok(given.clone()), Ok(Some(given.clone()))));
    assert!(seat(2, 'a').beats(&given) && !given.clashes(&seat(2, 'a')), "a person comes after the rule");
    let last = format!("{}:{}", u64::MAX, id('a'));
    for bad in ["", "1", "1:", "1:xyz", "0:00000000000000000000000000000000", &last, &format!("1:{}", id('G')), &format!("1:{}:2", id('a')), &format!("1:{}:network", id('a'))] {
        assert_eq!(Seat::parse(bad), None, "{bad:?}");
    }
    for need in [Need::None, Need::Unknown, Need::Empty, Need::Files] {
        assert_eq!(Need::of(need.word()), Some(need));
    }
}

#[test]
fn the_server_with_the_files_gets_the_seat_by_table() {
    let row = |list: &[(char, Need, bool)]| list.iter().map(|(letter, need, runs)| Seen { id: id(*letter), need: *need, runs: *runs }).collect::<Vec<_>>();
    use Need::{Empty, Files, Unknown};
    for (name, seen, wanted) in [
        ("nobody", row(&[]), Choice::Wait),
        ("one has files, the others none", row(&[('a', Empty, true), ('b', Files, true), ('c', Need::None, false)]), Choice::Give(id('b'))),
        ("one cannot say", row(&[('a', Unknown, true), ('b', Files, true)]), Choice::Wait),
        ("two have files of their own", row(&[('a', Files, true), ('b', Files, true)]), Choice::Several),
        ("nobody has files and one can run it", row(&[('a', Empty, false), ('b', Empty, true)]), Choice::Give(id('b'))),
        ("nobody has files and nobody can run it", row(&[('a', Empty, false), ('b', Need::None, true)]), Choice::Wait),
    ] {
        assert_eq!(choose(APP, &seen), wanted, "{name}");
    }
    let new = row(&[('a', Empty, true), ('b', Empty, true), ('c', Empty, true)]);
    let (Choice::Give(first), Choice::Give(turned)) = (choose(APP, &new), choose(APP, &new.iter().rev().cloned().collect::<Vec<_>>())) else { panic!() };
    assert_eq!(first, turned, "the order does not matter");
}
