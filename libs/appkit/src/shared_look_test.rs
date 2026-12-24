use std::path::Path;

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    about::AboutInfo,
    args::{AppArgs, AppSpec},
    ui::{create_kit_in, mode_until_chosen, pin_theme, KitWorld},
};

const SPEC: AppSpec = AppSpec { name: "AzTest", binary: "aztest", summary: "a test", screens: &["window"], files_help: "" };
const ABOUT: AboutInfo = AboutInfo { name: "AzTest", version: "0", summary: "a test", license: "MIT", app_folder: "aztest" };

/// An app of a person whose home is `home`.
fn app(home: &Path, args: AppArgs) -> RefAny {
    let args = AppArgs { data_dir: Some(home.join("data")), ..args };
    create_kit_in(SPEC, ABOUT, &[], &[], args, &KitWorld { home: Some(home.to_path_buf()), ..KitWorld::default() })
}

fn with<T>(kit: &RefAny, look: impl FnOnce(&Kit) -> T) -> T {
    let mut kit = kit.clone();
    let guard = kit.downcast_ref::<Kit>().expect("a kit");
    look(&guard)
}

/// `choice`, made in `kit` and written by its file thread.
fn chosen(kit: &RefAny, choice: Choice) {
    let shared = with(kit, |k| k.shared.clone()).expect("a shared config");
    shared.ask(&[choice]);
    assert!(shared.is_ahead(), "the file does not say it yet");
    shared.write().expect("the config is written");
    assert!(!shared.is_ahead());
}

fn file(home: &Path) -> AzlinConfig {
    AzlinConfig::load(&home.join(".azlin").join("config.json")).0
}

#[test]
fn an_app_starts_with_what_was_chosen_in_another_one() {
    let home = TempDir::new("shared-look-start");
    let first = app(home.path(), AppArgs::default());
    for choice in [Choice::Mode(ModePref::Dark), Choice::Language(LanguagePref::German), Choice::TextSize(TextSize::Large)] {
        chosen(&first, choice);
    }
    let second = app(home.path(), AppArgs::default());
    with(&second, |k| {
        assert_eq!((k.settings.mode, k.settings.language(), k.settings.text_size()), (ModePref::Dark, LanguagePref::German, TextSize::Large));
    });
}

/// The fault of 23 December: every save of an app wrote the look it had started with.
#[test]
fn a_choice_writes_its_own_key_and_no_older_look() {
    let home = TempDir::new("shared-look-key");
    let (old, new) = (app(home.path(), AppArgs::default()), app(home.path(), AppArgs::default()));
    chosen(&new, Choice::Mode(ModePref::Dark));
    // `old` still shows what it started with, and its person chooses a language
    chosen(&old, Choice::Language(LanguagePref::English));
    let file = file(home.path());
    assert_eq!((file.mode, file.language, file.theme), (Some(ModePref::Dark), Some(LanguagePref::English), None));
}

#[test]
fn of_two_choices_that_wait_the_later_one_stays() {
    let home = TempDir::new("shared-look-order");
    let kit = app(home.path(), AppArgs::default());
    let shared = with(&kit, |k| k.shared.clone()).expect("a shared config");
    shared.ask(&[Choice::Mode(ModePref::Dark)]);
    shared.ask(&[Choice::Mode(ModePref::System)]);
    shared.write().expect("the config is written");
    shared.write().expect("nothing waits any more");
    assert_eq!(file(home.path()).mode, Some(ModePref::System));
}

#[test]
fn a_choice_that_cannot_be_written_is_said_and_waits_no_longer() {
    let home = TempDir::new("shared-look-broken");
    let path = home.path().join(".azlin").join("config.json");
    std::fs::create_dir_all(home.path().join(".azlin")).expect("the folder");
    std::fs::write(&path, "no config {").expect("the file");
    let shared = SharedLook::new(path.clone(), Look::default());
    shared.ask(&[Choice::Mode(ModePref::Dark)]);
    assert!(shared.write().is_err());
    assert!(!shared.is_ahead());
    assert_eq!(std::fs::read_to_string(&path).expect("the file"), "no config {", "a file that a person broke is not written over");
}

#[test]
fn a_running_app_takes_over_what_changed_and_only_that() {
    let home = TempDir::new("shared-look-news");
    let kit = app(home.path(), AppArgs::default());
    let before = Look { mode: Some(ModePref::Light), theme: Some(Theme::Flora), ..Look::default() };
    let now = Look { mode: Some(ModePref::Dark), ..before };
    with(&kit, |k| {
        assert_eq!(news(k, now.since(before)), [Choice::Mode(ModePref::Dark)]);
        assert_eq!(news(k, now.since(now)), []);
        assert_eq!(news(k, Look::default().since(now)), [], "a key that went out of the file changes nothing");
    });
}

#[test]
fn a_switch_of_the_command_line_wins_for_its_run() {
    let home = TempDir::new("shared-look-switch");
    let kit = app(home.path(), AppArgs { mode: Some(ModePref::Light), language: Some(LanguagePref::English), ..AppArgs::default() });
    let now = Look { mode: Some(ModePref::Dark), language: Some(LanguagePref::German), text_size: Some(TextSize::Largest), ..Look::default() };
    with(&kit, |k| assert_eq!(news(k, now), [Choice::TextSize(TextSize::Largest)]));
}

#[test]
fn an_app_with_a_design_of_its_own_takes_everything_but_the_design() {
    let home = TempDir::new("shared-look-pinned");
    let kit = app(home.path(), AppArgs::default());
    pin_theme(&kit, Theme::FloraGreen);
    let now = Look { theme: Some(Theme::Flat), mode: Some(ModePref::Dark), ..Look::default() };
    with(&kit, |k| assert_eq!(news(k, now), [Choice::Mode(ModePref::Dark)]));
}

#[test]
fn a_dark_app_is_dark_until_a_person_chooses_a_mode() {
    let home = TempDir::new("shared-look-default");
    let mode = |kit: &RefAny| {
        mode_until_chosen(kit, ModePref::Dark);
        with(kit, |k| k.settings.mode)
    };
    let kit = app(home.path(), AppArgs::default());
    assert_eq!(mode(&kit), ModePref::Dark);
    assert_eq!(mode(&app(home.path(), AppArgs { mode: Some(ModePref::Light), ..AppArgs::default() })), ModePref::System, "the switch wins by itself");
    let own = home.path().join("data").join("aztest").join("settings.json");
    std::fs::create_dir_all(own.parent().expect("a folder")).expect("the folder");
    for (text, shown) in [
        (r#"{"theme": "flat", "mode": "light"}"#, ModePref::Light),
        (r#"{"theme": "flat", "mode": "system"}"#, ModePref::System),
        (r#"{"theme": "flat", "mode": ""}"#, ModePref::Dark),
        (r#"{"theme": "flora"}"#, ModePref::Dark),
    ] {
        std::fs::write(&own, text).expect("the settings file");
        assert_eq!(mode(&app(home.path(), AppArgs::default())), shown, "{text}");
    }
    // chosen in another app
    chosen(&kit, Choice::Mode(ModePref::System));
    assert_eq!(mode(&app(home.path(), AppArgs::default())), ModePref::System);
}

#[test]
fn a_file_that_was_written_again_has_another_stamp() {
    let home = TempDir::new("shared-look-stamp");
    let path = home.path().join("config.json");
    assert_eq!(Stamp::of(&path), Stamp::Absent);
    std::fs::write(&path, "{}").expect("the file");
    let first = Stamp::of(&path);
    assert!(matches!(first, Stamp::Changed(_, 2)), "{first:?}");
    std::fs::write(&path, "{ }").expect("the file");
    assert_ne!(Stamp::of(&path), first);
}
