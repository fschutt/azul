//! Source-level contract verifying Android forwards system locale changes to the engine.
//!
//! Reads the framework's locale list (`Configuration.getLocales()` through JNI, else `AConfiguration`
//! language/country), maps it via `SystemLanguage::from_platform_tag`, and injects it at window creation, on
//! `ConfigChanged` (with manifest `locale` handling), at every resume and in the once-a-second read.
//!
//! Run: `CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_language_contract.rs -o /tmp/t && /tmp/t`

use std::{fs, path::Path};

/// The code of a Rust file: comments and doc comments dropped.
fn code_of(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    let src = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    src.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn shell() -> String {
    code_of("dll/src/desktop/shell2/android/mod.rs")
}

/// The text of `fn <name>(` up to the closing brace at column 0.
fn function<'a>(code: &'a str, name: &str) -> &'a str {
    let start = code
        .find(&format!("fn {name}("))
        .unwrap_or_else(|| panic!("the shell has `fn {name}(`"));
    let rest = &code[start..];
    let end = rest.find("\n}\n").unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn the_language_is_made_of_the_frameworks_tag_or_the_configurations_language_and_country_by_the_engines_function() {
    let code = shell();
    let tag = function(&code, "language_tag");
    assert!(
        tag.contains("read_language_tag("),
        "the framework's own list of locales (JNI: Configuration.getLocales), which the system updates before it tells the activity"
    );
    assert!(tag.contains(".language()"), "else the NDK's AConfiguration_getLanguage");
    assert!(tag.contains(".country()"), "and its country");
    let language_of = function(&code, "language_of");
    assert!(language_of.contains("language_tag("), "the tag of the phone's first language");
    assert!(
        language_of.contains("SystemLanguage::from_platform_tag"),
        "the tag is made by the engine's host-tested function, not by a copy of it in the shell"
    );
}

#[test]
fn the_window_is_made_with_the_phones_language_not_the_platform_defaults() {
    let code = shell();
    let main = function(&code, "android_main");
    let language = main
        .find("config.system_style.language = language")
        .expect("android_main puts the phone's language into the style");
    let window = main
        .find("AndroidWindow::new(")
        .expect("android_main makes the window");
    assert!(
        language < window,
        "the style is cloned into the window when it is made: the language has to be in it by then"
    );
    assert!(main.contains("mut config"), "the config is changed before the window takes it");
    assert!(
        main.contains("language_of(&app, config.localization.known_languages.as_slice())"),
        "the app's known languages give the right-to-left-ness"
    );
}

#[test]
fn a_changed_language_is_adopted_by_the_engine_and_not_by_the_shell() {
    let code = shell();
    let event: String = {
        let start = code.find("MainEvent::ConfigChanged").expect("the shell handles ConfigChanged");
        code[start..].chars().take(1500).collect()
    };
    assert!(
        event.contains("adopt_preferences(app, window)"),
        "a configuration change re-reads the language with the other settings (the manifest lists `locale`: no restart)"
    );
    let adopt = function(&code, "adopt_preferences");
    assert!(adopt.contains("language_of("), "the language is read with the preferences");
    assert!(
        adopt.contains("adopt_reported_and_tell("),
        "the engine adopts the reported language and the preferences as one change and tells it: the shell does not translate anything"
    );
}

#[test]
fn the_once_a_second_read_and_the_resume_read_the_language_too() {
    let code = shell();
    let main_loop = function(&code, "android_main");
    assert!(
        main_loop.contains("preference_watch.due()") && main_loop.contains("adopt_preferences("),
        "the preference watch reads the settings and the language each second, whether or not the activity was told"
    );
    let handle = function(&code, "handle_poll_event");
    let resume = &handle[handle.find("MainEvent::Resume").expect("the shell handles Resume")..];
    assert!(
        resume.chars().take(400).collect::<String>().contains("adopt_preferences(app, window)"),
        "Settings is another activity: what the person changed there is read at the resume"
    );
}
