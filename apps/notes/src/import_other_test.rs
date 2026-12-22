//! What the importer writes is what AzNotes reads: the files of an import, loaded as the library loads them. No window.

use azul_appkit::job::Token;
use azul_importer::{model::Kind, sources::Words, work};
use azul_storage::LocalDrive;
use std::sync::Arc;

use crate::{markdown, model::Note, sample};

fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("aznotes-import-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    dir
}

#[test]
fn an_imported_note_has_its_title_tags_dates_and_boxes_and_a_save_adds_only_its_label() {
    let dir = folder("read");
    let takeout = sample::write_takeout(&dir).expect("written");
    let drive: Arc<dyn azul_storage::Drive> = Arc::new(LocalDrive::new(dir.join("data")));
    let places = work::places(drive.clone(), None, None);
    let ready = work::read(&[takeout], &[Kind::Notes], &places, &Words::default(), &Token::free()).expect("read");
    let done = work::import(ready, &places, "notes", false, &Token::free()).expect("imported");
    assert_eq!(done.outcome.total(), 2);

    let mut notes: Vec<Note> = crate::store::list_all(&*drive, crate::model::NOTES_ROOT)
        .expect("listed")
        .iter()
        .map(|info| Note::from_file(&info.key, &String::from_utf8(drive.get(&info.key).expect("read")).expect("text"), 0).expect("a note's key"))
        .collect();
    notes.sort_by(|a, b| a.meta.title.cmp(&b.meta.title));
    let [packing, shopping] = notes.as_slice() else { panic!("{} notes", notes.len()) };
    assert_eq!((shopping.display_title(), shopping.notebook.as_str()), ("Import sample: shopping", "Google Keep"));
    assert_eq!((shopping.meta.created, shopping.meta.modified), (1_765_000_000, 1_766_000_000));
    assert!(shopping.has_tag("home"), "{:?}", shopping.meta.tags);
    assert!(shopping.meta.extra.contains(&String::from("source: google-keep")), "{:?}", shopping.meta.extra);
    assert_eq!(packing.display_title(), "Import sample: packing");
    let text = packing.doc.to_markdown();
    assert!(text.as_str().contains("- [x] Socks") && text.as_str().contains("- [ ] Book"), "{text:?}");
    // the title stands once, not as a front matter and again as a second heading
    assert_eq!(text.as_str().matches("Import sample: packing").count(), 1, "{text:?}");

    // AzNotes shows a label of the front matter as a word of the text and writes it there with the next save; no other word changes. (For the
    // next import such a note is a changed one: it was edited.)
    let again = markdown::note_to_file(&shopping.meta, &shopping.doc);
    assert_eq!(azul_importer::plan::note_text(&again).replace("home", ""), azul_importer::plan::note_text(&shopping.saved));
    let _ = std::fs::remove_dir_all(&dir);
}
