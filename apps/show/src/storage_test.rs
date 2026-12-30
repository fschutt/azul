//! A `.show` file from outside the data tree becomes a deck of its own, with the pictures that are
//! inside it; a picture's answer names the deck it went to.

use super::*;
use crate::model::{sample_deck, Element, ElementKind, Frame, ImageFit, Theme};

fn temp_root(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("azshow-import-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    dir
}

/// The deck and the pictures a `.show` file gave (the pictures are in `drive`, in the folder of deck `id`, as well).
fn imported_whole(drive: &LocalDrive, path: &Path, id: &str) -> Result<LoadedDeck, String> {
    match run_job(drive, Job::ImportDeck { path: path.to_path_buf(), id: id.to_string() }) {
        Outcome::Imported(result) => result,
        other => panic!("{other:?}"),
    }
}

fn imported(drive: &LocalDrive, path: &Path, id: &str) -> Result<Box<Deck>, String> {
    imported_whole(drive, path, id).map(|(deck, _pictures)| deck)
}

/// The sample deck `id` with one picture element on its first slide for each of `keys`.
fn deck_with_pictures(id: &str, keys: &[&str]) -> Deck {
    let mut deck = sample_deck(id, Theme::office());
    for key in keys {
        let at = deck.mint();
        let frame = Frame::new(0.0, 0.0, 100.0, 100.0);
        deck.slides[0].elements.push(Element::new(at, frame, ElementKind::Image { media: (*key).to_string(), fit: ImageFit::Contain }));
    }
    deck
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
    assert!(root.join("show/a-fresh-id/deck.json").is_file(), "the import wrote the deck into the data tree");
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
    let key = match run_job(&drive, Job::ExportDeck { name: String::from("Azlin Workspace.show"), deck: Box::new(deck.clone()) }) {
        Outcome::Exported(Ok(key)) => key,
        other => panic!("{other:?}"),
    };
    assert_eq!(key, "show/exports/Azlin Workspace.show");
    let back = imported(&drive, &root.join(&key), "copy").expect("a deck");
    assert_eq!(back.slides, deck.slides);
    let text = std::fs::read_to_string(root.join(&key)).expect("the file");
    assert!(!text.contains("\"media\":"), "a deck with no picture has no media field");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_deck_with_pictures_is_exported_with_them_and_imported_with_them() {
    let root = temp_root("pictures");
    let drive = local_drive(root.clone());
    let deck = deck_with_pictures("source", &["media/a.png", "media/b-0000beef.jpg"]);
    drive.put(&media_key("source", "media/a.png"), &[1, 2, 3]).expect("a picture");
    drive.put(&media_key("source", "media/b-0000beef.jpg"), &[0xff, 0xd8, 0, 7]).expect("a picture");
    let key = match run_job(&drive, Job::ExportDeck { name: String::from("with pictures.show"), deck: Box::new(deck.clone()) }) {
        Outcome::Exported(Ok(key)) => key,
        other => panic!("{other:?}"),
    };
    // the file is the deck's JSON with the pictures beside it as base64
    let text = std::fs::read_to_string(root.join(&key)).expect("the file");
    let file: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    assert_eq!(file["title"], deck.title.as_str());
    assert_eq!(file["media"]["media/a.png"], "AQID");
    // another device (a data folder of its own) opens it: the deck, and its pictures where a load finds them
    let elsewhere = temp_root("pictures-elsewhere");
    let other = local_drive(elsewhere.clone());
    let (back, pictures) = imported_whole(&other, &root.join(&key), "copy").expect("a deck");
    assert_eq!(back.slides, deck.slides);
    assert_eq!(
        pictures,
        vec![(String::from("media/a.png"), vec![1, 2, 3]), (String::from("media/b-0000beef.jpg"), vec![0xff, 0xd8, 0, 7])]
    );
    assert_eq!(other.get(&media_key("copy", "media/a.png")).expect("stored"), vec![1, 2, 3]);
    assert_eq!(pictures_missing(&back, &pictures), 0, "every picture of the deck arrived");
    // the import wrote the deck itself (the pictures first): opened again from the data folder it has its pictures
    match run_job(&other, Job::Load { id: String::from("copy") }) {
        Outcome::Loaded(Ok((loaded, media))) => {
            assert_eq!(loaded.slides, deck.slides);
            assert_eq!(media, pictures);
        }
        unexpected => panic!("{unexpected:?}"),
    }
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(elsewhere);
}

#[test]
fn a_picture_the_deck_does_not_use_and_a_key_that_leaves_its_folder_are_never_written() {
    let root = temp_root("hostile");
    let drive = local_drive(root.clone());
    let deck = deck_with_pictures("d", &["media/ok.png", "media/../../escape.png", "media/sub/dir.png"]);
    let mut file = serde_json::to_value(&deck).expect("the deck");
    file["media"] = serde_json::json!({
        "media/ok.png": "AQID",
        "media/../../escape.png": "AQID",
        "media/sub/dir.png": "AQID",
        "media/unused.png": "AQID",
    });
    let path = root.join("hostile.show");
    std::fs::write(&path, file.to_string()).expect("the file");
    let (back, pictures) = imported_whole(&drive, &path, "x").expect("a deck");
    let keys: Vec<&str> = pictures.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["media/ok.png"]);
    assert_eq!(pictures_missing(&back, &pictures), 2, "the two the deck uses and the file names badly are told as missing");
    assert!(root.join("show/x/media/ok.png").is_file());
    assert!(!root.join("show/x/media/unused.png").exists(), "what the deck does not use is not read");
    assert!(!root.join("show/x/media/sub").exists() && !root.join("show/escape.png").exists() && !root.join("escape.png").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_picture_that_is_no_base64_is_a_placeholder_and_the_deck_still_opens() {
    let root = temp_root("badbase64");
    let drive = local_drive(root.clone());
    let deck = deck_with_pictures("d", &["media/a.png"]);
    let mut file = serde_json::to_value(&deck).expect("the deck");
    file["media"] = serde_json::json!({ "media/a.png": "***not base64***" });
    let path = root.join("bad.show");
    std::fs::write(&path, file.to_string()).expect("the file");
    let (back, pictures) = imported_whole(&drive, &path, "x").expect("a deck");
    assert_eq!(back.slides, deck.slides);
    assert!(pictures.is_empty());
    assert_eq!(pictures_missing(&back, &pictures), 1);
    assert!(!root.join("show/x/media/a.png").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_file_of_an_older_version_has_no_pictures_inside_and_the_person_is_told_how_many_are_missing() {
    let root = temp_root("older");
    let drive = local_drive(root.clone());
    let deck = deck_with_pictures("d", &["media/a.png", "media/b.png"]);
    let path = root.join("older.show");
    std::fs::write(&path, deck.to_json()).expect("the file");
    let (back, pictures) = imported_whole(&drive, &path, "x").expect("a deck");
    assert_eq!(back.slides, deck.slides);
    assert!(pictures.is_empty());
    assert_eq!(pictures_missing(&back, &pictures), 2);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn pictures_over_the_cap_make_no_export_and_a_file_with_too_many_loses_the_ones_past_it() {
    let root = temp_root("cap");
    let drive = local_drive(root.clone());
    let deck = deck_with_pictures("d", &["media/a.png", "media/b.png"]);
    drive.put(&media_key("d", "media/a.png"), &[0; 600]).expect("a picture");
    drive.put(&media_key("d", "media/b.png"), &[0; 600]).expect("a picture");
    let said = show_file(&drive, &deck, 1000).expect_err("1200 bytes of pictures in a file of 1000");
    assert!(said.contains("do not fit one file"), "{said}");
    assert!(show_file(&drive, &deck, 1200).is_ok(), "exactly the cap fits");
    let both: BTreeMap<String, String> = ["media/a.png", "media/b.png"].iter().map(|key| ((*key).to_string(), STANDARD.encode([0_u8; 600]))).collect();
    let kept = pictures_in(&deck, both, 1000);
    assert_eq!(kept.len(), 1, "the second picture is past the cap");
    assert_eq!(kept[0].0, "media/a.png");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_picture_a_folder_lacks_is_left_out_of_the_file_as_a_load_leaves_it_a_placeholder() {
    let root = temp_root("lacks");
    let drive = local_drive(root.clone());
    let deck = deck_with_pictures("d", &["media/there.png", "media/gone.png"]);
    drive.put(&media_key("d", "media/there.png"), &[9]).expect("a picture");
    let bytes = show_file(&drive, &deck, limits::MAX_FILE_PICTURE_BYTES).expect("a file");
    let file: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
    let media = file["media"].as_object().expect("a media field");
    assert_eq!(media.keys().map(String::as_str).collect::<Vec<_>>(), ["media/there.png"]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_pictures_a_file_may_carry_fit_the_file_the_kit_opens() {
    // base64 writes four characters for every three bytes, and the deck's own JSON needs room of its own
    let text = limits::MAX_FILE_PICTURE_BYTES.div_ceil(3) * 4;
    assert!(text as u64 + (4 << 20) <= azul_appkit::docs::MAX_OPEN_BYTES, "{text} bytes of base64");
}

#[test]
fn a_picture_key_is_one_plain_name_under_media() {
    for key in ["media/a.png", "media/6f1c0d9e-0f64.jpeg", "media/photo-0000beef.png", "media/UPPER.PNG"] {
        assert!(good_media_key("d", key), "{key}");
    }
    for key in ["a.png", "media/", "media/a/b.png", "media/../x.png", "media/..", "media/.", "media\\a.png", "other/a.png", "/media/a.png", "media/a\u{0}.png"] {
        assert!(!good_media_key("d", key), "{key:?}");
    }
}

#[test]
fn the_name_a_picture_file_is_given_is_a_key_of_the_decks_folder_whatever_its_extension() {
    let root = temp_root("names");
    let drive = local_drive(root.clone());
    let file = root.join("my photo.jp+g");
    std::fs::write(&file, [1_u8, 2, 3]).expect("a picture");
    match run_job(&drive, Job::ImportFile { deck: String::from("d"), path: file }) {
        Outcome::MediaStored(Ok((deck, key, bytes))) => {
            assert_eq!(deck, "d");
            assert!(good_media_key("d", &key), "{key}");
            assert!(key.starts_with("media/myphoto-") && key.ends_with(".jpg"), "{key}");
            assert_eq!(bytes, vec![1, 2, 3]);
        }
        other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_dir_all(root);
}

/// A film with the ending of a picture: the person is told its size, and the deck's folder gets no file.
#[test]
fn a_picked_picture_over_the_limit_is_refused_by_its_size() {
    let root = temp_root("film");
    let drive = local_drive(root.clone());
    let film = root.join("film.png");
    std::fs::File::create(&film).and_then(|file| file.set_len(limits::MAX_FILE_PICTURE_BYTES as u64 + 1)).expect("a long file");
    match run_job(&drive, Job::ImportFile { deck: String::from("d"), path: film }) {
        Outcome::MediaStored(Err(why)) => assert_eq!(why.keys(), ["kit-arrive-too-large"], "{why:?}"),
        other => panic!("{other:?}"),
    }
    assert!(!root.join("show").exists(), "nothing was stored");
    let _ = std::fs::remove_dir_all(root);
}

/// What `file` says, `deck` (the model's own JSON of what it read) says too: an object's every key is in the model's, an array has the
/// same items, a value is the same. `Err` names the place of the first thing the model dropped or changed.
fn kept(file: &serde_json::Value, deck: &serde_json::Value) -> Result<(), String> {
    use serde_json::Value;
    match (file, deck) {
        (Value::Object(file), Value::Object(deck)) => {
            for (key, value) in file {
                let held = deck.get(key).ok_or_else(|| format!("{key}: the model keeps no such field"))?;
                kept(value, held).map_err(|at| format!("{key}.{at}"))?;
            }
            Ok(())
        }
        (Value::Array(file), Value::Array(deck)) => {
            if file.len() != deck.len() {
                return Err(format!("{} items became {}", file.len(), deck.len()));
            }
            for (at, (a, b)) in file.iter().zip(deck).enumerate() {
                kept(a, b).map_err(|inner| format!("[{at}].{inner}"))?;
            }
            Ok(())
        }
        (a, b) if a == b => Ok(()),
        (a, b) => Err(format!("{a} became {b}")),
    }
}

/// `e2e_files/open_me.show` is the deck the scenario `show_open_with` has the system hand to the app (CallbackInfo::get_open_request): a
/// deck the app reads with the picture that is inside it, every id of it its own, and nothing in the file that the model would drop on
/// reading (a misspelt field is not an error of serde, it is a default). When the model changes, this is the test that says the sample
/// needs the change too.
#[test]
fn the_deck_the_open_with_scenario_hands_over_is_a_deck_the_model_keeps_whole() {
    let root = temp_root("open-me");
    let drive = local_drive(root.clone());
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("e2e_files").join("open_me.show");
    let (deck, pictures) = imported_whole(&drive, &file, "a-fresh-id").expect("the sample is a deck");
    assert_eq!(pictures.len(), 1, "the deck's one picture is inside the file");
    assert_eq!(pictures[0].0, "media/handed-over.png");
    assert!(pictures[0].1.starts_with(b"\x89PNG\r\n\x1a\n"), "a PNG");
    assert_eq!(media_of(&deck), ["media/handed-over.png"]);
    assert!(root.join("show/a-fresh-id/media/handed-over.png").is_file(), "written into the new deck's folder");
    assert_eq!(deck.id, "a-fresh-id", "the deck takes the id the app gives it, not the file's");
    assert_eq!(deck.title, "Handed over by the system");
    let titles: Vec<String> = deck.slides.iter().map(crate::model::Slide::title).collect();
    assert_eq!(titles, ["Handed over by the system", "What arrived", "Open with"]);
    let mut ids: Vec<u64> = deck.slides.iter().flat_map(|s| std::iter::once(s.id).chain(s.elements.iter().map(|e| e.id))).collect();
    let all = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all, "an id is a slide's or an element's, once");
    assert!(ids.last().is_some_and(|last| *last < deck.next_id), "the next id the deck mints is a new one");

    let text = std::fs::read_to_string(&file).expect("the sample");
    let mut file_json: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    // the deck's id is the one thing the app changes on purpose, and the pictures are not the deck's: they were read apart
    file_json["id"] = serde_json::Value::from("a-fresh-id");
    file_json.as_object_mut().expect("an object").remove("media");
    let kept_json = serde_json::to_value(&*deck).expect("the model's JSON");
    assert_eq!(kept(&file_json, &kept_json), Ok(()));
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
    match run_job(&drive, Job::Save { deck: Box::new(deck), own_title: String::new() }) {
        Outcome::Saved(Err((id, why))) => {
            assert_eq!(id, "deck-9", "the app marks this deck as not written");
            assert!(!why.is_empty());
        }
        other => panic!("{other:?}"),
    }
    let _ = std::fs::remove_dir_all(root);
}

/// The sample deck of `--sample` is a deck the model keeps whole: nothing in its file is dropped on reading (a misspelt field is not an
/// error of serde, it is a default), so what the screenshots show is what the file says.
#[test]
fn the_showcase_file_is_a_deck_the_model_keeps_whole() {
    let mut file_json: serde_json::Value = serde_json::from_str(crate::model::SHOWCASE).expect("JSON");
    let deck = crate::model::showcase_deck("showcase-1");
    // the deck takes the id the app gives it, and its pictures are not the deck's: they are read apart
    file_json["id"] = serde_json::Value::from("showcase-1");
    file_json.as_object_mut().expect("an object").remove("media");
    let kept_json = serde_json::to_value(&deck).expect("the model's JSON");
    assert_eq!(kept(&file_json, &kept_json), Ok(()));
}

#[test]
fn the_media_of_a_deck_lists_the_background_picture_once() {
    let mut deck = deck_with_pictures("d", &["media/a.png"]);
    deck.slides[0].background_image = Some(crate::model::BackgroundImage {
        media: String::from("media/a.png"),
        fit: ImageFit::Cover,
    });
    deck.slides[1].background_image = Some(crate::model::BackgroundImage {
        media: String::from("media/bg.png"),
        fit: ImageFit::Cover,
    });
    assert_eq!(media_of(&deck), vec![String::from("media/a.png"), String::from("media/bg.png")]);
}

// ==== Markdown and templates ====

fn markdown(drive: &LocalDrive, path: &Path, id: &str) -> Result<Box<MarkdownDeck>, String> {
    let options = ImportOptions { id: id.to_string(), theme: Theme::office(), default_title: title_of_path(path) };
    match run_job(drive, Job::ImportMarkdown { path: path.to_path_buf(), options }) {
        Outcome::ImportedMarkdown(result) => result,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_markdown_file_is_known_by_its_extension() {
    for name in ["talk.md", "TALK.MD", "a/b.markdown"] {
        assert!(is_markdown(Path::new(name)), "{name}");
    }
    for name in ["talk.show", "md", "talk.md.txt", ""] {
        assert!(!is_markdown(Path::new(name)), "{name}");
    }
}

#[test]
fn a_markdown_file_becomes_a_deck_in_the_template_it_names() {
    let root = temp_root("md-template");
    let drive = local_drive(root.clone());
    let built = crate::template::builtins(crate::model::SlideSize::Wide).pop().expect("a template");
    let file = root.join("talk.md");
    std::fs::write(&file, format!("---\ntitle: Talk\ntemplate: {}\n---\n\n# One\n\n- a\n\n---\n\n# Two\n", built.name)).expect("the file");
    let made = markdown(&drive, &file, "md-1").expect("a deck");
    let (deck, _) = &made.import.loaded;
    assert_eq!(deck.slides.len(), 2);
    assert!(made.template_missing.is_none());
    assert_eq!(deck.template.as_ref().map(|t| t.name.as_str()), Some(built.name.as_str()));
    let written = std::fs::read_to_string(root.join("show/md-1/deck.json")).expect("the deck is written");
    assert_eq!(written, deck.to_json(), "with the template, as the window shows it");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_template_nobody_has_is_said_and_the_deck_opens_all_the_same() {
    let root = temp_root("md-missing");
    let drive = local_drive(root.clone());
    let file = root.join("talk.md");
    std::fs::write(&file, "---\ntemplate: Nobody\n---\n\n# One\n").expect("the file");
    let made = markdown(&drive, &file, "md-2").expect("a deck");
    assert_eq!(made.template_missing.as_deref(), Some("Nobody"));
    assert_eq!(made.import.loaded.0.slides[0].title(), "One");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_deck_written_as_markdown_comes_back_with_its_text() {
    let root = temp_root("md-round");
    let drive = local_drive(root.clone());
    let mut deck = sample_deck("md-3", Theme::office());
    deck.title = String::from("Round trip");
    let options = ExportOptions::default();
    let made = match run_job(&drive, Job::ExportMarkdown { deck: Box::new(deck.clone()), options }) {
        Outcome::ExportedMarkdown(Ok(made)) => made,
        other => panic!("{other:?}"),
    };
    assert_eq!(made.key, "show/exports/round-trip/deck.md");
    let back = markdown(&drive, &root.join(&made.key), "md-4").expect("a deck");
    let titles = |d: &Deck| d.slides.iter().map(crate::model::Slide::title).collect::<Vec<_>>();
    assert_eq!(titles(&back.import.loaded.0), titles(&deck));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_template_file_is_added_listed_made_ready_for_a_deck_and_written_again() {
    let root = temp_root("tpl-jobs");
    let drive = local_drive(root.clone());
    let template = Template::from_code("brand", "Brand", Theme::office(), crate::model::SlideSize::Wide);
    let file = root.join("brand.azshowtpl");
    std::fs::write(&file, crate::template::write_file(&template, &BTreeMap::new()).expect("a file")).expect("written");
    assert!(matches!(run_job(&drive, Job::ImportTemplate { path: file }), Outcome::TemplateAdded(Ok(name)) if name == "Brand"));
    match run_job(&drive, Job::ListTemplates) {
        Outcome::Templates(Ok(list)) => assert_eq!(list, vec![TemplateSummary { id: "brand".into(), name: "Brand".into() }]),
        other => panic!("{other:?}"),
    }
    match run_job(&drive, Job::ReadyTemplate { deck: "d-1".into(), id: "brand".into() }) {
        Outcome::TemplateReady(Ok(ready)) => assert_eq!((ready.deck.as_str(), ready.template.name.as_str()), ("d-1", "Brand")),
        other => panic!("{other:?}"),
    }
    match run_job(&drive, Job::ExportTemplate { id: "brand".into() }) {
        Outcome::Exported(Ok(key)) => assert!(root.join(&key).is_file(), "{key}"),
        other => panic!("{other:?}"),
    }
    let bad = root.join("bad.azshowtpl");
    std::fs::write(&bad, "no template").expect("written");
    assert!(matches!(run_job(&drive, Job::ImportTemplate { path: bad }), Outcome::TemplateAdded(Err(_))));
    assert!(matches!(run_job(&drive, Job::ReadyTemplate { deck: "d-1".into(), id: "../x".into() }), Outcome::TemplateReady(Err(_))));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_deck_that_another_device_changed_is_not_written_over() {
    let root = temp_root("parted");
    let drive = local_drive(root.clone());
    let seen = Seen::default();
    let mut deck = deck_with_pictures("mine", &["media/a.png"]);
    drive.put(&media_key("mine", "media/a.png"), b"picture").expect("written");
    let save = |deck: &Deck| run_job_seen(&drive, &seen, Job::Save { deck: Box::new(deck.clone()), own_title: format!("{} (mine)", deck.title) }, seen.number());
    assert!(matches!(save(&deck), Outcome::Saved(Ok(id)) if id == "mine"));
    deck.title = String::from("Second");
    assert!(matches!(save(&deck), Outcome::Saved(Ok(id)) if id == "mine"), "its own write is known");
    // the other device
    let theirs = Deck { title: String::from("Theirs"), ..deck.clone() };
    drive.put(&deck_key("mine"), theirs.to_json().as_bytes()).expect("written");
    deck.title = String::from("Third");
    let Outcome::Parted { from, to, title } = save(&deck) else { panic!("two decks") };
    assert_eq!(from, "mine");
    assert!(matches!(save(&deck), Outcome::Parted { to: again, .. } if again == to), "a save that was sent before the window knew makes no third deck");
    let read = |id: &str| match run_job_seen(&drive, &seen, Job::Load { id: id.to_string() }, 0) {
        Outcome::Loaded(Ok((deck, media))) => (deck.title, media.len()),
        other => panic!("{other:?}"),
    };
    assert_eq!(read("mine").0, "Theirs");
    assert_eq!(title, "Third (mine)");
    assert_eq!(read(&to), (title, 1), "with its pictures, and a title of its own");
    // the window that read the other one may change it
    assert!(matches!(save(&theirs), Outcome::Saved(Ok(id)) if id == "mine"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_export_does_not_replace_one_of_the_same_title() {
    let root = temp_root("exports");
    let drive = local_drive(root.clone());
    let export = |bytes: &[u8]| match run_job(&drive, Job::Export { name: String::from("Talk.pdf"), bytes: bytes.to_vec() }) {
        Outcome::Exported(Ok(key)) => key,
        other => panic!("{other:?}"),
    };
    assert_eq!(export(b"1"), "show/exports/Talk.pdf");
    assert_eq!(export(b"2"), "show/exports/Talk (2).pdf");
    assert_eq!(export(b"1"), "show/exports/Talk.pdf");
    let _ = std::fs::remove_dir_all(root);
}
