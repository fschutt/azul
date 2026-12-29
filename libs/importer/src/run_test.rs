use azul_appkit::job::Board;
use azul_storage::LocalDrive;

use super::*;
use crate::testing::{borrowed, takeout, Bed};

fn import(bed: &Bed, kinds: &[Kind]) -> Outcome {
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let (mut bundle, plan) = bed.plan(&[zip], kinds);
    apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap()
}

/// The person's own data of every kind, before an import.
fn own(bed: &Bed) {
    let data = &bed.places.data;
    data.put("notes/Notes/mine.md", b"my note").unwrap();
    data.put("contacts/mine.vcf", b"BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Me\r\nEND:VCARD\r\n").unwrap();
    bed.places.pictures.as_ref().unwrap().put("Google Photos/mine.jpg", b"mine").unwrap();
    bed.places.documents.as_ref().unwrap().put("letter.txt", b"letter").unwrap();
}

#[test]
fn an_undo_leaves_exactly_what_was_there_before() {
    let bed = Bed::new("undo");
    own(&bed);
    let before = bed.snapshot();
    let outcome = import(&bed, &Kind::ALL);
    assert_eq!((outcome.total(), outcome.run.ended), (16, Ended::Done));
    assert_ne!(bed.snapshot(), before);
    let undone = undo(&bed.places, "test", &outcome.run.id, &Token::free()).unwrap();
    assert_eq!(undone.kept, vec![]);
    assert_eq!(bed.snapshot(), before);
    // the folders it made are gone too, the person's stay
    assert!(!bed.path("documents/Google Takeout").exists());
    assert!(!bed.path("data/notes/Google Keep").exists());
    assert!(bed.path("pictures/Google Photos/mine.jpg").exists());
    assert_eq!(runs(&bed.places, "test").iter().map(|r| r.ended).collect::<Vec<_>>(), vec![Ended::Undone]);
    // and after it the export is new again
    assert_eq!(import(&bed, &Kind::ALL).total(), 16);
}

#[test]
fn an_undo_keeps_what_was_changed_and_says_so() {
    let bed = Bed::new("undo-changed");
    let outcome = import(&bed, &Kind::ALL);
    let is_note = |f: &String| f.starts_with("notes/") && f.ends_with(".md") && bed.text("data", f).contains("Milk");
    let note = bed.files("data").into_iter().find(is_note).unwrap();
    let picture = bed.files("data").into_iter().find(|f| f.contains("/assets/")).unwrap();
    bed.places.data.put(&note, b"now mine").unwrap();
    // one letter of the same length: the size alone does not tell
    let plan = "Google Takeout/Drive/Work/plan.txt";
    bed.places.documents.as_ref().unwrap().put(plan, b"plaN").unwrap();
    let undone = undo(&bed.places, "test", &outcome.run.id, &Token::free()).unwrap();
    let mut kept: Vec<(&str, &Why)> = undone.kept.iter().map(|l| (l.what.as_str(), &l.why)).collect();
    kept.sort();
    assert_eq!(kept, vec![("Shopping", &Why::ChangedSince), ("plan.txt", &Why::ChangedSince)]);
    assert_eq!((undone.removed, undone.gone, undone.again), (14, 0, false));
    assert_eq!(bed.text("data", &note), "now mine");
    assert_eq!(bed.text("data", &picture), "JPEG-one", "the note keeps its picture");
    assert_eq!(bed.text("documents", plan), "plaN");
}

#[test]
fn a_list_and_a_calendar_with_something_of_the_persons_in_them_stay() {
    let bed = Bed::new("undo-lists");
    let outcome = import(&bed, &[Kind::Tasks, Kind::Events]);
    let loaded = azul_pim::task_store::load_all(&*bed.places.data).unwrap();
    let list = loaded.lists[0].clone();
    let own = azul_pim::task::Task::new("0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a".into(), list.id.clone(), "mine".into(), crate::testing::now());
    bed.places.data.put(&own.key(), azul_pim::task::task_to_json(&own).as_bytes()).unwrap();
    let (events, _) = azcal_core::event::load(&*bed.places.data);
    let mut mine = events[0].clone();
    mine.id = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3".into();
    bed.places.data.put(&azcal_core::event::object_key(&mine.id), azcal_core::event::to_json(&mine).as_bytes()).unwrap();
    let undone = undo(&bed.places, "test", &outcome.run.id, &Token::free()).unwrap();
    assert_eq!(undone.kept.iter().map(|l| &l.why).collect::<Vec<_>>(), vec![&Why::InUse, &Why::InUse]);
    let loaded = azul_pim::task_store::load_all(&*bed.places.data).unwrap();
    assert_eq!(loaded.tasks, vec![own]);
    assert_eq!(loaded.lists, vec![list]);
    assert_eq!(azcal_core::calendars::load(&*bed.places.data).len(), 2);
}

#[test]
fn a_stop_ends_between_two_items_and_the_rest_can_follow() {
    let bed = Bed::new("stop");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let (mut bundle, plan) = bed.plan(std::slice::from_ref(&zip), &Kind::ALL);
    let board = Board::default();
    let (id, token) = board.start("kit-job-importing", "t.zip", None);
    board.cancel(id);
    let outcome = apply(&plan, &mut bundle, &bed.places, "test", false, &token).unwrap();
    assert_eq!((outcome.total(), outcome.run.ended), (0, Ended::Stopped));
    assert_eq!(outcome.left, vec![Left::many("test", Why::NotReached, 16)]);
    let (_, plan) = bed.plan(&[zip], &Kind::ALL);
    assert_eq!(Kind::ALL.iter().map(|k| plan.count(*k).new).sum::<usize>(), 16);
}

#[test]
fn an_item_whose_file_cannot_be_read_leaves_nothing_of_itself() {
    let bed = Bed::new("half");
    let note = br#"{"isTrashed":false,"isPinned":false,"textContent":"text","title":"Two pictures","createdTimestampUsec":5000000,"userEditedTimestampUsec":5000000,
        "attachments":[{"filePath":"a.jpg","mimetype":"image/jpeg"},{"filePath":"b.jpg","mimetype":"image/jpeg"}]}"#;
    let zip = bed.zip("k.zip", &[("Takeout/Keep/n.json", note), ("Takeout/Keep/a.jpg", b"good picture"), ("Takeout/Keep/b.jpg", b"bad picture of the note")]);
    let crc = crc32fast::hash(b"bad picture of the note");
    crate::testing::patch(&zip, &crc.to_le_bytes(), &(crc ^ 1).to_le_bytes());
    let (mut bundle, plan) = bed.plan(&[zip], &[Kind::Notes]);
    let outcome = apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap();
    assert_eq!(outcome.total(), 0);
    assert_eq!(outcome.left.len(), 1);
    assert_eq!(outcome.left[0].what, "Two pictures");
    assert_eq!(bed.files("data"), Vec::<String>::new());
}

#[test]
fn a_name_taken_since_the_plan_is_not_written_over() {
    let bed = Bed::new("race");
    let zip = bed.zip("a.zip", &[("Takeout/Drive/a.txt", b"new")]);
    let (mut bundle, plan) = bed.plan(&[zip], &[Kind::Files]);
    bed.places.documents.as_ref().unwrap().put("Google Takeout/Drive/a.txt", b"just now").unwrap();
    let outcome = apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap();
    assert_eq!((outcome.total(), outcome.left.len()), (0, 1));
    assert_eq!(bed.text("documents", "Google Takeout/Drive/a.txt"), "just now");
    // and the undo does not take what the import did not write
    let undone = undo(&bed.places, "test", &outcome.run.id, &Token::free()).unwrap();
    assert_eq!((undone.removed, undone.kept.len()), (0, 0));
    assert_eq!(bed.text("documents", "Google Takeout/Drive/a.txt"), "just now");
}

/// Somebody shared a folder with the person, and the person exports the whole drive. In `.git` and in a folder with any name git reads the `config`, which names a
/// program. All files come, and git finds no repository until the person renames the file `HEAD`.
#[test]
fn a_repository_in_an_export_starts_no_program() {
    let bed = Bed::new("git");
    let config = b"[core]\n\tfsmonitor = touch started\n".as_slice();
    let mut files: Vec<(String, &[u8])> = vec![(String::from("Takeout/Drive/notes/HEAD"), b"a file of that name")];
    // the branches of the second one are all in one file, as after `git gc`
    for (folder, branches) in [("proj/.git", "refs/heads/main"), ("plans.git", "packed-refs")] {
        for name in ["HEAD", "hooks/post-update", "logs/HEAD", "logs/refs/heads/main", "objects/01/x", branches] {
            files.push((format!("Takeout/Drive/{folder}/{name}"), b"of somebody else"));
        }
        files.push((format!("Takeout/Drive/{folder}/config"), config));
    }
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, bytes)| (name.as_str(), *bytes)).collect();
    let zip = bed.zip("a.zip", &files);
    for new in [files.len(), 0] {
        let (mut bundle, plan) = bed.plan(std::slice::from_ref(&zip), &[Kind::Files]);
        let said: Vec<&str> = plan.left.iter().filter(|left| left.why == Why::GitHead).map(|left| left.what.as_str()).collect();
        assert_eq!(said.len(), if new == 0 { 0 } else { 2 }, "{said:?}");
        let outcome = apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap();
        assert_eq!((outcome.total(), outcome.left), (new, vec![]));
        let there = |key: &str| bed.path("documents/Google Takeout/Drive").join(key).exists();
        assert!(there("plans.git/_HEAD") && there("plans.git/config") && there("plans.git/hooks/post-update"));
        assert!(!there("plans.git/HEAD") && !there("proj/.git") && there("notes/HEAD"));
        let heads: Vec<String> = bed.files("documents").into_iter().filter(|key| key.ends_with("HEAD")).collect();
        assert_eq!(heads.iter().filter(|key| key.ends_with("/_HEAD")).count(), 2, "{heads:?}");
    }
}

/// Two exports, and neither of them has a whole repository. The disk is asked too, so the second one makes none of the folder. Such a file is no fault of the
/// disk, and the import goes on after it.
#[test]
fn a_head_that_would_make_settings_count_is_named_and_the_rest_comes() {
    let bed = Bed::new("git-two-exports");
    let names = |file: &str| (0..7).map(|n| format!("Takeout/Drive/{n}/{file}")).collect::<Vec<_>>();
    let import = |names: Vec<String>| {
        let files: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), b"ref: refs/heads/main\n".as_slice())).collect();
        let (mut bundle, plan) = bed.plan(&[bed.zip("a.zip", &files)], &[Kind::Files]);
        apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap()
    };
    assert_eq!(import(names("config")).total(), 7);
    let second = import(names("HEAD").into_iter().chain([String::from("Takeout/Drive/z.txt")]).collect());
    assert_eq!((second.total(), second.run.ended), (1, Ended::Done));
    assert_eq!(second.left, vec![Left::one("HEAD", Why::GitSettings); 7]);
    assert!(!bed.files("documents").iter().any(|key| key.ends_with("HEAD")));
}

#[test]
fn a_journal_from_outside_cannot_name_other_files() {
    let bed = Bed::new("forged");
    own(&bed);
    let documents = bed.places.documents.clone().unwrap();
    documents.put("Taxes/letter.txt", b"letter").unwrap();
    documents.put("Taxes/empty.txt", b"").unwrap();
    bed.places.data.put("settings.json", b"{}").unwrap();
    let before = bed.snapshot();
    let outcome = import(&bed, &[Kind::Notes]);
    let dir = format!("imports/test/{}/", outcome.run.id);
    let entry = |n: u32, root: &str, key: &str, bytes: &[u8]| Entry { root: root.into(), key: key.into(), item: Some(n), size: bytes.len() as u64, hash: Some(hash::of(bytes)), crc32: None };
    let files = vec![
        entry(0, "data", "settings.json", b"{}"),
        entry(1, "documents", "letter.txt", b"letter"),
        entry(2, "documents", "../data/settings.json", b"{}"),
        entry(3, "home", "x", b""),
        entry(4, "documents", "Taxes/letter.txt", b"letter"),
        entry(5, "documents", "Taxes/empty.txt", b""),
        entry(6, "data", "imports/test/x", b""),
    ];
    put_json(&*bed.places.data, &part_key(&dir, 1), &Part::new(true, BTreeMap::new(), files)).unwrap();
    let undone = undo(&bed.places, "test", &outcome.run.id, &Token::free()).unwrap();
    assert_eq!(undone.kept.iter().map(|l| &l.why).collect::<Vec<_>>(), vec![&Why::UnsafeName; 7], "{:?}", undone.kept);
    assert_eq!(bed.snapshot(), before);
    for id in ["", "..", "../../x", "20261219T000000Z/..-", "nothing", "20990101T000000Z-0000"] {
        assert!(undo(&bed.places, "test", id, &Token::free()).is_err(), "{id}");
    }
}

#[test]
fn a_journal_that_is_damaged_or_lacks_a_part_removes_nothing() {
    let names: Vec<(String, Vec<u8>)> = (0..900).map(|n| (format!("Takeout/Drive/{n:03}.txt"), format!("content {n}").into_bytes())).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    for harm in ["damaged", "the middle is gone", "the last is gone", "the head is damaged", "a part is of a later version", "the head is of a later version"] {
        let bed = Bed::new("hole");
        let zip = bed.zip("d.zip", &files);
        let (mut bundle, plan) = bed.plan(&[zip], &[Kind::Files]);
        let outcome = apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap();
        let all = bed.snapshot();
        assert_eq!(all.len(), 900);
        let dir = format!("imports/test/{}/", outcome.run.id);
        assert!(outcome.run.parts > 2);
        match harm {
            "damaged" => bed.places.data.put(&part_key(&dir, 1), b"{\"format\":").unwrap(),
            "the middle is gone" => bed.places.data.delete(&part_key(&dir, 1)).unwrap(),
            "the last is gone" => bed.places.data.delete(&part_key(&dir, outcome.run.parts - 1)).unwrap(),
            "the head is damaged" => bed.places.data.put(&format!("{dir}run.json"), b"{}").unwrap(),
            later => {
                let key = if later.starts_with("a part") { part_key(&dir, 1) } else { format!("{dir}run.json") };
                let text = String::from_utf8(bed.places.data.get(&key).unwrap()).unwrap();
                let now = format!("\"version\":{VERSION}");
                assert!(text.contains(&now), "{text}");
                bed.places.data.put(&key, text.replacen(&now, &format!("\"version\":{}", VERSION + 1), 1).as_bytes()).unwrap();
            }
        }
        assert!(undo(&bed.places, "test", &outcome.run.id, &Token::free()).is_err(), "{harm}");
        assert_eq!(bed.snapshot(), all, "{harm}");
    }
}

#[test]
fn a_second_import_waits_for_the_first() {
    let bed = Bed::new("lock");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let (mut bundle, plan) = bed.plan(&[zip], &[Kind::Notes]);
    let held = lock(&bed.places, "test").unwrap().unwrap();
    assert_eq!(apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap_err(), Failed::Busy);
    assert_eq!(bed.files("data"), Vec::<String>::new());
    drop(held);
    assert_eq!(apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap().total(), 2);
}

#[test]
fn a_journal_that_cannot_be_written_stops_before_the_first_file() {
    let bed = Bed::new("no-journal");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let (mut bundle, plan) = bed.plan(&[zip], &[Kind::Files]);
    let mut places = bed.places.clone();
    // a file stands where the data folder should be
    places.data = std::sync::Arc::new(LocalDrive::without_manifest(bed.path("t.zip")));
    assert!(apply(&plan, &mut bundle, &places, "test", false, &Token::free()).is_err());
    assert_eq!(bed.files("documents"), Vec::<String>::new());
}

/// In a synced folder an open import may be another computer's, which still writes: its half-written items are not this one's to tidy up.
#[test]
fn an_open_import_of_another_computer_is_left_alone_for_an_hour() {
    let bed = Bed::new("two-computers");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let (mut bundle, plan) = bed.plan(&[zip], &[Kind::Notes]);
    let outcome = apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap();
    let head = format!("{}run.json", dir_of("test", &outcome.run.id));
    let open = Run { ended: Ended::Running, ..outcome.run.clone() };
    put_json(&*bed.places.data, &head, &open).unwrap();
    assert_eq!(runs(&bed.places, "test")[0].ended, Ended::Running, "this computer did not begin it");
    // it did begin it, and was cut off
    std::fs::write(open_note(&bed.places, "test").unwrap(), &outcome.run.id).unwrap();
    assert_eq!(runs(&bed.places, "test")[0].ended, Ended::Stopped);
    // nobody has touched it for more than an hour
    put_json(&*bed.places.data, &head, &open).unwrap();
    std::fs::write(open_note(&bed.places, "test").unwrap(), "").unwrap();
    let dir = bed.path("data").join(format!("imports/test/{}", outcome.run.id));
    let then = std::time::SystemTime::now() - Duration::from_secs(OTHER_COMPUTER + 60);
    for file in std::fs::read_dir(dir).unwrap().flatten() {
        std::fs::File::options().write(true).open(file.path()).unwrap().set_modified(then).unwrap();
    }
    assert_eq!(runs(&bed.places, "test")[0].ended, Ended::Stopped);
}
