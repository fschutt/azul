//! Ways to lose something, found by the review of 21 December 2026 (go-live/landing/drain-1-5f078eaff4-loss.md): each was a failing test before
//! it was a fix. The program that dies is a drive that panics at the n-th new file.
use std::{
    io::Read,
    sync::{atomic::{AtomicUsize, Ordering}, Arc},
};

use azul_appkit::job::Token;
use azul_storage::{Drive, DriveError, Precondition};

use crate::{
    model::{Kind, Left, Why},
    plan::{plan, Places},
    run::{apply, undo, Ended},
    testing::Bed,
};

/// The program ends at the n-th new file: a panic instead of a kill.
struct Dies {
    inner: Arc<dyn Drive>,
    left: AtomicUsize,
}
impl azul_storage::DriveDelegate for Dies {
    fn below(&self) -> &dyn Drive {
        &*self.inner
    }
    fn put_if(&self, key: &str, bytes: &[u8], c: &Precondition) -> Result<Option<String>, DriveError> {
        self.count();
        self.inner.put_if(key, bytes, c)
    }
    fn put_from_if(&self, key: &str, body: &mut dyn Read, c: &Precondition) -> Result<Option<String>, DriveError> {
        self.count();
        self.inner.put_from_if(key, body, c)
    }
}
impl Dies {
    fn count(&self) {
        if self.left.load(Ordering::SeqCst) == 0 {
            panic!("killed");
        }
        self.left.fetch_sub(1, Ordering::SeqCst);
    }
}
azul_storage::delegate_drive!(Dies);

/// A disk that is full after the n-th new file.
struct Full {
    inner: Arc<dyn Drive>,
    left: AtomicUsize,
}
impl azul_storage::DriveDelegate for Full {
    fn below(&self) -> &dyn Drive {
        &*self.inner
    }
    fn put_if(&self, key: &str, bytes: &[u8], c: &Precondition) -> Result<Option<String>, DriveError> {
        if self.left.load(Ordering::SeqCst) == 0 {
            return Err(DriveError::Io(String::from("no space left on the device")));
        }
        self.left.fetch_sub(1, Ordering::SeqCst);
        self.inner.put_if(key, bytes, c)
    }
}
azul_storage::delegate_drive!(Full);

fn keep(n: u64, title: &str, text: &str, extra: &str) -> Vec<u8> {
    format!(r#"{{"color":"DEFAULT","isTrashed":false,"isPinned":false,"isArchived":false,"textContent":"{text}","title":"{title}","createdTimestampUsec":{},"userEditedTimestampUsec":1766000000000000{extra}}}"#, 1_765_000_000_000_000 + n).into_bytes()
}

fn run_all(bed: &Bed, zip: &std::path::Path, kinds: &[Kind]) -> crate::run::Outcome {
    let (mut bundle, plan) = bed.plan(&[zip.to_path_buf()], kinds);
    apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap()
}

fn killed(bed: &Bed, zip: &std::path::Path, after: usize) {
    let places = Places { data: Arc::new(Dies { inner: bed.places.data.clone(), left: AtomicUsize::new(after) }), ..bed.places.clone() };
    let (mut bundle, found) = bed.read(&[zip.to_path_buf()], &[Kind::Notes]);
    let p = plan(found, &mut bundle, &[Kind::Notes], &places, &Token::free()).unwrap();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&p, &mut bundle, &places, "test", false, &Token::free())));
    assert!(r.is_err(), "it was to be killed");
}

const PIC: &str = r#","attachments":[{"filePath":"p.jpg","mimetype":"image/jpeg"}]"#;

fn drain(bed: &Bed, dir: &str, body: &str, file: Option<&[u8]>) -> std::path::PathBuf {
    let at = bed.path(dir);
    std::fs::create_dir_all(at.join("files")).unwrap();
    let files = if file.is_some() { r#"[{"src":"blob:x/1","file":"files/n-1-1.png"}]"# } else { "[]" };
    std::fs::write(at.join("n-1.note.json"), format!(r#"{{"source":"icloud-notes","id":"N-1","title":"Trip","folder":"","created":"2026-01-02T03:04:05Z","modified":"2026-02-03T04:05:06Z","bodyHtml":{},"files":{files}}}"#, serde_json::to_string(body).unwrap())).unwrap();
    if let Some(bytes) = file {
        std::fs::write(at.join("files/n-1-1.png"), bytes).unwrap();
    }
    at
}

fn trello(items: &str, extra: &str) -> String {
    format!(r#"{{"id":"b1","name":"House","idOrganization":"o","lists":[{{"id":"l1","name":"To do","closed":false}},{{"id":"l9","name":"Ideas","closed":false}}],
      "cards":[{{"id":"5f0000000000000000000001","name":"Paint","desc":"white","idList":"l1","closed":false{extra}}}],
      "checklists":[{{"id":"c1","name":"Tools","idCard":"5f0000000000000000000001","checkItems":[{items}]}}]}}"#)
}

#[test]
fn undo_leaves_the_pictures_of_a_note_the_person_edited() {
    let bed = Bed::new("r01");
    let zip = bed.zip("k.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "text", PIC)), ("Takeout/Keep/p.jpg", b"the picture")]);
    let out = run_all(&bed, &zip, &[Kind::Notes]);
    let files = bed.files("data");
    let md = files.iter().find(|f| f.ends_with(".md")).unwrap().clone();
    let edited = bed.text("data", &md).replace("text", "text, and my own words");
    bed.places.data.put(&md, edited.as_bytes()).unwrap();
    undo(&bed.places, "test", &out.run.id, &Token::free()).unwrap();
    assert_eq!(bed.files("data"), files, "the note the person edited lost its picture");
}

#[test]
fn undo_of_a_killed_import_leaves_what_the_next_import_wrote() {
    let bed = Bed::new("r02");
    let notes: Vec<(String, Vec<u8>)> = (0..5).map(|n| (format!("Takeout/Keep/{n}.json"), keep(n, &format!("T{n}"), "text", ""))).collect();
    let files: Vec<(&str, &[u8])> = notes.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let zip = bed.zip("k.zip", &files);
    killed(&bed, &zip, 2);
    let first = crate::run::runs(&bed.places, "test")[0].clone();
    assert_eq!((first.ended, first.items, bed.files("data").len()), (Ended::Stopped, 2, 2));
    let second = run_all(&bed, &zip, &[Kind::Notes]);
    assert_eq!((second.total(), bed.files("data").len()), (3, 5));
    undo(&bed.places, "test", &first.id, &Token::free()).unwrap();
    assert_eq!(bed.files("data").len(), 3, "the three notes of the second import");
}

#[test]
fn undo_of_a_killed_import_takes_the_attachments_too() {
    let bed = Bed::new("r03");
    let zip = bed.zip("k.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "text", PIC)), ("Takeout/Keep/p.jpg", b"the picture"), ("Takeout/Keep/b.json", &keep(2, "B", "b", ""))]);
    killed(&bed, &zip, 2);
    let first = crate::run::runs(&bed.places, "test")[0].clone();
    undo(&bed.places, "test", &first.id, &Token::free()).unwrap();
    assert_eq!(bed.files("data"), Vec::<String>::new());
}

#[test]
fn a_picture_added_since_the_last_export_is_not_already_there() {
    let bed = Bed::new("r04");
    let one = drain(&bed, "one", "<div>Trip</div><div>text</div>", None);
    let two = drain(&bed, "two", "<div>Trip</div><div>text</div><img src=\"blob:x/1\">", Some(b"NEW PICTURE"));
    run_all(&bed, &one, &[Kind::Notes]);
    let (_, plan) = bed.plan(&[two], &[Kind::Notes]);
    assert_eq!(plan.count(Kind::Notes).same, 0);
}

#[test]
fn a_picture_replaced_by_one_of_the_same_size_is_not_already_there() {
    let bed = Bed::new("same-size");
    let body = "<div>Trip</div><div>text</div><img src=\"blob:x/1\">";
    let one = drain(&bed, "one", body, Some(b"OLD PICTURE"));
    let two = drain(&bed, "two", body, Some(b"NEW PICTURE"));
    run_all(&bed, &one, &[Kind::Notes]);
    let count = |dir: &std::path::PathBuf| { let (_, plan) = bed.plan(std::slice::from_ref(dir), &[Kind::Notes]); let c = plan.count(Kind::Notes); (c.same, c.changed) };
    assert_eq!((count(&one), count(&two)), ((1, 0), (0, 1)));
}

/// The import died between a note's pictures and the note, and the person changed one of the pictures since: both stay.
#[test]
fn a_half_written_note_with_a_changed_picture_stays_as_it_is() {
    for changed in [false, true] {
        let bed = Bed::new("half-changed");
        let two = r#","attachments":[{"filePath":"p.jpg","mimetype":"image/jpeg"},{"filePath":"q.jpg","mimetype":"image/jpeg"}]"#;
        let zip = bed.zip("k.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "text", two)), ("Takeout/Keep/p.jpg", b"the picture"), ("Takeout/Keep/q.jpg", b"the other one")]);
        killed(&bed, &zip, 2);
        let files = bed.files("data");
        assert_eq!(files.len(), 2, "{files:?}");
        if changed {
            bed.places.data.put(&files[0], b"cropped by the person").unwrap();
        }
        assert_eq!(crate::run::runs(&bed.places, "test")[0].ended, Ended::Stopped);
        assert_eq!(bed.files("data").len(), if changed { 2 } else { 0 });
    }
}

#[test]
fn a_full_disk_ends_the_import_and_the_rest_is_named_as_not_reached() {
    let bed = Bed::new("full");
    let notes: Vec<(String, Vec<u8>)> = (0..30).map(|n| (format!("Takeout/Keep/{n}.json"), keep(n, &format!("Note {n}"), "text", ""))).collect();
    let notes: Vec<(&str, &[u8])> = notes.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let zip = bed.zip("k.zip", &notes);
    let places = Places { data: Arc::new(Full { inner: bed.places.data.clone(), left: AtomicUsize::new(10) }), ..bed.places.clone() };
    let (mut bundle, plan) = bed.plan(&[zip], &[Kind::Notes]);
    let out = apply(&plan, &mut bundle, &places, "test", false, &Token::free()).unwrap();
    assert_eq!((out.total(), out.run.ended), (10, Ended::Stopped));
    let count = |f: fn(&Why) -> bool| out.left.iter().filter(|l| f(&l.why)).map(|l| l.count).sum::<usize>();
    assert_eq!((count(|w| matches!(w, Why::NotWritten(_))), count(|w| *w == Why::NotReached)), (5, 15), "{:?}", out.left);
}

#[test]
fn two_runs_of_the_extension_keep_the_picture_only_one_of_them_has() {
    let bed = Bed::new("r05");
    drain(&bed, "Drain/icloud-notes/1", "<div>Trip</div><div>text</div><img src=\"blob:x/1\">", Some(b"PICTURE"));
    drain(&bed, "Drain/icloud-notes/2", "<div>Trip</div><div>text</div><img src=\"blob:x/1\">", None);
    run_all(&bed, &bed.path("Drain"), &[Kind::Notes]);
    assert!(bed.files("data").iter().any(|f| f.contains("/assets/")), "the picture is in the export");
}

#[test]
fn a_card_with_new_steps_labels_and_a_date_is_not_already_there() {
    let bed = Bed::new("r06");
    let a = bed.path("a.json");
    std::fs::write(&a, trello(r#"{"name":"Brush","state":"incomplete","pos":1}"#, "")).unwrap();
    run_all(&bed, &a, &[Kind::Tasks]);
    let b = bed.path("b.json");
    std::fs::write(&b, trello(r#"{"name":"Brush","state":"complete","pos":1},{"name":"Ladder","state":"incomplete","pos":2},{"name":"Primer","state":"incomplete","pos":3}"#, r#","labels":[{"name":"urgent"}]"#)).unwrap();
    let (_, plan) = bed.plan(&[b], &[Kind::Tasks]);
    assert_eq!(plan.count(Kind::Tasks).same, 0);
}

#[test]
fn a_step_under_a_task_without_a_title_is_named() {
    let bed = Bed::new("r07");
    let json = br#"{"kind":"tasks#taskLists","items":[{"id":"L1","title":"Home","items":[{"id":"p","title":"","status":"needsAction"},{"id":"c","title":"Renew the passport","status":"needsAction","parent":"p"}]}]}"#;
    let zip = bed.zip("t.zip", &[("Takeout/Tasks/Tasks.json", json)]);
    let (_, found) = bed.read(&[zip], &Kind::ALL);
    assert!(format!("{:?}{:?}", found.tasks, found.left).contains("passport"));
}

#[test]
fn five_damaged_pictures_do_not_end_the_import_for_good() {
    let bed = Bed::new("r08");
    let names: Vec<(String, Vec<u8>)> = (0..30).map(|n| (format!("Takeout/Drive/{n:02}.txt"), format!("content of file number {n}, long enough").into_bytes())).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let zip = bed.zip("d.zip", &files);
    for (_, b) in &names[3..8] {
        let crc = crc32fast::hash(b);
        assert_eq!(crate::testing::patch(&zip, &crc.to_le_bytes(), &(crc ^ 1).to_le_bytes()), 2);
    }
    let out = run_all(&bed, &zip, &[Kind::Files]);
    assert_eq!((out.total(), out.left.len(), out.run.ended), (25, 5, Ended::Done));
    assert!(out.left.iter().all(|l| matches!(l.why, Why::Unreadable(_))), "{:?}", out.left);
    assert_eq!(bed.files("documents").len(), 25, "the 25 good files");
}

#[test]
fn a_metadata_json_of_the_person_is_not_dropped() {
    let bed = Bed::new("r09");
    let zip = bed.zip("d.zip", &[("Takeout/Drive/Thesis/metadata.json", br#"{"title":"Thesis","date":"2024-01-01","abstract":"two years of work"}"#), ("Takeout/Drive/Thesis/a.txt", b"a")]);
    let (_, found) = bed.read(&[zip], &Kind::ALL);
    assert!(found.files.iter().any(|f| f.name == "metadata.json") || !found.left.is_empty());
}

#[test]
fn an_index_html_of_the_person_is_not_dropped() {
    let bed = Bed::new("r10");
    let dir = bed.path("Folder");
    std::fs::create_dir_all(dir.join("My website")).unwrap();
    std::fs::write(dir.join("Page 0123456789abcdef0123456789abcdef.md"), "# Page\n\nx").unwrap();
    std::fs::write(dir.join("My website/index.html"), "<h1>mine</h1>").unwrap();
    let (_, found) = bed.read(&[dir], &Kind::ALL);
    assert!(found.files.iter().any(|f| f.name == "index.html") || !found.left.is_empty());
}

#[test]
fn text_between_two_rules_is_text() {
    let bed = Bed::new("r11");
    let path = bed.path("Diary.md");
    let lines: Vec<String> = (0..300).map(|n| format!("line {n} of the diary")).collect();
    std::fs::write(&path, format!("---\n{}\n---\nthe end\n", lines.join("\n"))).unwrap();
    run_all(&bed, &path, &[Kind::Notes]);
    let md = bed.text("data", bed.files("data").iter().find(|f| f.ends_with(".md")).unwrap());
    assert!(md.contains("line 299 "));
}

#[test]
fn a_long_title_is_not_cut_without_a_word() {
    let bed = Bed::new("r16");
    let title = format!("{} END", "word ".repeat(100).trim());
    let zip = bed.zip("k.zip", &[("Takeout/Keep/a.json", &keep(1, &title, "text", ""))]);
    let (_, found) = bed.read(&[zip], &[Kind::Notes]);
    assert!(found.notes[0].title.ends_with("END") || !found.left.is_empty());
}

#[test]
fn an_album_keeps_its_description() {
    let bed = Bed::new("r17");
    let zip = bed.zip("p.zip", &[("Takeout/Google Photos/Lake/metadata.json", br#"{"title":"Lake","description":"The summer Oma was ninety","date":{"timestamp":"0"}}"#), ("Takeout/Google Photos/Lake/a.jpg", b"JPG")]);
    let (_, found) = bed.read(&[zip], &Kind::ALL);
    assert!(found.files.len() == 2 || !found.left.is_empty());
}

#[test]
fn the_counts_of_a_killed_import() {
    let bed = Bed::new("r20");
    let names: Vec<(String, Vec<u8>)> = (0..450).map(|n| (format!("Takeout/Keep/{n}.json"), keep(n, &format!("T{n}"), "text", ""))).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let zip = bed.zip("k.zip", &files);
    killed(&bed, &zip, 420);
    let run = crate::run::runs(&bed.places, "test")[0].clone();
    assert_eq!(run.items, bed.files("data").len());
}

#[test]
fn an_edited_copy_is_not_the_export() {
    let bed = Bed::new("r21");
    let zip = bed.zip("k.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "text", ""))]);
    run_all(&bed, &zip, &[Kind::Notes]);
    let edit = |from: &str, to: &str| {
        for f in bed.files("data") {
            let t = bed.text("data", &f).replace(from, to);
            bed.places.data.put(&f, t.as_bytes()).unwrap();
        }
    };
    edit("text", "mine");
    let (mut bundle, plan) = bed.plan(&[zip.clone()], &[Kind::Notes]);
    apply(&plan, &mut bundle, &bed.places, "test", true, &Token::free()).unwrap();
    edit("text", "mine too");
    let (_, plan) = bed.plan(&[zip], &[Kind::Notes]);
    assert_eq!(plan.count(Kind::Notes).same, 0);
}

#[test]
fn what_a_failed_undo_kept_can_be_undone_again() {
    let bed = Bed::new("r22");
    let zip = bed.zip("d.zip", &[("Takeout/Drive/a.txt", b"a"), ("Takeout/Drive/b.txt", b"b")]);
    let out = run_all(&bed, &zip, &[Kind::Files]);
    let gone = Places { documents: None, ..bed.places.clone() };
    undo(&gone, "test", &out.run.id, &Token::free()).unwrap();
    let run = crate::run::runs(&bed.places, "test")[0].clone();
    assert_ne!(run.ended, Ended::Undone);
}

#[test]
fn undo_of_an_old_import_leaves_what_a_later_one_brought_back() {
    let bed = Bed::new("r24");
    let zip = bed.zip("k.zip", &[("Takeout/Keep/a.json", &keep(1, "A", "a", "")), ("Takeout/Keep/b.json", &keep(2, "B", "b", ""))]);
    let one = run_all(&bed, &zip, &[Kind::Notes]);
    for f in bed.files("data") {
        bed.places.data.delete(&f).unwrap();
    }
    let two = run_all(&bed, &zip, &[Kind::Notes]);
    assert_eq!((one.total(), two.total()), (2, 2));
    undo(&bed.places, "test", &one.run.id, &Token::free()).unwrap();
    assert_eq!(bed.files("data").len(), 2);
}

#[test]
fn a_task_file_of_another_shape_is_named() {
    let bed = Bed::new("r25");
    let zip = bed.zip("h.zip", &[("tasks.json", br#"{"kind":"tasks#taskLists","items":{"a":1}}"#)]);
    let (_, found) = bed.read(&[zip], &Kind::ALL);
    assert!(!found.left.is_empty() || !found.files.is_empty());
}

#[test]
fn undo_leaves_the_picture_of_a_note_in_the_trash_and_takes_the_one_of_a_deleted_note() {
    for trashed in [true, false] {
        let bed = Bed::new("trash");
        let zip = bed.zip("k.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "text", PIC)), ("Takeout/Keep/p.jpg", b"the picture")]);
        let out = run_all(&bed, &zip, &[Kind::Notes]);
        let md = bed.files("data").into_iter().find(|f| f.ends_with(".md")).unwrap();
        if trashed {
            bed.places.data.rename(&md, &md.replace("notes/", "notes/.trash/")).unwrap();
        } else {
            bed.places.data.delete(&md).unwrap();
        }
        let undone = undo(&bed.places, "test", &out.run.id, &Token::free()).unwrap();
        let picture = bed.files("data").iter().any(|f| f.contains("/assets/"));
        assert_eq!((picture, undone.kept.len()), if trashed { (true, 1) } else { (false, 0) });
    }
}

/// The program dies at EVERY file of an import: after each the undo gives back what was there, and an import after it brings the rest.
#[test]
fn an_import_that_dies_at_any_file_can_be_undone_or_repeated() {
    let files = [("Takeout/Keep/a.json", keep(1, "Trip", "text", PIC)), ("Takeout/Keep/p.jpg", b"the picture".to_vec()), ("Takeout/Keep/b.json", keep(2, "B", "b", "")), ("Takeout/Keep/c.json", keep(3, "C", "c", ""))];
    let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
    for after in 0..4 {
        let bed = Bed::new("dies");
        bed.places.data.put("notes/Notes/mine.md", b"my note").unwrap();
        let before = bed.snapshot();
        let zip = bed.zip("k.zip", &files);
        killed(&bed, &zip, after);
        assert_eq!(bed.files("data").len(), after + 1);
        let first = crate::run::runs(&bed.places, "test")[0].clone();
        assert_eq!(first.ended, Ended::Stopped, "settled when it is looked at");
        let undone = undo(&bed.places, "test", &first.id, &Token::free()).unwrap();
        assert_eq!((undone.kept.len(), bed.snapshot()), (0, before), "after {after}");

        killed(&bed, &zip, after);
        run_all(&bed, &zip, &[Kind::Notes]);
        assert_eq!(bed.files("data").iter().filter(|f| f.ends_with(".md")).count(), 4, "after {after}");
        let (_, plan) = bed.plan(&[zip], &[Kind::Notes]);
        assert_eq!(plan.count(Kind::Notes).new, 0, "after {after}: {:?}", plan.items.iter().map(|i| (&i.title, &i.state)).collect::<Vec<_>>());
    }
}

/// What the readers do not carry over is a line of the report, or text in the notes.
#[test]
fn fields_the_apps_do_not_have_are_in_the_notes_or_named() {
    let bed = Bed::new("fields");
    let path = bed.path("c.ics");
    std::fs::write(&path, "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Work\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20261224T170000\r\nDTEND:20261224T180000\r\nSUMMARY:Course\r\nURL:https://course.example/join\r\nATTACH:https://files.example/plan.pdf\r\nATTACH;ENCODING=BASE64;VALUE=BINARY:AAAA\r\nRDATE:20270114T170000,20270121T170000\r\nORGANIZER;CN=Anna:mailto:anna@example.org\r\nATTENDEE:mailto:ben@example.org\r\nCATEGORIES:Training\r\nBEGIN:VALARM\r\nTRIGGER:-P1D\r\nACTION:DISPLAY\r\nEND:VALARM\r\nBEGIN:VALARM\r\nTRIGGER:-PT10M\r\nACTION:DISPLAY\r\nEND:VALARM\r\nEND:VEVENT\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:Call\r\nURL:https://todo.example\r\nLOCATION:Office\r\nPERCENT-COMPLETE:40\r\nEND:VTODO\r\nEND:VCALENDAR\r\n").unwrap();
    let (_, found) = bed.read(&[path], &Kind::ALL);
    assert_eq!(found.events[0].event.notes, "URL: https://course.example/join\nATTACH: https://files.example/plan.pdf\nRDATE: 2027-01-14 17:00, 2027-01-21 17:00\nORGANIZER: Anna anna@example.org\nCATEGORIES: Training");
    assert_eq!(found.events[0].event.attendees, vec!["ben@example.org"]);
    assert_eq!(found.tasks[0].task.notes, "URL: https://todo.example\nLOCATION: Office\nPERCENT-COMPLETE: 40");
    let why: Vec<&Why> = found.left.iter().map(|l| &l.why).collect();
    assert!(why.contains(&&Why::OtherReminders) && why.contains(&&Why::NotInExport) && why.iter().any(|w| matches!(w, Why::InNotes(_))), "{why:?}");

    let b = bed.path("b.json");
    std::fs::write(&b, trello(r#"{"name":"Brush","state":"incomplete","pos":1,"due":"2027-02-03T10:00:00.000Z"}"#, r#","start":"2027-01-02T09:00:00.000Z","address":"Lake Road 4","locationName":"Boat house","url":"https://trello.example/c/1","stickers":[{"image":"star"}]"#)).unwrap();
    let (_, found) = bed.read(&[b], &Kind::ALL);
    let task = &found.tasks[0].task;
    assert_eq!(task.notes, "white\nStart: 2027-01-02\nBoat house\nLake Road 4");
    assert_eq!(task.subtasks[0].title, "Tools: Brush (2027-02-03)");
    let left: Vec<(&str, &Why)> = found.left.iter().map(|l| (l.what.as_str(), &l.why)).collect();
    assert_eq!(left, vec![("House: Ideas", &Why::EmptyList), ("House", &Why::FieldsLeft("stickers, url".into()))]);
}

/// An event with more than an event may have is there as far as it goes, or it is left out: a line of the report says which.
#[test]
fn an_event_that_is_over_a_limit_is_named_with_what_became_of_it() {
    let bed = Bed::new("limits");
    let path = bed.path("c.ics");
    let days: Vec<String> = (1..=31).chain(-31..=-1).map(|day: i32| day.to_string()).collect();
    let guests: String = (0..3_000).map(|n| format!("ATTENDEE:mailto:guest{n}@example.org\r\n")).collect();
    let events = [
        ("Long", String::from("DTSTART;VALUE=DATE:20260101\r\nDTEND;VALUE=DATE:99991231\r\n")),
        ("Often", format!("DTSTART:19000101T090000\r\nRRULE:FREQ=DAILY;COUNT=4000000000;BYMONTHDAY={}\r\n", days.join(","))),
        ("Place", format!("DTSTART:20261224T170000\r\nLOCATION:{}\r\n", "x".repeat(6_000))),
        ("Crowd", format!("DTSTART:20261224T170000\r\n{guests}")),
        ("Early", String::from("DTSTART:20261224T170000\r\nBEGIN:VALARM\r\nTRIGGER:-P500D\r\nACTION:DISPLAY\r\nEND:VALARM\r\n")),
        ("Party", String::from("DTSTART:20261224T170000\r\nDURATION:PT1H\r\n")),
    ];
    let events: String = events.iter().map(|(title, lines)| format!("BEGIN:VEVENT\r\nUID:{title}\r\nSUMMARY:{title}\r\n{lines}END:VEVENT\r\n")).collect();
    std::fs::write(&path, format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Work\r\n{events}END:VCALENDAR\r\n")).unwrap();
    let (_, found) = bed.read(&[path], &Kind::ALL);
    let titles: Vec<&str> = found.events.iter().map(|e| e.event.title.as_str()).collect();
    assert_eq!(titles, ["Often", "Place", "Crowd", "Early", "Party"]);
    for (title, why) in [("Long", Why::TooLong), ("Often", Why::FirstDateOnly), ("Place", Why::TextCut), ("Crowd", Why::GuestsLeft), ("Early", Why::NoReminder)] {
        let what = format!("Work: {title}");
        assert!(found.left.contains(&Left::one(what, why.clone())), "{title}: {:?}", found.left);
        assert_eq!(why.is_lost(), title == "Long", "{title}");
    }
}

/// Files that are small in the archive and huge in memory, or endless in time.
#[test]
fn small_files_that_would_fill_the_memory_or_take_hours_are_refused_or_quick() {
    let bed = Bed::new("heavy");
    let mut objects = br#"{"idOrganization":"o","lists":[],"cards":["#.to_vec();
    while objects.len() < 6 << 20 {
        objects.extend_from_slice(b"{},");
    }
    objects.extend_from_slice(b"0]}");
    let deep = format!("BEGIN:VCALENDAR\r\n{}", "BEGIN:X\r\n".repeat(200_000));
    let zip = bed.zip("b.zip", &[("board.json", &objects), ("deep.ics", deep.as_bytes())]);
    let (_, found) = bed.read(&[zip], &Kind::ALL);
    let left: Vec<(&str, &Why)> = found.left.iter().map(|l| (l.what.as_str(), &l.why)).collect();
    assert_eq!(left, vec![("board.json", &Why::Suspicious), ("deep.ics", &Why::Suspicious)]);
    // a note of the same kind
    let heavy = keep(2, "Heavy", "", &format!(r#","listContent":[{}{{}}]"#, "{},".repeat(1_000_000)));
    let zip = bed.zip("k.zip", &[("Takeout/Keep/heavy.json", &heavy), ("Takeout/Keep/a.json", &keep(1, "Light", "text", ""))]);
    let (_, found) = bed.read(&[zip], &[Kind::Notes]);
    assert_eq!(found.notes.len(), 1);
    assert_eq!(found.left.iter().map(|l| (l.what.as_str(), &l.why)).collect::<Vec<_>>(), vec![("Takeout/Keep/heavy.json", &Why::Suspicious)]);

    let items: Vec<String> = (0..40_000).map(|i| format!(r#"{{"id":"{i}","title":"a","parent":"{}"}}"#, if i % 2 == 1 { (i - 1).to_string() } else { String::new() })).collect();
    let json = format!(r#"{{"kind":"tasks#taskLists","items":[{{"id":"L","title":"x","items":[{}]}}]}}"#, items.join(","));
    let zip = bed.zip("t.zip", &[("Takeout/Tasks/Tasks.json", json.as_bytes())]);
    let began = std::time::Instant::now();
    let (_, found) = bed.read(&[zip], &[Kind::Tasks]);
    assert_eq!(found.tasks.len(), 20_000);
    // it took minutes when every task looked at every other one
    assert!(began.elapsed().as_secs() < 20, "{:?}", began.elapsed());
}

/// Claim: every entry of an export ends as an item, as part of one, or as a line. The entries that may be folded into another one are listed here.
#[test]
fn every_entry_of_an_export_is_accounted_for() {
    use crate::{model::Body, testing::{borrowed, takeout}};
    let bed = Bed::new("account");
    let mut files = takeout();
    files.push(("Takeout/Google Notizen/broken.json", b"{\"isTrashed\":false,\"isPinned\":false,".to_vec()));
    files.push(("Takeout/Kontakte/leer.vcf", b"nothing".to_vec()));
    files.push(("Takeout/Kalender/leer.ics", b"BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n".to_vec()));
    files.push(("Takeout/Drive/a.vcf", b"BEGIN:VCARD\r\nFN:X\r\nEND:VCARD\r\n".to_vec()));
    files.push(("Takeout/Drive/metadata.json", br#"{"title":"x","date":{"timestamp":"1"}}"#.to_vec()));
    let zip = bed.zip("t.zip", &borrowed(&files));
    let (bundle, found) = bed.read(&[zip], &Kind::ALL);
    let mut of: std::collections::HashSet<usize> = std::collections::HashSet::new();
    let bodies = found.files.iter().map(|f| &f.body).chain(found.notes.iter().flat_map(|n| n.assets.iter().map(|a| &a.body)));
    of.extend(bodies.filter_map(|b| if let Body::Entry { index, .. } = b { Some(*index) } else { None }));
    let folded = [
        "Shopping.json", "Packing.json", // the two notes
        "Shopping.html", // the same note a second time
        "Old.json", // in the trash: counted
        "Tasks.json", "Alle Kontakte.vcf", "Freunde.vcf", "Familie.ics", // their items
        "IMG_2.jpg.supplemental-metadata.json", // it says the date, and that is the file's
        "Takeout/Google Fotos/Sommer 2023_ am See/metadata.json", // it says the title, and that is the folder's
    ];
    for (n, entry) in bundle.entries().iter().enumerate() {
        let accounted = of.contains(&n) || found.left.iter().any(|l| l.what == entry.path) || folded.iter().any(|f| entry.path.ends_with(f));
        assert!(accounted, "{} went without a word", entry.path);
    }
    // and the list of the folded ones hides nothing that is a file of its own
    assert_eq!(found.files.iter().filter(|f| f.name.ends_with(".vcf") || f.name == "metadata.json").count(), 2);
}
