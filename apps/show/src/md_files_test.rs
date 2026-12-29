use std::path::PathBuf;

use super::*;
use crate::{
    markdown::Diag,
    model::{Anchor, ImageFit, LayoutKind, ObjectKind, PlaceholderRole, SlideSize, Theme},
    storage::{local_drive, media_of},
    structure::insert_object,
};

fn temp_root(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("azshow-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    dir
}

/// The bytes of a picture, as far as its kind goes.
fn png(rest: &[u8]) -> Vec<u8> {
    [b"\x89PNG\r\n\x1a\n", rest].concat()
}

fn options(id: &str) -> ImportOptions {
    ImportOptions { id: id.to_string(), theme: Theme::office(), default_title: String::from("Untitled") }
}

/// A deck of one content slide with a picture in the text and one behind the slide.
fn deck_with_pictures(drive: &dyn Drive) -> Deck {
    let mut deck = Deck::new("deck-1", "My talk: part 1", Theme::office(), SlideSize::Wide);
    deck.add_slide(1, LayoutKind::TitleAndContent);
    for e in &mut deck.slides[1].elements {
        match e.placeholder {
            Some(PlaceholderRole::Title) => e.body_mut().expect("text").set_text("Pictures"),
            Some(PlaceholderRole::Body) => e.body_mut().expect("text").set_text("a line"),
            _ => {}
        }
    }
    let id = insert_object(&mut deck, 1, Anchor { role: PlaceholderRole::Body, after_paragraph: 1 }, ObjectKind::Image).expect("object");
    deck.slides[1].element_mut(id).expect("element").kind =
        ElementKind::Image { media: String::from("media/photo.png"), fit: ImageFit::Contain };
    deck.slides[1].background_image = Some(crate::model::BackgroundImage { media: String::from("media/ground.png"), fit: ImageFit::Cover });
    drive.put(&media_key("deck-1", "media/photo.png"), &png(&[1, 2, 3])).expect("put");
    drive.put(&media_key("deck-1", "media/ground.png"), &png(&[4, 5, 6, 7])).expect("put");
    deck
}

#[test]
fn a_deck_goes_out_as_a_folder_with_its_pictures_and_comes_in_as_a_deck_of_its_own() {
    let root = temp_root("md-trip");
    let drive = local_drive(root.clone());
    let deck = deck_with_pictures(&drive);
    let out = export_markdown(&drive, &deck, &ExportOptions::default()).expect("exported");
    assert_eq!(out.key, "show/exports/my-talk-part-1/deck.md");
    assert_eq!(out.pictures_missing, 0);
    let folder = root.join("show").join("exports").join("my-talk-part-1");
    assert!(folder.join("deck.md").is_file());
    assert_eq!(std::fs::read(folder.join("media").join("photo.png")).expect("photo"), png(&[1, 2, 3]));
    assert_eq!(std::fs::read(folder.join("media").join("ground.png")).expect("ground"), png(&[4, 5, 6, 7]));
    // another data folder reads the folder back
    let other = local_drive(temp_root("md-trip-other"));
    let made = import_markdown(&other, &folder.join("deck.md"), &options("deck-2")).expect("imported");
    assert_eq!(made.pictures_missing, 0);
    assert!(!made.report.diagnostics.iter().any(|d| matches!(d, Diag::MediaRefused(_) | Diag::MediaRemote(_))), "{:?}", made.report.diagnostics);
    let (back, pictures) = made.loaded;
    assert_eq!(back.id, "deck-2");
    assert_eq!(back.slides.len(), 2);
    let keys = media_of(&back);
    assert_eq!(keys.len(), 2);
    assert!(keys.iter().all(|k| k.starts_with("media/md-") && !k["media/".len()..].contains('/')), "{keys:?}");
    assert_eq!(pictures.len(), 2);
    for (key, bytes) in &pictures {
        assert_eq!(&other.get(&media_key("deck-2", key)).expect("the picture is in the deck's folder"), bytes);
    }
    let photo = keys.iter().find(|k| k.ends_with("photo.png")).expect("the photo");
    assert_eq!(pictures.iter().find(|(k, _)| k == photo).expect("bytes").1, png(&[1, 2, 3]));
    // the deck itself is written
    assert!(other.get(&deck_key("deck-2")).is_ok());
    assert_eq!(Deck::from_json(&String::from_utf8(other.get(&deck_key("deck-2")).expect("deck")).expect("utf8")).expect("a deck").slides.len(), 2);
}

#[test]
fn a_picture_the_folder_lacks_is_counted_and_a_path_that_leaves_the_folder_is_refused_and_never_read() {
    let root = temp_root("md-missing");
    let drive = local_drive(root.clone());
    std::fs::write(root.join("secret.png"), png(&[9, 9])).expect("written");
    let folder = root.join("talk");
    std::fs::create_dir_all(folder.join("pics")).expect("folder");
    std::fs::write(folder.join("pics").join("here.png"), png(&[1])).expect("written");
    let text = "# A\n\n![](pics/here.png)\n\n---\n\n# B\n\n![](pics/gone.png)\n\n![](../secret.png)\n";
    std::fs::write(folder.join("deck.md"), text).expect("written");
    let made = import_markdown(&drive, &folder.join("deck.md"), &options("deck-9")).expect("imported");
    assert_eq!(made.pictures_missing, 1, "gone.png");
    assert!(made.report.diagnostics.contains(&Diag::MediaRefused(1)), "{:?}", made.report.diagnostics);
    let (deck, pictures) = made.loaded;
    assert_eq!(pictures.len(), 1);
    assert_eq!(pictures[0].1, png(&[1]));
    assert!(pictures[0].0.starts_with("media/md-000-here"), "{}", pictures[0].0);
    assert!(deck.slides.len() == 2);
    // nothing of the folder above was copied
    assert!(drive.get(&media_key("deck-9", "media/secret.png")).is_err());
}

/// The text of somebody else names a file that lies beside it, for example in Downloads. The person imports the text and sends the deck back:
/// the file must not travel in it, whatever it is called.
#[test]
fn a_file_beside_the_text_that_is_no_picture_does_not_travel_in_the_deck() {
    let root = temp_root("md-private");
    let drive = local_drive(root.join("data"));
    let folder = root.join("Downloads");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("taxes-2025.pdf"), b"%PDF-1.7 private").expect("written");
    std::fs::write(folder.join("keys.png"), b"-----BEGIN private").expect("written");
    std::fs::write(folder.join("page.svg"), b"<html>private <svg></svg></html>").expect("written");
    std::fs::write(folder.join("here.png"), png(&[1])).expect("written");
    std::fs::write(folder.join("deck.md"), "# A\n\n![](taxes-2025.pdf)\n\n![](keys.png)\n\n![](page.svg)\n\n![](here.png)\n").expect("written");
    let made = import_markdown(&drive, &folder.join("deck.md"), &options("deck-9")).expect("imported");
    let (deck, pictures) = made.loaded;
    assert_eq!(pictures.iter().map(|(_, bytes)| bytes.clone()).collect::<Vec<_>>(), [png(&[1])]);
    assert_eq!(made.pictures_missing, 3, "the person is told");
    for object in azul_storage::ops::list_folder_all(&drive, "show/deck-9/media/").expect("listed").objects {
        assert_eq!(drive.get(&object.key).expect("read"), png(&[1]), "{}", object.key);
    }
    assert!(!deck.to_json().contains("private"));
}

/// The folder came with the text (an archive that was unpacked), and a name in it is a link to a picture of the person.
#[cfg(unix)]
#[test]
fn a_link_beside_the_text_is_not_followed() {
    let root = temp_root("md-link");
    let drive = local_drive(root.join("data"));
    std::fs::create_dir_all(root.join("Pictures")).expect("folder");
    std::fs::write(root.join("Pictures").join("passport.png"), png(b"private")).expect("written");
    let folder = root.join("talk");
    std::fs::create_dir_all(&folder).expect("folder");
    std::os::unix::fs::symlink(root.join("Pictures").join("passport.png"), folder.join("a.png")).expect("a link");
    std::os::unix::fs::symlink(root.join("Pictures"), folder.join("pics")).expect("a link");
    std::fs::write(folder.join("deck.md"), "# A\n\n![](a.png)\n\n![](pics/passport.png)\n").expect("written");
    let made = import_markdown(&drive, &folder.join("deck.md"), &options("deck-9")).expect("imported");
    assert!(made.loaded.1.is_empty());
    assert_eq!(made.pictures_missing, 2);
}

#[test]
fn a_picture_is_known_by_what_is_in_it() {
    let svg = "<?xml version=\"1.0\"?>\n<!-- a > b -->\n<!DOCTYPE svg>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    for picture in [png(&[]), b"\xff\xd8\xff\xe0".to_vec(), b"GIF89a".to_vec(), b"RIFF\x10\0\0\0WEBPVP8 ".to_vec(), b"BM\x46\0\0\0\0\0\0\0".to_vec(), svg.into()] {
        assert_eq!(content_of(&picture), Content::Picture, "{}", String::from_utf8_lossy(&picture));
    }
    for video in [b"\0\0\0\x18ftypmp42".to_vec(), b"\x1a\x45\xdf\xa3webm".to_vec()] {
        assert_eq!(content_of(&video), Content::Video, "{}", String::from_utf8_lossy(&video));
    }
    for other in [&b"%PDF-1.7"[..], b"PK\x03\x04", b"BM is a text", b"<html><svg/></html>", b"<!-- never closed <svg", b""] {
        assert_eq!(content_of(other), Content::Other, "{}", String::from_utf8_lossy(other));
    }
}

#[test]
fn the_file_of_a_deck_without_pictures_and_a_title_that_is_no_name_get_a_folder() {
    let root = temp_root("md-plain");
    let drive = local_drive(root.clone());
    let mut deck = Deck::new("deck-1", "\u{00e4}\u{00f6}", Theme::office(), SlideSize::Wide);
    deck.slides[0].notes = String::from("notes");
    let out = export_markdown(&drive, &deck, &ExportOptions::default()).expect("exported");
    assert_eq!(out.key, "show/exports/deck/deck.md");
    assert_eq!(export_folder("A  B"), "show/exports/a-b");
    assert_eq!(export_folder(""), "show/exports/deck");
    // a picture the text names and the deck lacks is counted, the text is written anyway
    let mut with_missing = deck_with_pictures(&drive);
    with_missing.slides[1].background_image = Some(crate::model::BackgroundImage { media: String::from("media/absent.png"), fit: ImageFit::Cover });
    let out = export_markdown(&drive, &with_missing, &ExportOptions::default()).expect("exported");
    assert_eq!(out.pictures_missing, 1);
    // a key that is no plain name of the deck's folder is never copied
    with_missing.slides[1].background_image = Some(crate::model::BackgroundImage { media: String::from("../../x.png"), fit: ImageFit::Cover });
    let out = export_markdown(&drive, &with_missing, &ExportOptions::default()).expect("exported");
    assert_eq!(out.pictures_missing, 1);
}

#[test]
fn the_pictures_of_a_deck_are_renamed_everywhere_they_stand() {
    let drive = local_drive(temp_root("md-rekey"));
    let mut deck = deck_with_pictures(&drive);
    rekey_deck(
        &mut deck,
        &[
            (String::from("media/photo.png"), String::from("media/a.png")),
            (String::from("media/ground.png"), String::from("media/b.png")),
        ],
    );
    assert_eq!(media_of(&deck), ["media/b.png", "media/a.png"]);
    assert_eq!(flat_key(7, "pics/My Photo (1).png"), "media/md-007-My-Photo--1-.png");
    assert!(flat_key(0, &"x".repeat(500)).len() < 80);
}
