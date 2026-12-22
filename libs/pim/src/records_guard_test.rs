//! Events and contacts when a write fails, a device slept for weeks or nobody has the common version: the cases of the
//! review of 22 December.

use azul_storage::{Drive, LocalDrive};

use super::records_test::{Card, Device};
use super::*;
use crate::{
    lineage,
    shared_files::{rough::Rough, save},
    testing::TempDir,
};

const FILE: &str = "c/a.card";
const COPY: &str = "c/a (conflicted copy 1).card";

fn two() -> (TempDir, Device, Device) {
    let dir = TempDir::create();
    let mut x = Device::on(&dir);
    x.put(Card::new("a", "Ann", &["home", "work"]));
    x.save();
    x.look();
    let y = Device::on(&dir);
    (dir, x, y)
}

fn save_on(d: &mut Device, drive: &dyn Drive) -> News {
    d.queue.retry();
    let Some(batch) = d.queue.take() else {
        return News::default();
    };
    let saved = save(drive, d.known.checked(batch, &d.queue, |_| true), merge_file::<Card>);
    d.queue.finish(saved.failed.clone());
    let changes = d.known.landed(&saved, kind::<Card>);
    apply(&mut d.cards, &mut d.queue, &mut d.known, &changes)
}

fn all(d: &Device) -> String {
    let keys = azul_storage::ops::list_all(&d.drive, "c/").unwrap();
    keys.into_iter().map(|o| format!("{}: {}\n", o.key, String::from_utf8_lossy(&d.drive.get(&o.key).unwrap()).replace('\n', " "))).collect()
}

/// A copy with another name: it becomes a record of its own. That record's file fails, the file that names the copy
/// is written. The app is closed (it says that one change is not written). Its next start, or another device, must not
/// delete the copy.
#[test]
fn the_copy_goes_only_when_its_record_is_there() {
    let (dir, mut x, _y) = two();
    let was = lineage::version_of(&x.drive.get(FILE).unwrap());
    x.put(Card::new("a", "Anna of x", &["home", "work"]));
    x.save();
    let theirs = Card::new("a", "Ann-Marie of y", &["home", "work"]);
    x.drive.put(COPY, &lineage::made_from(&theirs.bytes(), &was.line)).unwrap();
    x.look();
    let other = x.cards.iter().find(|c| c.name.contains("Marie")).expect("a record of its own").key();
    let rough = Rough::new(LocalDrive::new(&dir.0), 1);
    rough.state.lock().unwrap().stuck.push(other);
    for _ in 0..3 {
        save_on(&mut x, &rough);
        x.look();
    }
    assert!(all(&x).contains("Ann-Marie of y"), "with the window open: {}", all(&x));
    drop(x);
    let mut z = Device::on(&dir);
    z.settle();
    assert!(all(&z).contains("Ann-Marie of y"), "after the next start: {}", all(&z));
}

/// A start, a copy, no common version: a tag that was taken away is back. The window has to say so.
#[test]
fn what_comes_back_after_a_start_is_told() {
    let (dir, mut x, _y) = two();
    let was = lineage::version_of(&x.drive.get(FILE).unwrap());
    x.put(Card::new("a", "Ann", &["home", "work", "new on x"]));
    x.save();
    let theirs = Card::new("a", "Ann", &["home"]);
    x.drive.put(COPY, &lineage::made_from(&theirs.bytes(), &was.line)).unwrap();
    let mut z = Device::in_window(&dir, 1);
    z.known = Known::new();
    (z.cards, z.queue) = (Vec::new(), WriteQueue::new());
    let mut told = z.look().unsure;
    told.extend(z.save().unsure);
    let tags = z.cards[0].tags.clone();
    assert!(!tags.contains(&"work".to_string()) || !told.is_empty(), "back again {tags:?}, and nothing is said: {}", all(&z));
}

/// The sleeping computer, with a contact or an event.
#[test]
fn a_device_that_slept_through_many_runs_undoes_nothing() {
    let mut ends = Vec::new();
    for starts in [10, 15, 16, 17, 20] {
        let (dir, mut x, mut y) = two();
        y.put(Card::new("a", "Ann", &["home"]));
        y.save();
        for n in 0..starts {
            let mut z = Device::on(&dir);
            for part in 0..2 {
                z.put(Card::new("a", "Ann", &["home", &format!("tag {n} {part}")]));
                z.save();
            }
        }
        let news = x.look();
        x.settle();
        ends.push((starts, x.cards.len(), x.cards[0].tags.contains(&"work".to_string()), news.unsure.len()));
    }
    assert!(ends.iter().all(|e| !e.2), "(starts, records, the tag is back, told) {ends:?}");
}

/// As the one before with records: a copy is merged in the window, the save fails, the record is deleted, and comes back as
/// another device's version.
#[test]
fn a_copy_named_by_a_window_that_forgot_it() {
    let (dir, mut x, _y) = two();
    let was = lineage::version_of(&x.drive.get(FILE).unwrap());
    let copy = Card::new("a", "Ann", &["home", "work", "typed on z"]);
    let from_y = Card::new("a", "Ann", &["home", "work", "from y"]);
    x.drive.put(COPY, &lineage::made_from(&copy.bytes(), &was.line)).unwrap();
    x.look();
    let rough = Rough::new(LocalDrive::new(&dir.0), 1);
    rough.state.lock().unwrap().stuck.push(FILE.into());
    save_on(&mut x, &rough);
    // delete_selected
    x.cards.clear();
    for key in x.known.held_copies(FILE).into_iter().chain([FILE.to_string()]) {
        x.queue.delete(key);
    }
    x.drive.put(FILE, &lineage::made_from(&from_y.bytes(), &was.line)).unwrap();
    x.save();
    x.settle();
    let mut card = x.cards.iter().find(|c| c.id == "a").expect("it is back").clone();
    card.tags.push("later".into());
    x.put(card);
    x.settle();
    assert!(all(&x).contains("typed on z"), "{}", all(&x));
}

/// Two copies in one look, the second made from the first.
#[test]
fn two_copies_at_once_one_made_from_the_other() {
    let (_dir, mut x, _y) = two();
    let was = lineage::version_of(&x.drive.get(FILE).unwrap());
    x.put(Card::new("a", "Anna", &["home", "work"]));
    x.save();
    let one = lineage::made_from(&Card::new("a", "Ann", &["home", "work", "wrong"]).bytes(), &was.line);
    let two = lineage::made_from(&Card::new("a", "Ann", &["home", "work"]).bytes(), &lineage::version_of(&one).line);
    x.drive.put("c/a (conflicted copy 1).card", &one).unwrap();
    x.drive.put("c/a (conflicted copy 2).card", &two).unwrap();
    let told = x.look().unsure;
    x.settle();
    assert!(!x.cards[0].tags.contains(&"wrong".to_string()) || !told.is_empty(), "{:?}", x.cards);
}

/// As the one before: y adds a number, x has it and adds another one, y takes the first away again. z never saw the version
/// both were made from.
#[test]
fn a_common_version_that_nobody_here_saw() {
    let (_dir, mut z, _y) = two();
    let zero = lineage::version_of(&z.drive.get(FILE).unwrap());
    let v2 = lineage::made_from(&Card::new("a", "Ann", &["home", "work", "wrong number"]).bytes(), &zero.line);
    let v2_line = lineage::version_of(&v2).line;
    let x = lineage::made_from(&Card::new("a", "Ann", &["home", "work", "wrong number", "from x"]).bytes(), &v2_line);
    let y = lineage::made_from(&Card::new("a", "Ann", &["home", "work"]).bytes(), &v2_line);
    z.drive.put(FILE, &x).unwrap();
    z.drive.put(COPY, &y).unwrap();
    let told = z.look().unsure;
    z.settle();
    assert_eq!(z.cards.len(), 1);
    assert!(!z.cards[0].tags.contains(&"wrong number".to_string()) || !told.is_empty(), "back again, and nothing is said: {:?}", z.cards);
}

/// x added a tag and takes it back while y's version comes, and what the two make is y's text to the letter. The file
/// has to say that x's edits are in it: x's version with the tag is there as the tool's copy.
#[test]
fn edits_that_make_the_text_that_is_there_are_named() {
    for look_first in [false, true] {
        let (dir, mut x, _y) = two();
        let first = lineage::version_of(&x.drive.get(FILE).unwrap());
        x.put(Card::new("a", "Ann", &["home", "work", "wrong"]));
        x.save();
        let from_x = x.drive.get(FILE).unwrap();
        x.put(Card::new("a", "Ann", &["home", "work"]));
        let from_y = lineage::made_from(&Card::new("a", "Ann", &["home"]).bytes(), &first.line);
        x.drive.put(FILE, &from_y).unwrap();
        if look_first {
            x.look();
        }
        x.save();
        x.drive.put(COPY, &from_x).unwrap();
        let mut z = Device::on(&dir);
        z.settle();
        assert_eq!(z.cards.len(), 1);
        assert_eq!(z.cards[0].tags, ["home"], "look first {look_first}: {}", all(&z));
    }
}

/// A device that slept has an edit that never came through: the tool put a much later version in its place, whose line
/// has forgotten the start of it all, and brings the edit as a copy a little later.
#[test]
fn an_edit_beside_a_line_that_was_cut_is_merged() {
    for look_first in [false, true] {
        let (dir, mut x, mut y) = two();
        let there = x.drive.get(FILE).unwrap();
        x.put(Card::new("a", "Ann", &["home", "work", "typed on x"]));
        x.save();
        let from_x = x.drive.get(FILE).unwrap();
        x.drive.put(FILE, &there).unwrap();
        y.look();
        for n in 0..40 {
            let mut z = Device::on(&dir);
            for part in 0..2 {
                z.put(Card::new("a", "Ann", &["home", "work", &format!("tag {n} {part}")]));
                z.save();
            }
        }
        if look_first {
            x.look();
        } else {
            x.put(Card::new("a", "Ann", &["home", "work", "typed on x", "later"]));
        }
        x.save();
        x.drive.put(COPY, &from_x).unwrap();
        x.settle();
        assert!(all(&x).contains("typed on x"), "look first {look_first}: {}", all(&x));
        assert!(x.cards.iter().any(|c| c.tags.contains(&"typed on x".to_string())), "{:?}", x.cards);
    }
}

/// x merged a copy and nothing of that is written yet; by hand x takes away what the copy brought, and the text is the
/// one of the file again. That is an edit all the same: the copy does not bring it back on z.
#[test]
fn what_a_merge_brought_and_a_person_took_away_does_not_come_back() {
    let (dir, mut x, _y) = two();
    let first = lineage::version_of(&x.drive.get(FILE).unwrap());
    let copy = lineage::made_from(&Card::new("a", "Ann", &["home", "work", "from y"]).bytes(), &first.line);
    let other = lineage::made_from(&Card::new("a", "Ann", &["home", "work", "from y", "z"]).bytes(), &lineage::version_of(&copy).line);
    x.drive.put(COPY, &copy).unwrap();
    x.look();
    assert!(x.cards[0].tags.contains(&"from y".to_string()));
    x.put(Card::new("a", "Ann", &["home", "work"]));
    x.save();
    // z has merged the copy too, and written that.
    x.drive.put("c/a (conflicted copy 2).card", &other).unwrap();
    let mut z = Device::on(&dir);
    let told = z.look().unsure;
    z.settle();
    let tags = &z.cards[0].tags;
    assert!(tags.contains(&"z".to_string()), "{tags:?}");
    assert!(!tags.contains(&"from y".to_string()) || !told.is_empty(), "back without a word: {}", all(&z));
}
