//! The debug server's ops of the workspace window: a scenario cannot fill a workspace by clicking
//! (it would need a real server and a real domain), so these put the window into a NAMED scene with
//! invented data, the same data the core crate's `sample()` has. They exist only where the debug
//! server does: a shipped build has no server to call them.
//!
//! - `azworkspace_scene` (`name`): the window shows the scene (see [`SCENES`]); the form (desktop or
//!   phone) is the window's, the scenario asks for it with `AZWORKSPACE_FORM=phone`;
//! - `azworkspace_found` (`count`): the sample DNS holds the first `count` lines of a domain, so
//!   the next "Check now" finds exactly those (the lines turn green one after another);
//! - `azworkspace_state`: what the window holds, as JSON: the section, the tab, the view, the first
//!   setup, the sheet, the domains with the way each one takes, the notice.
//!
//! A scene never writes to the user's folder: it works in a folder of its own.

use azul::{error::CustomE2eOpResult, json::Json, prelude::*, str::String as AzString, time::SystemTimeDiff};
use azworkspace_core::{
    admin_model::{self, Goal, Mailbox, Onboarding, Page, StepStatus, Workspace},
    checks::{Check, Fix, Level},
    dns_records::{self, State},
    domain_connect::Route,
    ssh::HostKey,
    ssh_keys::KeyRef,
    stalwart_plan::{CheckReport, CheckState, StepId, StepState},
    words::Words,
};

use crate::{
    ws::{Drafts, DriftLook, Lines, Services, Sheet, Ws},
    ws_fakes::{self, CASE_CONNECT, CASE_NO_TEMPLATE, CASE_OWN_NS, CASE_UNKNOWN, SAMPLE_CF_TOKEN, SAMPLE_FINGERPRINT},
    ws_actions::{self, Act, Effect},
    ws_jobs::{self, WsJob},
    ws_nav::{Section, View},
    ws_onboard::Transient,
    Manager,
};

/// The op that puts the window into a scene.
pub const SCENE: &str = "azworkspace_scene";
/// The op that sets how many lines the sample DNS holds.
pub const FOUND: &str = "azworkspace_found";
/// The op that reports the window's state.
pub const STATE: &str = "azworkspace_state";
/// The name of the op that runs a command of a menu.
pub const COMMAND: &str = "azworkspace_command";

/// The scenes: one per page of the window, one per page of the first setup, and the sheets.
pub(crate) static SCENES: &[&str] = &[
    "overview",
    "servers",
    "server-detail",
    "versions",
    "versions-offline",
    "keys",
    "ssh-add-server",
    "ssh-upgraded",
    "ssh-remove-classical",
    "ssh-audit",
    "ssh-agent",
    "ssh-agent-ask",
    "ssh-move-backup",
    "ssh-move-delete",
    "ssh-rotate",
    "ssh-first-login",
    "ssh-password-off",
    "activity",
    "domains",
    "names-connect",
    "names-checklist",
    "names-checklist-unknown",
    "names-own-servers",
    "names-wrong-line",
    "names-cloudflare",
    "names-cloudflare-conflict",
    "names-cloudflare-done",
    "names-certificate",
    "names-certificate-asked",
    "names-certificate-done",
    "zone-closed",
    "zone-token",
    "zone-checked",
    "zone-records",
    "sheet-zone-add",
    "sheet-zone-edit",
    "sheet-zone-delete",
    "advanced-table",
    "advanced-zone",
    "mail-people",
    "mail-setup",
    "mail-health",
    "mail-sync",
    "mail-sync-backlog",
    "mail-sync-none",
    "mail-sync-missing",
    "drive-need",
    "drive-set",
    "drive-waiting",
    "drive-done",
    "drive-failed",
    "drive-limited",
    "sheet-drive",
    "sheet-drive-refused",
    "sheet-drive-change",
    "sheet-drive-remove",
    "drive-key",
    "sheet-drive-upload-key",
    "drive-key-wide",
    "sheet-drive-take-key",
    "sheet-drive-bring-back",
    "drive-back",
    "updates-apps",
    "updates-channel",
    "updates-installed",
    "install-card",
    "install-open",
    "settings-storage",
    "settings-services",
    "settings-language",
    "sheet-add-server",
    "sheet-key",
    "sheet-host-key",
    "sheet-host-key-changed",
    "sheet-connect",
    "sheet-lines",
    "sheet-zone",
    "sheet-check",
    "sheet-new-password",
    "sheet-password-ended",
    "sheet-password",
    "onboarding-1",
    "onboarding-2",
    "onboarding-3",
    "onboarding-3-answered",
    "onboarding-4",
    "onboarding-4-answered",
    "onboarding-4-list",
    "onboarding-4-unknown",
    "onboarding-4-name",
    "onboarding-4-waiting",
    "onboarding-5",
    "onboarding-6",
    "onboarding-6-answered",
    "onboarding-7",
    "onboarding-8",
    "onboarding-9",
    "onboarding-10",
    "onboarding-11",
    "onboarding-12",
    "onboarding-13",
    "onboarding-welcome-back",
    "empty",
    "empty-domains",
    "people",
    "people-role-ask",
    "people-empty",
    "groups",
    "groups-release",
    "groups-everyone",
    "groups-limited",
    "permissions",
    "group-detail",
    "person-detail",
    "sheet-group-add",
    "sheet-group-new",
    "sheet-group-move",
    "sheet-group-rules",
    "sheet-group-rules-edit",
    "sheet-offboard",
    "groups-pilot",
    "sheet-group-delete",
    "groups-guests-up",
    "groups-guests-stay",
    "groups-guests-limited",
    "groups-file",
    "sheet-groups-import",
    "access-open",
    "sheet-access",
    "sheet-access-owner",
    "sheet-access-lost",
    "sheet-access-change",
    "runners",
    "runners-empty",
    "runners-limited",
    "runner-detail",
    "runner-advanced",
    "runner-changed",
    "runner-saved",
    "runner-not-reached",
    "runner-no-owner-key",
    "runs",
    "ci-jobs",
    "ci-jobs-file",
    "ci-jobs-none",
    "ci-jobs-last",
    "ci-jobs-here",
    "secrets",
    "agents",
    "times",
    "times-quarter",
    "sheet-secret-new",
    "sheet-secret-refused",
    "sheet-secret-remove",
    "sheet-add-runner",
    "pages",
    "pages-empty",
    "pages-limited",
    "page-detail",
    "page-link-detail",
    "pages-vms",
    "links",
    "sheet-page-add",
    "sheet-page-add-proxy",
    "sheet-page-refused",
    "sheet-page-address",
    "sheet-page-link",
    "sheet-page-link-refused",
    "sheet-page-versions",
    "sheet-page-remove",
    "sheet-pages-vm-add",
    "page-connect-card",
    "sheet-page-connect-domain",
    "sheet-page-connect-token",
    "sheet-page-connect-target",
    "sheet-page-connect-progress",
    "sheet-page-connect-red",
    "sheet-page-connect-again",
    "sheet-page-connect-provider-key",
    "sheet-page-connect-served",
    "sheet-page-connect-no-owner-key",
    "sheet-page-connect-ask-token",
    "requests-off",
    "requests",
    "sheet-request-first",
    "sheet-request-update",
    "sheet-request-refuse",
    "sheet-request-failed",
    "mail-sending",
    "mail-sending-open",
    "mail-sending-shut",
    "mail-sending-unclear",
    "mail-sending-failed",
    "mail-sending-linode",
    "mail-sending-hetzner",
    "mail-sending-filed",
    "sheet-ticket-key",
    "sheet-ticket-key-ovh",
    "sheet-ticket-preview",
    "sheet-ticket-sent",
    "sheet-ticket-failed",
    "order",
    "order-pages",
    "order-offers",
    "order-token",
    "order-guided",
    "order-waiting",
    "order-unknown",
    "order-lost-before",
    "order-guided-stock",
    "order-ready",
    "sheet-order-light",
    "sheet-order-confirm",
    "sheet-order-price-changed",
    "buy",
    "buy-key",
    "buy-dns-only",
    "buy-quote",
    "buy-taken",
    "buy-premium",
    "buy-not-api",
    "buy-first-setup",
    "buy-epik",
    "sheet-buy-confirm",
    "sheet-buy-confirm-epik",
    "sheet-buy-price-changed",
    "buy-receipt",
    "buy-waiting",
    "buy-waiting-done",
    "buy-action-needed",
    "buy-no-funds",
    "buy-no-funds-epik",
    "buy-lost-after",
    "buy-unknown",
    "buy-unknown-restart",
    "buy-dismissed",
    "buy-limits",
    "buy-over-limit",
    "buy-expiry",
    "mail-relay",
    "mail-relay-on",
    "sheet-relay",
    "sheet-relay-mailgun",
    "sheet-relay-own",
    "sheet-relay-ready",
    "sheet-relay-blocked",
    "sheet-relay-no-tls",
    "sheet-relay-wrong",
    "sheet-relay-failed",
    "mail-reputation",
    "mail-reputation-good",
    "mail-reputation-listed",
    "mail-reputation-no-rdns",
    "mail-reputation-unsure",
    "mail-reputation-relay",
    "mail-reputation-down",
    "mail-reputation-dmarc",
    "upgrade",
    "upgrade-pending",
    "sheet-upgrade-list",
    "sheet-upgrade-space",
    "sheet-upgrade-failed",
    "sheet-upgrade-confirm",
    "sheet-upgrade-ticked",
    "sheet-upgrade-running",
    "sheet-upgrade-done",
    "sheet-upgrade-rolled-back",
    "sheet-upgrade-rollback-failed",
    "sheet-upgrade-lost",
    "sheet-upgrade-unfinished",
    "sheet-upgrade-resume-confirm",
    "sheet-upgrade-back-confirm",
    "sheet-upgrade-back-done",
    "names-move",
    "names-move-waiting",
    "sheet-move-intro",
    "sheet-move-failed",
    "sheet-move-review",
    "sheet-move-paste",
    "sheet-move-confirm-copy",
    "sheet-move-copied",
    "sheet-move-dnssec",
    "sheet-move-servers",
    "sheet-move-wait-old",
    "sheet-move-wait-new",
    "sheet-move-verify",
    "sheet-move-done",
    "sheet-move-back-confirm",
    "sheet-move-back-done",
    "sheet-move-reopened",
    "net-pages",
    "net-page-detail",
    "net-sheet-deploy",
    "net-sheet-folder-pages",
    "net-sheet-folder-new",
    "net-sheet-folder-wordpress",
    "net-sheet-rollout",
    "net-sheet-rollback",
    "net-sheet-preview",
    "net-sheet-preview-links",
    "net-networks",
    "net-sheet-network-new",
    "net-sheet-network-add",
    "net-server-programs",
    "net-sheet-install",
    "net-sheet-install-failed",
    "net-runners",
    "net-sheet-request",
    "login",
    "login-returning",
    "login-refused",
    "login-named",
    "login-asks",
    "login-not-read",
    "login-gone",
    "login-several",
    "login-works",
    "login-late",
    "login-details",
    "login-forget",
    "login-forget-refused",
    "account-forget",
    "login-signed-in",
    "dashboard-start",
    "dashboard",
    "dashboard-drawer",
    "databases-empty",
    "databases-add",
    "databases-one",
    "databases",
    "databases-two",
    "site-visitors",
    "site-visitors-today",
    "site-visitors-apart",
    "site-load",
    "site-load-file",
    "site-changes",
    "site-changes-all",
    "site-changes-file",
    "site-keys",
    "site-keys-new",
    "site-keys-stop",
    "site-keys-shown",
    "site-monitor",
    "site-versions",
    "site-versions-back",
    "site-health",
    "site-health-advanced",
    "site-health-test-mail",
    "databases-advanced",
    "first-start",
    "fleet-empty",
    "fleet",
    "fleet-keys",
    "fleet-canary",
    "fleet-done",
    "fleet-back",
    "fleet-failed",
    "fleet-app-first",
    "file",
    "file-pushed",
    "file-changed",
    "new-site",
    "new-site-database",
    "new-site-made",
    "connect-old",
    "connect-new",
    "connect-first",
    "connect-by-hand",
    "connect-done",
    "fleet-taken-back",
    "first-key",
    "first-code",
    "first-server",
];

/// What the state op answers for the `view` and the `sheet`.
fn sheet_name(sheet: &Sheet) -> &'static str {
    match sheet {
        Sheet::None => "none",
        Sheet::AddServer => "add-server",
        Sheet::ChangeServer { .. } => "change-server",
        Sheet::HostKey { changed: false, .. } => "host-key",
        Sheet::HostKey { changed: true, .. } => "host-key-changed",
        Sheet::Key => "key",
        Sheet::Connect { .. } => "connect",
        Sheet::Text { .. } => "text",
        Sheet::Check { .. } => "check",
        Sheet::NewPassword(_) => "new-password",
        Sheet::Password { .. } => "password",
        Sheet::Question(_) => "question",
        Sheet::NewSite(sheet) => crate::ws_newsite::name(sheet),
        Sheet::File(sheet) => crate::ws_openfile::name(sheet),
        Sheet::Fleet(sheet) => crate::ws_fleet::name(sheet),
        Sheet::Groups(sheet) => crate::ws_group_sheets::name(sheet),
        Sheet::Runners(sheet) => crate::ws_runners::name(sheet),
        Sheet::Pages(sheet) => crate::ws_page_sheets::name(sheet),
        Sheet::Mail(sheet) => crate::ws_mail_work::name(sheet),
        Sheet::Vm(sheet) => crate::ws_vm_sheets::name(sheet),
        Sheet::Drive(sheet) => crate::ws_drive::name(*sheet),
        Sheet::Upgrade(sheet) => crate::ws_upgrade_sheets::name(sheet),
        Sheet::Move(sheet) => crate::ws_move_dns_sheets::name(sheet),
        Sheet::Buy(sheet) => crate::ws_buy::name(sheet),
        Sheet::Secrets(sheet) => crate::ws_secrets::name(sheet),
        Sheet::Ssh(sheet) => crate::ws_sshkeys::name(sheet),
        Sheet::Programs(_) => "install",
        Sheet::Networks(sheet) => crate::ws_networks::name(sheet),
        Sheet::Databases(sheet) => crate::ws_databases::name(sheet),
        Sheet::Deploy(sheet) => crate::ws_deploy::name(sheet),
        Sheet::SiteKeys(crate::ws_site_keys::KeySheet::New) => "site-key",
        Sheet::SiteKeys(crate::ws_site_keys::KeySheet::Shown) => "site-key-shown",
        Sheet::Mesh(sheet) => crate::ws_mesh::name(sheet),
        Sheet::PageConnect(sheet) => crate::ws_connect::name(sheet),
        Sheet::Zone(sheet) => crate::ws_zone::name(sheet),
        Sheet::Requests(_) => "page-request",
        Sheet::Recovery => "recovery",
        Sheet::ForgetAccount => "forget-account",
        Sheet::Team(sheet) => crate::ws_team::name(sheet),
    }
}

/// A folder of the scenes' own: nothing of a scene is written to the user's folder.
pub(crate) fn scratch() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("azworkspace-scene-{}", std::process::id()))
}

/// The window starts over with `workspace`: everything that was typed, opened or running is gone;
/// the form of the window (phone or desktop) stays.
pub(crate) fn reset(ws: &mut Ws, workspace: Workspace) {
    let found = ws.services.sample_dns;
    ws.services = Services::sample();
    ws.services.sample_dns = found.or(Some(0));
    ws.dir = scratch();
    ws.domains = workspace.domains.iter().map(|d| crate::ws::DomainView::new(&d.name)).collect();
    ws.workspace = workspace;
    crate::ws::sample_maker(&mut ws.workspace);
    // the history is invented, per scene: nothing is looked at and nothing is kept
    ws.monitor = crate::ws_monitor::MonitorState::new(&ws.workspace.monitor, false, ws.services.http.clone());
    // the sample was looked at a few minutes ago, not in the future of the run
    let now = azul_appkit::update::unix_now();
    for server in ws.workspace.servers.iter_mut().filter(|server| server.checked_at > now) {
        server.checked_at = now.saturating_sub(300);
    }
    ws.section = Section::Overview;
    ws.tab = 0;
    ws.sheet = Sheet::None;
    ws.drafts = Drafts::default();
    ws.pending_key = None;
    ws.domain_open = None;
    ws.server_open = None;
    ws.activity.clear();
    ws.drift.clear();
    ws.mail_test = None;
    ws.cert_asked.clear();
    ws.versions.clear();
    ws.fleet_ui = crate::ws_fleet::FleetUi::default();
    ws.file_ui = crate::ws_openfile::FileUi::default();
    ws.newsite_ui = crate::ws_newsite::NewUi::default();
    ws.releases = crate::ws::Releases::default();
    ws.versions_at = 0;
    ws.sync = crate::ws_sync::SyncState::default();
    ws.mail_ui = crate::ws_mail_work::MailUi::default();
    ws.access_ui = crate::ws_access::AccessUi::default();
    ws.busy = None;
    // no job of a scenario has a thread: nothing runs
    let _none = ws.recount(&[]);
    ws.notice = None;
    ws.updates_ready = 0;
    ws.onboard = Transient::default();
    ws.groups_ui = crate::ws_groups::GroupsUi::default();
    ws.runners_ui = crate::ws_runners::RunnersUi::default();
    ws.pages_ui = crate::ws_pages::PagesUi::default();
    ws.vm = crate::ws_vm_picker::VmUi::default();
    ws.drive_ui = crate::ws_drive::DriveUi::default();
    ws.upgrade = crate::ws_upgrade::UpUi::default();
    ws.mover = crate::ws_move_dns::MoveUi::default();
    ws.buy = crate::ws_buy::BuyUi::default();
    ws.secrets_ui = crate::ws_secrets::SecretsUi::default();
    ws.runs_ui = crate::ws_runs::RunsUi::default();
    ws.ci_ui = crate::ws_ci::CiUi::default();
    ws.programs_ui = crate::ws_programs::ProgramsUi::default();
    ws.networks_ui = crate::ws_networks::NetworksUi::default();
    ws.databases_ui = crate::ws_databases::DatabasesUi::default();
    ws.site_ui = crate::ws_site::SiteUi::default();
    ws.deploy_ui = crate::ws_deploy::DeployUi::default();
    ws.mesh_ui = crate::ws_mesh::MeshUi::default();
    ws.connect_ui = crate::ws_connect::ConnectUi::default();
    ws.requests_ui = crate::ws_requests::RequestsUi::default();
    ws.outbox.clear();
    ws.onboarding_open = false;
    ws.unreadable = None;
    // a scene is signed in, unless it is a scene of the login screen
    ws.login = crate::ws_login::LoginUi::default();
    ws.recovery = crate::ws_recovery::RecoveryUi::default();
    ws.accounts_ui = crate::ws_accounts::AccountsUi::default();
}

/// The month of the pictures of a first start: April, the couple with the rings.
const LOGIN_MONTH_FIRST: u32 = 4;
/// The month of the pictures of a device that comes back: November, the swineherd.
const LOGIN_MONTH_BACK: u32 = 11;

/// "Create new account" on a computer that has none: each scene has a home folder of its own. In a folder with the account of an earlier scene
/// the key of the new one gets another entry, which the sample keyring does not find.
fn create_account(ws: &mut Ws) {
    ws.home = scratch().join(format!("account-{}", std::time::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_nanos())));
    ws.dir = ws.home.clone();
    let _made = std::fs::create_dir_all(&ws.home);
    press(ws, Act::Login(crate::ws_login::LoginAct::Create));
}

/// The login screen of a first start (`login`), of a device that knows its account (`login-returning`, the key made in
/// the sample keyring), and of a device whose key belongs to another account (`login-refused`). The month is fixed, so
/// that the picture is the same in every run: April at a first start, November on a device that comes back.
/// `login-month-7` is a first start in July.
fn login_scene(ws: &mut Ws, name: &str) {
    use crate::ws_login::{LoginUi, Refusal, Step};
    reset(ws, admin_model::sample());
    let month = name.strip_prefix("login-month-").and_then(|month| month.parse().ok());
    let first = name == "login" || month.is_some();
    if !first {
        create_account(ws);
        ws.notice = None;
    }
    let file = ws.login.file.clone();
    let step = if name == "login-refused" { Step::Refused(Refusal::OtherKey) } else { Step::Idle };
    let month = month.unwrap_or(if first { LOGIN_MONTH_FIRST } else { LOGIN_MONTH_BACK });
    ws.login = LoginUi { required: true, file, step, route: azworkspace_core::account::Route::of(azul_appkit::form::touch_platform(), false), month, accounts: ws.login.accounts.clone(), ..LoginUi::default() };
    ws.login_art_tried = false;
    account_scene(ws, name);
}

/// What the page says of an account in the scenes `login-named` (the person gave it a name), `login-works` (the key is read), `login-asks` (the
/// system asks), `login-late` (nobody answered it for 20 seconds), `login-not-read` (the question was refused, a recovery code is there),
/// `login-details` (the same with its details), `login-gone` (the key is not there any more, no code), `login-several` (two accounts),
/// `login-forget` (one of the two goes: the question), `login-forget-refused` (its key could not be read: it stays).
fn account_scene(ws: &mut Ws, name: &str) {
    use crate::ws_login::{Doing, LoginAct, Refusal, Step, LATE};
    let Some(id) = ws.login.file.as_ref().map(|file| file.key_id().to_string()) else { return };
    if name != "login-returning" && name != "login-refused" {
        let _named = ws.login.accounts.call(&id, &crate::ws_sample_de::said("Anna's work"));
    }
    match name {
        "login-works" => ws.login.step = Step::Working(Doing::LogIn),
        "login-asks" => ws.login.step = Step::Asking(Doing::LogIn),
        "login-late" => {
            ws.login.step = Step::Asking(Doing::LogIn);
            ws.login.wait.begin();
            crate::ws_host_login::tick(ws, std::time::Instant::now() + LATE);
        }
        "login-not-read" | "login-details" => {
            ws.login.step = Step::Refused(Refusal::Denied);
            ws.recovery.is_there = name == "login-not-read";
            ws.accounts_ui.details = name == "login-details";
        }
        "login-gone" => ws.login.step = Step::Refused(Refusal::KeyGone),
        "login-several" | "login-forget" | "login-forget-refused" => {
            let store = azworkspace_core::key_store::MemoryKeyStore::new();
            if let Ok(other) = azworkspace_core::account::create_now(&store, azul_appkit::update::unix_now()) {
                ws.login.accounts.know(&other.file, &azworkspace_core::account::own_entry(&other.key_id), true, true);
                let _named = ws.login.accounts.call(&other.key_id, &crate::ws_sample_de::said("Garden club"));
            }
            if name == "login-forget-refused" {
                let _gone = ws.services.keyring.delete(azworkspace_core::account::ACCOUNT_KEY_NAME);
            }
            if name != "login-several" {
                press(ws, Act::Login(LoginAct::Forget(id)));
            }
        }
        _ => {}
    }
}

/// Settings > Services, signed in: the account goes from this computer, and the sheet asks the one question.
fn account_forget_scene(ws: &mut Ws) {
    use crate::ws_login::LoginAct;
    login_signed_in_scene(ws);
    ws.notice = None;
    ws.open_section(Section::Settings);
    ws.tab = 1;
    if let Some(id) = ws.login.signed_in_id().map(str::to_string) {
        press(ws, Act::Login(LoginAct::Forget(id)));
    }
}

/// Signed in after a press of Create new account (the key made in the sample keyring): the workspace of the sample
/// opens on its first page, and no sentence says who signed in.
fn login_signed_in_scene(ws: &mut Ws) {
    reset(ws, admin_model::sample());
    ws.login.required = true;
    ws.login.month = LOGIN_MONTH_FIRST;
    create_account(ws);
}

/// The Overview of a company in the middle of its setup, signed in, the sidebar open with every page and the account at
/// its foot. `dashboard-start`: Anna added the first server with its key and nothing else (a server is a runner), so
/// the guide lists the domain, the mailbox, the team, the page and the database. `dashboard`: the domain, the
/// mailboxes and the team (Engineering, Docs team, Sales) are there and three things need a look; no page is
/// published and no database is plugged in yet, which are the guide's last two steps.
/// `dashboard-drawer`: the same with a phone's drawer open.
fn dashboard_scene(ws: &mut Ws, name: &str) {
    if name == "dashboard-start" {
        let mut workspace = admin_model::sample();
        workspace.domains.clear();
        workspace.people.clear();
        reset(ws, workspace);
        if let Some(server) = ws.workspace.servers.first_mut() {
            server.key = Some(made_key());
        }
    } else {
        reset(ws, azworkspace_core::groups_ops::sample_with_groups());
        trouble(ws);
    }
    // the server of the docs' story (scratch SCENES.md: mail1)
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.name = "mail1".to_string();
    }
    ws.login.required = true;
    create_account(ws);
    ws.notice = None;
    ws.open_section(Section::Overview);
    // a desktop shows its sidebar open; a phone's drawer is open only in the scene that says so
    ws.sidebar = if ws.phone && name != "dashboard-drawer" {
        azul::widgets::SidebarState::Rail
    } else {
        azul::widgets::SidebarState::Expanded
    };
}

/// The Databases page of the company of the dashboard, signed in. `databases-empty`: no database yet, so the page is
/// the guide's row. `databases-add`: the form, with a name and an address typed. `databases`: three databases at a
/// provider, one per site of the docs' story (the blog, the handbook, the company site). `databases-one`: the form was sent with the
/// first one. `databases-two`: the third of the three was taken out through its question. A script cannot press a button of a desktop's
/// dialog (a window of its own), so the desktop scenario steps from the dialog to the state that pressing it leaves. Documentation hosts only.
fn databases_scene(ws: &mut Ws, name: &str) {
    use crate::ws_databases::{DatabaseSheet, DatabasesAct};
    dashboard_scene(ws, "dashboard");
    ws.open_section(Section::Databases);
    let form = |ws: &mut Ws, name: &str, address: &str| {
        press(ws, Act::Databases(DatabasesAct::Sheet(DatabaseSheet::Add)));
        ws.databases_ui.drafts.name = name.to_string();
        ws.databases_ui.drafts.address = address.to_string();
    };
    match name {
        "databases-add" => form(ws, "Blog", "mysql://mysql.db.example.net:3306/blog"),
        "databases-one" => {
            form(ws, "Blog", "mysql://mysql.db.example.net:3306/blog");
            press(ws, Act::Databases(DatabasesAct::Add));
        }
        "databases" | "databases-two" => {
            for (name, address) in [
                ("Blog", "mysql://mysql.db.example.net:3306/blog"),
                ("Handbook", "libsql://handbook.db.example.net"),
                ("Company site", "postgres://pg.db.example.net:5432/site"),
            ] {
                form(ws, name, address);
                press(ws, Act::Databases(DatabasesAct::Add));
            }
            if name == "databases-two" {
                if let Some(id) = ws.workspace.databases.list.last().map(|d| d.id.clone()) {
                    press(ws, Act::Databases(DatabasesAct::Sheet(DatabaseSheet::Remove { id: id.clone() })));
                    press(ws, Act::Databases(DatabasesAct::Remove(id)));
                }
            }
        }
        _ => {}
    }
    ws.notice = None;
}

/// Asks who looks after the names of `domain`, as a worker does, and keeps the answer.
fn discover(ws: &mut Ws, domain: &str) {
    let services = ws.services.clone();
    let answer = ws_jobs::run(WsJob::Discover { domain: domain.to_string(), services }, &ws.limits);
    ws_jobs::apply(ws, answer);
}

/// A press of a button as the window handles it, with the work done at once and its answers kept.
pub(crate) fn press(ws: &mut Ws, act: Act) {
    let mut queue: Vec<WsJob> = ws_actions::reduce(ws, act).into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }).collect();
    // an answer may ask for more work (the lines read back after they were written)
    while let Some(job) = queue.pop() {
        let answer = ws_jobs::run(job, &ws.limits);
        ws.one_less();
        let next = ws_jobs::settle(ws, answer);
        ws.waits_for_all(&next.jobs);
        queue.extend(next.jobs);
        if let Some(act) = next.act {
            queue.extend(ws_actions::reduce(ws, act).into_iter().filter_map(|effect| if let Effect::Job(job) = effect { Some(*job) } else { None }));
        }
    }
    ws.busy = None;
}

/// The Sync tab of Mail: the copy of mail to the storage. `mail-sync-none`: no storage was chosen
/// ("not set up yet"); `mail-sync-missing`: a storage is linked and the copy program is not on the
/// server; `mail-sync-backlog`: the program counted 4,812 old messages and waits for the choice;
/// `mail-sync`: the same after the choice (copy and keep).
fn sync_page(ws: &mut Ws, name: &str) {
    reset(ws, admin_model::sample());
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    if name != "mail-sync-none" {
        ws.workspace.onboarding.storage = admin_model::StorageAnswer { skipped: false, server: "storage.azlin.io".to_string(), drive: "team-drive".to_string() };
    }
    if name == "mail-sync-missing" {
        ws.services.ssh = std::sync::Arc::new(ws_fakes::SampleSsh::with_sync(ws_fakes::SyncSample::Missing));
    }
    ws.open_section(Section::Mail);
    ws.tab = 3;
    if name == "mail-sync-none" {
        return;
    }
    press(ws, Act::Sync(crate::ws_sync::SyncAct::Look));
    if name == "mail-sync" {
        let anna = ws.workspace.people.first().map(|p| p.address()).unwrap_or_default();
        press(ws, Act::Sync(crate::ws_sync::SyncAct::Backlog(anna, azworkspace_core::server_files::Backlog::Copy)));
        ws.notice = None;
    }
}

/// The names page of the sample domain, whose lines are all found, with the card of the
/// certificate: the server was looked at (it shows a temporary certificate), then it was told to ask
/// (`asked`: the look has not found the real one yet) or the look found it (`done`).
fn certificate_page(ws: &mut Ws, name: &str) {
    reset(ws, admin_model::sample());
    let id = ws.workspace.servers.first_mut().map(|server| {
        server.key = Some(made_key());
        server.id.clone()
    });
    discover_all(ws);
    ws.open_section(Section::Domains);
    ws.tab = 1;
    ws.domain_open = Some(CASE_CONNECT.to_string());
    if let Some(id) = id {
        press(ws, Act::CheckServer(id.clone()));
        match name {
            "names-certificate-asked" => ws.cert_asked.push(id),
            "names-certificate-done" => press(ws, Act::ServerFix(id, azworkspace_core::checks::Fix::GetCertificate)),
            _ => {}
        }
    }
}

/// The Versions tab after a look at the sample server (the mail program one version behind, notes
/// to read first, twelve system updates and a restart waiting). `offline`: the web is down and the
/// last answer is three days old.
fn versions_page(ws: &mut Ws, offline: bool) {
    reset(ws, admin_model::sample());
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(made_key());
    }
    ws.open_section(Section::Servers);
    ws.tab = 1;
    press(ws, Act::LookVersions);
    if offline {
        // the list was asked three days ago and the web is gone now
        if let Some(cache) = ws.releases.cache.as_mut() {
            cache.checked_at = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(0) - 3 * 86_400;
        }
        ws.services.http = std::sync::Arc::new(crate::ws_fakes::Offline);
        press(ws, Act::LookVersions);
    }
}

/// The names page of a domain at Cloudflare as a first release has it: no signing service, so no
/// one-click button, and the page offers the key.
fn cloudflare_page(ws: &mut Ws) {
    reset(ws, admin_model::sample());
    ws.services.signer = None;
    discover_all(ws);
    ws.open_section(Section::Domains);
    ws.tab = 1;
    ws.domain_open = Some(CASE_CONNECT.to_string());
}

/// Page 4 with nothing typed and nothing looked up.
fn address_page_empty(ws: &mut Ws) {
    onboarding_at(ws, Page::WebAddress);
    ws.onboard = Transient::default();
    ws.drafts.domain.clear();
}

/// Checks the names, one after the other, as the page does when the button is pressed.
fn check_names(ws: &mut Ws, names: &[&str]) {
    for name in names {
        ws.drafts.idea = (*name).to_string();
        press(ws, Act::CheckName);
    }
}

/// The look at `domain` as "Check now" shows it once the answer is in: the sample DNS holds the
/// first `found` lines, the worker's job is run at once, and the answer says it came `seconds_ago`.
fn look(ws: &mut Ws, domain: &str, found: usize, seconds_ago: u64) {
    ws.services.sample_dns = Some(found);
    for effect in crate::ws_actions::reduce(ws, crate::ws_actions::Act::LookNow(domain.to_string())) {
        if let crate::ws_actions::Effect::Job(job) = effect {
            let answer = ws_jobs::run(*job, &ws.limits);
            ws.one_less();
            ws_jobs::apply(ws, answer);
        }
    }
    ws.busy = None;
    let at = azul_appkit::update::unix_now().saturating_sub(seconds_ago);
    ws.domain_view(domain).looked_at = at;
}

/// Discovers every domain of the workspace.
pub(crate) fn discover_all(ws: &mut Ws) {
    let names: Vec<String> = ws.workspace.domains.iter().map(|d| d.name.clone()).collect();
    for name in names {
        discover(ws, &name);
    }
}

/// The lines of `domain` after the sample DNS held the first `found` of them.
fn read_back(ws: &mut Ws, domain: &str, found: usize) {
    if let Some(entry) = ws.workspace.domain_mut(domain) {
        let wanted = entry.records.clone();
        let dns = ws_fakes::dns_answering(&wanted, found);
        dns_records::verify(&dns, &mut entry.records);
    }
}

/// Adds `domain` with the mail lines for the first server, `found` of them seen.
fn add_case(ws: &mut Ws, domain: &str, found: usize) {
    let limits = ws.limits.clone();
    let server = ws.workspace.servers.first().map(|s| s.id.clone()).unwrap_or_default();
    let _added = ws.workspace.add_domain(domain, &limits);
    let _planned = ws.workspace.plan_mail_records(domain, &server);
    read_back(ws, domain, found);
    ws.domain_view(domain);
    discover(ws, domain);
}

/// The server of the SSH scenes (SCENES.md, add-a-server-key): mail1 at Hetzner, 203.0.113.10,
/// signed in as root.
fn mail1(ws: &mut Ws) {
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.name = "mail1".to_string();
        server.host = "203.0.113.10".to_string();
        server.ipv4 = Some("203.0.113.10".to_string());
    }
}

/// The key of the SSH scenes, as the app made it.
fn workspace_key() -> KeyRef {
    KeyRef { label: "workspace-key".to_string(), path: "keys/workspace-key.key".to_string(), ..made_key() }
}

/// A key the app made, for the pages that show one.
/// The scenes of the key agent and the move into the keyring: a sample, nothing runs and no key
/// file is read (the keys are made in memory).
fn ssh_agent_scene(ws: &mut Ws, name: &str) {
    use azworkspace_core::{
        ssh_agent_policy::{LogLine, Peer, Verdict},
        ssh_move::{Backup, Progress},
        ssh_vault::MovedKey,
    };

    use crate::ws_sshagent::{AgentSheet, Asked, BackupPick, DestKind, MoveStep, MoveUi, RunningAgent};
    use crate::ws_sshkeys::SshSheet;

    reset(ws, admin_model::sample());
    mail1(ws);
    let kept = KeyRef { path: String::new(), key_id: Some("5a3p1e".to_string()), ..workspace_key() };
    let mail1_host_key = ws.workspace.servers.first().and_then(|s| s.host_key.clone()).unwrap_or_default();
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.key = Some(kept.clone());
    }
    let laptop = azworkspace_core::ssh_keys::generate_as("anna@laptop", azworkspace_core::ssh_keys::strongest_for("OpenSSH_9.9p2")).ok();
    let moved_key = KeyRef {
        label: "id_ed25519".to_string(),
        path: String::new(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: laptop.as_ref().map(|p| p.public_line.clone()),
        fingerprint: laptop.as_ref().map(|p| p.fingerprint.clone()),
        key_id: Some("1a2b3c".to_string()),
        generated: false,
    };
    let done = Progress { kept: true, backup: Some(Backup::Paper), passed: vec!["mail1".to_string()], no_host: false, config_written: true, deleted: false };
    ws.workspace.ssh.moved = vec![MovedKey { key: moved_key.clone(), file: "~/.ssh/id_ed25519".to_string(), hosts: vec!["mail1".to_string()], moved_at: 1_700_000_000, progress: done.clone() }];
    ws.ssh_ui.audit = Some(crate::ws_sshkeys::sample_audit());
    ws.open_section(Section::Servers);
    ws.tab = 2;
    let agent = &mut ws.ssh_ui.agent;
    agent.running = Some(RunningAgent {
        socket: std::path::PathBuf::from("~/.ssh/azlin-agent/agent.sock"),
        keys: 2,
        #[cfg(unix)]
        control: None,
    });
    let peer = Peer { pid: Some(48_213), program: "/usr/bin/ssh".to_string(), parents: vec!["git".to_string(), "zsh".to_string(), "Terminal".to_string()] };
    agent.log = (0..4u64)
        .map(|i| LogLine {
            time: azul_appkit::update::unix_now().saturating_sub(60 * (i + 1)),
            key: kept.fingerprint.clone().unwrap_or_default(),
            dest: mail1_host_key.clone(),
            name: "root".to_string(),
            peer: peer.clone(),
            verdict: if i == 2 { Verdict::Deny } else { Verdict::Allow },
            asked: i != 1,
        })
        .collect();
    let sheet = match name {
        "ssh-agent-ask" => {
            let (reply, _answer) = std::sync::mpsc::channel();
            ws.ssh_ui.agent.asks = vec![Asked {
                key: kept.fingerprint.clone().unwrap_or_default(),
                comment: "workspace-key".to_string(),
                dest: ws.workspace.servers.first().map(|s| s.name.clone()).unwrap_or_default(),
                dest_kind: DestKind::Host,
                user: "root".to_string(),
                peer,
                reply,
            }];
            Some(AgentSheet::Ask)
        }
        "ssh-move-backup" | "ssh-move-delete" => {
            let backup = name == "ssh-move-backup";
            let paper = laptop.as_ref().and_then(|p| azworkspace_core::ssh_move::paper_code(&p.private_pem)).map(|p| p.to_string());
            ws.ssh_ui.agent.moving = Some(MoveUi {
                path: "~/.ssh/id_ed25519".to_string(),
                hosts: vec!["mail1".to_string()],
                step: if backup { MoveStep::Backup } else { MoveStep::Delete },
                key: Some(moved_key),
                paper: if backup { paper } else { None },
                pick: backup.then_some(BackupPick::Paper),
                tests: if backup { Vec::new() } else { vec![("mail1".to_string(), None)] },
                progress: if backup { Progress { kept: true, ..Progress::default() } } else { done },
            });
            Some(AgentSheet::Move)
        }
        "ssh-rotate" => Some(AgentSheet::Rotate { path: "~/.ssh/work_rsa".to_string() }),
        "ssh-first-login" => ws.workspace.servers.first().map(|s| AgentSheet::FirstLogin { server: s.id.clone() }),
        "ssh-password-off" => ws.workspace.servers.first().map(|s| AgentSheet::PasswordOff { server: s.id.clone() }),
        _ => None,
    };
    if let Some(sheet) = sheet {
        ws.sheet = Sheet::Ssh(SshSheet::Agent(sheet));
    }
}

pub(crate) fn made_key() -> KeyRef {
    KeyRef {
        label: "mail-server".to_string(),
        path: "keys/mail-server.key".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        public_line: Some("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGk2Qm7Xv0cD9fT1pL3sH8nW4eRzY6uJ5aB2xKq7NtVo azlin-workspace".to_string()),
        fingerprint: Some("SHA256:Gk2Qm7Xv0cD9fT1pL3sH8nW4eRzY6uJ5aB2xKq7NtVo".to_string()),
        key_id: None,
        generated: true,
    }
}

/// The key a server shows, as the sample server shows it.
fn host_key() -> HostKey {
    HostKey {
        line: "[203.0.113.7]:22 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK3Fq9vL2mN8xP1rT5wZ7cB4hJ6dY0sA9Xc2uE1vW5nM".to_string(),
        algorithm: "ssh-ed25519".to_string(),
        fingerprint: SAMPLE_FINGERPRINT.to_string(),
    }
}

/// The sample workspace with a few things that need a look: a certificate that ends soon and a
/// service that is stopped, a domain whose lines are partly seen, a mailbox not made.
fn with_trouble(ws: &mut Ws) {
    reset(ws, admin_model::sample());
    trouble(ws);
}

/// A few things that need a look, on the workspace the window has.
fn trouble(ws: &mut Ws) {
    if let Some(server) = ws.workspace.servers.first_mut() {
        server.checks = vec![
            Check::new("certificate", Level::Warn, Words::new("azworkspace-check-certificate-expiring")),
            Check::new("service", Level::Fail, Words::new("azworkspace-check-service-stopped").arg("state", "failed")).fixed_by(Fix::RestartService),
            Check::new("ready", Level::Ok, Words::new("azworkspace-check-ready")),
        ];
    }
    add_case(ws, CASE_NO_TEMPLATE, 3);
    if let Some(person) = ws.workspace.people.last_mut() {
        person.mailbox = Mailbox::No;
    }
    ws.updates_ready = 1;
}

/// The first setup on `page`, with what the pages before it would have kept.
#[allow(clippy::too_many_lines)] // one match: a page, its state
fn onboarding_at(ws: &mut Ws, page: Page) {
    let mut start = Workspace { onboarding: Onboarding { page, furthest: page, goal: Some(Goal::Mail), ..Onboarding::default() }, ..Workspace::default() };
    if page <= Page::Goal {
        start.onboarding.goal = None;
    }
    reset(ws, start);
    ws.onboarding_open = true;
    ws.drafts.domain = if page > Page::Storage { "example.org".to_string() } else { String::new() };
    ws.drafts.server_port = "22".to_string();
    ws.drafts.server_user = "azlin".to_string();
    if page >= Page::Server {
        ws.drafts.server_name = "Mail server".to_string();
        ws.drafts.server_host = "203.0.113.7".to_string();
    }
    if page == Page::Key {
        ws.pending_key = Some(made_key());
    }
    if page >= Page::Fingerprint {
        // the server of the setup, made from the sample's: its key not confirmed before the page after
        let mut full = admin_model::sample();
        if let Some(server) = full.servers.first_mut() {
            server.key = Some(made_key());
            server.checks = vec![
                Check::new("reach", Level::Ok, Words::new("azworkspace-check-reachable").arg("port", 22).arg("name", "ssh")),
                Check::new("disk", Level::Ok, Words::new("azworkspace-check-disk").arg("free", 38)),
                Check::new("certificate", Level::Warn, Words::new("azworkspace-check-certificate-none")),
            ];
            if page == Page::Fingerprint {
                server.host_key = None;
                server.checks.clear();
                server.checked_at = 0;
            }
            if page < Page::Install {
                server.install = admin_model::Install::default();
            }
            if page == Page::Install {
                server.install = admin_model::Install::default();
                for step in StepId::ALL.iter().take(3) {
                    server.install.set(*step, StepStatus::Done(StepState::Changed));
                }
                if let Some(step) = StepId::ALL.get(3) {
                    server.install.set(*step, StepStatus::Running);
                }
            }
        }
        let server = full.servers.first().map(|s| s.id.clone());
        let domain = full.domains.first().cloned();
        ws.workspace.servers = full.servers;
        ws.workspace.onboarding.server = server.clone();
        ws.workspace.onboarding.domain = "example.org".to_string();
        if let (Some(mut domain), Some(server)) = (domain, server) {
            domain.records.clear();
            ws.workspace.domains = vec![domain];
            let _planned = ws.workspace.plan_mail_records("example.org", &server);
            ws.domains = vec![crate::ws::DomainView::new("example.org")];
        }
        if page >= Page::DnsLines {
            let found = match page {
                Page::DnsLines => 0,
                Page::Waiting => 4,
                _ => usize::MAX,
            };
            read_back(ws, "example.org", found);
            discover(ws, "example.org");
        }
        if page == Page::Fingerprint {
            ws.sheet = Sheet::HostKey { host: "203.0.113.7".to_string(), port: 22, key: host_key(), changed: false };
        }
    } else if page >= Page::WebAddress {
        ws.workspace.onboarding.domain = String::new();
    }
    if page == Page::WebAddress {
        // "Look up" pressed for example.org: sold by Namecheap, its DNS at Cloudflare
        press(ws, Act::QuickAddress);
    }
    if page == Page::FirstAddress {
        ws.drafts.first_address = "anna".to_string();
    }
    if page == Page::Done {
        // the first mailbox was made on the page before
        ws.workspace.people = admin_model::sample().people;
        ws.workspace.onboarding.first_address = "anna".to_string();
    }
}

/// Puts the window into the scene `name`. Gives the reason when there is no such scene.
#[allow(clippy::too_many_lines)] // one match: a scene, its state
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    // every scene starts signed in (the login is the gate of every screen); the scenes of the login set it up again
    ws.login = crate::ws_login::LoginUi::default();
    match name {
        "overview" => {
            with_trouble(ws);
        }
        "servers" => {
            reset(ws, admin_model::sample());
            ws.open_section(Section::Servers);
        }
        "server-detail" => {
            with_trouble(ws);
            ws.open_section(Section::Servers);
            ws.server_open = ws.workspace.servers.first().map(|s| s.id.clone());
        }
        "keys" => {
            reset(ws, admin_model::sample());
            if let Some(server) = ws.workspace.servers.first_mut() {
                server.key = Some(made_key());
            }
            ws.open_section(Section::Servers);
            ws.tab = 2;
        }
        "ssh-add-server" => {
            reset(ws, admin_model::sample());
            ws.open_section(Section::Servers);
            crate::ws_actions::open_server_form(ws);
            ws.drafts.server_name = "mail1".to_string();
            ws.drafts.server_host = "203.0.113.10".to_string();
            ws.pending_key = Some(workspace_key());
            ws.ssh_ui.provider = Some("hetzner".to_string());
        }
        "ssh-upgraded" | "ssh-remove-classical" => {
            reset(ws, admin_model::sample());
            mail1(ws);
            if let Some(server) = ws.workspace.servers.first_mut() {
                // the hybrid key is made in memory for the picture: no key store, no file
                if let Ok(pair) = azworkspace_core::ssh_keys::generate_as("azlin-workspace", azworkspace_core::ssh_keys::strongest_for("OpenSSH_10.6p1")) {
                    let hybrid = KeyRef {
                        label: "workspace-key-pq".to_string(),
                        path: String::new(),
                        algorithm: "ssh-mldsa44-ed25519".to_string(),
                        public_line: Some(pair.public_line),
                        fingerprint: Some(pair.fingerprint),
                        key_id: None,
                        generated: true,
                    };
                    server.checks.push(azworkspace_core::ssh_upgrade::auth_check(&hybrid, "OpenSSH_10.6p1"));
                    server.key = Some(hybrid);
                }
                server.classical_key = Some(workspace_key());
                server.openssh = "OpenSSH_10.6p1".to_string();
            }
            ws.open_section(Section::Servers);
            ws.tab = 2;
            if name == "ssh-remove-classical" {
                let id = ws.workspace.servers.first().map(|s| s.id.clone()).unwrap_or_default();
                ws.sheet = Sheet::Ssh(crate::ws_sshkeys::SshSheet::RemoveClassical { server: id });
            }
        }
        "ssh-audit" => {
            reset(ws, admin_model::sample());
            mail1(ws);
            if let Some(server) = ws.workspace.servers.first_mut() {
                server.key = Some(workspace_key());
                server.openssh = "OpenSSH_9.6p1".to_string();
                server.checks.push(azworkspace_core::ssh_upgrade::auth_check(&workspace_key(), "OpenSSH_9.6p1 Ubuntu-3ubuntu13.5"));
            }
            ws.open_section(Section::Servers);
            ws.tab = 2;
            ws.ssh_ui.audit = Some(crate::ws_sshkeys::sample_audit());
        }
        "ssh-agent" | "ssh-agent-ask" | "ssh-move-backup" | "ssh-move-delete" | "ssh-rotate" | "ssh-first-login" | "ssh-password-off" => ssh_agent_scene(ws, name),
        "versions" => versions_page(ws, false),
        "versions-offline" => versions_page(ws, true),
        "activity" => {
            reset(ws, admin_model::sample());
            ws.open_section(Section::Servers);
            ws.tab = 3;
            ws.log(1_800_000_000, Words::new("azworkspace-check-ready"));
            ws.log(1_800_000_090, Words::new("azworkspace-adv-copied"));
        }
        "domains" => {
            with_trouble(ws);
            add_case(ws, CASE_UNKNOWN, 0);
            discover_all(ws);
            ws.open_section(Section::Domains);
        }
        "names-connect" => {
            reset(ws, admin_model::sample());
            read_back(ws, CASE_CONNECT, 2);
            discover_all(ws);
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws.domain_open = Some(CASE_CONNECT.to_string());
        }
        "names-checklist" => {
            reset(ws, admin_model::sample());
            add_case(ws, CASE_NO_TEMPLATE, 3);
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws.domain_open = Some(CASE_NO_TEMPLATE.to_string());
        }
        "names-checklist-unknown" => {
            reset(ws, admin_model::sample());
            add_case(ws, CASE_UNKNOWN, 0);
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws.domain_open = Some(CASE_UNKNOWN.to_string());
        }
        "names-own-servers" => {
            reset(ws, admin_model::sample());
            add_case(ws, CASE_OWN_NS, 5);
            ws.domain_view(CASE_OWN_NS).advanced = true;
            look(ws, CASE_OWN_NS, 5, 12);
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws.domain_open = Some(CASE_OWN_NS.to_string());
        }
        "names-wrong-line" => {
            reset(ws, admin_model::sample());
            add_case(ws, CASE_NO_TEMPLATE, 4);
            if let Some(entry) = ws.workspace.domain_mut(CASE_NO_TEMPLATE) {
                if let Some(record) = entry.records.get_mut(1) {
                    record.state = State::Wrong("v=spf1 include:_spf.old-provider.example -all".to_string());
                }
            }
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws.domain_open = Some(CASE_NO_TEMPLATE.to_string());
        }
        "names-cloudflare" => cloudflare_page(ws),
        "names-certificate" | "names-certificate-asked" | "names-certificate-done" => {
            certificate_page(ws, name);
        }
        "names-cloudflare-conflict" | "names-cloudflare-done" => {
            cloudflare_page(ws);
            let owner = crate::ws_cloudflare::KeyFor { domain: CASE_CONNECT.to_string(), company: crate::ws_cloudflare::Company::Cloudflare };
            ws.drafts.cf_token = crate::ws_cloudflare::PastedKey::typed(&owner, SAMPLE_CF_TOKEN);
            press(ws, Act::CfCheck(CASE_CONNECT.to_string()));
            press(ws, Act::CfWrite { domain: CASE_CONNECT.to_string(), replace: name == "names-cloudflare-done" });
        }
        "advanced-table" | "advanced-zone" => {
            reset(ws, admin_model::sample());
            add_case(ws, CASE_NO_TEMPLATE, 3);
            let zone = name == "advanced-zone";
            let view = ws.domain_view(CASE_NO_TEMPLATE);
            view.advanced = true;
            view.lines = if zone { Lines::Zone } else { Lines::Table };
            look(ws, CASE_NO_TEMPLATE, 2, 12);
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws.domain_open = Some(CASE_NO_TEMPLATE.to_string());
        }
        "mail-people" => {
            with_trouble(ws);
            ws.open_section(Section::Mail);
        }
        "mail-setup" => {
            reset(ws, Workspace::default());
            let mut partly = admin_model::sample();
            if let Some(server) = partly.servers.first_mut() {
                server.install = admin_model::Install::default();
                for step in StepId::ALL.iter().take(4) {
                    server.install.set(*step, StepStatus::Done(StepState::Changed));
                }
            }
            ws.workspace = partly;
            ws.open_section(Section::Mail);
            ws.tab = 1;
        }
        "mail-sync" | "mail-sync-backlog" | "mail-sync-none" | "mail-sync-missing" => sync_page(ws, name),
        "mail-health" => {
            with_trouble(ws);
            let server = ws.workspace.servers.first().map(|s| s.id.clone()).unwrap_or_default();
            let reports = vec![
                (StepId::Download, Ok(CheckReport { state: Some(CheckState::Unchanged), drift: Vec::new(), missing: Vec::new() })),
                (StepId::Service, Ok(CheckReport { state: Some(CheckState::Drift), drift: vec!["unit:/etc/systemd/system/stalwart.service".to_string()], missing: Vec::new() })),
                (StepId::Configure, Ok(CheckReport { state: Some(CheckState::Needed), drift: Vec::new(), missing: vec!["port:465".to_string()] })),
                (StepId::Firewall, Err(Words::new("azworkspace-ssh-timeout").arg("host", "203.0.113.7"))),
            ];
            let install = ws.workspace.servers.first().map(|s| s.install.clone()).unwrap_or_default();
            ws.drift.push(DriftLook { server, at: azul_appkit::update::unix_now(), rows: azworkspace_core::drift::drift_view(&reports, &install), failed: None });
            ws.open_section(Section::Mail);
            ws.tab = 2;
        }
        "updates-apps" => {
            reset(ws, admin_model::sample());
            crate::ws_host_fleet::open_view(ws, View::Apps);
        }
        "updates-channel" => {
            reset(ws, admin_model::sample());
            crate::ws_host_fleet::open_view(ws, View::Channel);
        }
        // the installed apps and the install are the manager's: `manager_scene` puts them in after this
        "updates-installed" => {
            reset(ws, admin_model::sample());
            crate::ws_host_fleet::open_view(ws, View::Apps);
        }
        "install-card" | "install-open" => {
            reset(ws, admin_model::sample());
            ws.workspace.onboarding.finished = true;
        }
        "settings-storage" | "settings-services" | "settings-language" => {
            reset(ws, admin_model::sample());
            ws.open_section(Section::Settings);
            ws.tab = match name {
                "settings-storage" => 0,
                "settings-services" => 1,
                _ => 2,
            };
        }
        "sheet-add-server" => {
            reset(ws, admin_model::sample());
            ws.open_section(Section::Servers);
            ws.drafts.server_name = "Second server".to_string();
            ws.drafts.server_host = "203.0.113.20".to_string();
            ws.drafts.server_port = "22".to_string();
            ws.drafts.server_user = "root".to_string();
            ws.pending_key = Some(made_key());
            ws.sheet = Sheet::AddServer;
        }
        "sheet-key" => {
            reset(ws, admin_model::sample());
            ws.open_section(Section::Servers);
            ws.sheet = Sheet::Key;
        }
        "sheet-host-key" | "sheet-host-key-changed" => {
            reset(ws, admin_model::sample());
            ws.open_section(Section::Servers);
            ws.sheet = Sheet::HostKey { host: "203.0.113.7".to_string(), port: 22, key: host_key(), changed: name.ends_with("changed") };
        }
        "sheet-connect" => {
            reset(ws, admin_model::sample());
            read_back(ws, CASE_CONNECT, 2);
            discover_all(ws);
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws.domain_open = Some(CASE_CONNECT.to_string());
            ws.sheet = Sheet::Connect { domain: CASE_CONNECT.to_string(), url: "https://dash.cloudflare.com/domainconnect/v2/domainTemplates/providers/azlin.io/services/mail-stalwart/apply?domain=example.org&host=&RANDOMTEXT=x".to_string() };
        }
        "sheet-lines" | "sheet-zone" => {
            reset(ws, admin_model::sample());
            add_case(ws, CASE_NO_TEMPLATE, 3);
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws.domain_open = Some(CASE_NO_TEMPLATE.to_string());
            ws.domain_view(CASE_NO_TEMPLATE).advanced = true;
            let records = ws.workspace.domain(CASE_NO_TEMPLATE).map(|d| d.records.clone()).unwrap_or_default();
            ws.sheet = if name == "sheet-lines" {
                Sheet::Text { title: "azworkspace-adv-sheet-lines", text: crate::ws_dns::table_text(CASE_NO_TEMPLATE, &records), name: CASE_NO_TEMPLATE.to_string() }
            } else {
                Sheet::Text { title: "azworkspace-adv-sheet-zone", text: crate::ws_dns::zone_file(CASE_NO_TEMPLATE, &records), name: CASE_NO_TEMPLATE.to_string() }
            };
        }
        "sheet-check" => {
            reset(ws, admin_model::sample());
            add_case(ws, CASE_NO_TEMPLATE, 3);
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws.domain_open = Some(CASE_NO_TEMPLATE.to_string());
            ws.domain_view(CASE_NO_TEMPLATE).advanced = true;
            look(ws, CASE_NO_TEMPLATE, 2, 12);
            ws.sheet = Sheet::Check { domain: CASE_NO_TEMPLATE.to_string() };
        }
        "sheet-new-password" | "sheet-password-ended" => {
            reset(ws, admin_model::sample());
            ws.open_section(Section::Mail);
            for server in &mut ws.workspace.servers {
                server.key = Some(made_key());
            }
            press(ws, Act::Password(crate::ws_password::PasswordAct::Ask("ben@example.org".to_string())));
            if name == "sheet-password-ended" {
                press(ws, Act::Password(crate::ws_password::PasswordAct::Go));
            }
        }
        "sheet-password" => {
            reset(ws, admin_model::sample());
            ws.open_section(Section::Mail);
            ws.sheet = Sheet::Password { address: "ben@example.org".to_string(), password: "valve-ocean-31-quiet".to_string(), ended: None };
            let found = azworkspace_core::test_mail::TestMail { address: "ben@example.org".to_string(), sent: true, arrived: true, waited_seconds: 2 };
            ws.mail_test = Some(crate::ws::MailTest { address: "ben@example.org".to_string(), check: Some(azworkspace_core::test_mail::check_of(&found)) });
        }
        "onboarding-4-list" => address_page_empty(ws),
        "onboarding-4-unknown" => {
            address_page_empty(ws);
            ws.drafts.domain = CASE_UNKNOWN.to_string();
            press(ws, Act::QuickAddress);
        }
        "onboarding-4-name" => {
            address_page_empty(ws);
            press(ws, Act::NoDomain);
            check_names(ws, &["my-mail.com", "my-mail.dev", "my-mail.de", "my-mail.org"]);
        }
        "onboarding-4-waiting" => {
            address_page_empty(ws);
            press(ws, Act::NoDomain);
            check_names(ws, &["my-mail.org"]);
            press(ws, Act::Bought("my-mail.org".to_string()));
            press(ws, Act::WaitLook);
        }
        "onboarding-3-answered" | "onboarding-4-answered" | "onboarding-6-answered" => {
            // the question at the foot of the page, answered: the right answer, and on the key
            // page the other one (it gets a kind line too)
            let page = match name {
                "onboarding-3-answered" => Page::Storage,
                "onboarding-4-answered" => Page::WebAddress,
                _ => Page::Key,
            };
            onboarding_at(ws, page);
            press(ws, Act::PickAnswer(usize::from(page == Page::Key)));
        }
        "onboarding-welcome-back" => {
            onboarding_at(ws, Page::Fingerprint);
            ws.sheet = Sheet::None;
            ws.workspace.onboarding.stopped = true;
        }
        "login" | "login-returning" | "login-refused" | "login-named" | "login-asks" | "login-not-read" | "login-gone" | "login-several" | "login-works" | "login-late" | "login-details" | "login-forget" | "login-forget-refused" => login_scene(ws, name),
        "account-forget" => account_forget_scene(ws),
        month if month.starts_with("login-month-") => login_scene(ws, month),
        "login-signed-in" => login_signed_in_scene(ws),
        "dashboard-start" | "dashboard" | "dashboard-drawer" => dashboard_scene(ws, name),
        "databases-empty" | "databases-add" | "databases-one" | "databases" | "databases-two" => databases_scene(ws, name),
        name if crate::ws_e2e_fleet::is_scene(name) => crate::ws_e2e_fleet::scene(ws, name),
        "empty" => {
            reset(ws, Workspace::default());
            ws.workspace.onboarding.finished = true;
        }
        "empty-domains" => {
            reset(ws, Workspace::default());
            ws.workspace.onboarding.finished = true;
            ws.open_section(Section::Domains);
        }
        other if crate::ws_e2e_groups::is_scene(other) => crate::ws_e2e_groups::scene(ws, other)?,
        other if crate::ws_e2e_runners::is_scene(other) => crate::ws_e2e_runners::scene(ws, other)?,
        other if crate::ws_e2e_requests::is_scene(other) => crate::ws_e2e_requests::scene(ws, other)?,
        other if crate::ws_e2e_pages::is_scene(other) => crate::ws_e2e_pages::scene(ws, other)?,
        other if crate::ws_e2e_mail::is_scene(other) => crate::ws_e2e_mail::scene(ws, other)?,
        other if crate::ws_e2e_vm::is_scene(other) => crate::ws_e2e_vm::scene(ws, other)?,
        other if crate::ws_e2e_drive::is_scene(other) => crate::ws_e2e_drive::scene(ws, other)?,
        other if crate::ws_e2e_upgrade::is_scene(other) => crate::ws_e2e_upgrade::scene(ws, other)?,
        other if crate::ws_e2e_move_dns::is_scene(other) => crate::ws_e2e_move_dns::scene(ws, other)?,
        other if crate::ws_e2e_buy::is_scene(other) => crate::ws_e2e_buy::scene(ws, other)?,
        other if crate::ws_e2e_site::is_scene(other) => crate::ws_e2e_site::scene(ws, other)?,
        other if crate::ws_e2e_zone::is_scene(other) => crate::ws_e2e_zone::scene(ws, other)?,
        other if crate::ws_e2e_net::is_scene(other) => crate::ws_e2e_net::scene(ws, other)?,
        other if crate::ws_monitor_scenes::NAMES.contains(&other) => crate::ws_monitor_scenes::apply(ws, other),
        other => match other.strip_prefix("onboarding-").and_then(|n| n.parse::<usize>().ok()) {
            Some(n) if (1..=Page::ALL.len()).contains(&n) => onboarding_at(ws, Page::from_number(n)),
            _ => return Err(format!("no scene named {other}; the scenes are {}, {}", SCENES.join(", "), crate::ws_monitor_scenes::NAMES.join(", "))),
        },
    }
    Ok(())
}

/// The part of a scene that is the manager's, not the workspace's: the invented installed apps of Updates (an update
/// of them finishes at once, nothing is fetched), a computer with no app (the Overview's card), the install opened
/// by that card.
pub(crate) fn manager_scene(m: &mut Manager, name: &str) {
    match name {
        "updates-installed" => {
            m.apps = crate::model::sample_installed(azul_appkit::update::unix_now());
            m.sample_apps = true;
            m.notice.clear();
            m.ws.updates_ready = crate::apps::updatable_count(m);
        }
        "install-card" | "install-open" => {
            m.apps.clear();
            m.ws.updates_ready = 0;
            // a computer that can fetch: a build without an update key offers no install, and only one with test hooks believes
            // `allow_unsigned`. The key is nobody's (the hash of three letters), so nothing can be installed with it.
            m.keys = &["1:3:cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"];
            m.updates = azul_appkit::azlin_config::AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true, "manifest_url": "https://example.org/updates.json"}}"#).0.updates;
            if name == "install-open" {
                crate::wizard::open(m);
            }
        }
        _ => {}
    }
}

/// What the manager adds to the state op's answer: the install and the installed apps.
pub(crate) fn manager_state(m: &Manager, state: &mut serde_json::Value) {
    state["flow"] = serde_json::json!(m.ws.flows.shown().map_or("none", crate::ws_flow::Flow::name));
    state["flows_begun"] = serde_json::json!(m.ws.flows.begun().into_iter().map(crate::ws_flow::Flow::name).collect::<Vec<_>>());
    state["install_step"] = serde_json::json!(m.wizard.step.name());
    state["apps"] = serde_json::json!(m.apps.len());
    state["updatable"] = serde_json::json!(crate::apps::updatable_count(m));
    state["place"] = serde_json::json!(crate::place_name(m));
}

/// What the state op answers.
pub(crate) fn state_json(ws: &Ws) -> String {
    let domains: Vec<serde_json::Value> = ws
        .domains
        .iter()
        .map(|view| {
            let route = match view.route() {
                Route::Automatic => "connect".to_string(),
                Route::Checklist { why } => format!("checklist:{}", why.key),
            };
            serde_json::json!({
                "name": view.name,
                "route": route,
                "connect_offered": view.connect_offered(),
                "advanced": view.advanced,
                "provider": view.discovery.as_ref().and_then(|d| d.provider_name()),
                "looked_at": view.looked_at,
            })
        })
        .collect();
    let onboarding = &ws.workspace.onboarding;
    let mut state = serde_json::json!({
        "phone": ws.phone,
        "section": ws.section.name(),
        "tab": ws.tab,
        "view": format!("{:?}", ws.view()).to_ascii_lowercase(),
        "sheet": sheet_name(&ws.sheet),
        "onboarding_open": ws.onboarding_open,
        "login": ws.login.shown(),
        "signed_in": ws.login.signed_in(),
        "page": onboarding.page.number(),
        "stopped": onboarding.stopped,
        "finished": onboarding.finished,
        "servers": ws.workspace.servers.len(),
        "domains": domains,
        "people": ws.workspace.people.len(),
        "to_look_at": crate::ws_lines::to_look_at(&ws.lines()),
        "running": ws.running,
        "notice": ws.notice.as_ref().map(|w| w.key.clone()),
        "picker_mode": format!("{:?}", ws.onboard.picker.mode).to_ascii_lowercase(),
        "picked": match ws.onboard.picker.pick {
            Some(crate::ws_picker::Pick::Provider(id)) => id,
            Some(crate::ws_picker::Pick::Advanced) => "advanced",
            None => "none",
        },
        "answer": match ws.onboard.picked {
            Some(0) => "right",
            Some(_) => "other",
            None => "none",
        },
        "names_checked": ws.onboard.picker.names.len(),
        "versions_looked": ws.versions.len(),
        "sync_looked": ws.sync.looks.len(),
        "sync_settings": ws.sync.settings.len(),
        "mail": crate::ws_mail_work::state_json(ws),
        "newest_known": ws.releases.cache.as_ref().and_then(|c| c.newest.as_ref()).map(|n| n.tag.clone()),
        "sample_dns": ws.services.sample_dns,
        "groups": ws.workspace.groups.groups.len(),
        "group_open": crate::ws_groups_ui::open_group(ws),
        "person_open": ws.groups_ui.person,
        "actor": ws.actor(),
        "runners": ws.workspace.runner_servers().len(),
        "networks": ws.workspace.networks.list.len(),
        "mesh_requests": ws.mesh_ui.requests.len(),
        "runner_open": ws.runners_ui.runner,
        "secrets": ws.workspace.runners.secrets.len(),
        "runner_changes": ws.runners_ui.draft.as_ref().map(|draft| draft.rules.changed()),
        "pages": ws.workspace.pages.list.len(),
        "page_open": crate::ws_host_pages::open_page(ws),
        "pages_vms": ws.workspace.pages_vm_servers().len(),
        "test_mail": ws.mail_test.as_ref().map(|t| t.check.as_ref().map_or("running", |c| c.words.key.as_str())),
    });
    // the keys of "Order server" are put in beside the others: one literal this long would pass the macro recursion limit
    crate::ws_e2e_vm::add_state(&mut state, ws);
    crate::ws_drive::add_state(&mut state, ws);
    crate::ws_host_requests::add_state(&mut state, ws);
    state["guests_up"] = serde_json::json!(ws.workspace.groups.guest_membership_goes_up);
    let guide: Vec<&str> = crate::ws_guide::left(&crate::ws_guide::Has::of(&ws.workspace, ws.pending_key.is_some())).iter().map(|step| step.name()).collect();
    state["guide"] = serde_json::json!(guide.join(" "));
    state["sidebar_open"] = serde_json::json!(ws.sidebar == azul::widgets::SidebarState::Expanded);
    crate::ws_e2e_upgrade::add_state(&mut state, ws);
    crate::ws_e2e_move_dns::add_state(&mut state, ws);
    crate::ws_e2e_buy::add_state(&mut state, ws);
    crate::ws_secrets::add_state(&mut state, ws);
    crate::ws_runs::add_state(&mut state, ws);
    crate::ws_ci::add_state(&mut state, ws);
    crate::ws_monitor_scenes::add_state(&mut state, ws);
    state.to_string()
}

/// What the server lists of an op.
struct Op {
    name: &'static str,
    summary: &'static str,
    description: &'static str,
    args: &'static str,
}

static OPS: [Op; 4] = [
    Op {
        name: SCENE,
        summary: "put the window into a named scene with invented data",
        description: "name: a scene (overview, servers, names-connect, names-checklist, advanced-table, mail-people, monitor-overview, monitor-alerts, onboarding-7 and so on). The window starts over with that scene's workspace; the form (phone or desktop) stays. Nothing is written to the user's folder.",
        args: r#"[{"name":"name","type":"string"}]"#,
    },
    Op {
        name: FOUND,
        summary: "set how many lines the sample DNS holds",
        description: "count: the first count lines of a domain are found by the next Check now.",
        args: r#"[{"name":"count","type":"number"}]"#,
    },
    Op {
        name: STATE,
        summary: "what the window holds: section, tab, view, sheet, the first setup, the domains and their routes",
        description: "Answers one JSON object: phone, section, tab, view, sheet, onboarding_open, page, stopped, finished, servers, domains (name, route, connect_offered, advanced, provider), people, to_look_at, running, notice, picker_mode, picked, answer, names_checked, versions_looked, newest_known, sample_dns, monitor (dashboard, range, panels, series, firing, history, silences, rules, gaps, editor, export, import, kept, busy). A scenario reads one with assert_response and a path such as result.section.",
        args: "[]",
    },
    Op {
        name: COMMAND,
        summary: "run a command from the menu of a row, a card or a page",
        description: "place: the id of the box that has the commands (ID-commands), or of a choice; command: its name. Runs what the entry of the menu runs, also when the menu is the system's own. Fails when the window has no such place or command now, or when the command is held (with its reason).",
        args: r#"[{"name":"place","type":"string"},{"name":"command","type":"string"}]"#,
    },
];

/// The definition the server lists for an op.
fn definition(op: &Op) -> Json {
    let text = format!(
        "{{\"name\":\"{}\",\"summary\":\"{}\",\"description\":\"{}\",\"args\":{},\"examples\":[]}}",
        op.name, op.summary, op.description, op.args
    );
    Json::parse(AzString::from(text.as_str())).into_result().unwrap_or_else(|_| Json::null())
}

/// Adds the debug server's ops to `config`.
pub fn register_ops(config: &mut AppConfig) {
    for op in &OPS {
        config.add_e2e_command(AzString::from(op.name), definition(op), on_op);
    }
}

fn argument(args: &str, key: &str) -> Option<Json> {
    Json::parse(AzString::from(args)).into_result().ok()?.get_key(key).into_option()
}

fn text_of(args: &str, key: &str) -> String {
    argument(args, key).and_then(|value| value.as_string().into_option()).map(|text| text.as_str().to_string()).unwrap_or_default()
}

fn number_of(args: &str, key: &str) -> usize {
    argument(args, key).and_then(|value| value.as_int().into_option()).and_then(|n| usize::try_from(n).ok()).unwrap_or(0)
}

fn failure(why: &str) -> String {
    serde_json::json!({ "success": false, "error": why }).to_string()
}

extern "C" fn on_op(mut data: RefAny, mut info: CallbackInfo, name: AzString, args: AzString) -> CustomE2eOpResult {
    let reply = |json: &str| CustomE2eOpResult { handled: true, json: AzString::from(json) };
    let app = data.clone();
    if name.as_str() == COMMAND {
        let json = command_answer(&mut info, &text_of(args.as_str(), "place"), &text_of(args.as_str(), "command"));
        rebuild_soon(app, &mut info);
        return reply(&json);
    }
    let answer = {
        let Some(mut guard) = data.downcast_mut::<Manager>() else {
            return reply(&failure("no app state"));
        };
        let m = &mut *guard;
        match name.as_str() {
            STATE => {
                let mut state: serde_json::Value = serde_json::from_str(&state_json(&m.ws)).unwrap_or_default();
                manager_state(m, &mut state);
                return reply(&state.to_string());
            }
            SCENE => {
                let wanted = text_of(args.as_str(), "name");
                // every scene starts in the frame, with the apps of this computer
                m.ws.flows = crate::ws_flow::Flows::default();
                if m.sample_apps {
                    m.apps.clear();
                    m.sample_apps = false;
                }
                match scene(&mut m.ws, &wanted).map(|()| manager_scene(m, &wanted)) {
                    Ok(()) => {
                        crate::ws_sample_de::say(&azul_appkit::l10n::locale(), &mut m.ws.workspace);
                        serde_json::json!({ "success": true, "scene": wanted }).to_string()
                    }
                    Err(why) => failure(&why),
                }
            }
            // a run on the folder of a computer stays what it is: with a sample name server nobody would have to sign in
            FOUND if m.ws.services.is_real() => failure("only a sample has its names found"),
            FOUND => {
                m.ws.services.sample_dns = Some(number_of(args.as_str(), "count"));
                "{\"success\":true}".to_string()
            }
            _ => return CustomE2eOpResult { handled: false, json: AzString::from("") },
        }
    };
    rebuild_soon(app, &mut info);
    reply(&answer)
}

/// Runs a command of the window as its menu does, and says what became of it.
fn command_answer(info: &mut CallbackInfo, place: &str, command: &str) -> String {
    use azul_appkit::commands::Chosen;
    match azul_appkit::commands::choose::<Manager>(info, place, command) {
        Chosen::Ran => "{\"success\":true}".to_string(),
        Chosen::Held(why) => failure(&format!("{command} is held: {}", azul_appkit::l10n::t_label(&why))),
        Chosen::NoSuchCommand => failure(&format!("{place} has no {command}")),
        Chosen::NoSuchList => failure(&format!("no commands are at {place}")),
    }
}

/// The window is built again when the op is over.
fn rebuild_soon(app: RefAny, info: &mut CallbackInfo) {
    let timer = Timer::create(app, on_rebuild, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(1)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn on_rebuild(_data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    TimerCallbackReturn::terminate_and_refresh_dom()
}

#[cfg(test)]
#[path = "ws_e2e_test.rs"]
mod ws_e2e_test;
