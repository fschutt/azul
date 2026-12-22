use super::*;
use crate::{
    run,
    testing::{borrowed, takeout, Bed},
};

const NOTES: [Kind; 1] = [Kind::Notes];
const APPS: [Kind; 4] = [Kind::Notes, Kind::Tasks, Kind::Contacts, Kind::Events];

fn import(bed: &Bed, name: &str, kinds: &[Kind], copies: bool) -> (Plan, run::Outcome) {
    let (mut bundle, plan) = bed.plan(&[bed.path(name)], kinds);
    let outcome = run::apply(&plan, &mut bundle, &bed.places, "test", copies, &Token::free()).unwrap();
    (plan, outcome)
}

fn count(new: usize, same: usize, changed: usize, likely: usize) -> Count {
    Count { new, same, changed, likely }
}

#[test]
fn a_second_import_of_the_same_export_finds_everything_there() {
    let bed = Bed::new("again");
    bed.zip("t.zip", &borrowed(&takeout()));
    let (plan, outcome) = import(&bed, "t.zip", &Kind::ALL, false);
    assert_eq!(plan.count(Kind::Notes), count(2, 0, 0, 0));
    assert_eq!(plan.count(Kind::Tasks), count(3, 0, 0, 0));
    assert_eq!(plan.count(Kind::Contacts), count(2, 0, 0, 0));
    assert_eq!(plan.count(Kind::Events), count(2, 0, 0, 0));
    assert_eq!(plan.count(Kind::Pictures), count(3, 0, 0, 0), "the picture that is in an album and in its year once, its information once, the other picture");
    assert_eq!(plan.count(Kind::Files), count(4, 0, 0, 0));
    assert_eq!(outcome.total(), 16);
    assert!(outcome.left.is_empty(), "{:?}", outcome.left);
    let before = bed.snapshot();
    let (plan, outcome) = import(&bed, "t.zip", &Kind::ALL, true);
    for kind in Kind::ALL {
        let c = plan.count(kind);
        assert_eq!((c.new, c.changed, c.likely), (0, 0, 0), "{kind:?}");
        assert!(c.same > 0, "{kind:?}");
    }
    assert_eq!(outcome.total(), 0);
    assert_eq!(bed.snapshot(), before);
}

#[test]
fn a_note_is_a_file_of_aznotes_with_its_pictures() {
    let bed = Bed::new("note");
    bed.zip("t.zip", &borrowed(&takeout()));
    import(&bed, "t.zip", &NOTES, false);
    let id = stable_id("note", Service::GoogleKeep, "1765000000000000");
    let archived = stable_id("note", Service::GoogleKeep, "1765000001000000");
    let mut files = vec![format!("notes/Google Keep/{id}.md"), format!("notes/Google Keep/{id}/assets/1-pic1.jpeg"), format!("notes/Google Keep/Archive/{archived}.md")];
    files.sort();
    assert_eq!(bed.files("data"), files);
    assert_eq!(
        bed.text("data", &format!("notes/Google Keep/{id}.md")),
        format!("---\ntitle: \"Shopping\"\ntags: [\"home stuff\"]\npinned: true\ncreated: 2025-12-06T05:46:40Z\nmodified: 2025-12-17T19:33:20Z\nsource: google-keep\n---\n\n# Shopping\n\nMilk\n\nEggs \\*fresh\\*\n\n![pic1.jpeg]({id}/assets/1-pic1.jpeg)\n\n[Shop](https://shop.example/a)\n")
    );
    assert_eq!(bed.text("data", &format!("notes/Google Keep/{id}/assets/1-pic1.jpeg")), "JPEG-one");
}

#[test]
fn an_edited_note_is_kept_and_the_old_one_comes_only_as_a_copy() {
    let bed = Bed::new("edited");
    bed.zip("t.zip", &borrowed(&takeout()));
    import(&bed, "t.zip", &NOTES, false);
    let key = format!("notes/Google Keep/{}.md", stable_id("note", Service::GoogleKeep, "1765000000000000"));
    let edited = bed.text("data", &key).replace("Milk", "Oat milk");
    bed.places.data.put(&key, edited.as_bytes()).unwrap();
    let (plan, outcome) = import(&bed, "t.zip", &NOTES, false);
    assert_eq!(plan.count(Kind::Notes), count(0, 1, 1, 0));
    assert_eq!(outcome.total(), 0);
    assert_eq!(bed.text("data", &key), edited, "the edit stands");
    let (_, outcome) = import(&bed, "t.zip", &NOTES, true);
    assert_eq!(outcome.total(), 1);
    assert_eq!(bed.text("data", &key), edited);
    // the copy is found again: it is not made a second time
    let (plan, outcome) = import(&bed, "t.zip", &NOTES, true);
    assert_eq!((plan.count(Kind::Notes), outcome.total()), (count(0, 2, 0, 0), 0));
}

#[test]
fn a_note_in_the_trash_or_another_notebook_is_found_there() {
    let bed = Bed::new("moved");
    bed.zip("t.zip", &borrowed(&takeout()));
    import(&bed, "t.zip", &NOTES, false);
    let id = stable_id("note", Service::GoogleKeep, "1765000000000000");
    bed.places.data.rename(&format!("notes/Google Keep/{id}.md"), &format!("notes/.trash/Google Keep/{id}.md")).unwrap();
    let (plan, _) = import(&bed, "t.zip", &NOTES, false);
    assert_eq!(plan.count(Kind::Notes).new, 0);
}

#[test]
fn the_same_text_under_another_id_is_a_possible_duplicate() {
    let bed = Bed::new("likely");
    bed.zip("t.zip", &borrowed(&takeout()));
    // AzNotes writes a list with other marks and spaces
    bed.places.data.put("notes/Home/mine.md", b"---\ntitle: Packing\n---\n\n# Packing\n\n- [x]  Socks\n- [ ] Book\n").unwrap();
    let (plan, _) = import(&bed, "t.zip", &NOTES, false);
    assert_eq!(plan.count(Kind::Notes), count(1, 0, 0, 1));
}

#[test]
fn a_person_who_is_there_is_a_possible_duplicate_and_is_not_touched() {
    let bed = Bed::new("person");
    bed.zip("t.zip", &borrowed(&takeout()));
    let mine = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:mine\r\nFN:Anna B.\r\nN:B.;Anna;;;\r\nTEL;TYPE=cell:0151 0000004\r\nNOTE:sister\r\nEND:VCARD\r\n";
    bed.places.data.put("contacts/mine.vcf", mine.as_bytes()).unwrap();
    let (plan, _) = import(&bed, "t.zip", &APPS, false);
    assert_eq!(plan.count(Kind::Contacts), count(1, 0, 0, 1));
    assert!(plan.left.contains(&Left::many("AzContacts", Why::TwiceInExport, 1)));
    assert_eq!(bed.text("data", "contacts/mine.vcf"), mine);
}

#[test]
fn a_task_done_since_is_changed_not_overwritten() {
    let bed = Bed::new("task");
    bed.zip("t.zip", &borrowed(&takeout()));
    import(&bed, "t.zip", &[Kind::Tasks], false);
    let loaded = task_store::load_all(&*bed.places.data).unwrap();
    assert!(loaded.skipped.is_empty(), "{:?}", loaded.skipped);
    assert_eq!(loaded.lists.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), vec!["Home"]);
    let mut rent = loaded.tasks.iter().find(|t| t.title == "Rent").unwrap().clone();
    rent.completed = Some(crate::testing::now());
    bed.places.data.put(&rent.key(), task::task_to_json(&rent).as_bytes()).unwrap();
    let (plan, outcome) = import(&bed, "t.zip", &[Kind::Tasks], false);
    assert_eq!((plan.count(Kind::Tasks), outcome.total()), (count(0, 2, 1, 0), 0));
    assert!(task_store::load_all(&*bed.places.data).unwrap().tasks.iter().any(|t| t.title == "Rent" && t.is_done()));
}

#[test]
fn the_events_load_in_a_calendar_of_their_own() {
    let bed = Bed::new("events");
    bed.zip("t.zip", &borrowed(&takeout()));
    import(&bed, "t.zip", &[Kind::Events], false);
    let (events, skipped) = event::load(&*bed.places.data);
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(events.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), vec!["Bescherung", "Silvester"]);
    let calendars = calendars::load(&*bed.places.data);
    assert_eq!(calendars.iter().map(|c| c.name.as_str()).collect::<Vec<_>>().last(), Some(&"Familie"));
    assert!(events.iter().all(|e| e.calendar == calendars.last().unwrap().id));
}

#[test]
fn a_picture_in_an_album_is_not_there_a_second_time_in_its_year() {
    let bed = Bed::new("album");
    bed.zip("t.zip", &borrowed(&takeout()));
    let (plan, _) = import(&bed, "t.zip", &[Kind::Pictures], false);
    assert_eq!(
        bed.files("pictures").iter().filter(|f| f.ends_with(".jpg")).collect::<Vec<_>>(),
        vec!["Google Photos/Fotos von 2023/IMG_2.jpg", "Google Photos/Sommer 2023_ am See/IMG_1.jpg"]
    );
    assert!(plan.left.contains(&Left::many("AzPhoto", Why::TwiceInExport, 2)), "{:?}", plan.left);
    let date = std::fs::metadata(bed.path("pictures/Google Photos/Sommer 2023_ am See/IMG_1.jpg")).unwrap().modified().unwrap();
    assert_eq!(date.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1_700_000_000);
}

#[test]
fn a_file_of_the_same_name_is_never_written_over() {
    let bed = Bed::new("names");
    bed.zip("a.zip", &[("Takeout/Drive/a.txt", b"new"), ("Takeout/Drive/A.TXT", b"other"), ("Takeout/Drive/a.txt.", b"third")]);
    let drive = bed.places.documents.clone().unwrap();
    drive.put("Google Takeout/Drive/a.txt", b"mine").unwrap();
    let (plan, outcome) = import(&bed, "a.zip", &[Kind::Files], false);
    assert_eq!(outcome.total(), 3, "{:?} {:?}", plan.items, outcome.left);
    assert_eq!(bed.text("documents", "Google Takeout/Drive/a.txt"), "mine");
    let mut texts: Vec<String> = bed.files("documents").iter().map(|f| bed.text("documents", f)).collect();
    texts.sort();
    assert_eq!(texts, vec!["mine", "new", "other", "third"]);
}

#[test]
fn two_items_with_one_id_become_two() {
    let bed = Bed::new("ids");
    let note = |text: &str| format!(r#"{{"isTrashed":false,"isPinned":false,"textContent":"{text}","title":"","createdTimestampUsec":5000000,"userEditedTimestampUsec":5000000}}"#);
    bed.zip("k.zip", &[("Takeout/Keep/a.json", note("one").as_bytes()), ("Takeout/Keep/b.json", note("two").as_bytes())]);
    let (_, outcome) = import(&bed, "k.zip", &NOTES, false);
    assert_eq!(outcome.total(), 2);
    let (plan, _) = import(&bed, "k.zip", &NOTES, false);
    assert_eq!(plan.count(Kind::Notes), count(0, 2, 0, 0));
}

/// "Nothing is there" and "it cannot be seen" are two things: the second must not make every item new.
#[cfg(unix)]
#[test]
fn a_data_folder_that_cannot_be_read_ends_the_plan() {
    use std::os::unix::fs::PermissionsExt;
    for closed in ["data/notes", "data/notes/Private"] {
        let bed = Bed::new("unreadable");
        let zip = bed.zip("t.zip", &borrowed(&takeout()));
        bed.places.data.put("notes/Private/a.md", b"mine").unwrap();
        let (mut bundle, found) = bed.read(&[zip], &NOTES);
        let mode = |bits| std::fs::set_permissions(bed.path(closed), std::fs::Permissions::from_mode(bits)).unwrap();
        mode(0o000);
        let failed = plan(found, &mut bundle, &NOTES, &bed.places, &Token::free());
        mode(0o755);
        assert!(matches!(failed, Err(Failed::Data(_))), "{closed}: {:?}", failed.map(|p| p.count(Kind::Notes)));
    }
}

#[test]
fn what_other_apps_take_is_counted() {
    let bed = Bed::new("others");
    let zip = bed.zip("t.zip", &borrowed(&takeout()));
    let (_, plan) = bed.plan(&[zip], &NOTES);
    assert_eq!(plan.others, vec![(Kind::Tasks, 3), (Kind::Contacts, 3), (Kind::Events, 2), (Kind::Pictures, 3), (Kind::Files, 4)]);
}

#[test]
fn a_front_matter_cannot_be_ended_from_outside() {
    let note = NoteItem {
        service: Service::Plain,
        source_id: "x".into(),
        notebook: String::new(),
        title: "a\"\n---\nb".into(),
        markdown: "body".into(),
        created: None,
        modified: None,
        exported: None,
            doubt: 0,
        tags: vec!["t\", pinned: true".into()],
        pinned: false,
        front: vec!["---".into(), "aliases: x".into()],
        assets: vec![],
    };
    let (text, _) = note_file(&note, "id");
    assert!(text.starts_with("---\ntitle: \"a\\\"\\n---\\nb\"\ntags: [\"t\\\", pinned: true\"]\npinned: false\nsource: plain\naliases: x\n---\n\n"), "{text}");
}
