//! A note's file that changed on the drive since the app read it: the save keeps that text as a version.

use azul_storage::LocalDrive;

use super::*;

/// A folder of its own under the system's temp folder, removed at the end.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("aznotes-conflict-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp folder");
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const KEY: &str = "notes/Work/a.md";

fn save(base: &str, text: &str) -> Job {
    Job::Save(SaveJob {
        id: "a".to_string(),
        key: KEY.to_string(),
        text: text.to_string(),
        base: base.to_string(),
        generation: 1,
        old_key: None,
        move_assets: None,
        version: None,
    })
}

fn versions(drive: &LocalDrive) -> Vec<Version> {
    match run_job(drive, Job::History { id: "a".to_string() }) {
        Outcome::History { versions, .. } => versions,
        other => panic!("a history answers History: {other:?}"),
    }
}

#[test]
fn a_text_written_elsewhere_is_a_version_before_it_is_written_over() {
    let temp = Temp::new("other");
    let drive = LocalDrive::new(&temp.0);
    let first = run_job(&drive, save("", "one"));
    assert!(matches!(&first, Outcome::Saved { result: Ok(()), elsewhere, .. } if elsewhere.is_empty()), "{first:?}");
    drive.put(KEY, b"from the phone").expect("another device's edit");
    let second = run_job(&drive, save("one", "two"));
    // the page takes it in when others have it open
    assert!(matches!(&second, Outcome::Saved { result: Ok(()), elsewhere, .. } if *elsewhere == ["from the phone"]), "{second:?}");
    assert_eq!(drive.get(KEY).expect("the note"), b"two");
    let kept = versions(&drive);
    assert_eq!(kept.len(), 1);
    assert_eq!(drive.get(&kept[0].key).expect("the version"), b"from the phone");
}

#[test]
fn a_file_the_app_knows_is_written_over_without_a_version() {
    let temp = Temp::new("known");
    let drive = LocalDrive::new(&temp.0);
    let _ = run_job(&drive, save("", "one"));
    let second = run_job(&drive, save("one", "two"));
    assert!(matches!(&second, Outcome::Saved { result: Ok(()), elsewhere, .. } if elsewhere.is_empty()), "{second:?}");
    assert!(versions(&drive).is_empty());
}

/// The stamps count whole seconds: a version of that second, and the version this very save writes, stay what
/// they are, and the other text gets a key of its own.
#[test]
fn two_texts_of_one_second_are_both_kept() {
    let temp = Temp::new("second");
    let drive = LocalDrive::new(&temp.0);
    drive.put(KEY, b"from the phone").expect("another device's edit");
    let time = drive.head(KEY).expect("the note").modified.expect("its date");
    let taken = model::history_key("a", time - 1);
    drive.put(&taken, b"an older version").expect("a version");
    let mut job = match save("one", "two") {
        Job::Save(job) => job,
        other => panic!("a save: {other:?}"),
    };
    job.version = Some(model::history_key("a", time));
    let saved = run_job(&drive, Job::Save(job));
    assert!(matches!(&saved, Outcome::Saved { result: Ok(()), elsewhere, .. } if elsewhere.len() == 1), "{saved:?}");
    let mut texts: Vec<Vec<u8>> = versions(&drive).iter().map(|v| drive.get(&v.key).expect("a version")).collect();
    texts.sort();
    assert_eq!(texts, [b"an older version".to_vec(), b"from the phone".to_vec(), b"two".to_vec()]);
}

/// A page whose notebook was renamed is written to its new place; what another device wrote to the old one is kept.
#[test]
fn a_moved_page_keeps_the_text_written_elsewhere_at_its_old_place() {
    let temp = Temp::new("moved");
    let drive = LocalDrive::new(&temp.0);
    drive.put(KEY, b"from the phone").expect("another device's edit");
    let mut job = match save("one", "two") {
        Job::Save(job) => job,
        other => panic!("a save: {other:?}"),
    };
    job.key = "notes/Home/a.md".to_string();
    job.old_key = Some(KEY.to_string());
    let saved = run_job(&drive, Job::Save(job));
    assert!(matches!(&saved, Outcome::Saved { result: Ok(()), elsewhere, .. } if elsewhere.len() == 1), "{saved:?}");
    assert_eq!(drive.get(&versions(&drive)[0].key).expect("the version"), b"from the phone");
    assert_eq!(drive.get("notes/Home/a.md").expect("the page"), b"two");
    assert!(drive.get(KEY).is_err());
}

/// Two devices moved the page to one notebook, each with an edit: the later one keeps the other's text.
#[test]
fn a_page_moved_onto_another_devices_copy_keeps_that_text() {
    let temp = Temp::new("moved-onto");
    let drive = LocalDrive::new(&temp.0);
    let _ = run_job(&drive, save("", "one"));
    drive.put("notes/Home/a.md", b"moved on the phone").expect("the other device's move");
    let mut job = match save("one", "two") {
        Job::Save(job) => job,
        other => panic!("a save: {other:?}"),
    };
    job.key = "notes/Home/a.md".to_string();
    job.old_key = Some(KEY.to_string());
    let saved = run_job(&drive, Job::Save(job));
    assert!(matches!(&saved, Outcome::Saved { result: Ok(()), elsewhere, .. } if elsewhere.len() == 1), "{saved:?}");
    assert_eq!(drive.get("notes/Home/a.md").expect("the note"), b"two");
    assert!(drive.get(KEY).is_err());
    assert_eq!(drive.get(&versions(&drive)[0].key).expect("the version"), b"moved on the phone");
}

/// The disk is full after the page was written and before its version was: the page says that it is written, so that the next save does
/// not take the app's own text for another device's.
#[test]
fn a_page_whose_version_was_not_written_is_written_all_the_same() {
    let temp = Temp::new("version");
    let drive = LocalDrive::new(&temp.0);
    let mut job = match save("", "one") {
        Job::Save(job) => job,
        other => panic!("a save: {other:?}"),
    };
    // a key no file can have: its folder is the page itself
    job.version = Some(format!("{KEY}/version.md"));
    let saved = run_job(&drive, Job::Save(job));
    assert!(matches!(saved, Outcome::Saved { result: Err(_), written: true, .. }), "{saved:?}");
    let next = run_job(&drive, save("one", "two"));
    assert!(matches!(&next, Outcome::Saved { result: Ok(()), elsewhere, .. } if elsewhere.is_empty()), "{next:?}");
}

/// Another device writes a page while its notebook moves: what it wrote is at the new place.
#[test]
fn a_page_written_while_its_notebook_moves_is_copied_again() {
    let temp = Temp::new("moving");
    let drive = LocalDrive::new(&temp.0);
    drive.put(KEY, b"one").expect("the page");
    let tag = copy_there(&drive, KEY, "notes/Job/a.md").expect("the copy");
    drive.put(KEY, b"written on the phone").expect("another device's edit");
    delete_copied(&drive, KEY, "notes/Job/a.md", tag).expect("the move");
    assert_eq!(drive.get("notes/Job/a.md").expect("the page"), b"written on the phone");
    assert!(drive.get(KEY).is_err());
}

/// A page moved on one device and edited on another has two files: the newer one is the page.
#[test]
fn of_two_files_of_a_page_the_newer_one_is_shown_and_the_other_is_a_version() {
    let file = |key: &str, text: &str, modified| FileText { key: key.into(), text: text.into(), modified };
    let (pages, others) = one_file_per_page(vec![
        file("notes/Home/a.md", "moved", 5),
        file("notes/Work/a.md", "edited", 9),
        file("notes/Work/b.md", "alone", 1),
    ]);
    assert_eq!(pages.iter().map(|f| f.text.as_str()).collect::<Vec<_>>(), ["edited", "alone"]);
    assert_eq!(others.iter().map(|f| f.text.as_str()).collect::<Vec<_>>(), ["moved"]);
    let temp = Temp::new("two-files");
    let drive = LocalDrive::new(&temp.0);
    for _ in 0..2 {
        let kept = run_job(&drive, Job::KeepVersion { id: "a".into(), time: 5, text: "moved".into() });
        assert!(matches!(kept, Outcome::Done { result: Ok(()), .. }), "{kept:?}");
    }
    assert_eq!(versions(&drive).len(), 1);
}

/// The disk is away: the folder is empty for a moment, and no page is gone.
#[test]
fn an_empty_folder_takes_no_page_out_of_the_window() {
    let temp = Temp::new("away");
    let drive = LocalDrive::new(&temp.0);
    let known = vec![(KEY.to_string(), 1_u64)].into_iter().collect();
    let seen = run_job(&drive, Job::Rescan { known });
    assert!(matches!(&seen, Outcome::Rescanned { removed, .. } if removed.is_empty()), "{seen:?}");
}

/// The page was opened to others: its file says from which text it was made, but not over what a phone wrote in the meantime.
#[test]
fn a_file_is_written_again_only_while_it_has_the_text_that_was_read() {
    let temp = Temp::new("mark");
    let drive = LocalDrive::new(&temp.0);
    let mark = |base: &str, text: &str| {
        let job = Job::Mark { id: "a".to_string(), key: KEY.to_string(), base: base.to_string(), text: text.to_string() };
        match run_job(&drive, job) {
            Outcome::Marked { result, .. } => result,
            other => panic!("a mark answers Marked: {other:?}"),
        }
    };
    assert_eq!(mark("one", "one and its mark"), Ok(Marking::ChangedElsewhere), "there is no such file");
    drive.put(KEY, b"one").expect("the page");
    assert_eq!(mark("one", "one and its mark"), Ok(Marking::Written));
    assert_eq!(drive.get(KEY).expect("the page"), b"one and its mark");
    drive.put(KEY, b"from the phone").expect("another device's edit");
    assert_eq!(mark("one and its mark", "one and another mark"), Ok(Marking::ChangedElsewhere));
    assert_eq!(drive.get(KEY).expect("the page"), b"from the phone");
    assert!(versions(&drive).is_empty());
}

/// The laptop opened the page to others, and its file says so. The phone had the page open since before, and writes in it.
#[test]
fn a_file_that_only_says_now_from_which_text_it_was_made_is_no_text_of_another_device() {
    let temp = Temp::new("marked");
    let drive = LocalDrive::new(&temp.0);
    let mark = azlin_together_ui::TextMark::read(&"a".repeat(32)).expect("a mark");
    let page = |text: &str| format!("---\ntitle: a\n---\n\n{text}\n");
    drive.put(KEY, markdown::with_mark(&page("teh page"), mark).as_bytes()).expect("the page");
    let saved = run_job(&drive, save(&page("teh page"), &page("the page")));
    let wanted = markdown::with_mark(&page("the page"), mark);
    let Outcome::Saved { result: Ok(()), elsewhere, text, .. } = &saved else { panic!("{saved:?}") };
    assert!(elsewhere.is_empty(), "{saved:?}");
    assert_eq!((text, drive.get(KEY).expect("the page")), (&wanted, wanted.clone().into_bytes()));
    assert!(versions(&drive).is_empty());
}

/// The page is written together here, too: the file of the other laptop says from which text that one was made, and this one says its own.
#[test]
fn a_page_that_is_written_together_here_keeps_its_own_mark() {
    let temp = Temp::new("both-marked");
    let drive = LocalDrive::new(&temp.0);
    let mark = |letter: &str| azlin_together_ui::TextMark::read(&letter.repeat(32)).expect("a mark");
    let page = |text: &str| format!("---\ntitle: a\n---\n\n{text}\n");
    drive.put(KEY, markdown::with_mark(&page("teh page"), mark("a")).as_bytes()).expect("the page");
    let wanted = markdown::with_mark(&page("the page"), mark("b"));
    let saved = run_job(&drive, save(&page("teh page"), &wanted));
    assert!(matches!(&saved, Outcome::Saved { result: Ok(()), elsewhere, text, .. } if *text == wanted && elsewhere.is_empty()), "{saved:?}");
    assert_eq!(drive.get(KEY).expect("the page"), wanted.into_bytes());
    assert!(versions(&drive).is_empty());
}
