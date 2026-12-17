//! AzShow's words in azul's localization: every key its source names is in resources/en.ftl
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
fn every_key_of_azshow_source_is_in_english_and_german_and_both_parse() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let problems = check(&manifest.join("src"), &["azshow"], EN, DE);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_engine_gets_azshow_words_and_appkits_in_english_and_german() {
    let sources = sources();
    let tags: Vec<&str> = sources.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(tags, vec!["en", "de"]);
    for (tag, source) in &sources {
        for key in ["kit-general-language", "azshow-tab-home"] {
            assert!(source.contains(&format!("{key} = ")), "{tag} lacks {key}");
        }
    }
}

#[test]
fn switching_the_language_changes_a_label_of_azshow() {
    let _words = crate::l10n::in_english();
    assert_eq!(t("azshow-tab-home"), "HOME");
    let _language = set_locale("de-DE");
    assert_eq!(t("azshow-tab-home"), "START");
    let _language = set_locale("en-US");
}

#[test]
fn the_words_of_the_window_the_rail_and_the_pane_speak_german_too() {
    let _words = crate::l10n::in_english();
    assert_eq!(t("azshow-tab-present"), "PRESENT");
    assert_eq!(t("azshow-quick-next-layout"), "Next layout");
    assert_eq!(t("azshow-pane-find"), "Find and replace");
    let _language = set_locale("de-DE");
    assert_eq!(t("azshow-tab-present"), "PR\u{c4}SENTIEREN");
    assert_eq!(t("azshow-quick-next-layout"), "N\u{e4}chstes Layout");
    assert_eq!(t("azshow-pane-find"), "Suchen und Ersetzen");
    let _language = set_locale("en-US");
}

/// The things AzShow names in English (`crate::l10n::word`): no key in the source names their
/// words, so the scanner above does not see them - every one is in both resources.
#[test]
fn every_view_layout_shape_effect_transition_size_page_and_role_has_its_words() {
    use crate::{
        app::{BackstagePage, View},
        model::{AnimationEffect, LayoutKind, PlaceholderRole, ShapeKind, SlideSize, TransitionKind},
    };
    let mut named: Vec<(&str, String)> = Vec::new();
    named.extend(View::ALL.iter().map(|v| ("view", v.label().to_string())));
    named.extend(BackstagePage::NAV.iter().map(|p| ("backstage", p.label().to_string())));
    named.extend(LayoutKind::ALL.iter().map(|l| ("layout", l.label().to_string())));
    named.extend(ShapeKind::ALL.iter().map(|k| ("shape", k.label().to_string())));
    named.extend(AnimationEffect::ALL.iter().map(|e| ("effect", e.label().to_string())));
    named.extend(TransitionKind::ALL.iter().map(|k| ("transition", k.label().to_string())));
    named.extend([SlideSize::Wide, SlideSize::Standard].iter().map(|z| ("size", z.label().to_string())));
    let roles = [
        PlaceholderRole::Title,
        PlaceholderRole::Subtitle,
        PlaceholderRole::Body,
        PlaceholderRole::Body2,
        PlaceholderRole::Heading,
        PlaceholderRole::Heading2,
    ];
    named.extend(roles.iter().map(|r| ("role", format!("{r:?}"))));
    for (what, name) in &named {
        let key = azul_appkit::l10n::named_key(crate::ABOUT.name, what, name);
        for (tag, source) in [("en", EN), ("de", DE)] {
            assert!(source.contains(&format!("\n{key} = ")), "{tag} lacks {key} ({name})");
        }
    }
    let _words = crate::l10n::in_english();
    assert_eq!(crate::l10n::word("view", "Slide Sorter"), "Slide Sorter");
    let _language = set_locale("de-DE");
    assert_eq!(crate::l10n::word("view", "Slide Sorter"), "Foliensortierung");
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

/// A start with nothing to open makes a blank deck before any window or callback has said a
/// language: its title is in the language of the desktop.
#[test]
fn the_blank_deck_of_a_start_is_titled_in_the_language_of_the_desktop() {
    for (desktop, title) in [("de-DE", "Pr\u{e4}sentation"), ("en-US", "Presentation")] {
        std::thread::spawn(move || {
            let _words = start_on_a_desktop_in(desktop);
            let st = crate::app::AppState::new(crate::Args::default(), std::path::PathBuf::from("data"));
            assert_eq!(crate::blank_deck(&st).title, title, "a desktop in {desktop}");
        })
        .join()
        .expect("the thread ends");
    }
}
