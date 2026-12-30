//! The Setup page: everything a new environment needs before customers come, in order. Each line
//! of its checklist reads the real state (azctl's typed setup status, and the documents other
//! pages fetch anyway), never a remembered tick, so the operator can leave and come back at any
//! time. Each line has a button to the screen that does it. Settings > Setup shows the same
//! checklist.
//!
//! How a screen plugs in: its module (`setup/<name>.rs`) hands [`screens`] its [`SetupScreen`]
//! (the sub-page: when it shows, what it fetches, how it looks, what its buttons do, the changes
//! it runs) and [`steps`] its [`SetupStep`] (the checklist's line: where it stands, read from the
//! slots). Both lists hold a stand-in ([`later`], [`later_step`]) for a screen not built yet, so a
//! new screen swaps its two lines. Its buttons send [`Act::Setup`] with a [`SetupAct`], which
//! [`act`] hands to the screen's `act`. Its fields keep their text in [`SetupForms`] ([`field`],
//! [`secret_field`]); a secret typed there reaches azctl only as the run's variable
//! [`azctl::api::SECRET_VAR`] ([`SetupAction::secret`]), never as an argument, and is forgotten
//! as soon as a run took it. The library calls a screen makes are typed ([`calls`]).

pub mod alerts;
pub mod calls;
pub mod control;
pub mod encryption;
pub mod hardware;
pub mod kit_sheet;
pub mod mapkey;
pub mod pairing;
pub mod providers;
pub mod relkeys;
pub mod secrets;
pub mod store;
pub mod tables;

use azul::{
    callbacks::{DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType},
    dialog::{FileDialog, FileOpenResult},
    option::OptionFileTypeList,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{DropDown, OnTextInputReturn, TextInput, TextInputKind, TextInputState, TextInputValid},
};

use crate::actions::{ActionKind, ActionRequest};
use crate::l10n::{t, t_args, t_label, tr, Arg};
use crate::model::Body;
use crate::pages::{Fetch, Filters, Page, Section};
use crate::ui::{badge, button, card_help, meter, note, para, quiet, table, text, tip_words, vcol, Row, Tone};
use crate::{ids, look, Act, AzCtl};

// ==== the interface ====

/// Where a step stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    /// It is done (✔).
    Done,
    /// It needs the operator now (✘).
    ToDo,
    /// This environment does not need it (–): its provider is not used, or it is optional.
    NotNeeded,
    /// An earlier step comes first (–).
    Waits,
    /// Not read yet, or its screen is not built yet.
    Unknown,
}

/// A step's state and one line on why, in the window's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepStatus {
    pub state: StepState,
    /// What was found ("" for nothing to say).
    pub detail: String,
}

impl StepStatus {
    #[must_use]
    pub fn done(detail: impl Into<String>) -> StepStatus {
        StepStatus { state: StepState::Done, detail: detail.into() }
    }

    #[must_use]
    pub fn to_do(detail: impl Into<String>) -> StepStatus {
        StepStatus { state: StepState::ToDo, detail: detail.into() }
    }

    #[must_use]
    pub fn not_needed(detail: impl Into<String>) -> StepStatus {
        StepStatus { state: StepState::NotNeeded, detail: detail.into() }
    }

    #[must_use]
    pub fn waits(detail: impl Into<String>) -> StepStatus {
        StepStatus { state: StepState::Waits, detail: detail.into() }
    }

    #[must_use]
    pub fn unknown(detail: impl Into<String>) -> StepStatus {
        StepStatus { state: StepState::Unknown, detail: detail.into() }
    }
}

/// Where a step's button goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opens {
    /// A screen of this page, by its id.
    Screen(&'static str),
    /// Another page's sub-page.
    Page(Page, usize),
}

/// One line of the checklist.
pub struct SetupStep {
    /// Its id: stable, the scripts and the tests name it.
    pub id: &'static str,
    /// Its name (a key of the resources).
    pub title: &'static str,
    /// What it is and why it matters, a full sentence (a key of the resources): the name's tooltip.
    pub help: &'static str,
    /// Needed before customers come; else it can wait.
    pub required: bool,
    /// Where it is done.
    pub opens: Opens,
    /// What its state is read from (beside the setup status, which every line has).
    pub fetches: fn(&Filters) -> Vec<Fetch>,
    /// Its state, from the slots.
    pub status: fn(&AzCtl) -> StepStatus,
}

/// A change a screen runs: its label (`setup <what>`, the action document's name and the
/// confirm's), the words that name it on screen, and the field whose secret its run hands over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetupAction {
    pub label: &'static str,
    /// The change in words (a key of the resources): the confirm's title, the progress panel.
    pub words: &'static str,
    /// The field (`<screen>.<field>`) whose text the run gets as [`azctl::api::SECRET_VAR`].
    pub secret: Option<&'static str>,
    /// It waits on a service far away: its progress shows, and it can be cancelled.
    pub long: bool,
}

/// A sub-page of the Setup page that does a step.
pub struct SetupScreen {
    /// Its id: its sub-page's name in [`SECTIONS`].
    pub id: &'static str,
    /// Whether it is listed: a screen of a provider shows only once that provider is configured.
    pub shown: fn(&AzCtl) -> bool,
    /// What it fetches when it shows (the setup status is fetched with every screen).
    pub fetches: fn(&Filters) -> Vec<Fetch>,
    /// Its cards.
    pub view: fn(&mut Dom, &AzCtl, &RefAny),
    /// What its buttons do.
    pub act: fn(&RefAny, &mut AzCtl, &mut CallbackInfo, &SetupAct),
    /// The changes its buttons run.
    pub actions: &'static [SetupAction],
}

/// A button of a setup screen: the screen it belongs to, what it does, and a word it needs (a
/// step's id, a secret's name).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupAct {
    pub screen: &'static str,
    pub action: &'static str,
    pub arg: String,
}

impl SetupAct {
    #[must_use]
    pub fn new(screen: &'static str, action: &'static str) -> SetupAct {
        SetupAct { screen, action, arg: String::new() }
    }

    #[must_use]
    pub fn with(screen: &'static str, action: &'static str, arg: impl Into<String>) -> SetupAct {
        SetupAct { screen, action, arg: arg.into() }
    }
}

/// What the screens' fields hold, by `<screen>.<field>`. A secret field's text stays here only
/// until a run took it ([`forget_secret`]); it is never drawn back into a field but its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupForms {
    texts: SetupTexts,
}

crate::hidden::texts!(
    /// The screens' texts; Debug shows a secret field's text as `<redacted>` (A1-15).
    SetupTexts,
    String,
    |k| is_secret_key(k)
);

/// The fields whose texts go into a change's one secret together.
const SECRET_PARTS: [&str; 5] = [
    "release.key-pass",
    "release.key-pass2",
    "release.share-pass",
    "release.share-pass2",
    mapkey::COPY_PASSWORD,
];

/// Whether the field `key` (`<screen>.<field>`) holds the text of a secret: the one a change
/// takes as its run variable, or a part of it.
#[must_use]
pub fn is_secret_key(key: &str) -> bool {
    SECRET_PARTS.contains(&key) || screens().iter().flat_map(|sc| sc.actions.iter()).any(|a| a.secret == Some(key))
}

impl SetupForms {
    /// The field's text ("" when untouched).
    #[must_use]
    pub fn get(&self, key: &str) -> &str {
        self.texts.get(key).map_or("", String::as_str)
    }

    pub fn set(&mut self, key: &str, value: &str) {
        self.texts.insert(key.to_string(), value.to_string());
    }

    pub fn clear(&mut self, key: &str) {
        self.texts.remove(key);
    }
}

/// The Setup page's own state in the app.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupState {
    /// The screens' fields.
    pub forms: SetupForms,
    /// The editor a screen has open (Secrets' Change of one secret), as `<screen>.<what>`; none
    /// when every one is closed.
    pub open: Option<String>,
    /// The recovery kit that was just made, until the person has it on paper.
    pub kit: Option<mapkey::KitStep>,
}

/// The Setup page's sub-pages: the checklist, then one per screen, in [`screens`]' order.
pub const SECTIONS: [Section; 19] = [
    Section { name: "checklist", title: "azctl-setup-section-checklist" },
    Section { name: "control", title: "azctl-setup-section-control" },
    Section { name: "tables", title: "azctl-setup-section-tables" },
    Section { name: "store", title: "azctl-setup-section-store" },
    Section { name: "secrets", title: "azctl-setup-section-secrets" },
    Section { name: "encryption", title: "azctl-setup-section-encryption" },
    Section { name: "map-key", title: "azctl-setup-section-map-key" },
    Section { name: "release-keys", title: "azctl-setup-section-release-keys" },
    Section { name: "hardware", title: "azctl-setup-section-hardware" },
    Section { name: "alerts", title: "azctl-setup-section-alerts" },
    Section { name: "boot-media", title: "azctl-setup-section-boot-media" },
    Section { name: "certificates", title: "azctl-setup-section-certificates" },
    Section { name: "cloud", title: "azctl-setup-section-cloud" },
    Section { name: "backups", title: "azctl-setup-section-backups" },
    Section { name: "restore-drill", title: "azctl-setup-section-restore-drill" },
    Section { name: "dns", title: "azctl-setup-section-dns" },
    Section { name: "payments", title: "azctl-setup-section-payments" },
    Section { name: "vouchers", title: "azctl-setup-section-vouchers" },
    Section { name: "providers", title: "azctl-setup-section-providers" },
];

/// The screens, in [`SECTIONS`]' order after the checklist.
#[must_use]
pub fn screens() -> Vec<SetupScreen> {
    vec![
        control::screen(),
        tables::screen(),
        store::screen(),
        secrets::screen(),
        encryption::screen(),
        mapkey::screen(),
        relkeys::screen(),
        hardware::screen(),
        alerts::screen(),
        crate::golive::setup_screen(crate::golive::Screen::Boot),
        crate::golive::setup_screen(crate::golive::Screen::Certs),
        crate::golive::setup_screen(crate::golive::Screen::Cloud),
        crate::golive::setup_screen(crate::golive::Screen::Backups),
        crate::golive::setup_screen(crate::golive::Screen::Drill),
        crate::golive::setup_screen(crate::golive::Screen::Dns),
        crate::golive::setup_screen(crate::golive::Screen::Payments),
        crate::golive::setup_screen(crate::golive::Screen::Vouchers),
        providers::screen(),
    ]
}

/// The checklist, in the order a new environment is set up.
#[must_use]
pub fn steps() -> Vec<SetupStep> {
    vec![
        status_step("control", control_line),
        status_step("tables", tables_line),
        status_step("store", store_line),
        secrets::step(),
        mapkey::step(),
        relkeys::step(),
        hardware::step(),
        image_step(),
        crate::golive::setup_step(crate::golive::Screen::Boot),
        first_server_step(),
        disk_tests_step(),
        map_step(),
        crate::golive::setup_step(crate::golive::Screen::Certs),
        crate::golive::setup_step(crate::golive::Screen::Cloud),
        crate::golive::setup_step(crate::golive::Screen::Dns),
        prices_step(),
        crate::golive::setup_step(crate::golive::Screen::Payments),
        alerts::step(),
        crate::golive::setup_step(crate::golive::Screen::Backups),
        crate::golive::setup_step(crate::golive::Screen::Drill),
        encryption::step(),
        crate::golive::setup_step(crate::golive::Screen::Vouchers),
    ]
}

/// The steps the local test environment sets up by itself when it starts (`dev stack up`): its
/// database and tables, its own secrets store with test values, what is encrypted, the map key,
/// the alert channels at its test webhook, the price list and the payment sandbox. The others
/// are for real servers: on dev neither the checklist nor the sidebar lists them.
pub const LOCAL_STEPS: [&str; 9] =
    ["control", "tables", "store", "secrets", "encryption", "map-key", "alerts", "prices", "payments"];

/// The environment `env` is the local test environment, which sets itself up when it starts.
#[must_use]
pub fn sets_itself_up(env: &str) -> bool {
    azctl::api::Env::of(env).is_dev()
}

/// The checklist's lines on `env`: on the local test environment the ones it sets up itself.
#[must_use]
pub fn steps_of(env: &str) -> Vec<SetupStep> {
    let all = steps();
    if sets_itself_up(env) {
        all.into_iter().filter(|st| LOCAL_STEPS.contains(&st.id)).collect()
    } else {
        all
    }
}

/// The change that makes the secrets store's key on this computer: its run opens the recovery
/// key's step (crate::recovery), as the Keys page's Create does.
pub const SECRETS_INIT: &str = "setup secrets-init";

// ==== the setup status (azctl's typed `setup_status`) ====

/// The slot of the setup status.
pub const STATUS_KEY: &str = "setup-status";

/// The setup status's fetch: every screen and the checklist read it.
#[must_use]
pub fn status_fetch() -> Fetch {
    Fetch::new(STATUS_KEY, &["setup", "status"])
}

/// The setup status, when it was read.
#[must_use]
pub fn status_doc(s: &AzCtl) -> Option<&azctl::api::SetupDoc> {
    match s.doc(STATUS_KEY).map(|d| &d.body) {
        Some(Body::Setup(b)) => match b.as_ref() {
            calls::SetupBody::Status(d) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

/// Whether the secret `key` (`file.key`) has a value in the secrets store; none when the status
/// was not read yet.
#[must_use]
pub fn secret_set(s: &AzCtl, key: &str) -> Option<bool> {
    status_doc(s).map(|d| d.secrets.set.iter().any(|k| k == key))
}

/// Just the setup status.
#[must_use]
pub fn status_only(_f: &Filters) -> Vec<Fetch> {
    vec![status_fetch()]
}

/// The kit's setting that keeps the day the recovery key was confirmed as stored, and the
/// identity's public key: `<YYYY-MM-DD> <public key>`. The one remembered tick of the checklist:
/// nothing outside this person can tell where they keep the key.
pub const RECOVERY_KEPT_KEY: &str = "setup-recovery-kept";

/// The day the person confirmed they keep the recovery key, if they did.
#[must_use]
pub fn recovery_kept(s: &AzCtl) -> Option<String> {
    let mut kit = s.kit.clone();
    let value = kit
        .downcast_ref::<azul_appkit::ui::Kit>()
        .and_then(|k| k.settings.get(RECOVERY_KEPT_KEY).map(str::to_string))?;
    value.split_whitespace().next().map(str::to_string)
}

/// The recovery step closed with "I stored it" ticked: the day is kept for the checklist.
pub fn recovery_closed(s: &AzCtl, info: &mut CallbackInfo, public_key: &str) {
    let day = crate::format::utc_date(crate::format::now());
    azul_appkit::ui::set_value(&s.kit, info, RECOVERY_KEPT_KEY, &format!("{day} {public_key}"));
}

// ==== the lines read from the setup status ====

/// A line whose state the setup status alone says: its name `azctl-setup-step-<id>`, the screen
/// `id`, required.
fn status_step(id: &'static str, status: fn(&AzCtl) -> StepStatus) -> SetupStep {
    SetupStep {
        id,
        title: step_title(id),
        help: step_help(id),
        required: true,
        opens: Opens::Screen(id),
        fetches: no_fetches,
        status,
    }
}

fn control_line(s: &AzCtl) -> StepStatus {
    control_status(status_doc(s))
}

fn tables_line(s: &AzCtl) -> StepStatus {
    tables_status(status_doc(s))
}

fn store_line(s: &AzCtl) -> StepStatus {
    store_status(status_doc(s), recovery_kept(s).as_deref())
}

/// The control database: done once it answers and azctl has a token for it.
#[must_use]
pub fn control_status(d: Option<&azctl::api::SetupDoc>) -> StepStatus {
    let Some(d) = d else { return StepStatus::unknown("") };
    let c = &d.control;
    match (&c.url, c.token, c.reachable) {
        (None, _, _) => StepStatus::to_do(t("azctl-setup-control-none")),
        (Some(_), false, _) => StepStatus::to_do(t("azctl-setup-control-no-token")),
        (Some(_), true, Some(true)) => StepStatus::done(t("azctl-setup-control-done")),
        (Some(_), true, _) => StepStatus::to_do(t_args(
            "azctl-setup-control-unreachable",
            &[("why", Arg::from(crate::model::without_commands(c.problem.as_deref().unwrap_or_default())))],
        )),
    }
}

/// The tables: they wait for a database that answers; done when none is missing.
#[must_use]
pub fn tables_status(d: Option<&azctl::api::SetupDoc>) -> StepStatus {
    let Some(d) = d else { return StepStatus::unknown("") };
    match (d.control.reachable, d.control.tables) {
        (Some(true), Some(true)) => StepStatus::done(t("azctl-setup-tables-done")),
        (Some(true), _) => StepStatus::to_do(t("azctl-setup-tables-todo")),
        _ => StepStatus::waits(t("azctl-setup-waits-control")),
    }
}

/// The secrets store: there, opened by a key on this computer, encrypted to it, and its
/// recovery key kept somewhere safe (`kept`: the day the person said so).
#[must_use]
pub fn store_status(d: Option<&azctl::api::SetupDoc>, kept: Option<&str>) -> StepStatus {
    let Some(d) = d else { return StepStatus::unknown("") };
    let st = &d.secrets;
    if st.repo.is_none() {
        return StepStatus::to_do(t("azctl-setup-store-none"));
    }
    if let Some(why) = &st.problem {
        return StepStatus::to_do(t_args(
            "azctl-setup-store-problem",
            &[("why", Arg::from(crate::model::without_commands(why)))],
        ));
    }
    if !st.identity || st.recipients == 0 {
        return StepStatus::to_do(t("azctl-setup-store-no-key"));
    }
    // the local environment's store opens with its own test identity: no recovery key to keep
    if sets_itself_up(&d.env) {
        return StepStatus::done(t("azctl-setup-store-done-local"));
    }
    match kept {
        Some(day) => StepStatus::done(t_args("azctl-setup-store-done", &[("day", Arg::from(day))])),
        None => StepStatus::to_do(t("azctl-setup-store-recovery")),
    }
}

// ==== stand-ins for the screens not built yet ====

fn no_fetches(_f: &Filters) -> Vec<Fetch> {
    Vec::new()
}

fn no_act(_app: &RefAny, _s: &mut AzCtl, _info: &mut CallbackInfo, _a: &SetupAct) {}

/// Every screen shows unless it says otherwise.
#[must_use]
pub fn always(_s: &AzCtl) -> bool {
    true
}

fn being_built(col: &mut Dom, _s: &AzCtl, _app: &RefAny) {
    col.add_child(card_help(
        "azctl-setup-being-built",
        "azctl-setup-being-built-tip",
        Vec::new(),
        quiet(tr("azctl-setup-being-built-text")),
    ));
}

fn not_built(_s: &AzCtl) -> StepStatus {
    StepStatus::unknown(t("azctl-setup-step-not-built"))
}

/// The screen `id` while it is not built: a card that says so.
#[must_use]
pub fn later(id: &'static str) -> SetupScreen {
    SetupScreen { id, shown: always, fetches: no_fetches, view: being_built, act: no_act, actions: &[] }
}

/// The checklist's line for the screen `id` while it is not built: its name and tooltip are
/// `azctl-setup-step-<id>` and `azctl-setup-step-<id>-tip`, its state not known.
#[must_use]
pub fn later_step(id: &'static str, required: bool) -> SetupStep {
    SetupStep {
        id,
        title: step_title(id),
        help: step_help(id),
        required,
        opens: Opens::Screen(id),
        fetches: no_fetches,
        status: not_built,
    }
}

/// A line's name: `azctl-setup-step-<id>` (the resources hold one for every id of [`steps`]).
#[must_use]
pub fn step_title(id: &str) -> &'static str {
    match id {
        "control" => "azctl-setup-step-control",
        "tables" => "azctl-setup-step-tables",
        "store" => "azctl-setup-step-store",
        "secrets" => "azctl-setup-step-secrets",
        "encryption" => "azctl-setup-step-encryption",
        "map-key" => "azctl-setup-step-map-key",
        "release-keys" => "azctl-setup-step-release-keys",
        "hardware" => "azctl-setup-step-hardware",
        "alerts" => "azctl-setup-step-alerts",
        "boot-media" => "azctl-setup-step-boot-media",
        "certificates" => "azctl-setup-step-certificates",
        "cloud" => "azctl-setup-step-cloud",
        "backups" => "azctl-setup-step-backups",
        "restore-drill" => "azctl-setup-step-restore-drill",
        "dns" => "azctl-setup-step-dns",
        "payments" => "azctl-setup-step-payments",
        "vouchers" => "azctl-setup-step-vouchers",
        "providers" => "azctl-setup-step-providers",
        _ => "azctl-setup-step-unknown",
    }
}

/// A line's tooltip: `azctl-setup-step-<id>-tip`.
#[must_use]
pub fn step_help(id: &str) -> &'static str {
    match id {
        "control" => "azctl-setup-step-control-tip",
        "tables" => "azctl-setup-step-tables-tip",
        "store" => "azctl-setup-step-store-tip",
        "secrets" => "azctl-setup-step-secrets-tip",
        "encryption" => "azctl-setup-step-encryption-tip",
        "map-key" => "azctl-setup-step-map-key-tip",
        "release-keys" => "azctl-setup-step-release-keys-tip",
        "hardware" => "azctl-setup-step-hardware-tip",
        "alerts" => "azctl-setup-step-alerts-tip",
        "boot-media" => "azctl-setup-step-boot-media-tip",
        "certificates" => "azctl-setup-step-certificates-tip",
        "cloud" => "azctl-setup-step-cloud-tip",
        "backups" => "azctl-setup-step-backups-tip",
        "restore-drill" => "azctl-setup-step-restore-drill-tip",
        "dns" => "azctl-setup-step-dns-tip",
        "payments" => "azctl-setup-step-payments-tip",
        "vouchers" => "azctl-setup-step-vouchers-tip",
        "providers" => "azctl-setup-step-providers-tip",
        _ => "azctl-setup-step-unknown-tip",
    }
}

// ==== the lines done on other pages ====

/// The slot of the `map show` document the map lines and the map-key screen read (the Servers
/// page reads the map through its editor, crate::mapedit, not this slot).
pub const MAP_KEY: &str = "map-show";

fn images_fetch(_f: &Filters) -> Vec<Fetch> {
    vec![Fetch::new("images", &["image", "list"])]
}

fn map_fetch(_f: &Filters) -> Vec<Fetch> {
    vec![Fetch::new(MAP_KEY, &["map", "show"])]
}

fn prices_fetch(_f: &Filters) -> Vec<Fetch> {
    vec![Fetch::new(crate::prices::SHOW_KEY, &["prices", "show"])]
}

fn image_status(s: &AzCtl) -> StepStatus {
    match s.doc("images").map(|d| &d.body) {
        Some(Body::Images(d)) if d.images.iter().any(|i| i.state == "active") => {
            StepStatus::done(t("azctl-setup-image-done"))
        }
        Some(Body::Images(_)) => StepStatus::to_do(t("azctl-setup-image-todo")),
        _ => StepStatus::unknown(""),
    }
}

/// The system image the servers install: one is active.
fn image_step() -> SetupStep {
    SetupStep {
        id: "image",
        title: "azctl-setup-step-image",
        help: "azctl-setup-step-image-tip",
        required: true,
        opens: Opens::Page(Page::Images, crate::pages::place::IMAGES_IMAGES),
        fetches: images_fetch,
        status: image_status,
    }
}

/// The servers the map knows (published or in the draft), the disks in use, and whether a map
/// is published.
fn map_counts(s: &AzCtl) -> Option<(usize, usize, bool)> {
    let d = crate::servers::map_doc_at(s, MAP_KEY)?;
    let servers = d.published.as_ref().map_or(0, |m| m.servers.len()).max(d.servers.len());
    let in_use = d
        .published
        .as_ref()
        .map_or(0, |m| m.disks.iter().filter(|k| k.state == "in").count());
    Some((servers, in_use, d.published.is_some()))
}

fn first_server_status(s: &AzCtl) -> StepStatus {
    match map_counts(s) {
        Some((n, _, _)) if n > 0 => StepStatus::done(t_args("azctl-setup-servers-done", &[("n", Arg::from(n))])),
        Some(_) => StepStatus::to_do(t("azctl-setup-servers-todo")),
        None => StepStatus::unknown(""),
    }
}

fn first_server_step() -> SetupStep {
    SetupStep {
        id: "first-server",
        title: "azctl-setup-step-first-server",
        help: "azctl-setup-step-first-server-tip",
        required: true,
        opens: Opens::Page(Page::Servers, crate::pages::place::SERVERS_ADD),
        fetches: map_fetch,
        status: first_server_status,
    }
}

fn disk_tests_status(s: &AzCtl) -> StepStatus {
    match map_counts(s) {
        Some((0, _, _)) => StepStatus::waits(t("azctl-setup-waits-server")),
        Some((_, n, _)) if n > 0 => StepStatus::done(t_args("azctl-setup-disks-done", &[("n", Arg::from(n))])),
        Some(_) => StepStatus::to_do(t("azctl-setup-disks-todo")),
        None => StepStatus::unknown(""),
    }
}

fn disk_tests_step() -> SetupStep {
    SetupStep {
        id: "disk-tests",
        title: "azctl-setup-step-disk-tests",
        help: "azctl-setup-step-disk-tests-tip",
        required: true,
        opens: Opens::Page(Page::Servers, crate::pages::place::SERVERS_DISKS),
        fetches: map_fetch,
        status: disk_tests_status,
    }
}

fn map_status(s: &AzCtl) -> StepStatus {
    match map_counts(s) {
        Some((_, _, true)) => StepStatus::done(t("azctl-setup-map-done")),
        Some((0, _, false)) => StepStatus::waits(t("azctl-setup-waits-server")),
        Some(_) => StepStatus::to_do(t("azctl-setup-map-todo")),
        None => StepStatus::unknown(""),
    }
}

fn map_step() -> SetupStep {
    SetupStep {
        id: "map",
        title: "azctl-setup-step-map",
        help: "azctl-setup-step-map-tip",
        required: true,
        opens: Opens::Page(Page::Servers, crate::pages::place::SERVERS_MAP),
        fetches: map_fetch,
        status: map_status,
    }
}

fn prices_status(s: &AzCtl) -> StepStatus {
    match s.doc(crate::prices::SHOW_KEY).map(|d| &d.body) {
        Some(Body::Prices(b)) => match b.as_ref() {
            crate::prices::PricesBody::Show(d) if d.active.is_some() => StepStatus::done(t("azctl-setup-prices-done")),
            crate::prices::PricesBody::Show(_) => StepStatus::to_do(t("azctl-setup-prices-todo")),
            _ => StepStatus::unknown(""),
        },
        _ => StepStatus::unknown(""),
    }
}

fn prices_step() -> SetupStep {
    SetupStep {
        id: "prices",
        title: "azctl-setup-step-prices",
        help: "azctl-setup-step-prices-tip",
        required: true,
        opens: Opens::Page(Page::Prices, crate::pages::place::PRICES_LADDER),
        fetches: prices_fetch,
        status: prices_status,
    }
}

// ==== the page ====

/// What the checklist fetches: the setup status, and every line's sources, each once.
#[must_use]
pub fn checklist_fetches(f: &Filters) -> Vec<Fetch> {
    let mut v = vec![status_fetch()];
    for x in steps().iter().flat_map(|st| (st.fetches)(f)) {
        if !v.iter().any(|y| y.key == x.key) {
            v.push(x);
        }
    }
    v
}

/// What the Setup page fetches: the checklist's, or the screen's own beside the setup status.
#[must_use]
pub fn fetches(f: &Filters) -> Vec<Fetch> {
    let i = f.section(Page::Setup);
    if i == 0 {
        return checklist_fetches(f);
    }
    let mut v = vec![status_fetch()];
    for x in screens().get(i - 1).map(|sc| (sc.fetches)(f)).unwrap_or_default() {
        if !v.iter().any(|y| y.key == x.key) {
            v.push(x);
        }
    }
    v
}

/// The Setup page: the checklist, or a screen.
#[must_use]
pub fn view(s: &AzCtl, app: &RefAny) -> Dom {
    let mut col = vcol("min-width: 0px;", Vec::new()).with_id(ids::id("setup-page"));
    let i = s.filters.section(Page::Setup);
    if i == 0 {
        checklist(&mut col, s, app);
    } else if let Some(sc) = screens().get(i - 1) {
        if let Some(f) = s.slots.get(STATUS_KEY).and_then(|slot| slot.error.as_ref()) {
            col.add_child(crate::ui::error_banner(s, app, "azctl-setup-status-slot", "azctl-setup-status-slot", f));
        }
        (sc.view)(&mut col, s, app);
    }
    col
}

/// Whether the sub-page `index` is listed (the checklist always is).
#[must_use]
pub fn section_shown(s: &AzCtl, index: usize) -> bool {
    let local = sets_itself_up(s.env_or_dev());
    index == 0
        || screens()
            .get(index - 1)
            .is_none_or(|sc| (sc.shown)(s) && (!local || LOCAL_STEPS.contains(&sc.id)))
}

/// A step's state as a badge: ✔ done, ✘ to do, – not needed or later.
fn state_badge(state: StepState) -> Dom {
    match state {
        StepState::Done => badge(tr("azctl-setup-state-done"), Tone::Ok),
        StepState::ToDo => badge(tr("azctl-setup-state-todo"), Tone::Bad),
        StepState::NotNeeded => badge(tr("azctl-setup-state-not-needed"), Tone::Muted),
        StepState::Waits => badge(tr("azctl-setup-state-waits"), Tone::Muted),
        StepState::Unknown => badge(tr("azctl-setup-state-unknown"), Tone::Muted),
    }
}

/// How many of the required steps are done, of how many.
#[must_use]
pub fn progress(steps: &[SetupStep], states: &[StepStatus]) -> (usize, usize) {
    let required = steps.iter().filter(|x| x.required).count();
    let done = steps
        .iter()
        .zip(states)
        .filter(|(x, st)| x.required && st.state == StepState::Done)
        .count();
    (done, required)
}

/// The state of every line, in order; a line whose screen is not listed (its provider is not
/// configured) is not needed.
#[must_use]
pub fn states(s: &AzCtl, steps: &[SetupStep]) -> Vec<StepStatus> {
    steps
        .iter()
        .map(|st| match st.opens {
            Opens::Screen(id) if !section_of(id).is_some_and(|i| section_shown(s, i)) => {
                StepStatus::not_needed(t("azctl-setup-provider-unused"))
            }
            _ => (st.status)(s),
        })
        .collect()
}

/// The sidebar's count: the required lines that need the operator; none on the local test
/// environment and before the status was read.
#[must_use]
pub fn nav_count(s: &AzCtl) -> Option<(String, bool)> {
    let env = s.env_or_dev();
    // the local environment sets itself up when it starts: nothing to count while it rests
    if status_doc(s).is_none() || (sets_itself_up(env) && !s.light().state.runs()) {
        return None;
    }
    let steps = steps_of(env);
    let open = states(s, &steps)
        .iter()
        .zip(&steps)
        .filter(|(st, x)| x.required && st.state == StepState::ToDo)
        .count();
    (open > 0).then(|| (open.to_string(), false))
}

/// The checklist: each step's state, why, whether customers need it first, and the button to the
/// screen it is done on.
pub fn checklist(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let env = s.env_or_dev().to_string();
    let steps = steps_of(&env);
    let states = states(s, &steps);
    let (done, required) = progress(&steps, &states);
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(quiet(if sets_itself_up(&env) {
        t("azctl-setup-intro-local")
    } else {
        t_args("azctl-setup-intro", &[("env", Arg::from(env.as_str()))])
    }));
    if let Some(f) = s.slots.get(STATUS_KEY).and_then(|slot| slot.error.as_ref()) {
        body.add_child(crate::ui::error_banner(s, app, "azctl-setup-status-slot", "azctl-setup-status-slot", f));
    }
    #[allow(clippy::cast_precision_loss)] // a share for a meter
    let share = if required == 0 { 0.0 } else { done as f64 / required as f64 };
    let words = t_args(
        "azctl-setup-progress",
        &[("done", Arg::from(done)), ("total", Arg::from(required))],
    );
    body.add_child(text(words.clone()));
    body.add_child(meter(share, &[], if done == required { Tone::Ok } else { Tone::Warn }, &words));
    let rows = steps
        .iter()
        .zip(states)
        .map(|(st, status)| Row {
            label: format!("{} {:?}", st.id, status.state),
            cells: vec![
                state_badge(status.state),
                vcol(
                    "min-width: 0px;",
                    vec![tip_words(text(t(st.title)), t(st.help)), quiet(status.detail)],
                ),
                if st.required {
                    badge(tr("azctl-setup-required"), Tone::Warn)
                } else {
                    badge(tr("azctl-setup-optional"), Tone::Muted)
                },
                button(
                    "azctl-setup-open",
                    &format!("setup-open-{}", st.id),
                    app,
                    Act::Setup(SetupAct::with("checklist", "open", st.id)),
                ),
            ],
            pick: None,
            picked: false,
            values: Vec::new(),
            menu: Vec::new(),
        })
        .collect();
    body.add_child(table(
        "setup-steps",
        &[("", 14.0), ("azctl-setup-col-step", 56.0), ("", 16.0), ("", 14.0)],
        rows,
        app,
    ));
    col.add_child(card_help(
        "azctl-setup-checklist",
        "azctl-setup-checklist-tip",
        vec![button(
            "azctl-setup-check-again",
            "setup-check-again",
            app,
            Act::Setup(SetupAct::new("checklist", "again")),
        )],
        body,
    ));
}

/// Settings > Setup: the same checklist, with the way to the Setup page's screens.
pub fn settings_page(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(crate::ui::form_row(vec![button(
        "azctl-setup-go",
        "settings-setup-go",
        app,
        Act::Section(Page::Setup, crate::pages::place::SETUP_CHECKLIST),
    )]));
    checklist(col, s, app);
}

/// A screen's sub-page index in [`SECTIONS`].
#[must_use]
pub fn section_of(id: &str) -> Option<usize> {
    SECTIONS.iter().position(|x| x.name == id)
}

/// Shows the screen `id` of this page.
pub fn open_screen(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, id: &str) {
    if let Some(i) = section_of(id) {
        s.filters.set_section(Page::Setup, i);
        println!("AZCTL_SECTION setup {id}");
        crate::show_page(app, s, info, Page::Setup);
    }
}

/// A button of the Setup page (or of Settings > Setup's checklist): the checklist's own, or a
/// screen's.
pub fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: SetupAct) {
    if a.screen == "checklist" {
        match a.action {
            "open" => match steps().iter().find(|st| st.id == a.arg).map(|st| st.opens) {
                Some(Opens::Screen(id)) => open_screen(app, s, info, id),
                Some(Opens::Page(p, i)) => {
                    s.filters.set_section(p, i);
                    crate::show_page(app, s, info, p);
                }
                None => {}
            },
            "again" => {
                let page = s.page;
                crate::fetch_page(app, s, info, page, true);
            }
            _ => {}
        }
        return;
    }
    if let Some(sc) = screens().into_iter().find(|x| x.id == a.screen) {
        (sc.act)(app, s, info, &a);
    }
}

// ==== the changes a screen runs ====

/// The change `label` of any screen.
#[must_use]
pub fn action(label: &str) -> Option<SetupAction> {
    screens().iter().flat_map(|sc| sc.actions.iter()).find(|a| a.label == label).copied()
}

/// The change `label` in words (`label` itself when no screen names it).
#[must_use]
pub fn action_words(label: &str) -> String {
    match action(label) {
        Some(a) => t(a.words),
        None => label.to_string(),
    }
}

/// Whether the change `label` waits on a service far away (its progress shows).
#[must_use]
pub fn long_running(label: &str) -> bool {
    action(label).is_some_and(|a| a.long)
}

/// The variables the run of `label` gets from `forms`: its secret field's text as
/// [`azctl::api::SECRET_VAR`], when it has one and it is not empty.
#[must_use]
pub fn vars_for(forms: &SetupForms, label: &str) -> Vec<(String, String)> {
    let Some(field) = action(label).and_then(|a| a.secret) else {
        return Vec::new();
    };
    let value = forms.get(field).trim();
    if value.is_empty() {
        return Vec::new();
    }
    vec![(azctl::api::SECRET_VAR.to_string(), value.to_string())]
}

/// [`vars_for`] of the app's fields: what the plan and the run of `label` get.
#[must_use]
pub fn vars_of(s: &AzCtl, label: &str) -> Vec<(String, String)> {
    vars_for(&s.setup.forms, label)
}

/// The run of `label` took its secret: the field is emptied, AzCtl keeps no copy.
pub fn forget_secret(s: &mut AzCtl, label: &str) {
    if let Some(field) = action(label).and_then(|a| a.secret) {
        s.setup.forms.clear(field);
    }
}

/// Fetches `f` for the Setup page (a running fetch of its slot is left alone).
pub fn fetch(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, f: Fetch) {
    crate::fetch(app, s, info, f, Page::Setup, false);
}

/// Plans the change `label` with `args`: its plan opens the confirm, Confirm runs it.
pub fn plan(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, label: &'static str, args: Vec<String>) {
    crate::plan(app, s, info, Ok(ActionRequest { kind: ActionKind::Setup(label), args }));
}

/// Runs the change `label` at once (it costs nothing and deletes nothing): its outcome on the
/// page, the page fetched again after it. Its secret goes to the run and is forgotten here.
pub fn submit(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, label: &'static str, args: Vec<String>) {
    let spec = crate::JobSpec {
        purpose: crate::Purpose::Submit { label: label.to_string() },
        args,
        page: s.page,
        label: label.to_string(),
        long: long_running(label),
        with_env: true,
        stdin: None,
        vars: vars_of(s, label),
    };
    // not started (the same thing runs): the field keeps its text
    if crate::start_job(app, s, info, spec).is_some() {
        forget_secret(s, label);
    }
}

/// The words of `call` as a change's arguments: without the plan's or the run's switch, which
/// the plan and the run add themselves.
#[must_use]
pub fn change_args(call: &calls::SetupCall) -> Vec<String> {
    let mut args = call.args();
    if args.last().is_some_and(|a| a == "--dry-run" || a == "--yes") {
        args.pop();
    }
    args
}

/// Plans the typed call `call` (a change with a plan): its plan in the confirm, its run after
/// Confirm.
pub fn plan_call(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, call: &calls::SetupCall) {
    plan(app, s, info, call.command(), change_args(call));
}

/// Runs the typed call `call` at once (a change without a plan).
pub fn submit_call(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, call: &calls::SetupCall) {
    submit(app, s, info, call.command(), call.args());
}

/// A form that does not check out: why, on the page.
pub fn refuse(s: &mut AzCtl, why: &str) {
    let page = s.page;
    crate::form_error(s, page, why);
}

// ==== the screens' fields ====

/// A setup field's text input and the app.
pub struct FieldRef {
    pub app: RefAny,
    /// The field, `<screen>.<field>`.
    pub key: String,
}

/// A keystroke in a setup field: the app keeps the text (the field keeps its own; no rebuild).
pub extern "C" fn on_setup_field(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    let Some((mut app, key)) = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.key.clone())) else {
        return keep;
    };
    let text = state.get_text().as_str().to_string();
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.setup.forms.set(&key, &text);
    }
    keep
}

fn input(s: &AzCtl, app: &RefAny, key: &str, label: &str, placeholder: &str, width: f32, kind: TextInputKind) -> Dom {
    let shown = s.setup.forms.get(key);
    crate::ui::div(look::FIELD)
        .with_child(para(tr(label), look::FIELD_LABEL))
        .with_child(
            TextInput::create()
                .with_text(shown)
                .with_kind(kind)
                .with_placeholder(t_label(placeholder))
                .with_accessibility_name(t_label(label))
                .with_on_text_input(
                    RefAny::new(FieldRef { app: app.clone(), key: key.to_string() }),
                    on_setup_field as TextInputOnTextInputCallbackType,
                )
                .dom()
                .with_id(ids::id(&format!("setup-{}", key.replace('.', "-"))))
                .with_css(format!("width: {width}px;")),
        )
}

/// A field of a screen: its label (a key of the resources) over its text input, `width` px wide.
#[must_use]
pub fn field(s: &AzCtl, app: &RefAny, key: &str, label: &str, placeholder: &str, width: f32) -> Dom {
    input(s, app, key, label, placeholder, width, TextInputKind::Text)
}

/// A field for a secret: its characters show as dots, it cannot be copied out, and nothing
/// stored is ever drawn into it.
#[must_use]
pub fn secret_field(s: &AzCtl, app: &RefAny, key: &str, label: &str, width: f32) -> Dom {
    input(s, app, key, label, "", width, TextInputKind::Password)
}

/// A setup field's DropDown and the values it offers.
pub struct PickRef {
    pub app: RefAny,
    pub key: String,
    pub values: Vec<String>,
}

/// A setup DropDown picked its choice `index`: the field takes that choice's value.
pub extern "C" fn on_setup_pick(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, key, value)) = data
        .downcast_ref::<PickRef>()
        .map(|r| (r.app.clone(), r.key.clone(), r.values.get(index).cloned()))
    else {
        return Update::DoNothing;
    };
    if let (Some(value), Some(mut s)) = (value, app.downcast_mut::<AzCtl>()) {
        s.setup.forms.set(&key, &value);
    }
    Update::RefreshDom
}

/// A field whose value is picked from `choices` (the value, the words shown); the field's value
/// is the picked one, else the first.
#[must_use]
pub fn pick(s: &AzCtl, app: &RefAny, key: &str, label: &str, choices: &[(String, String)], width: f32) -> Dom {
    let current = s.setup.forms.get(key);
    let selected = choices.iter().position(|(v, _)| v == current).unwrap_or(0);
    let words: Vec<AzString> = choices.iter().map(|(_, w)| AzString::from(w.as_str())).collect();
    crate::ui::div(look::FIELD)
        .with_child(para(tr(label), look::FIELD_LABEL))
        .with_child(
            DropDown::create(StringVec::from_vec(words))
                .with_selected(selected)
                .with_accessibility_name(t_label(label))
                .with_on_choice_change(
                    RefAny::new(PickRef {
                        app: app.clone(),
                        key: key.to_string(),
                        values: choices.iter().map(|(v, _)| v.clone()).collect(),
                    }),
                    on_setup_pick as DropDownOnChoiceChangeCallbackType,
                )
                .dom()
                .with_id(ids::id(&format!("setup-{}", key.replace('.', "-"))))
                .with_css(format!("width: {width}px;")),
        )
}

/// The value a pick field holds: what was picked, else the first choice (what it shows).
#[must_use]
pub fn picked<'a>(s: &'a AzCtl, key: &str, choices: &'a [(String, String)]) -> &'a str {
    let current = s.setup.forms.get(key);
    if choices.iter().any(|(v, _)| v == current) {
        current
    } else {
        choices.first().map_or("", |(v, _)| v.as_str())
    }
}

/// The app and the field a file dialog fills.
pub struct BrowseRef {
    pub app: RefAny,
    pub key: String,
}

/// Opens the system's dialog to pick a file for the field `key`.
pub fn browse(app: &RefAny, key: &str) {
    let data = RefAny::new(BrowseRef { app: app.clone(), key: key.to_string() });
    let title = crate::l10n::label("azctl-setup-browse-title");
    let _request = FileDialog::open_file(title, OptionString::None, OptionFileTypeList::None, data, on_browsed);
}

/// The dialog's answer: the path picked goes into the field (a cancel changes nothing).
extern "C" fn on_browsed(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let picked = FileOpenResult::downcast(result)
        .into_option()
        .and_then(|r| r.path.into_option());
    let Some(path) = picked else {
        return Update::DoNothing;
    };
    let Some((mut app, key)) = data.downcast_ref::<BrowseRef>().map(|r| (r.app.clone(), r.key.clone())) else {
        return Update::DoNothing;
    };
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.setup.forms.set(&key, path.inner.as_str());
    }
    Update::RefreshDom
}

// ==== a secret's editor (Passwords and keys, Alerts) ====

/// The field an open secret editor's new value is typed into (one editor is open at a time).
pub const SECRET_VALUE: &str = "secret.value";

/// What a secret's value must look like before it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// Any text that is not empty.
    Text,
    /// An address that starts with `https://`.
    Https,
}

/// One secret a screen offers: stored, never shown back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretField {
    /// Its name in the secrets store (`file.key`).
    pub key: &'static str,
    /// Its name on screen (a key of the resources).
    pub label: &'static str,
    /// What it is and where to find it, a full sentence (a key of the resources).
    pub tip: &'static str,
    /// It is a password or token: typed into a field that shows dots.
    pub hidden: bool,
    /// Needed for its screen's line to be done.
    pub required: bool,
    pub shape: Shape,
}

/// A secret of a screen's list.
#[must_use]
pub const fn secret(key: &'static str, label: &'static str, tip: &'static str, hidden: bool, required: bool, shape: Shape) -> SecretField {
    SecretField { key, label, tip, hidden, required, shape }
}

/// Why `value` cannot be stored as `x`; none when it can.
#[must_use]
pub fn refusal(x: &SecretField, value: &str) -> Option<String> {
    let v = value.trim();
    if v.is_empty() {
        return Some(t_args("azctl-form-missing", &[("what", Arg::from(t(x.label)))]));
    }
    match x.shape {
        Shape::Https if !(v.starts_with("https://") && v.len() > "https://".len()) => {
            Some(t_args("azctl-setup-secret-not-https", &[("what", Arg::from(t(x.label)))]))
        }
        _ => None,
    }
}

/// The badge of a secret: stored, or not set.
#[must_use]
pub fn stored_badge(set: bool) -> Dom {
    if set {
        badge(tr("azctl-setup-stored"), Tone::Ok)
    } else {
        badge(tr("azctl-setup-not-set"), Tone::Warn)
    }
}

/// A step's state as a note in its tone.
#[must_use]
pub fn state_note(st: &StepStatus) -> Dom {
    let tone = match st.state {
        StepState::Done => Tone::Ok,
        StepState::ToDo => Tone::Bad,
        StepState::NotNeeded | StepState::Waits | StepState::Unknown => Tone::Muted,
    };
    note(st.detail.clone(), tone)
}

/// A secret's row of `screen`'s list: its name with its tooltip, stored or not, and Change (or
/// Enter); while its editor is open, the field for the new value with Save and Cancel.
#[must_use]
pub fn secret_row(s: &AzCtl, app: &RefAny, screen: &'static str, x: &SecretField) -> Row {
    let set = secret_set(s, x.key) == Some(true);
    let editing = s.setup.open.as_deref() == Some(&format!("{screen}.{}", x.key)[..]);
    let mut cells = vec![tip_words(text(t(x.label)), t(x.tip)), stored_badge(set)];
    if editing {
        let input = if x.hidden {
            secret_field(s, app, SECRET_VALUE, x.label, 260.0)
        } else {
            field(s, app, SECRET_VALUE, x.label, "", 260.0)
        };
        cells.push(crate::ui::form_row(vec![
            input,
            screen_primary("azctl-setup-secret-save", "setup-secret-save", app, SetupAct::with(screen, "save", x.key)),
            screen_button("azctl-setup-secret-cancel", "setup-secret-cancel", app, SetupAct::new(screen, "cancel")),
        ]));
    } else {
        let label = if set { "azctl-setup-secret-change" } else { "azctl-setup-secret-enter" };
        cells.push(screen_button(
            label,
            &format!("setup-secret-edit-{}", x.key.replace(['.', '_'], "-")),
            app,
            SetupAct::with(screen, "edit", x.key),
        ));
    }
    Row {
        label: format!("{} {}", x.key, if set { "set" } else { "unset" }),
        cells,
        pick: None,
        picked: false,
        values: Vec::new(),
        menu: Vec::new(),
    }
}

/// The secret editor's buttons of `screen` (Change, Cancel, Save; `find` knows its secrets):
/// whether `a` was one of them. Save checks the value, stores it through the library and closes
/// the editor; the value goes to the run as its secret and is forgotten here.
pub fn secret_act(
    app: &RefAny,
    s: &mut AzCtl,
    info: &mut CallbackInfo,
    screen: &'static str,
    a: &SetupAct,
    find: fn(&str) -> Option<SecretField>,
) -> bool {
    match a.action {
        "edit" => {
            s.setup.forms.clear(SECRET_VALUE);
            s.setup.open = Some(format!("{screen}.{}", a.arg));
        }
        "cancel" => {
            s.setup.forms.clear(SECRET_VALUE);
            s.setup.open = None;
        }
        "save" => {
            let Some(x) = find(&a.arg) else { return true };
            if let Some(why) = refusal(&x, s.setup.forms.get(SECRET_VALUE)) {
                refuse(s, &why);
                return true;
            }
            s.setup.open = None;
            submit_call(app, s, info, &calls::SetupCall::SecretSet { key: x.key.to_string() });
        }
        _ => return false,
    }
    true
}

/// A button of a setup screen.
#[must_use]
pub fn screen_button(label: &str, id_stem: &str, app: &RefAny, a: SetupAct) -> Dom {
    button(label, id_stem, app, Act::Setup(a))
}

/// The screen's main button.
#[must_use]
pub fn screen_primary(label: &str, id_stem: &str, app: &RefAny, a: SetupAct) -> Dom {
    crate::ui::primary(label, id_stem, app, Act::Setup(a))
}

#[cfg(test)]
#[path = "tests/setup_tests.rs"]
mod tests;
