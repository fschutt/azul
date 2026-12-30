//! The go-live screens of the Setup page: what a new environment needs around its servers before
//! customers pay, each a sub-page of Setup ([`crate::setup`]) with its line on the checklist: boot
//! media (the system image's ISO and a new server's config disk), certificates, the cloud services
//! (the token server and the watcher, deployed from here), backups of the control database, the
//! restore drill, DNS, payments, vouchers. Every screen is a module of its own (`golive_*`); this
//! one holds what they share: the screens as the Setup page takes them ([`setup_screen`],
//! [`setup_step`]), their reads, the fields, the acts, the calls on the library and their
//! answers, and each screen's status.
//!
//! The calls run as typed calls of the library (`azctl::api::golive_*`) through the runner like
//! every job: a page's reads fill slots, an answer a screen shows lands in a slot of its own
//! (`golive-do-*`), a change that touches a real environment is planned and confirmed first. A
//! secret typed into a form goes to the library as the run's variable, never as an argument, and
//! the form forgets it once the run reported that it was stored.

use std::collections::BTreeMap;
use std::path::Path;

use azctl::api::{DrillStep, Failure as ApiFailure, OldMaster, Worker};
use azul::{
    callbacks::{DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType},
    dialog::{FileDialog, SaveTargetResult},
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{DropDown, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};

use crate::{
    actions::{ActionKind, ActionRequest},
    ids,
    jobs::Taken,
    l10n::{t, t_args, t_label, tr, Arg},
    look,
    model::{Body, Document},
    pages::{Fetch, Page},
    setup::{Opens, SetupAct, SetupScreen, SetupStep},
    ui::{div, para},
    Act, AzCtl, JobSpec, Purpose,
};

// ==== the screens ====

/// A go-live screen of the Setup page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Screen {
    Boot,
    Certs,
    Cloud,
    Backups,
    Drill,
    Dns,
    Payments,
    Vouchers,
}

impl Screen {
    /// Every screen, in the Setup page's order.
    pub const ALL: [Screen; 8] = [
        Screen::Boot,
        Screen::Certs,
        Screen::Cloud,
        Screen::Backups,
        Screen::Drill,
        Screen::Dns,
        Screen::Payments,
        Screen::Vouchers,
    ];

    /// Its id: its sub-page's name on the Setup page and its checklist line's.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Screen::Boot => "boot-media",
            Screen::Certs => "certificates",
            Screen::Cloud => "cloud",
            Screen::Backups => "backups",
            Screen::Drill => "restore-drill",
            Screen::Dns => "dns",
            Screen::Payments => "payments",
            Screen::Vouchers => "vouchers",
        }
    }

    /// The screen of the id `id`.
    #[must_use]
    pub fn of_id(id: &str) -> Option<Screen> {
        Screen::ALL.into_iter().find(|sc| sc.id() == id)
    }

    /// Where a button of another page opens it: its sub-page of Setup.
    #[must_use]
    pub fn act(self) -> Act {
        Act::Section(Page::Setup, crate::setup::section_of(self.id()).unwrap_or(0))
    }

    /// Its name (a key of the resources), as its error banners name it.
    #[must_use]
    pub fn title(self) -> &'static str {
        match self {
            Screen::Boot => "azctl-golive-section-boot",
            Screen::Certs => "azctl-golive-section-certs",
            Screen::Cloud => "azctl-golive-section-cloud",
            Screen::Backups => "azctl-golive-section-backups",
            Screen::Drill => "azctl-golive-section-drill",
            Screen::Dns => "azctl-golive-section-dns",
            Screen::Payments => "azctl-golive-section-payments",
            Screen::Vouchers => "azctl-golive-section-vouchers",
        }
    }

    /// Needed before customers come (vouchers are not: cash by post is optional).
    #[must_use]
    pub fn required(self) -> bool {
        self != Screen::Vouchers
    }
}

/// The slots the screens read.
pub const BOOT_KEY: &str = "golive-boot";
pub const IMAGES_KEY: &str = "images";
pub const CERT_KEY: &str = "golive-cert";
pub const CERT_CHECK_KEY: &str = "golive-do-cert-check";
pub const WORKERS_KEY: &str = "golive-workers";
pub const DNS_KEY: &str = "golive-dns";
pub const RDNS_KEY: &str = "golive-rdns";
pub const PAYMENTS_KEY: &str = "golive-payments";
pub const BACKUPS_KEY: &str = "golive-backups";
pub const DRILL_KEY: &str = "golive-drill";
pub const VOUCHERS_KEY: &str = "vouchers";
/// The answers a screen shows of a call the operator started.
pub const MEDIA_KEY: &str = "golive-do-media";
pub const CONFIG_DISK_KEY: &str = "golive-do-config-disk";
pub const EXPORT_KEY: &str = "golive-do-export";
pub const BACKUP_DRILL_KEY: &str = "golive-do-backup-drill";

/// The slot of a provider's webhook test.
#[must_use]
pub fn webhook_key(id: &str) -> String {
    format!("golive-do-webhook-{id}")
}

/// `items` as owned words after `golive`.
fn words(items: &[&str]) -> Vec<String> {
    std::iter::once("golive").chain(items.iter().copied()).map(str::to_string).collect()
}

/// The boot media's reads: the servers with their settings here, the images.
#[must_use]
pub fn boot_fetches() -> Vec<Fetch> {
    vec![
        Fetch {
            key: BOOT_KEY.to_string(),
            args: words(&["boot"]),
        },
        Fetch::new(IMAGES_KEY, &["image", "list"]),
    ]
}

/// What screen `sc` reads.
#[must_use]
pub fn screen_fetches(sc: Screen) -> Vec<Fetch> {
    let w = |key: &str, items: &[&str]| Fetch {
        key: key.to_string(),
        args: words(items),
    };
    match sc {
        Screen::Boot => boot_fetches(),
        Screen::Certs => vec![w(CERT_KEY, &["cert-state"])],
        Screen::Cloud => vec![w(WORKERS_KEY, &["workers"])],
        Screen::Dns => vec![w(DNS_KEY, &["dns-sync", "--dry-run"]), w(RDNS_KEY, &["dns-rdns", "--dry-run"])],
        Screen::Payments => vec![w(PAYMENTS_KEY, &["payments"])],
        Screen::Backups => vec![w(BACKUPS_KEY, &["backups"])],
        Screen::Drill => vec![w(DRILL_KEY, &["drill"])],
        Screen::Vouchers => vec![Fetch::new(VOUCHERS_KEY, &["voucher", "list"]), w(PAYMENTS_KEY, &["payments"])],
    }
}

// ==== on the Setup page ====

/// Each screen's reads, cards and status as plain functions: what the Setup page's lists hold
/// (function pointers, so one per screen).
macro_rules! screen_fns {
    ($($name:ident => $sc:expr),* $(,)?) => {
        $(
            mod $name {
                use super::*;

                pub fn fetches(_f: &crate::pages::Filters) -> Vec<Fetch> {
                    screen_fetches($sc)
                }

                pub fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
                    view_screen($sc, col, s, app)
                }

                pub fn status(s: &AzCtl) -> StepStatus {
                    status_of(s, $sc)
                }
            }
        )*
    };
}

screen_fns!(
    boot_fns => Screen::Boot,
    certs_fns => Screen::Certs,
    cloud_fns => Screen::Cloud,
    backups_fns => Screen::Backups,
    drill_fns => Screen::Drill,
    dns_fns => Screen::Dns,
    payments_fns => Screen::Payments,
    vouchers_fns => Screen::Vouchers,
);

/// The reads, cards and status functions of `sc`.
#[allow(clippy::type_complexity)] // three function pointers of the Setup page's lists
fn fns(sc: Screen) -> (fn(&crate::pages::Filters) -> Vec<Fetch>, fn(&mut Dom, &AzCtl, &RefAny), fn(&AzCtl) -> StepStatus) {
    match sc {
        Screen::Boot => (boot_fns::fetches, boot_fns::view, boot_fns::status),
        Screen::Certs => (certs_fns::fetches, certs_fns::view, certs_fns::status),
        Screen::Cloud => (cloud_fns::fetches, cloud_fns::view, cloud_fns::status),
        Screen::Backups => (backups_fns::fetches, backups_fns::view, backups_fns::status),
        Screen::Drill => (drill_fns::fetches, drill_fns::view, drill_fns::status),
        Screen::Dns => (dns_fns::fetches, dns_fns::view, dns_fns::status),
        Screen::Payments => (payments_fns::fetches, payments_fns::view, payments_fns::status),
        Screen::Vouchers => (vouchers_fns::fetches, vouchers_fns::view, vouchers_fns::status),
    }
}

/// A go-live screen as the Setup page takes it: listed always, its reads, its cards (its intro and
/// its status first). Its buttons send [`Act::GoLive`], none of the Setup page's own acts.
#[must_use]
pub fn setup_screen(sc: Screen) -> SetupScreen {
    let (fetches, view, _) = fns(sc);
    SetupScreen {
        id: sc.id(),
        shown: crate::setup::always,
        fetches,
        view,
        act: no_setup_act,
        actions: &[],
    }
}

/// The go-live screens' buttons are [`GAct`]s: the Setup page's own acts never reach them.
fn no_setup_act(_app: &RefAny, _s: &mut AzCtl, _info: &mut CallbackInfo, _a: &SetupAct) {}

/// A go-live screen's line on the checklist: its name and tooltip the Setup page's for its id,
/// its reads the screen's, its state [`status_of`].
#[must_use]
pub fn setup_step(sc: Screen) -> SetupStep {
    let mut st = crate::setup::later_step(sc.id(), sc.required());
    st.opens = Opens::Screen(sc.id());
    let (fetches, _, status) = fns(sc);
    st.fetches = fetches;
    st.status = status;
    st
}

// ==== a screen's status, for the Setup checklist ====

pub use crate::setup::{StepState, StepStatus};

/// The status of a screen whose state has not been read yet.
#[must_use]
pub fn unread() -> StepStatus {
    StepStatus::unknown(t("azctl-golive-status-unread"))
}

/// Every screen's status from what the window holds (a screen not shown yet: unread). The Setup
/// checklist shows them with a button to [`Screen::act`].
#[must_use]
pub fn statuses(s: &AzCtl) -> Vec<(Screen, StepStatus)> {
    Screen::ALL.iter().map(|sc| (*sc, status_of(s, *sc))).collect()
}

/// One screen's status from what the window holds.
#[must_use]
pub fn status_of(s: &AzCtl, sc: Screen) -> StepStatus {
    let local = s.env_kind().is_dev();
    match sc {
        Screen::Boot => crate::golive_boot::status(boot_doc(s)),
        Screen::Certs => crate::golive_certs::status(cert_state(s)),
        Screen::Cloud => crate::golive_cloud::status(workers_doc(s)),
        Screen::Dns => crate::golive_dns::status(dns_plan(s, DNS_KEY), local),
        Screen::Payments => crate::golive_payments::status(payments_doc(s), s.is_live()),
        Screen::Backups => crate::golive_backups::status(backups_doc(s), crate::format::now()),
        Screen::Drill => crate::golive_drill::status(drill_doc(s), s.env_or_dev()),
        Screen::Vouchers => crate::golive_vouchers::status(payments_doc(s), vouchers_doc(s)),
    }
}

// ==== the answers in the slots ====

/// The answer in slot `key`, if it is one of the go-live calls'.
#[must_use]
pub fn reply<'a>(s: &'a AzCtl, key: &str) -> Option<&'a Reply> {
    match s.doc(key).map(|d| &d.body) {
        Some(Body::GoLive(r)) => Some(r),
        _ => None,
    }
}

#[must_use]
pub fn boot_doc(s: &AzCtl) -> Option<&azctl::api::BootDoc> {
    match reply(s, BOOT_KEY) {
        Some(Reply::Boot(d)) => Some(d),
        _ => None,
    }
}

#[must_use]
pub fn cert_state(s: &AzCtl) -> Option<&azctl::api::CertState> {
    match reply(s, CERT_KEY) {
        Some(Reply::CertState(d)) => Some(d),
        _ => None,
    }
}

#[must_use]
pub fn workers_doc(s: &AzCtl) -> Option<&azctl::api::WorkersDoc> {
    match reply(s, WORKERS_KEY) {
        Some(Reply::Workers(d)) => Some(d),
        _ => None,
    }
}

#[must_use]
pub fn payments_doc(s: &AzCtl) -> Option<&azctl::api::PaymentsDoc> {
    match reply(s, PAYMENTS_KEY) {
        Some(Reply::Payments(d)) => Some(d),
        _ => None,
    }
}

#[must_use]
pub fn backups_doc(s: &AzCtl) -> Option<&azctl::api::BackupsDoc> {
    match reply(s, BACKUPS_KEY) {
        Some(Reply::Backups(d)) => Some(d),
        _ => None,
    }
}

#[must_use]
pub fn drill_doc(s: &AzCtl) -> Option<&azctl::api::DrillDoc> {
    match reply(s, DRILL_KEY) {
        Some(Reply::Drill(d)) => Some(d),
        _ => None,
    }
}

#[must_use]
pub fn vouchers_doc(s: &AzCtl) -> Option<&crate::model::VouchersDoc> {
    match s.doc(VOUCHERS_KEY).map(|d| &d.body) {
        Some(Body::Vouchers(d)) => Some(d),
        _ => None,
    }
}

/// A DNS plan (the dry run the DNS screen reads): the action document the slot holds.
#[must_use]
pub fn dns_plan<'a>(s: &'a AzCtl, key: &str) -> Option<&'a crate::model::ActionDoc> {
    match s.doc(key).map(|d| &d.body) {
        Some(Body::Action(a)) => Some(a),
        _ => None,
    }
}

// ==== the fields ====

/// The text fields of the screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GField {
    /// Boot media: the image line, its version, the server whose config disk is made.
    ImageLine,
    ImageVersion,
    BootServer,
    /// Certificates: the challenge zone, the token that may write only it (a secret).
    CertZone,
    CertZoneToken,
    /// Cloud services: Cloudflare's token (a secret), account id and zone id.
    CfToken,
    CfAccount,
    CfZone,
    /// A Worker's own address (blank: its default).
    WorkerDomain(Worker),
    /// Payments: a provider's secret (`provider id`, what), Stripe's publishable key.
    PaySecret(&'static str, &'static str),
    PayPublic,
    /// Backups: when the daily export runs, how many days are kept.
    BackupAt,
    BackupKeep,
    /// The restore drill: the server it starts on.
    DrillNode,
    /// Vouchers: months of a tier or a value, the tier, the months, the value, how many.
    VoucherKind,
    VoucherTier,
    VoucherMonths,
    VoucherValue,
    VoucherCount,
    /// Cash by post: the name and the address lines customers post the cash to.
    CashName,
    CashLines,
}

crate::hidden::texts!(
    /// The screens' texts; Debug shows a secret field's text as `<redacted>` (A1-15).
    Texts,
    GField,
    |k| matches!(k, GField::CfToken | GField::CertZoneToken | GField::PaySecret(..))
);

/// What the screens' fields hold, and the choices kept between their steps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    texts: Texts,
    /// The build folder picked for a Worker's deploy (none: this checkout's own).
    pub bundles: BTreeMap<Worker, String>,
}

impl State {
    /// The field's text ("" when untouched).
    #[must_use]
    pub fn get(&self, f: GField) -> &str {
        self.texts.get(&f).map_or("", String::as_str)
    }

    pub fn set(&mut self, f: GField, value: &str) {
        self.texts.insert(f, value.to_string());
    }

    /// Empties the field (a secret, once handed over).
    pub fn clear(&mut self, f: GField) {
        self.texts.remove(&f);
    }
}

/// The app and a field of these screens.
pub struct GFieldRef {
    pub app: RefAny,
    pub field: GField,
}

/// The app, a field and the values its DropDown offers.
pub struct GPickRef {
    pub app: RefAny,
    pub field: GField,
    pub values: Vec<String>,
}

/// A text input of a screen's field: what is typed goes into [`State`].
pub extern "C" fn on_gfield(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    let Some((mut app, field)) = data.downcast_ref::<GFieldRef>().map(|r| (r.app.clone(), r.field)) else {
        return keep;
    };
    let text = state.get_text().as_str().to_string();
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.golive.set(field, &text);
    }
    keep
}

/// A DropDown of a screen picked its choice `index`.
pub extern "C" fn on_gpick(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, field, value)) = data
        .downcast_ref::<GPickRef>()
        .map(|r| (r.app.clone(), r.field, r.values.get(index).cloned()))
    else {
        return Update::DoNothing;
    };
    let Some(value) = value else {
        return Update::DoNothing;
    };
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.golive.set(field, &value);
    }
    Update::RefreshDom
}

/// A field of a screen: its label over its input, `width` px wide (`secret`: typed hidden).
#[must_use]
pub fn field(label: &str, f: GField, s: &AzCtl, app: &RefAny, id_stem: &str, placeholder: &str, width: f32) -> Dom {
    input(label, f, s, app, id_stem, placeholder, width, false)
}

/// A field for a secret: typed hidden, empty again once it was handed to the secrets store.
#[must_use]
pub fn secret_field(label: &str, f: GField, s: &AzCtl, app: &RefAny, id_stem: &str, width: f32) -> Dom {
    input(label, f, s, app, id_stem, "azctl-golive-secret-placeholder", width, true)
}

#[allow(clippy::too_many_arguments)] // the label, the field, the window and the input's looks
fn input(label: &str, f: GField, s: &AzCtl, app: &RefAny, id_stem: &str, placeholder: &str, width: f32, secret: bool) -> Dom {
    let base = if secret { TextInput::create_password() } else { TextInput::create() };
    div(look::FIELD)
        .with_child(para(tr(label), look::FIELD_LABEL))
        .with_child(
            base.with_text(s.golive.get(f))
                .with_placeholder(t_label(placeholder))
                .with_accessibility_name(t_label(label))
                .with_on_text_input(
                    RefAny::new(GFieldRef {
                        app: app.clone(),
                        field: f,
                    }),
                    on_gfield as TextInputOnTextInputCallbackType,
                )
                .dom()
                .with_id(ids::id(id_stem))
                .with_css(format!("width: {width}px;")),
        )
}

/// A field picked from `choices` (the value, the words shown); the field's value picked, else the
/// first choice.
#[must_use]
pub fn pick(label: &str, f: GField, choices: &[(String, String)], s: &AzCtl, app: &RefAny, id_stem: &str, width: f32) -> Dom {
    let current = s.golive.get(f);
    let selected = choices.iter().position(|(v, _)| v == current).unwrap_or(0);
    let shown: Vec<AzString> = choices.iter().map(|(_, w)| AzString::from(w.as_str())).collect();
    div(look::FIELD)
        .with_child(para(tr(label), look::FIELD_LABEL))
        .with_child(
            DropDown::create(StringVec::from_vec(shown))
                .with_selected(selected)
                .with_accessibility_name(t_label(label))
                .with_on_choice_change(
                    RefAny::new(GPickRef {
                        app: app.clone(),
                        field: f,
                        values: choices.iter().map(|(v, _)| v.clone()).collect(),
                    }),
                    on_gpick as DropDownOnChoiceChangeCallbackType,
                )
                .dom()
                .with_id(ids::id(id_stem))
                .with_css(format!("width: {width}px;")),
        )
}

/// The value of a picked field: what was picked, else the first of `choices` (what it shows).
#[must_use]
pub fn picked(s: &AzCtl, f: GField, choices: &[(String, String)]) -> String {
    let v = s.golive.get(f);
    if choices.iter().any(|(c, _)| c == v) {
        v.to_string()
    } else {
        choices.first().map(|(c, _)| c.clone()).unwrap_or_default()
    }
}

// ==== the calls on the library ====

/// A call of the go-live screens on the library. Its words (after `golive`) are what the job
/// markers name and what a plan's confirm runs again with `--yes`; a secret is never one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Boot,
    SaveMedia { slug: String, version: String, artifact: String, dest: String },
    SaveConfigDisk { server: String, dest: String },
    CertState,
    CertCheck { zone: Option<String> },
    CertEnable { dry_run: bool },
    Workers,
    WorkerPush { worker: Worker, dry_run: bool },
    WorkerDeploy { worker: Worker, bundle: Option<String>, dry_run: bool },
    WorkerSetting { worker: Worker, name: String, value: String },
    DnsSync { dry_run: bool },
    DnsRdns { dry_run: bool },
    Payments,
    PaymentsMode { id: String, mode: Option<String> },
    PaymentsPublic { key: String },
    WebhookTest { id: String },
    /// Cash by post: the codes' key made and stored.
    CashKey,
    /// A secret into the secrets store (`file.key`); its value is the run's variable.
    SecretSet { key: String },
    /// Several secrets of one file of the store in ONE run (the Cloudflare form's three fields):
    /// a JSON object of `file.key` to value is the run's variable. `file` is the file they all
    /// belong to; it only names the run (the keys carry their files), so the window can tell
    /// that two saves write one file.
    SecretsSet { file: String },
    Backups,
    BackupNow,
    BackupDrill,
    BackupSchedule { at: String, keep_days: u32, dry_run: bool },
    /// An export here restored into the environment's control database (only an empty one): the
    /// plan's the newest one, the confirmed run's the `file` its plan named.
    /// `sha256`: the bytes the plan opened (its `details.sha256`); the confirm restores the file
    /// only while it still holds them.
    /// `maker`: the key that signed it, when this computer did not (the plan's `details.maker`,
    /// which its warning named); azctl refuses the confirmed run of such an export without it.
    /// `old_master`: `lost` once the person read in the plan's warning that this computer's token
    /// master signed none of the export's servers, and confirmed (the plan's `details.old_master`).
    BackupRestore {
        file: Option<String>,
        sha256: Option<String>,
        maker: Option<String>,
        old_master: OldMaster,
        dry_run: bool,
    },
    Drill,
    DrillStep { step: DrillStep, node: Option<String>, dry_run: bool },
    Vouchers { request: azctl::api::VoucherRequest, pdf: String, dry_run: bool },
}

/// The word of a restore whose servers another token master signed, which is lost.
const TOKEN_MASTER_LOST: &str = "token-master-lost";

/// A plan's or a run's last word: `--dry-run` or `--yes`.
fn flag(dry_run: bool) -> &'static str {
    if dry_run {
        "--dry-run"
    } else {
        "--yes"
    }
}

/// A step of the drill by its word.
#[must_use]
pub fn drill_step(word: &str) -> Option<DrillStep> {
    Some(match word {
        "seed" => DrillStep::Seed,
        "copy" => DrillStep::Copy,
        "turso" => DrillStep::Turso,
        "replace" => DrillStep::Replace,
        "restore" => DrillStep::Restore,
        "read-back" => DrillStep::ReadBack,
        "back" => DrillStep::Back,
        "cleanup" => DrillStep::Cleanup,
        _ => return None,
    })
}

/// The word of a drill's step.
#[must_use]
pub fn drill_word(step: DrillStep) -> &'static str {
    match step {
        DrillStep::Seed => "seed",
        DrillStep::Copy => "copy",
        DrillStep::Turso => "turso",
        DrillStep::Replace => "replace",
        DrillStep::Restore => "restore",
        DrillStep::ReadBack => "read-back",
        DrillStep::Back => "back",
        DrillStep::Cleanup => "cleanup",
    }
}

impl Call {
    /// The call `words` (after `golive`) say, if any.
    #[must_use]
    pub fn of_words(words: &[&str]) -> Option<Call> {
        // a plan or a confirmed run ends in its flag
        let (rest, dry_run) = match words.split_last() {
            Some((&"--dry-run", rest)) => (rest, Some(true)),
            Some((&"--yes", rest)) => (rest, Some(false)),
            _ => (words, None),
        };
        let s = |w: &&str| (*w).to_string();
        let opt = |w: Option<&&str>| w.map(s).filter(|w| !w.is_empty() && w != "-");
        Some(match (rest, dry_run) {
            (["boot"], None) => Call::Boot,
            (["save-media", slug, version, artifact, dest], None) => Call::SaveMedia {
                slug: s(slug),
                version: s(version),
                artifact: s(artifact),
                dest: s(dest),
            },
            (["save-config-disk", server, dest], None) => Call::SaveConfigDisk {
                server: s(server),
                dest: s(dest),
            },
            (["cert-state"], None) => Call::CertState,
            (["cert-check", zone @ ..], None) if zone.len() <= 1 => Call::CertCheck { zone: opt(zone.first()) },
            (["cert-enable"], Some(d)) => Call::CertEnable { dry_run: d },
            (["workers"], None) => Call::Workers,
            (["worker-push", w], Some(d)) => Call::WorkerPush {
                worker: Worker::parse(w)?,
                dry_run: d,
            },
            (["worker-deploy", w, bundle @ ..], Some(d)) if bundle.len() <= 1 => Call::WorkerDeploy {
                worker: Worker::parse(w)?,
                bundle: opt(bundle.first()),
                dry_run: d,
            },
            (["worker-setting", w, name, value @ ..], None) if value.len() <= 1 => Call::WorkerSetting {
                worker: Worker::parse(w)?,
                name: s(name),
                value: value.first().map(s).unwrap_or_default(),
            },
            (["dns-sync"], Some(d)) => Call::DnsSync { dry_run: d },
            (["dns-rdns"], Some(d)) => Call::DnsRdns { dry_run: d },
            (["payments"], None) => Call::Payments,
            (["payments-mode", id, mode], None) => Call::PaymentsMode {
                id: s(id),
                mode: (*mode != "off").then(|| s(mode)),
            },
            (["payments-public", key @ ..], None) if key.len() <= 1 => Call::PaymentsPublic {
                key: key.first().map(s).unwrap_or_default(),
            },
            (["webhook-test", id], None) => Call::WebhookTest { id: s(id) },
            (["cash-key"], None) => Call::CashKey,
            (["secret-set", key], None) => Call::SecretSet { key: s(key) },
            (["secrets-set", file], None) => Call::SecretsSet { file: s(file) },
            (["backups"], None) => Call::Backups,
            (["backup-now"], None) => Call::BackupNow,
            (["backup-drill"], None) => Call::BackupDrill,
            (["backup-schedule", at, days], Some(d)) => Call::BackupSchedule {
                at: s(at),
                keep_days: days.parse().ok()?,
                dry_run: d,
            },
            (["backup-restore", rest @ ..], Some(d)) if rest.len() <= 4 => Call::BackupRestore {
                file: opt(rest.first()),
                sha256: opt(rest.get(1)),
                maker: opt(rest.get(2)),
                old_master: match rest.get(3) {
                    None => OldMaster::Needed,
                    Some(&TOKEN_MASTER_LOST) => OldMaster::Lost,
                    Some(_) => return None,
                },
                dry_run: d,
            },
            (["drill"], None) => Call::Drill,
            (["drill-step", step, node @ ..], d) if node.len() <= 1 => Call::DrillStep {
                step: drill_step(step)?,
                node: opt(node.first()),
                dry_run: d.unwrap_or(false),
            },
            (["vouchers", tier, months, value, count, pdf], Some(d)) => Call::Vouchers {
                request: azctl::api::VoucherRequest {
                    tier: opt(Some(tier)),
                    months: months.parse().ok()?,
                    value_cents: value.parse().ok()?,
                    count: count.parse().ok()?,
                },
                pdf: s(pdf),
                dry_run: d,
            },
            _ => return None,
        })
    }

    /// Its words, `golive` first.
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        let mut w: Vec<String> = vec!["golive".to_string()];
        let mut push = |items: &[&str]| w.extend(items.iter().map(|x| (*x).to_string()));
        match self {
            Call::Boot => push(&["boot"]),
            Call::SaveMedia { slug, version, artifact, dest } => push(&["save-media", slug, version, artifact, dest]),
            Call::SaveConfigDisk { server, dest } => push(&["save-config-disk", server, dest]),
            Call::CertState => push(&["cert-state"]),
            Call::CertCheck { zone } => {
                push(&["cert-check"]);
                if let Some(z) = zone {
                    push(&[z]);
                }
            }
            Call::CertEnable { dry_run } => push(&["cert-enable", flag(*dry_run)]),
            Call::Workers => push(&["workers"]),
            Call::WorkerPush { worker, dry_run } => push(&["worker-push", worker.name(), flag(*dry_run)]),
            Call::WorkerDeploy { worker, bundle, dry_run } => {
                push(&["worker-deploy", worker.name()]);
                if let Some(b) = bundle {
                    push(&[b]);
                }
                push(&[flag(*dry_run)]);
            }
            Call::WorkerSetting { worker, name, value } => push(&["worker-setting", worker.name(), name, value]),
            Call::DnsSync { dry_run } => push(&["dns-sync", flag(*dry_run)]),
            Call::DnsRdns { dry_run } => push(&["dns-rdns", flag(*dry_run)]),
            Call::Payments => push(&["payments"]),
            Call::PaymentsMode { id, mode } => push(&["payments-mode", id, mode.as_deref().unwrap_or("off")]),
            Call::PaymentsPublic { key } => push(&["payments-public", key]),
            Call::WebhookTest { id } => push(&["webhook-test", id]),
            Call::CashKey => push(&["cash-key"]),
            Call::SecretSet { key } => push(&["secret-set", key]),
            Call::SecretsSet { file } => push(&["secrets-set", file]),
            Call::Backups => push(&["backups"]),
            Call::BackupNow => push(&["backup-now"]),
            Call::BackupDrill => push(&["backup-drill"]),
            Call::BackupSchedule { at, keep_days, dry_run } => {
                push(&["backup-schedule", at, &keep_days.to_string(), flag(*dry_run)]);
            }
            Call::BackupRestore { file, sha256, maker, old_master, dry_run } => {
                push(&["backup-restore"]);
                let word = |w: &Option<String>| w.clone().unwrap_or_else(|| "-".to_string());
                let mut words = vec![word(file), word(sha256), word(maker)];
                match old_master {
                    OldMaster::Lost => words.push(TOKEN_MASTER_LOST.to_string()),
                    // the words that name nothing at the end are left out
                    OldMaster::Needed => {
                        while words.last().is_some_and(|w| w == "-") {
                            words.pop();
                        }
                    }
                }
                for w in &words {
                    push(&[w]);
                }
                push(&[flag(*dry_run)]);
            }
            Call::Drill => push(&["drill"]),
            Call::DrillStep { step, node, dry_run } => {
                push(&["drill-step", drill_word(*step), node.as_deref().unwrap_or("-")]);
                // the steps that are confirmed first carry their flag
                if matches!(step, DrillStep::Restore | DrillStep::Cleanup) {
                    push(&[flag(*dry_run)]);
                }
            }
            Call::Vouchers { request, pdf, dry_run } => push(&[
                "vouchers",
                request.tier.as_deref().unwrap_or("-"),
                &request.months.to_string(),
                &request.value_cents.to_string(),
                &request.count.to_string(),
                pdf,
                flag(*dry_run),
            ]),
        }
        w
    }

    /// The command path its document's envelope names.
    #[must_use]
    pub fn command(&self) -> &'static str {
        match self {
            Call::Boot => "golive boot",
            Call::SaveMedia { .. } => "golive save-media",
            Call::SaveConfigDisk { .. } => "golive save-config-disk",
            Call::CertState => "golive cert-state",
            Call::CertCheck { .. } => "golive cert-check",
            Call::CertEnable { .. } => "golive cert-enable",
            Call::Workers => "golive workers",
            Call::WorkerPush { .. } => "golive worker-push",
            Call::WorkerDeploy { .. } => "golive worker-deploy",
            Call::WorkerSetting { .. } => "golive worker-setting",
            Call::DnsSync { .. } => "golive dns-sync",
            Call::DnsRdns { .. } => "golive dns-rdns",
            Call::Payments => "golive payments",
            Call::PaymentsMode { .. } => "golive payments-mode",
            Call::PaymentsPublic { .. } => "golive payments-public",
            Call::WebhookTest { .. } => "golive webhook-test",
            Call::CashKey => "golive cash-key",
            Call::SecretSet { .. } => "golive secret-set",
            Call::SecretsSet { .. } => "golive secrets-set",
            Call::Backups => "golive backups",
            Call::BackupNow => "golive backup-now",
            Call::BackupDrill => "golive backup-drill",
            Call::BackupSchedule { .. } => "golive backup-schedule",
            Call::BackupRestore { .. } => "golive backup-restore",
            Call::Drill => "golive drill",
            Call::DrillStep { .. } => "golive drill-step",
            Call::Vouchers { .. } => "golive vouchers",
        }
    }

    /// The call on the library, as one run with `io`.
    ///
    /// # Errors
    /// What the library's call answered with.
    pub fn run(&self, io: azctl::Io, env: Option<&str>) -> Result<Reply, ApiFailure> {
        use azctl::api as api;
        Ok(match self {
            Call::Boot => Reply::Boot(api::golive_boot(io, env)?),
            Call::SaveMedia { slug, version, artifact, dest } => {
                Reply::Saved(api::golive_save_media(io, env, slug, version, artifact, Path::new(dest))?)
            }
            Call::SaveConfigDisk { server, dest } => {
                Reply::Saved(api::golive_save_config_disk(io, env, server, Path::new(dest))?)
            }
            Call::CertState => Reply::CertState(api::golive_cert_state(io, env)?),
            Call::CertCheck { zone } => Reply::CertCheck(api::golive_cert_check(io, env, zone.as_deref())?),
            Call::CertEnable { dry_run } => Reply::Action(api::golive_cert_enable(io, env, *dry_run)?),
            Call::Workers => Reply::Workers(api::golive_workers(io, env)?),
            Call::WorkerPush { worker, dry_run } => Reply::Action(api::golive_worker_push(io, env, *worker, *dry_run)?),
            Call::WorkerDeploy { worker, bundle, dry_run } => Reply::Action(api::golive_worker_deploy(
                io,
                env,
                *worker,
                bundle.as_deref().map(Path::new),
                *dry_run,
            )?),
            Call::WorkerSetting { worker, name, value } => {
                Reply::Action(api::golive_worker_setting(io, env, *worker, name, value)?)
            }
            Call::DnsSync { dry_run } => Reply::Action(api::golive_dns_sync(io, env, *dry_run)?),
            Call::DnsRdns { dry_run } => Reply::Action(api::golive_dns_rdns(io, env, *dry_run)?),
            Call::Payments => Reply::Payments(api::golive_payments(io, env)?),
            Call::PaymentsMode { id, mode } => Reply::Action(api::golive_payments_mode(io, env, id, mode.as_deref())?),
            Call::PaymentsPublic { key } => Reply::Action(api::golive_payments_public(io, env, key)?),
            Call::WebhookTest { id } => Reply::Webhook(api::golive_webhook_test(io, env, id)?),
            Call::CashKey => Reply::Action(api::golive_cash_key(io, env)?),
            Call::SecretSet { key } => Reply::Action(api::setup_secret_set(io, env, key)?),
            Call::SecretsSet { .. } => Reply::Action(api::setup_secrets_set(io, env)?),
            Call::Backups => Reply::Backups(api::golive_backups(io, env)?),
            Call::BackupNow => Reply::Export(api::golive_backup_now(io, env)?),
            Call::BackupDrill => Reply::BackupDrill(api::golive_backup_drill(io, env)?),
            Call::BackupSchedule { at, keep_days, dry_run } => {
                Reply::Action(api::golive_backup_schedule(io, env, at, *keep_days, *dry_run)?)
            }
            Call::BackupRestore { file, sha256, maker, old_master, dry_run } => Reply::Action(api::golive_backup_restore(
                io,
                env,
                file.as_deref().map(Path::new),
                sha256.as_deref(),
                maker.as_deref(),
                *old_master,
                *dry_run,
            )?),
            Call::Drill => Reply::Drill(api::golive_drill(io, env)?),
            Call::DrillStep { step, node, dry_run } => {
                Reply::Action(api::golive_drill_step(io, env, *step, node.as_deref(), *dry_run)?)
            }
            Call::Vouchers { request, pdf, dry_run } => {
                Reply::Action(api::golive_vouchers(io, env, request, Path::new(pdf), *dry_run)?)
            }
        })
    }
}

/// What a go-live call answered: the library's own structs (an action document for a change).
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Boot(azctl::api::BootDoc),
    Saved(azctl::api::SavedMedia),
    CertState(azctl::api::CertState),
    CertCheck(azctl::api::CertSetupDoc),
    Workers(azctl::api::WorkersDoc),
    Payments(azctl::api::PaymentsDoc),
    Webhook(azctl::api::WebhookTest),
    Backups(azctl::api::BackupsDoc),
    Export(azctl::api::ExportDoc),
    BackupDrill(azctl::api::DrillReport),
    Drill(azctl::api::DrillDoc),
    /// A change's plan or outcome: the page reads it as any action document.
    Action(azctl::api::Action),
}

// ==== the changes a confirm runs ====

/// A go-live change that is planned and confirmed (an [`ActionKind`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Plan {
    CertEnable,
    WorkerPush,
    WorkerDeploy,
    DnsSync,
    DnsRdns,
    BackupSchedule,
    BackupRestore,
    DrillRestore,
    DrillCleanup,
    Vouchers,
}

impl Plan {
    /// Its label (the job's and the confirm's, in words through [`action_words`]).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Plan::CertEnable => "golive cert-enable",
            Plan::WorkerPush => "golive worker-push",
            Plan::WorkerDeploy => "golive worker-deploy",
            Plan::DnsSync => "golive dns-sync",
            Plan::DnsRdns => "golive dns-rdns",
            Plan::BackupSchedule => "golive backup-schedule",
            Plan::BackupRestore => "golive backup-restore",
            Plan::DrillRestore => "golive drill-restore",
            Plan::DrillCleanup => "golive drill-cleanup",
            Plan::Vouchers => "golive vouchers",
        }
    }

    /// Whether the run waits on servers or Cloudflare: its progress shows and it can be cancelled.
    #[must_use]
    pub fn long_running(self) -> bool {
        matches!(
            self,
            Plan::WorkerDeploy | Plan::DrillRestore | Plan::DnsSync | Plan::BackupRestore
        )
    }
}

/// The request of `plan` with `call`'s words (its flag added by the plan and the run).
#[must_use]
pub fn request(plan: Plan, call: &Call) -> ActionRequest {
    let mut args = call.args();
    if matches!(args.last().map(String::as_str), Some("--dry-run" | "--yes")) {
        args.pop();
    }
    ActionRequest {
        kind: ActionKind::GoLive(plan),
        args,
    }
}

/// A go-live label in words (`golive worker-deploy` is "Deploy a cloud service"); none for
/// another label.
#[must_use]
pub fn action_words(label: &str) -> Option<String> {
    let key = match label {
        "golive cert-enable" => "azctl-golive-job-cert-enable",
        "golive worker-push" => "azctl-golive-job-worker-push",
        "golive worker-deploy" => "azctl-golive-job-worker-deploy",
        "golive worker-setting" => "azctl-golive-job-worker-setting",
        "golive dns-sync" => "azctl-golive-job-dns-sync",
        "golive dns-rdns" => "azctl-golive-job-dns-rdns",
        "golive payments-mode" => "azctl-golive-job-payments-mode",
        "golive payments-public" => "azctl-golive-job-payments-public",
        "golive secret-set" => "azctl-golive-job-secret-set",
        "golive secrets-set" => "azctl-golive-job-secrets-set",
        "golive backup-schedule" => "azctl-golive-job-backup-schedule",
        "golive backup-restore" => "azctl-golive-job-backup-restore",
        "golive drill-step" => "azctl-golive-job-drill-step",
        "golive drill-restore" => "azctl-golive-job-drill-restore",
        "golive drill-cleanup" => "azctl-golive-job-drill-cleanup",
        "golive vouchers" => "azctl-golive-job-vouchers",
        "golive cash-key" => "azctl-golive-job-cash-key",
        _ => return None,
    };
    Some(t(key))
}

/// What a running call of the screens is called on screen (a fetch of one of its `golive-do-*`
/// slots); none for any other slot.
#[must_use]
pub fn job_words(key: &str) -> Option<String> {
    let k = match key {
        MEDIA_KEY => "azctl-golive-job-media",
        CONFIG_DISK_KEY => "azctl-golive-job-config-disk",
        CERT_CHECK_KEY => "azctl-golive-job-cert-check",
        EXPORT_KEY => "azctl-golive-job-export",
        BACKUP_DRILL_KEY => "azctl-golive-job-backup-drill",
        k if k.starts_with("golive-do-webhook-") => "azctl-golive-job-webhook",
        _ => return None,
    };
    Some(t(k))
}

// ==== starting the calls ====

/// Reads `call`'s answer into slot `key` (`long`: its progress shows, with a Cancel).
pub(crate) fn read(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, key: &str, call: &Call, long: bool) {
    crate::fetch(
        app,
        s,
        info,
        Fetch {
            key: key.to_string(),
            args: call.args(),
        },
        Page::Setup,
        long,
    );
}

/// Plans `call` as `plan`: its confirm runs it.
pub(crate) fn plan(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, plan: Plan, call: &Call) {
    crate::plan(app, s, info, Ok(request(plan, call)));
}

/// Runs a change that needs no confirm (`vars`: a secret for the library, never an argument);
/// its outcome shows on the page, which is read again after it. The job's id; none when the same
/// thing is in flight already (the notice says so, nothing started).
pub(crate) fn submit(
    app: &RefAny,
    s: &mut AzCtl,
    info: &mut CallbackInfo,
    call: &Call,
    vars: Vec<(String, String)>,
) -> Option<u64> {
    let label = call.command().to_string();
    crate::start_job(
        app,
        s,
        info,
        JobSpec {
            purpose: Purpose::Submit { label: label.clone() },
            args: call.args(),
            page: Page::Setup,
            label,
            // the drill's steps write test data, back up and read back: they show their progress
            long: matches!(call, Call::DrillStep { .. }),
            with_env: true,
            stdin: None,
            vars,
        },
    )
}

/// Stores the text of a field as the secret `key` (`file.key`) of the environment, through the
/// run's variable. The field keeps its text until the run reports: emptied after a success (AzCtl
/// keeps no copy), kept after a failure or a refusal to start (A1-3).
pub(crate) fn store_secret(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, key: &str, from: GField) {
    let value = s.golive.get(from).trim().to_string();
    if value.is_empty() {
        crate::form_error(s, Page::Setup, &t("azctl-golive-err-secret-empty"));
        return;
    }
    let call = Call::SecretSet { key: key.to_string() };
    if let Some(job) = submit(app, s, info, &call, vec![(azctl::api::SECRET_VAR.to_string(), value)]) {
        s.held.took(job, vec![Taken::Golive(from)]);
    }
}

/// The non-empty fields of `keys` (`file.key`, field) as the JSON object `setup secrets-set`
/// takes, and the fields it holds the text of.
#[must_use]
pub(crate) fn secrets_object(
    state: &State,
    keys: &[(&str, GField)],
) -> (serde_json::Map<String, serde_json::Value>, Vec<GField>) {
    let mut object = serde_json::Map::new();
    let mut fields = Vec::new();
    for (key, from) in keys {
        let value = state.get(*from).trim();
        if !value.is_empty() {
            object.insert((*key).to_string(), serde_json::Value::String(value.to_string()));
            fields.push(*from);
        }
    }
    (object, fields)
}

/// Stores the filled fields of `keys` in ONE run (the library writes them one after the other, so
/// no run races another on the file; before, one job per field read the same encrypted file at
/// once and the last to replace it kept only its own key). `file` is the file they belong to.
/// Each field is emptied when the run reports a success; a refused or failed run keeps them all.
pub(crate) fn store_secrets(
    app: &RefAny,
    s: &mut AzCtl,
    info: &mut CallbackInfo,
    file: &str,
    keys: &[(&str, GField)],
) {
    let (object, fields) = secrets_object(&s.golive, keys);
    if object.is_empty() {
        crate::form_error(s, Page::Setup, &t("azctl-golive-err-secret-empty"));
        return;
    }
    let call = Call::SecretsSet { file: file.to_string() };
    let vars = vec![(azctl::api::SECRET_VAR.to_string(), serde_json::Value::Object(object).to_string())];
    if let Some(job) = submit(app, s, info, &call, vars) {
        s.held.took(job, fields.into_iter().map(Taken::Golive).collect());
    }
}

/// A form of a screen that does not check out: why, on the page.
pub(crate) fn refuse(s: &mut AzCtl, why: &str) {
    crate::form_error(s, Page::Setup, why);
}

// ==== saving where the operator picks ====

/// What a save dialog's answer starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveFor {
    /// The image's ISO (or disk image): its line and version.
    Media { slug: String, version: String, artifact: String },
    /// A server's config disk.
    ConfigDisk { server: String },
    /// A voucher sheet.
    Vouchers(azctl::api::VoucherRequest),
}

/// The app and what its save dialog is for.
pub struct SaveRef {
    pub app: RefAny,
    pub what: SaveFor,
}

/// Opens the system's save dialog proposing `name`; the place picked starts `what`.
pub(crate) fn save_dialog(app: &RefAny, what: SaveFor, name: &str) {
    let data = RefAny::new(SaveRef { app: app.clone(), what });
    let _request = FileDialog::save_file(
        crate::l10n::label("azctl-golive-save-title"),
        AzString::from(name),
        data,
        on_saved,
    );
}

/// The save dialog's answer: the call for the place picked (a cancel starts nothing).
extern "C" fn on_saved(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let path = SaveTargetResult::downcast(result)
        .into_option()
        .and_then(|r| r.target.into_option())
        .and_then(|t| t.path.into_option())
        .map(|p| p.inner.as_str().to_string());
    let Some(path) = path else {
        return Update::DoNothing;
    };
    let Some((mut app, what)) = data.downcast_ref::<SaveRef>().map(|r| (r.app.clone(), r.what.clone())) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    match what {
        SaveFor::Media { slug, version, artifact } => {
            let call = Call::SaveMedia { slug, version, artifact, dest: path };
            read(&handle, s, &mut info, MEDIA_KEY, &call, true);
        }
        SaveFor::ConfigDisk { server } => {
            let call = Call::SaveConfigDisk { server, dest: path };
            read(&handle, s, &mut info, CONFIG_DISK_KEY, &call, true);
        }
        SaveFor::Vouchers(request) => {
            let call = Call::Vouchers { request, pdf: path, dry_run: true };
            plan(&handle, s, &mut info, Plan::Vouchers, &call);
        }
    }
    Update::RefreshDom
}

// ==== the acts ====

/// A button of the screens.
#[derive(Debug, Clone, PartialEq)]
pub enum GAct {
    // boot media
    SaveIso,
    /// The config disk of the server picked, or of this one (the wizard's new server).
    SaveConfigDisk(Option<String>),
    // certificates
    CertCheck,
    CertSaveToken,
    PlanCertEnable,
    // cloud services
    CloudflareSave,
    PlanWorkerPush(Worker),
    PlanWorkerDeploy(Worker),
    PickBundle(Worker),
    WorkerDomainSave(Worker),
    // DNS
    PlanDnsSync,
    PlanDnsRdns,
    // payments
    PaymentsMode { id: &'static str, mode: Option<&'static str> },
    PaymentsSecret { id: &'static str, what: &'static str },
    PaymentsPublic,
    WebhookTest(&'static str),
    // backups
    BackupNow,
    BackupDrill,
    PlanBackupSchedule,
    PlanBackupRestore,
    // the restore drill
    DrillStep(DrillStep),
    /// The Add-server wizard, filled in to put a server in the drill's server's place.
    DrillReplaceWizard,
    // vouchers
    VoucherSheet,
    CashKey,
    CashAddress,
    /// Another screen of the page.
    Screen(Screen),
}

/// What a button of the screens does.
pub(crate) fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: GAct) {
    match a {
        GAct::SaveIso | GAct::SaveConfigDisk(_) => crate::golive_boot::act(app, s, info, &a),
        GAct::CertCheck | GAct::CertSaveToken | GAct::PlanCertEnable => crate::golive_certs::act(app, s, info, &a),
        GAct::CloudflareSave
        | GAct::PlanWorkerPush(_)
        | GAct::PlanWorkerDeploy(_)
        | GAct::PickBundle(_)
        | GAct::WorkerDomainSave(_) => crate::golive_cloud::act(app, s, info, &a),
        GAct::PlanDnsSync | GAct::PlanDnsRdns => crate::golive_dns::act(app, s, info, &a),
        GAct::PaymentsMode { .. } | GAct::PaymentsSecret { .. } | GAct::PaymentsPublic | GAct::WebhookTest(_) => {
            crate::golive_payments::act(app, s, info, &a);
        }
        GAct::BackupNow | GAct::BackupDrill | GAct::PlanBackupSchedule | GAct::PlanBackupRestore => {
            crate::golive_backups::act(app, s, info, &a)
        }
        GAct::DrillStep(_) | GAct::DrillReplaceWizard => crate::golive_drill::act(app, s, info, &a),
        GAct::VoucherSheet | GAct::CashKey | GAct::CashAddress => crate::golive_vouchers::act(app, s, info, &a),
        GAct::Screen(sc) => crate::act_on(app, s, info, sc.act()),
    }
}

/// A button of a screen (`label`: a key of the resources, its tooltip `<label>-tip`).
#[must_use]
pub fn button(label: &str, id_stem: &str, app: &RefAny, a: GAct) -> Dom {
    crate::ui::button(label, id_stem, app, Act::GoLive(a))
}

/// A copy button for `value` (`what`: a key of the resources naming it in the notice, never the
/// value).
#[must_use]
pub fn copy_button(what: &str, value: &str, app: &RefAny, id_stem: &str) -> Dom {
    crate::ui::icon_button(
        "azctl-local-copy",
        "content_copy",
        id_stem,
        app,
        Act::Copy {
            what: what.to_string(),
            value: value.to_string(),
        },
    )
    .with_accessibility_name(t_args("azctl-local-copy-name", &[("what", Arg::from(t(what)))]))
}

/// A screen's main button.
#[must_use]
pub fn primary(label: &str, id_stem: &str, app: &RefAny, a: GAct) -> Dom {
    crate::ui::primary(label, id_stem, app, Act::GoLive(a))
}

// ==== the page ====

/// A go-live screen's cards on the Setup page: what it is for, where it stands, then its own.
pub fn view_screen(screen: Screen, col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = div("display: flex; flex-direction: column; gap: 12px; min-width: 0px;");
    body.add_child(crate::ui::quiet(tr(match screen {
        Screen::Boot => "azctl-golive-boot-intro",
        Screen::Certs => "azctl-golive-certs-intro",
        Screen::Cloud => "azctl-golive-cloud-intro",
        Screen::Dns => "azctl-golive-dns-intro",
        Screen::Payments => "azctl-golive-payments-intro",
        Screen::Backups => "azctl-golive-backups-intro",
        Screen::Drill => "azctl-golive-drill-intro",
        Screen::Vouchers => "azctl-golive-vouchers-intro",
    })));
    // where this step of the setup stands, as the checklist says it
    body.add_child(crate::ui::hrow("gap: 6px;", vec![status_badge(&status_of(s, screen))]));
    match screen {
        Screen::Boot => crate::golive_boot::view(&mut body, s, app),
        Screen::Certs => crate::golive_certs::view(&mut body, s, app),
        Screen::Cloud => crate::golive_cloud::view(&mut body, s, app),
        Screen::Dns => crate::golive_dns::view(&mut body, s, app),
        Screen::Payments => crate::golive_payments::view(&mut body, s, app),
        Screen::Backups => crate::golive_backups::view(&mut body, s, app),
        Screen::Drill => crate::golive_drill::view(&mut body, s, app),
        Screen::Vouchers => crate::golive_vouchers::view(&mut body, s, app),
    }
    col.add_child(body);
}

/// A status as a badge.
#[must_use]
pub fn status_badge(st: &StepStatus) -> Dom {
    let tone = match st.state {
        StepState::Done => crate::ui::Tone::Ok,
        StepState::ToDo => crate::ui::Tone::Warn,
        StepState::NotNeeded | StepState::Waits | StepState::Unknown => crate::ui::Tone::Muted,
    };
    crate::ui::badge(st.detail.clone(), tone)
}

/// The date and time of `at` (unix seconds) as the window writes it.
#[must_use]
pub fn when(at: i64) -> String {
    crate::format::utc(at)
}

/// The document of slot `key` with its error banner, as every page shows a slot (`what` names it).
pub(crate) fn slot<'a>(s: &'a AzCtl, app: &RefAny, key: &str, what: &str, col: &mut Dom) -> Option<&'a Document> {
    crate::view::slot(s, app, key, what, col)
}

/// Words for a count of `n` things (`key` takes `$n`).
#[must_use]
pub fn count(key: &str, n: usize) -> String {
    t_args(key, &[("n", Arg::from(n))])
}

#[cfg(test)]
#[path = "tests/golive_tests.rs"]
mod tests;
