use super::*;
use crate::{
    model::Asset,
    testing::{borrowed, takeout, Bed},
};

fn left(found: &Found) -> Vec<(String, Why, usize)> {
    found.left.iter().map(|l| (l.what.clone(), l.why.clone(), l.count)).collect()
}

#[test]
fn a_takeout_in_german_gives_notes_tasks_contacts_events_pictures_and_files() {
    let bed = Bed::new("takeout");
    let zip = bed.zip("takeout.zip", &borrowed(&takeout()));
    let (_, found) = bed.read(&[zip], &Kind::ALL);

    let shopping = found.notes.iter().find(|n| n.title == "Shopping").unwrap();
    assert_eq!(shopping.service, Service::GoogleKeep);
    assert_eq!(shopping.markdown, "Milk\n\nEggs \\*fresh\\*\n\n![pic1.jpeg](\u{1}asset0\u{1})\n\n[Shop](https://shop.example/a)");
    assert_eq!((shopping.created, shopping.modified), (Some(1_765_000_000), Some(1_766_000_000)));
    assert_eq!(shopping.tags, vec!["home stuff"]);
    assert!(shopping.pinned);
    assert!(matches!(shopping.assets.as_slice(), [Asset { name, body: Body::Entry { size: 8, .. } }] if name == "pic1.jpeg"));
    let packing = found.notes.iter().find(|n| n.title == "Packing").unwrap();
    assert_eq!((packing.markdown.as_str(), packing.notebook.as_str()), ("- [x] Socks\n- [ ] Book", "Archive"));
    assert_eq!(found.notes.len(), 2);

    let titles: Vec<&str> = found.tasks.iter().map(|t| t.task.title.as_str()).collect();
    assert_eq!(titles, vec!["Rent", "Ask Anna", "Done"]);
    let rent = &found.tasks[0].task;
    assert_eq!(rent.due, NaiveDateTime::parse_from_str("2026-12-24 0:0", "%Y-%m-%d %H:%M").ok().map(|d| d.date()));
    assert_eq!(rent.due_time, None);
    assert_eq!(rent.changed.map(|at| at.to_rfc3339()).as_deref(), Some("2026-12-02T10:00:00+00:00"));
    assert_eq!(rent.subtasks.iter().map(|s| (s.title.as_str(), s.done)).collect::<Vec<_>>(), vec![("Check the amount", true)]);
    assert_eq!(found.tasks[1].task.notes, "her new number\n\u{2191} Rent");
    assert!(found.tasks[2].task.is_done() && found.tasks[2].list_name == "Home");

    assert_eq!(found.contacts.len(), 3, "the plan takes the double one once");
    assert_eq!(found.events.iter().map(|e| (e.calendar.as_str(), e.event.title.as_str())).collect::<Vec<_>>(), vec![("Familie", "Bescherung"), ("Familie", "Silvester")]);

    let pictures: Vec<(String, &str, Option<u64>)> = found.files.iter().filter(|f| f.picture).map(|f| (f.folders.join("/"), f.name.as_str(), f.modified)).collect();
    assert!(pictures.contains(&("Fotos von 2023".into(), "IMG_1.jpg", Some(1_700_000_000))), "{pictures:?}");
    assert!(pictures.contains(&("Fotos von 2023".into(), "IMG_2.jpg", Some(1_700_000_100))));
    assert!(pictures.contains(&("Sommer 2023: am See".into(), "IMG_1.jpg", Some(1_700_000_000))));
    // what says more than a date is kept beside the pictures, what does not is not
    let infos: Vec<&(String, &str, Option<u64>)> = pictures.iter().filter(|(f, ..)| f.starts_with("Metadata/")).collect();
    assert_eq!(infos.len(), 2, "{infos:?}");
    assert!(infos.iter().all(|(_, name, _)| name.starts_with("IMG_1.jpg.")));

    let files: Vec<String> = found.files.iter().filter(|f| !f.picture).map(|f| format!("{}/{}", f.folders.join("/"), f.name)).collect();
    assert_eq!(files, vec!["Drive/Work/plan.txt", "/Archiv_\u{dc}bersicht.html", "Google Notizen/Labels.txt", "Mail/All mail.mbox"]);
    assert_eq!(left(&found), vec![("Google Tasks".into(), Why::Trashed, 1), ("Google Keep".into(), Why::Trashed, 1)]);
}

#[test]
fn a_picture_finds_its_information_under_every_name_google_gives_it() {
    use super::photos::info_names;
    let has = |picture: &str, info: &str| assert!(info_names(picture).contains(&info.to_string()), "{picture}: {:?}", info_names(picture));
    has("IMG_1.jpg", "IMG_1.jpg.json");
    has("IMG_1.jpg", "IMG_1.jpg.supplemental-metadata.json");
    has("IMG_1(1).jpg", "IMG_1.jpg.supplemental-metadata(1).json");
    has("IMG_1(1).jpg", "IMG_1.jpg(1).json");
    has("IMG_1-bearbeitet.jpg", "IMG_1.jpg.supplemental-metadata.json");
    // 46 characters before ".json"
    has("Screenshot_20231014_101112_com.example.app.jpg", "Screenshot_20231014_101112_com.example.app.jpg.json");
    has("Screenshot_20231014_101112_Gallery.jpg", "Screenshot_20231014_101112_Gallery.jpg.supplem.json");
}

#[test]
fn a_drain_folder_gives_formatted_notes_and_names_what_the_run_did_not_get() {
    let bed = Bed::new("drain");
    let dir = bed.path("Drain/icloud-notes");
    std::fs::create_dir_all(dir.join("files")).unwrap();
    let note = r#"{"source":"icloud-notes","id":"N-1","title":"Trip","folder":"Travel/2026","created":"2026-01-02T03:04:05Z","modified":"2026-02-03T04:05:06Z",
        "bodyHtml":"<div><h1>Trip</h1></div><div>Pack <b>light</b></div><img src=\"blob:x/1\" alt=\"map.png\"><img src=\"https://gone.example/2\" alt=\"b.png\"><img src=\"data:image/png;base64,AAEC\">",
        "files":[{"src":"blob:x/1","file":"files/N-1-1.png"}],"beside":134}"#;
    std::fs::write(dir.join("N-1.note.json"), note).unwrap();
    std::fs::write(dir.join("files/N-1-1.png"), b"MAP").unwrap();
    std::fs::write(
        dir.join("drain.json"),
        r#"{"format":"azlin.drain","version":1,"service":"iCloud Notes","total":4,"done":2,"files":[{"name":"N-1.note.json"},{"name":"N-2.note.json"}],"failed":[{"id":"N-3","title":"Locked","reason":"locked"}]}"#,
    )
    .unwrap();
    let (_, found) = bed.read(&[bed.path("Drain")], &[Kind::Notes]);
    let [note] = found.notes.as_slice() else { panic!("{:?}", found.notes) };
    assert_eq!((note.notebook.as_str(), note.title.as_str(), note.created), ("Travel/2026", "Trip", Some(1_767_323_045)));
    assert_eq!(note.markdown, "Pack **light**\n\n![map.png](\u{1}asset0\u{1})![](\u{1}asset1\u{1})");
    assert_eq!(note.assets.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), vec!["map.png", "image.png"]);
    let left = left(&found);
    assert!(left.contains(&("Trip: b.png".into(), Why::NotInExport, 1)), "{left:?}");
    assert!(left.contains(&("iCloud Notes".into(), Why::NotInExport, 1)), "the file that is gone: {left:?}");
    assert!(left.contains(&("iCloud Notes: Locked".into(), Why::Unreadable("locked".into()), 1)));
    assert!(left.contains(&("Trip".into(), Why::NotRecorded(134), 1)), "text the recording did not take: {left:?}");
    assert!(found.files.is_empty(), "{:?}", found.files);
}

#[test]
fn apples_own_export_gives_plain_notes_with_their_attachments() {
    let bed = Bed::new("apple");
    let zip = bed.zip(
        "notes.zip",
        &[("iCloud Notes/Home/Recipe/Recipe.txt", b"Recipe\nFlour\nWater"), ("iCloud Notes/Home/Recipe/cake.jpg", b"JPG"), ("iCloud Notes/Loose.txt", b"just text")],
    );
    let (_, found) = bed.read(&[zip], &[Kind::Notes]);
    assert_eq!(found.notes.len(), 2);
    let recipe = found.notes.iter().find(|n| n.title == "Recipe").unwrap();
    assert_eq!((recipe.notebook.as_str(), recipe.markdown.as_str()), ("Home", "Flour\n\nWater\n\n![cake.jpg](\u{1}asset0\u{1})"));
    assert_eq!(found.notes.iter().find(|n| n.title == "Loose").unwrap().notebook, "");
}

#[test]
fn a_notion_export_gives_pages_with_their_pictures_and_keeps_its_tables() {
    let bed = Bed::new("notion");
    let id = "0123456789abcdef0123456789abcdef";
    let sub = "fedcba9876543210fedcba9876543210";
    let page = format!("# Plan: A/B\n\nStatus: Open\n\n![shot](Plan%20A%20B%20{id}/shot%201.png)\n[Child](Plan%20A%20B%20{id}/Child%20{sub}.md)\n[web](https://x.example/(a))\n\n<aside>\nnote\n</aside>\n\n```\n[x](y.png)\n```\n");
    let zip = bed.zip(
        "Export-1.zip",
        &[
            (&format!("Plan A B {id}.md"), page.as_bytes()),
            (&format!("Plan A B {id}/shot 1.png"), b"PNG"),
            (&format!("Plan A B {id}/Child {sub}.md"), b"# Child\n\ntext"),
            (&format!("Table {id}.csv"), b"Name,Status\na,b\n"),
        ],
    );
    let (_, found) = bed.read(&[zip], &[Kind::Notes, Kind::Files]);
    let plan = found.notes.iter().find(|n| n.source_id == id).unwrap();
    assert_eq!(plan.title, "Plan: A/B");
    assert_eq!(plan.markdown, "Status: Open\n\n![shot](\u{1}asset0\u{1})\nChild\n[web](https://x.example/(a))\n\n> note\n\n```\n[x](y.png)\n```");
    let child = found.notes.iter().find(|n| n.source_id == sub).unwrap();
    assert_eq!((child.notebook.as_str(), child.markdown.as_str()), ("Plan A B", "text"));
    assert_eq!(found.files.iter().map(|f| (f.service, f.name.as_str())).collect::<Vec<_>>(), vec![(Service::Notion, "Table.csv")]);
    assert_eq!(left(&found), vec![("Notion".into(), Why::LinksKept, 1)]);
}

#[test]
fn a_trello_board_is_a_group_of_lists() {
    let bed = Bed::new("trello");
    let board = r#"{"id":"b1","name":"House","desc":"","idOrganization":"o","lists":[{"id":"l1","name":"To do","closed":false},{"id":"l2","name":"Old","closed":true}],
        "members":[{"id":"m1","fullName":"Anna Berg"}],
        "cards":[
          {"id":"5f0000000000000000000001","name":"Paint","desc":"white","idList":"l1","closed":false,"due":"2026-12-24T11:00:00.000Z","dueComplete":true,"dateLastActivity":"2026-12-01T10:00:00.000Z",
           "labels":[{"name":"","color":"red"},{"name":"indoor work"}],"idMembers":["m1"],"attachments":[{"name":"wall.jpg","url":"https://trello.example/wall.jpg"}]},
          {"id":"5f0000000000000000000002","name":"Roof","desc":"","idList":"l2","closed":false},
          {"id":"5f0000000000000000000003","name":"","desc":"","idList":"l1","closed":false}],
        "checklists":[{"id":"c1","name":"Tools","idCard":"5f0000000000000000000001","checkItems":[{"name":"Brush","state":"incomplete","pos":2},{"name":"Tape","state":"complete","pos":1}]}],
        "actions":[{"type":"commentCard","date":"2026-12-02T10:00:00.000Z","data":{"text":"second","card":{"id":"5f0000000000000000000001"}},"memberCreator":{"fullName":"Ben"}},
                   {"type":"commentCard","date":"2026-12-01T10:00:00.000Z","data":{"text":"first","card":{"id":"5f0000000000000000000001"}},"memberCreator":{"fullName":"Anna"}}]}"#;
    let path = bed.path("house.json");
    std::fs::write(&path, board).unwrap();
    let (_, found) = bed.read(&[path], &[Kind::Tasks]);
    let paint = &found.tasks[0];
    assert_eq!((paint.group.as_str(), paint.list_name.as_str()), ("House", "To do"));
    assert!(paint.task.is_done());
    assert_eq!(paint.task.changed.map(|at| at.to_rfc3339()).as_deref(), Some("2026-12-01T10:00:00+00:00"));
    assert_eq!(paint.task.tags, vec!["red", "indoor work"]);
    assert_eq!(paint.task.subtasks.iter().map(|s| (s.title.as_str(), s.done)).collect::<Vec<_>>(), vec![("Tools: Tape", true), ("Tools: Brush", false)]);
    assert_eq!(paint.task.notes, "white\n@Anna Berg\nwall.jpg https://trello.example/wall.jpg\nComments:\nAnna 2026-12-01: first\nBen 2026-12-02: second");
    assert_eq!(found.tasks[1].list_name, "Archive");
    assert_eq!(left(&found), vec![("House".into(), Why::Empty, 1), ("House".into(), Why::NotInExport, 1)]);
}

#[test]
fn a_telegram_history_gives_pages_contacts_and_files() {
    let bed = Bed::new("telegram");
    let json = r#"{"about":"x","personal_information":{},"contacts":{"about":"","list":[{"first_name":"Anna","last_name":"Berg","phone_number":"+49 1"}]},
        "chats":{"about":"","list":[{"name":"Anna","type":"personal_chat","id":7,"messages":[
          {"id":1,"type":"message","date":"2026-11-30T23:59:00","from":"Anna","text":["see ",{"type":"bold","text":"this"},{"type":"text_link","text":" page","href":"https://x.example"}]},
          {"id":2,"type":"message","date":"2026-12-01T08:00:00","from":"Ben","photo":"chats/chat_1/photos/p1.jpg","text":"","reactions":[{"type":"emoji","count":2,"emoji":"+"}]},
          {"id":3,"type":"message","date":"2026-12-01T08:01:00","from":"Ben","file":"(File not included. Change data exporting settings to download.)","text":""},
          {"id":4,"type":"service","date":"2026-12-01T08:02:00","actor":"Ben","action":"pin_message","text":""}]}]}}"#;
    let zip = bed.zip("tg.zip", &[("DataExport/result.json", json.as_bytes()), ("DataExport/chats/chat_1/photos/p1.jpg", b"JPG")]);
    let (_, found) = bed.read(&[zip], &Kind::ALL);
    let pages: Vec<(&str, &str, &str)> = found.notes.iter().map(|n| (n.notebook.as_str(), n.title.as_str(), n.markdown.as_str())).collect();
    assert_eq!(pages[0], ("Anna", "Anna 2026-11", "## 2026-11-30\n\n**Anna** 23:59: see **this**[page](https://x.example)"));
    assert!(pages[1].2.contains("**Ben** 08:00: \\[p1.jpg\\]\n\n(+ 2)"), "{}", pages[1].2);
    assert!(pages[1].2.ends_with("08:02 Ben pin message"), "{}", pages[1].2);
    assert_eq!(found.contacts[0].contact.display_name(), "Anna Berg");
    assert_eq!(found.files.iter().map(|f| (f.folders.join("/"), f.name.as_str())).collect::<Vec<_>>(), vec![("Anna".into(), "p1.jpg"), (String::new(), "result.json")]);
    assert_eq!(left(&found), vec![("Telegram: Anna".into(), Why::NotInExport, 1)]);
}

#[test]
fn markdown_of_another_program_keeps_its_folders_front_matter_and_pictures() {
    let bed = Bed::new("md");
    let dir = bed.path("Vault");
    std::fs::create_dir_all(dir.join("Work/img")).unwrap();
    std::fs::write(dir.join("Work/Idea.md"), "---\naliases: [x]\ncreated: last week\n---\n# Idea\n\ntext ![a](img/a.png)\n").unwrap();
    std::fs::write(dir.join("Work/img/a.png"), b"PNG").unwrap();
    let (_, found) = bed.read(&[dir], &[Kind::Notes]);
    let [note] = found.notes.as_slice() else { panic!("{:?}", found.notes) };
    assert_eq!((note.notebook.as_str(), note.title.as_str(), note.markdown.as_str()), ("Work", "Idea", "text ![a](\u{1}asset0\u{1})"));
    assert_eq!(note.front, vec!["aliases: [x]", "source-created: last week"]);
    assert_eq!(note.assets[0].name, "a.png");
}

#[test]
fn reminders_in_a_calendar_file_become_tasks_with_their_own_ids() {
    let bed = Bed::new("vtodo");
    let ics = "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Reminders\r\nBEGIN:VTODO\r\nUID:r-1\r\nSUMMARY:Call\r\nBEGIN:VALARM\r\nUID:alarm\r\nEND:VALARM\r\nEND:VTODO\r\nBEGIN:VTODO\r\nUID:r-2\r\nSUMMARY:Write\r\nSTATUS:COMPLETED\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
    let path = bed.path("r.ics");
    std::fs::write(&path, ics).unwrap();
    let (_, found) = bed.read(&[path], &[Kind::Tasks]);
    assert_eq!(found.tasks.iter().map(|t| (t.source_id.as_str(), t.task.title.as_str(), t.task.is_done())).collect::<Vec<_>>(), vec![("r-1", "Call", false), ("r-2", "Write", true)]);
}

#[test]
fn hostile_json_ends_in_a_line_of_the_report() {
    let bed = Bed::new("hostile");
    let deep = format!("{{\"cards\":{}{},\"lists\":[]}}", "[".repeat(30_000), "]".repeat(30_000));
    let wrong = r#"{"isTrashed":"no","isPinned":7,"textContent":{"a":1},"title":["x"],"createdTimestampUsec":-5}"#;
    let zip = bed.zip("h.zip", &[("deep.json", deep.as_bytes()), ("wrong.json", wrong.as_bytes()), ("empty.json", b""), ("tasks.json", br#"{"kind":"tasks#taskLists","items":{"a":1}}"#)]);
    let (_, found) = bed.read(&[zip], &Kind::ALL);
    let said = left(&found);
    assert!(said.iter().any(|(w, why, _)| w == "deep.json" && matches!(why, Why::Unreadable(_))), "{said:?}");
    assert!(said.contains(&("wrong.json".into(), Why::Empty, 1)), "{said:?}");
    assert!(said.contains(&("tasks.json".into(), Why::Empty, 1)), "{said:?}");
    // an empty file is none of the services': it stays a file
    assert_eq!(found.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), vec!["empty.json"]);
}
