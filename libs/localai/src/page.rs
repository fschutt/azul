//! The model of the "On-device AI" settings page: one page, the same words in every app.
//!
//! This module holds no words and draws nothing. It says which rows the page has, in which state each is, which buttons a row
//! shows, and what the two settings are. The app draws it with the kit's rows and speaks the keys in English and German.
//! The size a person is shown before a download is [`size_text`]; the page has to show it, and `Consent` is made only by the
//! handler of the Download button after that.

use serde::{Deserialize, Serialize};

use crate::{
    catalog::{find, known, ModelSpec, Role, CATALOG},
    limits::{ram_short, Note},
    store::{ModelStore, Status},
};

/// The most minutes a model may stay loaded while nobody asks it anything.
pub const MAX_IDLE_MINUTES: u32 = 240;

/// What the person can set. Written to the app's `settings.json` by the kit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Unload a model after this many minutes without a question: 1 to [`MAX_IDLE_MINUTES`].
    pub idle_minutes: u32,
    /// Batch jobs (a backlog of mail, a long summary) run only while the device is charging.
    pub only_charging: bool,
}

impl Settings {
    /// A computer: ten minutes, any power.
    pub const DESKTOP: Settings = Settings { idle_minutes: 10, only_charging: false };
    /// A phone: two minutes, only while charging.
    pub const PHONE: Settings = Settings { idle_minutes: 2, only_charging: true };

    /// The settings with the idle time held between 1 and [`MAX_IDLE_MINUTES`], and the note when it was changed. A file that says 0 or
    /// 100000 is read, not refused.
    #[must_use]
    pub fn capped(self) -> (Settings, Option<Note>) {
        let used = self.idle_minutes.clamp(1, MAX_IDLE_MINUTES);
        let note = (used != self.idle_minutes).then_some(Note { key: "ai-limit-idle", asked: u64::from(self.idle_minutes), used: u64::from(used) });
        (Settings { idle_minutes: used, ..self }, note)
    }
}

impl Settings {
    /// Whether the work of a model waits: the person wants it only on the charger, and the device runs on its battery.
    #[must_use]
    pub const fn waits(self, has_battery: bool, charging: bool) -> bool {
        self.only_charging && has_battery && !charging
    }
}

/// The settings key of [`Settings::idle_minutes`] in the app's settings file.
pub const KEY_IDLE_MINUTES: &str = "ai_idle_minutes";
/// The settings key of [`Settings::only_charging`].
pub const KEY_ONLY_CHARGING: &str = "ai_only_charging";

impl Settings {
    /// The defaults of a device class.
    #[must_use]
    pub const fn default_for(phone: bool) -> Settings {
        if phone {
            Settings::PHONE
        } else {
            Settings::DESKTOP
        }
    }

    /// The settings from the app's file (`get` reads one value). A value that is missing or is no number is the device class's
    /// default; one that is out of range is held in range and the note says so ([`Settings::capped`]).
    #[must_use]
    pub fn read(get: &dyn Fn(&str) -> Option<String>, phone: bool) -> (Settings, Option<Note>) {
        let base = Settings::default_for(phone);
        let idle_minutes = get(KEY_IDLE_MINUTES).and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(base.idle_minutes);
        let only_charging = match get(KEY_ONLY_CHARGING).as_deref().map(str::trim) {
            Some("true") => true,
            Some("false") => false,
            _ => base.only_charging,
        };
        Settings { idle_minutes, only_charging }.capped()
    }
}

/// The bytes of a download that a progress `fraction` (0 to 1) of `total` stands for.
#[must_use]
pub fn done_bytes(fraction: f32, total: u64) -> u64 {
    let f = if fraction.is_nan() { 0.0 } else { f64::from(fraction.clamp(0.0, 1.0)) };
    ((total as f64) * f).round() as u64
}

/// A download the app is running now (the app owns the thread; the page shows it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Active {
    pub model_id: &'static str,
    pub done: u64,
    pub total: u64,
    pub paused: bool,
}

/// What a row says about its model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    NotInstalled,
    /// Running now, or paused.
    Downloading { done: u64, total: u64, paused: bool },
    /// Stopped earlier: this many bytes are kept.
    Partial { done: u64, total: u64 },
    Installed,
    /// A file is not what the catalog says.
    Damaged,
}

impl RowState {
    /// The key of the status line.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            RowState::NotInstalled => "ai-state-not-installed",
            RowState::Downloading { paused: false, .. } => "ai-state-downloading",
            RowState::Downloading { paused: true, .. } => "ai-state-paused",
            RowState::Partial { .. } => "ai-state-partial",
            RowState::Installed => "ai-state-installed",
            RowState::Damaged => "ai-state-damaged",
        }
    }
}

/// A button of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// Starts a download. The app shows the size and the sentence that nothing leaves the device, and asks.
    Download,
    Pause,
    Resume,
    /// Stops a download and deletes what it had fetched. (Pause keeps it.)
    Cancel,
    /// Hashes the files again.
    Check,
    Delete,
}

impl Button {
    /// The key of the label.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Button::Download => "ai-button-download",
            Button::Pause => "ai-button-pause",
            Button::Resume => "ai-button-resume",
            Button::Cancel => "ai-button-cancel",
            Button::Check => "ai-button-check",
            Button::Delete => "ai-button-delete",
        }
    }
}

/// One model on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub model_id: &'static str,
    pub name_key: &'static str,
    /// `ai-role-classifier` or `ai-role-generator`: "Sorts mail" and "Writes notes".
    pub role_key: &'static str,
    pub licence: &'static str,
    /// What the download costs in disk space.
    pub download_bytes: u64,
    pub ram_mb: u32,
    /// The memory the model needs free, as the page says it: "needs about 3.4 GB free memory".
    pub ram_size: SizeText,
    pub state: RowState,
    pub buttons: Vec<Button>,
    /// Set when the device has less free memory than the model needs: the page adds a calm warning ("may be slow or stop on this device").
    /// The row stays, with all its buttons.
    pub too_big: Option<Note>,
    /// How long the notes of a meeting take with this model, as a sentence of the page (a writer only).
    pub time_key: Option<&'static str>,
    /// One honest line on how good the model is, from what was measured on the shipped test sets.
    pub quality_key: Option<&'static str>,
    /// Said of a model that was made for one language only.
    pub language_key: Option<&'static str>,
}

/// The quality line of a model of the catalog. Mail sorting: Kev answers invoices, newsletters and meetings at an AUC of 1.0 and
/// "needs a reply" and "personal" at 0.75. Summaries: of six AMI meetings the 1.7B finds 57 percent of the decisions and 36 percent of
/// the actions and names 4 people per summary who are not in the transcript; the 4B finds 54 and 54 percent and names 2; the 0.6B
/// is below a list of key sentences.
#[must_use]
pub fn quality_key_of(spec: &ModelSpec) -> Option<&'static str> {
    match spec.id {
        "kev-0.6b" | "kev-0.6b-gguf" => Some("ai-quality-kev-0-6b"),
        "qwen3-0.6b" => Some("ai-quality-qwen3-0-6b"),
        "qwen3-1.7b" => Some("ai-quality-qwen3-1-7b"),
        "qwen3-4b" => Some("ai-quality-qwen3-4b"),
        _ => None,
    }
}

/// The language line of a model: Kev was made with English mail. (The rules by words read German mail as well, with no model at all; a
/// model that was made for many languages says nothing.)
#[must_use]
pub fn language_key_of(spec: &ModelSpec) -> Option<&'static str> {
    (spec.languages == ["en"]).then_some("ai-language-english")
}

/// The time class of a model: what it takes to write the notes of a meeting of an hour on a computer with 4 cores.
///
/// Measured with llama.cpp on 4 cores, meetings of about 6,000 words: Qwen3-0.6B 212 s, Qwen3-1.7B 515 s, Qwen3-4B 914 s. The
/// pure-Rust engine can be up to 2.5 times slower (its Qwen3-0.6B speed was measured at that ratio, the larger sizes were not). An
/// hour is about 8,000 words. So the sentences say 5 to 15, 10 to 30 and 20 to 50 minutes. A phone gets no promise.
#[must_use]
pub fn time_key_of(spec: &ModelSpec) -> Option<&'static str> {
    match spec.role {
        Role::Classifier => None,
        Role::Generator if spec.params_millions < 1_000 => Some("ai-time-short"),
        Role::Generator if spec.params_millions < 3_000 => Some("ai-time-minutes"),
        Role::Generator => Some("ai-time-long"),
    }
}

/// The size a person reads: a number and the key of its unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeText {
    pub number: String,
    pub unit_key: &'static str,
}

/// `375 MB`, `1.1 GB`. Powers of ten, as disks and download pages say them.
#[must_use]
pub fn size_text(bytes: u64) -> SizeText {
    const KB: u64 = 1_000;
    const MB: u64 = 1_000_000;
    const GB: u64 = 1_000_000_000;
    if bytes >= GB {
        let tenths = (bytes + GB / 20) / (GB / 10);
        SizeText { number: format!("{}.{}", tenths / 10, tenths % 10), unit_key: "ai-unit-gb" }
    } else if bytes >= MB {
        SizeText { number: ((bytes + MB / 2) / MB).to_string(), unit_key: "ai-unit-mb" }
    } else if bytes >= KB {
        SizeText { number: ((bytes + KB / 2) / KB).to_string(), unit_key: "ai-unit-kb" }
    } else {
        SizeText { number: bytes.to_string(), unit_key: "ai-unit-b" }
    }
}

/// The memory a model needs, in gigabytes with one decimal, rounded up (`ram_mb` is a multiple of 100, so it is exact): `1.8 GB`.
#[must_use]
pub fn ram_text(ram_mb: u32) -> SizeText {
    let tenths = ram_mb.div_ceil(100);
    SizeText { number: format!("{}.{}", tenths / 10, tenths % 10), unit_key: "ai-unit-gb" }
}

fn row_of(spec: &'static ModelSpec, status: &Status, active: &[Active], available_ram_mb: Option<u64>) -> Row {
    let total = spec.total_bytes();
    let running = active.iter().find(|a| a.model_id == spec.id);
    let (state, buttons) = match (running, status) {
        (Some(a), _) => {
            let flip = if a.paused { Button::Resume } else { Button::Pause };
            (RowState::Downloading { done: a.done, total: a.total.max(total), paused: a.paused }, vec![flip, Button::Cancel])
        }
        (None, Status::Absent) => (RowState::NotInstalled, vec![Button::Download]),
        (None, Status::Partial { bytes }) => (RowState::Partial { done: *bytes, total }, vec![Button::Resume, Button::Delete]),
        (None, Status::Installed { .. }) => (RowState::Installed, vec![Button::Check, Button::Delete]),
        (None, Status::Damaged { .. }) => (RowState::Damaged, vec![Button::Delete]),
    };
    // A Resume of a partial download is a Download again: the consent is asked once more, and the store resumes.
    Row {
        model_id: spec.id,
        name_key: spec.name_key,
        role_key: match spec.role {
            Role::Classifier => "ai-role-classifier",
            Role::Generator => "ai-role-generator",
        },
        licence: spec.licence,
        download_bytes: total,
        ram_mb: spec.ram_mb,
        ram_size: ram_text(spec.ram_mb),
        state,
        buttons,
        too_big: available_ram_mb.and_then(|free| ram_short(spec.ram_mb, free)),
        time_key: time_key_of(spec),
        quality_key: quality_key_of(spec),
        language_key: language_key_of(spec),
    }
}

/// The row of a model that is on this device and in no catalog any more: it can go, and nothing else.
fn leftover(mut row: Row) -> Row {
    row.buttons = vec![Button::Delete];
    (row.too_big, row.time_key, row.language_key) = (None, None, None);
    row.quality_key = Some("ai-model-unused");
    row
}

/// The page's first line: what the models of the catalog do.
#[must_use]
pub fn intro_key() -> &'static str {
    if CATALOG.iter().any(|spec| spec.role == Role::Classifier) {
        "ai-page-intro"
    } else {
        "ai-page-intro-notes"
    }
}

/// The model that a press of `button` in the row `id` is about. A model that is offered no more takes a Delete and nothing else, so no
/// press can start a download of it.
#[must_use]
pub fn pressed(id: &str, button: Button) -> Option<&'static ModelSpec> {
    let spec = known(id)?;
    (find(id).is_some() || button == Button::Delete).then_some(spec)
}

/// The rows of the page: every model of the catalog, in the catalog's order. `available_ram_mb` is what the device has free, when the app
/// knows it.
#[must_use]
pub fn rows(store: &ModelStore, active: &[Active], available_ram_mb: Option<u64>) -> Vec<Row> {
    let mut rows: Vec<Row> =
        store.list().into_iter().map(|(spec, status)| row_of(spec, &status, active, available_ram_mb)).collect();
    rows.extend(store.leftovers().into_iter().map(|(spec, status)| leftover(row_of(spec, &status, &[], None))));
    rows
}

/// [`rows`] of a phone: what does not fit into `budget_mb` is not offered. A phone stops a program that takes more, so the warning a
/// computer gets would be an invitation to a download of gigabytes that ends in nothing. A model that has files here, or is being
/// fetched, keeps its row: it can be stopped and deleted.
#[must_use]
pub fn rows_on_phone(store: &ModelStore, active: &[Active], budget_mb: u64) -> Vec<Row> {
    let mut rows = rows(store, active, Some(budget_mb));
    rows.retain(|row| row.too_big.is_none() || row.state != RowState::NotInstalled);
    rows
}

/// The keys of the page itself and of the errors of the store.
static PAGE_KEYS: &[&str] = &[
    "ai-page-title",
    "ai-page-intro",
    "ai-page-intro-notes",
    "ai-model-unused",
    "ai-page-nothing-leaves",
    "ai-page-uses-disk",
    "ai-page-time-phones",
    "ai-quality-kev-0-6b",
    "ai-quality-qwen3-0-6b",
    "ai-quality-qwen3-1-7b",
    "ai-quality-qwen3-4b",
    "ai-language-english",
    "ai-time-short",
    "ai-time-minutes",
    "ai-time-long",
    "ai-setting-idle",
    "ai-setting-charging",
    "ai-role-classifier",
    "ai-role-generator",
    "ai-state-not-installed",
    "ai-state-downloading",
    "ai-state-paused",
    "ai-state-partial",
    "ai-state-installed",
    "ai-state-damaged",
    "ai-button-download",
    "ai-button-pause",
    "ai-button-resume",
    "ai-button-cancel",
    "ai-button-check",
    "ai-button-delete",
    "ai-download-ask",
    "ai-unit-b",
    "ai-unit-kb",
    "ai-unit-mb",
    "ai-unit-gb",
    "ai-error-no-consent",
    "ai-error-not-installed",
    "ai-error-no-space",
    "ai-error-cancelled",
    "ai-error-fetch",
    "ai-error-mismatch",
    "ai-error-catalog",
    "ai-error-disk",
    "ai-limit-idle",
    "ai-limit-ram",
    "ai-ram-needs",
];

/// Every key the page uses: its own, the errors of the store and the name of each model of the catalog. An app checks that its English
/// and German files have them all.
#[must_use]
pub fn keys() -> Vec<&'static str> {
    let mut all: Vec<&'static str> = PAGE_KEYS.to_vec();
    // The name of Kev stays a word of the page: a device may have its files of an earlier version.
    let known = crate::catalog::CATALOG.iter().copied().chain([&crate::catalog::KEV_0_6B]);
    for key in known.map(|model| model.name_key) {
        if !all.contains(&key) {
            all.push(key);
        }
    }
    all
}

#[cfg(test)]
#[path = "page_test.rs"]
mod page_test;

#[cfg(test)]
#[path = "page_settings_test.rs"]
mod page_settings_test;

#[cfg(test)]
#[path = "page_time_test.rs"]
mod page_time_test;

#[cfg(test)]
#[path = "page_ram_test.rs"]
mod page_ram_test;
