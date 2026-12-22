//! More ways to lose something, found by the second look of 22 December 2026 (go-live/landing/drain-4-c342af25fc.md).
use std::{
    io::Read,
    sync::{atomic::{AtomicUsize, Ordering}, Arc},
};

use azul_appkit::job::{Board, Token};
use azul_storage::{Drive, DriveError, Precondition};

use crate::{
    model::{Body, Kind, Left, Why},
    plan::{plan, Failed, Places, Plan},
    report,
    run::{apply, runs, undo, Ended, Outcome},
    testing::{borrowed, takeout, Bed},
};

/// The program ends at the n-th new file.
struct Dies {
    inner: Arc<dyn Drive>,
    left: AtomicUsize,
}
impl azul_storage::DriveDelegate for Dies {
    fn below(&self) -> &dyn Drive {
        &*self.inner
    }
    fn put_from_if(&self, key: &str, body: &mut dyn Read, c: &Precondition) -> Result<Option<String>, DriveError> {
        assert!(self.left.load(Ordering::SeqCst) > 0, "killed");
        self.left.fetch_sub(1, Ordering::SeqCst);
        self.inner.put_from_if(key, body, c)
    }
}
azul_storage::delegate_drive!(Dies);

fn keep(n: u64, title: &str, text: &str, extra: &str) -> Vec<u8> {
    format!(r#"{{"color":"DEFAULT","isTrashed":false,"isPinned":false,"isArchived":false,"textContent":"{text}","title":"{title}","createdTimestampUsec":{},"userEditedTimestampUsec":1766000000000000{extra}}}"#, 1_765_000_000_000_000 + n).into_bytes()
}

fn go(bed: &Bed, path: &std::path::Path, kinds: &[Kind], copies: bool) -> Outcome {
    let (mut bundle, plan) = bed.plan(&[path.to_path_buf()], kinds);
    apply(&plan, &mut bundle, &bed.places, "test", copies, &Token::free()).unwrap()
}

/// A note as the extension writes it, in the folder of a run.
fn note(bed: &Bed, dir: &str, id: &str, body: &str, more: &str, files: &[(&str, &str, &[u8])]) {
    let at = bed.path(dir);
    std::fs::create_dir_all(at.join("files")).unwrap();
    let list: Vec<String> = files.iter().map(|(src, name, _)| format!(r#"{{"src":"{src}","file":"files/{name}"}}"#)).collect();
    std::fs::write(at.join(format!("{id}.note.json")), format!(r#"{{"source":"icloud-notes","id":"{id}","title":"Trip","folder":"",{more}"bodyHtml":{},"files":[{}]}}"#, serde_json::to_string(body).unwrap(), list.join(","))).unwrap();
    for (_, name, bytes) in files {
        std::fs::write(at.join("files").join(name), bytes).unwrap();
    }
}

fn texts(plan: &Plan) -> Vec<String> {
    plan.items.iter().map(|i| if let Some(Body::Bytes(b)) = i.writes.last().map(|w| &w.body) { String::from_utf8_lossy(b).into_owned() } else { String::new() }).collect()
}

fn has(left: &[Left], what: &str, why: &Why) -> bool {
    left.iter().any(|l| l.what == what && l.why == *why)
}

#[test]
fn a_moved_note_stays_and_the_undo_says_so() {
    for pic in ["", r#","attachments":[{"filePath":"p.jpg","mimetype":"image/jpeg"}]"#] {
        let bed = Bed::new("moved");
        let zip = bed.zip("k.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "text", pic)), ("Takeout/Keep/b.json", &keep(2, "B", "b", "")), ("Takeout/Keep/p.jpg", b"the picture")]);
        let out = go(&bed, &zip, &[Kind::Notes], false);
        for f in bed.files("data") {
            if f.contains("/assets/") || bed.text("data", &f).contains("Trip") {
                bed.places.data.rename(&f, &f.replace("notes/Google Keep/", "notes/Travel/")).unwrap();
            }
        }
        let undone = undo(&bed.places, "test", &out.run.id, &Token::free()).unwrap();
        assert_eq!((undone.removed, undone.gone), (1, 0));
        assert_eq!(undone.kept, vec![Left::one("Trip", Why::ChangedSince)]);
        assert!(bed.files("data").iter().any(|f| f.starts_with("notes/Travel/") && f.ends_with(".md")));
    }
}

#[test]
fn a_date_the_page_says_in_words_is_in_the_note_and_named() {
    let bed = Bed::new("words");
    note(&bed, "run", "n-1", "<div>Trip</div><div>text</div>", r#""created":"Yesterday, 10:32","modified":"2025-12-19T10:32:00Z","#, &[]);
    let (_, found) = bed.read(&[bed.path("run")], &[Kind::Notes]);
    assert_eq!(found.notes[0].markdown, "text\n\nCreated: Yesterday, 10:32");
    assert_eq!(found.notes[0].modified, Some(1_766_140_320));
    assert!(has(&found.left, "Trip", &Why::DateAsText));
}

#[test]
fn of_two_runs_the_later_one_has_the_newer_text() {
    let old = ("<div>Trip</div><div>OLD text</div><img src=\"blob:x/1\">", [("blob:x/1", "n-1-1.png", b"PICTURE".as_slice())]);
    for (what, first, second) in [
        ("dates in words", r#""modified":"Monday","#, r#""modified":"Tuesday","#),
        ("dates", r#""modified":"2025-12-01T09:00:00Z","#, r#""modified":"2025-12-09T09:00:00Z","#),
        ("the moment of the copy", r#""modified":"2025-11-01T09:00:00Z","copied":"2025-12-01T09:00:00Z","#, r#""modified":"2025-11-01T09:00:00Z","copied":"2025-12-09T09:00:00Z","#),
    ] {
        let bed = Bed::new("newer");
        note(&bed, "Drain/icloud-notes/20251201-090000", "n-1", old.0, first, &old.1);
        note(&bed, "Drain/icloud-notes/20251209-090000", "n-1", "<div>Trip</div><div>NEW text</div>", second, &[]);
        let (_, plan) = bed.plan(&[bed.path("Drain")], &[Kind::Notes]);
        let texts = texts(&plan);
        assert!(texts.len() == 1 && texts[0].contains("NEW text"), "{what}: {texts:?}");
        assert!(has(&plan.left, "Trip", &Why::OlderCopy), "{what}: {:?}", plan.left);
    }
    // nothing says which one is newer: both are taken
    let bed = Bed::new("nobody-knows");
    note(&bed, "one", "n-1", old.0, "", &old.1);
    note(&bed, "two", "n-1", "<div>Trip</div><div>NEW text</div>", "", &[]);
    let (_, plan) = bed.plan(&[bed.path("one"), bed.path("two")], &[Kind::Notes]);
    assert_eq!(texts(&plan).len(), 2);
    assert!(!plan.left.iter().any(|l| l.why == Why::OlderCopy), "{:?}", plan.left);
}

#[test]
fn a_note_without_an_id_is_what_stands_in_it() {
    let words = r#""idFrom":"words","#;
    let bed = Bed::new("no-id");
    // the row said "10:32" on the day and "Yesterday" after it
    note(&bed, "Drain/icloud-notes/1", "t1abc", "<div>Trip</div><div>text</div>", words, &[]);
    note(&bed, "Drain/icloud-notes/2", "t9xyz", "<div>Trip</div><div>text</div>", words, &[]);
    let (_, plan) = bed.plan(&[bed.path("Drain")], &[Kind::Notes]);
    assert_eq!((plan.count(Kind::Notes).new, plan.left.clone()), (1, vec![Left::one("AzNotes", Why::TwiceInExport)]));
    // two notes whose rows say the same
    let bed = Bed::new("one-id");
    note(&bed, "Drain/icloud-notes/1", "t5", "<div>the car</div>", &format!(r#"{words}"modified":"2025-12-01T09:00:00Z","#), &[]);
    note(&bed, "Drain/icloud-notes/2", "t5", "<div>the house</div>", &format!(r#"{words}"modified":"2025-12-02T09:00:00Z","#), &[]);
    let (_, plan) = bed.plan(&[bed.path("Drain")], &[Kind::Notes]);
    assert_eq!((plan.count(Kind::Notes).new, plan.left.len()), (2, 0), "{:?}", plan.left);
}

#[test]
fn what_the_extension_says_of_a_note_is_named() {
    let bed = Bed::new("said");
    note(
        &bed,
        "run",
        "n-1",
        "<div>Trip</div><noscript><img src=\"blob:x/1\"></noscript><pre>code <a download=\"b.pdf\" href=\"blob:x/2\">b.pdf</a></pre><video src=\"/film.mp4\"></video><audio><source src=\"/voice.m4a\"></audio><iframe src=\"https://map.example/x\"></iframe>",
        r#""empty":true,"unchecked":true,"missing":[{"src":"/film.mp4","name":"a film","reason":"larger than 40 MB"},{"src":null,"name":"a drawing","reason":"no address"}],"#,
        &[("blob:x/1", "n-1-1.png", b"PICTURE"), ("blob:x/2", "n-1-2.pdf", b"PDF"), ("/voice.m4a", "n-1-3.m4a", b"VOICE")],
    );
    let (_, found) = bed.read(&[bed.path("run")], &Kind::ALL);
    let one = &found.notes[0];
    assert_eq!(one.assets.len(), 3, "{one:?}");
    assert!(one.markdown.contains("[voice.m4a](") && one.markdown.contains("[x](https://map.example/x)"), "{}", one.markdown);
    let mut left: Vec<(&str, &Why)> = found.left.iter().map(|l| (l.what.as_str(), &l.why)).collect();
    left.sort();
    assert_eq!(left, vec![
        ("Trip", &Why::NoText),
        ("Trip", &Why::NotCompared),
        ("Trip: a drawing", &Why::NotSaved("no address".into())),
        ("Trip: a film", &Why::NotSaved("larger than 40 MB".into())),
    ]);
}

#[test]
fn every_field_of_a_calendar_file_is_read_in_the_notes_or_named() {
    let bed = Bed::new("fields-2");
    let path = bed.path("c.ics");
    std::fs::write(&path, "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Work\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTAMP:20260101T000000Z\r\nDTSTART:20261224T170000\r\nDTEND:20261224T180000\r\nSUMMARY:Call\r\nX-GOOGLE-CONFERENCE:https://meet.example/abc-defg\r\nCONFERENCE;VALUE=URI:https://conf.example/9\r\nCLASS:PRIVATE\r\nSTATUS:TENTATIVE\r\nTRANSP:TRANSPARENT\r\nPRIORITY:1\r\nCOLOR:red\r\nX-ALT-DESC;FMTTYPE=text/html:<b>only here</b>\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:e2\r\nDTSTART:20261225T170000\r\nDTEND:20261225T180000\r\nSUMMARY:Plain\r\nCLASS:PUBLIC\r\nSTATUS:CONFIRMED\r\nTRANSP:OPAQUE\r\nPRIORITY:0\r\nEND:VEVENT\r\nBEGIN:VTODO\r\nUID:t1\r\nSUMMARY:Tax\r\nDTSTART:20270101T090000\r\nDUE:20270131T090000\r\nEND:VTODO\r\nBEGIN:VTODO\r\nUID:t2\r\nSUMMARY:Collect receipts\r\nDTSTART:20270102T090000\r\nRELATED-TO;RELTYPE=PARENT:t1\r\nEND:VTODO\r\nEND:VCALENDAR\r\n").unwrap();
    let (_, found) = bed.read(&[path], &Kind::ALL);
    assert_eq!(found.events[0].event.notes, "X-GOOGLE-CONFERENCE: https://meet.example/abc-defg\nCONFERENCE: https://conf.example/9");
    let named: Vec<&Why> = found.left.iter().map(|l| &l.why).filter(|w| matches!(w, Why::FieldsLeft(_))).collect();
    assert_eq!(named, vec![&Why::FieldsLeft("CLASS, COLOR, DTSTART, PRIORITY, RELATED-TO, STATUS, TRANSP, X-ALT-DESC".into())]);
    assert_eq!(found.left.iter().find(|l| matches!(l.why, Why::FieldsLeft(_))).map(|l| l.count), Some(1));
}

#[test]
fn a_label_and_a_pin_added_at_the_service_are_named() {
    let bed = Bed::new("labels");
    let one = bed.zip("a.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "text", r#","labels":[{"name":"Old"}]"#))]);
    go(&bed, &one, &[Kind::Notes], false);
    assert_eq!(bed.plan(&[one], &[Kind::Notes]).1.left, vec![]);
    let new = String::from_utf8(keep(1, "Trip", "text", r#","labels":[{"name":"Old"},{"name":"Italy"}]"#)).unwrap().replace(r#""isPinned":false"#, r#""isPinned":true"#);
    let two = bed.zip("b.zip", &[("Takeout/Keep/a.json", new.as_bytes())]);
    let (_, plan) = bed.plan(&[two], &[Kind::Notes]);
    assert_eq!((plan.count(Kind::Notes).same, plan.left), (1, vec![Left::one("Trip", Why::FieldsLeft("Italy, pinned".into()))]));
}

#[test]
fn the_report_says_what_came_as_a_copy() {
    let bed = Bed::new("copies");
    go(&bed, &bed.zip("a.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "text", "")), ("Takeout/Keep/b.json", &keep(2, "Same", "b", ""))]), &[Kind::Notes], false);
    let zip = bed.zip("b.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "new text", "")), ("Takeout/Keep/b.json", &keep(2, "Same", "b", ""))]);
    for copies in [false, true] {
        let (mut bundle, plan) = bed.plan(std::slice::from_ref(&zip), &[Kind::Notes]);
        let out = apply(&plan, &mut bundle, &bed.places, "test", copies, &Token::free()).unwrap();
        let said = report::text(&plan, Some(&out), &|t| t.to_string());
        let (copied, there) = (said.find("azimport-report-copies"), said.find("azimport-report-there").unwrap());
        assert_eq!(copied.is_some(), copies, "{said}");
        assert_eq!(said.find("  Trip").unwrap() < there, copies, "{said}");
        assert!(said.find("  Same").unwrap() > there, "{said}");
    }
}

#[test]
fn a_stop_before_the_first_item_leaves_no_list_and_no_calendar() {
    let bed = Bed::new("nothing");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let (mut bundle, plan) = bed.plan(&[zip], &[Kind::Tasks, Kind::Events]);
    let board = Board::default();
    let (id, token) = board.start("kit-job-importing", "t.zip", None);
    board.cancel(id);
    let out = apply(&plan, &mut bundle, &bed.places, "test", false, &token).unwrap();
    assert_eq!((out.total(), out.run.ended), (0, Ended::Stopped));
    assert_eq!(bed.files("data"), Vec::<String>::new());
}

/// A file of a folder has no checksum until it is read: a crash must not leave files nobody can tell from the person's own.
#[test]
fn an_import_from_a_folder_that_dies_can_be_undone() {
    let bed = Bed::new("folder-dies");
    let dir = bed.path("Unpacked/Takeout/Drive");
    std::fs::create_dir_all(&dir).unwrap();
    for n in 0..20 {
        std::fs::write(dir.join(format!("{n:02}.txt")), format!("content {n}")).unwrap();
    }
    let places = Places { documents: Some(Arc::new(Dies { inner: bed.places.documents.clone().unwrap(), left: AtomicUsize::new(12) })), ..bed.places.clone() };
    let (mut bundle, found) = bed.read(&[bed.path("Unpacked")], &[Kind::Files]);
    let p = plan(found, &mut bundle, &[Kind::Files], &places, &Token::free()).unwrap();
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(&p, &mut bundle, &places, "test", false, &Token::free()))).is_err());
    assert_eq!(bed.files("documents").len(), 12);
    let run = runs(&bed.places, "test")[0].clone();
    let undone = undo(&bed.places, "test", &run.id, &Token::free()).unwrap();
    assert_eq!((undone.removed, undone.kept.len(), bed.files("documents").len()), (12, 0, 0));
}

#[test]
fn a_damaged_journal_does_not_hold_up_a_new_import_and_nothing_older_is_undone_past_it() {
    let bed = Bed::new("damaged-head");
    let import = |n: u64, name: &str| go(&bed, &bed.zip(&format!("{name}.zip"), &[(&format!("Takeout/Keep/{name}.json"), &keep(n, name, name, ""))]), &[Kind::Notes], false);
    let (first, second) = (import(1, "a"), import(2, "b"));
    let head = format!("imports/test/{}/run.json", second.run.id);
    bed.places.data.put(&head, b"").unwrap();
    let third = import(3, "c");
    assert!(third.run.id > second.run.id, "a later import has a later name, also in the same second");
    assert_eq!((third.total(), third.left.len()), (1, 1));
    assert!(third.left[0].what == head && matches!(third.left[0].why, Why::Unreadable(_)), "{:?}", third.left);
    // what the damaged one wrote nobody knows: it may be the first one's note, written again
    assert!(undo(&bed.places, "test", &first.run.id, &Token::free()).is_err());
    assert_eq!(undo(&bed.places, "test", &third.run.id, &Token::free()).unwrap().removed, 1);
    assert_eq!(bed.files("data").len(), 2);
}

#[test]
fn a_notion_page_in_a_folder_leaves_the_other_pages_alone() {
    let bed = Bed::new("mixed");
    let id = "0123456789abcdef0123456789abcdef";
    let dir = bed.path("Notes");
    std::fs::create_dir_all(dir.join("Recipes")).unwrap();
    std::fs::create_dir_all(dir.join(format!("Page {id}"))).unwrap();
    std::fs::write(dir.join(format!("Page {id}.md")), "# Page\n\nx").unwrap();
    std::fs::write(dir.join(format!("Page {id}/table.csv")), "a,b").unwrap();
    for n in ["Soup", "Bread"] {
        std::fs::write(dir.join(format!("Recipes/{n}.md")), format!("# {n}\n\ntext")).unwrap();
    }
    let (_, found) = bed.read(&[dir], &[Kind::Notes, Kind::Files]);
    let mut titles: Vec<&str> = found.notes.iter().map(|n| n.title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(titles, vec!["Bread", "Page", "Soup"]);
    assert_eq!(found.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["table.csv"]);
}

// ---- found by the third look (go-live/landing/drain-5-4ba973151e.md) ----

#[test]
fn notes_that_hold_only_a_picture_are_as_many_as_there_are_pictures() {
    for more in ["", r#""modified":"2025-12-0NT09:00:00Z","#] {
        let bed = Bed::new("photos");
        for n in 1..=3 {
            let file = format!("t1-{n}-1.png");
            let bytes = format!("PHOTO {n}");
            let more = format!(r#"{}"idFrom":"words","copied":"2026-12-21T23:58:3{n}.000Z","#, more.replace('N', &n.to_string()));
            note(&bed, "Drain/icloud-notes/20261221-235800", &format!("t1-{n}"), "<img src=\"/p.png\">", &more, &[("/p.png", &file, bytes.as_bytes())]);
        }
        let (_, plan) = bed.plan(&[bed.path("Drain")], &[Kind::Notes]);
        assert_eq!((plan.count(Kind::Notes).new, plan.left), (3, vec![]), "{more}");
    }
}

#[test]
fn a_copy_without_its_text_never_takes_the_place_of_a_whole_one() {
    for (first, second) in [("", r#""empty":true,"#), (r#""empty":true,"#, ""), ("", r#""unchecked":true,"#), (r#""unchecked":true,"#, r#""empty":true,"#)] {
        let bed = Bed::new("empty-copy");
        let body = |more: &str| if more.contains("empty") { "" } else { "<div>Trip</div><div>three pages of text</div>" };
        note(&bed, "Drain/icloud-notes/20251220-090000", "n-1", body(first), first, &[]);
        note(&bed, "Drain/icloud-notes/20251221-090000", "n-1", body(second), second, &[]);
        let (_, plan) = bed.plan(&[bed.path("Drain")], &[Kind::Notes]);
        let texts = texts(&plan);
        assert!(texts.len() == 1 && texts[0].contains("three pages of text"), "{first} {second}: {texts:?}");
        assert!(has(&plan.left, "Trip", &Why::BetterCopy) || (first.is_empty() && second.contains("unchecked")), "{:?}", plan.left);
        assert!(!has(&plan.left, "Trip", &Why::OlderCopy), "{:?}", plan.left);
    }
}

#[test]
fn notes_with_one_text_are_named_as_the_extension_says() {
    let bed = Bed::new("same-text");
    note(&bed, "run", "n-1", "<div>Un instant</div>", r#""moving":true,"#, &[]);
    std::fs::write(bed.path("run/drain.json"), r#"{"format":"azlin.drain","version":1,"service":"iCloud Notes","total":1,"done":1,"files":[{"name":"n-1.note.json"}],"failed":[],"same":[{"id":"n-1","title":"Trip"},{"id":"n-2","title":"Other"}]}"#).unwrap();
    let (_, found) = bed.read(&[bed.path("run")], &[Kind::Notes]);
    assert!(has(&found.left, "iCloud Notes: Trip", &Why::SameText) && has(&found.left, "iCloud Notes: Other", &Why::SameText) && has(&found.left, "Trip", &Why::StillChanging), "{:?}", found.left);
    assert!(found.left.iter().all(|l| !l.why.is_lost()));
}

/// An import that was cut off, as it stands there afterwards.
fn cut_off(bed: &Bed) -> (std::path::PathBuf, String) {
    let zip = bed.zip("k.zip", &[("Takeout/Keep/a.json", &keep(1, "A", "a", "")), ("Takeout/Keep/b.json", &keep(2, "B", "b", ""))]);
    let run = go(bed, &zip, &[Kind::Notes], false).run.id;
    let dir = bed.path(&format!("data/imports/test/{run}"));
    for (file, from, to) in [("run.json", "\"done\"", "\"running\""), ("00000.json", "\"settled\":true", "\"settled\":false")] {
        let text = std::fs::read_to_string(dir.join(file)).unwrap();
        assert!(text.contains(from), "{text}");
        std::fs::write(dir.join(file), text.replace(from, to)).unwrap();
    }
    (dir, run)
}

#[test]
fn a_damaged_part_of_an_import_that_was_cut_off_does_not_hold_up_the_next() {
    let bed = Bed::new("damaged-part");
    let (dir, run) = cut_off(&bed);
    std::fs::write(dir.join("00000.json"), b"").unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7_200);
    for file in std::fs::read_dir(&dir).unwrap().flatten() {
        std::fs::File::options().write(true).open(file.path()).unwrap().set_modified(old).unwrap();
    }
    let next = go(&bed, &bed.zip("c.zip", &[("Takeout/Keep/c.json", &keep(3, "C", "c", ""))]), &[Kind::Notes], false);
    assert_eq!((next.total(), next.left.len()), (1, 1), "{:?}", next.left);
    assert!(next.left[0].what.contains(&run) && matches!(next.left[0].why, Why::Unreadable(_)));
    let before = bed.files("data");
    assert!(matches!(undo(&bed.places, "test", &run, &Token::free()), Err(Failed::Data(_))));
    assert_eq!(bed.files("data"), before);
    assert_eq!(undo(&bed.places, "test", &next.run.id, &Token::free()).unwrap().removed, 1);
}

#[test]
fn an_import_that_runs_on_another_computer_is_not_undone_here() {
    let bed = Bed::new("runs-there");
    let (_, run) = cut_off(&bed);
    let before = bed.files("data");
    assert_eq!(undo(&bed.places, "test", &run, &Token::free()).unwrap_err(), Failed::Busy);
    assert_eq!(bed.files("data"), before);
}

#[test]
fn a_label_with_a_comma_is_one_label() {
    let bed = Bed::new("comma");
    let zip = bed.zip("a.zip", &[("Takeout/Keep/a.json", &keep(1, "Trip", "text", r#","labels":[{"name":"Rome, Italy"},{"name":"a \"b\""}]"#))]);
    go(&bed, &zip, &[Kind::Notes], false);
    let (_, plan) = bed.plan(&[zip], &[Kind::Notes]);
    assert_eq!((plan.count(Kind::Notes).same, plan.left), (1, vec![]));
}

// ---- found by the review of the command in the apps (go-live/landing/drain-apps-2.md) ----

const CALENDAR: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Work\r\nBEGIN:VEVENT\r\nUID:series@service\r\nDTSTART:20261224T170000\r\nDTEND:20261224T180000\r\nRRULE:FREQ=WEEKLY\r\nSUMMARY:Course\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:series@service\r\nRECURRENCE-ID:20261231T170000\r\nDTSTART:20261230T170000\r\nDTEND:20261230T180000\r\nSUMMARY:Course, a day earlier\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:other-id\r\nDTSTART:20261225T090000\r\nDTEND:20261225T100000\r\nSUMMARY:Breakfast\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:new\r\nDTSTART:20261226T090000\r\nDTEND:20261226T100000\r\nSUMMARY:Walk\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

#[test]
fn what_an_account_shows_already_is_not_imported_beside_it() {
    let mut bed = Bed::new("account-events");
    let path = bed.path("c.ics");
    std::fs::write(&path, CALENDAR).unwrap();
    let (_, plan) = bed.plan(std::slice::from_ref(&path), &[Kind::Events]);
    assert_eq!(plan.count(Kind::Events).new, 4, "without an account");
    let (_, found) = bed.read(std::slice::from_ref(&path), &[Kind::Events]);
    let shown = |uid: &str| found.events.iter().find(|e| e.event.uid == uid).unwrap().event.to_event("0b0d0d5e-0000-4000-8000-000000000001", "").unwrap();
    // the account has the series under its UID, and the breakfast under another one
    let breakfast = azcal_core::event::Event { uid: "its-own".into(), ..shown("other-id") };
    bed.places.shown.events = Arc::new(vec![shown("series@service"), breakfast]);
    let (mut bundle, plan) = bed.plan(&[path], &[Kind::Events]);
    let count = plan.count(Kind::Events);
    assert_eq!((count.new, count.same, count.likely, count.changed), (1, 2, 1, 0), "{:?}", plan.items.iter().map(|i| (&i.title, &i.state)).collect::<Vec<_>>());
    let out = apply(&plan, &mut bundle, &bed.places, "test", false, &Token::free()).unwrap();
    assert_eq!(out.total(), 1);
    assert_eq!(bed.files("data").iter().filter(|f| f.starts_with("events/")).count(), 1);
}

#[test]
fn a_person_of_an_account_is_not_imported_beside_it() {
    let mut bed = Bed::new("account-contacts");
    let card = |uid: &str, name: &str, mail: &str| format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nN:{};{};;;\r\nEMAIL:{mail}\r\nEND:VCARD\r\n", name.split(' ').next_back().unwrap(), name.split(' ').next().unwrap());
    let path = bed.path("all.vcf");
    std::fs::write(&path, [card("one", "Anna Berg", "anna@example.org"), card("two", "Ben Tal", "ben@new.example.org"), card("three", "Cleo See", "cleo@example.org")].concat()).unwrap();
    let there = [card("one", "Anna Berg", "anna@example.org"), card("two", "Benjamin Tal", "ben@old.example.org")].concat();
    bed.places.shown.contacts = Arc::new(azcontacts_core::contact::parse_vcf(&there).0);
    assert_eq!(bed.places.shown.contacts.len(), 2);
    let (mut bundle, plan) = bed.plan(&[path], &[Kind::Contacts]);
    let count = plan.count(Kind::Contacts);
    assert_eq!((count.new, count.same, count.likely, count.changed), (1, 1, 1, 0));
    // as a copy the second one gets a file of its own id: the one of the account is the account's
    let out = apply(&plan, &mut bundle, &bed.places, "test", true, &Token::free()).unwrap();
    assert_eq!(out.total(), 2);
    assert!(!bed.files("data").iter().any(|f| f == "contacts/two.vcf"), "{:?}", bed.files("data"));
}

#[test]
fn an_undo_says_which_files_of_the_app_are_gone() {
    let bed = Bed::new("undone-files");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let out = go(&bed, &zip, &[Kind::Tasks, Kind::Events], false);
    let before = bed.files("data");
    let mut undone = undo(&bed.places, "test", &out.run.id, &Token::free()).unwrap();
    undone.files.sort();
    assert_eq!((undone.files, bed.files("data")), (before, Vec::<String>::new()));
}

/// AzDrive imports pictures, the person deletes them, AzPhoto imports them again: the undo of the first import leaves the second one's.
#[test]
fn an_undo_leaves_the_pictures_another_app_imported_since() {
    let bed = Bed::new("two-apps");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let import = |app: &str| {
        let (mut bundle, plan) = bed.plan(std::slice::from_ref(&zip), &[Kind::Pictures]);
        apply(&plan, &mut bundle, &bed.places, app, false, &Token::free()).unwrap()
    };
    let first = import("drive");
    let pictures = bed.files("pictures");
    assert!(!pictures.is_empty());
    for key in &pictures {
        bed.places.pictures.as_ref().unwrap().delete(key).unwrap();
    }
    let second = import("photo");
    assert_eq!(bed.files("pictures"), pictures);
    let undone = undo(&bed.places, "drive", &first.run.id, &Token::free()).unwrap();
    assert_eq!((undone.removed, bed.files("pictures")), (0, pictures));
    assert!(undone.kept.iter().all(|l| l.why == Why::LaterImport));
    assert!(undo(&bed.places, "photo", &second.run.id, &Token::free()).unwrap().removed > 0);
}
