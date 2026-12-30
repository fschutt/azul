//! AzCtl: the Azlin operator console - every azctl workflow in a window.
//!
//! A SIDEBAR of pages beside the PAGE (azul's S7 `MediaShell`: sidebar | content, the status
//! bar under both), in flora (`kit::pin_theme`): Overview (blocks, nodes, health, Raft roles,
//! releases, fill), Connections (drives, devices, open S3 connections), Capacity & orders (fill
//! against the 40 / 50 / 85 % thresholds, the order date, "Order servers", "Provision a server",
//! "Overflow to object storage": the block store's), Logs (recent events, one node's live ring, follow,
//! trace), Disks (SMART worst first, a node's disks, evacuate, rebalance), Servers & disks (the
//! cluster map as a tree, the map draft's pending changes with their plan and Confirm, the
//! Add-server wizard; [`servers`]), Health ("is everything OK?": `azctl check`, the placement
//! groups, the suspect disks, repair and scrub; [`health`]), Network (DNS, reverse DNS, ping,
//! TCP, /health, speed), Self-test (an object put, read back, compared, deleted), Keys & secrets
//! (ages; the token master's generations, what every node trusts, a rotation effective within a
//! node poll; the node admin tokens, rotated through each node; anchoring the nodes; issuer
//! keys), Customers (content reports: read, decide, enter one received by mail; incidents,
//! revocations, link blocks; payment events - chargebacks, SEPA returns - accepted or their
//! mandate stopped; authority requests: read, what we hold, the response, enter one received by
//! letter; cash by post: a customer's activation code typed in, checked, then activated with
//! what arrived or rejected with a reason the app shows), Releases (rollout status, start, halt, resume, rollback), Alerts
//! (the watcher's open alerts with what to do, the mutes, a test alert; [`alerts`]), Local environment (the
//! local test environment: start it as processes or VMs, stop it or tear it down with its data,
//! each process's state and log tail, its access keys - the token server, the S3 endpoint, each
//! node, the relay, the control URL - with copy buttons, test drives with their secrets masked
//! until revealed, "Use local everywhere" and "Back to default", Open AzDrive), Finance (Azlin's
//! own VAT, iso/docs/PRICES.md: revenue and VAT by period and country, the thresholds, the
//! deadlines with their amounts, the UStVA's Kennzahlen, the OSS return and its BZSt CSV, the
//! DATEV export, recording a filing, the evidence check, a revenue-vs-cost projection against
//! merchants of record; [`finance`]), Prices (the ladder new customers buy from and each
//! tier's capacity state, the drafts with their plan and a signed Apply, the ladder function with
//! its charts against the competitors, the changes for existing customers; [`prices`]), Settings
//! (azctl's configuration, the environment, the Turso URL azctl uses, the dev environment,
//! appearance). A status light for
//! the local environment stays in the sidebar on every page, with Start / Stop beside it
//! (polled with `dev status --quick`).
//!
//! Every table of the control database an operator needs has its view ([`cover`], iso/docs/
//! REVIEW-AZCTL-2026-10.md "Coverage"): the placement per datacenter with a warning for a block
//! that cannot lose one, the operator's actions and a node's own log and boots, vouchers, bans and
//! the cash checkouts waiting, the certificates with their renewal job, the nodes' Turso tokens,
//! the failover domain (D36) and its switch, the runtime knobs, the buckets, the cold archive, the
//! drive pool.
//!
//! AZCTL STAYS THE ONE IMPLEMENTATION, LINKED: AzCtl and the azctl CLI share the azctl library.
//! Every page runs `azctl --json --env <env> ...` in this process, on an azul Thread per job
//! ([`runner`]), and renders the document it writes (iso/docs/AZCTL-JSON.md, [`model`]). No
//! azctl binary has to be installed, and the window never asks the operator to type a command.
//! The commands that must outlive a job (the local environment's servers, the scheduled jobs)
//! start AzCtl itself as `AzCtl --cli <args>`. A paid or destructive action is PLANNED first (its
//! arguments and `--dry-run`), its plan shown in a confirm (azul's MessageBox: what it costs or
//! destroys, LIVE when it is, the warnings, the steps numbered, Confirm red when it costs money,
//! cannot be undone or runs on LIVE), and RUN with `--yes` only after the operator's confirm
//! ([`actions`]). The DataTables (Logs, Disks) sort by a header click and order a refetch's or a
//! follow line's rows by that sort again. Long commands show their progress (azctl's stderr) and
//! can be cancelled (the run's cancel flag stops the command at its next await). AzCtl's pages
//! never see a secret: azctl reads them from the keychain and the secrets repo.
//!
//! Switches: azul-appkit's (`--screen <page>`, `--size`, `--theme`, `--mode`, `--shot`,
//! `--data-dir`), `--env dev|trial|live` (else the setting, else dev), and as the first argument
//! only, `--cli <azctl arguments>`: one azctl command without a window ([`run_cli`]).
//!
//! Keys: Mod+1 .. Mod+9 and Mod+0 the first ten pages, F5 refresh, Escape closes the open
//! question (the confirm, the stop question, the quit question), else stops the page's running
//! command - a read at once, a change after it asked - Mod+, the settings, F1 the shortcuts; Tab
//! walks the sidebar and the page, Enter / Space act on the focused row or button.
//!
//! The window asks before it closes (the title bar's button, Cmd-Q, Alt+F4) while the recovery
//! key's step is open and the key is not ticked as stored, or a change runs: azul's `CloseGuard`
//! holds the close and AzCtl's own question over the window says what quitting loses ([`jobs`]).
//!
//! On stdout, for scripts (`apps/azctl/e2e/azctl_gui_e2e.py`): `AZCTL_READY <library|fake path>`
//! when the window is up (the linked azctl, or the E2E's fake, [`runner::FAKE_VAR`]), `AZCTL_ENV
//! <env> <source>`, `AZCTL_LAYOUT <n>` for every layout, `AZCTL_PAGE <page>`, `AZCTL_SECTION <page>
//! <sub-page>` when a sub-page is chosen, `AZCTL_RUN <job> <args>`
//! when a command starts, `AZCTL_DONE <job> <exit|cancelled|killed> <label>` when it ends,
//! `AZCTL_LOADED <page> <slot>` / `AZCTL_FINDINGS <page> <slot>` / `AZCTL_ERROR <page> <kind>`
//! for what a command answered, `AZCTL_PLANNING <action>`, `AZCTL_PLAN <action>` (the confirm
//! opens), `AZCTL_CONFIRM <action>`, `AZCTL_DECLINED <action>`, `AZCTL_ACTION <action>
//! <done|failed>`, `AZCTL_CANCEL <job>`, `AZCTL_STOP_ASKED <job>` (Cancel on a running change
//! asks first), `AZCTL_STOP_KEPT` (it goes on), `AZCTL_QUIT_ASKED` (a close was held),
//! `AZCTL_QUIT_KEPT` (the window stays), `AZCTL_QUIT` (the person quit), `AZCTL_BUSY <name>` (the same thing runs: nothing
//! started), `AZCTL_LINES <n>` (follow), `AZCTL_NOTICE <text>`,
//! `AZCTL_LOCAL <state> <up>/<total>` when the status light changes, `AZCTL_COPIED <what>` (a
//! copy button, when the clipboard has it; never the value), `AZCTL_NOT_COPIED <what>` (the clipboard refused it, or does not say).

pub mod actions;
pub mod alerts;
pub mod args;
pub mod cover;
pub mod finance;
pub mod health;
pub mod help;
pub mod runbooks;
pub mod prices;
pub mod format;
pub mod forms;
pub mod golive;
pub mod golive_backups;
pub mod golive_boot;
pub mod golive_certs;
pub mod golive_cloud;
pub mod golive_dns;
pub mod golive_drill;
pub mod golive_payments;
pub mod golive_vouchers;
pub mod hidden;
pub mod ids;
pub mod jobs;
pub mod l10n;
pub mod local;
pub mod localtest;
pub mod look;
pub mod mapedit;
pub mod model;
pub mod moves;
pub mod plain;
pub mod netops;
pub mod pages;
pub mod recovery;
pub mod runner;
pub mod servers;
pub mod setup;
// the Local page's Local stack card: its model, and its view and buttons
pub mod stackcard;
pub mod stackview;
pub mod trouble;
pub mod ui;
pub mod view;

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use azul::{
    callbacks::{CloseGuardDirtyCheckCallbackType, CloseGuardOnEventCallbackType, WriteBackCallbackType},
    dialog::{FileDialog, FileOpenResult},
    option::OptionFileTypeList,
    // (The kit's `share::CopyAnswer` is about a file that a phone saves.)
    dom::{ClipboardContent, CopyAnswer as ClipboardAnswer, VirtualKeyCode},
    prelude::*,
    shells::{MediaShell, ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    task::{Thread, ThreadId},
    time::SystemTimeDiff,
    vec::StyledTextRunVec,
    widgets::{
        CloseGuard, CloseGuardDocumentState, CloseGuardEvent, CloseGuardEventKind, DataTableCell,
        DataTableCellRef, DataTableEvent, DataTableView, ModalState, OnTextInputReturn,
        SegmentedState, StandardDialogEvent, StandardDialogEventKind, TextInputState,
        TextInputValid,
    },
};
use azul_appkit::{
    about::AboutInfo,
    args::AppSpec,
    share::{save_as, CopyAnswer},
    shortcuts::Shortcut,
    ui as kit,
};

use crate::{
    actions::{ActionKind, ActionRequest, OverflowForm, ProvisionForm},
    jobs::{Admit, Ending, EscapeDoes, FlightKey, Held, JobBook, QuitReason, Stop, Taken},
    l10n::{t, t_args, t_label, Arg},
    forms::{Field, Forms, Toggle},
    model::{ActionDoc, Body, Document, Failure, FollowLine, LogEvent, LogRollup, Parsed},
    pages::{place, Fetch, Filters, Page, Slot, LOG_LEVELS, LOG_SINCE, QUICK, QUICK_KEY},
    runner::{JobDone, JobEvent, JobInit, JobMsg, Tail},
};

// ==== The app's facts ====

/// The screens `--screen` opens: the pages' names.
pub const SCREENS: [&str; 21] = [
    "overview",
    "servers",
    "disks",
    "network",
    "connections",
    "capacity",
    "customers",
    "prices",
    "finance",
    "images",
    "releases",
    "keys",
    "health",
    "selftest",
    "alerts",
    "logs",
    "runbooks",
    "local",
    "setup",
    "settings",
    "help",
];

/// What azul-appkit's switches know about AzCtl.
pub const SPEC: AppSpec = AppSpec {
    name: "AzCtl",
    binary: "AzCtl",
    summary: "the Azlin operator console: azctl's commands in a window",
    screens: &SCREENS,
    files_help: "",
};

/// The About facts.
pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzCtl",
    version: env!("CARGO_PKG_VERSION"),
    summary: "The Azlin fleet at a glance and every azctl workflow a click away: status, \
              connections, capacity and orders, logs, disks, the network, a self-test, keys, \
              customers' reports and releases. AzCtl has azctl built in, runs its commands \
              itself and asks before anything that costs money or cannot be undone.",
    license: "MIT",
    app_folder: "azctl",
};

/// The keys the settings page lists (the kit adds Mod+, / F1 / Escape).
pub const SHORTCUTS: [Shortcut; 5] = [
    Shortcut::new("AzCtl", "Mod+1 .. Mod+0", "azctl-shortcut-pages"),
    Shortcut::new("AzCtl", "F5", "azctl-shortcut-refresh"),
    Shortcut::new("AzCtl", "Escape", "azctl-shortcut-escape"),
    Shortcut::new("AzCtl", "Tab  Shift+Tab", "azctl-shortcut-tab"),
    Shortcut::new("AzCtl", "Enter  Space", "azctl-shortcut-enter"),
];

/// The settings key of the environment chosen last.
pub const ENV_KEY: &str = "env";

/// The settings key of the environment AzCtl worked on before "Use local everywhere" (what "Back
/// to default" goes back to).
pub const ENV_BEFORE_LOCAL_KEY: &str = "env-before-local";

/// How often the status light asks `dev status --quick`, ms.
pub const POLL_MS: u64 = 5_000;

/// The sidebar's share of the window's width.
pub const SIDEBAR_RATIO: f32 = 0.2;

/// The most `logs --follow` events kept.
pub const FOLLOW_CAP: usize = 5_000;

/// How many of its last lines a stopped change's outcome repeats.
pub const STOPPED_SAID: usize = 5;

// ==== State ====

/// Where the environment came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvSource {
    /// `--env`.
    Flag,
    /// The setting (chosen in an earlier run).
    Setting,
    /// Nothing named one: dev, which touches nothing real.
    Fallback,
}

/// The environment a run starts on: `--env`, else the setting of an earlier run, else dev, which
/// touches nothing real. Trial and live are always chosen on purpose, never taken from azctl's own
/// default (usually trial): the user's call, 2026-10-08.
#[must_use]
pub fn initial_env(flag: Option<String>, remembered: Option<String>) -> (Option<String>, EnvSource) {
    match (flag, remembered) {
        (Some(e), _) => (Some(e), EnvSource::Flag),
        (None, Some(e)) => (Some(e), EnvSource::Setting),
        (None, None) => (Some(String::from("dev")), EnvSource::Fallback),
    }
}

impl EnvSource {
    /// The word on the page: a key of the resources.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            EnvSource::Flag => "azctl-env-source-flag",
            EnvSource::Setting => "azctl-env-source-setting",
            EnvSource::Fallback => "azctl-env-source-fallback",
        }
    }

    /// The word in `AZCTL_ENV` (the scripts read it).
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            EnvSource::Flag => "flag",
            EnvSource::Setting => "setting",
            EnvSource::Fallback => "fallback",
        }
    }
}

/// What a job is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Purpose {
    /// Fills the slot `key`.
    Fetch { key: String },
    /// The plan of an action (its `--dry-run`).
    Plan(ActionRequest),
    /// The action after the confirm (its `--yes`).
    Run(ActionRequest),
    /// `logs --follow`.
    Follow,
    /// A change that needs no confirm (`reports add`).
    Submit { label: String },
}

/// A running command.
pub struct Job {
    pub id: u64,
    pub purpose: Purpose,
    pub page: Page,
    pub label: String,
    pub started: std::time::Instant,
    pub cancel: Arc<AtomicBool>,
    pub progress: Tail,
    /// Shows its progress and a Cancel on its page.
    pub long: bool,
    /// A typed call's command path and environment, for the envelope of its answer.
    pub typed: Option<(&'static str, Option<String>)>,
    /// What it is the same thing as: no other change of this flight runs beside it
    /// ([`jobs::flight_of`]); none for a fetch and a stream.
    pub flight: Option<FlightKey>,
    /// The environment it was started on (`--env`); none for a command that takes none. The window
    /// can switch environments while it runs: its answer is read against this one (A1-8).
    pub env: Option<String>,
}

impl Job {
    /// It was asked to stop and has not ended yet.
    #[must_use]
    pub fn stopping(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// A plan waiting for the operator.
pub struct Confirm {
    pub request: ActionRequest,
    pub plan: ActionDoc,
    pub page: Page,
    /// The environment the plan was made on: the confirm says LIVE by this, never by the
    /// environment the window shows when it is drawn, and runs on it or not at all (A1-8).
    pub env: Option<String>,
}

/// The confirm's buttons, left to right.
pub const CONFIRM_BUTTONS: [&str; 2] = ["azctl-confirm-cancel", "azctl-confirm-confirm"];

/// The confirm's Confirm: its place among [`CONFIRM_BUTTONS`].
pub const CONFIRM_BUTTON: usize = 1;

/// The stop question's buttons, left to right: Keep running (the one Enter presses) and Stop.
pub const STOP_BUTTONS: [&str; 2] = ["azctl-stop-keep", "azctl-stop-go"];

/// The stop question's Keep running: its place among [`STOP_BUTTONS`].
pub const STOP_KEEP: usize = 0;

/// The stop question's Stop: its place among [`STOP_BUTTONS`].
pub const STOP_GO: usize = 1;

/// The quit question's buttons, left to right: Keep open (the one Enter presses) and Quit.
pub const QUIT_BUTTONS: [&str; 2] = ["azctl-quit-stay", "azctl-quit-go"];

/// The quit question's Keep open: its place among [`QUIT_BUTTONS`].
pub const QUIT_STAY: usize = 0;

/// The quit question's Quit: its place among [`QUIT_BUTTONS`].
pub const QUIT_GO: usize = 1;

/// What the last action came to, shown on its page.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub page: Page,
    pub ok: bool,
    pub title: String,
    pub lines: Vec<String>,
    /// azctl's own message of a failure, shown only under Details (empty: none).
    pub details: String,
    /// The environment the change ran on, when the window may show another by now (A1-8).
    pub env: Option<String>,
}

impl Outcome {
    /// What a connect did to the control database's schema (M51), in plain words.
    fn schema(page: Page, change: &azctl::api::SchemaChange) -> Self {
        use azctl::api::SchemaChange;
        let to = Arg::from(azctl::api::SCHEMA_VERSION.to_string());
        let title = match change {
            SchemaChange::Rebuilt { kept, .. } => t_args(
                "azctl-schema-rebuilt",
                &[("path", Arg::from(kept.display().to_string()))],
            ),
            SchemaChange::Migrated { from } => t_args(
                "azctl-schema-migrated",
                &[("from", Arg::from(from.to_string())), ("to", to)],
            ),
            SchemaChange::Ready => t("azctl-schema-notice"),
        };
        Self {
            page,
            ok: true,
            title,
            lines: Vec::new(),
            details: String::new(),
            env: None,
        }
    }

    /// A change that failed: its title, the one fact a person needs when azctl's answer names
    /// one (the local environment does not run, a host does not answer, the database is from
    /// an older version), what it had done before it stopped, and azctl's message under Details.
    fn failed(page: Page, title: &str, f: &Failure) -> Self {
        let mut lines = Vec::new();
        if let Some(fact) = failure_fact(f) {
            lines.push(fact);
        }
        // a run that stopped halfway: what it had changed, and what finishes it
        lines.extend(
            f.completed
                .iter()
                .map(|c| t_args("azctl-outcome-halfway", &[("step", Arg::from(c))])),
        );
        // azctl names the command that finishes it; the window says it in words
        if let Some(n) = f.next.as_deref().and_then(model::next_words) {
            lines.push(t_args("azctl-frame-finishes", &[("next", Arg::from(n))]));
        }
        Self {
            page,
            ok: false,
            title: title.to_string(),
            lines,
            details: f.message.clone(),
            env: None,
        }
    }

    /// A local-environment change's outcome: its summary, its warnings and its plain result values
    /// (a pid, a path; not the nested environment, never a secret: those are masked anyway).
    fn brief(page: Page, a: &ActionDoc, ok: bool) -> Self {
        let mut lines = Vec::new();
        if let Some(obj) = a.result.as_object() {
            for (k, v) in obj {
                match v {
                    serde_json::Value::String(x) => lines.push(format!("{k}: {x}")),
                    serde_json::Value::Number(n) => lines.push(format!("{k}: {n}")),
                    _ => {}
                }
            }
        }
        lines.extend(a.warnings.iter().cloned());
        Self {
            page,
            ok,
            title: if ok {
                t_args("azctl-outcome-done", &[("summary", Arg::from(&a.summary))])
            } else {
                t_args("azctl-outcome-not-done", &[("summary", Arg::from(&a.summary))])
            },
            lines,
            details: String::new(),
            env: None,
        }
    }

    fn form(page: Page, why: &str) -> Self {
        Self {
            page,
            ok: false,
            title: t("azctl-outcome-form"),
            lines: vec![why.to_string()],
            details: String::new(),
            env: None,
        }
    }

    /// A change the window stopped (A1-2): it may have run in part, so the outcome says that,
    /// and what it said last - for `node provision` the steps it had done.
    fn stopped(page: Page, label: &str, said: &[String], may_have_run_in_part: bool) -> Self {
        let mut lines = Vec::new();
        if may_have_run_in_part {
            lines.push(t("azctl-outcome-stopped-part"));
        }
        let from = said.len().saturating_sub(STOPPED_SAID);
        lines.extend(
            said[from..]
                .iter()
                .map(|l| t_args("azctl-outcome-said", &[("line", Arg::from(l))])),
        );
        Self {
            page,
            ok: false,
            title: t_args("azctl-outcome-stopped", &[("label", Arg::from(label))]),
            lines,
            details: String::new(),
            env: None,
        }
    }

    fn from_action(page: Page, a: &ActionDoc, ok: bool) -> Self {
        let mut lines = Vec::new();
        if let Some(obj) = a.result.as_object() {
            for (k, v) in obj {
                let shown = match v {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                lines.push(format!("{k}: {shown}"));
            }
        }
        lines.extend(a.warnings.iter().cloned());
        Self {
            page,
            ok,
            title: if ok {
                t_args("azctl-outcome-done", &[("summary", Arg::from(&a.summary))])
            } else {
                t_args("azctl-outcome-not-done", &[("summary", Arg::from(&a.summary))])
            },
            lines,
            details: String::new(),
            env: None,
        }
    }
}

/// The one fact worth a line when a change failed, in the banners' words ([`crate::trouble`]):
/// the local environment does not run, a host does not answer, the database is from an older
/// version or lacks tables; none when azctl's message is all there is (it stays under Details).
fn failure_fact(f: &Failure) -> Option<String> {
    if trouble::outdated(&f.message) {
        return Some(t("azctl-trouble-db-tables"));
    }
    match (f.kind.as_str(), f.address.as_deref().filter(|a| !a.trim().is_empty())) {
        (azctl::api::kinds::NO_ENVIRONMENT, _) => Some(t("azctl-trouble-local-down")),
        (azctl::api::kinds::UNREACHABLE, Some(host)) => Some(t_args("azctl-trouble-silent-at", &[("host", Arg::from(host))])),
        _ => None,
    }
}

/// `logs --follow`: its job and what it brought.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Follow {
    pub job: Option<u64>,
    pub events: Vec<LogEvent>,
    pub rollups: Vec<LogRollup>,
    pub lines: usize,
    pub error: Option<Failure>,
}

/// The app's state.
pub struct AzCtl {
    /// The appkit kit (settings, data root, the settings page's state).
    pub kit: RefAny,
    pub page: Page,
    /// The environment every command runs against (`None` until azctl said its default).
    pub env: Option<String>,
    pub env_source: EnvSource,
    /// Where every job's azctl runs: the linked library (the E2E's fake only under the E2E).
    pub backend: runner::Backend,
    /// The latest document of every command, by slot.
    pub slots: BTreeMap<String, Slot>,
    pub jobs: Vec<Job>,
    pub next_job: u64,
    pub filters: Filters,
    pub forms: Forms,
    pub confirm: Option<Confirm>,
    /// The DataTables' views, by table.
    pub tables: BTreeMap<String, DataTableView>,
    pub follow: Follow,
    /// The runbook the operator works down (its steps stay in a column beside every page).
    pub runbook: Option<RunbookRun>,
    pub outcome: Option<Outcome>,
    /// The app's last word (the status bar).
    pub notice: String,
    /// The report shown on the Customers page.
    pub report_pick: Option<i64>,
    /// The payment event shown on the Customers page.
    pub payment_pick: Option<i64>,
    /// The authority request shown on the Customers page.
    pub authority_pick: Option<i64>,
    /// How many times `layout()` ran.
    pub layouts: u64,
    pub window: (f32, f32),
    /// The room the window's own controls keep at the top right (Linux and Windows draw them over the
    /// content of a `NoTitle` window; zero where they sit at the left): the page head keeps clear of it.
    pub title_right: f32,
    /// The status light's last marker (`AZCTL_LOCAL ...` is printed when it changes).
    pub local_seen: String,
    /// The environment before "Use local everywhere".
    pub env_before_local: Option<String>,
    /// The draft picked on the Prices page (its plan shows, Apply signs it).
    pub prices_pick: Option<String>,
    /// The Prices page's charts, drawn when `prices compute` answers.
    pub price_charts: prices::ChartImages,
    /// The Local page's storage view: its successive looks at the moves (`dev rebalance`) become
    /// a rate, a time to go and a run's progress here ([`moves`]); it starts again when nothing
    /// moves and when the environment goes down.
    pub moves: azctl::api::Tracker,
    /// The tracker's view of the latest look: what the storage view shows.
    pub moves_view: Option<azctl::api::RebalanceView>,
    /// This machine's memory, MB, read once at the start (none: unreadable): the Start greys out
    /// a preset that does not fit it, Add node a server that does not.
    pub host_mb: Option<u64>,
    /// The recovery key of a secrets identity `secrets init` just made, open in its own step
    /// until the person stored it ([`recovery`]); nothing else holds the key.
    pub recovery: Option<recovery::RecoveryStep>,
    /// The copy that the clipboard has not answered yet.
    pub(crate) copying: azul_appkit::copying::Copying<Copied>,
    /// The local settings (Settings > Local testing, kept in the settings file): every job's dev
    /// commands take them, the Start's presets are shaped by them.
    pub local_cfg: azctl::localcfg::LocalConfig,
    /// What Save refused on Settings > Local testing (cleared by a Save that kept the fields).
    pub lt_problems: Vec<azctl::localcfg::Problem>,
    /// The Go-live page's fields and choices ([`golive`]): what its forms hold between layouts.
    pub golive: golive::State,
    /// The Setup page's fields and open editor ([`setup`]).
    pub setup: setup::SetupState,
    /// The Local page's Local stack card: its checkboxes, Wipe's typed confirmation, the log that
    /// shows ([`stackcard`]).
    pub stack: stackcard::StackCard,
    /// The cluster-map editor's own state: its preview shown, the moves it watches ([`mapedit`]).
    pub map: mapedit::EditorState,
    /// The error banners whose Details are open, by banner (a slot's key, or the page's).
    pub details: std::collections::BTreeSet<String>,
    /// Rebuild was asked: once the planned wipe of the local environment ran, it starts again as
    /// the Local page chooses (a declined plan forgets it).
    pub start_after_wipe: bool,
    /// The fields the running jobs took their text from: emptied when the job reports a success,
    /// kept when it fails ([`jobs::Held`]).
    pub held: Held,
    /// The running change whose Stop is being asked about (Cancel or Escape on it): what it
    /// already did stays done, so it stops only on the person's word.
    pub stop_ask: Option<u64>,
    /// A close was asked while the window holds something quitting loses: the question is open.
    pub quit_asked: bool,
    /// The person answered "Quit": the next close request passes the guard. It stays set - the
    /// process is on its way out.
    pub quit_confirmed: bool,
}

impl AzCtl {
    /// The environment, `dev` until it is known.
    #[must_use]
    pub fn env_or_dev(&self) -> &str {
        self.env.as_deref().unwrap_or("dev")
    }

    /// The environments the switch offers: azctl's own, then the configuration's others.
    #[must_use]
    pub fn env_choices(&self) -> Vec<String> {
        let config = match self.doc("config").map(|d| &d.body) {
            Some(Body::Config(c)) => Some(c),
            _ => None,
        };
        args::env_choices(config)
    }

    /// The switch's place of the environment AzCtl works with (0, dev, when it is not offered).
    #[must_use]
    pub fn env_index(&self, choices: &[String]) -> usize {
        choices
            .iter()
            .position(|e| Some(e.as_str()) == self.env.as_deref())
            .unwrap_or(0)
    }

    /// The kind of the environment AzCtl works with (dev until it is known): what every
    /// decision that differs between dev, trial and live asks, never the name.
    #[must_use]
    pub fn env_kind(&self) -> azctl::api::Env {
        azctl::api::Env::of(self.env_or_dev())
    }

    /// Whether commands run against the live environment.
    #[must_use]
    pub fn is_live(&self) -> bool {
        self.env.as_deref().is_some_and(|e| azctl::api::Env::of(e).is_live())
    }

    /// The slot `key`'s document, if any.
    #[must_use]
    pub fn doc(&self, key: &str) -> Option<&Document> {
        self.slots.get(key).and_then(|s| s.doc.as_ref())
    }

    /// The jobs in flight as the job book sees them ([`jobs::JobBook`]): what may start beside
    /// them, what stopping and quitting ask.
    #[must_use]
    pub fn book(&self) -> JobBook {
        JobBook::new(
            self.jobs
                .iter()
                .map(|j| jobs::Entry {
                    id: j.id,
                    effect: j.purpose.effect(),
                    flight: j.flight.clone(),
                    label: ui::job_name(j),
                    stopping: j.stopping(),
                })
                .collect(),
        )
    }

    /// The open confirm was planned on another environment than the window works on now.
    #[must_use]
    pub fn confirm_is_stale(&self) -> bool {
        self.confirm.as_ref().is_some_and(|c| c.env != self.env)
    }

    /// What Escape does now ([`jobs::escape_does`]): the open question closes first, else the
    /// page's newest running task is asked about.
    #[must_use]
    pub fn escape(&self) -> EscapeDoes {
        let newest = self.long_jobs(self.page).map(|j| j.id).max();
        jobs::escape_does(self.quit_asked, self.stop_ask.is_some(), self.confirm.is_some(), newest)
    }

    /// What quitting now would lose, if anything ([`jobs::JobBook::quit_gate`]): the recovery
    /// key's step while the key is not ticked as stored, or a change in flight. Memory only: no
    /// keychain, no signing, no job is touched.
    #[must_use]
    pub fn quit_reason(&self) -> Option<QuitReason> {
        let key_open = self.recovery.as_ref().is_some_and(|r| !r.can_close());
        self.book().quit_gate(key_open)
    }

    /// A question goes when what it asked about is gone: the job it asked to stop ended or is
    /// stopping already, the key was ticked as stored, the change ended.
    pub fn settle_questions(&mut self) {
        if let Some(id) = self.stop_ask {
            if !self.jobs.iter().any(|j| j.id == id && !j.stopping()) {
                self.stop_ask = None;
            }
        }
        if self.quit_asked && self.quit_reason().is_none() {
            self.quit_asked = false;
        }
    }

    /// The running jobs of `page` that show their progress.
    pub fn long_jobs(&self, page: Page) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(move |j| j.page == page && j.long)
    }

    /// Whether a job fills the slot `key`.
    #[must_use]
    pub fn fetching(&self, key: &str) -> bool {
        self.slots.get(key).is_some_and(|s| s.running.is_some())
    }

    /// The status light: the latest `dev status --quick` and the start or stop running now.
    #[must_use]
    pub fn light(&self) -> local::Light {
        let slot = self.slots.get(QUICK_KEY);
        let quick = match slot.and_then(|s| s.doc.as_ref()).map(|d| &d.body) {
            Some(Body::DevStatus(d)) => Some(d),
            _ => None,
        };
        let error = slot.and_then(|s| s.error.as_ref());
        let starting = self.jobs.iter().any(|j| local::is_start(&j.label));
        let stopping = self.jobs.iter().any(|j| local::is_stop(&j.label));
        local::light(quick, error, starting, stopping)
    }

    /// The latest `dev status --quick` document, if any.
    #[must_use]
    pub fn quick(&self) -> Option<&model::DevStatusDoc> {
        match self.doc(QUICK_KEY).map(|d| &d.body) {
            Some(Body::DevStatus(d)) => Some(d),
            _ => None,
        }
    }

    /// Whether "Use local everywhere" is on (AzCtl on dev, the apps on the local environment).
    #[must_use]
    pub fn local_everywhere(&self) -> bool {
        local::everywhere(self.env.as_deref(), self.quick())
    }

    /// The disk the Disks page's table points at: `(node, disk)`.
    #[must_use]
    pub fn picked_disk(&self) -> Option<(String, String)> {
        let row = self.tables.get(ids::DISKS_TABLE)?.cursor_row().into_option()?;
        match &self.doc("disks")?.body {
            Body::Disks(d) => d
                .disks
                .get(row as usize)
                .map(|x| (x.node.clone(), x.disk.clone())),
            _ => None,
        }
    }

    /// The row the cursor of a DataTable is on: its node and its cells' text.
    fn table_row(&self, table: &str) -> Option<(String, Vec<String>)> {
        let row = self.tables.get(table)?.cursor_row().into_option()? as usize;
        match table {
            ids::LOGS_TABLE => {
                let e = view::log_rows(self).into_iter().nth(row)?;
                let cells = vec![
                    format::utc(e.at),
                    e.node.clone(),
                    e.level,
                    e.kind,
                    e.message,
                    e.count.to_string(),
                ];
                Some((e.node, cells))
            }
            ids::DISKS_TABLE => match &self.doc("disks")?.body {
                Body::Disks(d) => {
                    let x = d.disks.get(row)?;
                    let opt = |v: Option<i64>| v.map_or_else(|| "-".to_string(), |v| v.to_string());
                    let cells = vec![
                        x.node.clone(),
                        x.disk.clone(),
                        x.state.clone(),
                        opt(x.pending),
                        opt(x.reallocated),
                        opt(x.temp_c),
                        opt(x.power_on_hours),
                        x.io_errors.to_string(),
                        format::utc(x.at),
                    ];
                    Some((x.node.clone(), cells))
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn say(&mut self, notice: String) {
        println!("AZCTL_NOTICE {notice}");
        self.notice = notice;
    }
}

// ==== What the callbacks carry ====

/// What a DataTable's context menu does with the row the cursor is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAct {
    Copy,
    NodeLog,
    NodeDisks,
}

/// The runbook being worked down: which one, and the steps ticked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunbookRun {
    pub id: usize,
    pub done: Vec<bool>,
}

impl RunbookRun {
    /// Steps ticked.
    #[must_use]
    pub fn ticked(&self) -> usize {
        self.done.iter().filter(|d| **d).count()
    }
}

/// A button's or a row's act.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// A button of the Local page's Local stack card.
    Stack(stackcard::StackAct),
    Page(Page),
    /// A sub-page of a page (the sidebar's row under it).
    Section(Page, usize),
    Refresh,
    Cancel(u64),
    DismissOutcome,
    Live(String),
    Suggestion(usize),
    PlanOrder,
    PlanProvision,
    PlanOverflow,
    FollowStart,
    FollowStop,
    Trace,
    DiskStatus,
    PlanEvacuate,
    PlanRebalance,
    NetCheck,
    SpeedTest,
    SelfTest,
    PlanRotate,
    PlanIssuerKeys,
    /// `secrets rotate node-admin <node>`.
    PlanAdminRotate(String),
    PlanAdminRotateAll,
    /// Re-key: the plan of a block's new key, then its confirm.
    PlanBlockRekey(String),
    /// New database token: the plan of one server's fresh database token, then its confirm.
    PlanTokenGive(String),
    PlanAnchorAll,
    ShowReport(i64),
    PlanDecide,
    SubmitReport,
    ShowDrive(String),
    ShowDriveField,
    PlanRevoke,
    PlanUnblock(String),
    ShowPayment(i64),
    PlanAccept,
    PlanStopMandate,
    /// Cash by post: `payments cash show <the typed code>` (CONTRACT cash v1).
    CashShow,
    /// `payments cash activate <code> --received <cents> [--accept-short]`, planned.
    PlanCashActivate,
    /// `payments cash reject <code> --reason ..`, planned.
    PlanCashReject,
    /// `drives ban <the shown drive> --reason .. --grace ..`, planned (CONTRACT ban v1).
    PlanBan,
    /// `drives unban <the shown drive>`, planned.
    PlanUnban,
    /// `drives delete-objects <the shown drive> ...`, planned.
    PlanDeleteObjects,
    /// Finance: take the Returns and Projection fields and fetch again.
    FinanceApply,
    /// Finance: write the quarter's BZSt CSV.
    FinanceCsv,
    /// Finance: export the quarter for the tax advisor (DATEV).
    FinanceDatev,
    /// `finance filed ustva <month>`.
    PlanFiledUstva,
    /// `finance filed oss <quarter>`.
    PlanFiledOss,
    /// `finance post`.
    PlanFinancePost,
    /// Finance, Costs & assets: take the calculator's fields and fetch again.
    FinanceCalc,
    /// Finance, Books: take the year and fetch again.
    FinanceBooksYear,
    /// Finance, Abroad: take the jurisdiction's code and fetch again.
    FinanceAbroadCode,
    /// Finance: write the month's UStVA XML for Mein ELSTER's upload.
    FinanceUstvaXml,
    /// Finance: write the quarter's ZM CSV.
    FinanceZm,
    /// Finance: export the year's books (bookings, assets, invoices, DATEV).
    FinanceExport,
    /// Finance: write the year's E-Bilanz (XBRL).
    FinanceEbilanz,
    /// Finance: write the year's balance sheet for the deposit.
    FinanceDeposit,
    /// `finance yearend --post --year Y`, planned.
    PlanYearend,
    ShowAuthority(i64),
    PlanRespond,
    SubmitAuthority,
    PlanRollout,
    PlanHalt,
    PlanResume,
    PlanRollback,
    PickRelease(String),
    DevStatus,
    OpenKitSettings,
    Toggle(Toggle),
    /// The local environment's Start, with the page's choices (a preset or Custom with its nodes
    /// and layout, processes or VMs).
    LocalUp,
    /// The Start's choice: its index in `local::StartChoice::ALL`.
    LocalPreset(usize),
    /// Add disk: one more disk for this node of the running environment.
    LocalDiskAdd(String),
    /// Add node: one more server for the running environment (the v1 store).
    LocalNodeAdd,
    /// Evacuate: the plan of emptying this disk of the running environment, then its confirm.
    PlanDevEvacuate { node: String, disk: String },
    /// Stop: `dev down` (the data stays until the next start).
    LocalDown,
    /// Start of a kept environment that does not run, and Restart of a half-running one: `dev
    /// up` on it starts what is down and keeps its data.
    LocalResume,
    /// Rebuild (a local database from an older version): the plan of `dev down --wipe`, its
    /// confirm, then the Start as the Local page chooses.
    LocalRebuild,
    /// An error banner's Details: shown or hidden (the banner's key).
    Details(String),
    /// `dev drive create` with the page's tier and name.
    CreateDrive,
    /// `dev drive delete <id>`, planned.
    PlanDeleteDrive(String),
    /// A copy button: what it copies (the notice names it), the value.
    Copy { what: String, value: String },
    /// The Logs page's Node log of the node (a row's context menu).
    LogsOf(String),
    /// The Disks page with the node's disks read (a row's context menu).
    DisksOf(String),
    /// A DataTable's context menu: `what` on the row the cursor is on.
    TableRow { table: &'static str, what: RowAct },
    /// Keys & secrets: the repository typed becomes azctl's secrets repo.
    SetSecretsRepo,
    /// Keys & secrets: a local secrets repo, planned.
    PlanSecretsInit,
    /// Images: import a CI build (the run id or folder typed).
    ImageImport,
    /// Capacity / Buckets: `offsite repair` of the object typed, planned.
    PlanOffsiteRepair,
    /// Capacity / Buckets: Finish move of a bucket whose move's sweep is pending (`bucket sweep
    /// <bucket>`, at once: it only finishes what the move began).
    BucketSweep(String),
    /// Alerts: a silence's Expire (`alerts silence expire <id>`, no confirm: it ends the
    /// silence, what it held back pages).
    SilenceExpire(i64),
    /// A planned map change a row offers (a disk's next step).
    PlanRequest(ActionRequest),
    /// Images: reproduce the prepared image locally.
    ImageReproduce { slug: String, version: String },
    /// Images: sign the prepared image (the passphrase typed goes to azctl's stdin).
    ImageSign { slug: String, version: String },
    /// Images: upload the signed image.
    ImageUpload { slug: String, version: String },
    /// Images: verify an uploaded image.
    ImageVerify { slug: String, version: String },
    /// Images: activate a verified image with the approval file typed (planned).
    PlanImageActivate { slug: String, version: String },
    /// Images: retire an image (planned).
    PlanImageRetire { slug: String, version: String },
    /// Images: collect what retired images left (planned).
    PlanImageGc,
    /// Images: roll the version out (the Releases page with the version filled in).
    ImageRollout(String),
    /// Runbooks: start working down the runbook (its index in `runbooks::ALL`).
    RunbookStart(usize),
    /// Runbooks: tick or untick a step of the runbook being worked down.
    RunbookStep(usize),
    /// Runbooks: open the page a step names.
    RunbookGo(usize),
    /// Runbooks: close the runbook being worked down.
    RunbookClose,
    /// Disks / Locate: where the typed object's chunks lie.
    LocateObject,
    /// Disks / Locate: where one chunk lies (empty: the typed id).
    LocateChunk(String),
    /// A disk's live shards (a disk box's window, a row's menu): Disks / Locate shows them.
    LocateDisk { node: String, disk: String },
    /// A disk box's window: the node's disks read.
    DiskStatusOf(String),
    /// A disk box's window: the node's rebalance planned.
    PlanRebalanceOf(String),
    /// A disk box's window: the disk's evacuation planned.
    PlanEvacuateOf { node: String, disk: String },
    /// "Use local everywhere": `dev use-local`, planned; once it ran AzCtl works on dev too.
    PlanUseLocal,
    /// "Back to default": `dev use-default`, planned; once it ran AzCtl goes back to the
    /// environment it had before.
    PlanUseDefault,
    /// `dev open-azdrive`.
    OpenAzDrive,
    /// `dns failover enable` (true) or `disable`, planned (D36).
    PlanFailover(bool),
    /// `cert schedule`, planned.
    PlanCertSchedule,
    /// `dns check`: which of the failover domain's DNS provider's APIs answers its token
    /// (Settings).
    DnsCheck,
    /// `providers set <provider> --set <field>=<value>` (Settings: the DNS provider's API).
    SetProviderField { provider: String, field: String, value: String },
    /// `firewall status` (Network): it asks the providers per server, so on a button.
    FirewallCheck,
    /// `vswitch set` with the Network page's fields, planned; `true`: off the vSwitch.
    PlanVswitch(bool),
    /// `dns forget <name> --node <node>`, planned: the confirm asks in the operator's words.
    PlanForget { name: String, node: String },
    /// `alerts test`: the watcher sends a test alert on its next run (Alerts).
    AlertTest,
    /// `alerts mute <class> --for 2h` for the alert's node or block (Alerts).
    AlertMute {
        class: String,
        node: Option<i64>,
        block: Option<i64>,
    },
    /// `alerts unmute <class>` for the mute's node or block (Alerts).
    AlertUnmute {
        class: String,
        node: Option<i64>,
        block: Option<i64>,
    },
    /// Prices: a draft picked, its plan fetched.
    PricesPick(String),
    /// Prices: the Compute tab's fields taken, `prices compute` fetched.
    PricesCompute,
    /// `prices draft seed`, planned.
    PlanPricesSeed,
    /// `prices apply <draft> [--from ..]`, planned.
    PlanPricesApply(String),
    /// `prices draft compute <name> ...` with the Compute tab's fields, planned.
    PlanPricesDraftCompute,
    /// `prices schedule ...` with the Changes tab's fields, planned.
    PlanPricesSchedule,
    /// The wizard's Register: `server add` with its details and costs, planned (Servers).
    PlanServerAdd,
    /// Look for a server's report: `server status <id>` (the id given, else the wizard's field).
    ServerWatch(String),
    /// `server confirm <id>`: its admitted disks into burn-in in the draft (no confirm: it only
    /// edits the draft; `map apply` publishes).
    ServerConfirm(String),
    /// `server drain <id>`, planned.
    PlanServerDrain(u32),
    /// `server remove <id>`, planned.
    PlanServerRemove(u32),
    /// `disk replace <serial>` from the Replace field, planned.
    PlanDiskReplace,
    /// Pending changes' Confirm: `map apply`, planned.
    PlanMapApply,
    /// The cluster-map editor's buttons ([`mapedit`]).
    Map(mapedit::MapAct),
    /// A disk's Burn in: `disk burnin <node> <disk> --confirm <serial>` with the serial typed
    /// into the page's field, planned.
    PlanDiskBurnin { node: String, disk: String },
    /// A burning disk's Stop: `disk burnin-abort <node> <disk>`, planned.
    PlanDiskBurninAbort { node: String, disk: String },
    /// "Health check": `check` (Health).
    HealthCheck,
    /// `repair now` on every server (Health).
    RepairNow,
    /// `repair pause --for 4h` on every server (Health).
    RepairPause,
    /// `repair resume` on every server (Health).
    RepairResume,
    /// `scrub start --disk <id> --deep` (Health).
    ScrubDeep(u32),
    /// `disk compact <id>`, planned (Health).
    PlanDiskCompact(u32),
    /// `disk compact <id> --abort`: the disk back at once (Health).
    CompactAbort(u32),
    /// The recovery step's Copy: the key onto the clipboard (marked secret).
    RecoveryCopy,
    /// The recovery step's Save to file: the key as an age identity file where the person picks.
    RecoverySave,
    /// The recovery step's tick "I stored it somewhere safe" (on, off).
    RecoveryStored,
    /// The recovery step's Close, once the key is stored: the key is gone from AzCtl.
    RecoveryClose,
    /// Settings > Local testing's Save: the fields become the local settings, if nothing is wrong.
    LocalSettingsSave,
    /// Look again: what the settings find, asked anew.
    LocalSettingsLook,
    /// Reset: every field found by itself or at its default again (Save keeps it).
    LocalSettingsReset,
    /// Browse...: the system's dialog picks a file (or a folder) for a path field.
    Browse { field: Field, folder: bool },
    /// Use: another place a program was found becomes the field's path.
    LocalSettingsUse { field: Field, path: String },
    /// A button of the Go-live page's screens ([`golive::GAct`]).
    GoLive(golive::GAct),
    /// A button of the Setup page: the checklist's, or a setup screen's ([`setup::act`]).
    Setup(setup::SetupAct),
}

/// The app and an act (a button's or a row's data).
pub struct ActRef {
    pub app: RefAny,
    pub act: Act,
}

/// The data of a button or row doing `act`.
#[must_use]
pub fn act_ref(app: &RefAny, act: Act) -> RefAny {
    RefAny::new(ActRef {
        app: app.clone(),
        act,
    })
}

/// The segmented controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seg {
    Env,
    LogsSince,
    LogsLevel,
    /// The local environment's nodes: processes or VMs.
    LocalMode,
    /// The Add-server wizard's steps (Servers & disks).
    ServersStep,
    /// The language of the app's words (Settings): appkit's choice.
    Language,
    /// The Disks page's boxes: every disk, the problems, the burn-ins, the drains.
    DisksFilter,
    /// The Disks page: boxes or the table.
    DisksView,
}

/// The app and a segmented control.
pub struct SegRef {
    pub app: RefAny,
    pub seg: Seg,
}

/// The app and a text field.
pub struct FieldRef {
    pub app: RefAny,
    pub field: Field,
}

/// The app, a form field and the values its DropDown offers ([`ui::pick`]): a pick writes the
/// value at its index into the field.
pub struct PickRef {
    pub app: RefAny,
    pub field: Field,
    /// The choices' values, in the DropDown's order.
    pub values: Vec<String>,
}

/// The app and a DataTable.
pub struct TableRef {
    pub app: RefAny,
    pub table: &'static str,
}

/// A DataTable's rows: each cell's text and the number it sorts by.
pub struct TableRows {
    pub cells: Vec<Vec<(String, f64)>>,
}

// ==== Jobs ====

/// What to run.
struct JobSpec {
    purpose: Purpose,
    args: Vec<String>,
    page: Page,
    label: String,
    long: bool,
    /// `--env <env>` before the arguments (not for the first `config show`).
    with_env: bool,
    /// Text azctl reads as its stdin (a passphrase): never printed, never kept.
    stdin: Option<String>,
    /// The run's own variables (a secret a form hands azctl): never printed, never arguments.
    vars: Vec<(String, String)>,
}

/// Runs `spec` on the linked azctl on a Thread of its own; the job's id, or none when the same
/// thing is in flight already (the notice says so and nothing started).
fn start_job(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, spec: JobSpec) -> Option<u64> {
    let env = if spec.with_env { s.env.clone() } else { None };
    // the commands the library answers typed run as typed calls, the rest as command lines
    let work = match runner::Call::of_args(&spec.args) {
        Some(call) if spec.stdin.is_none() => runner::Work::Call { call, env },
        _ => runner::Work::Args(actions::full_args(env.as_deref(), &spec.args)),
    };
    start_work(app, s, info, spec, work)
}

/// The flight `spec` starts with, or none when it does not start: a change, or the plan of one,
/// whose flight a change in flight holds waits, and the notice names the one that runs.
fn admitted(s: &mut AzCtl, spec: &JobSpec, env: Option<&str>) -> Option<Option<FlightKey>> {
    let flight = jobs::flight_of(&spec.purpose, &spec.args, env);
    match s.book().admit(flight.as_ref()) {
        Admit::Go => Some(flight),
        Admit::Busy(running) => {
            println!("AZCTL_BUSY {running}");
            s.say(t_args("azctl-notice-already-running", &[("label", Arg::from(running))]));
            None
        }
    }
}

/// Runs `work` for `spec` on a Thread of its own (a typed call a page made itself, or what
/// [`start_job`] made of the spec's arguments); the job's id. Every job starts here, so the one
/// rule for "the same thing twice" is here: a change, or the plan of one, whose flight a change
/// holds does not start, and the notice names the one that runs (A1-3, A1-19, X-AR4-31).
fn start_work(
    app: &RefAny,
    s: &mut AzCtl,
    info: &mut CallbackInfo,
    spec: JobSpec,
    work: runner::Work,
) -> Option<u64> {
    let env = if spec.with_env { s.env.clone() } else { None };
    let flight = admitted(s, &spec, env.as_deref())?;
    let args = actions::full_args(env.as_deref(), &spec.args);
    let id = s.next_job;
    s.next_job += 1;
    let cancel = Arc::new(AtomicBool::new(false));
    println!("AZCTL_RUN {id} {}", args.join(" "));
    let typed = match &work {
        runner::Work::Call { call, env } => Some((call.command(), env.clone())),
        runner::Work::Args(_) => None,
    };
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(JobInit {
                id,
                backend: s.backend.clone(),
                work,
                stream: matches!(spec.purpose, Purpose::Follow),
                stdin: spec.stdin.clone(),
                vars: spec.vars,
                local: Some(s.local_cfg.clone()),
                cancel: cancel.clone(),
                // a stopped read is let go after a few seconds; a change is waited for (A1-2)
                grace: jobs::grace_of(spec.purpose.effect()),
                on_event: on_job as WriteBackCallbackType,
            }),
            app.clone(),
            runner::job_thread,
        ),
    );
    s.jobs.push(Job {
        id,
        purpose: spec.purpose,
        page: spec.page,
        label: spec.label,
        started: std::time::Instant::now(),
        cancel,
        progress: Tail::new(runner::TAIL_LINES),
        long: spec.long,
        typed,
        flight,
        env,
    });
    Some(id)
}

/// Fetches the slot of `fetch` for `page` (a running fetch of it is left alone).
fn fetch(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, f: Fetch, page: Page, long: bool) {
    if s.fetching(&f.key) {
        return;
    }
    let spec = JobSpec {
        purpose: Purpose::Fetch { key: f.key.clone() },
        args: f.args.clone(),
        page,
        label: f.args.join(" "),
        long,
        with_env: true,
        stdin: None,
        vars: Vec::new(),
    };
    if let Some(id) = start_job(app, s, info, spec) {
        s.slots.entry(f.key).or_default().begin(id, f.args);
    }
}

/// Fetches what `page` shows: its stale slots, or with `force` all of them (and its on-demand
/// slots that hold a document, again with their arguments).
fn fetch_page(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, page: Page, force: bool) {
    if s.env.is_none() {
        return; // the page fetches once azctl said its default environment
    }
    let now = format::now();
    for f in page.fetches(&s.filters) {
        let due = force
            || s
                .slots
                .get(&f.key)
                .is_none_or(|slot| slot.stale_after(now, pages::max_age(&f.key)));
        if due {
            fetch(app, s, info, f, page, false);
        }
    }
    if force {
        let again: Vec<Fetch> = s
            .slots
            .iter()
            .filter(|(key, slot)| {
                refetched_with(key) == Some(page) && slot.doc.is_some() && !slot.args.is_empty()
            })
            .map(|(key, slot)| Fetch {
                key: key.clone(),
                args: slot.args.clone(),
            })
            .collect();
        for f in again {
            fetch(app, s, info, f, page, false);
        }
    }
}

/// The page whose refresh fetches an on-demand slot again (the cheap reads; the checks the
/// operator started - net, speed, selftest, trace - run only on their buttons).
fn refetched_with(key: &str) -> Option<Page> {
    if key.starts_with("live:") {
        return Some(Page::Overview);
    }
    match key {
        "disk-status" => Some(Page::Disks),
        "report-show" | "incident-drive" | "payment-show" | "authority-show" | "cash-show" => {
            Some(Page::Customers)
        }
        _ => None,
    }
}

/// The drive the Incidents tab shows (`incident drive`), else the one typed.
fn shown_drive(s: &AzCtl) -> String {
    match s.doc("incident-drive").map(|d| &d.body) {
        Some(Body::IncidentDrive(d)) if !d.drive.id.is_empty() => d.drive.id.clone(),
        _ => s.forms.get(Field::DriveId).trim().to_string(),
    }
}

/// Shows `page` and fetches what it needs.
fn show_page(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, page: Page) {
    // a sub-page another page shows (the Disks page's list is Servers & disks' Disks): that one
    let page = match page.alias(s.filters.section(page)) {
        Some((host, i)) => {
            s.filters.set_section(host, i);
            host
        }
        None => page,
    };
    if s.page != page {
        s.page = page;
    }
    println!("AZCTL_PAGE {}", page.name());
    fetch_page(app, s, info, page, false);
}

/// The Logs page's Node log of `node`.
fn node_log(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, node: &str) {
    s.filters.logs_node = node.to_string();
    s.forms.set(Field::LogsNode, node);
    s.filters.set_section(Page::Logs, place::LOGS_NODE);
    s.page = Page::Logs;
    println!("AZCTL_PAGE {}", Page::Logs.name());
    fetch_page(app, s, info, Page::Logs, true);
}

/// The Disks page with `node`'s disks read.
fn node_disks(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, node: &str) {
    s.forms.set(Field::DiskNode, node);
    show_page(app, s, info, Page::Disks);
    fetch(
        app,
        s,
        info,
        Fetch::new("disk-status", &["disk", "status", node]),
        Page::Disks,
        false,
    );
}

/// Every command runs against `env` from now on: the documents of the old one go.
fn set_env(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, env: &str, source: EnvSource) {
    if s.env.as_deref() == Some(env) {
        return;
    }
    s.env = Some(env.to_string());
    s.env_source = source;
    println!("AZCTL_ENV {env} {}", source.describe());
    // the configuration lists every environment: the new one's providers, before it is cleared
    refresh_providers(s);
    if source != EnvSource::Fallback {
        // a choice: the old environment's documents are not this one's
        stop_follow(s);
        s.slots.clear();
        s.tables.clear();
        s.outcome = None;
        s.confirm = None;
        s.report_pick = None;
        s.payment_pick = None;
        s.authority_pick = None;
    }
    let page = s.page;
    fetch_page(app, s, info, page, false);
}

/// Whether the environment AzCtl works with has a provider set up ([`netops::providers_set_up`]).
fn refresh_providers(s: &mut AzCtl) {
    let config = match s.doc("config").map(|d| &d.body) {
        Some(Body::Config(c)) => Some(c),
        _ => None,
    };
    let on = netops::providers_set_up(config, s.env_or_dev());
    s.filters.providers = on;
}

/// Plans an action: its `--dry-run`, then the confirm.
fn plan(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, request: Result<ActionRequest, String>) {
    let page = s.page;
    let request = match request {
        Ok(r) => r,
        Err(why) => {
            s.say(t_args("azctl-notice-form", &[("why", Arg::from(&why))]));
            s.outcome = Some(Outcome::form(page, &why));
            return;
        }
    };
    println!("AZCTL_PLANNING {}", request.label());
    let spec = JobSpec {
        purpose: Purpose::Plan(request.clone()),
        args: request.plan_args(),
        page,
        label: format!("plan: {}", request.label()),
        long: false,
        with_env: true,
        stdin: None,
        vars: request_vars(s, &request),
    };
    start_job(app, s, info, spec);
}

/// The confirm's Confirm: the plan's arguments with `--yes`.
fn run_confirmed(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    // a plan made on another environment than the window works on now never runs (set_env clears
    // the confirm; this is the second line, A1-8)
    if s.confirm_is_stale() {
        decline(s);
        return;
    }
    let Some(c) = s.confirm.take() else {
        return;
    };
    println!("AZCTL_CONFIRM {}", c.request.label());
    let spec = JobSpec {
        purpose: Purpose::Run(c.request.clone()),
        args: c.request.run_args(),
        page: c.page,
        label: c.request.label().to_string(),
        long: c.request.long_running(),
        with_env: true,
        stdin: None,
        vars: request_vars(s, &c.request),
    };
    // not started (the same thing runs): the forms keep what they hold, the plan is dropped
    if start_job(app, s, info, spec).is_none() {
        return;
    }
    if c.request.kind == ActionKind::ServerAdd {
        // handed to the run: AzCtl keeps no copy
        s.forms.clear(Field::SrvIpmiPassword);
    }
    if let ActionKind::Setup(label) = c.request.kind {
        setup::forget_secret(s, label);
    }
}

/// The variables an action's plan and run get: the secrets its form holds, which never go on
/// the command line (`server add`'s IPMI password).
fn request_vars(s: &AzCtl, request: &ActionRequest) -> Vec<(String, String)> {
    match request.kind {
        ActionKind::ServerAdd => servers::add_vars(&s.forms),
        ActionKind::Setup(label) => setup::vars_of(s, label),
        _ => Vec::new(),
    }
}

/// The confirm's Cancel (and Escape, and its close button): nothing runs.
fn decline(s: &mut AzCtl) {
    s.start_after_wipe = false;
    if let Some(c) = s.confirm.take() {
        println!("AZCTL_DECLINED {}", c.request.label());
        s.say(t_args("azctl-notice-not-done", &[("label", Arg::from(ui::action_words(c.request.label())))]));
    }
}

/// Cancels job `id`: its run's cancel flag stops the command at its next await (a change: at its
/// next checkpoint, or when it ends - it is waited for).
fn cancel_job(s: &mut AzCtl, id: u64) {
    if let Some(job) = s.jobs.iter().find(|j| j.id == id) {
        job.cancel.store(true, Ordering::Relaxed);
        println!("AZCTL_CANCEL {id}");
    }
}

/// Cancel and Escape on job `id`: a read or a stream stops at once; a change asks first, because
/// what it already did stays done and it may have run in part (A1-2).
fn ask_stop(s: &mut AzCtl, id: u64) {
    match s.book().stop(id) {
        Stop::Now => cancel_job(s, id),
        Stop::Ask => {
            s.stop_ask = Some(id);
            println!("AZCTL_STOP_ASKED {id}");
        }
    }
}

/// The stop question's Stop: the change is asked to stop.
fn stop_confirmed(s: &mut AzCtl) {
    if let Some(id) = s.stop_ask.take() {
        cancel_job(s, id);
    }
}

/// The stop question's Keep running (or its close, or Escape): the change goes on.
fn keep_running(s: &mut AzCtl) {
    if s.stop_ask.take().is_some() {
        println!("AZCTL_STOP_KEPT");
    }
}

/// Starts `logs --follow` with the Logs page's choices.
fn start_follow(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    if s.follow.job.is_some() {
        return;
    }
    let mut args = Page::Logs
        .fetches(&s.filters)
        .into_iter()
        .next()
        .map(|f| f.args)
        .unwrap_or_else(|| vec!["logs".to_string()]);
    args.push("--follow".to_string());
    let spec = JobSpec {
        purpose: Purpose::Follow,
        args,
        page: Page::Logs,
        label: "logs --follow".to_string(),
        long: true,
        with_env: true,
        stdin: None,
        vars: Vec::new(),
    };
    if let Some(id) = start_job(app, s, info, spec) {
        s.follow = Follow {
            job: Some(id),
            ..Follow::default()
        };
    }
}

/// Stops `logs --follow`.
fn stop_follow(s: &mut AzCtl) {
    if let Some(id) = s.follow.job {
        cancel_job(s, id);
    }
}

/// What a command printed when it printed no document: its own last stderr lines say more.
fn with_stderr(parsed: Parsed, stderr_tail: &[String]) -> Parsed {
    match parsed {
        Parsed::Bad(why) if !stderr_tail.is_empty() => {
            let said: Vec<String> = stderr_tail
                .iter()
                .rev()
                .take(3)
                .map(|l| model::without_commands(l))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            Parsed::Bad(format!("{why}; azctl said: {}", said.join(" | ")))
        }
        other => other,
    }
}

/// The DataTables whose rows the slot `key`'s document fills: a refetch changes their rows (the
/// Logs table's rows are also what `logs --follow` brings).
#[must_use]
pub fn tables_of(key: &str) -> &'static [&'static str] {
    match key {
        "logs" => &[ids::LOGS_TABLE],
        "disks" => &[ids::DISKS_TABLE],
        _ => &[],
    }
}

/// The rows of `which` changed: each table orders them again by the sort and the filters its
/// view keeps (azul's DataTable cannot tell by itself); the scroll position and the selection
/// stay.
fn rows_changed(tables: &mut BTreeMap<String, DataTableView>, which: &[&str]) {
    for table in which {
        if let Some(view) = tables.get_mut(*table) {
            view.invalidate_order();
        }
    }
}

/// The marker of a fetch's answer.
fn mark(page: Page, key: &str, parsed: &Parsed) {
    match parsed {
        Parsed::Doc(d) if d.findings => println!("AZCTL_FINDINGS {} {key}", page.name()),
        Parsed::Doc(_) => println!("AZCTL_LOADED {} {key}", page.name()),
        Parsed::Error(f) => println!("AZCTL_ERROR {} {}", page.name(), f.kind),
        Parsed::Bad(_) => println!("AZCTL_ERROR {} failed", page.name()),
    }
}

/// A failure from bad output.
fn bad(why: String) -> Failure {
    Failure {
        kind: azctl::api::kinds::FAILED.to_string(),
        message: why,
        ..Failure::default()
    }
}

/// Job `id` ended: its answer goes where its purpose says.
fn finish_job(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, id: u64, done: JobDone) {
    let Some(at) = s.jobs.iter().position(|j| j.id == id) else {
        return;
    };
    let job = s.jobs.remove(at);
    // one decision for how it ended: a stop that came after the command had ended by itself
    // (an order that went through) is a finished job, never "cancelled" (A1-4)
    let ending = Ending::of(&done, job.purpose.effect());
    let exit = if ending.has_answer() {
        done.exit.map_or_else(|| "killed".to_string(), |c| c.to_string())
    } else {
        "cancelled".to_string()
    };
    println!("AZCTL_DONE {id} {exit} {}", job.label);
    let page = job.page;
    if let Ending::Stopped { may_have_run_in_part } = ending {
        match &job.purpose {
            Purpose::Fetch { key } => {
                if let Some(slot) = s.slots.get_mut(key) {
                    slot.abandon(id);
                }
            }
            Purpose::Follow => s.follow.job = None,
            // a change that was stopped may have run in part: say so, with what it said last,
            // and read the page again (A1-2)
            Purpose::Run(_) | Purpose::Submit { .. } => {
                let said = job.progress.lines();
                let mut stopped = Outcome::stopped(page, &ui::job_name(&job), &said, may_have_run_in_part);
                stopped.env.clone_from(&job.env);
                s.outcome = Some(stopped);
                fetch_page(app, s, info, page, true);
            }
            Purpose::Plan(_) => {}
        }
        // it did not report: the forms keep the text it took
        release_held(s, id, false);
        s.say(t_args("azctl-notice-cancelled", &[("label", Arg::from(ui::job_name(&job)))]));
        return;
    }
    let changes = job.purpose.changes();
    let job_env = job.env.clone();
    let mut parsed = match &done.spawn_error {
        Some(e) => Parsed::Error(Failure {
            kind: azctl::api::kinds::FAILED.to_string(),
            message: format!("the command did not run to its end: {e}"),
            ..Failure::default()
        }),
        None => match (done.answer.clone(), job.typed.clone()) {
            // a typed call: the library's struct, no JSON in between
            (Some(answer), Some((command, env))) => model::of_answer(answer, env.as_deref(), command),
            _ => with_stderr(model::parse(&done.stdout, done.exit), &done.stderr_tail),
        },
    };
    match job.purpose {
        Purpose::Fetch { key } => {
            let ran = s.light().state.runs();
            mark(page, &key, &parsed);
            // the storage view's look, once per answer: the old document a failed fetch leaves
            // in the slot is no new look
            let fresh_moves = match &parsed {
                Parsed::Doc(Document {
                    body: Body::Rebalance(d),
                    ..
                }) if key == moves::REBALANCE_KEY => Some(d.clone()),
                _ => None,
            };
            let fresh_map_moves = mapedit::fresh_moves(&key, &parsed);
            let _ = s
                .slots
                .entry(key.clone())
                .or_default()
                .finish(id, parsed, format::now());
            rows_changed(&mut s.tables, tables_of(&key));
            // a pairing goes on by itself: its code shown, it waits for the phone; paired, the
            // approver list is read again
            if key == setup::relkeys::PAIR_KEY || key == setup::relkeys::PAIR_CODE_KEY {
                setup::relkeys::answered(app, s, info, &key);
            }
            // the configuration says whether a provider is set up: its cards and its servers
            if key == "config" {
                let before = s.filters.providers;
                refresh_providers(s);
                if s.filters.providers != before {
                    let shown = s.page;
                    fetch_page(app, s, info, shown, false);
                }
            }
            // the Prices page's charts are drawn once per answer, not on every layout
            if key == prices::COMPUTE_KEY {
                prices::render_charts(s);
            }
            if let Some(d) = fresh_moves {
                s.moves_view = Some(s.moves.push(d));
            }
            if let Some(d) = fresh_map_moves {
                mapedit::took_moves(s, d);
            }
            // the environment came up or went down: the Local page's keys and logs again
            // (on any page: a keys slot holding only an error would not be fetched again)
            if key == QUICK_KEY && s.light().state.runs() != ran {
                // a stopped environment's moves are gone with it, a started one's begin anew
                s.moves = azctl::api::Tracker::default();
                s.moves_view = None;
                let rest: Vec<Fetch> = Page::Local
                    .fetches(&s.filters)
                    .into_iter()
                    .filter(|f| f.key != QUICK_KEY)
                    .collect();
                for f in rest {
                    fetch(app, s, info, f, Page::Local, false);
                }
            }
        }
        Purpose::Plan(request) => {
            let failure = match parsed {
                Parsed::Doc(Document {
                    body: Body::Action(plan),
                    ..
                }) if plan.dry_run => {
                    // the confirm runs what the plan showed: its draft, its file
                    if offer_plan(s, &job_env, &request, plan, page) {
                        println!("AZCTL_PLAN {}", request.label());
                    }
                    None
                }
                Parsed::Error(f) => Some(f),
                Parsed::Bad(why) => Some(bad(why)),
                Parsed::Doc(_) => Some(bad(
                    "azctl answered with no plan".to_string(),
                )),
            };
            if let Some(f) = failure {
                println!("AZCTL_ERROR {} {}", page.name(), f.kind);
                s.outcome = Some(Outcome::failed(
                    page,
                    &format!("No plan for {}", request.label()),
                    &f,
                ));
            }
        }
        Purpose::Run(request) => {
            if matches!(request.kind, ActionKind::SecretsInit | ActionKind::Setup(setup::SECRETS_INIT)) {
                // a new identity's private key: its own step, never the outcome or a log
                let step = recovery::RecoveryStep::of_answer(done.answer.as_ref())
                    .or_else(|| recovery::RecoveryStep::take_from(&mut parsed));
                if let Some(step) = step {
                    println!("AZCTL_RECOVERY_SHOWN");
                    s.recovery = Some(step);
                }
            }
            if done_action(&parsed) {
                after_local_change(app, s, info, request.kind);
            }
            // Rebuild's start follows a wipe that ran; one that failed forgets it
            if request.kind == ActionKind::DevDownWipe {
                s.start_after_wipe = false;
            }
            if request.kind == ActionKind::ServerAdd {
                // the wizard's next steps read the new server's id and its boot instructions
                if let Parsed::Doc(d) = &parsed {
                    if let Body::Action(a) = &d.body {
                        if let Some((id, _)) = servers::added(&a.result) {
                            s.forms.set(Field::SrvWatchId, &id);
                            s.filters.servers_server = id;
                        }
                    }
                    let kept = s.slots.entry(servers::ADDED_KEY.to_string()).or_default();
                    kept.doc = Some(d.clone());
                }
            }
            let ok = finish_change(s, page, request.label(), parsed);
            setup::mapkey::ran(s, request.label(), ok);
            outcome_on(s, &job_env);
            release_held(s, id, ok);
            fetch_page(app, s, info, page, true);
        }
        Purpose::Submit { label } => {
            if label == "server confirm" {
                // the wizard shows which disks went into burn-in and which were refused
                if let Parsed::Doc(d) = &parsed {
                    let kept = s.slots.entry(servers::CONFIRMED_KEY.to_string()).or_default();
                    kept.doc = Some(d.clone());
                }
            }
            if label == setup::mapkey::KIT_MAKE {
                // the sheet has a new root key: the screen's own step, never the outcome or a log
                setup::mapkey::take_sheet(s, &mut parsed);
            }
            let ok = finish_change(s, page, &label, parsed);
            outcome_on(s, &job_env);
            release_held(s, id, ok);
            // a setting changed: the configuration is read again (it says which providers show)
            if label == "config set" {
                fetch(app, s, info, Fetch::new("config", &["config", "show"]), Page::Settings, false);
            }
            fetch_page(app, s, info, page, true);
        }
        Purpose::Follow => {
            s.follow.job = None;
            if let Parsed::Error(f) = parsed {
                s.follow.error = Some(f);
            }
        }
    }
    // the stop came after the change had ended: it is shown as the change it was, and says so
    if ending == Ending::StoppedButDone && changes {
        if let Some(o) = s.outcome.as_mut() {
            o.lines.push(t("azctl-outcome-cancel-late"));
        }
    }
    // M51: the call's connect rebuilt the local stack's database or migrated a trial or live
    // one; said once, on the page the call was for
    if let Some(change) = azctl::api::schema_notice() {
        s.outcome = Some(Outcome::schema(page, &change));
    }
}

/// A plan that came back: the confirm opens only when it was asked on the environment the window
/// works on now. A plan that crossed an environment switch is dropped with a word: its steps and
/// prices are the other environment's, and the confirm would have asked about them under this
/// one's name (A1-8). Whether it opened.
fn offer_plan(
    s: &mut AzCtl,
    job_env: &Option<String>,
    request: &ActionRequest,
    plan: ActionDoc,
    page: Page,
) -> bool {
    if *job_env != s.env {
        s.say(t_args("azctl-notice-plan-other-env", &[("label", Arg::from(ui::action_words(request.label())))]));
        return false;
    }
    s.confirm = Some(Confirm {
        request: request.planned(&plan),
        plan,
        page,
        env: job_env.clone(),
    });
    true
}

/// The outcome just made belongs to the environment the job ran on.
fn outcome_on(s: &mut AzCtl, job_env: &Option<String>) {
    if let Some(o) = s.outcome.as_mut() {
        o.env.clone_from(job_env);
    }
}

/// Whether `parsed` is an action that ran to its end.
fn done_action(parsed: &Parsed) -> bool {
    matches!(
        parsed,
        Parsed::Doc(Document {
            body: Body::Action(a),
            findings: false,
            ..
        }) if a.done
    )
}

/// "Use local everywhere" ran: AzCtl itself goes to dev (the environment before is kept for the
/// way back); "Back to default" ran: AzCtl goes back to it.
fn after_local_change(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, kind: ActionKind) {
    let kit_ref = s.kit.clone();
    match kind {
        ActionKind::DevUseLocal => {
            if !s.env.as_deref().is_some_and(|e| azctl::api::Env::of(e).is_dev()) {
                let before = s.env_or_dev().to_string();
                kit::set_value(&kit_ref, info, ENV_BEFORE_LOCAL_KEY, &before);
                s.env_before_local = Some(before);
            }
            kit::set_value(&kit_ref, info, ENV_KEY, "dev");
            set_env(app, s, info, "dev", EnvSource::Setting);
            println!("AZCTL_EVERYWHERE on");
        }
        ActionKind::DevDownWipe if s.start_after_wipe => {
            s.start_after_wipe = false;
            act_on(app, s, info, Act::LocalUp);
        }
        ActionKind::DevUseDefault => {
            let before = s
                .env_before_local
                .take()
                .filter(|e| !azctl::api::Env::of(e).is_dev() && args::env_name_ok(e));
            if let Some(env) = before {
                kit::set_value(&kit_ref, info, ENV_KEY, &env);
                set_env(app, s, info, &env, EnvSource::Setting);
            }
            kit::set_value(&kit_ref, info, ENV_BEFORE_LOCAL_KEY, "");
            println!("AZCTL_EVERYWHERE off");
        }
        _ => {}
    }
}

/// A local-environment command that needs no confirm: it runs at once, its outcome (and with
/// `long` its progress) on the Local environment page.
fn submit(
    app: &RefAny,
    s: &mut AzCtl,
    info: &mut CallbackInfo,
    args: Vec<String>,
    label: &str,
    long: bool,
) {
    let spec = JobSpec {
        purpose: Purpose::Submit {
            label: label.to_string(),
        },
        args,
        page: Page::Local,
        label: label.to_string(),
        long,
        with_env: true,
        stdin: None,
        vars: Vec::new(),
    };
    start_job(app, s, info, spec);
}

/// A short command of `page` that needs no confirm (it deletes nothing): it runs at once, its
/// outcome on its page, which is fetched again after it.
fn submit_on(
    app: &RefAny,
    s: &mut AzCtl,
    info: &mut CallbackInfo,
    args: Vec<String>,
    label: &str,
    page: Page,
) {
    let spec = JobSpec {
        purpose: Purpose::Submit {
            label: label.to_string(),
        },
        args,
        page,
        label: label.to_string(),
        long: false,
        with_env: true,
        stdin: None,
        vars: Vec::new(),
    };
    start_job(app, s, info, spec);
}

/// [`submit_on`] with text on azctl's stdin: the passphrase an image signature needs while
/// the dev key is sealed by one (never printed, never kept past the job).
fn submit_stdin(
    app: &RefAny,
    s: &mut AzCtl,
    info: &mut CallbackInfo,
    args: Vec<String>,
    label: &str,
    page: Page,
    stdin: String,
) {
    let spec = JobSpec {
        purpose: Purpose::Submit {
            label: label.to_string(),
        },
        args,
        page,
        label: label.to_string(),
        long: true,
        with_env: true,
        stdin: Some(stdin),
        vars: Vec::new(),
    };
    start_job(app, s, info, spec);
}

/// A form that does not check out: why, on `page`.
fn form_error(s: &mut AzCtl, page: Page, why: &str) {
    s.say(t_args("azctl-notice-form", &[("why", Arg::from(why))]));
    s.outcome = Some(Outcome::form(page, why));
}

/// What was copied last, until the clipboard has answered it (never the value: it may be a secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Copied {
    /// The recovery key: its step says what became of it, too.
    RecoveryKey,
    /// A value, by its name in the notice.
    Value(String),
}

impl Copied {
    /// Its name: a key of the resources or words.
    fn what(&self) -> &str {
        match self {
            Copied::RecoveryKey => "azctl-recovery-key",
            Copied::Value(what) => what,
        }
    }
}

/// A copy button: the value goes to the clipboard. The notice says so when the clipboard has it ([`copy_answered`]).
fn copy(s: &mut AzCtl, info: &mut CallbackInfo, copied: Copied, value: &str) {
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(value),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::from_vec(Vec::new()),
        image: azul::option::OptionU8Vec::None,
        link: OptionString::None,
        // a copied value may be a secret: clipboard managers and histories leave it alone
        concealed: true,
    });
    if let Some(step) = s.recovery.as_mut() {
        step.copied = None;
    }
    s.copying.asked(copied);
}

/// The clipboard has answered: the notice says what is copied, or why it is not. The recovery key is shown once, so its step says it
/// beside the key: a person who believes in a copy that is not there closes the step and has lost the key.
fn copy_answered(s: &mut AzCtl, copied: &Copied, answer: ClipboardAnswer) {
    let what = copied.what();
    match answer {
        ClipboardAnswer::Accepted | ClipboardAnswer::AcceptedUnmarked => println!("AZCTL_COPIED {what}"),
        ClipboardAnswer::Refused(_) | ClipboardAnswer::NotKnown => println!("AZCTL_NOT_COPIED {what}"),
    }
    let words = copy_words(what, answer);
    match copied {
        Copied::RecoveryKey => {
            if let Some(step) = s.recovery.as_mut() {
                step.copied = Some(answer);
            }
        }
        Copied::Value(_) => {}
    }
    s.say(words);
}

/// What is said of the copy of `what`.
pub(crate) fn copy_words(what: &str, answer: ClipboardAnswer) -> String {
    azul_appkit::copying::trouble(answer)
        .map_or_else(|| t_args("azctl-notice-copied", &[("what", Arg::from(t_label(what)))]), t)
}

/// The callback of the window for the answer of the clipboard.
extern "C" fn on_copy_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut guard) = data.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some(heard) = s.copying.heard(&mut info) else {
        return Update::DoNothing;
    };
    copy_answered(s, &heard.kept, heard.answer);
    Update::RefreshDom
}

/// The fetch of what the local settings find (`dev settings`).
fn local_report_fetch() -> Fetch {
    Fetch::new(localtest::REPORT_KEY, &["dev", "settings"])
}

/// Settings > Local testing's Save: the fields as the local settings, kept in the settings file
/// and handed to every job from now on, when they read and pass the checks; else what is wrong
/// beside the page, and nothing kept. A missing program does not stop it (the report says so).
fn save_local_settings(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    let checked = localtest::config_of(&s.forms).and_then(|cfg| {
        let problems = cfg.check();
        if problems.is_empty() {
            Ok(cfg)
        } else {
            Err(problems)
        }
    });
    match checked {
        Ok(cfg) => {
            let kit_ref = s.kit.clone();
            kit::set_value(&kit_ref, info, localtest::SETTINGS_KEY, &localtest::save_text(&cfg));
            s.local_cfg = cfg;
            s.lt_problems.clear();
            println!("AZCTL_LOCAL_SETTINGS saved");
            s.say(t("azctl-lt-saved"));
            fetch(app, s, info, local_report_fetch(), Page::Settings, false);
        }
        Err(problems) => {
            println!("AZCTL_LOCAL_SETTINGS refused {}", problems.len());
            s.lt_problems = problems;
            s.say(t("azctl-lt-not-saved"));
        }
    }
}

/// The app and the path field a file dialog answers for.
pub struct BrowseRef {
    pub app: RefAny,
    pub field: Field,
}

/// Browse...: the system's dialog for a file, or a folder, of a path field.
fn browse(app: &RefAny, field: Field, folder: bool) {
    let data = RefAny::new(BrowseRef {
        app: app.clone(),
        field,
    });
    let title = l10n::label("azctl-lt-browse-title");
    let _request = if folder {
        FileDialog::open_directory(title, OptionString::None, data, on_browsed)
    } else {
        FileDialog::open_file(title, OptionString::None, OptionFileTypeList::None, data, on_browsed)
    };
}

/// The dialog's answer: the path picked goes into the field (a cancel changes nothing).
extern "C" fn on_browsed(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let picked = FileOpenResult::downcast(result)
        .into_option()
        .and_then(|r| r.path.into_option());
    let Some(path) = picked else {
        return Update::DoNothing;
    };
    let Some((mut app, field)) = data
        .downcast_ref::<BrowseRef>()
        .map(|r| (r.app.clone(), r.field))
    else {
        return Update::DoNothing;
    };
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.forms.set(field, path.inner.as_str());
    }
    Update::RefreshDom
}

/// The recovery step's Save to file: the system's save dialog with the key as an age identity
/// file ([`recovery::RecoveryStep::file_text`]); what happened goes to the status bar.
fn save_recovery(app: &RefAny, s: &AzCtl) {
    let Some(text) = s.recovery.as_ref().map(recovery::RecoveryStep::file_text) else {
        return;
    };
    save_as(app, recovery::FILE_NAME, "text/plain", text.into_bytes(), |app, _info, answer| {
        if matches!(answer, CopyAnswer::Saved(_)) {
            println!("AZCTL_RECOVERY_SAVED");
        }
        say_saved(app, &answer, "azctl-recovery-saved")
    });
}

/// What came of a "Save as" goes to the status bar: `saved` (a key of the resources), why it failed; a cancel says nothing.
fn say_saved(app: &mut RefAny, answer: &CopyAnswer, saved: &str) -> Update {
    let said = match answer {
        CopyAnswer::Saved(_) => Some(t(saved)),
        CopyAnswer::Cancelled | CopyAnswer::Failed(_) => answer.sentence(),
    };
    let (Some(said), Some(mut s)) = (said, app.downcast_mut::<AzCtl>()) else {
        return Update::DoNothing;
    };
    s.say(said);
    Update::RefreshDom
}

/// The status light asks `dev status --quick` (not while it asks already).
fn poll_light(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    fetch(app, s, info, Fetch::new(QUICK_KEY, &QUICK), Page::Local, false);
    note_light(s);
}

/// The storage view's moves, on every poll while the Local page shows a running environment
/// (not while a look runs already).
fn poll_moves(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    if s.page != Page::Local || s.env.is_none() || !s.light().state.runs() {
        return;
    }
    let f = Fetch::new(moves::REBALANCE_KEY, &moves::REBALANCE);
    fetch(app, s, info, f, Page::Local, false);
}

/// `AZCTL_LOCAL <state> <up>/<total>` when the light changed.
fn note_light(s: &mut AzCtl) {
    let marker = s.light().marker();
    if marker != s.local_seen {
        println!("AZCTL_LOCAL {marker}");
        s.local_seen = marker;
    }
}

/// The Logs page's node log in follow mode: fetched again on every poll while the page shows it
/// (RINIT17's `node logs <node>`; its own `--follow` stream needs no second parser here).
fn follow_node_log(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo) {
    let node = s.filters.logs_node.trim().to_string();
    if s.page != Page::Logs || !s.forms.node_log_follow || node.is_empty() {
        return;
    }
    if s.env.is_none() {
        return;
    }
    let f = Fetch::new("node-logs", &["node", "logs", node.as_str()]);
    fetch(app, s, info, f, Page::Logs, false);
}

/// The status light's poll, every [`POLL_MS`].
extern "C" fn on_poll_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let handle = data.clone();
    if let Some(mut guard) = data.downcast_mut::<AzCtl>() {
        let s = &mut *guard;
        poll_light(&handle, s, &mut info.callback_info);
        follow_node_log(&handle, s, &mut info.callback_info);
        poll_moves(&handle, s, &mut info.callback_info);
        stackview::poll(&handle, s, &mut info.callback_info);
        mapedit::poll(&handle, s, &mut info.callback_info);
        // a pairing's code and a phone being asked show the time left
        if setup::relkeys::ticking(s) {
            return TimerCallbackReturn::continue_and_refresh_dom();
        }
    }
    TimerCallbackReturn::continue_unchanged()
}

/// Job `id` reported (`ok`: it did what it was asked): the fields it took their text from are
/// emptied after a success - AzCtl keeps no copy of a secret - and kept after a failure, so the
/// text can be corrected and sent again.
fn release_held(s: &mut AzCtl, id: u64, ok: bool) {
    for taken in s.held.reported(id, ok) {
        match taken {
            Taken::Form(f) => s.forms.clear(f),
            Taken::Golive(f) => s.golive.clear(f),
            Taken::Setup(key) => s.setup.forms.clear(&key),
        }
    }
}

/// The answer of a change (an action's run, a submit) as the page's outcome; whether it ran.
fn finish_change(s: &mut AzCtl, page: Page, label: &str, parsed: Parsed) -> bool {
    match parsed {
        Parsed::Doc(Document {
            body: Body::Action(a),
            findings,
            ..
        }) => {
            let ok = a.done && !findings;
            println!("AZCTL_ACTION {label} {}", if ok { "done" } else { "failed" });
            s.notice = a.summary.clone();
            s.outcome = Some(if label.starts_with("dev ") {
                Outcome::brief(page, &a, ok)
            } else {
                Outcome::from_action(page, &a, ok)
            });
            ok
        }
        Parsed::Error(f) => {
            println!("AZCTL_ACTION {label} failed");
            println!("AZCTL_ERROR {} {}", page.name(), f.kind);
            s.outcome = Some(Outcome::failed(page, &t_args("azctl-outcome-failed", &[("label", Arg::from(ui::action_words(label)))]), &f));
            false
        }
        Parsed::Doc(_) => {
            println!("AZCTL_ACTION {label} failed");
            s.outcome = Some(Outcome::failed(
                page,
                &format!("{label}: no answer"),
                &bad("azctl answered with no action document".to_string()),
            ));
            false
        }
        Parsed::Bad(why) => {
            println!("AZCTL_ACTION {label} failed");
            s.outcome = Some(Outcome::failed(page, &t_args("azctl-outcome-failed", &[("label", Arg::from(ui::action_words(label)))]), &bad(why)));
            false
        }
    }
}

/// A `logs --follow` batch.
fn take_follow_lines(s: &mut AzCtl, lines: Vec<String>) {
    for line in lines {
        match model::parse_line(&line) {
            Some(FollowLine::Event(e)) => s.follow.events.push(e),
            Some(FollowLine::Rollup(r)) => s.follow.rollups.push(r),
            Some(FollowLine::Error(f)) => s.follow.error = Some(f),
            None => continue,
        }
        s.follow.lines += 1;
    }
    if s.follow.events.len() > FOLLOW_CAP {
        let drop = s.follow.events.len() - FOLLOW_CAP;
        s.follow.events.drain(..drop);
    }
    rows_changed(&mut s.tables, tables_of("logs"));
    println!("AZCTL_LINES {}", s.follow.lines);
}

// ==== Callbacks ====

/// A job's write-back: its progress, its lines, its end.
pub extern "C" fn on_job(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(m) = msg
        .downcast_mut::<JobMsg>()
        .map(|mut m| std::mem::take(&mut *m))
    else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let poll_label = QUICK.join(" ");
    let poll = s.jobs.iter().any(|j| j.id == m.id && j.label == poll_label);
    let before = poll.then(|| quick_view(s));
    for event in m.events {
        match event {
            JobEvent::Progress(lines) => {
                if let Some(job) = s.jobs.iter_mut().find(|j| j.id == m.id) {
                    // what azctl says on its way, without the commands it quotes for a terminal
                    for l in lines {
                        let shown = model::without_commands(&l);
                        if !shown.is_empty() {
                            job.progress.push(shown);
                        }
                    }
                }
            }
            JobEvent::Lines(lines) => take_follow_lines(s, lines),
            JobEvent::Done(done) => finish_job(&handle, s, &mut info, m.id, *done),
        }
    }
    note_light(s);
    // the light's poll (every POLL_MS) that brought nothing new rebuilds nothing
    if poll && before == Some(quick_view(s)) {
        return Update::DoNothing;
    }
    Update::RefreshDom
}

/// What the window shows of the light's slot: its document's body (not its time) and its error.
fn quick_view(s: &AzCtl) -> (Option<Body>, Option<(String, String)>) {
    let slot = s.slots.get(QUICK_KEY);
    (
        slot.and_then(|x| x.doc.as_ref()).map(|d| d.body.clone()),
        slot.and_then(|x| x.error.as_ref())
            .map(|e| (e.kind.clone(), e.message.clone())),
    )
}

/// A button or a row.
pub extern "C" fn on_act(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, act)) = data
        .downcast_ref::<ActRef>()
        .map(|r| (r.app.clone(), r.act.clone()))
    else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let kit_ref = match act {
        Act::OpenKitSettings => app.downcast_ref::<AzCtl>().map(|s| s.kit.clone()),
        _ => None,
    };
    if let Some(kit_ref) = kit_ref {
        kit::open_settings(&kit_ref, None);
        return Update::RefreshDom;
    }
    let Some(mut guard) = app.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    act_on(&handle, s, &mut info, act);
    note_light(s);
    Update::RefreshDom
}

/// What an act does.
#[allow(clippy::too_many_lines)] // one arm per button, each a line or two
fn act_on(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, act: Act) {
    let page = s.page;
    match act {
        Act::Page(p) => show_page(app, s, info, p),
        Act::Section(page, i) => {
            s.filters.set_section(page, i);
            if let Some(section) = page.sections().get(s.filters.section(page)) {
                println!("AZCTL_SECTION {} {}", page.name(), section.name);
            }
            // the Compute sub-page's first fetch takes the fields as they are
            if page == Page::Prices && s.filters.prices_tab == place::PRICES_COMPUTE && s.filters.prices_compute.is_empty() {
                if let Ok(args) = prices::compute_args(&s.forms) {
                    s.filters.prices_compute = args;
                }
            }
            if s.page == page {
                fetch_page(app, s, info, page, false);
            } else {
                show_page(app, s, info, page);
            }
        }
        Act::Refresh => fetch_page(app, s, info, page, true),
        Act::Cancel(id) => ask_stop(s, id),
        Act::DismissOutcome => {
            s.outcome = None;
            s.details.remove(ui::OUTCOME_DETAILS);
        }
        Act::Live(block) => fetch(
            app,
            s,
            info,
            Fetch::new(&format!("live:{block}"), &["status", block.as_str()]),
            Page::Overview,
            false,
        ),
        Act::Suggestion(i) => {
            let command = match s.doc("capacity").map(|d| &d.body) {
                Some(Body::Capacity(c)) => c.suggestions.get(i).map(|x| x.command.clone()),
                _ => None,
            };
            let request = command
                .and_then(|c| actions::from_suggestion(&c))
                .ok_or_else(|| "AzCtl does not know that suggestion's command".to_string());
            plan(app, s, info, request);
        }
        Act::PlanOrder => {
            let f = &s.forms;
            let request = actions::block_order(
                f.get(Field::OrderType),
                f.get(Field::OrderCount),
                f.get(Field::OrderLocations),
                f.order_uplink,
            );
            plan(app, s, info, request);
        }
        Act::PlanProvision => {
            let f = &s.forms;
            let request = actions::node_provision(&ProvisionForm {
                server: f.get(Field::ProvServer),
                block: f.get(Field::ProvBlock),
                slot: f.get(Field::ProvSlot),
                create: f.get(Field::ProvCloud),
                location: f.get(Field::ProvLocation),
                ip: f.get(Field::ProvIp),
                boot_disk: f.get(Field::ProvBootDisk),
                data_disks: f.get(Field::ProvDataDisks),
                meta_disk: f.get(Field::ProvMetaDisk),
                host_key: f.get(Field::ProvHostKey),
            });
            plan(app, s, info, request);
        }
        Act::PlanOverflow => {
            let f = &s.forms;
            let request = actions::overflow_up(&OverflowForm {
                endpoint: f.get(Field::OvfEndpoint),
                bucket: f.get(Field::OvfBucket),
                name: f.get(Field::OvfName),
                layout: f.get(Field::OvfLayout),
                server_type: "",
                location: "",
            });
            plan(app, s, info, request);
        }
        Act::FollowStart => start_follow(app, s, info),
        Act::FollowStop => stop_follow(s),
        Act::Trace => {
            let id = s.forms.get(Field::TraceId).trim().to_string();
            if id.is_empty() {
                s.say(t("azctl-notice-trace-id"));
            } else {
                fetch(app, s, info, Fetch::new("trace", &["trace", id.as_str()]), Page::Logs, false);
            }
        }
        Act::DiskStatus => {
            let node = s
                .picked_disk()
                .map(|(n, _)| n)
                .unwrap_or_else(|| s.forms.get(Field::DiskNode).trim().to_string());
            if node.is_empty() {
                s.say(t("azctl-notice-pick-disk"));
            } else {
                fetch(
                    app,
                    s,
                    info,
                    Fetch::new("disk-status", &["disk", "status", node.as_str()]),
                    Page::Disks,
                    false,
                );
            }
        }
        Act::PlanEvacuate => {
            let request = match s.picked_disk() {
                Some((node, disk)) => actions::disk_evacuate(&node, &disk),
                None => Err(t("azctl-form-pick-disk")),
            };
            plan(app, s, info, request);
        }
        Act::PlanRebalance => {
            let node = s
                .picked_disk()
                .map(|(n, _)| n)
                .unwrap_or_else(|| s.forms.get(Field::DiskNode).trim().to_string());
            plan(app, s, info, actions::disk_rebalance(&node));
        }
        Act::NetCheck => {
            let args = forms::net_args(&s.forms);
            run_check(app, s, info, "net", Ok(args), Page::Network);
        }
        Act::SpeedTest => {
            let args = forms::speed_args(&s.forms);
            run_check(app, s, info, "speed", args, Page::Network);
        }
        Act::SelfTest => {
            let args = forms::selftest_args(&s.forms);
            run_check(app, s, info, "selftest", args, Page::SelfTest);
        }
        Act::PlanRotate => plan(app, s, info, actions::secrets_rotate("token-master")),
        Act::PlanAdminRotate(node) => plan(app, s, info, actions::node_admin_rotate(&node)),
        Act::PlanAdminRotateAll => plan(app, s, info, Ok(actions::node_admin_rotate_all())),
        Act::PlanBlockRekey(block) => plan(app, s, info, actions::block_rekey(&block)),
        Act::PlanTokenGive(node) => plan(app, s, info, actions::node_token_give(&node)),
        Act::PlanAnchorAll => plan(app, s, info, Ok(actions::secrets_anchor_all())),
        Act::PlanSecretsInit => plan(app, s, info, Ok(actions::secrets_init_local())),
        Act::SetSecretsRepo => {
            let repo = s.forms.get(Field::SecretsRepo).trim().to_string();
            if repo.is_empty() {
                s.say(t("azctl-notice-repo-empty"));
            } else {
                submit_on(app, s, info, actions::config_set("secrets.repo", &repo), "config set", Page::Keys);
                // the secrets and the configuration are read again with the repo just set
                for key in ["secrets-status", "secrets-list", "config"] {
                    if let Some(sl) = s.slots.get_mut(key) {
                        sl.fetched_at = None;
                    }
                }
            }
        }
        Act::PlanIssuerKeys => {
            let year = s.forms.get(Field::IssuerYear).to_string();
            plan(app, s, info, actions::issuer_keys(&year));
        }
        Act::ShowReport(id) => {
            let words = id.to_string();
            if show_detail(app, s, info, "report-show", &["reports", "show", words.as_str()]) {
                s.report_pick = Some(id);
            }
        }
        Act::PlanDecide => plan(app, s, info, decide_request(s)),
        Act::SubmitReport => match forms::report_add_args(&s.forms) {
            Ok(args) => {
                let spec = JobSpec {
                    purpose: Purpose::Submit {
                        label: "reports add".to_string(),
                    },
                    args,
                    page: Page::Customers,
                    label: "reports add".to_string(),
                    long: false,
                    with_env: true,
                    stdin: None,
                    vars: Vec::new(),
                };
                start_job(app, s, info, spec);
                for f in [Field::AddUrl, Field::AddReason, Field::AddEmail] {
                    s.forms.clear(f);
                }
            }
            Err(why) => {
                s.say(t_args("azctl-notice-form", &[("why", Arg::from(&why))]));
                s.outcome = Some(Outcome::form(Page::Customers, &why));
            }
        },
        Act::ShowDrive(id) => {
            s.forms.set(Field::DriveId, &id);
            show_drive(app, s, info, &id);
        }
        Act::ShowDriveField => {
            let id = s.forms.get(Field::DriveId).trim().to_string();
            show_drive(app, s, info, &id);
        }
        Act::PlanRevoke => {
            let request = actions::revoke(
                s.forms.get(Field::DriveId),
                s.forms.get(Field::RevokeMember),
            );
            plan(app, s, info, request);
        }
        Act::PlanUnblock(link) => plan(app, s, info, actions::link_unblock(&link)),
        Act::ShowPayment(id) => {
            let words = id.to_string();
            if show_detail(app, s, info, "payment-show", &["payments", "show", words.as_str()]) {
                s.payment_pick = Some(id);
            }
        }
        Act::PlanAccept => plan(app, s, info, accept_request(s)),
        Act::FinanceApply => {
            s.filters.finance_month = s.forms.get(Field::FinanceMonth).trim().to_string();
            s.filters.finance_quarter = s.forms.get(Field::FinanceQuarter).trim().to_string();
            match finance::project_args(&s.forms) {
                Ok(args) => {
                    s.filters.finance_project = args;
                    fetch_page(app, s, info, Page::Finance, true);
                }
                Err(why) => {
                    s.say(t_args("azctl-notice-form", &[("why", Arg::from(&why))]));
                    s.outcome = Some(Outcome::form(Page::Finance, &why));
                }
            }
        }
        Act::FinanceCsv => {
            let args = finance::csv_args(&s.filters.finance_quarter);
            run_check(app, s, info, "finance-oss", args, Page::Finance);
        }
        Act::FinanceDatev => {
            let args = finance::datev_args(&s.filters.finance_quarter);
            run_check(app, s, info, "finance-datev", args, Page::Finance);
        }
        Act::PlanFiledUstva => {
            let reference = s.forms.get(Field::FinanceReference);
            let request = actions::finance_filed("ustva", &s.filters.finance_month, reference);
            plan(app, s, info, request);
        }
        Act::PlanFiledOss => {
            let reference = s.forms.get(Field::FinanceReference);
            let request = actions::finance_filed("oss", &s.filters.finance_quarter, reference);
            plan(app, s, info, request);
        }
        Act::PlanFinancePost => plan(app, s, info, Ok(actions::finance_post())),
        Act::FinanceCalc => {
            s.filters.finance_month = s.forms.get(Field::FinanceMonth).trim().to_string();
            match finance::model_args(&s.forms) {
                Ok(args) => {
                    s.filters.finance_model = args;
                    fetch_page(app, s, info, Page::Finance, true);
                }
                Err(why) => {
                    s.say(t_args("azctl-notice-form", &[("why", Arg::from(&why))]));
                    s.outcome = Some(Outcome::form(Page::Finance, &why));
                }
            }
        }
        Act::FinanceBooksYear => match finance::books_year(s.forms.get(Field::FinanceYear)) {
            Ok(year) => {
                s.filters.finance_year = year;
                fetch_page(app, s, info, Page::Finance, true);
            }
            Err(why) => {
                s.say(t_args("azctl-notice-form", &[("why", Arg::from(&why))]));
                s.outcome = Some(Outcome::form(Page::Finance, &why));
            }
        },
        Act::FinanceAbroadCode => match finance::abroad_code(s.forms.get(Field::FinanceCode)) {
            Ok(code) => {
                s.filters.finance_code = code;
                fetch_page(app, s, info, Page::Finance, true);
            }
            Err(why) => {
                s.say(t_args("azctl-notice-form", &[("why", Arg::from(&why))]));
                s.outcome = Some(Outcome::form(Page::Finance, &why));
            }
        },
        Act::FinanceUstvaXml => {
            let args = finance::ustva_xml_args(&s.filters.finance_month);
            run_check(app, s, info, "finance-ustva", args, Page::Finance);
        }
        Act::FinanceZm => {
            let args = finance::zm_args(&s.filters.finance_quarter);
            run_check(app, s, info, "finance-zm", args, Page::Finance);
        }
        Act::FinanceExport => {
            let args = finance::books_args_home("export", &s.filters.finance_year);
            run_check(app, s, info, "finance-export", args, Page::Finance);
        }
        Act::FinanceEbilanz => {
            let args = finance::books_args_home("ebilanz", &s.filters.finance_year);
            run_check(app, s, info, "finance-ebilanz", args, Page::Finance);
        }
        Act::FinanceDeposit => {
            let args = finance::books_args_home("deposit", &s.filters.finance_year);
            run_check(app, s, info, "finance-deposit", args, Page::Finance);
        }
        Act::PlanYearend => {
            let request = actions::finance_yearend(&s.filters.finance_year);
            plan(app, s, info, request);
        }
        Act::PricesPick(name) => {
            s.prices_pick = Some(name.clone());
            fetch(app, s, info, prices::plan_fetch(&name), Page::Prices, false);
        }
        Act::PricesCompute => match prices::compute_args(&s.forms) {
            Ok(args) => {
                s.filters.prices_compute = args;
                fetch_page(app, s, info, Page::Prices, true);
            }
            Err(why) => {
                s.say(t_args("azctl-notice-form", &[("why", Arg::from(&why))]));
                s.outcome = Some(Outcome::form(Page::Prices, &why));
            }
        },
        Act::PlanPricesSeed => plan(app, s, info, Ok(actions::prices_draft_seed())),
        Act::PlanPricesApply(name) => {
            let request = actions::prices_apply(&name, s.forms.get(Field::PriceFrom));
            plan(app, s, info, request);
        }
        Act::PlanPricesDraftCompute => {
            let request = prices::compute_args(&s.forms).and_then(|flags| {
                actions::prices_draft_compute(s.forms.get(Field::PriceDraftName), &flags)
            });
            plan(app, s, info, request);
        }
        Act::PlanPricesSchedule => {
            let request = actions::prices_schedule(
                s.forms.get(Field::PriceChangeFrom),
                s.forms.get(Field::PriceChangeTo),
                s.forms.get(Field::PriceChangeEffective),
                "",
            );
            plan(app, s, info, request);
        }
        Act::PlanStopMandate => plan(app, s, info, stop_mandate_request(s)),
        Act::CashShow => {
            let code = s.forms.get(Field::CashCode).trim().to_string();
            if code.is_empty() {
                form_error(s, Page::Customers, &t("azctl-form-code-first"));
            } else {
                fetch(
                    app,
                    s,
                    info,
                    Fetch::new("cash-show", &["payments", "cash", "show", code.as_str()]),
                    Page::Customers,
                    false,
                );
            }
        }
        Act::PlanCashActivate => {
            let request = actions::cash_activate(
                s.forms.get(Field::CashCode),
                s.forms.get(Field::CashReceived),
                s.forms.cash_accept_short,
            );
            plan(app, s, info, request);
        }
        Act::PlanCashReject => {
            let request = actions::cash_reject(s.forms.get(Field::CashCode), s.forms.get(Field::CashReason));
            plan(app, s, info, request);
        }
        Act::PlanBan => {
            let drive = shown_drive(s);
            let request = actions::drives_ban(&drive, s.forms.get(Field::BanReason), s.forms.get(Field::BanGrace));
            plan(app, s, info, request);
        }
        Act::PlanUnban => {
            let drive = shown_drive(s);
            plan(app, s, info, actions::drives_unban(&drive));
        }
        Act::PlanDeleteObjects => {
            let drive = shown_drive(s);
            let request = actions::drives_delete_objects(
                &drive,
                s.forms.get(Field::DeleteShare),
                s.forms.get(Field::DeleteKeys),
                s.forms.get(Field::DeleteReason),
            );
            plan(app, s, info, request);
        }
        Act::ShowAuthority(id) => {
            let words = id.to_string();
            if show_detail(app, s, info, "authority-show", &["authority", "show", words.as_str()]) {
                s.authority_pick = Some(id);
            }
        }
        Act::PlanRespond => plan(app, s, info, respond_request(s)),
        Act::SubmitAuthority => match forms::authority_add_args(&s.forms) {
            Ok(args) => {
                let spec = JobSpec {
                    purpose: Purpose::Submit {
                        label: "authority add".to_string(),
                    },
                    args,
                    page: Page::Customers,
                    label: "authority add".to_string(),
                    long: false,
                    with_env: true,
                    stdin: None,
                    vars: Vec::new(),
                };
                start_job(app, s, info, spec);
                for f in [
                    Field::AuthAuthority,
                    Field::AuthLegalBasis,
                    Field::AuthScope,
                    Field::AuthDeadline,
                    Field::AuthNotes,
                ] {
                    s.forms.clear(f);
                }
                s.forms.gag_order = false;
            }
            Err(why) => {
                s.say(t_args("azctl-notice-form", &[("why", Arg::from(&why))]));
                s.outcome = Some(Outcome::form(Page::Customers, &why));
            }
        },
        Act::PlanRollout => {
            let request = actions::rollout_start(
                s.forms.get(Field::RolloutVersion),
                s.forms.get(Field::RolloutBlock),
            );
            plan(app, s, info, request);
        }
        Act::PlanHalt => {
            let request = actions::rollout_halt(s.forms.get(Field::HaltReason));
            plan(app, s, info, request);
        }
        Act::PlanResume => plan(app, s, info, Ok(actions::rollout_resume())),
        Act::PlanFailover(on) => plan(app, s, info, Ok(actions::failover(on))),
        Act::PlanCertSchedule => plan(app, s, info, Ok(actions::cert_schedule())),
        Act::DnsCheck => {
            let args = vec!["dns".to_string(), "check".to_string()];
            run_check(app, s, info, "dns-check", Ok(args), Page::Settings);
        }
        // a configuration change, not a check: its failure is shown as a failed change, and the
        // Settings page, whose configuration says which API is in use, is read again after it
        Act::SetProviderField { provider, field, value } => {
            start_job(app, s, info, provider_set_spec(&provider, &field, &value));
        }
        Act::FirewallCheck => {
            let args = vec!["firewall".to_string(), "status".to_string()];
            run_check(app, s, info, "firewall", Ok(args), Page::Network);
        }
        Act::PlanVswitch(off) => {
            let request = netops::vswitch_request(&s.forms, off);
            plan(app, s, info, request);
        }
        Act::PlanForget { name, node } => {
            plan(app, s, info, netops::forget_request(&name, &node));
        }
        Act::PlanServerAdd => {
            let request = servers::add_request(&s.forms);
            plan(app, s, info, request);
        }
        Act::ServerWatch(id) => {
            let id = if id.is_empty() {
                s.forms.get(Field::SrvWatchId).trim().to_string()
            } else {
                id
            };
            if id.parse::<u32>().is_err() {
                form_error(s, Page::Servers, &t("azctl-form-server-id"));
            } else {
                s.forms.set(Field::SrvWatchId, &id);
                s.filters.servers_server = id;
                s.filters.servers_step = servers::STEPS.len() - 1;
                fetch_page(app, s, info, Page::Servers, true);
            }
        }
        Act::ServerConfirm(id) => submit_on(
            app,
            s,
            info,
            servers::confirm_args(&id),
            "server confirm",
            Page::Servers,
        ),
        Act::PlanServerDrain(id) => plan(app, s, info, Ok(servers::drain_request(id))),
        Act::PlanServerRemove(id) => plan(app, s, info, Ok(servers::remove_request(id))),
        Act::PlanDiskReplace => {
            let request = servers::replace_request(&s.forms);
            plan(app, s, info, request);
        }
        Act::PlanMapApply => plan(app, s, info, Ok(servers::apply_request())),
        Act::Map(a) => mapedit::act(app, s, info, a),
        Act::PlanDiskBurnin { node, disk } => {
            let request = servers::burnin_request(&node, &disk, s.forms.get(Field::BurninConfirm));
            plan(app, s, info, request);
        }
        Act::PlanDiskBurninAbort { node, disk } => {
            plan(app, s, info, Ok(servers::burnin_abort_request(&node, &disk)));
        }
        Act::HealthCheck => {
            // the check reads from every disk: it runs on this click only, not on refreshes
            s.filters.health_check = true;
            fetch_page(app, s, info, Page::Health, true);
            s.filters.health_check = false;
        }
        Act::RepairNow => submit_on(
            app,
            s,
            info,
            health::repair_args("now", ""),
            "repair now",
            Page::Health,
        ),
        Act::RepairPause => {
            let args = health::repair_args("pause", s.forms.get(Field::PauseFor));
            submit_on(app, s, info, args, "repair pause", Page::Health);
        }
        Act::RepairResume => submit_on(
            app,
            s,
            info,
            health::repair_args("resume", ""),
            "repair resume",
            Page::Health,
        ),
        Act::ScrubDeep(disk) => submit_on(
            app,
            s,
            info,
            health::scrub_args(disk),
            "scrub start",
            Page::Health,
        ),
        Act::PlanDiskCompact(disk) => plan(app, s, info, Ok(health::compact_request(disk))),
        Act::CompactAbort(disk) => submit_on(
            app,
            s,
            info,
            health::abort_args(disk),
            "disk compact --abort",
            Page::Health,
        ),
        Act::AlertTest => submit_on(app, s, info, alerts::test_args(), "alerts test", Page::Alerts),
        Act::SilenceExpire(id) => submit_on(app, s, info, alerts::expire_args(id), "alerts silence expire", Page::Alerts),
        Act::PlanRequest(request) => plan(app, s, info, Ok(request)),
        Act::AlertMute { class, node, block } => {
            let args = alerts::mute_args(&class, node, block, s.forms.get(Field::MuteFor));
            submit_on(app, s, info, args, "alerts mute", Page::Alerts);
        }
        Act::AlertUnmute { class, node, block } => submit_on(
            app,
            s,
            info,
            alerts::unmute_args(&class, node, block),
            "alerts unmute",
            Page::Alerts,
        ),
        Act::PlanRollback => {
            let request = actions::rollback(
                s.forms.get(Field::RollbackVersion),
                s.forms.get(Field::RolloutBlock),
            );
            plan(app, s, info, request);
        }
        Act::PickRelease(version) => {
            s.forms.set(Field::RolloutVersion, &version);
            s.forms.set(Field::RollbackVersion, &version);
        }
        Act::DevStatus => fetch(
            app,
            s,
            info,
            Fetch::new("dev-status", &["dev", "status"]),
            Page::Settings,
            false,
        ),
        Act::OpenKitSettings => {}
        Act::Toggle(Toggle::DevSecrets) => {
            s.filters.dev_secrets = !s.filters.dev_secrets;
            let f = pages::keys_fetch(&s.filters);
            // a fetch of the other kind runs: this one follows it
            if let Some(slot) = s.slots.get_mut(&f.key) {
                slot.running = None;
            }
            fetch(app, s, info, f, Page::Local, false);
        }
        Act::Toggle(Toggle::ReportsAll) => {
            s.filters.reports_all = !s.filters.reports_all;
            fetch_page(app, s, info, Page::Customers, true);
        }
        Act::Toggle(Toggle::PaymentsAll) => {
            s.filters.payments_all = !s.filters.payments_all;
            fetch_page(app, s, info, Page::Customers, true);
        }
        Act::Toggle(Toggle::AuthorityAll) => {
            s.filters.authority_all = !s.filters.authority_all;
            fetch_page(app, s, info, Page::Customers, true);
        }
        Act::Toggle(t) => s.forms.flip(t),
        Act::LocalUp => {
            let f = &s.forms;
            // the shape must fit this machine: the library says why not
            let fits = local::start_call(
                &s.local_cfg,
                local::StartChoice::of_index(f.local_preset),
                f.local_vms,
                f.get(Field::LocalNodes),
                f.get(Field::LocalLayout),
                s.host_mb,
            );
            show_page(app, s, info, Page::Local);
            match fits {
                // the whole stack (`dev stack up`): the storage and its services, the payment
                // sandbox, the Workers, the operator's first steps, as the Local page chooses
                Ok(_) => stackview::act(app, s, info, stackcard::StackAct::Start),
                Err(why) => form_error(s, Page::Local, &why),
            }
        }
        Act::Stack(a) => stackview::act(app, s, info, a),
        Act::LocalPreset(index) => {
            s.forms.local_preset = index.min(local::StartChoice::ALL.len() - 1);
        }
        Act::LocalDiskAdd(node) => {
            let vms = s.quick().is_some_and(|q| q.mode == "vms");
            match local::disk_add_call(&node, vms, s.forms.get(Field::LocalDiskSize)) {
                Ok(call) => submit(app, s, info, call.args(), "dev disk add", true),
                Err(why) => form_error(s, Page::Local, &why),
            }
        }
        Act::LocalNodeAdd => {
            submit(app, s, info, runner::Call::DevNodeAdd.args(), "dev node add", true);
        }
        Act::PlanDevEvacuate { node, disk } => {
            plan(app, s, info, actions::dev_disk_evacuate(&node, &disk));
        }
        Act::LocalDown => submit(app, s, info, local::down_args(), "dev down", true),
        Act::LocalResume => submit(app, s, info, local::resume_args(), "dev stack up", true),
        Act::LocalRebuild => {
            s.start_after_wipe = true;
            plan(app, s, info, Ok(actions::dev_down_wipe()));
        }
        Act::Details(key) => {
            if !s.details.remove(&key) {
                s.details.insert(key);
            }
        }
        Act::CreateDrive => {
            let args =
                local::drive_create_args(s.forms.get(Field::DriveTier), s.forms.get(Field::DriveName));
            match args {
                Ok(args) => submit(app, s, info, args, "dev drive create", false),
                Err(why) => form_error(s, Page::Local, &why),
            }
        }
        Act::PlanDeleteDrive(id) => plan(app, s, info, actions::dev_drive_delete(&id)),
        Act::Copy { what, value } => copy(s, info, Copied::Value(what), &value),
        Act::RecoveryCopy => {
            if let Some(key) = s.recovery.as_ref().map(|r| r.key.clone()) {
                copy(s, info, Copied::RecoveryKey, key.expose());
            }
        }
        Act::RecoverySave => save_recovery(app, s),
        Act::RecoveryStored => {
            if let Some(r) = s.recovery.as_mut() {
                r.stored = !r.stored;
            }
        }
        Act::LocalSettingsSave => save_local_settings(app, s, info),
        Act::LocalSettingsLook => fetch(app, s, info, local_report_fetch(), Page::Settings, false),
        Act::LocalSettingsReset => {
            localtest::fill(&mut s.forms, &azctl::localcfg::LocalConfig::default());
            s.lt_problems.clear();
        }
        Act::Browse { field, folder } => browse(app, field, folder),
        Act::LocalSettingsUse { field, path } => s.forms.set(field, &path),
        Act::GoLive(a) => golive::act(app, s, info, a),
        Act::Setup(a) => setup::act(app, s, info, a),
        Act::RecoveryClose => {
            if s.recovery.as_ref().is_some_and(recovery::RecoveryStep::can_close) {
                if let Some(r) = s.recovery.take() {
                    setup::recovery_closed(s, info, &r.public_key);
                }
                println!("AZCTL_RECOVERY_CLOSED");
            }
        }
        Act::LogsOf(node) => node_log(app, s, info, &node),
        Act::ImageImport => {
            let run = s.forms.get(Field::ImageRun).trim().to_string();
            let dir = s.forms.get(Field::ImageDir).trim().to_string();
            match actions::image_import(&run, &dir) {
                Ok(args) => submit_on(app, s, info, args, "image import-ci", Page::Images),
                Err(why) => form_error(s, Page::Images, &why),
            }
        }
        Act::PlanOffsiteRepair => {
            let repair = actions::offsite_repair(
                s.forms.get(Field::OffsiteNode),
                s.forms.get(Field::OffsiteBucket),
                s.forms.get(Field::OffsiteKey),
            );
            plan(app, s, info, repair);
        }
        Act::BucketSweep(bucket) => {
            let req = actions::bucket_sweep(&bucket);
            submit_on(app, s, info, req.args.clone(), req.label(), Page::Capacity);
        }
        Act::ImageReproduce { slug, version } => submit_on(
            app,
            s,
            info,
            vec!["image".into(), "reproduce".into(), slug, version],
            "image reproduce",
            Page::Images,
        ),
        Act::ImageSign { slug, version } => {
            let passphrase = s.forms.get(Field::SignPassphrase).to_string();
            let mut args = vec!["image".to_string(), "sign".to_string(), slug, version];
            if passphrase.is_empty() {
                submit_on(app, s, info, args, "image sign", Page::Images);
            } else {
                args.push("--passphrase-stdin".to_string());
                s.forms.clear(Field::SignPassphrase);
                submit_stdin(app, s, info, args, "image sign", Page::Images, passphrase);
            }
        }
        Act::ImageUpload { slug, version } => submit_on(
            app,
            s,
            info,
            vec!["image".into(), "upload".into(), slug, version],
            "image upload",
            Page::Images,
        ),
        Act::ImageVerify { slug, version } => submit_on(
            app,
            s,
            info,
            vec!["image".into(), "verify".into(), slug, version],
            "image verify",
            Page::Images,
        ),
        Act::PlanImageActivate { slug, version } => {
            let approval = s.forms.get(Field::ImageApproval).trim().to_string();
            plan(app, s, info, actions::image_activate(&slug, &version, &approval));
        }
        Act::PlanImageRetire { slug, version } => plan(app, s, info, Ok(actions::image_retire(&slug, &version))),
        Act::PlanImageGc => plan(app, s, info, Ok(actions::image_gc())),
        Act::ImageRollout(version) => {
            s.forms.set(Field::RolloutVersion, &version);
            show_page(app, s, info, Page::Releases);
        }
        Act::RunbookStart(i) => {
            if let Some(r) = runbooks::ALL.get(i) {
                s.runbook = Some(RunbookRun {
                    id: i,
                    done: vec![false; r.steps.len()],
                });
                println!("AZCTL_RUNBOOK {}", r.name);
            }
        }
        Act::RunbookStep(i) => {
            if let Some(d) = s.runbook.as_mut().and_then(|run| run.done.get_mut(i)) {
                *d = !*d;
            }
        }
        Act::RunbookGo(i) => {
            let target = s
                .runbook
                .as_ref()
                .and_then(|run| runbooks::ALL.get(run.id))
                .and_then(|r| r.steps.get(i))
                .and_then(|st| st.go);
            if let Some((page, section)) = target {
                s.filters.set_section(page, section);
                if s.page == page {
                    fetch_page(app, s, info, page, false);
                } else {
                    show_page(app, s, info, page);
                }
            }
        }
        Act::RunbookClose => {
            s.runbook = None;
            println!("AZCTL_RUNBOOK closed");
        }
        Act::LocateObject => {
            let bucket = s.forms.get(Field::LocateBucket).trim().to_string();
            let key = s.forms.get(Field::LocateKey).trim().to_string();
            if bucket.is_empty() || key.is_empty() {
                s.say(t("azctl-notice-locate-fields"));
            } else {
                s.filters.set_section(Page::Disks, place::DISKS_LOCATE);
                let args = vec!["locate".to_string(), "object".to_string(), bucket, key];
                run_check(app, s, info, "locate", Ok(args), Page::Disks);
            }
        }
        Act::LocateChunk(id) => {
            let id = if id.is_empty() {
                s.forms.get(Field::LocateChunk).trim().to_string()
            } else {
                id
            };
            if id.is_empty() {
                s.say(t("azctl-notice-locate-chunk"));
            } else {
                s.forms.set(Field::LocateChunk, &id);
                s.filters.set_section(Page::Disks, place::DISKS_LOCATE);
                let args = vec!["locate".to_string(), "chunk".to_string(), id];
                run_check(app, s, info, "locate", Ok(args), Page::Disks);
            }
        }
        Act::LocateDisk { node, disk } => {
            s.filters.set_section(Page::Disks, place::DISKS_LOCATE);
            if s.page != Page::Disks {
                show_page(app, s, info, Page::Disks);
            }
            let args = vec!["locate".to_string(), "disk".to_string(), node, disk];
            run_check(app, s, info, "locate-disk", Ok(args), Page::Disks);
        }
        Act::DiskStatusOf(node) => fetch(
            app,
            s,
            info,
            Fetch::new("disk-status", &["disk", "status", node.as_str()]),
            Page::Disks,
            false,
        ),
        Act::PlanRebalanceOf(node) => plan(app, s, info, actions::disk_rebalance(&node)),
        Act::PlanEvacuateOf { node, disk } => plan(app, s, info, actions::disk_evacuate(&node, &disk)),
        Act::DisksOf(node) => node_disks(app, s, info, &node),
        Act::TableRow { table, what } => match s.table_row(table) {
            None => s.say(t("azctl-notice-pick-row")),
            Some((node, values)) => match what {
                RowAct::Copy => copy(s, info, Copied::Value(t("azctl-menu-row")), &values.join(", ")),
                RowAct::NodeLog => node_log(app, s, info, &node),
                RowAct::NodeDisks => node_disks(app, s, info, &node),
            },
        },
        Act::PlanUseLocal => plan(app, s, info, Ok(actions::dev_use_local())),
        Act::PlanUseDefault => plan(app, s, info, Ok(actions::dev_use_default())),
        Act::OpenAzDrive => submit(app, s, info, local::open_azdrive_args(), "dev open-azdrive", false),
    }
}

/// "Use API": `providers set` on the DNS provider, which decides which API holds the failover
/// zone. A change - its outcome (done, or why not) shows on Settings and the page is read again
/// after it - not a check into a slot nothing renders (A1-6).
fn provider_set_spec(provider: &str, field: &str, value: &str) -> JobSpec {
    JobSpec {
        purpose: Purpose::Submit { label: netops::PROVIDERS_SET.to_string() },
        args: netops::provider_set_args(provider, field, value),
        page: Page::Settings,
        label: netops::PROVIDERS_SET.to_string(),
        long: false,
        with_env: true,
        stdin: None,
        vars: Vec::new(),
    }
}

/// A row of a list was clicked: its detail is fetched into `key`'s slot (the Customers page).
/// While the detail of another row still loads the click waits: the table would highlight the
/// new row while the card shows the old one (A1-9). Whether the fetch started.
fn show_detail(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, key: &str, args: &[&str]) -> bool {
    if s.fetching(key) {
        s.say(t("azctl-notice-still-loading"));
        return false;
    }
    fetch(app, s, info, Fetch::new(key, args), Page::Customers, false);
    true
}

/// The report the card shows: the id of the document that arrived. A decision acts on it, never
/// on the row last clicked, which the card may not show yet (A1-9).
#[must_use]
pub fn shown_report(s: &AzCtl) -> Option<i64> {
    match s.doc("report-show").map(|d| &d.body) {
        Some(Body::ReportShow(r)) => Some(r.report.id),
        _ => None,
    }
}

/// The payment event the card shows (see [`shown_report`]).
#[must_use]
pub fn shown_payment(s: &AzCtl) -> Option<i64> {
    match s.doc("payment-show").map(|d| &d.body) {
        Some(Body::PaymentShow(p)) => Some(p.event.id),
        _ => None,
    }
}

/// The authority request the card shows (see [`shown_report`]).
#[must_use]
pub fn shown_authority(s: &AzCtl) -> Option<i64> {
    match s.doc("authority-show").map(|d| &d.body) {
        Some(Body::AuthorityShow(a)) => Some(a.request.id),
        _ => None,
    }
}

/// `reports decide` for the report on the card.
fn decide_request(s: &AzCtl) -> Result<ActionRequest, String> {
    match shown_report(s) {
        Some(id) => actions::reports_decide(&id.to_string(), s.forms.get(Field::Decision), s.forms.decide_block),
        None => Err(t("azctl-form-pick-report")),
    }
}

/// `payments accept` for the payment event on the card.
fn accept_request(s: &AzCtl) -> Result<ActionRequest, String> {
    match shown_payment(s) {
        Some(id) => actions::payments_accept(&id.to_string(), s.forms.get(Field::PaymentNote)),
        None => Err(t("azctl-form-pick-payment")),
    }
}

/// `payments stop-mandate` for the payment event on the card.
fn stop_mandate_request(s: &AzCtl) -> Result<ActionRequest, String> {
    match shown_payment(s) {
        Some(id) => actions::payments_stop_mandate(&id.to_string()),
        None => Err(t("azctl-form-pick-payment")),
    }
}

/// `authority respond` for the request on the card.
fn respond_request(s: &AzCtl) -> Result<ActionRequest, String> {
    match shown_authority(s) {
        Some(id) => actions::authority_respond(
            &id.to_string(),
            s.forms.get(Field::RespondDecision),
            s.forms.get(Field::RespondProvided),
            s.forms.get(Field::RespondNotes),
        ),
        None => Err(t("azctl-form-pick-request")),
    }
}

/// A check the operator started (net, speed, selftest): it shows its progress and can be
/// cancelled.
fn run_check(
    app: &RefAny,
    s: &mut AzCtl,
    info: &mut CallbackInfo,
    key: &str,
    args: Result<Vec<String>, String>,
    page: Page,
) {
    match args {
        Ok(args) => {
            let f = Fetch {
                key: key.to_string(),
                args,
            };
            fetch(app, s, info, f, page, true);
        }
        Err(why) => {
            s.say(t_args("azctl-notice-form", &[("why", Arg::from(&why))]));
            s.outcome = Some(Outcome::form(page, &why));
        }
    }
}

/// `incident drive <id>`.
fn show_drive(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, id: &str) {
    if id.is_empty() {
        s.say(t("azctl-notice-drive-id"));
        return;
    }
    // a banned drive picked on the Bans tab shows where every drive shows: Incidents
    if s.page == Page::Customers && s.filters.customers_tab == place::CUSTOMERS_BANS {
        s.filters.customers_tab = place::CUSTOMERS_INCIDENTS;
    }
    fetch(
        app,
        s,
        info,
        Fetch::new("incident-drive", &["incident", "drive", id]),
        Page::Customers,
        false,
    );
}

/// A segmented control.
pub extern "C" fn on_seg(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let Some((mut app, seg)) = data
        .downcast_ref::<SegRef>()
        .map(|r| (r.app.clone(), r.seg))
    else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let index = state.selected_index;
    match seg {
        Seg::Env => {
            let choices = s.env_choices();
            let env = choices[index.min(choices.len() - 1)].clone();
            let kit_ref = s.kit.clone();
            kit::set_value(&kit_ref, &mut info, ENV_KEY, &env);
            set_env(&handle, s, &mut info, &env, EnvSource::Setting);
        }
        Seg::LogsSince => {
            s.filters.logs_since = index.min(LOG_SINCE.len() - 1);
            fetch_page(&handle, s, &mut info, Page::Logs, true);
        }
        Seg::LogsLevel => {
            s.filters.logs_level = index.min(LOG_LEVELS.len() - 1);
            fetch_page(&handle, s, &mut info, Page::Logs, true);
        }
        Seg::LocalMode => s.forms.local_vms = index == 1,
        Seg::ServersStep => s.filters.servers_step = index.min(servers::STEPS.len() - 1),
        Seg::DisksFilter => s.filters.disks_filter = index.min(pages::DISK_FILTERS.len() - 1),
        Seg::DisksView => s.filters.disks_view = index.min(pages::DISK_VIEWS.len() - 1),
        Seg::Language => {
            let all = azul_appkit::args::LanguagePref::ALL;
            let kit_ref = s.kit.clone();
            kit::choose_language(&kit_ref, &mut info, all[index.min(all.len() - 1)]);
        }
    }
    Update::RefreshDom
}

/// A keystroke in a field: the app keeps the text (the field keeps its own; no rebuild).
pub extern "C" fn on_field(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    let Some((mut app, field)) = data
        .downcast_ref::<FieldRef>()
        .map(|r| (r.app.clone(), r.field))
    else {
        return keep;
    };
    let text = state.get_text().as_str().to_string();
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        if field == Field::LogsNode {
            s.filters.logs_node = text.clone();
        }
        s.forms.set(field, &text);
    }
    keep
}

/// A DropDown of [`ui::pick`] picked its choice `index`: the field takes that choice's value.
pub extern "C" fn on_pick(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, field, value)) = data
        .downcast_ref::<PickRef>()
        .map(|r| (r.app.clone(), r.field, r.values.get(index).cloned()))
    else {
        return Update::DoNothing;
    };
    let Some(value) = value else {
        return Update::DoNothing;
    };
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.forms.set(field, &value);
    }
    Update::RefreshDom
}

/// A DataTable's event: its next view is kept.
pub extern "C" fn on_table(mut data: RefAny, _info: CallbackInfo, event: DataTableEvent) -> Update {
    let Some((mut app, table)) = data
        .downcast_ref::<TableRef>()
        .map(|r| (r.app.clone(), r.table))
    else {
        return Update::DoNothing;
    };
    if let Some(mut s) = app.downcast_mut::<AzCtl>() {
        s.tables.insert(table.to_string(), event.view);
    }
    Update::RefreshDom
}

/// A DataTable's cell.
pub extern "C" fn table_cell(mut data: RefAny, at: DataTableCellRef) -> DataTableCell {
    let Some(rows) = data.downcast_ref::<TableRows>() else {
        return DataTableCell::empty();
    };
    match rows
        .cells
        .get(at.row as usize)
        .and_then(|r| r.get(at.column as usize))
    {
        Some((text, value)) => DataTableCell::create(text.as_str(), *value),
        None => DataTableCell::empty(),
    }
}

/// The confirm's answer (its MessageBox's buttons): Confirm runs the plan with `--yes`, Cancel runs
/// nothing.
pub extern "C" fn on_confirm_answer(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: StandardDialogEvent,
) -> Update {
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    match (event.kind, event.index) {
        (StandardDialogEventKind::Button, CONFIRM_BUTTON) => run_confirmed(&handle, s, &mut info),
        (StandardDialogEventKind::Button | StandardDialogEventKind::Cancel, _) => decline(s),
        _ => return Update::DoNothing,
    }
    Update::RefreshDom
}

/// The confirm's own close (its close button, a click outside): nothing runs.
pub extern "C" fn on_confirm_closed(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    if let Some(mut s) = data.downcast_mut::<AzCtl>() {
        decline(&mut s);
    }
    Update::RefreshDom
}

/// The stop question's answer: Stop asks the change to stop, Keep running leaves it.
pub extern "C" fn on_stop_answer(mut data: RefAny, _info: CallbackInfo, event: StandardDialogEvent) -> Update {
    let Some(mut s) = data.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    match (event.kind, event.index) {
        (StandardDialogEventKind::Button, STOP_GO) => stop_confirmed(&mut s),
        (StandardDialogEventKind::Button | StandardDialogEventKind::Cancel, _) => keep_running(&mut s),
        _ => return Update::DoNothing,
    }
    Update::RefreshDom
}

/// The quit question's Keep open (or its close, or Escape): the window stays.
fn keep_open(s: &mut AzCtl) {
    if std::mem::take(&mut s.quit_asked) {
        println!("AZCTL_QUIT_KEPT");
    }
}

/// Whether a close request is held now: quitting would lose something and the person has not
/// answered "Quit".
fn close_is_held(s: &AzCtl) -> bool {
    !s.quit_confirmed && s.quit_reason().is_some()
}

/// The close guard asks this when a close arrives (the title bar's button, Cmd-Q, Alt+F4, the
/// app's own close): does the window hold something quitting loses? A close the person answered
/// "Quit" to passes.
extern "C" fn quit_dirty(mut data: RefAny, _info: CallbackInfo) -> CloseGuardDocumentState {
    match data.downcast_ref::<AzCtl>() {
        Some(s) if close_is_held(&s) => CloseGuardDocumentState::Unsaved,
        _ => CloseGuardDocumentState::Saved,
    }
}

/// What the guard said, in the state: a held close opens AzCtl's own question. (The guard's own
/// question is never shown - `asking` stays false - because two of its three buttons would do
/// the same; its Save and Discard cannot come, and close ours if they do.)
fn guard_said(s: &mut AzCtl, kind: CloseGuardEventKind) {
    match kind {
        CloseGuardEventKind::Ask => {
            s.quit_asked = true;
            println!("AZCTL_QUIT_ASKED");
        }
        CloseGuardEventKind::Save | CloseGuardEventKind::Discard | CloseGuardEventKind::Cancel => {
            s.quit_asked = false;
        }
    }
}

extern "C" fn on_quit_guard(mut data: RefAny, _info: CallbackInfo, event: CloseGuardEvent) -> Update {
    let Some(mut s) = data.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    guard_said(&mut s, event.kind);
    Update::RefreshDom
}

/// The quit question's Quit, in the state: the close it raises passes the guard.
fn quit_chosen(s: &mut AzCtl) {
    s.quit_confirmed = true;
    s.quit_asked = false;
    println!("AZCTL_QUIT");
}

/// The quit question's answer: Quit closes the window (the close it raises passes the guard),
/// Keep open leaves it.
pub extern "C" fn on_quit_answer(mut data: RefAny, mut info: CallbackInfo, event: StandardDialogEvent) -> Update {
    let Some(mut s) = data.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    match (event.kind, event.index) {
        (StandardDialogEventKind::Button, QUIT_GO) => {
            quit_chosen(&mut s);
            info.close_window();
        }
        (StandardDialogEventKind::Button | StandardDialogEventKind::Cancel, _) => keep_open(&mut s),
        _ => return Update::DoNothing,
    }
    Update::RefreshDom
}

/// The quit question's own close (its close button, a click outside): the window stays.
pub extern "C" fn on_quit_closed(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    if let Some(mut s) = data.downcast_mut::<AzCtl>() {
        keep_open(&mut s);
    }
    Update::RefreshDom
}

/// The stop question's own close (its close button, a click outside): the change goes on.
pub extern "C" fn on_stop_closed(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    if let Some(mut s) = data.downcast_mut::<AzCtl>() {
        keep_running(&mut s);
    }
    Update::RefreshDom
}

/// The recovery step's close button: as its Close, only once the key is stored (the step stays
/// open otherwise; it is drawn open on the next layout).
pub extern "C" fn on_recovery_closed(mut data: RefAny, mut info: CallbackInfo, _state: ModalState) -> Update {
    if let Some(mut s) = data.downcast_mut::<AzCtl>() {
        if s.recovery.as_ref().is_some_and(recovery::RecoveryStep::can_close) {
            if let Some(r) = s.recovery.take() {
                setup::recovery_closed(&s, &mut info, &r.public_key);
            }
            println!("AZCTL_RECOVERY_CLOSED");
        }
    }
    Update::RefreshDom
}

/// The kit's keys, then AzCtl's: Escape closes the confirm (else cancels the page's running
/// command), F5 fetches the page again, Mod+1 .. Mod+0 open the first ten pages.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let handle = data.clone();
    let Some((kit_ref, escape)) = data
        .downcast_ref::<AzCtl>()
        .map(|s| (s.kit.clone(), s.escape()))
    else {
        return Update::DoNothing;
    };
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    // an open question closes first: one Escape never both closes it and stops a job
    if key == Some(VirtualKeyCode::Escape)
        && matches!(escape, EscapeDoes::KeepOpen | EscapeDoes::KeepRunning | EscapeDoes::DeclinePlan)
    {
        if let Some(mut s) = data.downcast_mut::<AzCtl>() {
            match escape {
                EscapeDoes::KeepOpen => keep_open(&mut s),
                EscapeDoes::KeepRunning => keep_running(&mut s),
                _ => decline(&mut s),
            }
        }
        info.prevent_default();
        return Update::RefreshDom;
    }
    if let Some(update) = kit::handle_key(&kit_ref, &mut info) {
        return update;
    }
    if kit::settings_open(&kit_ref) {
        return Update::DoNothing;
    }
    let primary = info.get_key_modifiers().primary_down();
    let Some(mut guard) = data.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    match key {
        Some(VirtualKeyCode::F5) => {
            let page = s.page;
            fetch_page(&handle, s, &mut info, page, true);
            info.prevent_default();
            Update::RefreshDom
        }
        Some(VirtualKeyCode::Escape) => match escape {
            EscapeDoes::AskStop(id) => {
                ask_stop(s, id);
                info.prevent_default();
                Update::RefreshDom
            }
            _ => Update::DoNothing,
        },
        Some(k) if primary => match digit(k).and_then(|i| Page::listed().get(i).copied()) {
            Some(page) => {
                show_page(&handle, s, &mut info, page);
                info.prevent_default();
                Update::RefreshDom
            }
            None => Update::DoNothing,
        },
        _ => Update::DoNothing,
    }
}

/// The window came back into focus (the person returns to a window left open): what its page
/// shows and has not fetched for a while is fetched again, by the rule that showing the page
/// follows ([`pages::STALE_SECS`]). A check the person started is not run again. It rebuilds
/// nothing by itself - a rebuild while the person types disturbs a field - the answers do.
extern "C" fn on_focus(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let handle = data.clone();
    let Some(mut guard) = data.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let page = s.page;
    fetch_page(&handle, s, &mut info, page, false);
    Update::DoNothing
}

/// Mod+1 .. Mod+9 the first nine pages, Mod+0 the tenth.
fn digit(key: VirtualKeyCode) -> Option<usize> {
    Some(match key {
        VirtualKeyCode::Key1 => 0,
        VirtualKeyCode::Key2 => 1,
        VirtualKeyCode::Key3 => 2,
        VirtualKeyCode::Key4 => 3,
        VirtualKeyCode::Key5 => 4,
        VirtualKeyCode::Key6 => 5,
        VirtualKeyCode::Key7 => 6,
        VirtualKeyCode::Key8 => 7,
        VirtualKeyCode::Key9 => 8,
        VirtualKeyCode::Key0 => 9,
        _ => return None,
    })
}

// ==== The window ====

/// The window is up: the `--shot` timer, the markers, azctl's `config show` (its default
/// environment and the Turso URL it uses), the first page.
extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let handle = data.clone();
    let Some(kit_ref) = data.downcast_ref::<AzCtl>().map(|s| s.kit.clone()) else {
        return Update::DoNothing;
    };
    kit::on_window_created(&kit_ref, &mut info);
    let Some(mut guard) = data.downcast_mut::<AzCtl>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    println!("AZCTL_READY {}", s.backend.describe());
    let config = JobSpec {
        purpose: Purpose::Fetch {
            key: "config".to_string(),
        },
        args: vec!["config".to_string(), "show".to_string()],
        page: Page::Settings,
        label: "config show".to_string(),
        long: false,
        with_env: s.env.is_some(),
        stdin: None,
        vars: Vec::new(),
    };
    let args = config.args.clone();
    if let Some(id) = start_job(&handle, s, &mut info, config) {
        s.slots.entry("config".to_string()).or_default().begin(id, args);
    }
    if let Some(env) = s.env.clone() {
        println!("AZCTL_ENV {env} {}", s.env_source.describe());
        let page = s.page;
        show_page(&handle, s, &mut info, page);
    }
    // the status light: asked now, then every POLL_MS
    let timer = Timer::create(handle.clone(), on_poll_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(POLL_MS)));
    info.add_timer(TimerId::unique(), timer);
    poll_light(&handle, s, &mut info);
    Update::RefreshDom
}

/// The window: the shell (sidebar | page, the status bar) in the theme scope, the confirm over
/// it while a plan waits, the keys on the window.
extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window.
    let _mode = info.get_mode();
    let window = (info.get_window_width(), info.get_window_height());
    // the window's own controls (the window is NoTitle): the sidebar's title strip keeps their room
    let insets = kit::title_insets(&info);
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<AzCtl>() {
        s.layouts += 1;
        s.settle_questions();
        println!("AZCTL_LAYOUT {}", s.layouts);
        if window.0 > 0.0 && window.1 > 0.0 {
            s.window = window;
        }
        s.title_right = insets.right;
    }
    let Some(guard) = data.downcast_ref::<AzCtl>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    let status = ui::status_bar(s);
    let shell = if kit::settings_open(&s.kit) {
        MediaShell::create_player(kit::settings_page(&s.kit, Vec::new()), status)
    } else {
        MediaShell::create(ui::sidebar(s, &app, insets), view::content(s, &app), status)
            .with_sidebar_ratio(SIDEBAR_RATIO)
    };
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(shell.office_shell().dom());
    if let Some(c) = s.confirm.as_ref() {
        column.add_child(ui::confirm_dom(s, c, &app));
    }
    if let Some(r) = s.recovery.as_ref() {
        column.add_child(ui::recovery_dom(r, &app));
    }
    // the question before a running change is stopped, and the one before the window closes: the
    // newest layer, so it is on top
    if let Some(q) = ui::stop_dom(s, &app) {
        column.add_child(q);
    }
    if let Some(q) = ui::quit_dom(s, &app) {
        column.add_child(q);
    }
    // A close of the window (the title bar's button, Cmd-Q, Alt+F4) is held while the recovery
    // key's step is open or a change runs: the question above asks. (A1-1)
    let guarded = CloseGuard::create(column, "")
        .with_dirty_check(app.clone(), quit_dirty as CloseGuardDirtyCheckCallbackType)
        .with_on_event(app.clone(), on_quit_guard as CloseGuardOnEventCallbackType)
        .dom();
    // The scope as the window's body: no UA margin, the full window height.
    ShellThemeScope::create(guarded)
        .with_accent(ShellThemeAccent::Slate)
        .body()
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app.clone(),
            on_key,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::CopyAnswered),
            app.clone(),
            on_copy_answer,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::WindowFocusReceived),
            app,
            on_focus,
        )
}

/// `AzCtl --cli <args>` ([`args::cli_args`]): one azctl command in this process without a
/// window, as the azctl CLI would run it, its exit code. The commands AzCtl runs start AzCtl
/// this way for what must outlive them (the local environment's servers, the scheduled jobs).
#[must_use]
pub fn run_cli(args: Vec<String>) -> i32 {
    azctl::run(args, azctl::Io::stdio().with_self_command(runner::self_command()))
}

/// The app's start: switches, the kit (flora pinned), the window. azctl is linked: every page's
/// command runs in this process.
pub fn start() {
    let parsed = match args::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    if parsed.help {
        println!("{}", args::usage());
        return;
    }
    let screen = parsed.kit.screen.clone();
    let kit_ref = kit::create_kit(SPEC, ABOUT, &SHORTCUTS, &[], parsed.kit.clone());
    kit::pin_theme(&kit_ref, azul_appkit::Theme::Flora);
    let setting = |key: &str| {
        let mut k = kit_ref.clone();
        k.downcast_ref::<kit::Kit>()
            .and_then(|k| k.settings.get(key).map(str::to_string))
    };
    let remembered = setting(ENV_KEY).filter(|e| args::env_name_ok(e));
    // the first start (no environment chosen yet, none asked for) opens the Setup page
    let first_start = remembered.is_none() && parsed.env.is_none();
    let local_cfg = localtest::load(setting(localtest::SETTINGS_KEY).as_deref());
    let env_before_local = setting(ENV_BEFORE_LOCAL_KEY).filter(|e| args::env_name_ok(e));
    let (env, env_source) = initial_env(parsed.env.clone(), remembered);
    let state = AzCtl {
        kit: kit_ref.clone(),
        page: screen
            .as_deref()
            .and_then(Page::named)
            .unwrap_or(if first_start { Page::Setup } else { Page::default() }),
        env,
        env_source,
        backend: runner::Backend::of_this_process(),
        slots: BTreeMap::new(),
        jobs: Vec::new(),
        next_job: 1,
        filters: Filters::default(),
        forms: {
            let mut f = Forms::default();
            localtest::fill(&mut f, &local_cfg);
            f
        },
        confirm: None,
        tables: BTreeMap::new(),
        follow: Follow::default(),
        runbook: None,
        outcome: None,
        notice: String::new(),
        report_pick: None,
        payment_pick: None,
        authority_pick: None,
        layouts: 0,
        window: parsed.kit.size.unwrap_or((1240.0, 820.0)),
        title_right: 0.0,
        local_seen: String::new(),
        env_before_local,
        prices_pick: None,
        price_charts: prices::ChartImages::default(),
        moves: azctl::api::Tracker::default(),
        moves_view: None,
        host_mb: azctl::api::host_memory_mb(),
        recovery: None,
        copying: azul_appkit::copying::Copying::default(),
        local_cfg: local_cfg.clone(),
        lt_problems: Vec::new(),
        golive: golive::State::default(),
        setup: setup::SetupState::default(),
        stack: stackcard::StackCard::default(),
        map: mapedit::EditorState::default(),
        details: std::collections::BTreeSet::new(),
        start_after_wipe: false,
        held: Held::default(),
        stop_ask: None,
        quit_asked: false,
        quit_confirmed: false,
    };
    let mut config = kit::app_config(&kit_ref);
    let _words = l10n::register(&mut config);
    let window = kit::window_options(
        &kit_ref,
        layout,
        (1240.0, 820.0),
        (900.0, 600.0),
        on_window_created,
    );
    App::create(RefAny::new(state), config).run(window);
}

#[cfg(test)]
mod tests {
    //! The screens, the page keys and the routing's helpers (no window).

    use super::*;
    use crate::golive::GField;
    use crate::jobs::EscapeDoes;

    /// A window's state without a window: no kit (a placeholder), nothing fetched, no job.
    pub(crate) fn windowless() -> AzCtl {
        let local_cfg = localtest::load(None);
        AzCtl {
            kit: RefAny::new(()),
            page: Page::default(),
            env: Some("dev".into()),
            env_source: EnvSource::Fallback,
            backend: runner::Backend::of_this_process(),
            slots: BTreeMap::new(),
            jobs: Vec::new(),
            next_job: 1,
            filters: Filters::default(),
            forms: Forms::default(),
            confirm: None,
            tables: BTreeMap::new(),
            follow: Follow::default(),
            runbook: None,
            outcome: None,
            notice: String::new(),
            report_pick: None,
            payment_pick: None,
            authority_pick: None,
            layouts: 0,
            window: (1240.0, 820.0),
            title_right: 0.0,
            local_seen: String::new(),
            env_before_local: None,
            prices_pick: None,
            price_charts: prices::ChartImages::default(),
            moves: azctl::api::Tracker::default(),
            moves_view: None,
            host_mb: azctl::api::host_memory_mb(),
            recovery: None,
            copying: azul_appkit::copying::Copying::default(),
            local_cfg,
            lt_problems: Vec::new(),
            golive: golive::State::default(),
            setup: setup::SetupState::default(),
            stack: stackcard::StackCard::default(),
            map: mapedit::EditorState::default(),
            details: std::collections::BTreeSet::new(),
            start_after_wipe: false,
            held: Held::default(),
            stop_ask: None,
            quit_asked: false,
            quit_confirmed: false,
        }
    }

    /// TESTREVIEW27 azctl_gui_e2e.py:764 (declining_a_plan_starts_no_job): Cancel, Escape and
    /// the close button on a plan's confirm run nothing: the plan is gone (a Confirm after it
    /// has nothing to run), no job started, a wipe's "start after" is off, and the notice says
    /// it was not done. Before, only the GUI E2E looked, and it ran in no job.
    #[test]
    fn declining_a_plan_starts_no_job() {
        let _words = crate::l10n::in_english();
        let mut s = windowless();
        s.confirm = Some(Confirm {
            request: ActionRequest {
                kind: ActionKind::BlockOrder,
                args: vec!["block".into(), "order".into(), "b2".into()],
            },
            plan: ActionDoc {
                action: "block order".into(),
                dry_run: true,
                ..ActionDoc::default()
            },
            page: Page::Capacity,
            env: Some("dev".into()),
        });
        s.start_after_wipe = true;
        decline(&mut s);
        assert!(s.confirm.is_none(), "the plan is dropped: a Confirm after it runs nothing");
        assert!(s.jobs.is_empty(), "no job started");
        assert_eq!(s.next_job, 1, "no job id taken");
        assert!(!s.start_after_wipe);
        assert!(!s.notice.is_empty(), "the notice says it was not done");
        // a second Cancel changes nothing
        let notice = s.notice.clone();
        decline(&mut s);
        assert!(s.jobs.is_empty());
        assert_eq!(s.notice, notice);
    }

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    /// A job in flight, without a thread: what the book sees of it.
    fn in_flight(id: u64, purpose: Purpose, args: &[&str], env: &str) -> Job {
        Job {
            id,
            flight: jobs::flight_of(&purpose, &words(args), Some(env)),
            purpose,
            page: Page::Setup,
            label: args.join(" "),
            started: std::time::Instant::now(),
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Tail::new(runner::TAIL_LINES),
            long: false,
            typed: None,
            env: Some(env.to_string()),
        }
    }

    fn spec_of(purpose: Purpose, args: &[&str]) -> JobSpec {
        JobSpec {
            purpose,
            args: words(args),
            page: Page::Setup,
            label: args.join(" "),
            long: false,
            with_env: true,
            stdin: None,
            vars: Vec::new(),
        }
    }

    /// A1-3 and X-AR4-31 through the function every job starts by: a save of the secrets store
    /// while one runs starts no job and the notice names the one that runs. Before, `start_work`
    /// asked nothing and the Cloudflare form's three saves ran side by side on one file.
    #[test]
    fn a1_3_a_second_save_of_the_secrets_store_starts_no_job_and_says_what_runs() {
        let _words = l10n::in_english();
        let mut s = windowless();
        let first = Purpose::Submit { label: "golive secret-set".into() };
        s.jobs.push(in_flight(1, first, &["golive", "secret-set", "cloudflare.token"], "dev"));
        let again = spec_of(
            Purpose::Submit { label: "golive secrets-set".into() },
            &["golive", "secrets-set", "cloudflare"],
        );
        assert_eq!(admitted(&mut s, &again, Some("dev")), None, "the store is written by one run at a time");
        assert_eq!(s.notice, "Store a secret is already running.");
        // another environment is another store; a read of anything goes
        assert!(admitted(&mut s, &again, Some("trial")).is_some());
        let read = spec_of(Purpose::Fetch { key: "secrets-status".into() }, &["secrets", "status"]);
        assert_eq!(admitted(&mut s, &read, Some("dev")), Some(None));
    }

    /// A1-19: a paid action in flight keeps its Plan and its Run from starting again.
    #[test]
    fn a1_19_the_plan_of_an_order_waits_while_the_order_runs() {
        let _words = l10n::in_english();
        let mut s = windowless();
        let order = ActionRequest { kind: ActionKind::BlockOrder, args: words(&["block", "order", "--count", "2"]) };
        s.jobs.push(in_flight(3, Purpose::Run(order.clone()), &["block", "order", "--count", "2", "--yes"], "dev"));
        let plan = spec_of(Purpose::Plan(order), &["block", "order", "--count", "2", "--dry-run"]);
        assert_eq!(admitted(&mut s, &plan, Some("dev")), None);
        assert_eq!(s.notice, "Order servers is already running.");
    }

    /// Every text `dom` shows, in document order.
    pub(crate) fn texts_of(dom: &Dom) -> Vec<String> {
        let mut out: Vec<String> = dom
            .root
            .node_type
            .get_text()
            .into_option()
            .map(|t| t.as_str().to_string())
            .filter(|t| !t.is_empty())
            .into_iter()
            .collect();
        for child in dom.children.as_slice() {
            out.extend(texts_of(child));
        }
        out
    }

    fn order_request() -> ActionRequest {
        ActionRequest { kind: ActionKind::BlockOrder, args: words(&["block", "order"]) }
    }

    /// A1-6: "Use API" (`providers set`, which decides which API holds the failover zone) ran as a
    /// check into a slot nothing renders: a failure was shown nowhere and a success as "Set."
    /// forever. It is a change now: an outcome banner either way, the page read again, and a
    /// second click while it runs starts nothing.
    #[test]
    fn a1_6_use_api_is_a_change_with_an_outcome_not_a_check() {
        let _words = l10n::in_english();
        let spec = provider_set_spec("dns1", "api", "cloud");
        assert_eq!(spec.purpose, Purpose::Submit { label: "providers set".into() });
        assert_eq!(spec.purpose.effect(), jobs::Effect::Change);
        let args = ["providers", "set", "dns1", "--set", "api=cloud"];
        assert_eq!(spec.args, words(&args));
        assert_eq!(spec.page, Page::Settings);
        assert_eq!(ui::action_words(&spec.label), "Switch the DNS provider's API", "words, not the command path");
        let mut s = windowless();
        s.jobs.push(in_flight(8, spec.purpose.clone(), &args, "dev"));
        assert_eq!(admitted(&mut s, &spec, Some("dev")), None, "one click at a time");
    }

    pub(crate) fn show_doc(s: &mut AzCtl, key: &str, json: &str) {
        let Parsed::Doc(doc) = model::parse(json, Some(0)) else {
            panic!("not a document: {key}")
        };
        s.slots.entry(key.to_string()).or_default().doc = Some(doc);
    }

    /// A1-9: the operator clicked report 3 and then report 9 within the Turso round trip: the
    /// table highlighted 9, the card showed 3, and Decide planned `reports decide 9` on the pick.
    /// A decision, a payment's accept or stop and a request's response now act on the document the
    /// card shows, and a click while a detail loads waits.
    #[test]
    fn a1_9_an_action_acts_on_the_document_the_card_shows_not_the_row_last_clicked() {
        let _words = l10n::in_english();
        let mut s = windowless();
        s.forms.set(Field::Decision, "copyright: confirmed");
        // nothing shown yet: nothing to act on, whatever was clicked
        s.report_pick = Some(9);
        assert!(decide_request(&s).is_err(), "no report on the card");
        show_doc(&mut s, "report-show", include_str!("../fixtures/reports-show.json"));
        assert_eq!(shown_report(&s), Some(1));
        let request = decide_request(&s).expect("a decision on the shown report");
        assert_eq!(request.args[..3], words(&["reports", "decide", "1"]), "{:?}", request.args);
        s.payment_pick = Some(99);
        show_doc(&mut s, "payment-show", include_str!("../fixtures/payments-show.json"));
        assert_eq!(shown_payment(&s), Some(7));
        assert_eq!(accept_request(&s).expect("accept").args[..3], words(&["payments", "accept", "7"]));
        assert_eq!(stop_mandate_request(&s).expect("stop").args, words(&["payments", "stop-mandate", "7"]));
        s.authority_pick = Some(99);
        s.forms.set(Field::RespondDecision, "complied");
        s.forms.set(Field::RespondProvided, "nothing");
        show_doc(&mut s, "authority-show", include_str!("../fixtures/authority-show.json"));
        assert_eq!(shown_authority(&s), Some(1));
        assert_eq!(respond_request(&s).expect("respond").args[..3], words(&["authority", "respond", "1"]));
    }

    /// A1-8: a plan asked on trial and answered after the window moved to live opened a confirm
    /// titled "LIVE: ..." with the steps and prices of the trial plan; Confirm then ran the live
    /// environment. The plan of another environment is dropped with a word.
    #[test]
    fn a1_8_a_plan_asked_on_another_environment_is_dropped() {
        let _words = l10n::in_english();
        let mut s = windowless();
        s.env = Some("live".into());
        let plan = ActionDoc { action: "block order".into(), dry_run: true, ..ActionDoc::default() };
        let order = order_request();
        assert!(!offer_plan(&mut s, &Some("trial".to_string()), &order, plan.clone(), Page::Capacity));
        assert!(s.confirm.is_none(), "no confirm opens over a plan of another environment");
        assert_eq!(s.notice, "The plan for Order servers was made on another environment and is dropped.");
        assert!(offer_plan(&mut s, &Some("live".to_string()), &order, plan, Page::Capacity));
        assert_eq!(s.confirm.as_ref().and_then(|c| c.env.as_deref()), Some("live"));
        assert!(!s.confirm_is_stale());
        s.env = Some("trial".into());
        assert!(s.confirm_is_stale(), "a confirm that outlived a switch never runs");
    }

    /// A1-8: the confirm says LIVE by the environment its plan was made on.
    #[test]
    fn a1_8_the_confirm_is_live_by_its_own_environment() {
        let confirm = |env: &str| Confirm {
            request: order_request(),
            plan: ActionDoc::default(),
            page: Page::Capacity,
            env: Some(env.to_string()),
        };
        assert!(ui::confirm_is_live(&confirm("live")));
        assert!(!ui::confirm_is_live(&confirm("trial")), "the window may show live by the time it is drawn");
    }

    /// A1-8: an outcome of a run that started before a switch names the environment it ran on.
    #[test]
    fn a1_8_a_run_started_before_the_switch_names_its_environment() {
        let _words = l10n::in_english();
        let mut s = windowless();
        s.env = Some("trial".into());
        let mut outcome = Outcome::form(Page::Capacity, "x");
        outcome.title = "Done: Order servers".into();
        outcome.env = Some("live".into());
        assert_eq!(ui::outcome_title(&s, &outcome), "On live: Done: Order servers");
        s.env = Some("live".into());
        assert_eq!(ui::outcome_title(&s, &outcome), "Done: Order servers", "the window shows that environment");
        outcome.env = None;
        s.env = Some("trial".into());
        assert_eq!(ui::outcome_title(&s, &outcome), "Done: Order servers", "an outcome that names none says none");
    }

    /// A1-15: the forms keep typed secrets in plain Strings and the state derives Debug, so a
    /// `dbg!` of it, a failed assert over it or a crash report would print the IPMI password, a
    /// signing passphrase, a Cloudflare token, a provider's key. Debug shows them as
    /// `<redacted>`; the plain fields still show.
    #[test]
    fn a1_15_a_debug_print_of_the_forms_does_not_give_a_typed_secret_away() {
        let mut s = windowless();
        s.forms.set(Field::SrvIpmiPassword, "ipmi-pass-1");
        s.forms.set(Field::SignPassphrase, "sign-pass-2");
        s.forms.set(Field::SrvName, "node-seven");
        s.golive.set(GField::CfToken, "cf-token-3");
        s.golive.set(GField::PaySecret("stripe", "secret_key"), "sk_live_4");
        s.golive.set(GField::CfZone, "zone-nine");
        s.setup.forms.set("control.api-token", "turso-token-5");
        s.setup.forms.set("control.platform", "{\"token\":\"platform-6\"}");
        s.setup.forms.set("control.url", "libsql://example");
        let shown = [
            ("forms", format!("{:?}", s.forms)),
            ("go-live", format!("{:?}", s.golive)),
            ("setup", format!("{:?}", s.setup)),
        ];
        for (what, text) in &shown {
            for secret in ["ipmi-pass-1", "sign-pass-2", "cf-token-3", "sk_live_4", "turso-token-5", "platform-6"] {
                assert!(!text.contains(secret), "{what}: the secret {secret} was printed: {text}");
            }
            assert!(text.contains("<redacted>"), "{what}: the secrets are shown as redacted: {text}");
        }
        assert!(shown[0].1.contains("node-seven"), "a plain field still shows");
        assert!(shown[1].1.contains("zone-nine"));
        assert!(shown[2].1.contains("libsql://example"));
        // the texts themselves are unchanged
        assert_eq!(s.forms.get(Field::SrvIpmiPassword), "ipmi-pass-1");
        assert_eq!(s.golive.get(GField::CfToken), "cf-token-3");
        assert_eq!(s.setup.forms.get("control.api-token"), "turso-token-5");
    }

    /// A step of the recovery key, open and not ticked as stored.
    fn key_step(stored: bool) -> recovery::RecoveryStep {
        recovery::RecoveryStep {
            key: azctl::api::RecoveryKey::new("AGE-SECRET-KEY-1T"),
            public_key: "age1x".to_string(),
            stored,
            copied: None,
        }
    }

    /// S0857: a refused copy of the recovery key is said beside the key, which stays on the screen.
    #[test]
    fn a_refused_copy_of_the_recovery_key_is_said_beside_the_key() {
        use azul::dom::CopyRefusal;

        let mut s = windowless();
        s.recovery = Some(key_step(false));
        let copied = |s: &AzCtl| s.recovery.as_ref().expect("the step is open").copied;
        copy_answered(&mut s, &Copied::RecoveryKey, ClipboardAnswer::Refused(CopyRefusal::System));
        assert_eq!(copied(&s), Some(ClipboardAnswer::Refused(CopyRefusal::System)));
        let refused = s.notice.clone();
        copy_answered(&mut s, &Copied::RecoveryKey, ClipboardAnswer::Accepted);
        assert_eq!(copied(&s), Some(ClipboardAnswer::Accepted));
        assert_ne!(s.notice, refused);
        // the copy of another value says nothing beside the key
        s.recovery = Some(key_step(false));
        copy_answered(&mut s, &Copied::Value("azctl-menu-row".to_string()), ClipboardAnswer::Accepted);
        assert_eq!(copied(&s), None);
    }

    /// A1-1: the recovery key of a new secrets identity is shown once and held by nothing else;
    /// a close with its step open and the key not ticked as stored is held. Ticking it costs
    /// nothing, and the step then closes with its Close.
    #[test]
    fn a1_1_quitting_costs_the_recovery_key_until_it_is_ticked() {
        let mut s = windowless();
        assert_eq!(s.quit_reason(), None);
        s.recovery = Some(key_step(false));
        assert_eq!(s.quit_reason(), Some(QuitReason::RecoveryKey));
        assert!(close_is_held(&s));
        s.recovery = Some(key_step(true));
        assert_eq!(s.quit_reason(), None, "a ticked step loses nothing: the key is kept");
        assert!(!close_is_held(&s));
    }

    /// A1-1: a confirmed change or a form's save costs the quit - running or stopping - and a
    /// read (the 5 s status poll is one), a plan and a stream cost nothing.
    #[test]
    fn a1_1_quitting_costs_a_running_change_not_a_read_a_plan_or_a_stream() {
        let _words = l10n::in_english();
        let mut s = windowless();
        s.jobs.push(in_flight(1, Purpose::Fetch { key: "dev-quick".into() }, &["dev", "status", "--quick"], "dev"));
        s.jobs.push(in_flight(2, Purpose::Plan(order_request()), &["block", "order", "--dry-run"], "dev"));
        s.jobs.push(in_flight(3, Purpose::Follow, &["logs", "--follow"], "dev"));
        assert_eq!(s.quit_reason(), None, "nothing is lost by quitting under a read");
        s.jobs.push(in_flight(4, Purpose::Run(order_request()), &["block", "order", "--yes"], "dev"));
        assert_eq!(s.quit_reason(), Some(QuitReason::Running("Order servers".to_string())));
        s.jobs[3].cancel.store(true, Ordering::Relaxed);
        assert_eq!(
            s.quit_reason(),
            Some(QuitReason::Running("Order servers".to_string())),
            "a change asked to stop is not gone until it ends"
        );
        s.jobs.truncate(3);
        s.jobs.push(in_flight(5, Purpose::Submit { label: "config set".into() }, &["config", "set", "k", "v"], "dev"));
        assert!(s.quit_reason().is_some(), "a form's save is a change");
    }

    /// A1-1: the question goes when its cause is gone; a held close asks, a quit passes.
    #[test]
    fn a1_1_the_quit_question_goes_when_its_cause_is_gone_and_a_quit_passes_the_guard() {
        let mut s = windowless();
        s.recovery = Some(key_step(false));
        guard_said(&mut s, CloseGuardEventKind::Ask);
        assert!(s.quit_asked, "the guard held a close: the question opens");
        s.settle_questions();
        assert!(s.quit_asked, "its cause is still there");
        s.recovery = Some(key_step(true));
        s.settle_questions();
        assert!(!s.quit_asked, "the key was ticked: nothing to ask");
        // the guard's own answers close our question; the person's Quit lets the next close pass
        s.recovery = Some(key_step(false));
        guard_said(&mut s, CloseGuardEventKind::Ask);
        guard_said(&mut s, CloseGuardEventKind::Cancel);
        assert!(!s.quit_asked);
        guard_said(&mut s, CloseGuardEventKind::Ask);
        assert!(close_is_held(&s));
        quit_chosen(&mut s);
        assert!(!s.quit_asked && !close_is_held(&s), "the close that Quit raises is not held again");
        // Keep open leaves the window and clears the question
        let mut kept = windowless();
        kept.recovery = Some(key_step(false));
        guard_said(&mut kept, CloseGuardEventKind::Ask);
        keep_open(&mut kept);
        assert!(!kept.quit_asked && close_is_held(&kept), "the next close asks again");
    }

    /// A1-1 and A1-2: the quit question is the newest layer: Escape keeps the window open and
    /// stops no job.
    #[test]
    fn a1_1_escape_closes_the_quit_question_before_it_can_stop_a_job() {
        let mut s = windowless();
        s.recovery = Some(key_step(false));
        let mut change = in_flight(2, Purpose::Run(order_request()), &["block", "order", "--yes"], "dev");
        change.long = true;
        change.page = s.page;
        s.jobs.push(change);
        s.stop_ask = Some(2);
        s.quit_asked = true;
        assert_eq!(s.escape(), EscapeDoes::KeepOpen);
        assert!(!s.jobs[0].stopping());
    }

    /// A1-2: Cancel and Escape dropped a confirmed multi-step run at whatever step it was on, with
    /// no question. A change now asks (Keep running leaves it, Stop sets its flag); a read still
    /// stops at once; a change that is stopping already asks nothing again.
    #[test]
    fn a1_2_cancel_on_a_change_asks_first_and_a_read_stops_at_once() {
        let _words = crate::l10n::in_english();
        let mut s = windowless();
        s.jobs.push(in_flight(1, Purpose::Fetch { key: "speed".into() }, &["speed"], "dev"));
        s.jobs.push(in_flight(2, Purpose::Run(order_request()), &["block", "order", "--yes"], "dev"));
        ask_stop(&mut s, 1);
        assert!(s.jobs[0].stopping(), "a read stops at once");
        assert_eq!(s.stop_ask, None);
        ask_stop(&mut s, 2);
        assert!(!s.jobs[1].stopping(), "a change asks first");
        assert_eq!(s.stop_ask, Some(2));
        keep_running(&mut s);
        assert_eq!((s.stop_ask, s.jobs[1].stopping()), (None, false), "Keep running leaves it");
        ask_stop(&mut s, 2);
        stop_confirmed(&mut s);
        assert!(s.jobs[1].stopping(), "Stop sets its flag");
        assert_eq!(s.stop_ask, None);
        ask_stop(&mut s, 2);
        assert_eq!(s.stop_ask, None, "no second question about a change that is stopping");
    }

    /// A1-2: the stop question goes when its change is gone (it ended) or stopping.
    #[test]
    fn a1_2_the_stop_question_goes_when_its_change_is_gone() {
        let mut s = windowless();
        s.jobs.push(in_flight(2, Purpose::Run(order_request()), &["block", "order", "--yes"], "dev"));
        s.stop_ask = Some(2);
        s.settle_questions();
        assert_eq!(s.stop_ask, Some(2), "its change still runs");
        s.jobs[0].cancel.store(true, Ordering::Relaxed);
        s.settle_questions();
        assert_eq!(s.stop_ask, None, "it is stopping already: nothing to ask");
        s.stop_ask = Some(2);
        s.jobs.clear();
        s.settle_questions();
        assert_eq!(s.stop_ask, None, "it ended");
    }

    /// A1-2 and A1-1: one Escape never both closes a question and stops a job.
    #[test]
    fn a1_2_escape_closes_the_stop_question_before_it_asks_to_stop_a_job() {
        let mut s = windowless();
        s.page = Page::Capacity;
        let mut change = in_flight(2, Purpose::Run(order_request()), &["block", "order", "--yes"], "dev");
        change.page = Page::Capacity;
        change.long = true;
        s.jobs.push(change);
        assert_eq!(s.escape(), EscapeDoes::AskStop(2), "the page's running change is asked about");
        s.confirm = Some(Confirm {
            request: order_request(),
            plan: ActionDoc { action: "block order".into(), dry_run: true, ..ActionDoc::default() },
            page: Page::Capacity,
            env: Some("dev".into()),
        });
        assert_eq!(s.escape(), EscapeDoes::DeclinePlan, "the open confirm closes first");
        s.stop_ask = Some(2);
        assert_eq!(s.escape(), EscapeDoes::KeepRunning, "the stop question closes before the confirm");
    }

    /// A1-2: a change the window stopped says it may have run in part, and what it said last
    /// (for a provisioning, the steps it had done); a read that was stopped has nothing to say.
    #[test]
    fn a1_2_a_stopped_change_says_it_may_have_run_in_part_and_what_it_said_last() {
        let _words = l10n::in_english();
        let said: Vec<String> = (1..=7).map(|i| format!("step {i}")).collect();
        let o = Outcome::stopped(Page::Capacity, "Install a server", &said, true);
        assert!(!o.ok);
        assert_eq!(o.title, "Stopped: Install a server");
        assert_eq!(o.lines[0], "It may have run in part. What it did stays done: check the page.");
        let last: Vec<&str> = o.lines[1..].iter().map(String::as_str).collect();
        assert_eq!(last, ["It said: step 3", "It said: step 4", "It said: step 5", "It said: step 6", "It said: step 7"]);
        assert!(Outcome::stopped(Page::Capacity, "Speed", &[], false).lines.is_empty());
    }

    /// A1-2 and A1-19: a change that was asked to stop is shown as stopping, not as running.
    #[test]
    fn a1_2_a_stopping_change_says_stopping_in_its_panel() {
        let _words = l10n::in_english();
        let app = RefAny::new(());
        let job = in_flight(2, Purpose::Run(order_request()), &["block", "order", "--yes"], "dev");
        let running = texts_of(&ui::progress_panel(&job, &app));
        assert!(running[0].starts_with("Running: Order servers ("), "{running:?}");
        job.cancel.store(true, Ordering::Relaxed);
        let stopping = texts_of(&ui::progress_panel(&job, &app));
        assert!(stopping[0].starts_with("Stopping: Order servers ("), "{stopping:?}");
        // the question is there only while a change is being asked about
        let mut s = windowless();
        s.jobs.push(job);
        assert!(ui::stop_dom(&s, &app).is_none());
        s.stop_ask = Some(2);
        assert!(ui::stop_dom(&s, &app).is_some());
    }

    /// A1-3 and A1-16: a field is emptied when the job that took its text reports a success, and
    /// keeps the text when the job fails or never starts.
    #[test]
    fn a1_3_a_field_is_emptied_only_when_its_job_reports_a_success() {
        let mut s = windowless();
        s.golive.set(GField::CfToken, "token");
        s.forms.set(Field::SignPassphrase, "pass");
        s.setup.forms.set("control.api-token", "api");
        let all = || {
            vec![
                Taken::Golive(GField::CfToken),
                Taken::Form(Field::SignPassphrase),
                Taken::Setup("control.api-token".to_string()),
            ]
        };
        s.held.took(5, all());
        release_held(&mut s, 5, false);
        assert_eq!(s.golive.get(GField::CfToken), "token", "a failed run keeps the text to correct");
        assert_eq!(s.forms.get(Field::SignPassphrase), "pass");
        assert_eq!(s.setup.forms.get("control.api-token"), "api");
        s.held.took(6, all());
        release_held(&mut s, 6, true);
        assert_eq!(s.golive.get(GField::CfToken), "", "AzCtl keeps no copy of what a run used");
        assert_eq!(s.forms.get(Field::SignPassphrase), "");
        assert_eq!(s.setup.forms.get("control.api-token"), "");
        // a job nobody took anything for empties nothing
        s.golive.set(GField::CfZone, "z");
        release_held(&mut s, 7, true);
        assert_eq!(s.golive.get(GField::CfZone), "z");
    }

    #[test]
    fn every_page_is_a_screen_in_the_sidebars_order() {
        let names: Vec<&str> = Page::ALL.iter().map(|p| p.name()).collect();
        assert_eq!(names, SCREENS);
    }

    #[test]
    fn the_first_ten_pages_have_a_key() {
        assert_eq!(digit(VirtualKeyCode::Key1), Some(0));
        assert_eq!(digit(VirtualKeyCode::Key0), Some(9));
        assert_eq!(digit(VirtualKeyCode::A), None);
        assert_eq!(Page::listed()[9], Page::Keys, "the tenth row of the sidebar");
    }

    #[test]
    fn a_refresh_fetches_the_cheap_reads_again_but_not_the_checks() {
        assert_eq!(refetched_with("live:b1"), Some(Page::Overview));
        assert_eq!(refetched_with("disk-status"), Some(Page::Disks));
        assert_eq!(refetched_with("report-show"), Some(Page::Customers));
        assert_eq!(refetched_with("payment-show"), Some(Page::Customers));
        assert_eq!(refetched_with("authority-show"), Some(Page::Customers));
        assert_eq!(refetched_with("speed"), None);
        assert_eq!(refetched_with("net"), None);
        assert_eq!(refetched_with("selftest"), None);
    }

    #[test]
    fn a_refetch_or_a_follow_line_orders_again_the_table_its_rows_fill() {
        assert_eq!(tables_of("logs").to_vec(), vec![ids::LOGS_TABLE]);
        assert_eq!(tables_of("disks").to_vec(), vec![ids::DISKS_TABLE]);
        assert!(tables_of("status").is_empty(), "no table shows the status");
        assert!(tables_of("disk-status").is_empty(), "a node's disks are a simple table");
    }

    fn action(json: &str) -> ActionDoc {
        match model::parse(json, Some(0)) {
            Parsed::Doc(Document {
                body: Body::Action(a),
                ..
            }) => a,
            other => panic!("not an action: {other:?}"),
        }
    }

    #[test]
    fn a_local_changes_outcome_lists_its_plain_values_not_the_whole_environment() {
        let _words = l10n::in_english();
        let up = action(include_str!("../fixtures/dev-up-done.json"));
        let o = Outcome::brief(Page::Local, &up, true);
        assert_eq!(o.title, "Done: Started the local environment: 3 of 3 nodes up");
        assert!(o.lines.is_empty(), "no nested environment, no booleans: {:?}", o.lines);
        let open = action(include_str!("../fixtures/dev-open-azdrive-done.json"));
        let o = Outcome::brief(Page::Local, &open, true);
        assert!(o.lines.iter().any(|l| l == "pid: 5120"), "{:?}", o.lines);
        assert!(o.lines.iter().any(|l| l.starts_with("log: ")), "{:?}", o.lines);
    }

    #[test]
    fn a_failed_change_keeps_azctls_message_under_details_and_says_one_fact_at_most() {
        let _words = l10n::in_english();
        let raw = Failure {
            kind: azctl::api::kinds::FAILED.to_string(),
            message: "drives ban: SQLite error: something deep in the library".to_string(),
            ..Failure::default()
        };
        let o = Outcome::failed(Page::Customers, "Ban a drive failed", &raw);
        assert!(o.lines.is_empty(), "nothing but azctl's text to say: {:?}", o.lines);
        assert!(o.details.contains("something deep"), "the raw text under Details");
        let old = Failure {
            message: "no such table: drive_bans".to_string(),
            ..raw.clone()
        };
        let o = Outcome::failed(Page::Customers, "Ban a drive failed", &old);
        assert_eq!(o.lines, vec!["The control database is missing tables".to_string()]);
        let silent = Failure {
            kind: azctl::api::kinds::UNREACHABLE.to_string(),
            address: Some("10.0.0.7:9101".to_string()),
            ..raw
        };
        let o = Outcome::failed(Page::Disks, "Show failed", &silent);
        assert_eq!(o.lines, vec!["10.0.0.7:9101 does not answer".to_string()]);
        for l in &o.lines {
            assert!(!l.contains("Details"), "{l}");
        }
    }

    #[test]
    fn only_an_action_that_ran_to_its_end_switches_the_environment() {
        let done = model::parse(include_str!("../fixtures/dev-up-done.json"), Some(0));
        assert!(done_action(&done));
        let plan = model::parse(include_str!("../fixtures/dev-use-local-plan.json"), Some(0));
        assert!(!done_action(&plan), "a plan changed nothing");
        let findings = model::parse(include_str!("../fixtures/dev-up-done.json"), Some(1));
        assert!(!done_action(&findings), "azctl exited 1");
    }

    #[test]
    fn the_local_page_is_a_screen_and_its_copy_buttons_have_plain_ids() {
        assert_eq!(Page::named("local"), Some(Page::Local));
        assert_eq!(view::slug("d_7f3a Secret key"), "d-7f3a-secret-key");
        assert_eq!(view::slug("S3 endpoint"), "s3-endpoint");
        assert_eq!(view::slug("Control (libsql)"), "control-libsql");
    }

    #[test]
    fn output_without_a_document_shows_what_azctl_said() {
        let tail = vec!["error: unexpected argument '--json' found".to_string()];
        match with_stderr(Parsed::Bad("azctl printed nothing".to_string()), &tail) {
            Parsed::Bad(why) => assert!(why.contains("unexpected argument"), "{why}"),
            other => panic!("{other:?}"),
        }
    }
}
