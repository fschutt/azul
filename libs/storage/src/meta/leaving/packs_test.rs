//! The packs of files in chunks over months: a round a day, as the app does it.

use std::sync::Arc;

use super::*;
use crate::{
    content::{
        own::OwnShelf,
        shared_test::{clean_with, is_there, newest_entry, noise, put_long_film, Computer, Lab, Out, Repo, DAY, MIB},
        NewFiles,
    },
    meta::reclaim::{reclaim, DeleteLicence},
    testing::TempDir,
    BatchPut, Drive,
};

/// A round of the objects and then one of the packs, on a computer that keeps the drive in order.
fn round_of(lab: &Lab, repo: &mut Repo) -> Option<PacksCleaned> {
    let options = ReclaimOptions::delete();
    reclaim(repo, &options, Ok(DeleteLicence::lab())).unwrap();
    let shelf = OwnShelf::new(lab.bucket(), lab.key.clone());
    let packs = Packs {
        shelf: &shelf,
        folder: None,
        key: &lab.key,
    };
    round(repo, &options, &packs).unwrap()
}

/// A round on each of these days. What they did together.
fn rounds(lab: &Lab, days: std::ops::RangeInclusive<u64>) -> PacksCleaned {
    let mut all = PacksCleaned::default();
    for day in days {
        lab.day(day);
        let Some(cleaned) = round_of(lab, &mut lab.repo("desktop")) else { continue };
        assert_eq!(cleaned.stopped, None, "day {day}");
        all.deleted += cleaned.deleted;
        all.deleted_bytes += cleaned.deleted_bytes;
        all.taken_out += cleaned.taken_out;
        all.written += cleaned.written;
    }
    all
}

fn ten(computer: &Computer, folder: &str, seed: u64) -> Vec<(String, Vec<u8>)> {
    let files: Vec<(String, Vec<u8>)> = (0..10).map(|nth| (format!("{folder}/{nth}.jpg"), noise(seed * 100 + nth, 100_000))).collect();
    let items: Vec<BatchPut<'_>> = files.iter().map(|(path, bytes)| BatchPut::new(path, bytes)).collect();
    assert!(computer.put_many(&items).iter().all(Result::is_ok));
    files
}

#[test]
fn a_drive_without_chunks_has_no_round_for_packs() {
    let lab = Lab::new();
    let laptop = lab.computer_with("laptop", NewFiles::Objects, None, lab.own_shelf());
    laptop.put("a.txt", b"a").unwrap();
    assert_eq!(round_of(&lab, &mut lab.repo("desktop")), None);
}

/// A film is deleted on day 1. For 90 days it can be brought back, then its packs are taken out, and 14 days later they are deleted.
#[test]
fn the_packs_of_a_deleted_film_go_after_ninety_days_and_two_weeks() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("kept.txt", b"kept").unwrap();
    laptop.put("film.mp4", &noise(1, 5 * MIB)).unwrap();
    let film: Vec<String> = lab.shop.stored().split_off(1);
    lab.day(1);
    laptop.delete("film.mp4").unwrap();

    let early = rounds(&lab, 1..=89);
    assert_eq!((early.taken_out, early.deleted), (0, 0), "{early:?}");
    let out = rounds(&lab, 90..=100);
    assert_eq!((out.taken_out, out.deleted), (film.len(), 0), "{out:?}");
    assert!(film.iter().all(|pack| is_there(&lab.shop, pack)), "they stay for two weeks");
    let gone = rounds(&lab, 101..=125);
    assert_eq!((gone.taken_out, gone.deleted), (0, film.len()), "{gone:?}");
    assert!(film.iter().all(|pack| !is_there(&lab.shop, pack)));
    assert_eq!(laptop.get("kept.txt").unwrap(), b"kept");
    assert_eq!(rounds(&lab, 126..=130), PacksCleaned::default(), "and that was all");
}

/// An older version of a file can be brought back for 90 days, with every chunk of it.
#[test]
fn an_older_version_keeps_its_packs() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("book.pdf", &noise(1, 2 * MIB)).unwrap();
    let old = laptop.entry("book.pdf").unwrap();
    lab.day(1);
    laptop.put("book.pdf", &noise(2, 2 * MIB)).unwrap();
    rounds(&lab, 1..=89);
    // Somebody brings the old version back on day 89.
    let change = crate::encrypted::IndexChange::Put {
        path: String::from("book.pdf"),
        entry: old,
        expect: crate::encrypted::Expect::Any,
    };
    laptop.index().apply(vec![change]).unwrap();
    assert_eq!(laptop.get("book.pdf").unwrap(), noise(1, 2 * MIB));
    // From now on the other one is the old version.
    rounds(&lab, 90..=170);
    assert_eq!(lab.shop.packs().len(), 2);
    rounds(&lab, 171..=205);
    assert_eq!(lab.shop.packs().len(), 1);
    assert_eq!(lab.computer("phone").get("book.pdf").unwrap(), noise(1, 2 * MIB));
}

/// Most photos of two folders are deleted. What is left of the two packs goes into a new one, and a laptop that slept meanwhile reads its photos all the same.
#[test]
fn half_empty_packs_are_put_together_and_a_sleeping_laptop_reads_on() {
    let lab = Lab::new();
    let dir = TempDir::new("packs-sleeping");
    let laptop = lab.computer_in("laptop", dir.path());
    let photos = [ten(&laptop, "may", 1), ten(&laptop, "june", 2)].concat();
    let sleeping = lab.computer("sleeping");
    sleeping.get(&photos[0].0).unwrap();
    lab.day(1);
    let kept: Vec<&(String, Vec<u8>)> = photos.iter().step_by(5).collect();
    for photo in &photos {
        if !kept.contains(&photo) {
            laptop.delete(&photo.0).unwrap();
        }
    }
    let done = rounds(&lab, 1..=130);
    assert_eq!((done.written, done.taken_out, done.deleted), (1, 2, 2), "{done:?}");
    assert_eq!(lab.shop.packs().len(), 1);
    for (path, bytes) in kept {
        assert_eq!(&sleeping.get(path).unwrap(), bytes, "{path}");
        assert_eq!(&laptop.get(path).unwrap(), bytes, "{path}");
    }
    // The laptop has notes about places that are gone. A file with the same bytes goes up again.
    laptop.put("again.jpg", &photos[1].1).unwrap();
    assert_eq!(lab.computer("phone").get("again.jpg").unwrap(), photos[1].1);
}

#[test]
fn a_round_that_somebody_has_put_off_takes_nothing_out() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("film.mp4", &noise(1, MIB)).unwrap();
    laptop.put("kept.txt", b"kept").unwrap();
    lab.day(1);
    laptop.delete("film.mp4").unwrap();
    rounds(&lab, 1..=85);
    let repo = lab.repo("desktop");
    super::super::keep(repo.store().bucket(), repo.store().sealer(), lab.now(), 30 * DAY).unwrap();
    lab.day(100);
    let packs = lab.shop.packs();
    let cleaned = round_of(&lab, &mut lab.repo("desktop")).unwrap();
    assert!(cleaned.stopped.is_some(), "{cleaned:?}");
    assert_eq!(lab.shop.packs(), packs);
    assert!(cleaned.line().contains("stopped"), "{}", cleaned.line());
}

/// Two copies of a drive in a synced folder were apart. One of them took a pack out on day 95, and the entry comes into the other one weeks later. Its number is
/// low, and it still counts from the day on which it came.
#[test]
fn an_entry_that_comes_late_counts_from_the_day_on_which_it_was_seen() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("kept.txt", b"kept").unwrap();
    laptop.put("film.mp4", &noise(1, MIB)).unwrap();
    let before = lab.repo("desktop").head().unwrap();
    laptop.delete("film.mp4").unwrap();
    let report = clean_with(&laptop, &*lab.own_shelf(), lab.now(), &Out(None), &["kept.txt"]);
    assert_eq!((report.taken_out, report.gone), (1, 0), "{report:?}");
    let at = newest_entry(&laptop);

    let repo = lab.repo("desktop");
    let root = repo.root().unwrap().unwrap();
    let index = opened_at(repo.objects(), &root, &*lab.own_shelf()).unwrap().index;
    let head = repo.head().unwrap();
    let now = lab.now();
    let seen = |days: u64, commit: &GitId| Seen {
        at: now - days * DAY,
        head: commit.to_hex(),
    };
    // The state in which it was out was seen 13 days ago, and then 14 days ago.
    for (days, known) in [(13, false), (14, true)] {
        let out = LongOut::new(repo.objects(), &index, &[seen(days, &head)], now).unwrap();
        assert_eq!(out.stored(at).is_ok(), known, "{days}");
    }
    // An older state was seen long ago, and the pack was still in use in it.
    let out = LongOut::new(repo.objects(), &index, &[seen(40, &before), seen(0, &head)], now).unwrap();
    assert!(out.stored(at).is_err());
    // No state was seen at all.
    assert!(LongOut::new(repo.objects(), &index, &[], now).unwrap().stored(at).is_err());
}

#[test]
fn a_round_deletes_nothing_while_another_computer_has_its_turn() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    laptop.put("a.txt", b"a").unwrap();
    let mut other = lab.repo("other");
    let guard = other.store_mut().acquire_lease(MAINTENANCE, LEASE_SECS).unwrap();
    let shelf = OwnShelf::new(lab.bucket(), lab.key.clone());
    let packs = Packs {
        shelf: &shelf,
        folder: None,
        key: &lab.key,
    };
    let cleaned = round(&mut lab.repo("desktop"), &ReclaimOptions::delete(), &packs).unwrap().unwrap();
    assert!(cleaned.stopped.is_some(), "{cleaned:?}");
    other.store_mut().release_lease(guard).unwrap();
}

#[test]
fn a_line_says_what_was_done() {
    let cleaned = PacksCleaned {
        deleted: 3,
        deleted_bytes: 12_000_000,
        taken_out: 2,
        written: 1,
        stopped: None,
    };
    assert_eq!(cleaned.line(), "packs: deleted 3, 12000000 bytes, 2 taken out, 1 written");
    assert_eq!(PacksCleaned::stopped("the clock is wrong").line(), "packs: deleted 0, 0 bytes, 0 taken out, 0 written, stopped: the clock is wrong");
}

/// The chunk list of a long film goes when no kept version needs it any more.
#[test]
fn the_list_of_a_long_film_goes_after_ninety_days() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let film = put_long_film(&laptop, "film.mp4");
    let lists = || lab.computer("phone").index().chunks().unwrap().lists().unwrap().len();
    lab.day(1);
    laptop.delete("film.mp4").unwrap();
    rounds(&lab, 1..=89);
    assert_eq!(lists(), 1, "it can still be brought back");
    rounds(&lab, 90..=100);
    assert_eq!(lists(), 0);
    assert!(film.len() > MIB);
    assert_eq!(laptop.get("0.bin").unwrap(), noise(0, 1_000), "its chunks are in other files, too");
}
