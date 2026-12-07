//! The words a callback says (doc/guide/en/architecture/localization.md): the engine hands a
//! running callback the language and the localizer of its window, so a [`t`] in a job's answer
//! does not depend on which thread laid out last, or on whether a layout pass has run.
//!
//! The choice between the callback's words and the thread's is tested as it is made
//! ([`choose_words`]); the engine's side of it (the words are set for every callback it
//! dispatches) is `dll/tests/a_callback_says_its_windows_words.rs`, and the whole path through
//! AzTasks is its scenario `examples/azul-tasks/e2e/tasks_first_start_says_no_raw_key.json`.
//!
//! The words said at the start of an app, before any window or callback, are the system's
//! language ([`register`], [`follow_system`]); each app's own start sites are tested in its
//! `l10n_tests.rs`.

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

/// What a thread that a layout pass ran on kept.
fn thread_with(localizer: Option<FluentLocalizerHandle>, locale: &str) -> Context {
    Context {
        localizer,
        locale: locale.to_string(),
        reported: BTreeSet::new(),
        strict: false,
        own: None,
        chosen: false,
    }
}

/// This thread is told to say the key and log it, as a release build does.
fn lenient() {
    CONTEXT.with(|c| c.borrow_mut().strict = false);
}

/// A key said where there is neither a layout pass nor a callback nor anything kept has no
/// words. A release build says the key and tells the app once per key. (A job's answer that
/// names a list with it would save the key.)
#[test]
fn a_thread_with_no_words_says_the_key_and_tells_once_per_key() {
    std::thread::spawn(|| {
        lenient();
        assert_eq!(t("aztasks-tasks"), "aztasks-tasks", "the key is the last resort");
        assert_eq!(t("aztasks-tasks"), "aztasks-tasks");
        assert_eq!(context_problems(), vec!["aztasks-tasks".to_string()], "told once");
        // appkit's own words are there for it, and every key without words is told
        assert_eq!(t("kit-general-language"), "Language");
        assert_eq!(
            context_problems(),
            vec!["aztasks-tasks".to_string(), "kit-general-language".to_string()],
        );
    })
    .join()
    .expect("the thread ends");
}

/// A thread that was handed the app's words says them in its language and tells nothing.
#[test]
fn a_thread_that_kept_the_apps_words_says_them_and_tells_nothing() {
    std::thread::spawn(|| {
        keep(&sources(&[
            ("en", "app-hello = Hello\n"),
            ("de", "app-hello = Hallo\n"),
        ]));
        set_locale("de-DE");
        assert_eq!(t("app-hello"), "Hallo");
        assert_eq!(locale(), "de-DE");
        assert!(context_problems().is_empty(), "{:?}", context_problems());
    })
    .join()
    .expect("the thread ends");
}

/// A debug build and a test do not say a key without words: the key is a panic, and the line
/// names the key and what to do. A release build says the key (above).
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
    assert!(line.contains("l10n::keep"), "the line says how to give the thread its words: {line}");
}

/// A thread that kept the app's words says them with no complaint in a debug build too.
#[test]
fn a_thread_that_kept_words_does_not_panic_by_default() {
    std::thread::spawn(|| {
        keep(&sources(&[("en", "app-hello = Hello\n")]));
        assert_eq!(t("app-hello"), "Hello");
    })
    .join()
    .expect("the thread ends");
}

/// A test (or a gate) that must not say a key without words says so, and the key is a panic.
#[test]
fn a_thread_told_to_deny_missing_words_panics_on_one() {
    let said = std::thread::spawn(|| {
        deny_missing_words();
        t("aztasks-tasks")
    })
    .join();
    assert!(said.is_err(), "no words, and the thread asked to hear of it");
}

/// The words the engine set for a callback are the window's: its language, whatever the thread
/// said at its last layout pass (another window's, or none), and its localizer.
#[test]
fn a_callback_says_the_words_of_its_window_not_the_threads() {
    let window = localizer_of(&[
        ("en", "app-hello = Hello\n"),
        ("de", "app-hello = Hallo\n"),
    ]);
    let kept = localizer_of(&[("en", "app-hello = Kept\n")]);
    // the last layout pass of this thread was another window's, in English
    let thread = thread_with(Some(kept.clone()), "en-US");

    let words = choose_words(Some("de-DE".to_string()), Some(window.clone()), &thread);
    assert!(words.in_callback);
    assert_eq!(words.locale, "de-DE", "the window's language, not the pass's");
    assert!(same_localizer(words.localizer.as_ref(), Some(&window)));
    let said = words
        .localizer
        .as_ref()
        .map(|l| l.translate(words.locale.as_str(), "app-hello", FmtArgVec::from_vec(Vec::new())));
    assert_eq!(said.as_ref().map(|s| s.as_str()), Some("Hallo"));
}

/// A window of an app that registered no translations has no localizer: what the thread kept is
/// the app's words, in the window's language.
#[test]
fn a_window_without_a_localizer_is_said_with_what_the_thread_kept() {
    let kept = localizer_of(&[("en", "app-hello = Hello\n"), ("de", "app-hello = Hallo\n")]);
    let thread = thread_with(Some(kept.clone()), "en-US");
    let words = choose_words(Some("de-DE".to_string()), None, &thread);
    assert!(words.in_callback);
    assert_eq!(words.locale, "de-DE");
    assert!(same_localizer(words.localizer.as_ref(), Some(&kept)));
}

/// With no callback running, the thread's own words stand: a layout pass, a test, a worker that
/// adopted a voice.
#[test]
fn with_no_callback_the_threads_words_stand() {
    let kept = localizer_of(&[("en", "app-hello = Hello\n")]);
    let thread = thread_with(Some(kept.clone()), "de-DE");
    let words = choose_words(None, None, &thread);
    assert!(!words.in_callback);
    assert_eq!(words.locale, "de-DE");
    assert!(same_localizer(words.localizer.as_ref(), Some(&kept)));
    // a thread with nothing: nothing, which the caller reports
    let words = choose_words(None, None, &thread_with(None, "en-US"));
    assert!(words.localizer.is_none());
}

/// Outside a callback the engine says nothing of a window: `locale()` and `Voice::here()` are the
/// thread's.
#[test]
fn outside_a_callback_the_language_is_the_threads() {
    std::thread::spawn(|| {
        assert_eq!(running_locale(), None);
        set_locale("de-DE");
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
/// the words it says are in the language of the system, the one the app's config carries.
#[test]
fn the_words_said_at_the_start_are_in_the_language_of_the_system() {
    std::thread::spawn(|| {
        register(&mut config_of_a_system_in("de-DE"), &HELLO);
        assert_eq!(locale(), "de-DE");
        assert_eq!(t("app-hello"), "Hallo");
        assert!(context_problems().is_empty(), "{:?}", context_problems());
    })
    .join()
    .expect("the thread ends");
}

/// A language the app chose before it built its config (AzMeet says its first words in the
/// Language setting's language) is not undone by `register`.
#[test]
fn a_language_the_app_chose_before_register_stays() {
    std::thread::spawn(|| {
        set_locale("en-US");
        register(&mut config_of_a_system_in("de-DE"), &HELLO);
        assert_eq!(locale(), "en-US");
        assert_eq!(t("app-hello"), "Hello");
    })
    .join()
    .expect("the thread ends");
}

/// The Language setting, applied after `register` (what every app's `start` does), wins.
#[test]
fn a_language_the_app_chooses_after_register_wins() {
    std::thread::spawn(|| {
        register(&mut config_of_a_system_in("de-DE"), &HELLO);
        assert_eq!(t("app-hello"), "Hallo");
        set_locale("en-US");
        assert_eq!(t("app-hello"), "Hello");
        // a second config (the kit builds one, the app another) does not undo the choice
        register(&mut config_of_a_system_in("de-DE"), &HELLO);
        assert_eq!(t("app-hello"), "Hello");
    })
    .join()
    .expect("the thread ends");
}

/// A config that says no language leaves the thread's: nothing is known of the system.
#[test]
fn a_system_that_says_no_language_changes_nothing() {
    std::thread::spawn(|| {
        follow_system("");
        assert_eq!(locale(), "en-US");
        follow_system("fr-FR");
        assert_eq!(locale(), "fr-FR");
        follow_system("");
        assert_eq!(locale(), "fr-FR");
    })
    .join()
    .expect("the thread ends");
}

/// A layout pass names the window's language without choosing it: the system's language still
/// reaches a thread whose pass said another.
#[test]
fn a_layout_pass_does_not_choose_the_language() {
    std::thread::spawn(|| {
        enter_layout("fr-FR", None);
        assert_eq!(locale(), "fr-FR");
        follow_system("de-DE");
        assert_eq!(locale(), "de-DE");
    })
    .join()
    .expect("the thread ends");
}
