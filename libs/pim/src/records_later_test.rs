//! Events and contacts: the cases of the second look of 22 December.

use azul_storage::Drive;

use super::records_test::{Card, Device};
use super::*;
use crate::{lineage, testing::TempDir};

const FILE: &str = "c/a.card";

/// y adds a number (v2), x has it and adds another one; y takes the first away again, and the text is that of the
/// first version. z knows the first and x's version, not v2. z types, and its SAVE meets y's version.
fn met(by_a_look: bool) -> (Vec<Card>, usize) {
    let dir = TempDir::create();
    let mut z = Device::on(&dir);
    z.put(Card::new("a", "Ann", &["home"]));
    z.save();
    z.look();
    let line = |bytes: &[u8]| lineage::version_of(bytes).line;
    let v1 = z.drive.get(FILE).unwrap();
    let v2 = lineage::made_from(&Card::new("a", "Ann", &["home", "wrong number"]).bytes(), &line(&v1));
    let from_x = lineage::made_from(&Card::new("a", "Ann", &["home", "wrong number", "from x"]).bytes(), &line(&v2));
    let from_y = lineage::made_from(&Card::new("a", "Ann", &["home"]).bytes(), &line(&v2));
    z.drive.put(FILE, &from_x).unwrap();
    z.look();
    assert_eq!(z.cards[0].tags.len(), 3);
    let mut card = z.cards[0].clone();
    card.tags.push("typed on z".into());
    z.put(card);
    z.drive.put(FILE, &from_y).unwrap();
    let mut told = if by_a_look { z.look().unsure.len() } else { 0 };
    for _ in 0..4 {
        told += z.save().unsure.len();
        told += z.look().unsure.len();
    }
    (z.cards.clone(), told)
}

#[test]
fn a_save_that_meets_the_old_text_again() {
    let (cards, told) = met(false);
    assert!(told > 0 || !cards[0].tags.contains(&"wrong number".to_string()), "back again, nothing is said: {cards:?}");
}

#[test]
fn control_the_same_by_a_look() {
    let (cards, told) = met(true);
    assert!(told > 0 || !cards[0].tags.contains(&"wrong number".to_string()), "{cards:?}");
}

/// x typed a number and saved it; the tool puts another version in its place and keeps the one of x as a copy.
fn save_meets(cut: bool, look_first: bool) -> (Vec<Card>, usize) {
    let dir = TempDir::create();
    let mut x = Device::on(&dir);
    x.put(Card::new("a", "Ann", &["home"]));
    x.save();
    x.look();
    let v1 = x.drive.get(FILE).unwrap();
    x.put(Card::new("a", "Ann", &["home", "number typed on x"]));
    x.settle();
    let own = x.drive.get(FILE).unwrap();
    let mut there = v1;
    for n in 0..40 {
        let bytes = Card::new("a", "Ann", &["home", &format!("from y {n}")]).bytes();
        there = if cut { lineage::made_from(&bytes, &lineage::version_of(&there).line) } else { bytes };
    }
    x.drive.put(FILE, &there).unwrap();
    x.drive.put("c/a (conflicted copy 1).card", &own).unwrap();
    let mut told = 0;
    if look_first {
        told += x.look().unsure.len();
        told += x.save().unsure.len();
    }
    let mut card = x.cards[0].clone();
    card.tags.push("later".into());
    x.put(card);
    for _ in 0..4 {
        told += x.save().unsure.len();
        told += x.look().unsure.len();
    }
    (x.cards.clone(), told)
}

#[test]
fn a_save_that_meets_a_cut_line() {
    let (cards, told) = save_meets(true, false);
    assert!(cards.iter().any(|c| c.tags.contains(&"number typed on x".to_string())), "told {told}: {cards:?}");
}

#[test]
fn a_save_that_meets_a_version_without_a_line() {
    let (cards, told) = save_meets(false, false);
    assert!(cards.iter().any(|c| c.tags.contains(&"number typed on x".to_string())), "told {told}: {cards:?}");
}

#[test]
fn control_a_look_before() {
    for cut in [false, true] {
        let (cards, told) = save_meets(cut, true);
        assert!(cards.iter().any(|c| c.tags.contains(&"number typed on x".to_string())), "cut {cut}, told {told}: {cards:?}");
    }
}

/// z shows a number of y (v2). One look brings x's version without a tag, and as a copy y's later one, without the number
/// and the tag: the two have the same text, and it is y who took the number away.
#[test]
fn a_copy_with_the_text_of_the_file_says_what_was_taken_away() {
    let dir = TempDir::create();
    let mut z = Device::on(&dir);
    z.put(Card::new("a", "Ann", &["home", "old"]));
    z.save();
    z.look();
    let line = |bytes: &[u8]| lineage::version_of(bytes).line;
    let card = |tags: &[&str], from: &[u8]| lineage::made_from(&Card::new("a", "Ann", tags).bytes(), &line(from));
    let v1 = z.drive.get(FILE).unwrap();
    let v2 = card(&["home", "old", "wrong number"], &v1);
    z.drive.put(FILE, &v2).unwrap();
    z.look();
    z.drive.put(FILE, &card(&["home"], &v1)).unwrap();
    z.drive.put("c/a (conflicted copy 1).card", &card(&["home"], &v2)).unwrap();
    z.look();
    assert_eq!(z.cards[0].tags, ["home"]);
    z.settle();
    assert_eq!(z.cards[0].tags, ["home"]);
}
