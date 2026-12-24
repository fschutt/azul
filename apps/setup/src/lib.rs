//! AzSetup: a complete fake installer for "AzOffice" on the public azul API.
//!
//! The window is the utility shell (S9) with azul's `Titlebar` as its title
//! row (`WindowDecorations::NoTitle`) and the `WizardLayout` as its content,
//! at the classic wizard's size. The pages are the toolkit's reusable wizard
//! pages: welcome, license ("I accept" holds Next until ticked), destination
//! (the folder with Browse, the space the components need and the space the
//! drive has, a warning when it is short), components (a checklist tree, the
//! total follows every tick), options (checkboxes and a radio set), the
//! summary, the progress (a timer "copies" fake files; the log behind "Show
//! details") and finish ("Launch AzOffice now", "Open the AzOffice
//! settings"). The welcome and finish pages take the side panel, the others
//! the Windows installer's banner (`--frame` picks another).
//!
//! Cancel asks first (a `MessageBox` in a `Modal`); F1 opens the About box.
//! Finish with "Open AzOffice settings" ticked opens the settings window
//! (`ShellSettingsDialog`: every kind of setting, the search across the
//! categories, Apply / OK / Cancel - or instant on macOS - and the theme and
//! mode applied from "Appearance"). It installs nothing and writes nothing.
//!
//! On stdout, for scripts (`scripts/azsetup_e2e.py`): `AZSETUP_STEP <i>
//! <label>` on every step, `AZSETUP_TOTAL <bytes>` when the components
//! change, `AZSETUP_PATH <path>` when the folder changes,
//! `AZSETUP_PROGRESS <percent>` while copying, `AZSETUP_DONE <bytes>` at the end of
//! it, `AZSETUP_FINISHED launch=<bool> settings=<bool>` on Finish,
//! `AZSETUP_SETTINGS <event>` from the settings window.

pub mod model;
mod usage;
mod l10n;
#[cfg(test)]
mod l10n_tests;

use azul::{
    app::{GlobalHotkey, HotkeyModifiers},
    dom::VirtualKeyCode,
    file::FilePath,
    prelude::*,
    shells::{
        ShellSetting, ShellSettingChoice, ShellSettingNumber, ShellSettingShortcut,
        ShellSettingValue, ShellSettingsApplyMode, ShellSettingsDialog, ShellSettingsEvent,
        ShellSettingsEventKind, ShellThemeAccent, ShellThemeScope, UtilityShell,
    },
    str::String as AzString,
    time::SystemTimeDiff,
    vec::{ShellSettingVec, StringPairVec, StringVec, WizardComponentVec, WizardOptionVec},
    widgets::{
        AboutDialog, MessageBox, MessageBoxKind, Modal, ModalState, StandardDialogEvent,
        StandardDialogEventKind, WizardComponent, WizardComponentsPage,
        WizardDestinationPage, WizardEvent, WizardEventKind, WizardFinishPage, WizardLayout,
        WizardLayoutSize, WizardLayoutStyle, WizardLicensePage, WizardOption, WizardOptionsPage,
        WizardPageEvent, WizardPageEventKind, WizardProgressPage, WizardSummaryPage,
        WizardWelcomePage,
    },
    window::WindowDecorations,
};

use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec, LanguagePref, ModePref, Theme},
    settings::AppSettings,
    shortcuts::Shortcut,
    ui as kit,
};

use azul_appkit::l10n::{t_args, t_label, Arg};

use crate::model::{Copier, Frame, Logged, Screen, Step, COMPONENTS, MB, SCREENS, STEPS};

/// What azlin-appkit's switches know about AzSetup (`--screen` names a
/// wizard step, the settings or the About box).
pub const SPEC: AppSpec = AppSpec {
    name: "AzSetup",
    binary: "AzSetup",
    summary: "a demonstration installer for AzOffice with the wizard pages, a settings window and the standard dialogs",
    screens: &SCREENS,
    files_help: "",
};

/// The About facts (the About box, F1).
pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzSetup",
    version: env!("CARGO_PKG_VERSION"),
    summary: "A demonstration of azul's install wizard pages, settings dialog and standard \
              dialogs. It installs nothing.",
    license: "MIT",
    app_folder: "setup",
};

/// The keys AzSetup answers.
pub const SHORTCUTS: [Shortcut; 3] = [
    Shortcut::new("azsetup-group-setup", "F1", "azsetup-shortcut-about"),
    Shortcut::new("azsetup-group-setup", "Escape", "azsetup-shortcut-escape"),
    Shortcut::new("azsetup-group-setup", "Tab", "azsetup-shortcut-tab"),
];

// ==== State ====

/// Everything the window shows.
struct Setup {
    step: Step,
    frame: Frame,
    accepted: bool,
    path: String,
    /// The free bytes on the folder's drive, when known.
    available: Option<u64>,
    /// The components and their ticks (the page holds the rule).
    components: WizardComponentsPage,
    options: WizardOptionsPage,
    finish: WizardFinishPage,
    copier: Copier,
    show_log: bool,
    confirm_cancel: bool,
    /// The user said Yes to leaving: the window's close request passes.
    leaving: bool,
    about_open: bool,
    settings: ShellSettingsDialog,
    /// azlin-appkit's kit: the switches, the data root, settings.json.
    kit: RefAny,
}

impl Setup {
    /// Opens / closes the About box and the exit question (stdout
    /// `AZSETUP_BOXES about=<bool> question=<bool>`, for scripts).
    fn set_boxes(&mut self, about: bool, question: bool) {
        self.about_open = about;
        self.confirm_cancel = question;
        println!("AZSETUP_BOXES about={about} question={question}");
    }
}

fn s(text: &str) -> AzString {
    AzString::from(text)
}

fn strs(items: &[&str]) -> StringVec {
    StringVec::from_vec(items.iter().map(|t| s(t)).collect())
}

/// A line of the copying's log, said.
fn log_line(line: &Logged) -> AzString {
    let (key, path) = match line {
        Logged::Created(path) => ("azsetup-log-created", path),
        Logged::Copied(path) => ("azsetup-log-copied", path),
    };
    AzString::from(t_args(key, &[("path", Arg::from(path.as_str()))]))
}

/// A key of the resources, said in the window's language.
fn w(key: &str) -> AzString {
    azul_appkit::l10n::label(key)
}

/// Keys of the resources, said (a choice's options).
fn words(keys: &[&str]) -> StringVec {
    azul_appkit::l10n::labels(keys)
}

/// `keys` said in the language of this pass; words that are no key stay as they are (a page
/// the widget handed back already said).
fn said_strings(keys: &StringVec) -> StringVec {
    StringVec::from_vec(keys.as_ref().iter().map(|key| w(key.as_str())).collect())
}

fn said_option(option: &WizardOption) -> WizardOption {
    let mut said = option.clone();
    said.label = w(option.label.as_str());
    said.description = w(option.description.as_str());
    said
}

fn said_option_vec(options: &WizardOptionVec) -> WizardOptionVec {
    WizardOptionVec::from_vec(options.as_ref().iter().map(said_option).collect())
}

/// The components page as the window says it (its rows and intro are keys in the state).
fn said_components(page: &WizardComponentsPage) -> WizardComponentsPage {
    let mut said = page.clone();
    let rows: Vec<WizardComponent> = page
        .components
        .as_ref()
        .iter()
        .map(|c| {
            let mut row = c.clone();
            row.label = w(c.label.as_str());
            row.description = w(c.description.as_str());
            row
        })
        .collect();
    said.components = WizardComponentVec::from_vec(rows);
    said.intro = w(page.intro.as_str());
    said.total_label = w("azsetup-space-required");
    said.reason = w("azsetup-components-reason");
    said
}

/// The options page as the window says it.
fn said_options_page(page: &WizardOptionsPage) -> WizardOptionsPage {
    let mut said = page.clone();
    said.options = said_option_vec(&page.options);
    said.intro = w(page.intro.as_str());
    said
}

/// The finish page as the window says it.
fn said_finish(page: &WizardFinishPage) -> WizardFinishPage {
    let mut said = page.clone();
    said.title = w("azsetup-finish-title");
    said.text = paragraphs(&["azsetup-finish-done", "azsetup-finish-where"]);
    said.options = said_option_vec(&page.options);
    said
}

fn said_choice(choice: &ShellSettingChoice) -> ShellSettingChoice {
    let mut said = choice.clone();
    said.options = said_strings(&choice.options);
    said
}

fn said_value(value: &ShellSettingValue) -> ShellSettingValue {
    let said_number = |n: &ShellSettingNumber| {
        let mut said = n.clone();
        said.unit = w(n.unit.as_str());
        said
    };
    match value {
        ShellSettingValue::Choice(choice) => ShellSettingValue::Choice(said_choice(choice)),
        ShellSettingValue::Radio(choice) => ShellSettingValue::Radio(said_choice(choice)),
        ShellSettingValue::Number(n) => ShellSettingValue::Number(said_number(n)),
        ShellSettingValue::Slider(n) => ShellSettingValue::Slider(said_number(n)),
        other => other.clone(),
    }
}

/// The AzOffice settings as the window says them: the categories, every setting's label,
/// section, help, keywords, choices and units, and the dialog's own buttons, fields and hints
/// (the dialog in the state keeps keys).
fn said_settings(dialog: &ShellSettingsDialog) -> ShellSettingsDialog {
    let mut said = dialog
        .clone()
        .with_labels(
            w("azsetup-restore-defaults"),
            w("azsetup-ok"),
            w("azsetup-cancel"),
            w("azsetup-apply"),
        )
        .with_texts(
            w("azsetup-requires-restart"),
            w("azsetup-restart-notice"),
            w("azsetup-no-match"),
        )
        .with_field_texts(
            w("azsetup-search-settings"),
            w("azsetup-browse"),
            w("azsetup-folder-picker"),
            w("azsetup-color-picker"),
            w("azsetup-no-shortcut"),
            w("azsetup-shortcut-prompt"),
        )
        .with_hint_texts(w("azsetup-modified"), w("azsetup-apply-held"));
    said.categories = said_strings(&dialog.categories);
    let settings: Vec<ShellSetting> = dialog
        .settings
        .as_ref()
        .iter()
        .map(|setting| {
            let mut row = setting.clone();
            row.label = w(setting.label.as_str());
            row.help = w(setting.help.as_str());
            row.section = w(setting.section.as_str());
            row.keywords = w(setting.keywords.as_str());
            row.value = said_value(&setting.value);
            row.default_value = said_value(&setting.default_value);
            row.applied = said_value(&setting.applied);
            row
        })
        .collect();
    said.settings = ShellSettingVec::from_vec(settings);
    said
}

/// Paragraphs of the resources' keys, a blank line between them.
fn paragraphs(keys: &[&str]) -> AzString {
    let said: Vec<String> = keys.iter().map(|key| azul_appkit::l10n::t(key)).collect();
    AzString::from(said.join("\n\n"))
}

/// `<home>/AzOffice`, or a folder next to the program.
fn default_folder() -> String {
    let home = FilePath::get_home_dir()
        .into_option()
        .map(|p| p.inner.as_str().to_string())
        .unwrap_or_else(|| ".".to_string());
    format!("{home}{}", model::system_path("/AzOffice"))
}

/// The free bytes on the drive the folder would be created on.
fn free_space(path: &str) -> Option<u64> {
    FilePath::create(s(path))
        .disk_space_for_new()
        .into_option()
        .map(|d| d.free)
}

/// The components page with keys of the resources for its words: the pages are made before
/// the window knows its language, and the layout says them ([`said_components`]).
fn components_page() -> WizardComponentsPage {
    let rows: Vec<WizardComponent> = COMPONENTS
        .iter()
        .map(|(label, mb, depth, checked, required, description)| {
            WizardComponent::create(s(label), mb * MB)
                .with_depth(*depth)
                .with_checked(*checked)
                .with_required(*required)
                .with_description(s(description))
        })
        .collect();
    WizardComponentsPage::create(WizardComponentVec::from_vec(rows))
        .with_intro(s("azsetup-components-intro"))
}

fn options_page() -> WizardOptionsPage {
    let page = WizardOptionsPage::create(WizardOptionVec::from_vec(vec![
        WizardOption::create(s("azsetup-option-shortcut"), true),
        WizardOption::create(s("azsetup-option-path"), false)
            .with_description(s("azsetup-option-path-text")),
        WizardOption::create(s("azsetup-option-just-me"), true).with_group(1),
        WizardOption::create(s("azsetup-option-everyone"), false)
            .with_group(1)
            .with_description(s("azsetup-option-everyone-text")),
    ]));
    page.with_intro(s("azsetup-options-intro"))
}

fn finish_page() -> WizardFinishPage {
    WizardFinishPage::create(
        s("azsetup-finish-title"),
        s("azsetup-finish-done"),
    )
    .with_logo(s("check_circle"))
    .with_options(WizardOptionVec::from_vec(vec![
        WizardOption::create(s("azsetup-finish-launch"), true),
        WizardOption::create(s("azsetup-finish-settings"), false),
    ]))
}

/// The ids of the settings of the look, which hold for every Azlin app (the kit keeps them).
const THEME_SETTING: &str = "appearance.theme";
const MODE_SETTING: &str = "appearance.mode";
const LANGUAGE_SETTING: &str = "general.language";

/// What every Azlin app shares, as the kit has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SharedChoices {
    theme: Theme,
    mode: ModePref,
    language: LanguagePref,
}

/// The places of the shared settings in effect among their choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SharedPlaces {
    theme: Option<usize>,
    mode: Option<usize>,
    language: Option<usize>,
}

/// What the person chose of the shared settings; `None`: not touched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Chosen {
    theme: Option<Theme>,
    mode: Option<ModePref>,
    language: Option<LanguagePref>,
}

/// The place of a language among the choices ([`LanguagePref::ALL`]).
const fn place_of(language: LanguagePref) -> usize {
    match language {
        LanguagePref::System => 0,
        LanguagePref::English => 1,
        LanguagePref::German => 2,
    }
}

/// The key a setting's applied value is kept under in settings.json.
fn setting_key(id: &str) -> String {
    format!("setting.{id}")
}

/// A setting's value as settings.json keeps it (`None`: not kept - a
/// shortcut, which the demo does not remember).
fn stored(value: &ShellSettingValue) -> Option<String> {
    match value {
        ShellSettingValue::Toggle(b) => Some(b.to_string()),
        ShellSettingValue::Choice(c) | ShellSettingValue::Radio(c) => Some(c.selected.to_string()),
        ShellSettingValue::Number(n) | ShellSettingValue::Slider(n) => Some(n.value.to_string()),
        ShellSettingValue::Text(t) | ShellSettingValue::Path(t) => Some(t.as_str().to_string()),
        ShellSettingValue::Color(c) => Some(c.to_hex().as_str().to_string()),
        ShellSettingValue::Shortcut(_) => None,
    }
}

/// `text` from settings.json read back as a value of `like`'s kind, inside
/// its range (`None`: unreadable, the default stays).
fn restored(like: &ShellSettingValue, text: &str) -> Option<ShellSettingValue> {
    let choice = |c: &ShellSettingChoice| {
        text.trim()
            .parse::<usize>()
            .ok()
            .filter(|i| *i < c.options.as_ref().len())
            .map(|i| ShellSettingChoice::create(c.options.clone(), i))
    };
    let number = |n: &ShellSettingNumber| {
        text.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite() && *v >= n.min && *v <= n.max)
            .map(|v| {
                let mut m = n.clone();
                m.value = v;
                m
            })
    };
    match like {
        ShellSettingValue::Toggle(_) => text.trim().parse::<bool>().ok().map(ShellSettingValue::Toggle),
        ShellSettingValue::Choice(c) => choice(c).map(ShellSettingValue::Choice),
        ShellSettingValue::Radio(c) => choice(c).map(ShellSettingValue::Radio),
        ShellSettingValue::Number(n) => number(n).map(ShellSettingValue::Number),
        ShellSettingValue::Slider(n) => number(n).map(ShellSettingValue::Slider),
        ShellSettingValue::Text(_) => Some(ShellSettingValue::Text(s(text))),
        ShellSettingValue::Path(_) => Some(ShellSettingValue::Path(s(text))),
        ShellSettingValue::Color(_) => ColorU::parse_hex(s(text)).into_option().map(ShellSettingValue::Color),
        ShellSettingValue::Shortcut(_) => None,
    }
}

/// The values settings.json remembers, laid over the table's defaults: the
/// theme, the mode and the language from the kit, every other setting from its
/// `setting.<id>` key.
fn with_remembered(
    mut settings: Vec<ShellSetting>,
    shared: SharedChoices,
    saved: &AppSettings,
) -> Vec<ShellSetting> {
    for setting in &mut settings {
        let id = setting.id.as_str().to_string();
        let value = match id.as_str() {
            THEME_SETTING => restored(&setting.value, if shared.theme.is_flora() { "1" } else { "0" }),
            LANGUAGE_SETTING => restored(&setting.value, &place_of(shared.language).to_string()),
            MODE_SETTING => restored(
                &setting.value,
                match shared.mode {
                    ModePref::Light => "0",
                    ModePref::Dark => "1",
                    ModePref::System => "2",
                },
            ),
            _ => saved
                .get(&setting_key(&id))
                .and_then(|text| restored(&setting.value, text)),
        };
        if let Some(v) = value {
            setting.value = v.clone();
            setting.applied = v;
        }
    }
    settings
}

/// Keeps the values in effect in settings.json (on a Thread), each under `setting.<id>`. What every app shares is the kit's.
fn remember(st: &Setup, info: &mut CallbackInfo) {
    {
        let mut kit_ref = st.kit.clone();
        let Some(mut k) = kit_ref.downcast_mut::<kit::Kit>() else {
            return;
        };
        for setting in st.settings.settings.as_ref() {
            let id = setting.id.as_str();
            // what every app shares goes the kit's way when it is chosen (`on_settings`)
            if matches!(id, THEME_SETTING | MODE_SETTING | LANGUAGE_SETTING) {
                continue;
            }
            if let Some(text) = stored(&setting.applied) {
                k.settings.set(&setting_key(id), &text);
            }
        }
    }
    kit::save_settings(&st.kit, info);
}

/// The places of the shared settings in effect.
fn shared_in_effect(settings: &ShellSettingsDialog) -> SharedPlaces {
    let place = |id: &str| settings.value_of(s(id)).into_option().map(|value| value.as_index());
    SharedPlaces { theme: place(THEME_SETTING), mode: place(MODE_SETTING), language: place(LANGUAGE_SETTING) }
}

/// The shared settings that came into effect since they were `before`: what the person chose, for every Azlin app. What stands in the
/// dialog without having been touched is no choice: another app may have chosen something else since.
fn chosen_look(before: SharedPlaces, settings: &ShellSettingsDialog, now: Theme) -> Chosen {
    let SharedPlaces { theme, mode, language } = shared_in_effect(settings);
    let theme = theme.filter(|_| theme != before.theme).map(|place| match place {
        // Flora keeps the stone the user chose (a spin, `flora:green`).
        1 if now.is_flora() => now,
        1 => Theme::Flora,
        _ => Theme::Flat,
    });
    let mode = mode.filter(|_| mode != before.mode).map(|place| match place {
        0 => ModePref::Light,
        1 => ModePref::Dark,
        _ => ModePref::System,
    });
    let language = language
        .filter(|_| language != before.language)
        .and_then(|place| LanguagePref::ALL.into_iter().find(|l| place_of(*l) == place));
    Chosen { theme, mode, language }
}

/// The settings window's table: every kind of setting.
fn settings_dialog(shared: SharedChoices, saved: &AppSettings) -> ShellSettingsDialog {
    let shortcut = |ctrl: bool, shift: bool, key: VirtualKeyCode| {
        ShellSettingValue::Shortcut(ShellSettingShortcut::create(GlobalHotkey::create(
            HotkeyModifiers {
                ctrl,
                alt: false,
                shift,
                meta: false,
            },
            key,
        )))
    };
    let documents = FilePath::get_document_dir()
        .into_option()
        .map(|p| p.inner.as_str().to_string())
        .unwrap_or_else(|| ".".to_string());
    let settings = vec![
        ShellSetting::create(
            s("general.reopen"),
            s("azsetup-set-reopen"),
            0,
            s("azsetup-group-startup"),
            ShellSettingValue::Toggle(true),
        )
        .with_help(s("azsetup-set-reopen-help")),
        ShellSetting::create(
            s("general.start"),
            s("azsetup-set-start"),
            0,
            s("azsetup-group-startup"),
            ShellSettingValue::Choice(ShellSettingChoice::create(
                strs(&["azsetup-start-recent", "azsetup-start-blank", "azsetup-start-templates"]),
                0,
            )),
        ),
        ShellSetting::create(
            s("general.folder"),
            s("azsetup-set-folder"),
            0,
            s("azsetup-group-files"),
            ShellSettingValue::Path(s(&documents)),
        )
        .with_help(s("azsetup-set-folder-help")),
        ShellSetting::create(
            s("general.autosave"),
            s("azsetup-set-autosave"),
            0,
            s("azsetup-group-files"),
            ShellSettingValue::Number(
                ShellSettingNumber::create(10.0, 1.0, 120.0).with_unit(s("azsetup-unit-minutes")),
            ),
        ),
        ShellSetting::create(
            s(LANGUAGE_SETTING),
            s("azsetup-set-language"),
            0,
            s("azsetup-group-language"),
            ShellSettingValue::Choice(ShellSettingChoice::create(
                strs(&["kit-language-system", "kit-language-english", "kit-language-german"]),
                place_of(LanguagePref::System),
            )),
        )
        .with_keywords(s("azsetup-keywords-language")),
        ShellSetting::create(
            s("editing.author"),
            s("azsetup-set-author"),
            1,
            s("azsetup-group-text"),
            ShellSettingValue::Text(s("")),
        )
        .with_help(s("azsetup-set-author-help")),
        ShellSetting::create(
            s("editing.font_size"),
            s("azsetup-set-font-size"),
            1,
            s("azsetup-group-text"),
            ShellSettingValue::Number(
                ShellSettingNumber::create(11.0, 6.0, 72.0).with_unit(s("azsetup-unit-points")),
            ),
        )
        .with_keywords(s("azsetup-keywords-font-size")),
        ShellSetting::create(
            s("editing.palette"),
            s("azsetup-set-palette"),
            1,
            s("azsetup-group-keyboard"),
            shortcut(true, true, VirtualKeyCode::P),
        ),
        ShellSetting::create(
            s("editing.quick_open"),
            s("azsetup-set-quick-open"),
            1,
            s("azsetup-group-keyboard"),
            shortcut(true, false, VirtualKeyCode::P),
        ),
        ShellSetting::create(
            s(THEME_SETTING),
            s("azsetup-set-theme"),
            2,
            s("azsetup-group-theme"),
            ShellSettingValue::Choice(ShellSettingChoice::create(
                strs(&["Flat", "Flora"]),
                0,
            )),
        )
        .with_default(ShellSettingValue::Choice(ShellSettingChoice::create(
            strs(&["Flat", "Flora"]),
            0,
        ))),
        ShellSetting::create(
            s(MODE_SETTING),
            s("azsetup-set-mode"),
            2,
            s("azsetup-group-theme"),
            ShellSettingValue::Radio(ShellSettingChoice::create(
                strs(&["azsetup-mode-light", "azsetup-mode-dark", "azsetup-mode-system"]),
                2,
            )),
        )
        .with_keywords(s("azsetup-keywords-mode")),
        ShellSetting::create(
            s("appearance.accent"),
            s("azsetup-set-accent"),
            2,
            s("azsetup-group-colours"),
            ShellSettingValue::Color(ColorU::rgba(47, 74, 133, 255)),
        ),
        ShellSetting::create(
            s("appearance.zoom"),
            s("azsetup-set-zoom"),
            2,
            s("azsetup-group-size"),
            ShellSettingValue::Slider(
                ShellSettingNumber::create(100.0, 50.0, 200.0).with_unit(s("%")),
            ),
        ),
        ShellSetting::create(
            s("advanced.gpu"),
            s("azsetup-set-gpu"),
            3,
            s("azsetup-group-performance"),
            ShellSettingValue::Toggle(true),
        )
        .with_requires_restart(true)
        .with_help(s("azsetup-set-gpu-help")),
        ShellSetting::create(
            s("advanced.telemetry"),
            s("azsetup-set-telemetry"),
            3,
            s("azsetup-group-privacy"),
            ShellSettingValue::Toggle(false),
        )
        .with_help(s("azsetup-set-telemetry-help")),
    ];
    ShellSettingsDialog::create(strs(&[
        "azsetup-cat-general",
        "azsetup-cat-editing",
        "azsetup-cat-appearance",
        "azsetup-cat-advanced",
    ]))
        .with_category_icons(strs(&["tune", "edit", "palette", "build"]))
        .with_settings(ShellSettingVec::from_vec(with_remembered(settings, shared, saved)))
        .with_apply_mode(ShellSettingsApplyMode::platform())
}

fn announce(step: Step) {
    println!("{}", model::step_line(step));
}

// ==== The wizard ====

/// The current page and the reason Next is held on it (empty: it may go).
fn page(s_: &Setup, app: &RefAny) -> (Dom, AzString) {
    match s_.step {
        Step::Welcome => (
            WizardWelcomePage::create(
                w("azsetup-welcome-title"),
                paragraphs(&[
                    "azsetup-welcome-install",
                    "azsetup-welcome-close",
                    "azsetup-welcome-next",
                ]),
            )
            .with_logo(s("install_desktop"))
            .dom(),
            s(""),
        ),
        Step::License => {
            let p = WizardLicensePage::create(w("azsetup-license-text"))
                .with_intro(w("azsetup-license-intro"))
                .with_labels(w("azsetup-license-accept"), w("azsetup-license-reason"))
                .with_accepted(s_.accepted)
                .with_on_event(app.clone(), on_page);
            let reason = p.blocked_reason();
            (p.dom(), reason)
        }
        Step::Destination => {
            let mut p = WizardDestinationPage::create(s(&s_.path), s_.components.total_bytes())
                .with_intro(w("azsetup-destination-intro"))
                .with_labels(
                    w("azsetup-destination-field"),
                    w("azsetup-browse"),
                    w("azsetup-destination-picker"),
                    w("azsetup-space-required"),
                    w("azsetup-space-available"),
                )
                .with_reasons(w("azsetup-destination-empty"), w("azsetup-destination-short"))
                .with_on_event(app.clone(), on_page);
            if let Some(free) = s_.available {
                p = p.with_available(free);
            }
            let reason = p.blocked_reason();
            (p.dom(), reason)
        }
        Step::Components => {
            let p = said_components(&s_.components).with_on_event(app.clone(), on_page);
            let reason = p.blocked_reason();
            (p.dom(), reason)
        }
        Step::Options => (said_options_page(&s_.options).with_on_event(app.clone(), on_page).dom(), s("")),
        Step::Ready => {
            let ticked: Vec<String> = s_
                .components
                .components
                .as_ref()
                .iter()
                .filter(|c| c.checked && c.size_bytes > 0)
                .map(|c| t_label(c.label.as_str()))
                .collect();
            let tasks: Vec<String> = s_
                .options
                .options
                .as_ref()
                .iter()
                .filter(|o| o.checked)
                .map(|o| t_label(o.label.as_str()))
                .collect();
            let p = WizardSummaryPage::create(StringPairVec::from_vec(Vec::new()))
                .with_intro(w("azsetup-ready-intro"))
                .with_row(w("azsetup-row-destination"), s(&s_.path))
                .with_row(w("azsetup-row-components"), s(&ticked.join(", ")))
                .with_row(w("azsetup-row-tasks"), s(&tasks.join(", ")));
            (p.dom(), s(""))
        }
        Step::Installing => {
            let done = s_.copier.is_done();
            let p = WizardProgressPage::create(s_.copier.percent())
                .with_status(w(if done {
                    "azsetup-installed"
                } else {
                    "azsetup-installing"
                }))
                .with_current_item(s(&s_.copier.current))
                .with_log(StringVec::from_vec(s_.copier.log.iter().map(log_line).collect()))
                .with_show_log(s_.show_log)
                .with_details_labels(w("azsetup-show-details"), w("azsetup-hide-details"))
                .with_on_event(app.clone(), on_page);
            (p.dom(), if done { s("") } else { w("azsetup-copying") })
        }
        Step::Finish => (said_finish(&s_.finish).with_on_event(app.clone(), on_page).dom(), s("")),
    }
}

fn wizard(s_: &Setup, app: &RefAny) -> Dom {
    let (page, reason) = page(s_, app);
    let style = match s_.frame {
        Frame::Installer if s_.step.is_outer() => WizardLayoutStyle::SidePanel,
        Frame::Installer => WizardLayoutStyle::Banner,
        Frame::Rail => WizardLayoutStyle::Rail,
        Frame::Side => WizardLayoutStyle::SidePanel,
    };
    let labels: Vec<AzString> = STEPS.iter().map(|st| w(st.label())).collect();
    WizardLayout::create(w("azsetup-title"), StringVec::from_vec(labels))
        .with_current_step(s_.step.index())
        .with_style(style)
        .with_subtitle(w(s_.step.subtitle()))
        .with_icon(s("install_desktop"))
        .with_labels(
            w("azsetup-back"),
            w(if s_.step == Step::Ready {
                "azsetup-install"
            } else {
                "azsetup-next"
            }),
            w("azsetup-finish"),
            if s_.step == Step::Finish {
                s("")
            } else {
                w("azsetup-cancel")
            },
        )
        .with_validation(reason)
        .with_can_go_back(s_.step.can_go_back())
        .with_page(page)
        .with_on_event(app.clone(), on_wizard)
        .dom()
}

/// The cancel question and the About box: modals the window always
/// carries, open while the app says so.
fn modals(s_: &Setup, app: &RefAny) -> Vec<Dom> {
    let question = MessageBox::create(
        MessageBoxKind::Question,
        w("azsetup-exit-title"),
        paragraphs(&["azsetup-exit-text", "azsetup-exit-later"]),
    )
    .with_buttons(words(&["azsetup-yes", "azsetup-no"]), 1)
    .with_on_event(app.clone(), on_confirm)
    .dom();
    let about = AboutDialog::create(w("azsetup-title"), w("azsetup-version"))
        .with_icon(s("install_desktop"))
        .with_description(w("azsetup-about-text"))
        .with_copyright(w("azsetup-copyright"))
        .with_credit(s("azul"), s("MIT"))
        .with_credit(s("Material Icons"), s("Apache-2.0"))
        .with_on_event(app.clone(), on_about)
        .dom();
    vec![
        Modal::create(question)
            .with_title(w("azsetup-title"))
            .with_open(s_.confirm_cancel)
            .with_on_close(app.clone(), on_modal_close)
            .dom(),
        Modal::create(about)
            .with_title(w("azsetup-about-title"))
            .with_open(s_.about_open)
            .with_on_close(app.clone(), on_modal_close)
            .dom(),
    ]
}

/// The window's root: the theme scope over the utility shell (the title row
/// above the content), the modals; the wizard's keys (`wizard`).
fn window_root(content: Dom, title: &str, app: &RefAny, extra: Vec<Dom>, wizard: bool) -> Dom {
    let shell = UtilityShell::create(content)
        .with_title_row(kit::title_row(title))
        .with_label(s(title))
        .dom();
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(shell);
    for m in extra {
        column.add_child(m);
    }
    // The scope as the window's body: no UA margin, the full window height
    // (the wizard's buttons stay in the window).
    let body = ShellThemeScope::create(column)
        .with_accent(ShellThemeAccent::Blue)
        .body();
    if wizard {
        body.with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app.clone(),
            on_key,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            app.clone(),
            on_close_requested,
        )
    } else {
        body
    }
}

/// The window's close button (and the system's close key): the question Cancel asks, first.
extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut st) = data.downcast_mut::<Setup>() else {
        return Update::DoNothing;
    };
    if st.leaving || !st.step.asks_to_leave() {
        return Update::DoNothing;
    }
    let about = st.about_open;
    st.set_boxes(about, true);
    info.prevent_window_close();
    Update::RefreshDom
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // The layout's language says the words; reading the mode makes a light / dark switch
    // rebuild the window.
    let _mode = info.get_mode();
    let app = data.clone();
    let Some(guard) = data.downcast_ref::<Setup>() else {
        return Dom::create_body();
    };
    window_root(
        wizard(&guard, &app),
        &azul_appkit::l10n::t("azsetup-title"),
        &app,
        modals(&guard, &app),
        true,
    )
}

extern "C" fn settings_layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    let _mode = info.get_mode();
    let app = data.clone();
    let Some(guard) = data.downcast_ref::<Setup>() else {
        return Dom::create_body();
    };
    let dialog = said_settings(&guard.settings)
        .with_on_event(app.clone(), on_settings)
        .dom();
    window_root(dialog, &azul_appkit::l10n::t("azsetup-settings-title"), &app, Vec::new(), false)
}

// ==== Callbacks ====

/// The ticked components' `(label, bytes)`.
fn ticked(components: &WizardComponentsPage) -> Vec<(String, u64)> {
    components
        .components
        .as_ref()
        .iter()
        .filter(|c| c.checked)
        .map(|c| (t_label(c.label.as_str()), c.size_bytes))
        .collect()
}

extern "C" fn on_wizard(mut data: RefAny, mut info: CallbackInfo, event: WizardEvent) -> Update {
    let app = data.clone();
    let Some(mut st) = data.downcast_mut::<Setup>() else {
        return Update::DoNothing;
    };
    match event.kind {
        WizardEventKind::Next => {
            match st.step {
                Step::Ready => {
                    st.copier = Copier::plan(&st.path, &ticked(&st.components));
                    st.step = Step::Installing;
                    let get_time = info.get_system_time_fn();
                    info.add_timer(
                        TimerId::unique(),
                        Timer::create(app, on_tick, get_time)
                            .with_interval(Duration::System(SystemTimeDiff::from_millis(60))),
                    );
                }
                Step::Installing if !st.copier.is_done() => return Update::DoNothing,
                step => st.step = step.next(),
            }
            if st.step == Step::Destination && st.available.is_none() {
                st.available = free_space(&st.path);
            }
            announce(st.step);
        }
        WizardEventKind::Back => {
            st.step = st.step.back();
            announce(st.step);
        }
        WizardEventKind::Finish => {
            let opts = st.finish.options.as_ref();
            let launch = opts.first().is_some_and(|o| o.checked);
            let settings = opts.get(1).is_some_and(|o| o.checked);
            println!("AZSETUP_FINISHED launch={launch} settings={settings}");
            if settings {
                info.create_window(settings_window());
            }
            info.close_window();
            return Update::DoNothing;
        }
        WizardEventKind::Cancel => {
            let about = st.about_open;
            st.set_boxes(about, true);
        }
        WizardEventKind::Step => {
            // The rail goes back to a step already passed, never forward.
            if event.step < st.step.index() && st.step.can_go_back() {
                st.step = Step::at(event.step);
                announce(st.step);
            }
        }
    }
    Update::RefreshDom
}

extern "C" fn on_page(mut data: RefAny, _info: CallbackInfo, event: WizardPageEvent) -> Update {
    let Some(mut st) = data.downcast_mut::<Setup>() else {
        return Update::DoNothing;
    };
    match event.kind {
        WizardPageEventKind::LicenseAccepted => st.accepted = event.checked,
        WizardPageEventKind::PathChanged => {
            st.path = event.text.as_str().to_string();
            st.available = free_space(&st.path);
            println!("AZSETUP_PATH {}", st.path);
        }
        WizardPageEventKind::ComponentToggled => {
            st.components.toggle(event.index, event.checked);
            println!("{}", model::total_line(st.components.total_bytes()));
        }
        WizardPageEventKind::OptionToggled => {
            if st.step == Step::Finish {
                st.finish.choose(event.index, event.checked);
            } else {
                st.options.choose(event.index, event.checked);
            }
        }
        WizardPageEventKind::DetailsToggled => st.show_log = event.checked,
    }
    Update::RefreshDom
}

extern "C" fn on_tick(mut data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut st) = data.downcast_mut::<Setup>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let done = st.copier.tick(3);
    println!("{}", model::progress_line(st.copier.percent()));
    if done {
        println!("AZSETUP_DONE {}", st.copier.done_bytes);
        TimerCallbackReturn::terminate_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_and_refresh_dom()
    }
}

extern "C" fn on_confirm(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: StandardDialogEvent,
) -> Update {
    let Some(mut st) = data.downcast_mut::<Setup>() else {
        return Update::DoNothing;
    };
    match (event.kind, event.index) {
        (StandardDialogEventKind::Button, 0) => {
            println!("AZSETUP_CANCELLED");
            st.leaving = true;
            info.close_window();
            Update::DoNothing
        }
        _ => {
            let about = st.about_open;
            st.set_boxes(about, false);
            Update::RefreshDom
        }
    }
}

extern "C" fn on_about(
    mut data: RefAny,
    _info: CallbackInfo,
    _event: StandardDialogEvent,
) -> Update {
    let Some(mut st) = data.downcast_mut::<Setup>() else {
        return Update::DoNothing;
    };
    let question = st.confirm_cancel;
    st.set_boxes(false, question);
    Update::RefreshDom
}

extern "C" fn on_modal_close(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    let Some(mut st) = data.downcast_mut::<Setup>() else {
        return Update::DoNothing;
    };
    st.set_boxes(false, false);
    Update::RefreshDom
}

/// The wizard's keys: F1 opens the About box; Escape closes it (or the
/// exit question), else asks to exit Setup - an installer's Cancel.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    let Some(mut st) = data.downcast_mut::<Setup>() else {
        return Update::DoNothing;
    };
    match key {
        Some(VirtualKeyCode::F1) if !st.about_open => {
            let question = st.confirm_cancel;
            st.set_boxes(true, question);
        }
        Some(VirtualKeyCode::Escape) if st.about_open || st.confirm_cancel => st.set_boxes(false, false),
        Some(VirtualKeyCode::Escape) if st.step.asks_to_leave() => st.set_boxes(false, true),
        _ => return Update::DoNothing,
    }
    info.prevent_default();
    Update::RefreshDom
}

/// The settings window's requests: the dialog keeps its rule; the
/// appearance takes effect with the values in effect; OK and Cancel close.
extern "C" fn on_settings(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: ShellSettingsEvent,
) -> Update {
    let Some(mut st) = data.downcast_mut::<Setup>() else {
        return Update::DoNothing;
    };
    let kind = event.kind;
    let before = shared_in_effect(&st.settings);
    st.settings.apply_event(event);
    let label = match kind {
        ShellSettingsEventKind::Changed => "changed",
        ShellSettingsEventKind::CategoryChosen => "category",
        ShellSettingsEventKind::SearchChanged => "search",
        ShellSettingsEventKind::RestoreDefaults => "restore",
        ShellSettingsEventKind::Apply => "apply",
        ShellSettingsEventKind::Ok => "ok",
        ShellSettingsEventKind::Cancel => "cancel",
        ShellSettingsEventKind::StartRecording => "recording",
        ShellSettingsEventKind::StopRecording => "stop-recording",
    };
    println!("AZSETUP_SETTINGS {label}");
    let now = {
        let mut kit_ref = st.kit.clone();
        kit_ref.downcast_ref::<kit::Kit>().map_or(Theme::Flora, |k| k.settings.theme)
    };
    let Chosen { theme, mode, language } = chosen_look(before, &st.settings, now);
    if let Some(theme) = theme {
        kit::choose_theme(&st.kit, &mut info, theme);
    }
    if let Some(mode) = mode {
        kit::choose_mode(&st.kit, &mut info, mode);
    }
    if let Some(language) = language {
        kit::choose_language(&st.kit, &mut info, language);
    }
    let instant = matches!(st.settings.apply_mode, ShellSettingsApplyMode::Instant);
    if matches!(kind, ShellSettingsEventKind::Apply | ShellSettingsEventKind::Ok)
        || (instant && matches!(kind, ShellSettingsEventKind::Changed | ShellSettingsEventKind::RestoreDefaults))
    {
        remember(&st, &mut info);
    }
    if matches!(
        kind,
        ShellSettingsEventKind::Ok | ShellSettingsEventKind::Cancel
    ) {
        info.close_window();
        return Update::DoNothing;
    }
    Update::RefreshDom
}

// ==== Entry ====

/// The wizard's window: the classic wizard's size plus the title row
/// (azlin-appkit's window: `NoTitle`, `--size`, a minimum size, `--shot`).
fn setup_window(kit_ref: &RefAny) -> WindowCreateOptions {
    let mut window = kit::window_options(
        kit_ref,
        layout,
        (
            WizardLayoutSize::Classic.width(),
            WizardLayoutSize::Classic.height() + 34.0,
        ),
        (WizardLayoutSize::Compact.width(), WizardLayoutSize::Compact.height() + 34.0),
        on_window_created,
    );
    window.window_state.title = w("azsetup-title");
    window
}

/// The settings window, opened by Finish ("Open AzOffice settings").
fn settings_window() -> WindowCreateOptions {
    let mut window = WindowCreateOptions::create(settings_layout);
    window.window_state.size.dimensions = LogicalSize::create(920.0, 640.0);
    window.window_state.title = w("azsetup-settings-title");
    window.window_state.flags.decorations = WindowDecorations::NoTitle;
    window
}

/// The settings window as the first window (`--screen settings`).
fn first_settings_window(kit_ref: &RefAny) -> WindowCreateOptions {
    let mut window =
        kit::window_options(kit_ref, settings_layout, (920.0, 640.0), (640.0, 480.0), on_window_created);
    window.window_state.title = w("azsetup-settings-title");
    window
}

/// The first window exists: azlin-appkit's `--shot` timer.
extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit_ref) = data.downcast_ref::<Setup>().map(|st| st.kit.clone()) else {
        return Update::DoNothing;
    };
    kit::on_window_created(&kit_ref, &mut info);
    Update::DoNothing
}

pub fn start() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // `-h` and `--help` print the usage on stdout and end with the code 0, wherever they stand.
    if azlin_start_mode::asks_for_help(&argv) {
        azlin_start_mode::print_help(&usage::usage(&SPEC));
        std::process::exit(azlin_start_mode::EXIT_HELP);
    }
    // AzSetup's own switches first (--frame, --step), then azlin-appkit's.
    let (own, rest) = match model::split_switches(argv) {
        Ok(split) => split,
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(2);
        }
    };
    let args = match AppArgs::parse(&SPEC, rest) {
        Ok(a) => a,
        Err(why) => {
            // A switch nobody knows: what was wrong, on stderr, with the usage under it.
            eprintln!("{why}");
            std::process::exit(2);
        }
    };
    let (screen, mut step) = model::open_on(args.screen_or_default(&SPEC));
    if let Some(n) = own.step {
        step = Step::at(n);
    }
    let kit_ref = kit::create_kit(SPEC, ABOUT, &SHORTCUTS, &[], args);
    let (shared, saved) = {
        let mut k = kit_ref.clone();
        k.downcast_ref::<kit::Kit>().map_or(
            (SharedChoices { theme: Theme::Flat, mode: ModePref::System, language: LanguagePref::System }, AppSettings::default()),
            |k| {
                let (theme, mode) = k.effective();
                (SharedChoices { theme, mode, language: k.language() }, k.settings.clone())
            },
        )
    };
    // The words first: the pages built below are said in the language chosen (`--language`,
    // Settings; the system's otherwise).
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    let path = default_folder();
    let state = Setup {
        step,
        frame: own.frame,
        accepted: step > Step::License,
        available: None,
        components: components_page(),
        options: options_page(),
        finish: finish_page(),
        copier: Copier::default(),
        show_log: false,
        confirm_cancel: false,
        leaving: false,
        about_open: screen == Screen::About,
        settings: settings_dialog(shared, &saved),
        path,
        kit: kit_ref.clone(),
    };
    announce(state.step);
    let app = azlin_app_identity::this_app!().create_app(RefAny::new(state), config);
    let window = if screen == Screen::Settings {
        println!("AZSETUP_SCREEN settings");
        first_settings_window(&kit_ref)
    } else {
        setup_window(&kit_ref)
    };
    app.run(window);
}

#[cfg(test)]
mod remembered_settings_tests {
    use super::*;

    /// The dialog holds the look that AzSetup started with. What a person did not touch there is no choice.
    #[test]
    fn apply_chooses_only_what_was_changed_in_the_dialog() {
        let mut dialog = settings_dialog(SharedChoices { theme: Theme::Flora, mode: ModePref::Light, language: LanguagePref::System }, &AppSettings::default());
        let put = |dialog: &mut ShellSettingsDialog, id: &str, place: usize| {
            let mut settings = dialog.settings.as_ref().to_vec();
            for setting in settings.iter_mut().filter(|setting| setting.id.as_str() == id) {
                setting.applied = restored(&setting.applied, &place.to_string()).expect("a place among the choices");
            }
            dialog.settings = ShellSettingVec::from_vec(settings);
        };
        let nothing = Chosen { theme: None, mode: None, language: None };
        let before = shared_in_effect(&dialog);
        assert_eq!(before, SharedPlaces { theme: Some(1), mode: Some(0), language: Some(0) });
        assert_eq!(chosen_look(before, &dialog, Theme::Flat), nothing, "the design was changed in another app, and nothing here");
        put(&mut dialog, MODE_SETTING, 1);
        assert_eq!(chosen_look(before, &dialog, Theme::Flat), Chosen { mode: Some(ModePref::Dark), ..nothing });
        let before = shared_in_effect(&dialog);
        put(&mut dialog, THEME_SETTING, 0);
        assert_eq!(chosen_look(before, &dialog, Theme::FloraGreen), Chosen { theme: Some(Theme::Flat), ..nothing });
        let before = shared_in_effect(&dialog);
        put(&mut dialog, THEME_SETTING, 1);
        assert_eq!(chosen_look(before, &dialog, Theme::Flat), Chosen { theme: Some(Theme::Flora), ..nothing });
        for language in LanguagePref::ALL.into_iter().rev() {
            let before = shared_in_effect(&dialog);
            put(&mut dialog, LANGUAGE_SETTING, place_of(language));
            assert_eq!(chosen_look(before, &dialog, Theme::Flat), Chosen { language: Some(language), ..nothing });
        }
    }

    #[test]
    fn every_kind_of_setting_but_a_shortcut_survives_the_trip_through_settings_json() {
        let values = [
            ShellSettingValue::Toggle(false),
            ShellSettingValue::Choice(ShellSettingChoice::create(strs(&["A", "B", "C"]), 2)),
            ShellSettingValue::Radio(ShellSettingChoice::create(strs(&["Light", "Dark"]), 1)),
            ShellSettingValue::Number(ShellSettingNumber::create(42.0, 1.0, 120.0)),
            ShellSettingValue::Slider(ShellSettingNumber::create(150.0, 50.0, 200.0)),
            ShellSettingValue::Text(s("Ada Lovelace")),
            ShellSettingValue::Path(s("/home/ada/Documents")),
            ShellSettingValue::Color(ColorU::rgba(12, 34, 56, 255)),
        ];
        for v in values {
            let text = stored(&v).expect("kept");
            let back = restored(&v, &text).expect("read back");
            assert_eq!(back.display_text().as_str(), v.display_text().as_str(), "{text}");
        }
        let shortcut = settings_dialog(SharedChoices { theme: Theme::Flat, mode: ModePref::System, language: LanguagePref::System }, &AppSettings::default())
            .value_of(s("editing.palette"))
            .into_option()
            .expect("the palette shortcut");
        assert!(stored(&shortcut).is_none(), "a shortcut is not kept");
    }

    #[test]
    fn a_value_out_of_range_or_unreadable_keeps_the_default() {
        let number = ShellSettingValue::Number(ShellSettingNumber::create(10.0, 1.0, 120.0));
        assert!(restored(&number, "500").is_none(), "past the maximum");
        assert!(restored(&number, "ten").is_none());
        let choice = ShellSettingValue::Choice(ShellSettingChoice::create(strs(&["A", "B"]), 0));
        assert!(restored(&choice, "7").is_none(), "no such option");
        assert!(restored(&ShellSettingValue::Toggle(true), "maybe").is_none());
        assert!(restored(&ShellSettingValue::Color(ColorU::rgba(0, 0, 0, 255)), "#zz").is_none());
        assert_eq!(setting_key("general.reopen"), "setting.general.reopen");
    }
}
