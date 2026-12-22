//! Records of a file each, on two devices.

use azul_storage::{Drive, LocalDrive};

use super::*;
use crate::{
    merge::{field, set},
    shared_files::{derived_id, is_copy_name, save, scan},
    testing::TempDir,
};

/// `id|name|tag,tag`.
#[derive(Debug, Clone, PartialEq)]
struct Card {
    id: String,
    name: String,
    tags: Vec<String>,
}

impl Card {
    fn new(id: &str, name: &str, tags: &[&str]) -> Card {
        Card { id: id.into(), name: name.into(), tags: tags.iter().map(|t| (*t).to_string()).collect() }
    }

    fn parse(bytes: &[u8]) -> Option<Card> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut parts = text.split('|');
        let (id, name, tags) = (parts.next()?, parts.next()?, parts.next()?);
        Some(Card::new(id, name, &tags.split(',').filter(|t| !t.is_empty()).collect::<Vec<_>>()))
    }
}

impl Record for Card {
    fn key(&self) -> String {
        format!("c/{}.card", self.id)
    }
    fn bytes(&self) -> Vec<u8> {
        format!("{}|{}|{}", self.id, self.name, self.tags.join(",")).into_bytes()
    }
    fn read(key: &str, bytes: &[u8]) -> Option<Card> {
        Card::parse(bytes).filter(|c| c.key() == key)
    }
    fn read_copy(key: &str, bytes: &[u8]) -> Option<Card> {
        Card::parse(bytes).filter(|c| is_copy_name(key.trim_start_matches("c/"), &c.id, ".card"))
    }
    fn merge(base: Option<&Card>, a: &Card, b: &Card) -> (Card, bool) {
        let (name, lost) = field(base.map(|x| &x.name), &a.name, &b.name, &String::new());
        let tags = set(base.map(|x| x.tags.as_slice()), &a.tags, &b.tags);
        (Card { id: a.id.clone(), name, tags }, lost.is_some())
    }
    fn as_other(&self) -> Card {
        Card { id: derived_id(&[self.id.as_bytes(), &self.bytes()]), ..self.clone() }
    }
}

struct Device {
    drive: LocalDrive,
    cards: Vec<Card>,
    queue: WriteQueue,
    known: Known,
}

impl Device {
    fn on(dir: &TempDir) -> Device {
        let mut d = Device {
            drive: LocalDrive::new(&dir.0),
            cards: Vec::new(),
            queue: WriteQueue::new(),
            known: Known::new(),
        };
        d.look();
        d
    }
    fn look(&mut self) -> News {
        let Ok(found) = scan(&self.drive, &["c/"], |_| true, &self.known.stamps()) else {
            return News::default();
        };
        let changes = self
            .known
            .take(found, |f| Card::read(&f.key, &f.bytes).or_else(|| Card::read_copy(&f.key, &f.bytes)).is_some());
        apply(&mut self.cards, &mut self.queue, &mut self.known, &changes)
    }
    fn save(&mut self) -> News {
        let Some(batch) = self.queue.take() else {
            return News::default();
        };
        let saved = save(&self.drive, self.known.checked(batch, &self.queue, |_| true), merge_file::<Card>);
        self.queue.finish(saved.failed.clone());
        let changes = self.known.landed(&saved);
        apply(&mut self.cards, &mut self.queue, &mut self.known, &changes)
    }
    fn put(&mut self, card: Card) {
        self.queue.put(card.key(), card.bytes());
        match self.cards.iter().position(|c| c.id == card.id) {
            Some(i) => self.cards[i] = card,
            None => self.cards.push(card),
        }
    }
    fn settle(&mut self) {
        for _ in 0..4 {
            self.look();
            self.save();
        }
    }
    fn names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.cards.iter().map(|c| c.name.as_str()).collect();
        names.sort_unstable();
        names
    }
}

fn two() -> (TempDir, Device, Device) {
    let dir = TempDir::create();
    let mut x = Device::on(&dir);
    x.put(Card::new("a", "Ann", &["home"]));
    x.save();
    let y = Device::on(&dir);
    assert_eq!(y.names(), ["Ann"]);
    (dir, x, y)
}

#[test]
fn edits_of_different_fields_are_one_record() {
    let (_dir, mut x, mut y) = two();
    x.put(Card::new("a", "Anna", &["home"]));
    x.save();
    y.put(Card::new("a", "Ann", &["home", "work"]));
    let news = y.save();
    assert!(news.changed && news.both.is_empty());
    assert_eq!(y.cards, [Card::new("a", "Anna", &["home", "work"])]);
    x.settle();
    assert_eq!(x.cards, y.cards);
}

#[test]
fn edits_of_one_field_are_two_records_and_each_device_has_both() {
    let (_dir, mut x, mut y) = two();
    x.put(Card::new("a", "Anna", &["home"]));
    x.save();
    y.put(Card::new("a", "Anne", &["home"]));
    y.save();
    y.settle();
    x.settle();
    assert_eq!(y.names(), ["Anna", "Anne"]);
    assert_eq!(x.names(), ["Anna", "Anne"]);
}

#[test]
fn a_change_that_arrives_under_a_waiting_edit_is_merged_in_the_list() {
    let (_dir, mut x, mut y) = two();
    x.put(Card::new("a", "Anna", &["home"]));
    x.save();
    y.put(Card::new("a", "Anne", &["home"]));
    let news = y.look();
    assert_eq!(news.both, ["c/a.card"]);
    y.settle();
    x.settle();
    assert_eq!((x.names(), y.names()), (vec!["Anna", "Anne"], vec!["Anna", "Anne"]));
}

#[test]
fn an_edit_beats_a_delete_and_a_plain_delete_goes_through() {
    let (_dir, mut x, mut y) = two();
    x.put(Card::new("a", "Anna", &["home"]));
    x.save();
    y.cards.clear();
    y.queue.delete("c/a.card".into());
    assert_eq!(y.save().arrived, ["c/a.card"]);
    assert_eq!(y.names(), ["Anna"]);
    y.cards.clear();
    y.queue.delete("c/a.card".into());
    y.save();
    x.look();
    // (The folder is empty now, which a scan takes for a missing disk: one more record.)
    y.put(Card::new("b", "Bo", &[]));
    y.save();
    x.look();
    x.look();
    assert_eq!(x.names(), ["Bo"]);
}

#[test]
fn a_sync_tools_copy_goes_into_the_record() {
    let (dir, mut x, mut y) = two();
    let copy = Card::new("a", "Ann", &["home", "phone"]);
    x.drive.put("c/a (conflict phone 2026-12-21).card", &copy.bytes()).unwrap();
    x.settle();
    y.settle();
    assert_eq!(x.cards, [Card::new("a", "Ann", &["home", "phone"])]);
    assert_eq!(x.cards, y.cards);
    assert_eq!(std::fs::read_dir(dir.0.join("c")).unwrap().count(), 1);
}
