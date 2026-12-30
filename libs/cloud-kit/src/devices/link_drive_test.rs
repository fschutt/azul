use std::sync::atomic::{AtomicUsize, Ordering};

use azlin_client::NotDone;
use azlin_linkkit::{
    testing::{Storage, TurnedAround, PIECE},
    visit::{Asks, Heard, Question},
};
use azlin_seams::OsEntropy;
use azlin_wire::verbs::{Dropped, HowMuch, RequestUpload};
use azul_storage::{transfer, LocalDrive};

use super::*;
use crate::devices::{link_visit::Carries, Does};

/// The storage of the test in place of the connections. It counts the parts of files that were fetched.
struct Counts {
    storage: Storage,
    parts: Arc<AtomicUsize>,
}

impl Carries for Counts {
    fn ask(&mut self, question: &Question, hear: &mut dyn FnMut(Heard<'_>)) {
        if matches!(&question.asks, Asks::Read(asked) if asked.much != HowMuch::ToTheEnd) {
            self.parts.fetch_add(1, Ordering::SeqCst);
        }
        let answer = self.storage.answer(question);
        hear(Heard::read(&question.asks, &answer));
    }

    fn send(&mut self, ask: RequestUpload, _sealed: Vec<u8>) -> Result<Dropped, NotDone> {
        panic!("these visits send no file: {ask:?}")
    }
}

/// The files of a link that is open, and how many parts of files were fetched.
fn drive(files: &[(&str, &[u8])]) -> (LinkDrive, Arc<AtomicUsize>) {
    let parts = Arc::new(AtomicUsize::new(0));
    let ways = Counts {
        storage: Storage::new(files, None, None, PIECE, &mut OsEntropy),
        parts: Arc::clone(&parts),
    };
    let link = Storage::link("https://drive.example.org");
    let mut visit = LinkVisit::over(Box::new(ways), link, None, Arc::default());
    visit.go(Does::Look).unwrap();
    let visit = Arc::new(Mutex::new(visit));
    let early = LinkDrive::new(Arc::clone(&visit), Arc::new(TurnedAround));
    assert!(early.is_none(), "nobody has pressed Open");
    visit.lock().unwrap().go(Does::Open).unwrap();
    let drive = LinkDrive::new(visit, Arc::new(TurnedAround)).expect("the files are shown");
    (drive, parts)
}

fn film() -> Vec<u8> {
    (0..PIECE * 3 + 7).map(|n| (n % 251) as u8).collect()
}

#[test]
fn a_part_from_the_middle_is_the_part_of_the_file() {
    let film = film();
    let (drive, parts) = drive(&[("film.mp4", &film), ("empty.txt", b"")]);
    let cut = |from: usize, to: usize| {
        let range = ByteRange::new(from as u64, Some(to as u64));
        drive.get_range("film.mp4", range).unwrap()
    };
    // The two parts meet in the second piece, and it is fetched once.
    assert!(cut(0, PIECE + 9) == film[..=PIECE + 9]);
    assert!(cut(PIECE + 10, PIECE * 2 - 1) == film[PIECE + 10..PIECE * 2]);
    assert_eq!(parts.load(Ordering::SeqCst), 2);

    let last = ByteRange::new(film.len() as u64 - 3, None);
    assert!(drive.get_range("film.mp4", last).unwrap() == film[film.len() - 3..]);
    assert!(drive.get("film.mp4").unwrap() == film);
    assert_eq!(drive.get("empty.txt").unwrap(), b"");

    let behind = ByteRange::new(film.len() as u64, None);
    assert!(matches!(
        drive.get_range("film.mp4", behind),
        Err(DriveError::InvalidRange { .. })
    ));
    assert!(matches!(
        drive.get("other"),
        Err(DriveError::NotFound { .. })
    ));
}

#[test]
fn the_folders_of_a_link_are_listed_page_by_page() {
    let files: [(&str, &[u8]); 5] = [
        ("b.txt", b"1"),
        ("a/x.jpg", b"2"),
        ("a/y.jpg", b"3"),
        ("a-b.txt", b"4"),
        ("c/d/z.jpg", b"5"),
    ];
    let (drive, _) = drive(&files);
    let mut request = ListRequest::folder("").with_max_keys(2);
    let mut seen = Vec::new();
    loop {
        let page = drive.list(&request).unwrap();
        assert!(page.folders.len() + page.objects.len() <= 2);
        seen.extend(page.folders);
        seen.extend(page.objects.into_iter().map(|file| file.key));
        match page.next {
            Some(next) => {
                request = ListRequest::folder("")
                    .with_max_keys(2)
                    .with_continuation(next)
            }
            None => break,
        }
    }
    seen.sort();
    assert_eq!(seen, ["a-b.txt", "a/", "b.txt", "c/"]);

    let inside = drive.list(&ListRequest::folder("a/")).unwrap();
    let names: Vec<&str> = inside.objects.iter().map(ObjectInfo::name).collect();
    assert_eq!((names, inside.next), (vec!["x.jpg", "y.jpg"], None));
}

/// The way in which an app saves a file of a link.
#[test]
fn a_file_of_a_link_is_copied_into_a_folder_and_a_link_takes_none() {
    let film = film();
    let (drive, _) = drive(&[("holiday/film.mp4", &film)]);
    let folder = azul_storage::testing::TempDir::new("link-drive");
    let downloads = LocalDrive::without_manifest(folder.path());
    let copied = transfer::copy_object(
        &drive,
        "holiday/film.mp4",
        None,
        &downloads,
        "film.mp4",
        &mut |_| {},
    );
    assert_eq!(copied.unwrap(), film.len() as u64);
    assert!(std::fs::read(folder.path().join("film.mp4")).unwrap() == film);

    assert!(matches!(
        drive.put("a", b""),
        Err(DriveError::Denied { .. })
    ));
    let back = drive.delete("holiday/film.mp4");
    assert!(matches!(back, Err(DriveError::Denied { .. })));
}
