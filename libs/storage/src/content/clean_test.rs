use azlin_content::prune::Ended;

use super::*;
use crate::{
    content::{
        shared_test::{
            chunk_files, clean_on, clean_with, newest_entry, noise, offline, put_long_film,
            store_of, Account, Computer, Floor, Lab, Out, DAY, MIB, START,
        },
        NewFiles,
    },
    BatchPut, Drive,
};

fn in_account(lab: &Lab, name: &str, account: &Arc<Account>) -> Computer {
    lab.computer_with(name, NewFiles::Chunks, None, Arc::<Account>::clone(account))
}

/// Ten files of 100,000 bytes, which share a pack.
fn ten(computer: &Computer, folder: &str, seed: u64) -> Vec<(String, Vec<u8>)> {
    let files: Vec<(String, Vec<u8>)> = (0..10)
        .map(|nth| {
            (
                format!("{folder}/{nth}.jpg"),
                noise(seed * 100 + nth, 100_000),
            )
        })
        .collect();
    let items: Vec<BatchPut<'_>> = files
        .iter()
        .map(|(path, bytes)| BatchPut::new(path, bytes))
        .collect();
    assert!(computer.put_many(&items).iter().all(Result::is_ok));
    files
}

#[test]
fn the_packs_of_a_deleted_file_go_and_the_others_stay() {
    let lab = Lab::new();
    let account = Account::with_plan(100 * MIB);
    let laptop = in_account(&lab, "laptop", &account);
    laptop.put("kept.bin", &noise(1, 5 * MIB)).unwrap();
    let kept = account.packs();
    laptop.put("film.mp4", &noise(2, 9 * MIB)).unwrap();
    laptop.delete("film.mp4").unwrap();

    let report = clean_with(&laptop, &*account, lab.now(), &Out(None), &["kept.bin"]);
    assert_eq!(report.ended, Ended::Clean, "{report:?}");
    assert_eq!(account.packs(), kept);
    assert_eq!(account.needed(), kept);
    assert_eq!(
        in_account(&lab, "phone", &account).get("kept.bin").unwrap(),
        noise(1, 5 * MIB)
    );
    // A second one has nothing to do and writes no entry.
    let report = clean_with(&laptop, &*account, lab.now(), &Out(None), &["kept.bin"]);
    assert_eq!(
        (report.entries, report.gone, report.written),
        (0, 0, 0),
        "{report:?}"
    );
}

#[test]
fn half_empty_packs_are_put_together() {
    let lab = Lab::new();
    let account = Account::with_plan(100 * MIB);
    let laptop = in_account(&lab, "laptop", &account);
    let (may, june) = (ten(&laptop, "may", 1), ten(&laptop, "june", 2));
    let before = account.packs();
    assert_eq!(before.len(), 2);
    let kept: Vec<&(String, Vec<u8>)> = may.iter().take(2).chain(june.iter().take(3)).collect();
    let paths: Vec<&str> = kept.iter().map(|(path, _)| path.as_str()).collect();
    for (path, _) in may.iter().skip(2).chain(june.iter().skip(3)) {
        laptop.delete(path).unwrap();
    }
    // A phone that has looked at the drive before and hears nothing of the cleaning.
    let phone = in_account(&lab, "phone", &account);
    phone.get(paths[0]).unwrap();

    let report = clean_with(&laptop, &*account, lab.now(), &Out(None), &paths);
    assert_eq!(
        (report.written, report.taken_out, report.gone),
        (1, 2, 2),
        "{report:?}"
    );
    let after = account.packs();
    assert_eq!(after.len(), 1);
    assert!(after.is_disjoint(&before));
    for (path, bytes) in kept {
        assert_eq!(&phone.get(path).unwrap(), bytes, "{path}");
        assert_eq!(
            &in_account(&lab, "tablet", &account).get(path).unwrap(),
            bytes,
            "{path}"
        );
    }
}

/// An account of 24 MiB is full. Deleted films give their room back at once, and what is left of half-empty packs goes into a new one only after that, when
/// there is room for it.
#[test]
fn a_full_account_gets_room_again() {
    let lab = Lab::new();
    let account = Account::with_plan(24 * MIB);
    let laptop = in_account(&lab, "laptop", &account);
    let may = ten(&laptop, "may", 1);
    let june = ten(&laptop, "june", 2);
    let mut films = 0;
    let why = loop {
        match laptop.put(
            &format!("films/{films}.mp4"),
            &noise(1_000 + films, 4 * MIB),
        ) {
            Ok(()) => films += 1,
            Err(why) => break why,
        }
        assert!(films < 10, "the account does not get full");
    };
    assert!(crate::content::is_full(&why), "{why}");
    assert!(films >= 2, "{films} films went in");
    let full = account.used();

    // A person removes the films and most of the photos, and the days in which they could come back are over.
    for film in 0..films {
        laptop.delete(&format!("films/{film}.mp4")).unwrap();
    }
    let mut paths = Vec::new();
    for (nth, (path, _)) in may.iter().chain(&june).enumerate() {
        if nth % 5 == 0 {
            paths.push(path.as_str());
        } else {
            laptop.delete(path).unwrap();
        }
    }
    // A pack of the film that did not go in is still there, and it goes when it is two weeks old.
    lab.day(15);
    let report = clean_with(&laptop, &*account, lab.now(), &Out(None), &paths);
    assert_eq!(report.ended, Ended::Clean, "{report:?}");
    assert_eq!(report.written, 1, "{report:?}");
    assert!(
        account.used() < 2 * MIB as u64,
        "{} of {full} are left",
        account.used()
    );
    laptop
        .put("films/new.mp4", &noise(5_000, 12 * MIB))
        .unwrap();
    for (path, bytes) in may
        .iter()
        .chain(&june)
        .filter(|(path, _)| paths.contains(&path.as_str()))
    {
        assert_eq!(&laptop.get(path).unwrap(), bytes, "{path}");
    }
}

/// Every pack of a full account is half empty, and there is no room for a new one beside them. The one that is free for this case takes the first.
#[test]
fn a_full_account_with_only_half_empty_packs_gets_room_again() {
    let lab = Lab::new();
    let account = Account::with_plan(12 * MIB);
    let laptop = in_account(&lab, "laptop", &account);
    let mut files = Vec::new();
    let mut nth = 0;
    loop {
        let items: Vec<(String, Vec<u8>)> = (0..30)
            .map(|part| {
                (
                    format!("{nth}/{part}.jpg"),
                    noise(nth * 1_000 + part + 7, 100_000),
                )
            })
            .collect();
        let puts: Vec<BatchPut<'_>> = items
            .iter()
            .map(|(path, bytes)| BatchPut::new(path, bytes))
            .collect();
        if laptop.put_many(&puts).iter().any(Result::is_err) {
            break;
        }
        files.push(items);
        nth += 1;
        assert!(nth < 10, "the account does not get full");
    }
    let before = account.used();
    let mut kept: Vec<&(String, Vec<u8>)> = Vec::new();
    for items in &files {
        for (part, item) in items.iter().enumerate() {
            if part % 4 == 0 {
                kept.push(item);
            } else {
                laptop.delete(&item.0).unwrap();
            }
        }
    }
    let paths: Vec<&str> = kept.iter().map(|(path, _)| path.as_str()).collect();
    let report = clean_with(&laptop, &*account, lab.now(), &Out(None), &paths);
    assert!(
        account.used() * 2 < before,
        "{} of {before}: {report:?}",
        account.used()
    );
    for (path, bytes) in kept {
        assert_eq!(&laptop.get(path).unwrap(), bytes, "{path}");
    }
}

/// In a bucket of one's own nobody looks at an order to delete, so a pack stays until it was out for two weeks.
#[test]
fn a_pack_in_a_bucket_stays_for_two_weeks() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let shelf = lab.own_shelf();
    laptop.put("kept.txt", b"kept").unwrap();
    laptop.put("film.mp4", &noise(1, 2 * MIB)).unwrap();
    let film = lab.shop.packs();
    laptop.delete("film.mp4").unwrap();

    let report = clean_with(&laptop, &*shelf, lab.now(), &Out(None), &["kept.txt"]);
    assert_eq!((report.taken_out, report.gone), (1, 0), "{report:?}");
    assert_eq!(lab.shop.packs(), film);
    for (out, gone) in [(Out(None), 0), (Out(Some(START)), 0)] {
        lab.day(13);
        assert_eq!(
            clean_with(&laptop, &*shelf, lab.now(), &out, &["kept.txt"]).gone,
            gone
        );
    }
    lab.day(14);
    let report = clean_with(
        &laptop,
        &*shelf,
        lab.now(),
        &Out(Some(START)),
        &["kept.txt"],
    );
    assert_eq!(report.gone, 1, "{report:?}");
    assert_eq!(lab.shop.packs().len(), 1);
    assert_eq!(laptop.get("kept.txt").unwrap(), b"kept");
}

#[test]
fn what_a_broken_upload_has_left_goes_after_two_weeks() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let shelf = lab.own_shelf();
    laptop.put("kept.txt", b"kept").unwrap();
    lab.shop
        .set_door(|before| if before < 2 { Ok(()) } else { Err(offline()) });
    laptop.put("film.mp4", &noise(1, 14 * MIB)).unwrap_err();
    lab.shop.open_door();
    assert_eq!(lab.shop.packs().len(), 2);
    lab.day(13);
    clean_with(&laptop, &*shelf, lab.now(), &Out(None), &["kept.txt"]);
    assert_eq!(lab.shop.packs().len(), 2, "the upload may still go on");
    lab.day(15);
    clean_with(&laptop, &*shelf, lab.now(), &Out(None), &["kept.txt"]);
    lab.day(15 + 14);
    clean_with(
        &laptop,
        &*shelf,
        lab.now(),
        &Out(Some(START + 15 * DAY)),
        &["kept.txt"],
    );
    assert_eq!(lab.shop.packs().len(), 1);
    assert_eq!(laptop.get("kept.txt").unwrap(), b"kept");
}

/// While the cleaning looks, another computer writes a file with the same chunks as a deleted one. The cleaning steps back.
#[test]
fn a_cleaning_gives_way_to_a_new_file() {
    let lab = Lab::new();
    let account = Account::with_plan(100 * MIB);
    let laptop = in_account(&lab, "laptop", &account);
    let film = noise(1, 3 * MIB);
    laptop.put("kept.txt", b"kept").unwrap();
    laptop.put("film.mp4", &film).unwrap();
    laptop.delete("film.mp4").unwrap();
    let phone = in_account(&lab, "phone", &account);
    let again = film.clone();
    let mut floor = Floor {
        computer: &laptop,
        go: Go::On,
        first: Some(Box::new(move || {
            phone.put("film again.mp4", &again).unwrap()
        })),
    };
    let Cleaned::Done(report) =
        clean_on(&mut floor, &*account, lab.now(), &Out(None), &["kept.txt"]).unwrap()
    else {
        panic!("it was not stopped");
    };
    assert_eq!(report.ended, Ended::NotPublished, "{report:?}");
    assert_eq!((report.gone, report.taken_out), (0, 0), "{report:?}");
    assert_eq!(
        in_account(&lab, "tablet", &account)
            .get("film again.mp4")
            .unwrap(),
        film
    );
    // The next one begins at the new state.
    let report = clean_with(
        &laptop,
        &*account,
        lab.now(),
        &Out(None),
        &["kept.txt", "film again.mp4"],
    );
    assert_eq!(report.ended, Ended::Clean, "{report:?}");
    assert_eq!(laptop.get("film again.mp4").unwrap(), film);
}

#[test]
fn a_cleaning_that_is_told_to_stop_deletes_nothing() {
    let lab = Lab::new();
    let account = Account::with_plan(100 * MIB);
    let laptop = in_account(&lab, "laptop", &account);
    laptop.put("kept.txt", b"kept").unwrap();
    laptop.put("film.mp4", &noise(1, 3 * MIB)).unwrap();
    laptop.delete("film.mp4").unwrap();
    let before = account.packs();
    let mut floor = Floor {
        computer: &laptop,
        go: Go::Stop,
        first: None,
    };
    let cleaned = clean_on(&mut floor, &*account, lab.now(), &Out(None), &["kept.txt"]).unwrap();
    assert!(matches!(cleaned, Cleaned::Stopped), "{cleaned:?}");
    assert_eq!(account.packs(), before);
    let report = clean_with(&laptop, &*account, lab.now(), &Out(None), &["kept.txt"]);
    assert_eq!(
        report.gone, 1,
        "the pack is out already, and now it goes: {report:?}"
    );
}

/// The list of the files came out empty, or it lacks a file. Then no pack goes.
#[test]
fn files_that_were_not_read_end_the_cleaning() {
    let lab = Lab::new();
    let account = Account::with_plan(100 * MIB);
    let laptop = in_account(&lab, "laptop", &account);
    laptop.put("a.bin", &noise(1, 200_000)).unwrap();
    let opened = store_of(&laptop).opened(places::Look::Fresh).unwrap();
    let space = opened.keys.space();
    let head = newest_entry(&laptop);
    let none: [Result<azlin_content::prune::Needs, DriveError>; 0] = [];
    let round = Round {
        shelf: &*account,
        live: LiveChunks::of(space, head, none).unwrap(),
        now: UnixTime::from_secs(lab.now()),
        stamps: &Out(None),
        held: BTreeSet::new(),
        trusted: &Trusted::new(space),
        lists: Vec::new(),
    };
    let mut floor = Floor {
        computer: &laptop,
        go: Go::On,
        first: None,
    };
    let cleaned = clean(opened, round, &mut floor).unwrap();
    assert!(
        matches!(cleaned, Cleaned::NotBegun(NoCleaning::NoFiles)),
        "{cleaned:?}"
    );
    assert_eq!(account.packs().len(), 1);
}

#[test]
fn a_drive_whose_last_file_went_keeps_no_pack() {
    let lab = Lab::new();
    let account = Account::with_plan(100 * MIB);
    let laptop = in_account(&lab, "laptop", &account);
    laptop.put("a.bin", &noise(1, 200_000)).unwrap();
    laptop.delete("a.bin").unwrap();
    let report = clean_with(&laptop, &*account, lab.now(), &Out(None), &[]);
    assert_eq!(report.gone, 1, "{report:?}");
    assert!(account.packs().is_empty());
    assert_eq!(account.used(), 0);
    laptop.put("b.txt", b"and it goes on").unwrap();
    assert_eq!(
        in_account(&lab, "phone", &account).get("b.txt").unwrap(),
        b"and it goes on"
    );
}

/// A key change came between two packs: the new pack that a cleaning writes is sealed with the new key, and the note that has it goes into the same entry.
#[test]
fn a_cleaning_after_a_key_change_writes_the_new_key_down() {
    let lab = Lab::new();
    let laptop = lab.computer("laptop");
    let may = ten(&laptop, "may", 1);
    let before = chunk_files(&laptop).remove(KEYS).unwrap();
    for (path, _) in may.iter().skip(2) {
        laptop.delete(path).unwrap();
    }
    let new = crate::crypto::DriveKey::from_bytes([9; 32]);
    let shelf = crate::content::own::OwnShelf::new(lab.bucket(), new);
    let paths = [may[0].0.as_str(), may[1].0.as_str()];
    let june = ten(&laptop, "june", 2);
    for (path, _) in june.iter().skip(1) {
        laptop.delete(path).unwrap();
    }
    let paths = [paths[0], paths[1], june[0].0.as_str()];
    let report = clean_with(&laptop, &shelf, lab.now(), &Out(None), &paths);
    assert_eq!(report.written, 1, "{report:?}");
    let after = chunk_files(&laptop).remove(KEYS).unwrap();
    assert_ne!(after, before);
    let keys = shelf.keys(Some(&after)).unwrap();
    assert!(keys.are_for_the_same_chunks(&lab.own_shelf().keys(Some(&before)).unwrap()));
    assert_eq!(lab.computer("phone").get(paths[0]).unwrap(), may[0].1);
}

#[test]
fn the_list_of_a_long_film_stays_as_long_as_the_film() {
    let lab = Lab::new();
    let account = Account::with_plan(100 * MIB);
    let laptop = in_account(&lab, "laptop", &account);
    let film = put_long_film(&laptop, "film.mp4");
    let lists = || laptop.index().chunks().unwrap().lists().unwrap().len();
    clean_with(&laptop, &*account, lab.now(), &Out(None), &["film.mp4"]);
    assert_eq!(lists(), 1);
    assert!(in_account(&lab, "phone", &account).get("film.mp4").unwrap() == film);
    laptop.delete("film.mp4").unwrap();
    clean_with(
        &laptop,
        &*account,
        lab.now(),
        &Out(None),
        &["0.bin", "1.bin", "2.bin"],
    );
    assert_eq!(lists(), 0);
    assert_eq!(laptop.get("1.bin").unwrap(), noise(1, 1_001));
}
