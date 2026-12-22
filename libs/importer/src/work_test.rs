use azul_appkit::job::Board;

use super::*;
use crate::testing::{borrowed, takeout, Bed};

/// The folder the extension wrote in its own test (apps/drain-extension/test/run.mjs, 21 December 2026): what the one writes the other reads.
fn extension_run(bed: &Bed) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/drain-run");
    let to = bed.path("downloads/Drain/icloud-notes/20261221-213846");
    std::fs::create_dir_all(to.join("files")).unwrap();
    for name in ["drain.json", "n-001.note.json", "n-002.note.json", "n-003.note.json", "n-004.note.json", "n-005.note.json", "n-006.note.json", "files/n-006-1.png", "files/n-006-2.png", "files/n-006-3.png"] {
        std::fs::copy(from.join(name), to.join(name)).unwrap();
    }
    bed.path("downloads")
}

#[test]
fn what_the_extension_saved_is_found_imported_and_undone() {
    let bed = Bed::new("work");
    let downloads = extension_run(&bed);
    let look_now = || look(&bed.places, "notes", Some(&downloads));
    let (dir, runs) = look_now().drain.unwrap();
    assert_eq!(runs, 1);
    let token = Token::free();
    let ready = read(&[dir], &[Kind::Notes], &bed.places, &Words::default(), &token).unwrap();
    assert_eq!(ready.plan.count(Kind::Notes).new, 6);
    let left: Vec<String> = ready.plan.left.iter().map(|l| l.what.clone()).collect();
    assert!(left.iter().any(|w| w == "iCloud Notes: Geheim"), "the locked note is named: {left:?}");
    assert!(left.iter().any(|w| w == "Bilder: far.png"), "the picture of another site is named: {left:?}");
    let done = import(ready, &bed.places, "notes", false, &token).unwrap();
    assert_eq!(done.outcome.total(), 6);
    let files = bed.files("data");
    assert_eq!(files.iter().filter(|f| f.ends_with(".md")).count(), 6);
    let assets: Vec<Vec<u8>> = files.iter().filter(|f| f.contains("/assets/")).map(|f| std::fs::read(bed.path("data").join(f)).unwrap()).collect();
    assert!(assets.contains(&b"FROM SITE".to_vec()) && assets.contains(&b"IN MEMORY".to_vec()), "{assets:?}");
    assert!(files.iter().any(|f| f.starts_with("notes/iCloud Notes/Projekte/2026/")), "{files:?}");
    let trip = files.iter().find(|f| f.starts_with("notes/iCloud Notes/Projekte/2026/") && f.ends_with(".md")).unwrap();
    let text = bed.text("data", trip);
    assert!(text.contains("title: \"Reise\"") && text.contains("Zug 08:12 \\& Hotel") && text.contains("created: 2026-01-05T07:00:00Z"), "{text}");
    keep_report(&bed.places, "notes", &done.outcome.run.id, "report");
    let past = look_now().runs;
    assert_eq!((past.len(), past[0].items, past[0].services.clone()), (1, 6, vec!["iCloud Notes".to_string()]));
    undo(&bed.places, "notes", &past[0].id, &token).unwrap();
    assert_eq!(bed.files("data"), Vec::<String>::new());
}

#[test]
fn a_test_run_and_the_full_run_together_give_each_note_once() {
    let bed = Bed::new("two-runs");
    let downloads = extension_run(&bed);
    let first = downloads.join("Drain/icloud-notes/20261221-213842");
    std::fs::create_dir_all(&first).unwrap();
    for name in ["n-001.note.json", "n-002.note.json", "n-003.note.json"] {
        std::fs::copy(downloads.join("Drain/icloud-notes/20261221-213846").join(name), first.join(name)).unwrap();
    }
    let ready = read(&[downloads.join("Drain")], &[Kind::Notes], &bed.places, &Words::default(), &Token::free()).unwrap();
    assert_eq!(ready.plan.count(Kind::Notes).total(), 6);
    assert!(ready.plan.left.iter().any(|l| l.why == crate::model::Why::TwiceInExport && l.count == 3), "{:?}", ready.plan.left);
}

#[test]
fn a_stop_while_reading_is_a_stop_and_a_stop_while_writing_keeps_its_result() {
    let bed = Bed::new("work-stop");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let board = Board::default();
    let (id, token) = board.start("kit-job-opening", "t.zip", None);
    board.cancel(id);
    assert!(matches!(read(&[zip.clone()], &[Kind::Notes], &bed.places, &Words::default(), &token), Err(Failure::Stopped(_))));
    let ready = read(&[zip], &[Kind::Notes], &bed.places, &Words::default(), &Token::free()).unwrap();
    let done = import(ready, &bed.places, "notes", false, &token).unwrap();
    assert_eq!(done.outcome.run.ended, Ended::Stopped);
}

#[test]
fn a_downloads_folder_without_the_extension_offers_nothing() {
    let bed = Bed::new("no-drain");
    assert_eq!(look(&bed.places, "notes", Some(&bed.path("downloads"))), Look::default());
    std::fs::create_dir_all(bed.path("downloads/Drain/icloud-notes/empty")).unwrap();
    assert_eq!(look(&bed.places, "notes", Some(&bed.path("downloads"))).drain, None);
    assert_eq!(look(&bed.places, "notes", None).drain, None);
}

/// More notes than AzNotes holds, and tens of thousands of photo files: the limit is said, and the time grows with the number of files, not with
/// its square (a square of 60,000 would take hours here, so the bound is generous).
#[test]
fn a_huge_export_is_read_in_time_and_says_what_is_over_the_limit() {
    let bed = Bed::new("huge");
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for n in 0..20_050u64 {
        let note = format!(r#"{{"isTrashed":false,"isPinned":false,"textContent":"note {n}","title":"T{n}","createdTimestampUsec":{},"userEditedTimestampUsec":1766000000000000}}"#, 1_765_000_000_000_000 + n);
        files.push((format!("Takeout/Keep/{n}.json"), note.into_bytes()));
    }
    for n in 0..20_000 {
        files.push((format!("Takeout/Google Photos/Photos from 2023/IMG_{n}.jpg"), format!("picture {n}").into_bytes()));
        files.push((format!("Takeout/Google Photos/Photos from 2023/IMG_{n}.jpg.supplemental-metadata.json"), br#"{"title":"x","photoTakenTime":{"timestamp":"1700000000"}}"#.to_vec()));
    }
    let borrowed: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let zip = bed.zip("huge.zip", &borrowed);
    let began = std::time::Instant::now();
    let ready = read(&[zip], &[Kind::Notes, Kind::Pictures], &bed.places, &Words::default(), &Token::free()).unwrap();
    let took = began.elapsed();
    println!("60,050 entries read and compared in {took:?}");
    assert_eq!(ready.plan.count(Kind::Notes).new, crate::limits::MAX_NOTES);
    assert_eq!(ready.plan.count(Kind::Pictures).new, 20_000);
    assert!(ready.plan.left.contains(&crate::model::Left::many("AzNotes", crate::model::Why::TooMany { limit: 20_000 }, 50)), "{:?}", ready.plan.left);
    assert!(took.as_secs() < 120, "{took:?}");
}
