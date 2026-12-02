//! A `.show` file from outside the data tree becomes a deck of its own; a picture's answer names
//! the deck it went to.

use super::*;
use crate::model::{sample_deck, Theme};

fn temp_root(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("azshow-import-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    dir
}

fn imported(drive: &LocalDrive, path: &Path, id: &str) -> Result<Box<Deck>, String> {
    match run_job(drive, Job::ImportDeck { path: path.to_path_buf(), id: id.to_string() }) {
        Outcome::Imported(result) => result,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_show_file_is_read_as_a_deck_with_the_id_it_is_given() {
    let root = temp_root("read");
    let drive = local_drive(root.clone());
    let deck = sample_deck("the-files-own-id", Theme::office());
    let file = root.join("release.show");
    std::fs::write(&file, deck.to_json()).expect("the file");
    let back = imported(&drive, &file, "a-fresh-id").expect("a deck");
    assert_eq!(back.id, "a-fresh-id", "a copy next to the deck of the same file that is open");
    assert_eq!(back.title, deck.title);
    assert_eq!(back.slides, deck.slides);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_file_that_is_no_deck_is_a_sentence_and_never_a_panic() {
    let root = temp_root("bad");
    let drive = local_drive(root.clone());
    for (name, bytes) in [
        ("empty.show", Vec::new()),
        ("text.show", b"just words".to_vec()),
        ("other.show", br#"{"format":"other","version":1}"#.to_vec()),
        ("binary.show", vec![0xff, 0xfe, 0x00, 0x01]),
    ] {
        let file = root.join(name);
        std::fs::write(&file, bytes).expect("the file");
        assert!(imported(&drive, &file, "x").is_err(), "{name}");
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_file_that_is_gone_is_a_sentence() {
    let root = temp_root("gone");
    let drive = local_drive(root.clone());
    let said = imported(&drive, &root.join("nothing.show"), "x").expect_err("no file");
    assert!(!said.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_deck_with_no_slide_in_a_file_is_refused() {
    let root = temp_root("empty-deck");
    let drive = local_drive(root.clone());
    let mut deck = sample_deck("d", Theme::office());
    deck.slides.clear();
    let file = root.join("none.show");
    std::fs::write(&file, deck.to_json()).expect("the file");
    let said = imported(&drive, &file, "x").expect_err("no slide");
    assert!(said.contains("at least one slide"), "{said}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_deck_is_exported_as_a_show_file_the_import_reads_back() {
    let root = temp_root("round");
    let drive = local_drive(root.clone());
    let deck = sample_deck("d", Theme::office());
    let key = match run_job(&drive, Job::Export { name: String::from("Azlin Workspace.show"), bytes: deck.to_json().into_bytes() }) {
        Outcome::Exported(Ok(key)) => key,
        other => panic!("{other:?}"),
    };
    assert_eq!(key, "show/exports/Azlin Workspace.show");
    let back = imported(&drive, &root.join(&key), "copy").expect("a deck");
    assert_eq!(back.slides, deck.slides);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_answer_of_a_stored_picture_names_the_deck_it_went_to() {
    let root = temp_root("picture");
    let drive = local_drive(root.clone());
    for deck in ["one", "two"] {
        match run_job(&drive, Job::PutMedia { deck: deck.to_string(), name: String::from("a.png"), bytes: vec![9] }) {
            Outcome::MediaStored(Ok((answered, key, bytes))) => {
                assert_eq!(answered, deck, "two decks may both store a.png");
                assert_eq!(key, "media/a.png");
                assert_eq!(bytes, vec![9]);
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(root.join("show/one/media/a.png").is_file() && root.join("show/two/media/a.png").is_file());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_write_that_fails_names_the_deck_that_was_not_written() {
    let root = temp_root("fail");
    // a file where the data folder should be: nothing can be written under it
    let blocker = root.join("blocker");
    std::fs::write(&blocker, b"a file where a folder should be").expect("the file");
    let drive = local_drive(blocker);
    let deck = sample_deck("deck-9", Theme::office());
    match run_job(&drive, Job::Save { deck: Box::new(deck) }) {
        Outcome::Saved(Err((id, why))) => {
            assert_eq!(id, "deck-9", "the app marks this deck as not written");
            assert!(!why.is_empty());
        }
        other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_dir_all(root);
}
