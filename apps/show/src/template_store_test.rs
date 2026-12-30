use std::path::PathBuf;

use super::*;
use crate::{
    model::{Element, ElementKind, Frame, ImageFit, SlideSize, Theme},
    storage::{local_drive, media_of},
    template::{builtins, Ground},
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

/// A template named "Brand" with a logo on its title slide and a picture behind its section header.
fn brand() -> (Template, BTreeMap<String, Vec<u8>>) {
    let mut template = Template::from_code("brand", "Brand", Theme::office(), SlideSize::Wide);
    let logo = Element::new(
        1,
        Frame::new(1700.0, 40.0, 160.0, 80.0),
        ElementKind::Image { media: String::from("media/logo.png"), fit: ImageFit::Contain },
    );
    template.layouts[0].fixed.push(logo);
    template.layouts[2].ground = Some(Ground::Image { media: String::from("media/ground.png"), fit: ImageFit::Cover });
    let mut media = BTreeMap::new();
    media.insert(String::from("media/logo.png"), vec![1u8, 2, 3, 4]);
    media.insert(String::from("media/ground.png"), vec![9u8; 100]);
    (template, media)
}

fn plain(id: &str, name: &str) -> Template {
    Template::from_code(id, name, Theme::office(), SlideSize::Wide)
}

#[test]
fn the_keys_of_a_template_folder_and_the_ids_they_name() {
    assert_eq!(template_key("brand"), "show/templates/brand/template.json");
    assert_eq!(template_media_key("brand", "media/logo.png"), "show/templates/brand/media/logo.png");
    assert_eq!(template_id_of("show/templates/brand/template.json"), Some("brand"));
    for key in [
        "show/templates/brand/media/logo.png",
        "show/templates/template.json",
        "show/templates//template.json",
        "show/templates/a/b/template.json",
        "show/templates/Brand/template.json",
        "show/brand/template.json",
        "show/brand/deck.json",
    ] {
        assert_eq!(template_id_of(key), None, "{key}");
    }
}

#[test]
fn saved_templates_are_listed_by_name_and_load_with_their_pictures() {
    let drive = local_drive(temp_root("tpl-list"));
    let (brand, media) = brand();
    save_template(&drive, &brand, &media).expect("saved");
    save_template(&drive, &plain("alpha", "alpha plain"), &BTreeMap::new()).expect("saved");
    save_template(&drive, &plain("zeta", "Zeta"), &BTreeMap::new()).expect("saved");
    // a folder that holds no readable template.json is not listed, nor is a stray file
    drive.put("show/templates/broken/template.json", b"{ not json").expect("put");
    drive.put("show/templates/stray.txt", b"x").expect("put");
    let listed = list_templates(&drive).expect("listed");
    assert_eq!(
        listed,
        [
            TemplateSummary { id: String::from("alpha"), name: String::from("alpha plain") },
            TemplateSummary { id: String::from("brand"), name: String::from("Brand") },
            TemplateSummary { id: String::from("zeta"), name: String::from("Zeta") },
        ]
    );
    let loaded = load_template(&drive, "brand").expect("loaded");
    assert_eq!(loaded.template, brand);
    assert_eq!(loaded.media, media);
    // a deck's decks list does not see the templates
    assert!(crate::storage::deck_id_of("show/templates/brand/template.json").is_none());
}

#[test]
fn a_picture_the_folder_lacks_is_left_out_and_an_unsafe_name_is_refused() {
    let drive = local_drive(temp_root("tpl-lack"));
    let (brand, _) = brand();
    save_template(&drive, &brand, &BTreeMap::new()).expect("saved");
    let loaded = load_template(&drive, "brand").expect("loaded");
    assert!(loaded.media.is_empty());
    assert_eq!(loaded.template.media_keys().len(), 2);
    assert!(load_template(&drive, "nothing-here").is_err());
    assert!(load_template(&drive, "../brand").is_err());
    let mut bad = brand.clone();
    bad.id = String::from("../escape");
    assert!(save_template(&drive, &bad, &BTreeMap::new()).is_err());
    bad.id = String::new();
    assert!(save_template(&drive, &bad, &BTreeMap::new()).is_err());
    let mut media = BTreeMap::new();
    media.insert(String::from("../outside.png"), vec![1u8]);
    assert!(save_template(&drive, &brand, &media).is_err());
}

#[test]
fn a_template_goes_out_as_one_file_and_comes_in_again_whole() {
    let root = temp_root("tpl-file");
    let drive = local_drive(root.clone());
    let (brand, media) = brand();
    save_template(&drive, &brand, &media).expect("saved");
    let key = export_template_file(&drive, "brand").expect("exported");
    assert_eq!(key, "show/exports/brand.azshowtpl");
    let file = root.join("show").join("exports").join("brand.azshowtpl");
    assert!(file.is_file());
    // another person's data folder
    let other = local_drive(temp_root("tpl-file-other"));
    let imported = import_template_file(&other, &file).expect("imported");
    assert_eq!(imported.template, brand);
    assert_eq!(imported.media, media);
    assert_eq!(load_template(&other, "brand").expect("loaded").media, media);
    assert_eq!(list_templates(&other).expect("listed").len(), 1);
}

/// A template from a stranger has the id of the person's own: the own one stays as it is, and the other is added beside it. The same file
/// once more adds nothing.
#[test]
fn a_template_that_comes_in_never_takes_the_place_of_one_that_is_there() {
    let root = temp_root("tpl-same-id");
    let drive = local_drive(root.clone());
    let (own, own_pictures) = brand();
    save_template(&drive, &own, &own_pictures).expect("saved");
    let theirs = plain("brand", "Brand");
    let file = root.join("theirs.azshowtpl");
    std::fs::write(&file, write_file(&theirs, &BTreeMap::new()).expect("a file")).expect("written");
    for _ in 0..2 {
        let added = import_template_file(&drive, &file).expect("added");
        assert_eq!((added.template.id.as_str(), added.template.name.as_str()), ("brand-2", "Brand (2)"));
        let there = load_template(&drive, "brand").expect("the own one");
        assert_eq!((there.template, there.media), (own.clone(), own_pictures.clone()));
        assert_eq!(list_templates(&drive).expect("listed").len(), 2);
    }
    // the own one, written to a file and picked again, is there already
    let key = export_template_file(&drive, "brand").expect("exported");
    assert_eq!(import_template_file(&drive, &root.join(key)).expect("read").template, own);
    assert_eq!(list_templates(&drive).expect("listed").len(), 2);
}

/// The longest id has room for its number, and is a folder's name with it.
#[test]
fn a_long_id_with_a_number_is_still_an_id() {
    let long = format!("{}-{}", "a".repeat(MAX_TITLE_CHARS - 3), "bc");
    let made = numbered(&long, "-2");
    assert_eq!(made, format!("{}-2", "a".repeat(MAX_TITLE_CHARS - 3)));
    assert_eq!(slug(&made), made);
}

#[test]
fn a_file_that_is_no_template_is_refused_with_its_reason() {
    let root = temp_root("tpl-refuse");
    let drive = local_drive(root.clone());
    let file = root.join("deck.azshowtpl");
    std::fs::write(&file, b"{\"format\":\"azshow.deck\",\"version\":1}").expect("written");
    let refused = import_template_file(&drive, &file).expect_err("another format");
    assert!(format!("{refused:?}").contains("azshow.deck"), "{refused:?}");
    std::fs::write(&file, b"{\"format\":\"azshow.template\",\"version\":99}").expect("written");
    let refused = import_template_file(&drive, &file).expect_err("a newer version");
    assert!(format!("{refused:?}").contains("version 99"), "{refused:?}");
    assert!(import_template_file(&drive, &root.join("missing.azshowtpl")).is_err());
    assert!(list_templates(&drive).expect("listed").is_empty());
}

#[test]
fn a_deck_takes_a_template_and_its_pictures_go_into_the_decks_folder() {
    let drive = local_drive(temp_root("tpl-apply"));
    let (brand, media) = brand();
    save_template(&drive, &brand, &media).expect("saved");
    let file = load_template(&drive, "brand").expect("loaded");
    let mut deck = Deck::new("deck-1", "A deck", Theme::office(), SlideSize::Wide);
    let applied = apply_to_deck(&drive, &mut deck, &file).expect("applied");
    assert_eq!(applied.missing, 0);
    assert_eq!(deck.template.as_ref().map(|t| t.id.as_str()), Some("brand"));
    let keys = media_of(&deck);
    assert_eq!(keys, ["media/tpl-brand-logo.png", "media/tpl-brand-ground.png"]);
    for key in &keys {
        assert!(drive.get(&media_key("deck-1", key)).is_ok(), "{key}");
    }
    assert_eq!(drive.get(&media_key("deck-1", "media/tpl-brand-logo.png")).expect("get"), [1u8, 2, 3, 4]);
    assert_eq!(applied.pictures.len(), 2);
    // the deck is whole without the template: it names its own copies
    assert!(deck.layouts.as_ref().expect("layouts").media_keys().iter().all(|k| k.starts_with("media/tpl-brand-")));
    // a template whose file lacks a picture: counted, the layouts draw without it
    let mut lacking = file.clone();
    lacking.media.remove("media/ground.png");
    let mut second = Deck::new("deck-2", "Second", Theme::office(), SlideSize::Wide);
    let applied = apply_to_deck(&drive, &mut second, &lacking).expect("applied");
    assert_eq!(applied.missing, 1);
    assert_eq!(applied.pictures.len(), 1);
}

#[test]
fn a_built_in_template_is_applied_with_no_pictures() {
    let drive = local_drive(temp_root("tpl-builtin"));
    let built = builtins(SlideSize::Wide).remove(1);
    let file = TemplateFile { template: built.clone(), media: BTreeMap::new(), diagnostics: Vec::new() };
    let mut deck = Deck::new("deck-3", "Built in", Theme::office(), SlideSize::Wide);
    let applied = apply_to_deck(&drive, &mut deck, &file).expect("applied");
    assert_eq!((applied.missing, applied.pictures.len()), (0, 0));
    assert_eq!(deck.theme.name, built.theme.name);
    assert_eq!(deck.template.expect("template").id, built.id);
}

#[test]
fn a_file_names_its_template_and_a_saved_one_wins_over_a_built_in_of_the_same_name() {
    let saved = vec![
        TemplateSummary { id: String::from("brand"), name: String::from("Brand") },
        TemplateSummary { id: String::from("my-office"), name: String::from("Office") },
    ];
    let size = SlideSize::Wide;
    for wanted in ["Brand", "brand", "  BRAND ", "Brand!"] {
        assert_eq!(find_by_name(wanted, &saved, size), Some(Pick::Saved(String::from("brand"))), "{wanted}");
    }
    // a name both have: the saved one
    assert_eq!(find_by_name("office", &saved, size), Some(Pick::Saved(String::from("my-office"))));
    assert_eq!(find_by_name("office", &[], size), Some(Pick::Built(String::from("office"))));
    assert_eq!(find_by_name("Stone Deep", &[], size), Some(Pick::Built(String::from("stone-deep"))));
    // the id names it too
    assert_eq!(find_by_name("my-office", &saved, size), Some(Pick::Saved(String::from("my-office"))));
    for wanted in ["", "   ", "!!!", "No such template"] {
        assert_eq!(find_by_name(wanted, &saved, size), None, "{wanted:?}");
    }
    let office = built_in(size, "office").expect("the built-in Office");
    assert_eq!(office.name, "Office");
    assert!(built_in(size, "brand").is_none());
}
