//! Records of a file each, on two devices.

use azul_storage::{Drive, LocalDrive};

use super::*;
use crate::{
    merge::{field, set},
    shared_files::{derived_id, is_copy_name, save, scan},
    testing::TempDir,
};

/// A card as the apps' records are: a JSON file.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Card {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) tags: Vec<String>,
}

impl Card {
    pub(super) fn new(id: &str, name: &str, tags: &[&str]) -> Card {
        Card { id: id.into(), name: name.into(), tags: tags.iter().map(|t| (*t).to_string()).collect() }
    }

    fn parse(bytes: &[u8]) -> Option<Card> {
        serde_json::from_slice(bytes).ok()
    }
}

impl Record for Card {
    fn key(&self) -> String {
        format!("c/{}.card", self.id)
    }
    fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("a card")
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

pub(super) struct Device {
    pub(super) drive: LocalDrive,
    pub(super) cards: Vec<Card>,
    pub(super) queue: WriteQueue,
    pub(super) known: Known,
}

impl Device {
    pub(super) fn on(dir: &TempDir) -> Device {
        Device::in_window(dir, azul_storage::ids::random_seed())
    }
    /// As [`Device::on`]; two devices with the same numbers do the same.
    pub(super) fn in_window(dir: &TempDir, window: u64) -> Device {
        let mut d = Device {
            drive: LocalDrive::new(&dir.0),
            cards: Vec::new(),
            queue: WriteQueue::new(),
            known: Known::in_window(window),
        };
        d.look();
        d
    }
    pub(super) fn look(&mut self) -> News {
        let Ok(found) = scan(&self.drive, &["c/"], |_| true, &self.known.stamps()) else {
            return News::default();
        };
        let changes = self
            .known
            .take(found, kind::<Card>);
        apply(&mut self.cards, &mut self.queue, &mut self.known, &changes)
    }
    pub(super) fn save(&mut self) -> News {
        let Some(batch) = self.queue.take() else {
            return News::default();
        };
        let saved = save(&self.drive, self.known.checked(batch, &self.queue, |_| true), merge_file::<Card>);
        self.queue.finish(saved.failed.clone());
        let changes = self.known.landed(&saved, kind::<Card>);
        apply(&mut self.cards, &mut self.queue, &mut self.known, &changes)
    }
    pub(super) fn put(&mut self, card: Card) {
        self.queue.put(card.key(), card.bytes());
        match self.cards.iter().position(|c| c.id == card.id) {
            Some(i) => self.cards[i] = card,
            None => self.cards.push(card),
        }
    }
    pub(super) fn settle(&mut self) {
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

fn files(dir: &TempDir) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::fs::read_dir(dir.0.join("c"))
        .unwrap()
        .flatten()
        .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).unwrap_or_default()))
        .collect();
    out.sort();
    out
}

/// The tool gave the file's name to the other device's version and put x's own version beside it, before x looks.
#[test]
fn the_own_edit_as_a_copy_beside_the_other_version_is_a_record() {
    let (_dir, mut x, _y) = two();
    x.put(Card::new("a", "Anna from x", &["home"]));
    x.save();
    x.look();
    let mine = x.drive.get("c/a.card").unwrap();
    x.drive.put("c/a (x's conflicted copy 2026-12-21).card", &mine).unwrap();
    x.drive.put("c/a.card", &Card::new("a", "Anne from y", &["home"]).bytes()).unwrap();
    x.look();
    x.save();
    x.settle();
    assert!(x.names().contains(&"Anna from x"), "x's own edit is in no file and on no screen");
}

/// Syncthing's name for the copy sorts behind the file's.
#[test]
fn a_copy_whose_name_sorts_behind_the_file_is_a_record() {
    let (_dir, mut x, _y) = two();
    x.put(Card::new("a", "Anna from x", &["home"]));
    x.save();
    x.look();
    let mine = x.drive.get("c/a.card").unwrap();
    x.drive.put("c/a.sync-conflict-20261221-101112-ABCDEFG.card", &mine).unwrap();
    x.drive.put("c/a.card", &Card::new("a", "Anne from y", &["home"]).bytes()).unwrap();
    x.settle();
    assert!(x.names().contains(&"Anna from x"));
}

struct Full<'a> {
    drive: &'a LocalDrive,
    refuses: String,
}

impl Drive for Full<'_> {
    fn list(&self, r: &azul_storage::ListRequest) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
        self.drive.list(r)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
        self.drive.get(key)
    }
    fn get_range(&self, key: &str, range: azul_storage::ByteRange) -> Result<Vec<u8>, azul_storage::DriveError> {
        self.drive.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
        if key == self.refuses {
            return Err(azul_storage::DriveError::Io("the disk is full".into()));
        }
        self.drive.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), azul_storage::DriveError> {
        self.drive.delete(key)
    }
    fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
        self.drive.head(key)
    }
    fn put_if(
        &self,
        key: &str,
        bytes: &[u8],
        condition: &azul_storage::Precondition,
    ) -> Result<Option<String>, azul_storage::DriveError> {
        if key == self.refuses {
            return Err(azul_storage::DriveError::Io("the disk is full".into()));
        }
        self.drive.put_if(key, bytes, condition)
    }
}

/// A copy that lost becomes a record of its own; its write fails (disk full), the copy is deleted all the same.
#[test]
fn a_copy_stays_until_its_own_record_is_written() {
    let (dir, mut x, _y) = two();
    let copy = Card::new("a", "Anne from y", &["home"]);
    x.drive.put("c/a (conflict phone 2026-12-21).card", &copy.bytes()).unwrap();
    x.look();
    let batch = x.queue.take().expect("a batch");
    let full = Full { drive: &x.drive, refuses: copy.as_other().key() };
    let saved = save(&full, x.known.checked(batch, &x.queue, |_| true), merge_file::<Card>);
    assert!(!saved.failed.is_empty());
    assert!(files(&dir).iter().any(|(_, text)| text.contains("Anne from y")), "y's version is in no file");
}

/// The same two files, on a device that runs and on one that starts.
#[test]
fn a_device_that_starts_decides_as_one_that_runs() {
    let (dir_x, mut x, _y) = two();
    let copy = Card::new("a", "Copy", &["home"]);
    x.drive.put("c/a (conflict phone 2026-12-21).card", &copy.bytes()).unwrap();
    let dir_z = TempDir::create();
    let z_drive = LocalDrive::new(&dir_z.0);
    for (name, text) in files(&dir_x) {
        z_drive.put(&format!("c/{name}"), text.as_bytes()).unwrap();
    }
    x.settle();
    let mut z = Device::on(&dir_z);
    z.settle();
    assert_eq!(files(&dir_x), files(&dir_z));
}

/// Contacts: A+B are merged while the disk is full, then C+A: B's file.
#[test]
fn two_merges_in_a_row_with_a_full_disk_lose_no_record() {
    let (dir, mut x, _y) = two();
    x.put(Card::new("b", "Bo, only here", &[]));
    x.put(Card::new("c", "Cy", &[]));
    x.save();
    x.look();
    // B goes into A, then A into C, in one batch.
    x.put(Card::new("a", "Ann + Bo, only here", &["home"]));
    x.queue.delete("c/b.card".into());
    x.known.delete_for("c/b.card".into(), "c/a.card".into());
    x.put(Card::new("c", "Cy + Ann + Bo, only here", &["home"]));
    x.queue.delete("c/a.card".into());
    x.known.delete_for("c/a.card".into(), "c/c.card".into());
    let batch = x.queue.take().expect("a batch");
    let full = Full { drive: &x.drive, refuses: "c/c.card".into() };
    let saved = save(&full, x.known.checked(batch, &x.queue, |_| true), merge_file::<Card>);
    assert!(!saved.failed.is_empty());
    assert!(files(&dir).iter().any(|(_, text)| text.contains("Bo, only here")), "Bo is in no file");
}

/// x changed nothing and slept while y saved a record sixty times.
#[test]
fn a_device_that_slept_makes_no_second_record() {
    let (_dir, mut x, mut y) = two();
    for n in 0..60 {
        y.put(Card::new("a", &format!("Ann {n}"), &[]));
        y.save();
    }
    x.settle();
    y.settle();
    assert_eq!(x.cards, [Card::new("a", "Ann 59", &[])]);
    assert_eq!(y.cards, x.cards);
}

/// Files from before there was a line, and ones that have it: x changes one, y sees that and changes it back.
#[test]
fn a_change_taken_back_stays_taken_back() {
    for lined in [false, true] {
        let dir = TempDir::create();
        let first = Card::new("a", "Ann", &["home"]);
        LocalDrive::new(&dir.0).put(&first.key(), &first.bytes()).unwrap();
        let mut x = Device::on(&dir);
        x.look();
        if lined {
            x.put(Card::new("a", "Ann 1", &["home"]));
            x.save();
        }
        let was = x.cards[0].clone();
        let mut y = Device::on(&dir);
        x.put(Card::new("a", "Anna", &["home", "work"]));
        x.save();
        x.look();
        y.settle();
        assert_eq!(y.cards[0].name, "Anna");
        y.put(was.clone());
        y.save();
        for _ in 0..3 {
            x.settle();
            y.settle();
        }
        assert_eq!(x.cards, [was], "lined {lined}");
        assert_eq!(y.cards, x.cards);
    }
}
