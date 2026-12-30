//! An app's settings file (build ledger F6): `<app>/settings.json` in the
//! data root, so it travels with the user's data to the S3 bucket.
//!
//! Two settings every app has - the app theme (`flat` / `flora`) and the
//! mode (`system` / `light` / `dark`) - and the app's own as string values
//! under `values` (`"grouping": "true"`, `"angle": "deg"`). Reading is
//! forgiving: a missing or unknown field, a theme azul does not know or a
//! file that is not JSON falls back to the default rather than refusing to
//! start; writing is stable (sorted keys, pretty-printed) so the file diffs
//! cleanly under version control or a sync.
//!
//! What this version does not know is written back as it was. Somebody who goes back from a newer version, or has two versions on two computers,
//! finds the theme that only the newer one has again: `"theme": "neon"` shows the default here and still says `neon` after a save.
//!
//! The defaults are never written over a file that was not read ([`load`]): a damaged file is kept beside, and one that the disk
//! did not give is left alone until the next start.

use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

use azul_storage::{Drive, DriveError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    args::{AppArgs, Choice, LanguagePref, ModePref, TextSize, Theme},
    safe_write::put_beside,
};

/// The settings file's name in the app's folder.
pub const SETTINGS_FILE: &str = "settings.json";

/// The value of the language of the app's words ([`AppSettings::language`]).
pub const LANGUAGE_KEY: &str = "language";

/// The value of the size of the text ([`AppSettings::text_size`]).
pub const TEXT_SIZE_KEY: &str = "text_size";

/// The file as stored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct SettingsFile {
    #[serde(default)]
    theme: String,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    values: BTreeMap<String, String>,
    /// The fields that this version does not know.
    #[serde(flatten)]
    rest: BTreeMap<String, Value>,
}

/// What a newer version wrote into the file and this one does not know.
#[derive(Clone, Debug, Default, PartialEq)]
struct FromNewer {
    /// The theme, while the default stands in for it.
    theme: Option<String>,
    /// The mode, while the default stands in for it.
    mode: Option<String>,
    fields: BTreeMap<String, Value>,
}

/// An app's settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppSettings {
    /// The app theme.
    pub theme: Theme,
    /// Light, dark or the system's.
    pub mode: ModePref,
    /// The app's own settings.
    pub values: BTreeMap<String, String>,
    /// Goes back into the file with the next save.
    newer: FromNewer,
}

impl AppSettings {
    /// The language of the app's words (`values["language"]`; the system's when absent).
    #[must_use]
    pub fn language(&self) -> LanguagePref {
        self.values
            .get(LANGUAGE_KEY)
            .and_then(|name| LanguagePref::parse(name))
            .unwrap_or_default()
    }

    /// Chooses the language (the system's takes the value out).
    pub fn set_language(&mut self, language: LanguagePref) {
        match language {
            LanguagePref::System => {
                self.values.remove(LANGUAGE_KEY);
            }
            other => {
                self.values
                    .insert(LANGUAGE_KEY.to_string(), other.name().to_string());
            }
        }
    }

    /// The size of the text (`values["text_size"]`; the system's when absent).
    #[must_use]
    pub fn text_size(&self) -> TextSize {
        self.values.get(TEXT_SIZE_KEY).and_then(|name| TextSize::parse(name)).unwrap_or(TextSize::System)
    }

    /// Takes over what a person chose.
    pub fn choose(&mut self, choice: Choice) {
        match choice {
            Choice::Theme(theme) => {
                self.theme = theme;
                self.newer.theme = None;
            }
            Choice::Mode(mode) => {
                self.mode = mode;
                self.newer.mode = None;
            }
            Choice::Language(language) => self.set_language(language),
            Choice::TextSize(TextSize::System) => {
                self.values.remove(TEXT_SIZE_KEY);
            }
            Choice::TextSize(size) => self.set(TEXT_SIZE_KEY, size.name()),
        }
    }

    /// The choices that lead from `before` to these settings: what Cancel puts back into the shared config.
    #[must_use]
    pub fn choices_since(&self, before: &AppSettings) -> Vec<Choice> {
        let changed = [
            (self.theme != before.theme).then_some(Choice::Theme(self.theme)),
            (self.mode != before.mode).then_some(Choice::Mode(self.mode)),
            (self.language() != before.language()).then_some(Choice::Language(self.language())),
            (self.text_size() != before.text_size()).then_some(Choice::TextSize(self.text_size())),
        ];
        changed.into_iter().flatten().collect()
    }

    /// Reads a settings file. Never fails: what cannot be read is the default,
    /// and the second value says what was wrong (for a log line), if anything.
    /// An app that writes the file again reads it with [`load`].
    #[must_use]
    pub fn parse(json: &str) -> (AppSettings, Option<String>) {
        match AppSettings::read(json.as_bytes()) {
            Read::Whole(settings) => (settings, None),
            Read::Partly { settings, problem } => (settings, Some(problem)),
            Read::Damaged { problem } => (AppSettings::default(), Some(problem)),
        }
    }

    /// Reads the bytes of a settings file. An empty one has nothing in it to lose: it is the defaults.
    #[must_use]
    pub fn read(bytes: &[u8]) -> Read {
        let damaged = |why: String| Read::Damaged { problem: format!("not a settings file: {why}") };
        let json = match std::str::from_utf8(bytes) {
            Ok(json) => json,
            Err(e) => return damaged(e.to_string()),
        };
        if json.trim().is_empty() {
            return Read::Whole(AppSettings::default());
        }
        match serde_json::from_str::<SettingsFile>(json) {
            Ok(file) => {
                let mut problems = Vec::new();
                let mut newer = FromNewer { fields: file.rest, ..FromNewer::default() };
                let theme = if file.theme.trim().is_empty() {
                    Theme::default()
                } else {
                    Theme::parse(&file.theme).unwrap_or_else(|| {
                        problems.push(format!("unknown theme {:?}", file.theme));
                        newer.theme = Some(file.theme.clone());
                        Theme::default()
                    })
                };
                let mode = if file.mode.trim().is_empty() {
                    ModePref::default()
                } else {
                    ModePref::parse(&file.mode).unwrap_or_else(|| {
                        problems.push(format!("unknown mode {:?}", file.mode));
                        newer.mode = Some(file.mode.clone());
                        ModePref::default()
                    })
                };
                let settings = AppSettings {
                    theme,
                    mode,
                    values: file.values,
                    newer,
                };
                if problems.is_empty() {
                    Read::Whole(settings)
                } else {
                    Read::Partly { settings, problem: problems.join("; ") }
                }
            }
            Err(e) => damaged(e.to_string()),
        }
    }

    /// The file's text: pretty-printed JSON with sorted keys and a final newline.
    #[must_use]
    pub fn to_json(&self) -> String {
        // An unknown word stays only while the default stands in for it.
        let theme = self.newer.theme.as_deref().filter(|_| self.theme == Theme::default());
        let mode = self.newer.mode.as_deref().filter(|_| self.mode == ModePref::default());
        let file = SettingsFile {
            theme: theme.unwrap_or(self.theme.name()).to_string(),
            mode: mode.unwrap_or(self.mode.name()).to_string(),
            values: self.values.clone(),
            rest: self.newer.fields.clone(),
        };
        let mut text = serde_json::to_string_pretty(&file).unwrap_or_else(|_| "{}".to_string());
        text.push('\n');
        text
    }

    /// An app value.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// Sets an app value.
    pub fn set(&mut self, key: &str, value: &str) {
        self.values.insert(key.to_string(), value.to_string());
    }

    /// A yes / no value: `true` / `false` (also `1` / `0`, `yes` / `no`);
    /// anything else, or no value, is `default`.
    #[must_use]
    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        match self.get(key).map(|v| v.trim().to_ascii_lowercase()) {
            Some(v) if matches!(v.as_str(), "true" | "1" | "yes" | "on") => true,
            Some(v) if matches!(v.as_str(), "false" | "0" | "no" | "off") => false,
            _ => default,
        }
    }

    /// Sets a yes / no value (`true` / `false`).
    pub fn set_bool(&mut self, key: &str, value: bool) {
        self.set(key, if value { "true" } else { "false" });
    }

    /// The theme and mode this run uses: a `--theme` / `--mode` switch wins
    /// over the file (for this run only; the file keeps its own).
    #[must_use]
    pub fn effective(&self, args: &AppArgs) -> (Theme, ModePref) {
        (
            args.theme.unwrap_or(self.theme),
            args.mode.unwrap_or(self.mode),
        )
    }
}

/// What the bytes of a settings file say.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    Whole(AppSettings),
    /// A theme or a mode in it is not known here: the default stands in for it.
    Partly { settings: AppSettings, problem: String },
    /// It is no settings file.
    Damaged { problem: String },
}

/// What the settings file was at the start of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// There was none: the first start.
    New,
    Whole,
    /// [`Read::Partly`].
    Partly { problem: String },
    /// It was no settings file. It is beside its place now, under the name `name`.
    KeptBeside { problem: String, name: String },
    /// The disk did not give it, or it is damaged and could not be put beside. It may hold all the person has set, so this run does not
    /// write it.
    NotRead { why: String },
}

/// Reads the settings file `key` of the data folder `drive`: the settings the app starts with, and what the file was. A damaged file is put
/// beside its place (`settings.json.damaged-1790000000`), so the next change does not write over the only record of what the person set.
#[must_use]
pub fn load(drive: &dyn Drive, key: &str) -> (AppSettings, Found) {
    let bytes = match drive.get(key) {
        Ok(bytes) => bytes,
        Err(DriveError::NotFound { .. }) => return (AppSettings::default(), Found::New),
        Err(e) => return (AppSettings::default(), Found::NotRead { why: e.to_string() }),
    };
    match AppSettings::read(&bytes) {
        Read::Whole(settings) => (settings, Found::Whole),
        Read::Partly { settings, problem } => (settings, Found::Partly { problem }),
        Read::Damaged { problem } => {
            let found = match put_beside(drive, key) {
                Ok(name) => Found::KeptBeside { problem, name },
                Err(e) => Found::NotRead { why: format!("{problem}; {e}") },
            };
            (AppSettings::default(), found)
        }
    }
}

/// Whether the settings file may be written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Gate {
    #[default]
    Open,
    /// [`Found::NotRead`], for this reason.
    Closed(String),
}

/// The settings file on its way to the disk. Two saves shortly after each other run on two threads: the one that writes later writes the
/// newest settings, never the older ones it was started with.
#[derive(Debug, Default)]
pub struct Outbox {
    newest: Mutex<Option<Vec<u8>>>,
    /// Held while the file is written.
    writer: Mutex<()>,
    gate: Gate,
}

impl Outbox {
    /// The way to the file that was `found` at the start.
    #[must_use]
    pub fn to(found: &Found) -> Self {
        let gate = match found {
            Found::New | Found::Whole | Found::Partly { .. } | Found::KeptBeside { .. } => Gate::Open,
            Found::NotRead { why } => Gate::Closed(why.clone()),
        };
        Self { gate, ..Self::default() }
    }

    /// Whether the file may be written.
    #[must_use]
    pub fn gate(&self) -> &Gate {
        &self.gate
    }

    /// `bytes` are what the file has to hold now.
    pub fn put(&self, bytes: Vec<u8>) {
        *self.newest.lock().unwrap_or_else(PoisonError::into_inner) = Some(bytes);
    }

    /// Hands the newest settings to `write`; `None`: another thread has written them already.
    pub fn send<T>(&self, write: impl FnOnce(Vec<u8>) -> T) -> Option<T> {
        let _one_at_a_time = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let newest = self.newest.lock().unwrap_or_else(PoisonError::into_inner).take();
        newest.map(write)
    }
}

#[cfg(test)]
#[path = "settings_test.rs"]
mod settings_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_or_missing_file_is_the_default_without_a_complaint() {
        assert_eq!(AppSettings::parse(""), (AppSettings::default(), None));
        assert_eq!(AppSettings::parse("{}").0, AppSettings::default());
        assert_eq!(AppSettings::default().theme, Theme::Flora, "every app starts in flora");
        assert_eq!(AppSettings::default().mode, ModePref::System);
    }

    #[test]
    fn the_file_round_trips_through_its_text() {
        let mut s = AppSettings {
            theme: Theme::Flora,
            mode: ModePref::Dark,
            ..AppSettings::default()
        };
        s.set("grouping", "true");
        s.set("angle", "deg");
        let text = s.to_json();
        assert!(text.ends_with('\n'));
        assert!(text.contains("\"theme\": \"flora\""), "{text}");
        assert!(
            text.find("\"angle\"").unwrap() < text.find("\"grouping\"").unwrap(),
            "sorted keys: {text}"
        );
        assert_eq!(AppSettings::parse(&text), (s, None));
    }

    #[test]
    fn a_bad_file_falls_back_to_the_default_and_says_why() {
        let (s, problem) = AppSettings::parse("this is not json");
        assert_eq!(s, AppSettings::default());
        assert!(problem.unwrap().contains("not a settings file"));
        let (s, problem) =
            AppSettings::parse(r#"{"theme": "neon", "mode": "dark", "values": {"a": "b"}}"#);
        assert_eq!(s.theme, Theme::default(), "an unknown theme is the default one");
        assert_eq!(s.mode, ModePref::Dark, "the rest of the file still counts");
        assert_eq!(s.get("a"), Some("b"));
        assert!(problem.unwrap().contains("neon"));
    }

    #[test]
    fn unknown_fields_are_ignored_so_newer_files_still_open() {
        let (s, problem) = AppSettings::parse(r#"{"theme": "flora", "window": {"w": 3}}"#);
        assert_eq!(s.theme, Theme::Flora);
        assert_eq!(problem, None);
    }

    #[test]
    fn yes_no_values_read_the_usual_spellings() {
        let mut s = AppSettings::default();
        assert!(s.get_bool("grouping", true), "no value: the default");
        s.set("grouping", "no");
        assert!(!s.get_bool("grouping", true));
        s.set("grouping", "On");
        assert!(s.get_bool("grouping", false));
        s.set("grouping", "maybe");
        assert!(s.get_bool("grouping", true) && !s.get_bool("grouping", false));
        s.set_bool("grouping", false);
        assert_eq!(s.get("grouping"), Some("false"));
    }

    #[test]
    fn two_saves_write_the_newest_settings_once() {
        let outbox = Outbox::default();
        outbox.put(b"old".to_vec());
        outbox.put(b"new".to_vec());
        assert_eq!(outbox.send(|bytes| bytes), Some(b"new".to_vec()));
        assert_eq!(outbox.send(|bytes| bytes), None, "nothing is written twice");
    }

    #[test]
    fn a_choice_changes_one_thing_and_the_way_back_names_the_same_things() {
        let before = AppSettings::default();
        let mut now = before.clone();
        assert_eq!(now.choices_since(&before), vec![]);
        now.choose(Choice::Mode(ModePref::Dark));
        assert_eq!(now.choices_since(&before), vec![Choice::Mode(ModePref::Dark)]);
        now.choose(Choice::Language(LanguagePref::German));
        now.choose(Choice::TextSize(TextSize::Larger));
        assert_eq!((now.theme, now.language(), now.text_size()), (before.theme, LanguagePref::German, TextSize::Larger));
        assert_eq!(
            before.choices_since(&now),
            vec![Choice::Mode(ModePref::System), Choice::Language(LanguagePref::System), Choice::TextSize(TextSize::System)]
        );
        for choice in before.choices_since(&now) {
            now.choose(choice);
        }
        assert_eq!(now, before);
    }

    #[test]
    fn a_switch_wins_over_the_file_for_this_run() {
        let s = AppSettings {
            theme: Theme::Flora,
            mode: ModePref::Light,
            ..AppSettings::default()
        };
        let none = AppArgs::default();
        assert_eq!(s.effective(&none), (Theme::Flora, ModePref::Light));
        let args = AppArgs {
            mode: Some(ModePref::Dark),
            ..AppArgs::default()
        };
        assert_eq!(s.effective(&args), (Theme::Flora, ModePref::Dark));
    }
}
