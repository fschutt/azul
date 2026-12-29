//! AzWorkspace: the workspace of a company and the manager of the Azlin apps.
//!
//! Every start opens the frame of the workspace ([`ws_frame`]: the sidebar with its sections), on a computer and on
//! a phone; the login stands before it while it is asked for. The installed apps are the Updates section
//! ([`ws_updates`]): check, update, revert, uninstall, the channel and the update source. A computer with no Azlin
//! app has a card on the Overview whose button starts the install ([`wizard`]); a phone installs no apps. The work
//! runs on a `Thread` ([`jobs`]); what it does on disk is the [`model`]'s.
//!
//! A timer carries out the apps' "Update now" (an app writes its request, starts the manager
//! with `--apply <key>` and quits; the manager installs the staged version once the app's
//! process is gone and starts it again).
//!
//! On stdout, for scripts (`scripts/workspace_e2e.py`): `AZWORKSPACE_SCREEN <screen>`,
//! `AZWORKSPACE_STEP <index> <step>`, `AZWORKSPACE_TOTAL <bytes>`, `AZWORKSPACE_PATH <path>`,
//! `AZWORKSPACE_CHANNEL <channel> autoupdate=<bool>`, `AZWORKSPACE_COPIED <command>`,
//! `AZWORKSPACE_INSTALLED <key> <version>`, `AZWORKSPACE_INSTALL_FAILED <key> <why>`,
//! `AZWORKSPACE_PROGRESS <percent>`, `AZWORKSPACE_DONE installed=<n> failed=<n>`,
//! `AZWORKSPACE_STORAGE server=<address or -> drive=<id or ->`, `AZWORKSPACE_FINISHED show_apps=<bool>`, `AZWORKSPACE_ROW <key> <installed> <available>
//! <status>`, `AZWORKSPACE_REQUESTED <key> <version or error>`.

mod apps;
mod jobs;
mod l10n;
#[cfg(test)]
mod l10n_tests;
pub mod model;
mod screen;
mod settings;
mod storage;
mod usage;
#[cfg(test)]
mod sample_tests;
#[cfg(test)]
mod screen_tests;
#[cfg(test)]
mod storage_tests;
mod wish;
mod wizard;
mod ws;
mod ws_actions;
mod ws_alerts;
mod ws_area;
mod ws_backends;
mod ws_certificate;
mod ws_buy;
mod ws_buy_fakes;
mod ws_buy_jobs;
mod ws_buy_page;
mod ws_buy_sheets;
mod ws_cli;
mod ws_cloudflare;
mod ws_connect;
mod ws_claims;
mod ws_close;
mod ws_commands;
mod ws_connect_real;
#[cfg(test)]
#[path = "ws_mac_test.rs"]
mod ws_mac_test;
#[cfg(test)]
#[path = "ws_login_ways_test.rs"]
mod ws_login_ways_test;
#[cfg(test)]
#[path = "ws_connect_signer_test.rs"]
mod ws_connect_signer_test;
#[cfg(test)]
#[path = "jobs_finished_test.rs"]
mod jobs_finished_test;
mod ws_databases_real;
mod ws_install_real;
mod ws_mesh_real;
mod ws_pages_real;
mod ws_password;
mod ws_password_fakes;
mod ws_connect_ui;
mod ws_deploy;
mod ws_deploy_ui;
mod ws_dns;
mod ws_domains;
mod ws_drive;
mod ws_drive_key;
mod ws_drive_ui;
mod ws_e2e;
mod ws_e2e_drive;
mod ws_e2e_buy;
mod ws_e2e_fleet;
mod ws_e2e_groups;
mod ws_e2e_pages;
mod ws_e2e_mail;
mod ws_e2e_net;
mod ws_e2e_site;
mod ws_e2e_move_dns;
mod ws_e2e_requests;
mod ws_e2e_runners;
mod ws_e2e_upgrade;
mod ws_e2e_vm;
mod ws_e2e_zone;
mod ws_fakes;
mod ws_fleet;
mod ws_fleet_real;
mod ws_fleet_ui;
mod ws_flow;
mod ws_foot;
mod ws_frame;
mod ws_group_sheets;
mod ws_access;
mod ws_access_keys;
mod ws_access_pages;
mod ws_access_real;
mod ws_access_ui;
mod ws_groups;
mod ws_groups_file;
mod ws_groups_ui;
mod ws_guide;
mod ws_half;
mod ws_invite;
mod ws_graphs;
mod ws_host;
mod ws_host_connect;
mod ws_host_deploy;
mod ws_host_fleet;
mod ws_host_login;
mod ws_host_mesh;
mod ws_host_databases;
mod ws_host_networks;
mod ws_host_newsite;
mod ws_host_openfile;
mod ws_host_pages;
mod ws_host_programs;
mod ws_host_requests;
mod ws_host_runners;
mod ws_host_zone;
mod ws_jobs;
mod ws_keyssh;
mod ws_keystore;
mod ws_lines;
mod ws_lock;
mod ws_login;
mod ws_accounts;
mod ws_login_art;
mod ws_login_log;
mod ws_login_ui;
mod ws_look;
mod ws_mail;
mod ws_mail_back;
mod ws_mail_cli;
mod ws_team_mail;
mod ws_mail_fakes;
mod ws_mail_relay;
mod ws_mail_release;
mod ws_mail_reputation;
mod ws_mail_sending;
mod ws_mail_work;
mod ws_mesh;
mod ws_mesh_ui;
mod ws_alert_words;
mod ws_monitor;
mod ws_rule_editor;
mod ws_monitor_sources;
mod ws_monitor_scenes;
mod ws_move_dns;
mod ws_move_dns_sheets;
mod ws_move_fakes;
mod ws_nav;
mod ws_databases;
mod ws_advdb;
mod ws_answer;
mod ws_advdb_ui;
mod ws_host_site;
mod ws_sign_out;
mod ws_site;
mod ws_outside;
mod ws_outside_ui;
mod ws_site_backend;
mod ws_site_keys;
mod ws_site_keys_ui;
mod ws_site_ui;
mod ws_databases_ui;
mod ws_networks;
mod ws_changes;
mod ws_changes_ui;
mod ws_numbers;
mod ws_host_times;
mod ws_team;
mod ws_team_ui;
mod ws_team_work;
mod ws_times;
mod ws_times_ui;
mod ws_numbers_ui;
mod ws_networks_ui;
mod ws_notify;
mod ws_onboard;
mod ws_onboard_ui;
mod ws_overview;
mod ws_newsite;
mod ws_newsite_ui;
mod ws_openfile;
mod ws_openfile_ui;
mod ws_page_sheets;
mod ws_pages;
mod ws_pages_ui;
mod ws_people;
mod ws_picker;
mod ws_plain;
mod ws_port25;
mod ws_programs;
mod ws_question;
mod ws_programs_ui;
mod ws_recovery;
mod ws_requests;
mod ws_rights;
mod ws_requests_sql;
mod ws_requests_ui;
mod ws_requests_work;
mod ws_runner_sheets;
mod ws_runners;
mod ws_runners_ui;
mod ws_secret_sheets;
mod ws_ci;
mod ws_ci_server;
mod ws_ci_server_real;
mod ws_ci_server_ui;
mod ws_ci_ui;
mod ws_runs;
mod ws_runs_real;
mod ws_runs_ui;
mod ws_person;
mod ws_person_ui;
mod ws_proof;
mod ws_ci_ask;
mod ws_sample_de;
mod ws_save;
mod ws_secrets;
mod ws_secrets_ui;
mod ws_servers;
mod ws_key_work;
mod ws_keys_ui;
mod ws_sshkeys;
mod ws_sshkeys_ui;
mod ws_settings;
mod ws_sheet;
mod ws_shown;
mod ws_suspend;
mod ws_sync;
mod ws_update_cards;
mod ws_updates;
mod ws_upgrade;
mod ws_upgrade_fakes;
mod ws_upgrade_sheets;
mod ws_versions;
mod ws_waiting;
mod ws_want;
mod ws_zone;
mod ws_zone_ui;
mod ws_vm_fakes;
mod ws_vm_delete;
mod ws_vm_jobs;
mod ws_vm_measured;
mod ws_vm_page;
mod ws_vm_picker;
mod ws_vm_sheets;

use std::path::PathBuf;

use azul::{
    dom::VirtualKeyCode,
    file::FilePath,
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::{
        AboutDialog, FormFactor, MessageBox, MessageBoxKind, Modal, ModalState, StandardDialogEvent,
        StandardDialogEventKind,
    },
};
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec, LanguagePref},
    at_login,
    azlin_config::{self, AzlinConfig, UpdatesSection},
    l10n::{t, t_args, Arg},
    login_item::Names,
    one_program,
    shortcuts::Shortcut,
    ui as kit,
    update::{self, AzulEngine},
};

use crate::{
    jobs::{Job, JobKind, Progress},
    model::{Fetching, Installed, Os, Places},
    wish::Wish,
};

/// The names `--screen` takes. Every start opens the frame of the workspace; the names of the old screens open
/// the section that took their place (`apps` and `channel`: Updates; `wizard`: the Overview, whose card starts the
/// install).
pub const SCREENS: [&str; 7] = ["auto", "workspace", "wizard", "apps", "channel", "settings", "updates"];

/// What azlin-appkit's switches know about AzWorkspace.
pub const SPEC: AppSpec = AppSpec {
    name: "AzWorkspace",
    binary: "AzWorkspace",
    summary: "installs the Azlin apps and keeps them up to date",
    screens: &SCREENS,
    files_help: "",
};

/// The About facts.
pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzWorkspace",
    version: env!("CARGO_PKG_VERSION"),
    // The About box says it by `azworkspace-about-summary`.
    summary: "Installs the Azlin apps and keeps them up to date: stable or beta, staged \
              rollouts, one previous version kept for Revert.",
    license: "MIT",
    app_folder: "installmgr",
};

/// The keys the manager answers.
pub const SHORTCUTS: [Shortcut; 4] = [
    Shortcut::new("azworkspace-shortcuts", "Mod+,", "kit-shortcut-settings"),
    Shortcut::new("azworkspace-shortcuts", "F1", "azworkspace-shortcut-about"),
    Shortcut::new("azworkspace-shortcuts", "F5", "azworkspace-shortcut-check"),
    Shortcut::new("azworkspace-shortcuts", "Escape", "azworkspace-shortcut-escape"),
];

/// What the item is called that starts AzWorkspace at login.
const LOGIN_ITEM: Names = Names { label: "io.azlin.workspace", entry: "io.azlin.workspace", script: "AzWorkspace" };

/// How often the apps' "Update now" requests are looked for.
const POLL_MS: u64 = 3_000;
/// How long the periodic check waits after the last one, with auto-update on.
const CHECK_EVERY_SECS: u64 = 6 * 3600;

/// Where a start opens the frame: a section and its tab.
///
/// Every start opens the frame of the workspace, on a computer and on a phone, and never the install by itself:
/// the Overview's card starts it. `--screen` names a section (the names of the old screens open the one that took
/// their place); an app that asked for its update opens Updates.
pub(crate) fn start_place(name: Option<&str>, applying: bool) -> (ws_nav::Section, usize) {
    use ws_nav::{Section, View};
    let updates = |view| (Section::Updates, ws_monitor::tab_of(Section::Updates, view).unwrap_or(0));
    match name {
        Some("apps" | "updates") => updates(View::Apps),
        Some("channel") => ws_nav::place_of(View::Channel).unwrap_or((Section::Settings, 0)),
        Some("settings") => (Section::Settings, 0),
        Some("requests") => (Section::Pages, Section::Pages.views().iter().position(|view| *view == ws_nav::View::Requests).unwrap_or(0)),
        _ if applying => updates(View::Apps),
        _ => (Section::Overview, 0),
    }
}

/// Puts a start's window where [`start_place`] says: the frame on that section, the install closed.
pub(crate) fn begin(m: &mut Manager, name: Option<&str>, applying: bool) {
    let (section, tab) = start_place(name, applying);
    m.ws.flows.hide();
    if section != m.ws.section || tab != m.ws.tab {
        m.ws.open_section(section);
        // Not every tab of a section is always there.
        let view = section.views().get(tab);
        m.ws.tab = m.ws.views().iter().position(|one| Some(one) == view).unwrap_or(0);
    }
}

/// Puts the window of a start where `wish` says. A folder of AzDrive waits until its form or its jobs can show ([`ws_waiting`]).
fn take_wish(m: &mut Manager, wish: Wish) {
    match wish {
        Wish::Window => begin(m, None, false),
        Wish::Screen(name) => begin(m, Some(&name), false),
        Wish::Update(_) => begin(m, None, true),
        Wish::Deploy(_) | Wish::RollOut(_) | Wish::Jobs(_) | Wish::Join(_) => {
            begin(m, None, false);
            ws_waiting::add(&mut m.ws, wish);
        }
    }
}

/// AzWorkspace was started again: this window takes over what it was started for, as soon as nothing is open that would be lost.
fn on_wish(app: &mut RefAny, info: &mut CallbackInfo, text: &str) -> Update {
    let Some(wish) = Wish::of_text(text) else {
        eprintln!("[azworkspace] another start wants something this version does not know: {:?}", text.lines().next().unwrap_or_default());
        return Update::DoNothing;
    };
    match app.downcast_mut::<Manager>() {
        Some(mut m) => ws_waiting::add(&mut m.ws, wish),
        None => return Update::DoNothing,
    }
    let _update = ws_waiting::go_on(app, info, ws_waiting::When::Asked); // drop: the line of what waits is drawn too
    Update::RefreshDom
}

/// A link was opened for this app (`azlin://join/...`), also the one that started it: it waits like every order until nothing is open that would be
/// lost, and then its page says what it is. Nobody joins by a click on a link.
extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(link) = wish::join_link(&azul_appkit::arrive::opened(&info).links) else {
        eprintln!("[azworkspace] not opened: no link of an invitation");
        return Update::DoNothing;
    };
    match data.downcast_mut::<Manager>() {
        Some(mut m) => ws_waiting::add(&mut m.ws, Wish::Join(link)),
        None => return Update::DoNothing,
    }
    let _update = ws_waiting::go_on(&mut data, &mut info, ws_waiting::When::Asked); // drop: the line of what waits is drawn too
    Update::RefreshDom
}

/// What the window shows: the login first while it is asked for and nobody signed in, or somebody whom the workspace does not know, then the
/// frame. This is the one gate of the window: no page checks the login itself. There is no window other than these two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shows {
    Login,
    Frame,
}

/// What `m` shows now.
pub(crate) fn shows(m: &Manager) -> Shows {
    if m.ws.login.shown() || m.ws.is_stranger() {
        Shows::Login
    } else {
        Shows::Frame
    }
}

/// The name scripts know the open place by (`AZWORKSPACE_SCREEN`): the install, the apps and the update settings
/// keep the names of the screens they were, any other page is the workspace.
pub(crate) fn place_name(m: &Manager) -> &'static str {
    if m.ws.flows.shown() == Some(ws_flow::Flow::Apps) {
        return "wizard";
    }
    match (m.ws.section, m.ws.view()) {
        (ws_nav::Section::Settings, ws_nav::View::Channel) => "channel",
        (ws_nav::Section::Settings, ws_nav::View::General) => "settings",
        (ws_nav::Section::Updates, ws_nav::View::Apps) => "apps",
        _ => "workspace",
    }
}

/// Whether this window can install apps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstallWay {
    Open,
    /// A phone has no folder to install them into.
    NotHere,
    /// Nothing can be fetched, and no package manager of this computer brings the apps: the key of the words that say why.
    Blocked(&'static str),
}

/// Whether `m` can install apps. An install that would end at a grey button is not offered.
pub(crate) fn install_way(m: &Manager) -> InstallWay {
    if m.ws.phone || azul_appkit::form::touch_platform() {
        return InstallWay::NotHere;
    }
    match model::fetch_blocker(m.keys, &m.updates) {
        Some(why) if !m.wizard.has_manager() => InstallWay::Blocked(why),
        Some(_) | None => InstallWay::Open,
    }
}

/// Whether an app that is offered is installed. The runtime is no app, and a retired one is no reason to hide the way to the others.
pub(crate) fn any_app(m: &Manager) -> bool {
    m.apps.iter().any(|a| !a.entry.is_runtime() && !a.entry.is_retired())
}

/// Everything the window shows.
pub(crate) struct Manager {
    /// azlin-appkit's kit: the switches, the data root, settings.json.
    pub(crate) kit: RefAny,
    /// Where the manager reads and writes.
    pub(crate) places: Places,
    /// The files of the workspace are this program's, until the window watches for other starts (`one_program`).
    pub(crate) holder: Option<one_program::Holder>,
    /// The config's `updates` section as last read: the policy every job works with.
    pub(crate) updates: UpdatesSection,
    /// The update root key(s) this build was made with (`anchors::UPDATE_ROOT_KEYS`; a test
    /// puts its own): what the screens claim and every job proves with. Empty: updates are not
    /// available in this build.
    pub(crate) keys: &'static [&'static str],
    /// The machine's rollout cohort (kept in the config).
    pub(crate) cohort: u8,
    /// The installed apps are the invented ones of a scene: Update finishes at once, nothing is fetched.
    pub(crate) sample_apps: bool,
    /// The list of updates shows what is up to date, too.
    pub(crate) current_open: bool,
    /// The apps that were updated since the last check, and how: their cards stay in sight.
    pub(crate) just_updated: std::collections::BTreeMap<&'static str, Result<(), String>>,
    pub(crate) wizard: wizard::Wizard,
    /// The installed apps: the table's rows.
    pub(crate) apps: Vec<Installed>,
    /// A job runs (not the request poll): the buttons wait for it.
    pub(crate) busy: bool,
    /// The poll of the apps' requests runs (it never holds the buttons).
    pub(crate) polling: bool,
    /// The last thing to tell the user, under the table (empty: nothing).
    pub(crate) notice: String,
    /// Why the update source last typed was not kept (not a web address), shown under its
    /// field on the settings screen and the wizard's Updates page; empty: nothing to say.
    pub(crate) source_problem: String,
    /// What the first page's two fields hold as kept: the storage server and the team drive ID
    /// (both `None`: skipped).
    pub(crate) storage: model::StorageAnswer,
    /// Why the storage server or the team drive ID last typed was not taken (a key), shown under the fields.
    pub(crate) storage_wrong: Option<&'static str>,
    /// How the last answer that was taken stands.
    pub(crate) storage_save: storage::Save,
    pub(crate) about_open: bool,
    /// The question before the window closes while work runs.
    pub(crate) closing: ws_close::Closing,
    /// An app is updated, taken back or removed now.
    pub(crate) changing: bool,
    /// One of them could not be.
    pub(crate) apps_failed: bool,
    /// The app the "Uninstall ...?" question is about (open while `Some`).
    pub(crate) confirm_uninstall: Option<&'static model::AppEntry>,
    /// The running job checks: the rows say "Checking".
    pub(crate) checking: bool,
    /// When every app was last checked (the periodic check waits [`CHECK_EVERY_SECS`]).
    pub(crate) last_check_unix: u64,
    /// The workspace: its servers, domains and mailboxes, and what its window shows.
    pub(crate) ws: ws::Ws,
}

impl Manager {
    /// What a job works with: the places, the policy as read now, the cohort.
    pub(crate) fn fetching(&self) -> Fetching {
        Fetching {
            places: self.places.clone(),
            updates: self.updates.clone(),
            keys: self.keys,
            floors: azul_appkit::anchors::RELEASE_FLOORS,
            cohort: self.cohort,
        }
    }

    /// Reads the installed apps again (their registrations, their owners) on the worker.
    pub(crate) fn load_apps(&mut self, info: &mut CallbackInfo, app: &RefAny) {
        jobs::spawn(info, app, Job::Load, self.fetching());
    }

    /// A first run on the config `config` with the policy `updates`, nothing installed: what
    /// the tests of the screens build them from.
    #[cfg(test)]
    pub(crate) fn for_test(config: PathBuf, updates: UpdatesSection) -> Manager {
        let places = places_for(config, &updates);
        let azlin_dir = places.azlin_dir.clone();
        Manager {
            kit: RefAny::new(0u8),
            wizard: wizard::Wizard::new(places.install_dir.to_string_lossy().into_owned(), None),
            places,
            updates,
            keys: &[],
            cohort: 1,
            sample_apps: false,
            current_open: false,
            just_updated: std::collections::BTreeMap::new(),
            apps: Vec::new(),
            busy: false,
            polling: false,
            notice: String::new(),
            source_problem: String::new(),
            storage: model::StorageAnswer::default(),
            storage_wrong: None,
            storage_save: storage::Save::default(),
            about_open: false,
            confirm_uninstall: None,
            closing: ws_close::Closing::default(),
            changing: false,
            apps_failed: false,
            checking: false,
            last_check_unix: 0,
            holder: None,
            ws: ws::Ws::open(azlin_dir, ws::Services::sample()),
        }
    }
}

/// Whether `dom` or a box inside it has the id `id`, or a list of commands in it has the command `id` (a button that is in a menu now).
pub(crate) fn has_id(dom: &Dom, id: &str) -> bool {
    let offer = format!("{}{id}", azul_appkit::commands::OFFERS);
    dom.root.has_id(AzString::from(id)) || dom.root.has_class(offer.as_str()) || dom.children.as_slice().iter().any(|c| has_id(c, id))
}

/// The file of the settings all apps of Azlin share.
fn shared_config() -> PathBuf {
    let home = FilePath::get_home_dir().into_option().map(|p| PathBuf::from(p.inner.as_str()));
    azlin_config::config_path(std::env::var(azlin_config::CONFIG_VAR).ok().as_deref(), home.as_deref()).unwrap_or_else(|| PathBuf::from(azlin_config::CONFIG_DIR).join(azlin_config::CONFIG_FILE))
}

/// `AzWorkspace mail-check` and `mail-update`: the words are put together, the work is done, and each line goes to stdout.
fn mail_command(argv: &[String]) -> ws_mail_cli::End {
    let asked = match ws_mail_cli::parse(argv) {
        Ok(asked) => asked,
        Err(why) => {
            eprintln!("{why}\n{}", usage::usage(&SPEC));
            return ws_mail_cli::End::Usage;
        }
    };
    let mut config = AppConfig::create();
    let _words = l10n::register(&mut config);
    let places = places_for(shared_config(), &UpdatesSection::default());
    let (ssh, reach) = (azworkspace_core::ssh::OpenSsh::default(), azworkspace_core::stalwart_ssh::TcpReach::default());
    let azlin = azul_storage_azul::azul_transport::AzulTransport::azlin("AzWorkspace");
    let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
    let dir = &places.azlin_dir;
    let kept = azworkspace_core::stalwart_approved::Approved::default().with_list(ws_mail_release::load(dir, now));
    let list = ws_mail_release::fetch(&azlin, dir, kept.serial, now);
    let approved = kept.with_list(list);
    let with = ws_mail_cli::With { ssh: &ssh, reach: &reach, names: &azworkspace_core::mail_names::SystemNames, approved: &approved, home: &places.home };
    ws_mail_cli::run(&asked, &with, &mut |line| println!("{line}"))
}

/// The places of the config `config`: its folder is the Azlin folder; the shortcuts' folders
/// from the environment.
fn places_for(config: PathBuf, updates: &UpdatesSection) -> Places {
    let home = FilePath::get_home_dir()
        .into_option()
        .map_or_else(|| PathBuf::from("."), |p| PathBuf::from(p.inner.as_str()));
    let azlin_dir = config
        .parent()
        .map_or_else(|| home.join(azlin_config::CONFIG_DIR), PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".local").join("share"), PathBuf::from);
    let start_menu = std::env::var_os("APPDATA")
        .map_or_else(|| home.join("AppData").join("Roaming"), PathBuf::from)
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs");
    Places {
        install_dir: update::install_dir(&azlin_dir, updates),
        azlin_dir,
        config,
        home,
        data_home,
        start_menu,
        os: Os::current(),
    }
}

// ==== The window ====

/// The question before an app is removed, and the About box: the modals of the window.
fn modals(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let uninstall = MessageBox::create(
        MessageBoxKind::Question,
        AzString::from(t_args(
            "azworkspace-uninstall-title",
            &[("app", Arg::from(m.confirm_uninstall.map_or("", |e| e.name)))],
        )),
        AzString::from(t("azworkspace-uninstall-text")),
    )
    .with_buttons(
        azul_appkit::l10n::labels(&["azworkspace-uninstall", "azworkspace-button-cancel"]),
        1,
    )
    .with_on_event(app.clone(), on_confirm_uninstall)
    .dom();
    vec![
        Modal::create(uninstall)
            .with_title(AzString::from(t("azworkspace-title")))
            .with_open(m.confirm_uninstall.is_some())
            .with_on_close(app.clone(), on_modal_close)
            .dom(),
        about(m, app),
    ]
}

/// The About box (F1), the one modal that lies over the page that signs in too.
fn about(m: &Manager, app: &RefAny) -> Dom {
    let about = AboutDialog::create(
        AzString::from(ABOUT.name),
        AzString::from(format!("{} {}", t("azworkspace-version"), ABOUT.version)),
    )
    .with_icon(AzString::from("install_desktop"))
    .with_description(AzString::from(t("azworkspace-about-summary")))
    .with_copyright(AzString::from("Copyright 2026 the azul contributors"))
    .with_credit(AzString::from("azul"), AzString::from("MIT"))
    .with_on_event(app.clone(), on_about)
    .dom();
    Modal::create(about)
        .with_title(AzString::from(t("azworkspace-about-title")))
        .with_open(m.about_open)
        .with_on_close(app.clone(), on_modal_close)
        .dom()
}

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window.
    let _mode = info.get_mode();
    let app = data.clone();
    // What the engine says this window is, asked once per layout and kept for the handlers.
    if let Some(mut guard) = data.downcast_mut::<Manager>() {
        let phone = guard.ws.form.resolved() == FormFactor::Phone;
        guard.ws.set_phone(phone);
        guard.ws.width = info.get_window_width();
        // the picture of the login screen is decoded once, when the screen is first shown, and given back behind it (7 MB)
        if guard.ws.login.shown() {
            // a question of the person who left is answered by nobody else
            guard.confirm_uninstall = None;
        }
        if guard.ws.login.shown() || guard.ws.is_stranger() {
            if !guard.ws.login_art_tried {
                guard.ws.login_art_tried = true;
                guard.ws.login_art = ws_login_art::decode(ws_login_art::of(guard.ws.login.month));
            }
        } else if guard.ws.login_art_tried {
            guard.ws.login_art_tried = false;
            guard.ws.login_art = None;
        }
    }
    let Some(guard) = data.downcast_ref::<Manager>() else {
        return Dom::create_body();
    };
    let m = &*guard;
    let away = ws_suspend::MOST_AWAY.as_secs();
    if shows(m) == Shows::Login {
        // here too: what a recovery code was typed for ends when the person went, and an account to remove is not shown any more
        // and the answer to a question of the system that was open then: without it the next question would wait for this one for ever
        let root = ws_frame::login_window(m, &app, &info)
            .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app.clone(), on_key)
            .with_callback(EventFilter::Window(WindowEventFilter::BiometricResult), app.clone(), ws_person::on_answer);
        return locks_after(root, away, &app);
    }
    let root = ws_frame::window(m, &app, &info)
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app.clone(), on_key)
        .with_callback(EventFilter::Window(WindowEventFilter::DroppedFile), app.clone(), ws_host_openfile::on_dropped)
        .with_callback(EventFilter::Window(WindowEventFilter::BiometricResult), app.clone(), ws_person::on_answer);
    locks_after(root, away, &app)
}

/// `root`, and the window locks when the person was not at it for more than `seconds`. A secret he copied does not outlast the window.
fn locks_after(root: Dom, seconds: u64, app: &RefAny) -> Dom {
    let root = root.with_callback(EventFilter::Window(WindowEventFilter::CloseRequested), app.clone(), on_close_requested);
    let root = azul_appkit::suspend::after(root, seconds, app.clone(), on_suspended);
    azul_appkit::away::after(root, seconds, app.clone(), on_away)
}

// ==== Callbacks ====

/// One step of a job, from the worker.
pub(crate) extern "C" fn on_progress(
    mut data: RefAny,
    mut msg: RefAny,
    mut info: CallbackInfo,
) -> Update {
    let data_ref = data.clone();
    let Some(progress) = msg.downcast_ref::<Progress>().map(|p| Progress::clone(&p).said()) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let m = &mut *guard;
    match progress {
        Progress::Started { key } => {
            if wizard::installs(&m.wizard) {
                wizard::started(&mut m.wizard, &key);
            } else {
                apps::started(m, &key);
            }
        }
        Progress::Installed {
            key,
            result,
            problems,
        } => {
            let version = result.map(|r| r.version);
            wizard::installed(&mut m.wizard, &key, &version);
            m.wizard.progress.log.extend(problems);
        }
        Progress::Loaded { apps } => {
            for a in &apps {
                println!("{}", model::row_line(a));
            }
            m.apps = apps;
            m.ws.updates_ready = apps::updatable_count(m);
        }
        Progress::Requested { key, result } => {
            match &result {
                Ok(r) => println!("AZWORKSPACE_REQUESTED {key} {}", r.version),
                Err(why) => println!("AZWORKSPACE_REQUESTED {key} error: {why}"),
            }
            apps::updated(m, &key, result);
            m.ws.updates_ready = apps::updatable_count(m);
        }
        Progress::Checked { key, status } => {
            apps::checked(m, &key, status);
            m.ws.updates_ready = apps::updatable_count(m);
        }
        Progress::Configured { result } => settings::configured(m, result),
        Progress::StorageSaved { result } => storage::saved(m, result),
        Progress::Updated { key, result } => {
            m.apps_failed |= result.is_err();
            apps::updated(m, &key, result);
            m.ws.updates_ready = apps::updatable_count(m);
        }
        Progress::Reverted { key, result } => {
            m.apps_failed |= result.is_err();
            apps::reverted(m, &key, result);
            m.ws.updates_ready = apps::updatable_count(m);
        }
        Progress::Uninstalled { key, result } => {
            m.apps_failed |= result.is_err();
            apps::uninstalled(m, &key, result);
            m.ws.updates_ready = apps::updatable_count(m);
        }
        Progress::RanManager { command, result } => wizard::ran_manager(&mut m.wizard, &command, &result),
        Progress::Finished { kind } => match job_finished(m, kind) {
            After::Nothing => return Update::DoNothing,
            After::Redraw => {}
            After::Load => m.load_apps(&mut info, &data_ref),
        },
    }
    Update::RefreshDom
}

/// What the window does after a job ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum After {
    Nothing,
    Redraw,
    /// The installed apps are read again: the Overview's card goes and Updates lists the new apps. That job runs beside the
    /// others, so no button waits for it.
    Load,
}

/// A job of this kind ended. Work gives the buttons back that waited for it; the others held none.
fn job_finished(m: &mut Manager, kind: JobKind) -> After {
    match kind {
        JobKind::Requests => {
            m.polling = false;
            return After::Nothing;
        }
        JobKind::Background => return After::Nothing,
        JobKind::Work => {}
    }
    m.busy = false;
    m.changing = false;
    let installed = wizard::installs(&m.wizard);
    if installed {
        wizard::finished(&mut m.wizard);
        if m.ws.flows.shown() != Some(ws_flow::Flow::Apps) {
            let (done, failed) = (m.wizard.progress.done, m.wizard.progress.failed);
            m.ws.notice = Some(azworkspace_core::words::Words::new("azworkspace-install-ended").arg("count", done.saturating_sub(failed)).arg("failed", failed));
        }
    }
    if m.checking {
        apps::check_finished(m);
    }
    if installed { After::Load } else { After::Redraw }
}

/// Every few seconds: the apps' "Update now" requests; with auto-update on for any app, every
/// app is checked (and what is found staged) once the last check is old enough.
extern "C" fn on_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<Manager>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let m = &mut *guard;
    if ws_close::due(m) {
        info.callback_info.close_window();
        return TimerCallbackReturn::terminate_unchanged();
    }
    if !m.polling {
        m.polling = true;
        let fetching = m.fetching();
        jobs::spawn(&mut info.callback_info, &app, Job::Requests, fetching);
    }
    // with auto-update on for any app every app is checked once the last check is old enough, whatever page is open
    let due = update::unix_now().saturating_sub(m.last_check_unix) >= CHECK_EVERY_SECS;
    let wanted = m.apps.iter().any(|a| a.autoupdate && a.is_managed());
    let checks = due && wanted && !m.busy;
    if checks {
        apps::check_all(m, &mut info.callback_info, &app);
    }
    drop(guard);
    // The names page looks again every half minute while it is open: the lines the user adds at the provider turn
    // green by themselves.
    let after = ws_actions::on_tick(&mut data, &mut info);
    let opened = match ws_waiting::go_on(&mut data, &mut info.callback_info, ws_waiting::When::Later) {
        Update::DoNothing => false,
        Update::RefreshDom | Update::RefreshDomAllWindows => true,
    };
    if checks || opened {
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    after
}

extern "C" fn on_confirm_uninstall(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: StandardDialogEvent,
) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let yes = matches!((event.kind, event.index), (StandardDialogEventKind::Button, 0));
    apps::uninstall_answered(&mut m, &mut info, &app, yes);
    Update::RefreshDom
}

extern "C" fn on_about(
    mut data: RefAny,
    _info: CallbackInfo,
    _event: StandardDialogEvent,
) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.about_open = false;
    Update::RefreshDom
}

extern "C" fn on_modal_close(mut data: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    m.about_open = false;
    m.confirm_uninstall = None;
    Update::RefreshDom
}

/// The app was suspended for more than [`ws_suspend::MOST_AWAY`]: the screen is locked or dark, the computer sleeps, a phone shows
/// another app. It runs behind the lock screen when it can and once more when the app is back; [`ws_suspend`] looks at the clocks
/// besides, for a system that tells of nothing.
extern "C" fn on_suspended(data: RefAny, info: CallbackInfo) -> Update {
    person_left(data, info, ws_lock::Why::Suspended)
}

/// The window is about to close, by the person or by itself: the timer that takes a copied secret off the clipboard would go with it.
extern "C" fn on_close_requested(_data: RefAny, mut info: CallbackInfo) -> Update {
    azul_appkit::secret_clipboard::forget_copied(&mut info);
    Update::DoNothing
}

/// Another program has been in front for so long, or the window was hidden or minimized.
extern "C" fn on_away(data: RefAny, info: CallbackInfo) -> Update {
    person_left(data, info, ws_lock::Why::Away)
}

/// The window locks: whoever was signed in signs in again.
fn person_left(mut data: RefAny, mut info: CallbackInfo, why: ws_lock::Why) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    if !m.ws.person_left(why) {
        return Update::DoNothing;
    }
    let (save, limits) = (ws_team::save_untold(&mut m.ws), m.ws.limits.clone());
    drop(m);
    if let Some(job) = save {
        ws_jobs::spawn(&mut info, &app, job, limits);
    }
    Update::RefreshDom
}

/// F1 opens the About box; Escape closes it (or a sheet, or a question), else it is Cancel of the flow that is shown.
extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let m = &mut *guard;
    // the login is the gate: only the About box answers a key (F5 would check, Escape would change the screen)
    if shows(m) == Shows::Login {
        match key {
            Some(VirtualKeyCode::F1) if !m.about_open => m.about_open = true,
            Some(VirtualKeyCode::Escape) if m.about_open => m.about_open = false,
            Some(VirtualKeyCode::Escape) if m.ws.login.is_busy() || m.ws.accounts_ui.removes() => {
                drop(guard);
                info.prevent_default();
                return ws_actions::run(&mut data, &mut info, ws_actions::Act::Login(ws_login::LoginAct::Cancel));
            }
            // the button that leads: a second press while it works is not taken
            Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) if !m.about_open && info.get_focused_node().into_option().is_none() => {
                let act = match m.ws.login.leads() {
                    ws_login::Doing::Create => ws_login::LoginAct::Create,
                    ws_login::Doing::LogIn => ws_login::LoginAct::LogIn,
                };
                drop(guard);
                info.prevent_default();
                return ws_actions::run(&mut data, &mut info, ws_actions::Act::Login(act));
            }
            _ => return Update::DoNothing,
        }
        info.prevent_default();
        return Update::RefreshDom;
    }
    // the question who somebody is lies over everything of the workspace
    if key == Some(VirtualKeyCode::Escape) && m.ws.password_field().is_some() {
        m.ws.close_password();
        info.prevent_default();
        return Update::RefreshDom;
    }
    // Enter and Escape are the main button and Cancel of a flow that is shown
    let has_focus = info.get_focused_node().into_option().is_some();
    let nothing_over = !m.about_open && m.confirm_uninstall.is_none();
    let button = key.filter(|_| nothing_over).and_then(|key| ws_flow::button_of(&m.ws, key, info.is_system_back(), has_focus));
    if let Some(button) = button {
        let leaves = info.is_system_back() && ws_flow::press_of(m, &app, button).is_none();
        if leaves {
            m.ws.flows.hide();
        }
        drop(guard);
        info.prevent_default();
        return if leaves { Update::RefreshDom } else { ws_flow::press(&mut data, &mut info, button) };
    }
    match key {
        // the settings, as in every Azlin app
        Some(VirtualKeyCode::Comma) if info.get_key_modifiers().primary_down() && nothing_over => {
            drop(guard);
            info.prevent_default();
            return ws_actions::run(&mut data, &mut info, ws_actions::Act::Open(ws_nav::Section::Settings));
        }
        Some(VirtualKeyCode::F1) if !m.about_open => m.about_open = true,
        Some(VirtualKeyCode::Escape) if m.about_open || m.confirm_uninstall.is_some() => {
            m.about_open = false;
            m.confirm_uninstall = None;
        }
        Some(VirtualKeyCode::Escape) if m.ws.sheet != ws::Sheet::None => m.ws.close_sheet(),
        // the system's BACK arrives as an Escape
        Some(VirtualKeyCode::Escape) if info.is_system_back() && m.ws.step_back() => {}
        Some(VirtualKeyCode::F5) if m.ws.view() == ws_nav::View::Fleet && m.ws.flows.shown().is_none() => {
            drop(guard);
            return ws_actions::run(&mut data, &mut info, ws_actions::Act::Fleet(ws_fleet::FleetAct::Look));
        }
        Some(VirtualKeyCode::F5) if m.ws.section == ws_nav::Section::Updates && m.ws.flows.shown().is_none() => apps::check_all(m, &mut info, &app),
        Some(VirtualKeyCode::F5) => {
            drop(guard);
            return ws_actions::run(&mut data, &mut info, ws_actions::Act::CheckNow);
        }
        _ => return Update::DoNothing,
    }
    info.prevent_default();
    Update::RefreshDom
}

/// The window exists: the `--shot` timer, the request poll.
extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let kit_ref = m.kit.clone();
    let place = place_name(&m);
    let holder = m.holder.take();
    m.ws.can_share = azul_appkit::handover::can_share(&info);
    drop(m);
    kit::on_window_created(&kit_ref, &mut info);
    info.set_open_handler(app.clone(), on_open);
    at_login::offer(&kit_ref, &mut info, LOGIN_ITEM);
    if let Some(holder) = holder {
        one_program::watch_wishes(holder, &mut info, app.clone(), on_wish);
    }
    let timer = Timer::create(app, on_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(POLL_MS)));
    info.add_timer(TimerId::unique(), timer);
    println!("AZWORKSPACE_SCREEN {place}");
    ws_waiting::go_on(&mut data, &mut info, ws_waiting::When::Asked)
}

// ==== Entry ====

/// The Android entry: the loaded library's constructor starts the app (the other phone apps do the same). An iPhone
/// starts the binary, whose `main` calls [`start`].
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}

pub fn start() {
    let argv: Vec<String> = match std::env::args_os().skip(1).map(std::ffi::OsString::into_string).collect() {
        Ok(argv) => argv,
        Err(word) => {
            eprintln!("{}: not UTF-8", word.to_string_lossy());
            std::process::exit(2);
        }
    };
    // `AzWorkspace ci-secrets`: the azci of this computer asks for the secrets of a job, without a window.
    if argv.first().is_some_and(|a| a == azci::keeper::VERB) {
        std::process::exit(ws_secrets::answer_azci());
    }
    // `-h` and `--help` print the usage on stdout and end with the code 0, wherever they stand.
    let mail = argv.first().is_some_and(|word| ws_mail_cli::is_ours(word));
    if azlin_start_mode::asks_for_help(&argv) {
        azlin_start_mode::print_help(&usage::usage(&SPEC));
        std::process::exit(azlin_start_mode::EXIT_HELP);
    }
    if mail {
        std::process::exit(mail_command(&argv).code());
    }
    let (wish, rest) = match model::split_switches(argv) {
        Ok(split) => split,
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(2);
        }
    };
    let args = match AppArgs::parse(&SPEC, rest) {
        Ok(a) => a,
        Err(why) => {
            // A switch nobody knows or a missing value: what was wrong, on stderr, with the usage under it.
            eprintln!("{why}");
            std::process::exit(2);
        }
    };
    let kit_ref = kit::create_kit(SPEC, ABOUT, &SHORTCUTS, &[], args.clone());
    let mut config = kit::app_config(&kit_ref);
    let _words = l10n::register(&mut config);
    ws_e2e::register_ops(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));

    // The manager works on the shared config even where the kit reads none (a --shot run):
    // it is where the apps and their policy are.
    let config_path = shared_config();
    let (shared, problem) = AzlinConfig::load(&config_path);
    if let Some(problem) = problem {
        eprintln!("[workspace] {}: {problem}", config_path.display());
    }
    let storage = model::read_storage(&shared);
    let mut updates = shared.updates;
    let places = places_for(config_path, &updates);
    let wish = match (wish, &args.screen) {
        (Wish::Window, Some(name)) => Wish::Screen(name.clone()),
        (wish, _) => wish,
    };
    // A sample and a picture write nothing of the workspace: they run beside an open window.
    let holder = if args.sample || args.shot.is_some() {
        None
    } else {
        one_program::hold_or_hand_over("AzWorkspace", &places.azlin_dir, "workspace", &wish.text())
    };
    let (cohort, problem) = update::machine_cohort(&AzulEngine::default(), &places.config, &updates);
    if let Some(problem) = problem {
        eprintln!("[workspace] {problem}");
    }
    updates.cohort = Some(cohort);
    // The apps find the manager by its registration (their "Update now" starts it).
    if let Ok(binary) = std::env::current_exe() {
        let registered = update::register(
            &places.app(update::MANAGER_KEY),
            &update::Starting {
                name: SPEC.name,
                key: update::MANAGER_KEY,
                version: ABOUT.version,
                binary: &binary,
                now_unix: update::unix_now(),
            },
        );
        if let Err(e) = registered {
            eprintln!("[workspace] {e}");
        }
    }
    let apps = model::installed(&AzulEngine::default(), &places, &updates);
    // The screenshots of the website: `--sample --screen apps` shows invented installed apps in
    // the table, so a picture does not depend on the machine it is taken on.
    let sample_apps = args.sample && matches!(&wish, Wish::Screen(name) if name == "apps" || name == "updates");
    let apps = if sample_apps {
        model::sample_installed(update::unix_now())
    } else {
        apps
    };
    // The workspace: read now, before a window exists. Its file is in the Azlin folder.
    let sample = args.sample;
    // `--sample`: the invented workspace of the core crate, in a folder of its own, nothing real asked.
    let mut ws = if sample {
        let mut workspace = azworkspace_core::admin_model::sample();
        ws_sample_de::say(&azul_appkit::l10n::locale(), &mut workspace);
        ws::Ws::with(
            ws_e2e::scratch(),
            workspace,
            azworkspace_core::limits::Limits::default(),
            ws::Services::sample(),
            None,
        )
    } else {
        ws::Ws::open(places.azlin_dir.clone(), ws::Services::real())
    };
    ws.form = azul_appkit::form::form_from_env("AZWORKSPACE_FORM");
    let package_manager = model::detect_package_manager(
        &std::env::var("PATH").unwrap_or_default(),
        places.os,
    );
    let state = Manager {
        kit: kit_ref.clone(),
        wizard: wizard::Wizard::new(places.install_dir.to_string_lossy().into_owned(), package_manager),
        places,
        updates,
        keys: azul_appkit::anchors::UPDATE_ROOT_KEYS,
        cohort,
        sample_apps,
        current_open: false,
        just_updated: std::collections::BTreeMap::new(),
        apps,
        busy: false,
        polling: false,
        notice: String::new(),
        source_problem: String::new(),
        storage,
        storage_wrong: None,
        storage_save: storage::Save::default(),
        about_open: false,
        closing: ws_close::Closing::default(),
        changing: false,
        apps_failed: false,
        confirm_uninstall: None,
        checking: false,
        // An app's "Update now" first: the periodic check waits its turn.
        last_check_unix: if matches!(wish, Wish::Update(_)) { update::unix_now() } else { 0 },
        holder,
        ws,
    };
    let mut state = state;
    take_wish(&mut state, wish);
    let (size, min) = if state.ws.form == FormFactor::Phone {
        ((412.0, 915.0), (320.0, 480.0))
    } else {
        ((1180.0, 760.0), (720.0, 480.0))
    };
    let mut window = azul_appkit::shell::for_the_phone(kit::window_options(&kit_ref, layout, size, min, on_window_created));
    window.window_state.title = AzString::from(t("azworkspace-title"));
    azlin_app_identity::this_app!().create_app(RefAny::new(state), config).run(window);
}
