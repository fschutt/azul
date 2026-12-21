//! AzWorkspace: the first-run and update manager of the Azlin apps.
//!
//! On a computer the first run (no app installed yet, or `--screen wizard`) is the install wizard
//! ([`wizard`]): it fetches each app the user picks from its update manifest, verifies the
//! signature chain and puts it under `~/.azlin/apps` with the platform's shortcuts. Later runs
//! show the installed apps. A phone installs no apps: it opens the workspace ([`choose_screen`]). The work runs on a `Thread` ([`jobs`]); what it does on disk is the
//! [`model`]'s. The window is the utility shell with azul's `Titlebar` as its title row.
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
mod wizard;
mod ws;
mod ws_actions;
mod ws_alerts;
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
mod ws_connect_real;
mod ws_connect_ui;
mod ws_deploy;
mod ws_deploy_ui;
mod ws_dns;
mod ws_domains;
mod ws_drive;
mod ws_drive_ui;
mod ws_e2e;
mod ws_e2e_drive;
mod ws_e2e_buy;
mod ws_e2e_groups;
mod ws_e2e_pages;
mod ws_e2e_mail;
mod ws_e2e_net;
mod ws_e2e_move_dns;
mod ws_e2e_runners;
mod ws_e2e_upgrade;
mod ws_e2e_vm;
mod ws_fakes;
mod ws_frame;
mod ws_group_sheets;
mod ws_groups;
mod ws_groups_file;
mod ws_groups_ui;
mod ws_guide;
mod ws_graphs;
mod ws_host;
mod ws_host_connect;
mod ws_host_deploy;
mod ws_host_login;
mod ws_host_mesh;
mod ws_host_databases;
mod ws_host_networks;
mod ws_host_pages;
mod ws_host_programs;
mod ws_host_runners;
mod ws_jobs;
mod ws_keystore;
mod ws_lines;
mod ws_login;
mod ws_login_art;
mod ws_login_ui;
mod ws_look;
mod ws_mail;
mod ws_mail_fakes;
mod ws_mail_relay;
mod ws_mail_reputation;
mod ws_mail_sending;
mod ws_mail_work;
mod ws_mesh;
mod ws_mesh_ui;
mod ws_monitor;
mod ws_monitor_scenes;
mod ws_move_dns;
mod ws_move_dns_sheets;
mod ws_move_fakes;
mod ws_nav;
mod ws_databases;
mod ws_databases_ui;
mod ws_networks;
mod ws_networks_ui;
mod ws_notify;
mod ws_onboard;
mod ws_onboard_ui;
mod ws_overview;
mod ws_page_sheets;
mod ws_pages;
mod ws_pages_ui;
mod ws_people;
mod ws_picker;
mod ws_port25;
mod ws_programs;
mod ws_programs_ui;
mod ws_publish;
mod ws_publish_ui;
mod ws_runner_sheets;
mod ws_runners;
mod ws_runners_ui;
mod ws_secret_sheets;
mod ws_secrets;
mod ws_secrets_ui;
mod ws_servers;
mod ws_sshagent;
mod ws_sshagent_ui;
mod ws_sshkeys;
mod ws_sshkeys_ui;
mod ws_settings;
mod ws_sheet;
mod ws_sync;
mod ws_updates;
mod ws_upgrade;
mod ws_upgrade_fakes;
mod ws_upgrade_sheets;
mod ws_versions;
mod ws_vm_fakes;
mod ws_vm_jobs;
mod ws_vm_page;
mod ws_vm_picker;
mod ws_vm_sheets;

use std::path::PathBuf;

use azul::{
    dom::VirtualKeyCode,
    file::FilePath,
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope, UtilityShell},
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::{
        AboutDialog, FormFactor, MessageBox, MessageBoxKind, Modal, ModalState, StandardDialogEvent,
        StandardDialogEventKind, WizardLayoutSize,
    },
};
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec, LanguagePref},
    azlin_config::{self, AzlinConfig, UpdatesSection},
    l10n::{t, t_args, Arg},
    shortcuts::Shortcut,
    ui as kit,
    update::{self, AzulEngine},
};

use crate::{
    jobs::{Job, JobKind, Progress},
    model::{Fetching, Installed, Os, Places},
};

/// The names `--screen` takes: `auto` (the workspace once it has been started, else the wizard
/// until an app is installed, then the apps), the workspace, the wizard, the installed apps, the
/// update settings.
pub const SCREENS: [&str; 5] = ["auto", "workspace", "wizard", "apps", "settings"];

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
pub const SHORTCUTS: [Shortcut; 3] = [
    Shortcut::new("azworkspace-shortcuts", "F1", "azworkspace-shortcut-about"),
    Shortcut::new("azworkspace-shortcuts", "F5", "azworkspace-shortcut-check"),
    Shortcut::new("azworkspace-shortcuts", "Escape", "azworkspace-shortcut-escape"),
];

/// How often the apps' "Update now" requests are looked for.
const POLL_MS: u64 = 3_000;
/// How long the periodic check waits after the last one, with auto-update on.
const CHECK_EVERY_SECS: u64 = 6 * 3600;

/// What the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Screen {
    /// The workspace: the first setup, then the sections of the frame.
    Workspace,
    Wizard,
    Apps,
    Settings,
}

impl Screen {
    /// The name scripts know the screen by.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Screen::Workspace => "workspace",
            Screen::Wizard => "wizard",
            Screen::Apps => "apps",
            Screen::Settings => "settings",
        }
    }
}

/// The screen a start opens.
///
/// `--screen` wins. A phone opens the workspace: it has no folder to install apps into and no table of
/// installed apps, so the install wizard and the apps screen are not for it, and the first setup of the
/// workspace is its first run. A computer opens the workspace once it was started before, the apps
/// when some are installed (or an app asked for its update), and the install wizard on a first run.
pub(crate) fn choose_screen(name: Option<&str>, started_before: bool, any_app: bool, applying: bool, on_phone: bool) -> Screen {
    match name {
        Some("workspace") => Screen::Workspace,
        Some("wizard") => Screen::Wizard,
        Some("apps") => Screen::Apps,
        Some("settings") => Screen::Settings,
        _ if on_phone || started_before => Screen::Workspace,
        _ if any_app || applying => Screen::Apps,
        _ => Screen::Wizard,
    }
}

/// What the window shows: the login first, whatever screen was chosen, while the login is asked for and nobody
/// signed in; then the chosen screen. This is the one gate of the window: no screen checks the login itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shows {
    Login,
    Screen(Screen),
}

/// What `m` shows now.
pub(crate) fn shows(m: &Manager) -> Shows {
    if m.ws.login.shown() {
        Shows::Login
    } else {
        Shows::Screen(m.screen)
    }
}

/// Everything the window shows.
pub(crate) struct Manager {
    /// azlin-appkit's kit: the switches, the data root, settings.json.
    pub(crate) kit: RefAny,
    /// Where the manager reads and writes.
    pub(crate) places: Places,
    /// The config's `updates` section as last read: the policy every job works with.
    pub(crate) updates: UpdatesSection,
    /// The update root key(s) this build was made with (`anchors::UPDATE_ROOT_KEYS`; a test
    /// puts its own): what the screens claim and every job proves with. Empty: updates are not
    /// available in this build.
    pub(crate) keys: &'static [&'static str],
    /// The machine's rollout cohort (kept in the config).
    pub(crate) cohort: u8,
    pub(crate) screen: Screen,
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
    /// Why the storage server or the team drive ID last typed was not kept, shown under the
    /// fields; empty: nothing to say.
    pub(crate) storage_problem: String,
    pub(crate) about_open: bool,
    /// The wizard's "Exit Setup?" question is open.
    pub(crate) confirm_cancel: bool,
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
            screen: Screen::Wizard,
            apps: Vec::new(),
            busy: false,
            polling: false,
            notice: String::new(),
            source_problem: String::new(),
            storage: model::StorageAnswer::default(),
            storage_problem: String::new(),
            about_open: false,
            confirm_cancel: false,
            confirm_uninstall: None,
            checking: false,
            last_check_unix: 0,
            ws: ws::Ws::open(azlin_dir, ws::Services::sample()),
        }
    }
}

/// Whether `dom` or a box inside it has the id `id` (the tests of the screens).
#[cfg(test)]
pub(crate) fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.has_id(AzString::from(id)) || dom.children.as_slice().iter().any(|c| has_id(c, id))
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

/// The About box and the wizard's exit question: modals the window always carries.
fn modals(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let question = MessageBox::create(
        MessageBoxKind::Question,
        AzString::from(t("azworkspace-exit-title")),
        AzString::from(t("azworkspace-exit-text")),
    )
    .with_buttons(
        azul_appkit::l10n::labels(&["azworkspace-yes", "azworkspace-no"]),
        1,
    )
    .with_on_event(app.clone(), on_confirm)
    .dom();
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
    vec![
        Modal::create(question)
            .with_title(AzString::from(t("azworkspace-wizard-title")))
            .with_open(m.confirm_cancel)
            .with_on_close(app.clone(), on_modal_close)
            .dom(),
        Modal::create(uninstall)
            .with_title(AzString::from(t("azworkspace-title")))
            .with_open(m.confirm_uninstall.is_some())
            .with_on_close(app.clone(), on_modal_close)
            .dom(),
        Modal::create(about)
            .with_title(AzString::from(t("azworkspace-about-title")))
            .with_open(m.about_open)
            .with_on_close(app.clone(), on_modal_close)
            .dom(),
    ]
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
        // the art of the login screen is decoded once, when the screen is first shown
        if guard.ws.login.shown() && !guard.ws.login_art_tried {
            guard.ws.login_art_tried = true;
            let (month, day) = guard.ws.login.day;
            guard.ws.login_art = ws_login_art::decode(ws_login_art::of(month, day));
        }
    }
    let Some(guard) = data.downcast_ref::<Manager>() else {
        return Dom::create_body();
    };
    let m = &*guard;
    let screen = match shows(m) {
        Shows::Login => {
            return ws_frame::login_window(m, &app, &info).with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app, on_key);
        }
        Shows::Screen(screen) => screen,
    };
    if screen == Screen::Workspace {
        return ws_frame::window(m, &app, &info).with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app,
            on_key,
        );
    }
    let (title, content) = match screen {
        Screen::Workspace => (t("azworkspace-title"), Dom::create_div()),
        Screen::Wizard => (t("azworkspace-wizard-title"), wizard::wizard(m, &app)),
        Screen::Apps => (t("azworkspace-title"), apps::screen(m, &app)),
        Screen::Settings => (t("azworkspace-settings"), settings::screen(m, &app)),
    };
    let shell = UtilityShell::create(content)
        .with_title_row(kit::title_row(&title))
        .with_label(AzString::from(title.as_str()))
        .dom();
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(shell);
    for modal in modals(m, &app) {
        column.add_child(modal);
    }
    ShellThemeScope::create(column)
        .with_accent(ShellThemeAccent::Blue)
        .body()
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app,
            on_key,
        )
}

// ==== Callbacks ====

/// One step of a job, from the worker.
pub(crate) extern "C" fn on_progress(
    mut data: RefAny,
    mut msg: RefAny,
    _info: CallbackInfo,
) -> Update {
    let Some(progress) = msg.downcast_ref::<Progress>().map(|p| Progress::clone(&p)) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let m = &mut *guard;
    match progress {
        Progress::Started { key } => {
            if m.screen == Screen::Wizard {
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
        }
        Progress::Requested { key, result } => {
            match &result {
                Ok(r) => println!("AZWORKSPACE_REQUESTED {key} {}", r.version),
                Err(why) => println!("AZWORKSPACE_REQUESTED {key} error: {why}"),
            }
            apps::updated(m, &key, result);
        }
        Progress::Checked { key, status } => apps::checked(m, &key, status),
        Progress::Configured { result } => settings::configured(m, result),
        Progress::StorageSaved { result } => storage::saved(m, result),
        Progress::Updated { key, result } => apps::updated(m, &key, result),
        Progress::Reverted { key, result } => apps::reverted(m, &key, result),
        Progress::Uninstalled { key, result } => apps::uninstalled(m, &key, result),
        Progress::RanManager { command, result } => wizard::ran_manager(&mut m.wizard, &command, &result),
        Progress::Finished { kind } => {
            match kind {
                JobKind::Requests => {
                    m.polling = false;
                    return Update::DoNothing;
                }
                JobKind::Background => return Update::DoNothing,
                JobKind::Work => {}
            }
            m.busy = false;
            if m.screen == Screen::Wizard && m.wizard.step == model::Step::Installing {
                wizard::finished(&mut m.wizard);
            }
            if m.checking {
                apps::check_finished(m);
            }
        }
    }
    Update::RefreshDom
}

/// Every few seconds: the apps' "Update now" requests; with auto-update on for any app, every
/// app is checked (and what is found staged) once the last check is old enough.
extern "C" fn on_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<Manager>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let m = &mut *guard;
    if !m.polling {
        m.polling = true;
        let fetching = m.fetching();
        jobs::spawn(&mut info.callback_info, &app, Job::Requests, fetching);
    }
    if m.screen == Screen::Workspace {
        // The names page looks again every half minute while it is open: the lines the user
        // adds at the provider turn green by themselves.
        drop(guard);
        return ws_actions::on_tick(&mut data, &mut info);
    }
    let due = update::unix_now().saturating_sub(m.last_check_unix) >= CHECK_EVERY_SECS;
    let wanted = m.apps.iter().any(|a| a.autoupdate && a.is_managed());
    if m.screen == Screen::Apps && due && wanted && !m.busy {
        apps::check_all(m, &mut info.callback_info, &app);
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    TimerCallbackReturn::continue_unchanged()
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

extern "C" fn on_confirm(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: StandardDialogEvent,
) -> Update {
    let Some(mut m) = data.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    match (event.kind, event.index) {
        (StandardDialogEventKind::Button, 0) => {
            println!("AZWORKSPACE_CANCELLED");
            info.close_window();
            Update::DoNothing
        }
        _ => {
            m.confirm_cancel = false;
            Update::RefreshDom
        }
    }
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
    m.confirm_cancel = false;
    m.confirm_uninstall = None;
    Update::RefreshDom
}

/// F1 opens the About box; Escape closes it (or the exit question), else asks to exit the
/// wizard - an installer's Cancel.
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
            _ => return Update::DoNothing,
        }
        info.prevent_default();
        return Update::RefreshDom;
    }
    if m.screen == Screen::Workspace {
        match key {
            Some(VirtualKeyCode::F1) if !m.about_open => m.about_open = true,
            Some(VirtualKeyCode::Escape) if m.about_open => m.about_open = false,
            Some(VirtualKeyCode::Escape) if m.ws.sheet != ws::Sheet::None => m.ws.sheet = ws::Sheet::None,
            Some(VirtualKeyCode::F5) => {
                drop(guard);
                return ws_actions::run(&mut data, &mut info, ws_actions::Act::CheckNow);
            }
            _ => return Update::DoNothing,
        }
        info.prevent_default();
        return Update::RefreshDom;
    }
    match key {
        Some(VirtualKeyCode::F1) if !m.about_open => m.about_open = true,
        Some(VirtualKeyCode::F5) if m.screen == Screen::Apps => apps::check_all(m, &mut info, &app),
        Some(VirtualKeyCode::Escape)
            if m.about_open || m.confirm_cancel || m.confirm_uninstall.is_some() =>
        {
            m.about_open = false;
            m.confirm_cancel = false;
            m.confirm_uninstall = None;
        }
        Some(VirtualKeyCode::Escape) if m.screen == Screen::Settings => {
            m.screen = Screen::Apps;
            println!("AZWORKSPACE_SCREEN apps");
        }
        Some(VirtualKeyCode::Escape)
            if m.screen == Screen::Wizard && m.wizard.step != model::Step::Finish =>
        {
            m.confirm_cancel = true;
        }
        _ => return Update::DoNothing,
    }
    info.prevent_default();
    Update::RefreshDom
}

/// The window exists: the `--shot` timer, the request poll.
extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(m) = data.downcast_ref::<Manager>() else {
        return Update::DoNothing;
    };
    let kit_ref = m.kit.clone();
    let screen = m.screen;
    drop(m);
    kit::on_window_created(&kit_ref, &mut info);
    let timer = Timer::create(app, on_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(POLL_MS)));
    info.add_timer(TimerId::unique(), timer);
    println!("AZWORKSPACE_SCREEN {}", screen.name());
    Update::DoNothing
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
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // `AzWorkspace agent`: the key agent of the login item, without a window (`ws_sshagent::headless`).
    let agent_mode = argv.first().is_some_and(|a| a == "agent");
    let argv: Vec<String> = if agent_mode { argv.into_iter().skip(1).collect() } else { argv };
    // `-h` and `--help` print the usage on stdout and end with the code 0, wherever they stand.
    if azlin_start_mode::asks_for_help(&argv) {
        azlin_start_mode::print_help(&usage::usage(&SPEC));
        std::process::exit(azlin_start_mode::EXIT_HELP);
    }
    let (apply, rest) = match model::split_switches(argv) {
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
    let home = FilePath::get_home_dir()
        .into_option()
        .map(|p| PathBuf::from(p.inner.as_str()));
    let config_path = azlin_config::config_path(
        std::env::var(azlin_config::CONFIG_VAR).ok().as_deref(),
        home.as_deref(),
    )
    .unwrap_or_else(|| PathBuf::from(azlin_config::CONFIG_DIR).join(azlin_config::CONFIG_FILE));
    let (shared, problem) = AzlinConfig::load(&config_path);
    if let Some(problem) = problem {
        eprintln!("[workspace] {}: {problem}", config_path.display());
    }
    let storage = model::read_storage(&shared);
    let mut updates = shared.updates;
    let places = places_for(config_path, &updates);
    if agent_mode {
        std::process::exit(ws_sshagent::headless(places.azlin_dir.clone()));
    }
    let (cohort, problem) = update::machine_cohort(&AzulEngine, &places.config, &updates);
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
    let apps = model::installed(&AzulEngine, &places, &updates);
    // The screenshots of the website: `--sample --screen apps` shows invented installed apps in
    // the table, so a picture does not depend on the machine it is taken on.
    let apps = if args.sample && args.screen.as_deref() == Some("apps") && apply.is_none() {
        model::sample_installed(update::unix_now())
    } else {
        apps
    };
    let any_app = apps.iter().any(|a| !a.entry.is_runtime());
    // The workspace: read now, before a window exists. Its file is in the Azlin folder.
    let sample = args.sample;
    // `--sample`: the invented workspace of the core crate, in a folder of its own, nothing real asked.
    let mut ws = if sample {
        ws::Ws::with(
            ws_e2e::scratch(),
            azworkspace_core::admin_model::sample(),
            azworkspace_core::limits::Limits::default(),
            ws::Services::sample(),
            None,
        )
    } else {
        ws::Ws::open(places.azlin_dir.clone(), ws::Services::real())
    };
    ws.form = azul_appkit::form::form_from_env("AZWORKSPACE_FORM");
    let started_before = azworkspace_core::admin_model::path_in(&places.azlin_dir).exists();
    let on_phone = azul_appkit::form::touch_platform() || ws.form == FormFactor::Phone;
    let screen = choose_screen(args.screen.as_deref(), started_before, any_app, apply.is_some(), on_phone);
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
        screen,
        apps,
        busy: false,
        polling: false,
        notice: String::new(),
        source_problem: String::new(),
        storage,
        storage_problem: String::new(),
        about_open: false,
        confirm_cancel: false,
        confirm_uninstall: None,
        checking: false,
        // An app's "Update now" first: the periodic check waits its turn.
        last_check_unix: if apply.is_some() { update::unix_now() } else { 0 },
        ws,
    };
    if screen == Screen::Wizard {
        println!("{}", model::step_line(&state.wizard.steps, state.wizard.step));
    }
    let phone_form = state.ws.form == FormFactor::Phone;
    let (size, min) = if screen == Screen::Workspace && phone_form {
        ((412.0, 915.0), (320.0, 480.0))
    } else if screen == Screen::Workspace {
        ((1180.0, 760.0), (720.0, 480.0))
    } else if screen == Screen::Wizard {
        (
            (WizardLayoutSize::Classic.width(), WizardLayoutSize::Classic.height() + 34.0),
            (WizardLayoutSize::Compact.width(), WizardLayoutSize::Compact.height() + 34.0),
        )
    } else {
        ((960.0, 620.0), (720.0, 420.0))
    };
    // The install wizard's pages are laid out for the classic size: it is never maximized.
    if screen == Screen::Wizard {
        kit::keep_default_size(&kit_ref);
    }
    let mut window = azul_appkit::shell::for_the_phone(kit::window_options(&kit_ref, layout, size, min, on_window_created));
    window.window_state.title = AzString::from(t("azworkspace-title"));
    App::create(RefAny::new(state), config).run(window);
}
