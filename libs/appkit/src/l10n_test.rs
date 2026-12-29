//! The words the kit says (doc/guide/en/architecture/localization.md): the engine's one slot of
//! "the words of what runs on this thread", which a callback and a layout pass have set for them
//! and a guard sets for code that has no window.
//!
//! The kit keeps no state of its own, so a [`t`] says what the slot holds: the window's words in
//! a callback, a guard's words in `start()`, on a worker or in a test, and nothing on a thread
//! that has neither. The engine's side (the words are set for every callback and every layout
//! pass of its window) is `dll/tests/a_callback_says_its_windows_words.rs` and
//! `dll/tests/a_layout_pass_says_its_windows_words.rs`; the whole path through AzTasks is its
//! scenario `apps/tasks/e2e/tasks_first_start_says_no_raw_key.json`.
//!
//! The words said at the start of an app, before any window or callback, are the system's
//! language ([`register`]); each app's own start sites are tested in its `l10n_tests.rs`.

use azul::css::SystemLanguage;

use super::*;

/// A localizer of `(tag, source)` pairs.
fn localizer_of(sources: &[(&str, &str)]) -> FluentLocalizerHandle {
    let localizer = FluentLocalizerHandle::default();
    for (tag, source) in sources {
        assert!(localizer.add_resource(*tag, *source), "{tag} parses");
    }
    localizer
}

/// A debug build and a test do not say a key without words: the key is a panic, and the line
/// names the key and what to do. A release build says the key (below).
#[cfg(debug_assertions)]
#[test]
fn a_thread_with_no_words_panics_in_a_debug_build_and_in_a_test() {
    let said = std::thread::spawn(|| t("aztasks-tasks")).join();
    let panic = said.expect_err("no words, no key said");
    let line = panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_string()))
        .unwrap_or_default();
    assert!(line.contains("[l10n] `aztasks-tasks` said with no words"), "{line}");
    assert!(
        line.contains("l10n::keep") && line.contains("Voice"),
        "the line says how to give the thread its words: {line}"
    );
}

/// A release build says the key where there are no words, and the app is told once per key.
#[cfg(not(debug_assertions))]
#[test]
fn a_thread_with_no_words_says_the_key_in_a_release_build() {
    std::thread::spawn(|| {
        assert_eq!(t("aztasks-tasks"), "aztasks-tasks", "the key is the last resort");
        assert_eq!(t("aztasks-tasks"), "aztasks-tasks");
    })
    .join()
    .expect("the thread ends");
}

/// The app is English and the system German: the reason in the system's own dialog is German, and the app goes on in English.
#[test]
fn a_dialog_of_the_system_has_the_words_of_the_systems_language() {
    let words = localizer_of(&[("en", "kit-test-reason = log in"), ("de", "kit-test-reason = Sie anzumelden")]);
    let _app = words.enter_words("en-US");
    for (system, says) in [("de-DE", "Sie anzumelden"), ("de", "Sie anzumelden"), ("en-GB", "log in"), ("fr-FR", "log in"), ("", "log in")] {
        let _system = for_system_dialog(system);
        assert_eq!(t("kit-test-reason"), says, "{system:?}");
    }
    assert_eq!(t("kit-test-reason"), "log in");
}

/// A finding about a key is written once: the engine's diagnostics keep what was told.
#[test]
fn a_finding_about_a_key_is_told_once() {
    assert!(FluentLocalizerHandle::report_once("aztest-told-once", "the first time"));
    assert!(!FluentLocalizerHandle::report_once("aztest-told-once", "the second time"));
    assert!(FluentLocalizerHandle::report_once("aztest-told-once-other", "another key"));
}

/// A thread that was handed the app's words says them in its language, and a thread that was not
/// says none.
#[test]
fn a_thread_that_kept_the_apps_words_says_them() {
    std::thread::spawn(|| {
        let _words = keep(&sources(&[
            ("en", "app-hello = Hello\n"),
            ("de", "app-hello = Hallo\n"),
        ]));
        assert_eq!(t("app-hello"), "Hello");
        let _language = set_locale("de-DE");
        assert_eq!(t("app-hello"), "Hallo");
        assert_eq!(locale(), "de-DE");
    })
    .join()
    .expect("the thread ends");
}

/// The words a window's callback has are the window's: its language and its localizer, over what
/// the thread kept, and the thread's words are back when the callback returns.
#[test]
fn a_callback_says_the_words_of_its_window_and_the_threads_are_back_after() {
    let _kept = keep(&sources(&[("en", "app-hello = Kept\n")]));
    let window = localizer_of(&[
        ("en", "app-hello = Hello\n"),
        ("de", "app-hello = Hallo\n"),
    ]);
    {
        let _pass = window.enter_words("de-DE");
        assert_eq!(locale(), "de-DE", "the window's language");
        assert_eq!(t("app-hello"), "Hallo", "the window's localizer, not the kept one");
        {
            let _switched = set_locale("en-US");
            assert_eq!(t("app-hello"), "Hello", "a language chosen inside keeps the window's words");
        }
        assert_eq!(t("app-hello"), "Hallo");
    }
    assert_eq!(locale(), "en-US");
    assert_eq!(t("app-hello"), "Kept", "the thread's own words are back");
}

/// Outside a callback the language is the one the guard says: `locale()` and `Voice::here()`.
#[test]
fn outside_a_callback_the_language_is_the_guards() {
    std::thread::spawn(|| {
        assert_eq!(locale(), "en-US", "no words: English");
        let _language = set_locale("de-DE");
        assert_eq!(locale(), "de-DE");
        assert_eq!(format!("{:?}", Voice::here()), "Voice { locale: \"de-DE\", .. }");
    })
    .join()
    .expect("the thread ends");
}

/// An app config of a system whose language is `language` (a German desktop).
fn config_of_a_system_in(language: &str) -> AppConfig {
    let mut config = AppConfig::create();
    config.system_style.language = SystemLanguage {
        id: AzString::from(language),
        is_rtl: false,
    };
    config
}

/// The resources of a one-word app.
const HELLO: [(&str, &str); 2] = [("en", "app-hello = Hello\n"), ("de", "app-hello = Hallo\n")];

/// `start()` runs before a window exists, so no layout pass and no callback has said a language:
/// the words it says are in the language of the system, the one the app's config carries, for as
/// long as it holds the guard `register` returned.
#[test]
fn the_words_said_at_the_start_are_in_the_language_of_the_system() {
    std::thread::spawn(|| {
        let start = register(&mut config_of_a_system_in("de-DE"), &HELLO);
        assert_eq!(locale(), "de-DE");
        assert_eq!(t("app-hello"), "Hallo");
        drop(start);
        assert_eq!(locale(), "en-US", "the guard dropped: no words of the start are said");
    })
    .join()
    .expect("the thread ends");
}

/// The Language setting, applied after `register` (what every app's `start` does), wins over the
/// system's language, and the system's is back when the choice's guard drops.
#[test]
fn a_language_the_app_chooses_after_register_wins() {
    std::thread::spawn(|| {
        let _start = register(&mut config_of_a_system_in("de-DE"), &HELLO);
        assert_eq!(t("app-hello"), "Hallo");
        {
            let _language = set_locale("en-US");
            assert_eq!(t("app-hello"), "Hello");
            assert_eq!(locale(), "en-US");
        }
        assert_eq!(t("app-hello"), "Hallo");
    })
    .join()
    .expect("the thread ends");
}

/// A config that says no language (nothing is known of the system) starts in English.
#[test]
fn a_system_that_says_no_language_starts_in_english() {
    std::thread::spawn(|| {
        let _start = register(&mut config_of_a_system_in(""), &HELLO);
        assert_eq!(locale(), "en-US");
        assert_eq!(t("app-hello"), "Hello");
    })
    .join()
    .expect("the thread ends");
}

/// A language the system has no words for says English, and the words of the start say it too.
#[test]
fn a_language_without_words_of_its_own_says_english() {
    std::thread::spawn(|| {
        let _start = register(&mut config_of_a_system_in("fr-FR"), &HELLO);
        assert_eq!(locale(), "fr-FR");
        assert_eq!(t("app-hello"), "Hello");
    })
    .join()
    .expect("the thread ends");
}
