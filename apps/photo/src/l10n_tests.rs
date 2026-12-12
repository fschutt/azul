//! AzPhoto's words in azul's localization: every key its source names is in resources/en.ftl
//! and resources/de.ftl and both parse; the engine gets them with appkit's; a language switch
//! changes a label. (The Language row is appkit's settings page's.) No window.

use std::path::Path;

use azul::{css::SystemLanguage, prelude::AppConfig};
use azul_appkit::{
    l10n::{set_locale, t},
    l10n_check::check,
};

use crate::l10n::{sources, DE, EN};

#[test]
fn every_key_of_azphoto_source_is_in_english_and_german_and_both_parse() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let problems = check(&manifest.join("src"), &["azphoto"], EN, DE);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_engine_gets_azphoto_words_and_appkits_in_english_and_german() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        for key in ["kit-general-language", "azphoto-menu-file"] {
            assert!(source.contains(&format!("{key} = ")), "{tag} lacks {key}");
        }
    }
}

#[test]
fn switching_the_language_changes_a_label_of_azphoto() {
    let _words = crate::l10n::in_english();
    assert_eq!(t("azphoto-menu-file"), "File");
    let _language = set_locale("de-DE");
    assert_eq!(t("azphoto-menu-file"), "Datei");
    let _language = set_locale("en-US");
}

/// What `start` does first on a desktop whose language is `language`: the app's words are
/// registered with the config of that system, before any window exists.
fn start_on_a_desktop_in(language: &str) -> azul_appkit::l10n::FluentWordsGuard {
    let mut config = AppConfig::create();
    config.system_style.language = SystemLanguage {
        id: language.into(),
        is_rtl: false,
    };
    crate::l10n::register(&mut config)
}

/// A start with nothing to open makes an untitled image before any window or callback has said a
/// language: its name is in the language of the desktop.
#[test]
fn the_untitled_image_of_a_start_is_named_in_the_language_of_the_desktop() {
    for (desktop, name) in [("de-DE", "Unbenannt"), ("en-US", "Untitled")] {
        std::thread::spawn(move || {
            let _words = start_on_a_desktop_in(desktop);
            assert_eq!(crate::untitled_document().0, name, "a desktop in {desktop}");
            // a path with no file name (`..`) opens as the same untitled document
            assert_eq!(crate::name_of(Path::new("..")), name);
        })
        .join()
        .expect("the thread ends");
    }
}

/// A photo opened at the start has one layer, named in the language of the desktop.
#[test]
fn the_layer_of_a_photo_opened_at_the_start_is_named_in_the_language_of_the_desktop() {
    for (desktop, layer) in [("de-DE", "Hintergrund"), ("en-US", "Background")] {
        std::thread::spawn(move || {
            let _words = start_on_a_desktop_in(desktop);
            let doc = crate::photo_document(1, 1, vec![0, 0, 0, 255]);
            assert_eq!(doc.layers.len(), 1);
            assert_eq!(doc.layers[0].name, layer, "a desktop in {desktop}");
        })
        .join()
        .expect("the thread ends");
    }
}
