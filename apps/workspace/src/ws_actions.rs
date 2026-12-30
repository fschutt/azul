//! What the buttons of the workspace window do. [`reduce`] is the whole of it: a plain function of
//! the state and an [`Act`] that changes the state and says what has to happen outside it (a job on
//! a worker, a text on the clipboard, a page in the browser) as [`Effect`]s. The tests run it
//! without a window; [`run`] is the thin part that carries the effects out.

use azul::prelude::*;
use azworkspace_core::{
    admin_model::{Added, ConnectPath, Lock, MailDomain, Page, Person, Role, ServerRole},
    advanced::{self, PtrSpec},
    checks::Fix,
    cloudflare::InTheWay,
    dns::Kind,
    dns_records::{self, Expected, MailSpec},
    half::{self, Stand, Thing},
    presets,
    server_orders::ports,
    stalwart_plan::{Secret, StepId},
    wants::{Want, Wants},
    words::{Outcome, Words},
    zone_net::{self, CheckSource},
};

use crate::{
    ws::{Ask, Busy, Field, Lines, Sheet, Ws},
    ws_cloudflare::{self, Cf},
    ws_dns,
    ws_jobs::{self, WsJob},
    ws_lock::{Locked, Why},
    ws_look,
    ws_nav::Section,
    ws_orders,
    ws_password::Asked,
    ws_people::Whose,
    ws_picker::{self, Mode, Pick},
    ws_proof,
    ws_servers::{KeyWork, ServerTab, Shows},
    Manager,
};

/// What a button does.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Act {
    /// Opens a section of the sidebar.
    Open(Section),
    /// Opens a sub page of the sidebar: the view of a section, by its number.
    OpenView(Section, usize),
    /// Starts one of the things that the Overview offers ("Publish website").
    Start(crate::ws_guide::Step),
    /// An answer to the question of a new account is ticked or not, there or in the settings.
    Want(Want),
    /// The question of a new account is answered.
    Wanted,
    /// Opens or closes a part of a page ("Show details").
    Unfold(ws_look::Part),
    /// "Advanced" of the key of a new server.
    KeyMore,
    /// A thing that waits for another one: the way there, and back ([`crate::ws_half`]).
    Half(crate::ws_half::HalfAct),
    /// Looks at everything: the names of every domain (and the servers, once a server is added).
    CheckNow,
    /// Goes on with a flow, or leaves it for good ([`crate::ws_flow`]).
    Flow(crate::ws_flow::FlowAct),
    CloseSheet,
    /// Shows or hides the text typed into the field of a secret.
    Reveal(Field),
    /// "Browse" of a path field: the dialog of the system fills it.
    Browse(Field, PathKind),
    /// Puts a folder that the workspace uses already into a field ([`crate::ws_folder`]).
    TakeFolder(Field, String),
    /// Something that cannot be taken back: the question about it is opened first ([`crate::ws_question`]).
    Ask(Box<Act>),
    /// The person said yes to the question.
    Sure(Box<Act>),
    /// Opens what the line with this id is about, or runs its fix.
    Fix(String),
    /// Takes away the last notice.
    Dismiss,
    // ---- domains ----
    /// Adds the domain typed in the field.
    AddDomain,
    OpenDomain(String),
    BackToDomains,
    /// Finds out again who looks after the names.
    Discover(String),
    /// The provider's page adds the lines.
    ConnectAt(String),
    /// "I manage my DNS myself": the lines to copy are the page (`true`), or the provider's page again (`false`).
    Advanced(String, bool),
    LinesAs(String, Lines),
    AskWho(String, Ask),
    /// "Yes, it is mine": a workspace of an earlier version belongs to the account that is signed in, as the owner with this address.
    Own(Option<String>),
    Recovery(crate::ws_recovery::RecoveryAct),
    OldKeys(crate::ws_old_keys::OldKeysAct),
    Team(crate::ws_team::TeamAct),
    CopyRow(String, usize),
    CopyAll(String),
    CopyZone(String),
    SaveZone(String),
    /// Reads the lines back from DNS.
    LookNow(String),
    /// "Check now" pressed on the lines of a domain: the look, and on a phone the sheet that shows the answer.
    CheckLines(String),
    /// "Check the key": the key works and the domain is in the Cloudflare account.
    CfCheck(String),
    /// "Add the lines" at Cloudflare, or "Replace them" for the lines of the user's that are in the way.
    CfWrite { domain: String, in_the_way: InTheWay },
    /// "Move mail": from now on new mail comes to our server.
    MoveMail(String),
    /// "Save": the typed key goes into the keychain, for the website and for "Advanced" too.
    CfKeep(String),
    /// "Take the key away".
    CfForget(String),
    /// The page of a link in the browser.
    OpenUrl(String),
    /// "I added them": the sheet of the provider's page closes and the lines are read.
    ConnectDone(String),
    // ---- servers ----
    /// Shows the way to a server ("Add server").
    AddServerSheet,
    /// The first setup: the server is added and its key is read.
    SubmitServer,
    /// The paste sheet for a key the user has.
    KeySheet,
    /// Keeps the key that was pasted.
    UseKey,
    /// Makes a key for the user to put on the server.
    MakeKey,
    /// "Yes, this is my server": the key it showed is remembered.
    ConfirmHostKey,
    /// "No": the server is taken away again.
    RefuseHostKey,
    OpenServer(String),
    BackToServers,
    /// A tab of the page of the open server.
    ServerTab(ServerTab),
    /// Which servers the list shows.
    ServersOf(Shows),
    /// The key that was made or pasted for the form is let go: another one can be chosen.
    DropKey,
    /// Looks at one server again.
    CheckServer(String),
    /// Reads the versions on the servers and asks for the newest published one.
    LookVersions,
    /// Asks for the newest version only: the Overview says by itself that a security update waits.
    LookReleases,
    RemoveServer(String),
    /// Opens the form with the name and the address of a server.
    ChangeServerSheet(String),
    /// "Save" of that form.
    ChangeServer,
    /// Takes a domain out of the list, after its question.
    RemoveDomain(String),
    /// A text on the clipboard (a public key, an address).
    CopyText(String),
    /// The password of a mailbox that is on the screen, on the clipboard.
    CopyPassword,
    // ---- mail ----
    /// Adds the person typed in the fields, with a mailbox to make.
    AddPerson,
    /// The typed address becomes the one of this person, who has none.
    GiveAddress(String),
    /// The domain of the new person.
    PickPersonDomain(String),
    /// Whom the new address is for.
    PickWhose(crate::ws_people::Whose),
    /// Opens the form of a new person for the one who made the workspace and has no entry among the people.
    AddMyself,
    /// Makes the mailbox of this address on the server (again: it gets a new password).
    MakeMailbox(String),
    /// Runs a fix on this server.
    ServerFix(String, Fix),
    /// A button of the Sync tab of Mail.
    Sync(crate::ws_sync::SyncAct),
    /// A button of the Sending tab of Mail.
    Mail(crate::ws_mail_work::MailAct),
    /// A button of the copy to the drive (on the Sync tab).
    Drive(crate::ws_drive::DriveAct),
    /// A button of the groups file: the card of the Groups tab and the sheet of an import.
    GroupsFile(crate::ws_groups_file::FileAct),
    /// A button of "Add server".
    Vm(crate::ws_vm_picker::VmAct),
    /// A button of the upgrade of the mail server.
    Upgrade(crate::ws_upgrade::UpAct),
    /// A button of the move of a domain's DNS to Cloudflare.
    Move(crate::ws_move_dns::MoveAct),
    /// A button of "Get a domain".
    Buy(crate::ws_buy::BuyAct),
    /// A button of the Stores tab of the Runners section: the stores and the secrets kept in them.
    Secrets(crate::ws_secrets::SecretsAct),
    /// A button of the Runs tab of the Runners section.
    Runs(crate::ws_runs::RunsAct),
    /// A button of the CI jobs tab.
    Ci(crate::ws_ci::CiAct),
    /// The SSH keys: the steps of a company, the audit, the removal of an old key.
    Ssh(crate::ws_sshkeys::SshAct),
    /// A button of the people sections.
    People(crate::ws_groups::PeopleAct),
    /// A button of the question before a mailbox gets a new password.
    Password(crate::ws_password::PasswordAct),
    /// A button about who still gets in where.
    Access(crate::ws_access::AccessAct),
    /// A button of the Runners section.
    Runners(crate::ws_runners::RunnersAct),
    /// A button of the Pages section.
    Pages(crate::ws_pages::PagesAct),
    /// A button of the Graphs and Alerts tabs.
    Monitor(crate::ws_monitor::MonitorAct),
    /// A button of the programs on a server (the install of azproxy and azci).
    Programs(crate::ws_programs::ProgramsAct),
    /// A button of the Networks tab and its sheets.
    Networks(crate::ws_networks::NetworksAct),
    /// A button of the Databases section.
    Databases(crate::ws_databases::DatabasesAct),
    /// A button of the Monitor, Versions and Health pages, or of the advanced part of the databases.
    Site(crate::ws_site::SiteAct),
    /// Something on the Time page of the runners.
    Times(crate::ws_times::TimesAct),
    /// A button of the calls to the machines that serve a page.
    Deploy(crate::ws_deploy::DeployAct),
    /// A button of the mesh of the runners.
    Mesh(crate::ws_mesh::MeshAct),
    /// "Open website file".
    File(crate::ws_openfile::FileAct),
    /// A button of "New site".
    NewSite(crate::ws_newsite::NewAct),
    /// The updates of the servers, and what is taken over.
    Fleet(crate::ws_fleet::FleetAct),
    /// A button of the login screen: "Create new account", "Log in".
    Login(crate::ws_login::LoginAct),
    /// The field for the password of the local account ([`crate::ws_person_ui`]).
    Person(crate::ws_person_ui::PersonAct),
    /// A button of "Connect" of a page.
    PageConnect(crate::ws_connect::ConnectAct),
    /// "Advanced" of a domain at Cloudflare: the token, the records of the zone.
    Zone(crate::ws_zone::ZoneAct),
    /// A button of the requests of the people who send a page.
    Requests(crate::ws_requests::RequestsAct),
    // ---- the first setup ----
    Next,
    Back,
    /// "Stop for now": every answer stays.
    Stop,
    /// "Welcome back": continue where the user stopped.
    Resume,
    /// "Start again": the answers go; servers and domains made so far stay.
    StartAgain,
    GoTo(Page),
    /// "Look it up": who keeps the DNS of the web address, and who sold it.
    QuickAddress,
    /// A company of the list, or "I manage my DNS myself".
    Pick(Pick),
    /// "I have no domain yet".
    NoDomain,
    /// Back to the list of companies.
    BackToList,
    /// Checks the name typed in the field of the names.
    CheckName,
    /// Shows the sellers of a name that was checked.
    SelectName(String),
    /// The page of a seller opens in the browser and the app waits for the name.
    OpenSeller { url: String, name: String },
    /// "I bought it": the app waits for the name.
    Bought(String),
    /// Looks at the name the app waits for.
    WaitLook,
    /// "Yes, it is mine".
    WaitYes,
    /// "No, it is not mine".
    WaitNo,
    /// Sets up the mail server now.
    InstallNow,
    // ---- the install on a server ----
    /// Looks at the steps of the install on the server (nothing is changed).
    LookInstall(String),
    /// Does one step of the install again ("Apply this step", "Put it back").
    ApplyStep(String, StepId),
    /// "Keep it": the difference the look found is the wanted state from now on.
    KeepStep(String, StepId),
}

/// What the dialog of a path field looks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathKind {
    File,
    Folder,
}

/// The answer of the dialog of a path field: the path is typed into the field.
extern "C" fn on_browsed(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let picked = azul::dialog::FileOpenResult::downcast(result).into_option().and_then(|picked| picked.path.into_option());
    let Some(mut m) = data.downcast_mut::<Manager>() else { return Update::DoNothing };
    match (m.ws.browsing.take(), picked) {
        // the window locked behind the dialog: what it answers is typed by nobody
        (Some(field), Some(_)) if m.ws.login.shown() && field != Field::RecoveryPath => Update::DoNothing,
        (Some(field), Some(path)) => {
            m.ws.keep_draft(&field, path.inner.as_str());
            if field == Field::Deploy(crate::ws_deploy::DeployField::Path) {
                m.ws.deploy_ui.give(path.inner.as_str().to_string());
            }
            Update::RefreshDom
        }
        _ => Update::DoNothing,
    }
}

/// What has to happen outside the state.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Effect {
    /// Work for a worker; the window shows it as running.
    Job(Box<WsJob>),
    /// Write the workspace.
    Save,
    Copy(String),
    /// A text on the clipboard, and what the window says when it is there ([`crate::ws_copying`]).
    CopySays(String, Words),
    /// A secret on the clipboard: its history does not keep it, and it goes from there after a minute, with "Sign out" and with the window.
    CopySecret(azworkspace_core::secret_stores::Zeroizing<String>),
    /// The secrets that were copied go from the clipboard now.
    ForgetCopied,
    OpenUrl(String),
    /// The folder dialog of the system, for the folder of an azproxy command line.
    PickFolder,
    /// The file dialog of the system, for a `.sdt` file.
    PickSdt,
    /// The folder dialog of the system, for a repository with workflows.
    PickRepository,
    /// The file dialog of the system, for a workflow file.
    PickWorkflow,
    /// The file or the folder dialog of the system, for the field in [`Ws::browsing`].
    Browse(PathKind),
    /// The save dialog of the system for `text`, with `name` as the name of the file.
    SaveAs { name: String, text: String },
    /// The question of the system to the person at this computer (Touch ID, the password), with the reason it shows.
    AskPerson(Words),
    /// The share sheet of the system for a text that is a secret; where none comes up it is copied.
    HandOn(azworkspace_core::secret_stores::Zeroizing<String>),
    /// A line for scripts on stdout.
    Say(String),
}

impl Effect {
    /// Whether it opens a dialog of the system for a file or a folder, or its share sheet.
    const fn is_system_dialog(&self) -> bool {
        match self {
            Effect::PickFolder | Effect::PickSdt | Effect::PickRepository | Effect::PickWorkflow | Effect::Browse(_) | Effect::SaveAs { .. } | Effect::HandOn(_) => true,
            Effect::Job(_) | Effect::Save | Effect::Copy(_) | Effect::CopySays(..) | Effect::CopySecret(_) | Effect::ForgetCopied | Effect::OpenUrl(_) | Effect::AskPerson(_) | Effect::Say(_) => false,
        }
    }
}

/// Seconds since 1970.
pub(crate) fn now() -> u64 {
    azul_appkit::update::unix_now()
}

/// The domain the Names page is about: the open one, else the first.
pub(crate) fn current_domain(ws: &Ws) -> Option<String> {
    ws.domain_open.clone().or_else(|| ws.workspace.domains.first().map(|d| d.name.clone()))
}

pub(crate) fn work(ws: &mut Ws, words: &str, job: WsJob, out: &mut Vec<Effect>) {
    ws.waits_for(&job, Some(words));
    ws.busy = Some(Busy { words: Words::new(words) });
    out.push(Effect::Job(Box::new(job)));
}

/// What a server has to have before work on it can start.
fn what_it_needs(ws: &Ws, server: &str) -> Words {
    let is_ready = ws.workspace.server(server).is_some_and(|entry| entry.key.is_some() && entry.host_key.is_some());
    Words::new(if is_ready { "azworkspace-fix-needs-domain" } else { "azworkspace-fix-needs-key" })
}

/// Installs the mail server on `server`. One that is not locked down is locked down first, and the install goes on after that.
pub(crate) fn install_mail(ws: &mut Ws, server: &str, out: &mut Vec<Effect>) {
    let job = ws_jobs::install_job(ws, server);
    match ws_orders::lock_noted(ws, server) {
        Lock::Open if job.is_some() => ws_orders::before_mail(ws, server.to_string(), out),
        Lock::Open | Lock::Down { .. } => start_or_say(ws, "azworkspace-busy-install", server, job, out),
    }
}

/// Starts `job` on `server`, or says what the server needs first: no button does nothing in silence.
fn start_or_say(ws: &mut Ws, words: &str, server: &str, job: Option<WsJob>, out: &mut Vec<Effect>) {
    match job {
        Some(job) => work(ws, words, job, out),
        None => ws.notice = Some(what_it_needs(ws, server)),
    }
}

/// Opens `url` in the browser. When none opens, the address is told, to open it by hand.
pub(crate) fn open_url(app: &RefAny, url: &str) {
    if azul_appkit::files::open_link(url).is_err() {
        let mut app = app.clone();
        if let Some(mut m) = app.downcast_mut::<Manager>() {
            m.ws.notice = Some(Words::new("azworkspace-browser-not-open").arg("url", url));
        };
    }
}

/// Work without words at the foot: something is kept that nobody waits for. It counts, and it holds the window, as every other work does.
pub(crate) fn work_quietly(ws: &mut Ws, job: WsJob, out: &mut Vec<Effect>) {
    ws.waits_for(&job, None);
    out.push(Effect::Job(Box::new(job)));
}

/// Starts the looks at the versions: the newest published one, and one look at every server that
/// has its key and its confirmed code.
fn look_versions(ws: &mut Ws, out: &mut Vec<Effect>) {
    ws.versions_at = now();
    let job = ws_jobs::releases_job(ws);
    work(ws, "azworkspace-busy-versions", job, out);
    let ids: Vec<String> = ws.workspace.servers.iter().map(|s| s.id.clone()).collect();
    for id in ids {
        if let Some(job) = ws_jobs::facts_job(ws, &id) {
            work(ws, "azworkspace-busy-versions", job, out);
        }
    }
}

/// "Next" on a page of the first setup: what the page needs is kept, then the next page opens.
fn next_page(ws: &mut Ws, out: &mut Vec<Effect>) {
    let page = ws.workspace.onboarding.page;
    match page {
        Page::WebAddress => {
            if let Some(key) = ws_picker::blocked(ws) {
                ws.notice = Some(Words::new(key));
                return;
            }
            let typed = ws.drafts.domain.trim().to_string();
            if typed.is_empty() {
                ws.notice = Some(Words::new("azworkspace-ob-quick-address-empty"));
                return;
            }
            match ws.workspace.add_domain(&typed, &ws.limits) {
                Ok(added) => {
                    ws.workspace.onboarding.domain = added.id.clone();
                    ws.domain_view(&added.id);
                    keep_pick(ws, &added.id);
                    let services = ws.services.clone();
                    work(ws, "azworkspace-busy-who", WsJob::Discover { domain: added.id, services }, out);
                }
                Err(words) => {
                    // the domain was added before (the user went back): it is the one of the setup
                    let id = typed.to_ascii_lowercase();
                    if ws.workspace.domain(&id).is_some() {
                        ws.workspace.onboarding.domain = id.clone();
                        keep_pick(ws, &id);
                    } else {
                        ws.notice = Some(words);
                        return;
                    }
                }
            }
        }
        Page::Server => {
            server_defaults(ws);
            if ws.drafts.server_host.trim().is_empty() {
                ws.notice = Some(Words::new("azworkspace-ssh-host-invalid"));
                return;
            }
            if ws.drafts.server_port.trim().parse::<u16>().is_err() {
                ws.notice = Some(Words::new("azworkspace-ssh-port-invalid"));
                return;
            }
        }
        Page::Key => {
            // Back, another address, Next: the server that was added and never confirmed makes room for the corrected one
            if let Some(id) = ws.workspace.onboarding.server.clone().filter(|id| ws.workspace.server(id).is_some_and(|s| s.host_key.is_none())) {
                if ws.pending_key.is_none() {
                    ws.pending_key = ws.workspace.server(&id).and_then(|s| s.key.clone());
                }
                if ws.drafts.server_host.trim().is_empty() {
                    if let Some(server) = ws.workspace.server(&id).cloned() {
                        (ws.drafts.server_name, ws.drafts.server_host, ws.drafts.server_port, ws.drafts.server_user) = (server.name, server.host, server.port.to_string(), server.user);
                    }
                }
                let _removed = ws.workspace.remove_server(&id);
            }
            if ws.workspace.onboarding.server.is_none() {
                // the server is added with its key and the key it shows is read; the page after is its answer
                submit_server(ws, out);
                if let Some(id) = ws.workspace.servers.last().map(|s| s.id.clone()).filter(|_| ws.notice.is_none()) {
                    ws.workspace.onboarding.server = Some(id);
                } else {
                    return;
                }
            }
        }
        Page::HostCheck | Page::Install => {
            // the lines the domain needs, from what is known of the server now
            let (domain, server) = (ws.workspace.onboarding.domain.clone(), ws.workspace.onboarding.server.clone());
            if let (false, Some(server)) = (domain.is_empty(), server) {
                let _planned = ws.workspace.plan_mail_records(&domain, &server);
                out.push(Effect::Save);
            }
        }
        Page::FirstAddress => {
            // the page after opens when the server has made the mailbox
            first_address(ws, out);
            return;
        }
        Page::Done => {
            ws.onboarding_open = false;
            out.push(Effect::Save);
            return;
        }
        _ => {}
    }
    ws.workspace.onboarding.next();
    if ws.workspace.onboarding.page == Page::Key {
        make_key(ws, out);
    }
    out.push(Effect::Save);
}

/// Starts the job that makes the mailbox of `local@domain` on the server that holds the mail of the
/// domain. Without a server that is ready, the notice says so and the person stays without a mailbox.
pub(crate) fn make_mailbox(ws: &mut Ws, domain: &str, local: &str, asked: Asked, out: &mut Vec<Effect>) {
    if ws.password_runs {
        // its answer is a password that is shown once: a second one would take its place
        ws.notice = Some(Words::new("azworkspace-password-wait"));
        return;
    }
    let job = ws_jobs::mail_server_of(ws, domain).and_then(|server| ws_jobs::mailbox_job(ws, &server, domain, local, asked));
    match job {
        Some(job) => {
            ws.password_runs = true;
            let busy = match asked {
                Asked::Mailbox => "azworkspace-busy-mailbox",
                Asked::NewPassword(_) => "azworkspace-busy-password",
            };
            work(ws, busy, job, out);
        }
        None => ws.notice = Some(Words::new("azworkspace-mailbox-needs-server")),
    }
}

/// Asks for the password of `server`, to sign in with it once and put the key there.
pub(crate) fn ask_password_once(ws: &mut Ws, server: &str) {
    ws.sheet = Sheet::Ssh(crate::ws_sshkeys::SshSheet::Key(crate::ws_key_work::KeySheet::FirstLogin { server: server.to_string() }));
}

/// Runs what a fix says on `server`: the service is started again, the ports are opened, the
/// certificate is asked for, or the install runs again.
fn server_fix(ws: &mut Ws, server: &str, fix: Fix, out: &mut Vec<Effect>) {
    if fix == Fix::AddKey {
        ask_password_once(ws, server);
        return;
    }
    if fix == Fix::InstallAgain {
        install_mail(ws, server, out);
        return;
    }
    let (job, busy) = match fix {
        Fix::OpenPorts => {
            let job = match ws_orders::lock_noted(ws, server) {
                Lock::Down { .. } => ws_orders::open_for(ws, server, ports::mail()),
                Lock::Open => ws_jobs::fix_job(ws, server, fix),
            };
            (job, "azworkspace-busy-fix")
        }
        _ => (ws_jobs::fix_job(ws, server, fix), "azworkspace-busy-fix"),
    };
    start_or_say(ws, busy, server, job, out);
}

/// "Next" on the page of the first address: the person is added and the server makes the mailbox. It is the address of the one who sets the workspace up,
/// and so the owner's, unless they say that it is somebody else's. A mailbox that is made already lets the user go on.
fn first_address(ws: &mut Ws, out: &mut Vec<Effect>) {
    let domain = ws.workspace.onboarding.domain.clone();
    let local = ws.drafts.first_address.split('@').next().unwrap_or_default().trim().to_ascii_lowercase();
    if local.is_empty() {
        ws.notice = Some(Words::new("azworkspace-ob-first-empty"));
        return;
    }
    let made = ws.workspace.person(&format!("{local}@{domain}")).map(Person::has_mailbox);
    match made {
        Some(true) => {
            ws.workspace.onboarding.next();
            out.push(Effect::Save);
            return;
        }
        Some(false) => {}
        None => {
            // whoever sets the workspace up and is in the list without mail gets the address: nobody is there twice
            let mine = ws.workspace.person(&ws.actor()).filter(|person| person.mail.is_none()).map(|person| person.id.clone());
            let added = match mine {
                Some(person) => ws.workspace.give_mail(&person, &local, domain.as_str(), &ws.limits).map(|()| None),
                None => add_whose(ws, Whose::Mine, "", &local, MailDomain::Of(domain.clone())).map(|added| added.notes.into_iter().next()),
            };
            match added {
                Ok(note) => ws.notice = note,
                Err(words) => {
                    ws.notice = Some(words);
                    return;
                }
            }
        }
    }
    ws.workspace.onboarding.first_address.clone_from(&local);
    out.push(Effect::Save);
    make_mailbox(ws, &domain, &local, Asked::Mailbox, out);
}

/// Adds a person. Whoever is added is a member; only the one who made the workspace gets the entry of an owner, their own, and only when the form says
/// that it is theirs. `unless` is what the form says before anything was picked.
fn add_whose(ws: &mut Ws, unless: Whose, name: &str, local: &str, domain: MailDomain) -> Outcome<Added> {
    match crate::ws_people::whose(ws, unless) {
        Whose::Mine => ws.workspace.add_maker_with_mail(name, local, domain, &ws.limits),
        Whose::SomebodyElse => ws.workspace.add_person_with_mail(name, local, domain, Role::Member, &ws.limits),
    }
}

/// What the user chose on page 1 is kept with the domain: the company that looks after it, or that
/// the lines are copied by hand.
fn keep_pick(ws: &mut Ws, domain: &str) {
    let (provider, path) = match ws.onboard.picker.pick {
        Some(Pick::Provider(id)) => (presets::by_id(id).map(|p| p.name.to_string()), None),
        Some(Pick::Advanced) => (None, Some(ConnectPath::Checklist)),
        None => (None, None),
    };
    let before = crate::ws_cloudflare::company_of(ws, domain);
    if let Some(entry) = ws.workspace.domain_mut(domain) {
        if provider.is_some() {
            entry.provider = provider;
        }
        if let Some(path) = path {
            entry.path = path;
        }
    }
    if before != crate::ws_cloudflare::company_of(ws, domain) {
        crate::ws_cloudflare::company_changed(ws, domain);
    }
}

/// The two parts of a typed address. A whole one says its domain itself; without a domain it waits for one (`ws_half`).
fn address_of<'a>(ws: &Ws, typed: &'a str) -> (&'a str, MailDomain) {
    match MailDomain::typed(typed) {
        (local, MailDomain::NotChosen) => (local, person_domain(ws).map_or(MailDomain::NotChosen, MailDomain::Of)),
        whole => whole,
    }
}

/// The press asked for a mailbox: where all is ready for one, it is made.
fn mailbox_if_ready(ws: &mut Ws, person: String, out: &mut Vec<Effect>) {
    if let Some(Stand::Asks(half::Press::MakeMailbox(person))) = ws.workspace.stand(&Thing::Address(person)) {
        mailbox_of(ws, &person, out);
    }
}

/// Starts the job that makes the mailbox of a person (the id or the address) whose address has its domain.
fn mailbox_of(ws: &mut Ws, person: &str, out: &mut Vec<Effect>) {
    let mail = ws.workspace.people.iter().find(|one| one.is(person)).and_then(|one| one.mail.as_ref());
    if let Some((domain, local)) = mail.and_then(|mail| Some((mail.domain.name()?.to_string(), mail.local_part.clone()))) {
        make_mailbox(ws, &domain, &local, Asked::Mailbox, out);
    }
}

/// The name the key of the server being added is kept under.
fn key_label(ws: &Ws) -> String {
    let (name, address) = if ws.onboarding_open { (&ws.drafts.server_name, &ws.drafts.server_host) } else { (&ws.vm.typed.name, &ws.vm.typed.address) };
    let base = if name.trim().is_empty() { address.trim() } else { name.trim() };
    if base.is_empty() { "server".to_string() } else { base.to_string() }
}

/// The port and the user of most servers, where nothing was typed.
fn server_defaults(ws: &mut Ws) {
    if ws.drafts.server_port.is_empty() {
        ws.drafts.server_port = "22".to_string();
    }
    if ws.drafts.server_user.is_empty() {
        ws.drafts.server_user = "root".to_string();
    }
}

/// What the person wants is kept, and the sidebar lists what fits it.
fn set_wants(ws: &mut Ws, wants: Wants, out: &mut Vec<Effect>) {
    out.push(Effect::Say(format!("AZWORKSPACE_WANTS {}", wants.names())));
    ws.workspace.wants = wants;
    ws.listed = crate::ws_shown::Listed::default();
    out.push(Effect::Save);
}

/// The server of the first setup needs a key. The app makes it without a question, when the person may have one made and nothing has to be proven for it first.
pub(crate) fn make_key(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.pending_key.is_none() && crate::ws_rights::by_itself(ws, &Act::MakeKey) {
        start_key(ws, out);
    }
}

fn start_key(ws: &mut Ws, out: &mut Vec<Effect>) {
    // the key that was made before the app was closed or somebody signed out may be at the provider already: it is the one
    if let Some(kept) = ws.workspace.onboarding.typed.key.clone().filter(|_| ws.pending_key.is_none()) {
        ws.pending_key = Some(kept);
        return;
    }
    match ws.key_work {
        KeyWork::Making => return,
        KeyWork::Idle => ws.key_work = KeyWork::Making,
    }
    let job = WsJob::MakeKey { label: key_label(ws), keyring: ws.services.keyring_for_jobs() };
    work(ws, "azworkspace-busy-key", job, out);
}

/// The first setup: the server is added, with its key, and the key it shows is read.
fn submit_server(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Some(key) = ws.pending_key.clone() else {
        ws.notice = Some(Words::new("azworkspace-server-needs-key"));
        return;
    };
    let Ok(port) = ws.drafts.server_port.trim().parse::<u16>() else {
        ws.notice = Some(Words::new("azworkspace-ssh-port-invalid"));
        return;
    };
    let new = azworkspace_core::admin_model::NewServer {
        name: ws.drafts.server_name.clone(),
        host: ws.drafts.server_host.clone(),
        port,
        user: ws.drafts.server_user.clone(),
        roles: vec![ServerRole::Mail],
    };
    match ws.workspace.add_server(new, &ws.limits) {
        Ok(added) => {
            let known_hosts = ws.known_hosts();
            let services = ws.services.clone();
            let (host, port, name) = match ws.workspace.server_mut(&added.id) {
                Some(entry) => {
                    entry.key = Some(key.clone());
                    (entry.host.clone(), entry.port, entry.name.clone())
                }
                None => return,
            };
            crate::ws_sshkeys::server_has(ws, &key, &name);
            ws.pending_key = None;
            // what was typed stays: a wrong address is corrected on the page before
            ws.sheet = Sheet::None;
            ws.server_open = Some(added.id.clone());
            ws.notice = added.notes.into_iter().next();

            out.push(Effect::Save);
            work(ws, "azworkspace-busy-server", WsJob::ScanHostKey { server: added.id, host, port, known_hosts, services }, out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// "Save" of the form of a server that is in the list. Another address is asked for its host key, like a new server.
fn change_server(ws: &mut Ws, out: &mut Vec<Effect>) {
    let Sheet::ChangeServer { id } = ws.sheet.clone() else { return };
    let Ok(port) = ws.drafts.server_port.trim().parse::<u16>() else {
        ws.notice = Some(Words::new("azworkspace-ssh-port-invalid"));
        return;
    };
    let drafts = &ws.drafts;
    let before = ws.workspace.server(&id).map(|server| (server.host.clone(), server.port));
    match ws.workspace.change_server(&id, &drafts.server_name, &drafts.server_host, port, &drafts.server_user, &ws.limits) {
        Ok(moved) => {
            ws.close_sheet();
            if let Some((host, port)) = before.filter(|_| moved) {
                if let Err(words) = azworkspace_core::ssh::unpin(&ws.known_hosts(), &host, port) {
                    ws.notice = Some(words);
                }
            }
            out.push(Effect::Save);
            if let (true, Some(job)) = (moved, crate::ws_jobs::check_job(ws, &id)) {
                work(ws, "azworkspace-busy-server", job, out);
            }
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// The domain a new person gets the address at: the picked one, else the first whose mail works, else the first.
pub(crate) fn person_domain(ws: &Ws) -> Option<String> {
    let domains = &ws.workspace.domains;
    let picked = ws.drafts.person_domain.as_ref().filter(|name| domains.iter().any(|d| d.name == **name)).cloned();
    picked.or_else(|| domains.iter().find(|d| d.mail_server.is_some()).or_else(|| domains.first()).map(|d| d.name.clone()))
}

/// Starts the reading of the lines of `domain` from DNS.
fn look_at(ws: &mut Ws, domain: &str, out: &mut Vec<Effect>) {
    if let Some(job) = look_job(ws, domain) {
        work(ws, "azworkspace-busy-names", job, out);
    }
}

/// The job that reads the lines of `domain` back from DNS, asking whom the page says (the zone's
/// own name servers, a public resolver, or the one server typed). `None` when there is nothing to
/// read, or when the server typed is no address (the notice says so).
pub(crate) fn look_job(ws: &mut Ws, domain: &str) -> Option<WsJob> {
    let entry = ws.workspace.domain(domain)?;
    if entry.records.is_empty() {
        return None;
    }
    let records = entry.records.clone();
    let (ask, typed) = {
        let view = ws.domain_view(domain);
        (view.ask, ws.drafts.name_server.trim().to_string())
    };
    let source = match ask {
        Ask::ZoneServers => CheckSource::ZoneServers,
        Ask::Public => CheckSource::PublicResolvers,
        Ask::OneServer => {
            let (addresses, problems) = zone_net::parse_named(&typed);
            if addresses.is_empty() {
                ws.notice = Some(problems.into_iter().next().unwrap_or_else(|| Words::new("azworkspace-adv-server-invalid").arg("text", &typed)));
                return None;
            }
            CheckSource::Named(addresses)
        }
    };
    let ptr = reverse_name_of(domain, &records);
    let services = ws.services.clone();
    Some(WsJob::Look { domain: domain.to_string(), records, source, ptr, services })
}

/// The reverse name to look at with the lines: the address of the mail host, which has to point
/// back to the mail host.
fn reverse_name_of(domain: &str, records: &[Expected]) -> Option<PtrSpec> {
    let host = dns_records::mail_host(domain);
    let address = records.iter().find(|r| r.fqdn == host && matches!(r.kind, Kind::A | Kind::Aaaa))?;
    Some(PtrSpec::new(&address.value, &host))
}

/// Writes the lines of `domain` with the key of its card. Records of the person that a move of the mail was agreed for go with the others.
fn write_lines(ws: &mut Ws, domain: String, in_the_way: InTheWay, out: &mut Vec<Effect>) {
    let records = ws.workspace.lines_to_have(&domain);
    let moves = ws.workspace.domain(&domain).map(|d| d.mail_move).unwrap_or_default();
    let in_the_way = match (in_the_way, moves) {
        (InTheWay::Leave, dns_records::MailMove::Now) => InTheWay::LeaveAndMoveMail,
        (InTheWay::Replace, dns_records::MailMove::Now) => InTheWay::ReplaceAndMoveMail,
        (asked @ (InTheWay::Leave | InTheWay::LeaveAndMoveMail | InTheWay::Replace | InTheWay::ReplaceAndMoveMail), _) => asked,
    };
    match ws_cloudflare::token(ws, &domain) {
        Ok(_) if records.is_empty() => ws.notice = Some(Words::new("azworkspace-names-no-lines")),
        Ok((company, token)) => {
            let services = ws.services.clone();
            work(ws, "azworkspace-busy-cf", WsJob::CfWrite { domain, company, token, records, in_the_way, services }, out);
            ws_cloudflare::name_company(ws, company);
        }
        Err(words) => ws.domain_view(&domain).cf = Cf::Problem(words),
    }
}

/// The text of the lines of a domain for a copy button.
fn lines_of(ws: &Ws, domain: &str) -> Vec<azworkspace_core::dns_records::Expected> {
    ws.workspace.records_to_have(domain).into_iter().map(|(_, record)| record).collect()
}

/// Whether the app makes this repair on the server itself.
const fn repairs_server(fix: Fix) -> bool {
    matches!(fix, Fix::RestartService | Fix::OpenPorts | Fix::GetCertificate | Fix::InstallAgain | Fix::AddKey)
}

/// Whether pressing the line `id` changes something on servers. The others open the page of the line.
pub(crate) fn repairs(ws: &Ws, id: &str) -> bool {
    ws.lines().iter().filter(|line| line.id == id).any(|line| match (&line.place, line.fix) {
        (crate::ws_lines::Place::Server(_), Some(fix)) => repairs_server(fix),
        (crate::ws_lines::Place::Network(_), Some(fix)) => fix == Fix::SendAgain,
        _ => false,
    })
}

/// Opens what a line is about. A fix the app can run is started; one only the server's company can
/// make has no button, so it only opens the page.
fn fix(ws: &mut Ws, id: &str, out: &mut Vec<Effect>) {
    let Some(line) = ws.lines().into_iter().find(|l| l.id == id) else {
        return;
    };
    match &line.place {
        crate::ws_lines::Place::Domain(name) => {
            ws.open_section(Section::Domains);
            ws.tab = 1;
            ws_cloudflare::open(ws, Some(name.clone()));
            if line.fix == Some(Fix::AddDnsRecords) {
                look_at(ws, name, out);
            }
        }
        crate::ws_lines::Place::Server(server) => match line.fix {
            Some(fix) if repairs_server(fix) => {
                let server = server.clone();
                server_fix(ws, &server, fix, out);
            }
            _ => ws.show_server(server, ServerTab::State),
        },
        crate::ws_lines::Place::Programs(server) => ws.show_server(server, ServerTab::Programs),
        crate::ws_lines::Place::Mail => ws.open_section(Section::Mail),
        crate::ws_lines::Place::Updates => crate::ws_host_fleet::open_view(ws, crate::ws_nav::View::Apps),
        crate::ws_lines::Place::Page(id) => {
            ws.open_section(Section::Pages);
            ws.pages_ui.page = Some(id.clone());
        }
        crate::ws_lines::Place::Alerts => {
            ws.open_section(Section::Overview);
            show_view(ws, crate::ws_monitor::tab_of(Section::Overview, crate::ws_nav::View::Alerts).unwrap_or(0));
        }
        crate::ws_lines::Place::Runners => ws.open_view(Section::Runners, crate::ws_nav::View::Runners),
        crate::ws_lines::Place::Fleet => crate::ws_host_fleet::open(ws),
        crate::ws_lines::Place::Network(id) => crate::ws_host_fleet::reduce(ws, crate::ws_fleet::FleetAct::Publish(id.clone()), out),
        crate::ws_lines::Place::People => ws.open_section(Section::People),
        crate::ws_lines::Place::Group(id) => crate::ws_groups::show(ws, id),
        crate::ws_lines::Place::Backup => crate::ws_recovery::to_backup(ws, out),
        crate::ws_lines::Place::Recovery(_) => out.extend(reduce(ws, Act::Recovery(crate::ws_recovery::RecoveryAct::Open))),
        crate::ws_lines::Place::NewKey => crate::ws_new_key::reduce(ws, crate::ws_new_key::NewKeyAct::Open, out),
        crate::ws_lines::Place::OldKeys => out.extend(reduce(ws, Act::OldKeys(crate::ws_old_keys::OldKeysAct::Open))),
    }
}

/// Shows the view `index` of the open section (the last one when there are fewer). A view that looks again when it is
/// opened starts over.
fn show_view(ws: &mut Ws, index: usize) {
    ws.tab = index.min(ws.views().len().saturating_sub(1));
    // A file belongs to the page it was made of.
    ws.monitor.export = None;
    ws.readable = Field::None;
    match ws.view() {
        crate::ws_nav::View::Sync => ws.sync.at = 0,
        crate::ws_nav::View::Runs => crate::ws_runs::opened(ws),
        // what is wrong comes first, whatever was open the last time
        crate::ws_nav::View::Alerts => ws.monitor.alerts = crate::ws_monitor::AlertsUi::default(),
        _ => {}
    }
}

/// `act` on the state. Returns what has to happen outside it.
#[allow(clippy::too_many_lines)] // one match: a button, its effect
pub(crate) fn reduce(ws: &mut Ws, act: Act) -> Vec<Effect> {
    let mut out = Vec::new();
    // the timer of the monitor is no act of the user: it leaves what was last said where it is
    let by_timer = matches!(act, Act::Monitor(crate::ws_monitor::MonitorAct::Tick) | Act::Vm(crate::ws_vm_picker::VmAct::Load | crate::ws_vm_picker::VmAct::LookNames) | Act::Deploy(crate::ws_deploy::DeployAct::Look | crate::ws_deploy::DeployAct::LookFolder) | Act::Site(crate::ws_site::SiteAct::Look) | Act::Times(crate::ws_times::TimesAct::Look) | Act::Mesh(crate::ws_mesh::MeshAct::Look) | Act::Runs(crate::ws_runs::RunsAct::Look) | Act::PageConnect(crate::ws_connect::ConnectAct::Poll) | Act::Requests(crate::ws_requests::RequestsAct::LookAgain) | Act::Team(crate::ws_team::TeamAct::Look));
    if !by_timer && !matches!(&act, Act::Buy(buy) if buy.by_timer()) {
        ws.notice = None;
    }
    if !ws.has_sign_in() {
        crate::ws::sample_maker(&mut ws.workspace);
    }
    if let Some(words) = crate::ws_rights::refused(ws, &act) {
        // a look that comes by itself is no press: nobody is told
        if !by_timer {
            ws.notice = Some(words);
        }
        return out;
    }
    if ws_proof::pass(ws, &act, &mut out) == ws_proof::Gate::Shut {
        return out;
    }
    let page_before = ws.workspace.onboarding.page;
    match act {
        Act::Open(section) => {
            ws.open_section(section);
            if section == Section::Servers {
                ws.server_open = None;
            }
            // the first view may be one that is not listed for this person
            ws.tab = crate::ws_shown::first_view(ws, section);
            out.push(Effect::Say(format!("AZWORKSPACE_SECTION {}", section.name())));
        }
        Act::OpenView(section, index) => {
            ws.open_section(section);
            show_view(ws, index);
            if ws.view() == crate::ws_nav::View::Keys {
                crate::ws_sshkeys::opened(ws, &mut out);
            }
            out.push(Effect::Say(format!("AZWORKSPACE_SECTION {}", section.name())));
            out.push(Effect::Say(format!("AZWORKSPACE_TAB {} {}", section.name(), ws.tab)));
        }
        Act::Start(step) => {
            let (section, view) = step.place();
            ws.open_section(section);
            let index = ws.views().iter().position(|v| *v == view).unwrap_or(0);
            show_view(ws, index);
            match step {
                crate::ws_guide::Step::Website | crate::ws_guide::Step::Files | crate::ws_guide::Step::People | crate::ws_guide::Step::Ci | crate::ws_guide::Step::Domain => {}
                crate::ws_guide::Step::Email => {
                    // the mail was set up once and its server is gone: from the first page, not from "Email is ready"
                    if ws.workspace.onboarding.finished {
                        out.extend(reduce(ws, Act::StartAgain));
                    }
                    out.extend(reduce(ws, Act::Resume));
                }
                crate::ws_guide::Step::Join => out.extend(reduce(ws, Act::Team(crate::ws_team::TeamAct::OpenJoin))),
                crate::ws_guide::Step::Server => {
                    crate::ws_vm_picker::open(ws, None, &mut out);
                }
                crate::ws_guide::Step::Database => {
                    let form = crate::ws_databases::DatabasesAct::Sheet(crate::ws_databases::DatabaseSheet::Add);
                    crate::ws_host_databases::reduce(ws, form, &mut out);
                }
            }
            out.push(Effect::Say(format!("AZWORKSPACE_START {}", step.name())));
        }
        Act::Want(want) => {
            if ws.workspace.wants.is_open() {
                let wanting = ws.wanting.toggled(want);
                match want {
                    // no answer among others: nothing is left to ask
                    Want::Everything => {
                        ws.wanting = Wants::default();
                        set_wants(ws, wanting, &mut out);
                    }
                    Want::Office | Want::Team | Want::Website | Want::Software | Want::Companies => ws.wanting = wanting,
                }
            } else {
                // the last one stays: without an answer the question would come back
                let wants = ws.workspace.wants.toggled(want);
                if !wants.is_open() {
                    set_wants(ws, wants, &mut out);
                }
            }
        }
        Act::Wanted => {
            let wants = std::mem::take(&mut ws.wanting);
            if !wants.is_open() {
                set_wants(ws, wants, &mut out);
            }
        }
        Act::KeyMore => ws.key_more = ws.key_more.other(),
        Act::Unfold(part) => {
            if !ws.unfolded.remove(&part) {
                ws.unfolded.insert(part);
            }
        }
        Act::CheckNow => {
            let names: Vec<String> = ws.workspace.domains.iter().map(|d| d.name.clone()).collect();
            for name in names {
                look_at(ws, &name, &mut out);
            }
            let servers: Vec<String> = ws.workspace.servers.iter().map(|s| s.id.clone()).collect();
            for id in servers {
                let job = crate::ws_jobs::check_job(ws, &id);
                start_or_say(ws, "azworkspace-busy-server", &id, job, &mut out);
            }
            if out.is_empty() && ws.notice.is_none() {
                ws.notice = Some(Words::new("azworkspace-overview-empty"));
            }
        }
        Act::Reveal(field) => ws.readable = if ws.readable == field { Field::None } else { field },
        Act::Browse(field, pick) => {
            ws.browsing = Some(field);
            out.push(Effect::Browse(pick));
        }
        Act::TakeFolder(field, folder) => ws.keep_draft(&field, &folder),
        Act::CloseSheet => {
            ws.close_sheet();
        }
        Act::Flow(act) => crate::ws_flow::reduce(ws, act, &mut out),
        Act::Half(act) => crate::ws_half::reduce(ws, act, &mut out),
        Act::Fix(id) => fix(ws, &id, &mut out),
        Act::Dismiss => {}
        Act::Own(address) => ws.own(address.as_deref(), &mut out),
        Act::Recovery(act) => crate::ws_recovery::reduce(ws, act, &mut out),
        Act::OldKeys(act) => crate::ws_old_keys::reduce(ws, act, &mut out),
        Act::Team(act) => crate::ws_team::reduce(ws, act, &mut out),
        Act::Sync(act) => crate::ws_sync::reduce(ws, act, &mut out),
        Act::Mail(act) => crate::ws_mail_work::reduce(ws, act, &mut out),
        Act::Drive(act) => crate::ws_drive::reduce(ws, act, &mut out),
        Act::GroupsFile(act) => crate::ws_groups_file::reduce(ws, act, &mut out),
        Act::People(act) => crate::ws_groups::reduce(ws, act, &mut out),
        Act::Runners(act) => crate::ws_host_runners::reduce(ws, act, &mut out),
        Act::Pages(act) => crate::ws_host_pages::reduce(ws, act, &mut out),
        Act::Vm(act) => crate::ws_vm_picker::reduce(ws, act, &mut out),
        Act::Upgrade(act) => crate::ws_upgrade::reduce(ws, act, &mut out),
        Act::Move(act) => crate::ws_move_dns::reduce(ws, act, &mut out),
        Act::Buy(act) => crate::ws_buy::reduce(ws, act, &mut out),
        Act::Secrets(act) => crate::ws_secrets::reduce(ws, act, &mut out),
        Act::Runs(act) => crate::ws_runs::reduce(ws, act, &mut out),
        Act::Ci(act) => crate::ws_ci::reduce(ws, act, &mut out),
        Act::Ssh(act) => crate::ws_sshkeys::reduce(ws, act, &mut out),
        Act::Monitor(act) => crate::ws_monitor::reduce(ws, act, &mut out),
        Act::Programs(act) => crate::ws_host_programs::reduce(ws, act, &mut out),
        Act::Networks(act) => crate::ws_host_networks::reduce(ws, act, &mut out),
        Act::Databases(act) => crate::ws_host_databases::reduce(ws, act, &mut out),
        Act::Site(act) => crate::ws_host_site::reduce(ws, act, &mut out),
        Act::Password(act) => crate::ws_password::reduce(ws, act, &mut out),
        Act::Access(act) => crate::ws_access::reduce(ws, act, &mut out),
        Act::Times(act) => crate::ws_host_times::reduce(ws, act, &mut out),
        Act::Deploy(act) => crate::ws_host_deploy::reduce(ws, act, &mut out),
        Act::Mesh(act) => crate::ws_host_mesh::reduce(ws, act, &mut out),
        Act::NewSite(act) => crate::ws_host_newsite::reduce(ws, act, &mut out),
        Act::File(act) => crate::ws_host_openfile::reduce(ws, act, &mut out),
        Act::Fleet(act) => crate::ws_host_fleet::reduce(ws, act, &mut out),
        Act::Login(act) => crate::ws_host_login::reduce(ws, act, &mut out),
        Act::Person(act) => crate::ws_person_ui::reduce(ws, act, &mut out),
        Act::PageConnect(act) => crate::ws_host_connect::reduce(ws, act, &mut out),
        Act::Zone(act) => crate::ws_host_zone::reduce(ws, act, &mut out),
        Act::Requests(act) => crate::ws_host_requests::reduce(ws, act, &mut out),
        Act::AddDomain => {
            let typed = ws.drafts.domain.trim().to_string();
            match ws.workspace.add_domain(&typed, &ws.limits) {
                Ok(added) => {
                    ws.drafts.domain.clear();
                    ws_cloudflare::open(ws, Some(added.id.clone()));
                    ws.domain_view(&added.id);
                    ws.tab = 1;
                    ws.notice = added.notes.into_iter().next();
                    let services = ws.services.clone();
                    work(ws, "azworkspace-busy-who", WsJob::Discover { domain: added.id.clone(), services }, &mut out);
                    let _led = crate::ws_half::arrived(ws, &crate::ws_half::Supply::Domain(added.id), &mut out); // drop: without an errand its own page stays
                    out.push(Effect::Save);
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        Act::OpenDomain(name) => {
            ws_cloudflare::open(ws, Some(name.clone()));
            ws.tab = 1;
            let known = ws.domain_view_of(&name).is_some_and(|v| v.discovery.is_some());
            if !known {
                let services = ws.services.clone();
                work(ws, "azworkspace-busy-who", WsJob::Discover { domain: name, services }, &mut out);
            }
        }
        Act::BackToDomains => {
            ws_cloudflare::open(ws, None);
            ws.tab = 0;
        }
        Act::Discover(name) => {
            let services = ws.services.clone();
            work(ws, "azworkspace-busy-who", WsJob::Discover { domain: name, services }, &mut out);
        }
        Act::ConnectAt(name) => {
            let spec = ws.workspace.domain(&name).map(|d| MailSpec {
                domain: d.name.clone(),
                server_ip: d.mail_server.as_deref().and_then(|id| ws.workspace.server(id)).and_then(|s| s.ipv4.clone()),
                dkim: d.dkim.clone(),
                dmarc: d.dmarc,
            });
            let found = ws.domain_view_of(&name).and_then(|v| v.discovery.clone());
            match (spec, found) {
                // the link has no place for the part of a relay in the SPF line: the lines one by one are the way then
                (Some(spec), Some(found))
                    if ws.domain_view_of(&name).is_some_and(|v| v.connect_offered()) && ws.workspace.domain(&name).is_some_and(|d| d.spf_include.is_none()) =>
                {
                    let services = ws.services.clone();
                    let mail = ws.workspace.domain(&name).map(|d| d.mail_move).unwrap_or_default();
                    work(ws, "azworkspace-busy-link", WsJob::ApplyLink { domain: name, discovery: Box::new(found), spec, mail, services }, &mut out);
                }
                _ => ws.domain_view(&name).advanced = true,
            }
        }
        Act::Advanced(name, on) => ws.domain_view(&name).advanced = on,
        Act::LinesAs(name, lines) => ws.domain_view(&name).lines = lines,
        Act::AskWho(name, ask) => ws.domain_view(&name).ask = ask,
        Act::CopyRow(name, index) => {
            if let Some(record) = lines_of(ws, &name).get(index) {
                out.push(Effect::Copy(ws_dns::row_text(record)));
                out.push(Effect::Say(format!("AZWORKSPACE_COPIED row {index} of {name}")));
            }
        }
        Act::CopyAll(name) => {
            let text = ws_dns::table_text(&name, &lines_of(ws, &name));
            if ws.phone {
                ws.sheet = Sheet::Text { title: "azworkspace-adv-sheet-lines", text: text.clone(), name: name.clone() };
            }
            out.push(Effect::Copy(text));
            out.push(Effect::Say(format!("AZWORKSPACE_COPIED all of {name}")));
        }
        Act::CopyZone(name) => {
            let text = ws_dns::zone_file(&name, &lines_of(ws, &name));
            if ws.phone {
                ws.sheet = Sheet::Text { title: "azworkspace-adv-sheet-zone", text: text.clone(), name: name.clone() };
            }
            out.push(Effect::Copy(text));
            out.push(Effect::Say(format!("AZWORKSPACE_COPIED zone of {name}")));
        }
        Act::SaveZone(name) => {
            let text = ws_dns::zone_file(&name, &lines_of(ws, &name));
            out.push(Effect::SaveAs { name: advanced::zone_file_name(&name), text });
        }
        Act::LookNow(name) => look_at(ws, &name, &mut out),
        Act::CheckLines(name) => {
            if ws.phone && ws.domain_view(&name).advanced {
                ws.sheet = Sheet::Check { domain: name.clone() };
            }
            look_at(ws, &name, &mut out);
        }
        Act::OpenUrl(url) => out.push(Effect::OpenUrl(url)),
        Act::AddServerSheet => crate::ws_vm_picker::open(ws, None, &mut out),
        Act::KeySheet => ws.sheet = Sheet::Key,
        Act::UseKey => {
            // the typed text moves into the job and is wiped when the job lets it go
            let pasted = Secret::from_string(std::mem::take(&mut ws.drafts.key_text));
            if pasted.expose().trim().is_empty() {
                ws.notice = Some(Words::new("azworkspace-server-key-empty"));
            } else {
                let job = WsJob::ImportKey { label: key_label(ws), pasted, keyring: ws.services.keyring_for_jobs() };
                work(ws, "azworkspace-busy-key", job, &mut out);
            }
        }
        Act::MakeKey => start_key(ws, &mut out),
        Act::SubmitServer => submit_server(ws, &mut out),
        Act::ConfirmHostKey => {
            if let Sheet::HostKey { host, port, key, changed: false } = ws.sheet.clone() {
                if let Some(id) = ws.workspace.servers.iter().find(|s| s.host == host && s.port == port).map(|s| s.id.clone()) {
                    let job = WsJob::PinHostKey { server: id, known_hosts: ws.known_hosts(), key };
                    work(ws, "azworkspace-busy-pin", job, &mut out);
                } else {
                    // it left the list, or got another address, while the question stood there
                    ws.sheet = Sheet::None;
                    ws.notice = Some(Words::new("azworkspace-hostkey-server-gone").arg("host", host));
                }
            }
        }
        Act::RefuseHostKey => {
            if let Sheet::HostKey { host, port, .. } = ws.sheet.clone() {
                if let Some(id) = ws.workspace.servers.iter().find(|s| s.host == host && s.port == port).map(|s| s.id.clone()) {
                    if crate::ws_vm_picker::not_mine(ws, &id, &mut out) {
                        return out;
                    }
                    let _removed = ws.workspace.remove_server(&id);
                    out.push(Effect::Save);
                }
            }
            ws.sheet = Sheet::None;
            if ws.onboarding_open {
                ws.workspace.onboarding.server = None;
                ws.workspace.onboarding.go_to(Page::Server);
            }
        }
        Act::OpenServer(id) => {
            ws.show_server(&id, ServerTab::State);
            // whether the server was ordered here is in the journal of the orders
            if !ws.vm.loaded {
                crate::ws_vm_picker::reduce(ws, crate::ws_vm_picker::VmAct::Load, &mut out);
            }
        }
        Act::DropKey => {
            // "Add server" has the key of the app waiting beside the pasted one; the key of the first setup is not its to drop
            if !ws.onboarding_open {
                ws.vm.pasted = None;
                return out;
            }
            ws.sheet = Sheet::None;
            ws.pending_key = None;
            ws.workspace.onboarding.typed.key = None;
            // "Add server" has the key of its flow
            if ws.onboarding_open {
                make_key(ws, &mut out);
            }
        }
        Act::BackToServers => ws.server_open = None,
        Act::ServerTab(tab) => ws.show_server_tab(tab),
        Act::ServersOf(shows) => ws.servers_ui.shows = shows,
        Act::CopyText(text) => out.push(Effect::Copy(text)),
        Act::CopyPassword => {
            if let Sheet::Password { password, .. } = &ws.sheet {
                out.push(Effect::CopySecret(azworkspace_core::secret_stores::Zeroizing::new(password.clone())));
            }
        }
        Act::Next => next_page(ws, &mut out),
        Act::Back => ws.workspace.onboarding.back(),
        Act::Stop => {
            ws.workspace.onboarding.stop();
            ws.onboarding_open = false;
            ws.section = Section::Overview;
            ws.tab = 0;
            out.push(Effect::Save);
        }
        Act::Resume => {
            ws.workspace.onboarding.stopped = false;
            ws.onboarding_open = true;
            ws.bring_typed_server();
            server_defaults(ws);
            // the key the server shows is asked for in memory only: after a restart it is read again
            if let Some(job) = ws.workspace.onboarding.server.clone().filter(|_| ws.workspace.onboarding.page == Page::Fingerprint).and_then(|id| crate::ws_jobs::check_job(ws, &id)) {
                work(ws, "azworkspace-busy-server", job, &mut out);
            }
        }
        Act::StartAgain => {
            ws.workspace.onboarding.restart();
            for draft in [&mut ws.drafts.server_name, &mut ws.drafts.server_host, &mut ws.drafts.server_port, &mut ws.drafts.server_user] {
                draft.clear();
            }
            ws.pending_key = None;
            ws.onboard = crate::ws_onboard::Transient::default();
            ws.onboarding_open = true;
            out.push(Effect::Save);
        }
        Act::GoTo(page) => ws.workspace.onboarding.go_to(page),
        Act::CfCheck(domain) => {
            match ws_cloudflare::token(ws, &domain) {
                Ok((company, token)) => {
                    let services = ws.services.clone();
                    work(ws, "azworkspace-busy-cf", WsJob::CfCheck { domain, company, token, services }, &mut out);
                    ws_cloudflare::name_company(ws, company);
                }
                Err(words) => ws.domain_view(&domain).cf = Cf::Problem(words),
            }
        }
        // a button that is drawn before the field changed may still be pressed
        Act::CfWrite { domain, .. } if !ws.domain_view_of(&domain).is_some_and(ws_cloudflare::may_write) => ws.notice = Some(Words::new("azworkspace-cf-need-check")),
        Act::CfWrite { domain, in_the_way } => write_lines(ws, domain, in_the_way, &mut out),
        Act::MoveMail(domain) => match ws.workspace.move_mail(&domain) {
            Err(words) => ws.notice = Some(words),
            Ok(()) => {
                out.push(Effect::Save);
                // the lines to copy and the page of the company have the mail in them from now on; where the app has a key it writes them
                if ws.domain_view_of(&domain).is_some_and(ws_cloudflare::may_write) {
                    write_lines(ws, domain, InTheWay::ReplaceAndMoveMail, &mut out);
                } else if ws.domain_view_of(&domain).is_some_and(|view| view.connect_offered()) {
                    out.extend(reduce(ws, Act::ConnectAt(domain)));
                }
            }
        },
        Act::CfKeep(domain) if !ws.domain_view_of(&domain).is_some_and(ws_cloudflare::may_write) => ws.notice = Some(Words::new("azworkspace-cf-need-check")),
        Act::CfKeep(domain) => match ws_cloudflare::token(ws, &domain) {
            Ok((company, ws_cloudflare::KeyFrom::Typed(typed))) => {
                let services = ws.services.clone();
                work(ws, "azworkspace-busy-zone-key", WsJob::CfKeep { domain, company, typed, services }, &mut out);
            }
            // a button from before: the field is empty by now, and the saved key is in use
            Ok((_, ws_cloudflare::KeyFrom::Saved(_))) => {}
            Err(words) => ws.notice = Some(words),
        },
        Act::CfForget(domain) => {
            ws.drafts.cf_token = ws_cloudflare::PastedKey::None;
            let view = ws.domain_view(&domain);
            view.cf = Cf::Idle;
            view.cf_key = ws_cloudflare::KeyCheck::Open;
        }
        Act::QuickAddress => {
            let typed = ws.drafts.domain.trim().to_ascii_lowercase();
            if typed.is_empty() {
                ws.onboard.quick = crate::ws_onboard::Quick::Problem(Words::new("azworkspace-ob-quick-address-empty"));
            } else {
                ws.onboard.quick = crate::ws_onboard::Quick::Running;
                let services = ws.services.clone();
                work(ws, "azworkspace-busy-who", WsJob::Identify { typed, services }, &mut out);
            }
        }
        Act::Pick(pick) => ws.onboard.picker.pick = Some(pick),
        Act::NoDomain => {
            ws.onboard.picker.mode = Mode::NoDomain;
            ws.notice = None;
        }
        Act::BackToList => {
            ws.onboard.picker.mode = Mode::List;
            ws.notice = None;
        }
        Act::CheckName => {
            let name = ws.drafts.idea.trim().to_ascii_lowercase();
            if name.is_empty() {
                ws.notice = Some(Words::new("azworkspace-name-empty"));
            } else {
                ws.notice = None;
                let services = ws.services.clone();
                work(ws, "azworkspace-busy-who", WsJob::Available { name, services }, &mut out);
            }
        }
        Act::SelectName(name) => ws.onboard.picker.chosen_name = Some(name),
        Act::OpenSeller { url, name } => {
            ws.onboard.picker.begin_wait(&name, now());
            out.push(Effect::OpenUrl(url));
        }
        Act::Bought(name) => ws.onboard.picker.begin_wait(&name, now()),
        Act::WaitLook => {
            if let Some(name) = ws.onboard.picker.wait.as_ref().map(|w| w.name.clone()) {
                let services = ws.services.clone();
                work(ws, "azworkspace-busy-who", WsJob::Wait { name, services }, &mut out);
            }
        }
        Act::WaitYes => {
            if let Some(facts) = ws.onboard.picker.wait.as_mut().and_then(|w| w.ask.take()) {
                if let Some(domain) = ws.onboard.picker.accept(facts) {
                    ws.drafts.domain = domain;
                }
            }
        }
        Act::WaitNo => {
            ws.onboard.picker.wait = None;
            ws.onboard.picker.mode = Mode::NoDomain;
        }
        Act::InstallNow => {
            let server = ws.workspace.onboarding.server.clone().or_else(|| ws.server_open.clone());
            match server.filter(|id| ws_jobs::install_job(ws, id).is_some()) {
                // the steps start again from what the server says
                Some(id) => install_mail(ws, &id, &mut out),
                None => ws.notice = Some(Words::new("azworkspace-ob-install-needs-server")),
            }
        }
        Act::LookInstall(id) => {
            let job = ws_jobs::look_install_job(ws, &id);
            start_or_say(ws, "azworkspace-busy-health", &id, job, &mut out);
        }
        Act::ApplyStep(id, step) => {
            let job = ws_jobs::apply_step_job(ws, &id, step);
            start_or_say(ws, "azworkspace-busy-install", &id, job, &mut out);
        }
        Act::KeepStep(id, step) => {
            let row = ws.drift.iter().find(|l| l.server == id).and_then(|l| l.rows.iter().find(|r| r.step == step).cloned());
            if let (Some(row), Some(server)) = (row, ws.workspace.server_mut(&id)) {
                azworkspace_core::drift::keep(&mut server.install, &row);
                out.push(Effect::Save);
            }
            if let Some(look) = ws.drift.iter_mut().find(|l| l.server == id) {
                if let Some(row) = look.rows.iter_mut().find(|r| r.step == step) {
                    row.state = azworkspace_core::drift::RowState::Kept;
                    row.actions = vec![azworkspace_core::drift::Action::CheckAgain];
                }
            }
        }
        Act::PickPersonDomain(name) => ws.drafts.person_domain = Some(name),
        Act::PickWhose(whose) => ws.drafts.whose = Some(whose),
        Act::AddMyself => {
            crate::ws_half::open_page(ws, Section::Mail, crate::ws_nav::View::Mailboxes);
            ws.drafts.whose = Some(Whose::Mine);
            out.push(Effect::Say(format!("AZWORKSPACE_SECTION {}", Section::Mail.name())));
        }
        Act::AddPerson => {
            let (name, typed) = (ws.drafts.person_name.clone(), ws.drafts.person_local.clone());
            let (local, domain) = address_of(ws, &typed);
            match add_whose(ws, Whose::SomebodyElse, &name, local, domain) {
                Ok(added) => {
                    ws.drafts.person_name.clear();
                    ws.drafts.person_local.clear();
                    ws.drafts.whose = None;
                    ws.notice = added.notes.into_iter().next();
                    out.push(Effect::Save);
                    mailbox_if_ready(ws, added.id, &mut out);
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        Act::GiveAddress(person) => {
            let typed = ws.drafts.person_local.clone();
            let (local, domain) = address_of(ws, &typed);
            match ws.workspace.give_mail(&person, local, domain, &ws.limits) {
                Ok(()) => {
                    ws.drafts.person_local.clear();
                    out.push(Effect::Save);
                    mailbox_if_ready(ws, person, &mut out);
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        Act::MakeMailbox(person) => mailbox_of(ws, &person, &mut out),
        Act::ServerFix(id, fix) => server_fix(ws, &id, fix, &mut out),
        Act::CheckServer(id) => {
            let job = ws_jobs::check_job(ws, &id);
            start_or_say(ws, "azworkspace-busy-server", &id, job, &mut out);
        }
        Act::LookVersions => look_versions(ws, &mut out),
        Act::LookReleases => {
            ws.releases.asked_at = now();
            let job = ws_jobs::releases_job(ws);
            work(ws, "azworkspace-busy-versions", job, &mut out);
        }
        Act::Ask(act) => ws.sheet = Sheet::Question(act),
        Act::Sure(act) => {
            ws.close_sheet();
            return reduce(ws, *act);
        }
        // the way back of an update needs the record of the server
        Act::RemoveServer(_) if ws.fleet_ui.running() => ws.notice = Some(Words::new("azworkspace-busy")),
        // an answer that is still on its way would be written to the new address
        Act::ChangeServerSheet(_) | Act::ChangeServer if ws.running > 0 || ws.fleet_ui.running() => ws.notice = Some(Words::new("azworkspace-busy")),
        Act::ChangeServerSheet(id) => {
            if let Some(server) = ws.workspace.server(&id) {
                ws.drafts.server_name.clone_from(&server.name);
                ws.drafts.server_host.clone_from(&server.host);
                ws.drafts.server_port = server.port.to_string();
                ws.drafts.server_user.clone_from(&server.user);
                ws.sheet = Sheet::ChangeServer { id };
            }
        }
        Act::ChangeServer => change_server(ws, &mut out),
        Act::RemoveDomain(name) => match ws.workspace.remove_domain(&name) {
            Ok(()) => {
                ws.domains.retain(|view| view.name != name);
                ws.drafts.cf_token = ws_cloudflare::PastedKey::None;
                // the page may have been opened without a pick from the list: then `open` sees no other domain
                ws_cloudflare::leave_zone(ws);
                ws_cloudflare::open(ws, None);
                out.push(Effect::Save);
            }
            Err(words) => ws.notice = Some(words),
        },
        Act::RemoveServer(id) => {
            // a server that is set up again shows a new key: the old one goes with it
            if let Some((host, port)) = ws.workspace.server(&id).map(|s| (s.host.clone(), s.port)) {
                if let Err(words) = azworkspace_core::ssh::unpin(&ws.known_hosts(), &host, port) {
                    ws.notice = Some(words);
                }
            }
            // azproxy has a list of its own: a server that stays on it goes on getting the pages
            let leaves = crate::ws_host_fleet::forget_job(ws, &id);
            let _removed = ws.workspace.remove_server(&id);
            // the timer asks DNS for the names of this server right away (0 means "never asked"), and then every four hours
            ws.vm.names_at = 0;
            ws.server_open = None;
            out.push(Effect::Save);
            if let Some(job) = leaves {
                work(ws, "azworkspace-busy-fleet-leave", job, &mut out);
            }
        }
        Act::ConnectDone(name) => {
            ws.sheet = Sheet::None;
            look_at(ws, &name, &mut out);
        }
    }
    // what a look at the domain said belongs to its page: another page starts without it
    if ws.workspace.onboarding.page != page_before {
        ws.onboard.quick = crate::ws_onboard::Quick::Idle;
    }
    crate::ws_ci::look_at_list(ws, &mut out);
    out
}

/// The most bytes of a text that is typed or pasted into `field`.
pub(crate) fn field_cap(ws: &Ws, field: &Field) -> usize {
    match field {
        Field::KeyText => ws.limits.key_bytes,
        // one byte more than the reader takes, so that it says that the file was cut
        Field::MoveFile => azworkspace_core::zone_file::MAX_ZONE_FILE_BYTES + 1,
        // one more than the cap, so that the form says that the text is too long and nothing is cut: a cut value is a wrong value
        Field::Secrets(field) => crate::ws_secrets::draft_cap(ws, *field),
        // as above: the sheet of a record says that a text is too long; with the quotes and the backslashes of a text that is pasted as it stands in a zone file
        Field::Zone(_) => 2 * azworkspace_core::cf_records::MAX_TXT_BYTES + 64,
        _ => 2048,
    }
}

/// Keeps what a field holds.
/// The answer: a connection string gave its password to the hidden field, so the line on the screen has to be drawn again without it.
pub(crate) fn keep_draft(app: &mut RefAny, field: &Field, text: &str) -> Update {
    let Some(mut m) = app.downcast_mut::<Manager>() else { return Update::DoNothing };
    if !m.ws.takes_text_of(field) {
        return Update::DoNothing;
    }
    let max = field_cap(&m.ws, field);
    let capped = azworkspace_core::limits::cap_text(text, max, "azworkspace-limit-name").0;
    m.ws.keep_draft(field, &capped);
    m.ws.field = field.clone();
    let is_address = matches!(field, Field::NewSite(crate::ws_newsite::NewField::DbAddress) | Field::Databases(crate::ws_databases::DatabaseField::Address));
    if is_address && azworkspace_core::databases::split_password(&capped).is_some() {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The first setup is on its page for the web address.
fn on_address_page(app: &mut RefAny) -> bool {
    app.downcast_ref::<Manager>().is_some_and(|m| m.ws.onboarding_open && m.ws.workspace.onboarding.page == Page::WebAddress)
}

/// The first setup is on show: Enter is its Next.
fn in_first_setup(app: &mut RefAny) -> bool {
    app.downcast_ref::<Manager>().is_some_and(|m| m.ws.onboarding_open)
}

/// Enter in a field: the button the field belongs to is pressed.
pub(crate) fn enter_in(app: &mut RefAny, info: &mut CallbackInfo, field: &Field) -> Update {
    let act = match field {
        Field::Domain => Some(if on_address_page(app) { Act::QuickAddress } else { Act::AddDomain }),
        Field::Idea => Some(Act::CheckName),
        Field::ServerName | Field::ServerHost | Field::ServerPort | Field::ServerUser => Some(if in_first_setup(app) {
            Act::Next
        } else if app.downcast_ref::<Manager>().is_some_and(|m| matches!(m.ws.sheet, Sheet::ChangeServer { .. })) {
            Act::ChangeServer
        } else {
            Act::SubmitServer
        }),
        Field::FirstAddress => Some(Act::Next),
        // the card of a person has the same field for the address
        Field::PersonLocal if app.downcast_ref::<Manager>().is_some_and(|m| m.ws.section == crate::ws_nav::Section::People) => app.downcast_ref::<Manager>().and_then(|m| crate::ws_people::open_person(&m.ws)).map(Act::GiveAddress),
        Field::PersonName | Field::PersonLocal => Some(Act::AddPerson),
        Field::GroupName => Some(Act::People(crate::ws_groups::PeopleAct::SaveGroup)),
        Field::GroupQuery => Some(Act::People(crate::ws_groups::PeopleAct::Refresh)),
        Field::RecoveryCode if app.downcast_ref::<Manager>().is_some_and(|m| m.ws.sheet == Sheet::Recovery) => Some(Act::Recovery(crate::ws_recovery::RecoveryAct::Save)),
        Field::RecoveryCode => Some(Act::Login(crate::ws_login::LoginAct::Recover)),
        Field::LocalPassword => Some(Act::Person(crate::ws_person_ui::PersonAct::Confirm)),
        Field::AccountName => Some(Act::Login(crate::ws_login::LoginAct::SaveName)),
        Field::TeamCode => Some(Act::Team(crate::ws_team::TeamAct::JoinNext)),
        Field::InviteName => Some(Act::Team(crate::ws_team::TeamAct::InviteNext)),
        Field::SharedFolder => Some(Act::GroupsFile(crate::ws_groups_file::FileAct::Keep)),
        Field::TeamFolder | Field::OwnName => match app.downcast_ref::<Manager>().map(|m| (m.ws.sheet.clone(), m.ws.flows.shown())) {
            Some((Sheet::Team(crate::ws_team::TeamSheet::Share), _)) => Some(Act::Team(crate::ws_team::TeamAct::Share)),
            Some((Sheet::None, Some(crate::ws_flow::Flow::Invite))) => Some(Act::Team(crate::ws_team::TeamAct::InviteNext)),
            Some((Sheet::None, Some(crate::ws_flow::Flow::Join))) => Some(Act::Team(crate::ws_team::TeamAct::JoinNext)),
            _ => None,
        },
        Field::RecoveryPath if app.downcast_ref::<Manager>().is_some_and(|m| m.ws.sheet == Sheet::Recovery) => Some(Act::Recovery(crate::ws_recovery::RecoveryAct::SaveCopy)),
        Field::Runners(crate::ws_runners::RunnerField::Secret) => Some(Act::Runners(crate::ws_runners::RunnersAct::SaveSecret)),
        Field::Pages(_) => Some(Act::Pages(crate::ws_pages::PagesAct::Enter)),
        Field::NewSite(_) => Some(Act::NewSite(crate::ws_newsite::NewAct::Enter)),
        Field::File(_) => Some(Act::File(crate::ws_openfile::FileAct::Enter)),
        Field::Mail(field) => crate::ws_mail_work::enter(*field),
        Field::Drive(field) => crate::ws_drive::enter(*field),
        Field::Rule(_) => Some(Act::Monitor(crate::ws_monitor::MonitorAct::Rule(crate::ws_rule_editor::RuleAct::Save))),
        Field::Vm(field) => Some(crate::ws_vm_picker::enter(*field)),
        Field::CiRepository => Some(Act::Ci(crate::ws_ci::CiAct::Server(crate::ws_ci_server::CiServerAct::Find))),
        Field::Buy(field) => crate::ws_buy::enter(*field),
        Field::Secrets(field) => crate::ws_secrets::enter(*field),
        Field::Deploy(_) => Some(Act::Deploy(crate::ws_deploy::DeployAct::Enter)),
        Field::Networks(_) => Some(Act::Networks(crate::ws_networks::NetworksAct::Enter)),
        Field::Ssh(field) => app.downcast_ref::<Manager>().and_then(|m| crate::ws_keys_ui::enter(&m.ws, *field)),
        Field::PageConnect(crate::ws_connect::ConnectField::ProviderKey) => Some(Act::PageConnect(crate::ws_connect::ConnectAct::SaveKey)),
        Field::PageConnect(crate::ws_connect::ConnectField::OwnerKey) => Some(Act::PageConnect(crate::ws_connect::ConnectAct::ImportKey)),
        Field::PageConnect(_) => Some(Act::PageConnect(crate::ws_connect::ConnectAct::Enter)),
        Field::Zone(field) => Some(Act::Zone(crate::ws_zone::ZoneAct::Enter(*field))),
        Field::Adv(_) => None,
        Field::Out(crate::ws_outside::OutField::To) => Some(Act::Site(crate::ws_site::SiteAct::Out(crate::ws_outside::OutAct::Test))),
        Field::Out(_) => Some(Act::Site(crate::ws_site::SiteAct::Out(crate::ws_outside::OutAct::Save))),
        Field::SiteKeys(_) => Some(Act::Site(crate::ws_site::SiteAct::Keys(crate::ws_site_keys::KeysAct::Make))),
        Field::Requests(crate::ws_requests::RequestField::Reason) => Some(Act::Requests(crate::ws_requests::RequestsAct::Refuse)),
        Field::Requests(_) => Some(Act::Requests(crate::ws_requests::RequestsAct::Take)),
        Field::Databases(_) => Some(Act::Databases(crate::ws_databases::DatabasesAct::Enter)),
        _ => None,
    };
    match act {
        Some(act) => run(app, info, act),
        None => Update::DoNothing,
    }
}

/// The person left a field: what follows from its text starts.
pub(crate) fn left(app: &mut RefAny, info: &mut CallbackInfo, field: &Field) -> Update {
    // the sentence below the form says what was typed
    if matches!(field, Field::Rule(_)) {
        return Update::RefreshDom;
    }
    if *field != Field::Databases(crate::ws_databases::DatabaseField::BindHost) {
        return Update::DoNothing;
    }
    if app.downcast_ref::<Manager>().is_some_and(|m| crate::ws_host_databases::asks_the_page(&m.ws)) {
        return run(app, info, Act::Databases(crate::ws_databases::DatabasesAct::HostTyped));
    }
    // the access and the button of the form are for the page that was named before
    Update::RefreshDom
}

/// Carries out `act` of the person (a click, a key): the state changes, the effects happen. The work
/// it starts holds the keyring of the person's actions: its first reach for a credential opens the
/// keyring's gate.
pub(crate) fn run(app: &mut RefAny, info: &mut CallbackInfo, act: Act) -> Update {
    let updated = carry_out(app, info, act, false);
    // it may have closed what an order of another program waits for
    match crate::ws_waiting::go_on(app, info, crate::ws_waiting::When::Later) {
        Update::DoNothing => updated,
        opened @ (Update::RefreshDom | Update::RefreshDomAllWindows) => opened,
    }
}

/// Carries out `act` of the window's timer (a look that is due). The work it starts holds the
/// keyring of what runs by itself: it never opens the gate and never asks the person, so no timer
/// is the first to reach for a credential.
pub(crate) fn run_timed(app: &mut RefAny, info: &mut CallbackInfo, act: Act) -> Update {
    carry_out(app, info, act, true)
}

/// Whether the window locked just now, because the person was not at it. The timer asks at every step, and every action before it is carried
/// out: a press in the first seconds after the computer woke up is not the person's who left it. The window hears of most of it by itself
/// (`azul_appkit::suspend`, `azul_appkit::away`); this finds the rest, also a sign-in that came through while another program was in front.
fn locked_by_time(ws: &mut Ws, info: &CallbackInfo) -> Locked {
    let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    match ws.watch.step(wall, ws.started.elapsed(), crate::ws_suspend::RUNS_ON) {
        crate::ws_suspend::Since::Slept => ws.person_left(Why::Suspended),
        crate::ws_suspend::Since::Ran if azul_appkit::away::is_away(info, crate::ws_suspend::MOST_AWAY.as_secs()) => ws.person_left(Why::Away),
        crate::ws_suspend::Since::Ran => Locked::AsBefore,
    }
}

/// An action of the timer. What was said to the person stays: a look that starts by itself takes no words away and moves no button.
fn reduce_timed(ws: &mut Ws, act: Act) -> Vec<Effect> {
    // nobody is asked who he is by a timer
    if ws_proof::wants(ws, &act) != ws_proof::Wants::Nothing {
        return Vec::new();
    }
    let person = ws.services.clone();
    ws.services = person.for_timer();
    let said = ws.notice.clone();
    let effects = reduce(ws, act);
    ws.notice = ws.notice.take().or(said);
    ws.services = person;
    effects
}

/// An action of the person. A sheet that opens does not repeat what was said before it.
fn reduce_pressed(ws: &mut Ws, act: Act) -> Vec<Effect> {
    let (open, said) = (crate::ws_sheet::is_open(ws), ws.notice.clone());
    let effects = reduce(ws, act);
    if !open && crate::ws_sheet::is_open(ws) && ws.notice == said {
        ws.notice = None;
    }
    effects
}

/// Brings the row of the open page into sight: the sidebar is longer than most windows, and a button of a page leads anywhere.
fn show_row(info: &mut CallbackInfo, ws: &Ws) {
    let dom = azul::dom::DomId { inner: 0 };
    let rows = crate::ws_nav::row_ids(ws.section, ws.tab, azul_appkit::l10n::t);
    let found = rows.iter().map(|id| info.get_node_id_by_id_attribute(dom, azul::str::String::from(id.as_str()))).find(|node| node.into_raw() != 0);
    if let Some(node) = found {
        info.scroll_node_into_view(azul::dom::DomNodeId { dom, node }, azul::dom::ScrollIntoViewOptions::nearest());
    }
}

fn carry_out(app: &mut RefAny, info: &mut CallbackInfo, act: Act, by_timer: bool) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<Manager>() else {
        return Update::DoNothing;
    };
    let ws = &mut guard.ws;
    if locked_by_time(ws, info) == Locked::Now {
        let (save, limits) = (crate::ws_team::save_untold(ws), ws.limits.clone());
        drop(guard);
        if let Some(job) = save {
            ws_jobs::spawn(info, &handle, job, limits);
        }
        return Update::RefreshDom;
    }
    // a dialog of the system can still lie over the login screen: what it answers is nobody's action
    if ws.login.shown() && !matches!(act, Act::Login(_) | Act::Person(_) | Act::Reveal(Field::LocalPassword) | Act::Browse(Field::RecoveryPath, _)) {
        return Update::DoNothing;
    }
    let place = (guard.ws.section, guard.ws.tab);
    let effects = if by_timer { reduce_timed(&mut guard.ws, act) } else { reduce_pressed(&mut guard.ws, act) };
    if place != (guard.ws.section, guard.ws.tab) {
        show_row(info, &guard.ws);
    }
    let limits = guard.ws.limits.clone();
    let changes = effects.contains(&Effect::Save);
    guard.ws.team.changed |= changes;
    let save = if changes { guard.ws.take_save() } else { None };
    if let Some(copied) = effects.iter().rev().find_map(crate::ws_copying::copy_of) {
        guard.copies(copied);
    }
    drop(guard);
    let opens_dialog = effects.iter().any(Effect::is_system_dialog);
    let opened = std::time::SystemTime::now();
    // what the work below counts on is on its way to the disk before it: for example that a script gets a shell (`Way::note_script`)
    if let Some(save) = save {
        ws_jobs::spawn(info, &handle, save, limits.clone());
    }
    for effect in effects {
        match effect {
            Effect::Job(job) => ws_jobs::spawn(info, &handle, *job, limits.clone()),
            Effect::Save => {}
            Effect::Copy(text) | Effect::CopySays(text, _) => ws_look::copy_text(info, &text),
            Effect::CopySecret(text) => ws_look::copy_secret(info, &text),
            Effect::ForgetCopied => azul_appkit::secret_clipboard::forget_copied(info),
            Effect::HandOn(text) => match info.share(azul::dialog::ShareRequest::text(text.as_str())) {
                azul::dialog::ShareStatus::Shown => {}
                azul::dialog::ShareStatus::Unsupported(_) | azul::dialog::ShareStatus::Failed(_) | azul::dialog::ShareStatus::Refused(_) => ws_look::copy_secret(info, &text),
            },
            Effect::OpenUrl(url) => open_url(&handle, &url),
            Effect::PickSdt => {
                let title = azul_appkit::l10n::label("azworkspace-file-open");
                let kinds = azul::file::FileTypeList { document_types: vec![azul::str::String::from("*.sdt")].into(), document_descriptor: azul::str::String::from(".sdt") };
                let _request = azul::dialog::FileDialog::open_file(title, azul::option::OptionString::None, azul::option::OptionFileTypeList::Some(kinds), handle.clone(), crate::ws_host_openfile::on_picked);
            }
            Effect::PickRepository => {
                let title = azul_appkit::l10n::label("azworkspace-ci-open-repository-button");
                let _request = azul::dialog::FileDialog::open_directory(title, azul::option::OptionString::None, handle.clone(), crate::ws_ci::on_picked);
            }
            Effect::PickWorkflow => {
                let title = azul_appkit::l10n::label("azworkspace-ci-open-file-button");
                let kinds = azul::file::FileTypeList { document_types: vec![azul::str::String::from("*.yml"), azul::str::String::from("*.yaml")].into(), document_descriptor: azul::str::String::from(".yml, .yaml") };
                let _request = azul::dialog::FileDialog::open_file(title, azul::option::OptionString::None, azul::option::OptionFileTypeList::Some(kinds), handle.clone(), crate::ws_ci::on_picked);
            }
            Effect::Browse(pick) => {
                let title = azul_appkit::l10n::label("azworkspace-browse");
                let none = azul::option::OptionString::None;
                let _request = match pick {
                    PathKind::File => azul::dialog::FileDialog::open_file(title, none, azul::option::OptionFileTypeList::None, handle.clone(), on_browsed),
                    PathKind::Folder => azul::dialog::FileDialog::open_directory(title, none, handle.clone(), on_browsed),
                };
            }
            Effect::PickFolder => {
                let title = azul_appkit::l10n::label("azworkspace-fleet-import");
                let _request = azul::dialog::FileDialog::open_directory(title, azul::option::OptionString::None, handle.clone(), crate::ws_host_fleet::on_folder);
            }
            Effect::SaveAs { name, text } => crate::ws_save::ask(&handle, &name, text),
            Effect::AskPerson(why) => crate::ws_person::ask(info, &why),
            Effect::Say(line) => println!("{line}"),
        }
    }
    if opens_dialog {
        if let Some(mut m) = app.downcast_mut::<Manager>() {
            // Where the dialog holds the program until it is answered, no step of the timer came in that time. That is no sleep.
            m.ws.watch = crate::ws_suspend::Watch::default();
            // But nobody sat before one that stood there for so long, and whoever closed it shows who he is.
            // A clock that was set back does not say how long.
            let is_short = opened.elapsed().is_ok_and(|stood| stood <= crate::ws_person::PATIENCE);
            if !is_short && m.ws.person_left(Why::Away) == Locked::Now {
                let (untold, limits) = (crate::ws_team::save_untold(&mut m.ws), m.ws.limits.clone());
                drop(m);
                if let Some(job) = untold {
                    ws_jobs::spawn(info, &handle, job, limits);
                }
            }
        }
    }
    Update::RefreshDom
}

/// How long the open names page waits before it reads the lines again by itself.
pub(crate) const LOOK_EVERY_SECS: u64 = 30;

/// The domain whose lines are to be read again now, if the user is looking at them and the last
/// look is old enough. A sample run never looks by itself: it has nothing to ask.
pub(crate) fn look_due(ws: &Ws, now: u64) -> Option<String> {
    if ws.services.sample_dns.is_some() || ws.running > 0 {
        return None;
    }
    let onboarding = &ws.workspace.onboarding;
    let domain = if ws.onboarding_open {
        let watching = !onboarding.stopped && matches!(onboarding.page, Page::DnsLines | Page::Waiting);
        watching.then(|| onboarding.domain.clone())?
    } else if ws.section == Section::Domains && ws.view() == crate::ws_nav::View::Names {
        current_domain(ws)?
    } else {
        return None;
    };
    let entry = ws.workspace.domain(&domain)?;
    let looked = ws.domain_view_of(&domain).map_or(0, |v| v.looked_at.max(entry.checked_at));
    (!entry.records.is_empty() && now.saturating_sub(looked) >= LOOK_EVERY_SECS).then_some(domain)
}

/// How long the open health page waits before it looks at the servers again by itself.
pub(crate) const HEALTH_EVERY_SECS: u64 = 15 * 60;

/// The server whose install is to be looked at now: the health page is open (it looks when it
/// opens and every 15 minutes while it stays), the server has its key confirmed, and nothing runs.
pub(crate) fn health_due(ws: &Ws, now: u64) -> Option<String> {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open || ws.servers_wait_for_keys() {
        return None;
    }
    if ws.section != Section::Mail || ws.view() != crate::ws_nav::View::Health {
        return None;
    }
    ws.workspace.servers.iter().filter(|s| s.host_key.is_some() && s.key.is_some() && ws_jobs::mail_domain_of(ws, &s.id).is_some()).find_map(|server| {
        let last = ws.drift.iter().find(|l| l.server == server.id).map_or(0, |l| l.at);
        (now.saturating_sub(last) >= HEALTH_EVERY_SECS).then(|| server.id.clone())
    })
}

/// Whether the programs of the open server are looked at now: their tab is open and nothing runs, and it has not looked in this
/// run (it looks when it opens) or the list of new versions is due again (every six hours, and no
/// sooner than a quarter of an hour after a try that failed).
pub(crate) fn versions_due(ws: &Ws, now: u64) -> bool {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open || ws.servers_wait_for_keys() {
        return false;
    }
    if !ws.shows_programs() {
        return false;
    }
    let opened = ws.versions_at == 0;
    let at = i64::try_from(now).unwrap_or(i64::MAX);
    azworkspace_core::upgrade::due(ws.releases.cache.as_ref(), at, opened) && (opened || now.saturating_sub(ws.versions_at) >= HEALTH_EVERY_SECS)
}

/// How often the app asks for the newest version of the mail server by itself, whatever page is open.
const RELEASES_EVERY_SECS: u64 = 24 * 60 * 60;

/// Whether the app asks for the newest version of the mail server by itself now: there is a server with a mail program, the last
/// answer is a day old, and nothing runs. It asks two public addresses and no server, and after a try that failed it waits an hour.
pub(crate) fn releases_due(ws: &Ws, now: u64) -> bool {
    if ws.services.sample_dns.is_some() || ws.running > 0 || ws.onboarding_open {
        return false;
    }
    let installed = ws.workspace.servers.iter().any(|server| server.install.version.is_some());
    let answered = ws.releases.cache.as_ref().and_then(|cache| u64::try_from(cache.checked_at).ok()).unwrap_or(0);
    installed && now.saturating_sub(answered) >= RELEASES_EVERY_SECS && now.saturating_sub(ws.releases.asked_at) >= 60 * 60
}

/// Whether nothing happens by itself: nobody is signed in, or somebody whom the workspace does not know.
pub(crate) fn nobody_acts(ws: &Ws) -> bool {
    ws.login.shown() || ws.is_stranger()
}

/// The timer of the window: the lines of the open names page are read again every half minute.
pub(crate) fn on_tick(app: &mut RefAny, info: &mut TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut guard) = app.downcast_mut::<Manager>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let ws = &mut guard.ws;
    if locked_by_time(ws, &info.callback_info) == Locked::Now {
        let (save, limits) = (crate::ws_team::save_untold(ws), ws.limits.clone());
        drop(guard);
        if let Some(job) = save {
            ws_jobs::spawn(&mut info.callback_info, app, job, limits);
        }
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if crate::ws_host_login::tick(ws, std::time::Instant::now()) {
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if ws.services.is_real() && ws.miss_lost_work(now()) == crate::ws_claims::Counted::Lost {
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    // what is not on the disk is tried again, whoever sits there
    if crate::ws_access::save_due(ws, now()) {
        if let Some(job) = ws.take_save() {
            let limits = ws.limits.clone();
            drop(guard);
            ws_jobs::spawn(&mut info.callback_info, app, job, limits);
            return TimerCallbackReturn::continue_and_refresh_dom();
        }
    }
    // Also for somebody who waits to be let in: nothing else tells him.
    let team = !ws.login.shown() && crate::ws_team::due(ws, now());
    if !team && nobody_acts(ws) {
        return TimerCallbackReturn::continue_unchanged();
    }
    drop(guard);
    if team {
        let _updated = run_timed(app, &mut info.callback_info, Act::Team(crate::ws_team::TeamAct::Look));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if app.downcast_ref::<Manager>().is_some_and(|m| crate::ws_host_site::due(&m.ws, now())) {
        let _updated = run_timed(app, &mut info.callback_info, Act::Site(crate::ws_site::SiteAct::Look));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if app.downcast_ref::<Manager>().is_some_and(|m| crate::ws_host_times::due(&m.ws, now())) {
        let _updated = run_timed(app, &mut info.callback_info, Act::Times(crate::ws_times::TimesAct::Look));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    // the monitor looks at its sources once a step on a worker, whatever page is open
    let redraw = crate::ws_monitor::tick(app, &mut info.callback_info);
    let (due, health, waiting, versions, releases, sync, mail, vm, mover, buy, secrets, runs, deploy, mesh, connect, fleet, file) = match app.downcast_ref::<Manager>() {
        Some(m) => (
            look_due(&m.ws, now()),
            health_due(&m.ws, now()),
            ws_picker::wait_due(&m.ws, now()),
            versions_due(&m.ws, now()),
            releases_due(&m.ws, now()),
            crate::ws_sync::due(&m.ws, now()),
            crate::ws_mail_work::due(&m.ws, now()),
            crate::ws_vm_picker::due(&m.ws),
            crate::ws_move_dns::due(&m.ws, now()),
            crate::ws_buy::due(&m.ws, now()),
            crate::ws_secrets::due(&m.ws, now()),
            crate::ws_runs::due(&m.ws, now()),
            crate::ws_host_deploy::due(&m.ws, now()),
            crate::ws_host_mesh::due(&m.ws, now()),
            crate::ws_host_connect::due(&m.ws, now()),
            crate::ws_host_fleet::due(&m.ws, now()),
            crate::ws_host_openfile::due(&m.ws, now()),
        ),
        None => return TimerCallbackReturn::terminate_unchanged(),
    };
    if waiting.is_some() {
        let _updated = run_timed(app, &mut info.callback_info, Act::WaitLook);
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(domain) = due {
        let _updated = run_timed(app, &mut info.callback_info, Act::LookNow(domain));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(server) = health {
        let _updated = run_timed(app, &mut info.callback_info, Act::LookInstall(server));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if versions {
        let _updated = run_timed(app, &mut info.callback_info, Act::LookVersions);
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if releases {
        let _updated = run_timed(app, &mut info.callback_info, Act::LookReleases);
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if sync {
        let _updated = run_timed(app, &mut info.callback_info, Act::Sync(crate::ws_sync::SyncAct::Look));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = mail {
        let _updated = run_timed(app, &mut info.callback_info, act);
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = vm {
        let _updated = run_timed(app, &mut info.callback_info, Act::Vm(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = mover {
        let _updated = run_timed(app, &mut info.callback_info, Act::Move(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = buy {
        let _updated = run_timed(app, &mut info.callback_info, Act::Buy(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = secrets {
        let _updated = run_timed(app, &mut info.callback_info, Act::Secrets(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = runs {
        let _updated = run_timed(app, &mut info.callback_info, Act::Runs(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = file {
        let _updated = run_timed(app, &mut info.callback_info, Act::File(act));
        return TimerCallbackReturn::continue_unchanged();
    }
    if let Some(act) = fleet {
        let _updated = run_timed(app, &mut info.callback_info, Act::Fleet(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = deploy {
        let _updated = run_timed(app, &mut info.callback_info, Act::Deploy(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = mesh {
        let _updated = run_timed(app, &mut info.callback_info, Act::Mesh(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = connect {
        let _updated = run_timed(app, &mut info.callback_info, Act::PageConnect(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if app.downcast_ref::<Manager>().is_some_and(|m| crate::ws_access::due(&m.ws, now())) {
        let _updated = run_timed(app, &mut info.callback_info, Act::Access(crate::ws_access::AccessAct::Tick));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if let Some(act) = app.downcast_ref::<Manager>().and_then(|m| crate::ws_host_requests::due(&m.ws, now())) {
        let _updated = run_timed(app, &mut info.callback_info, Act::Requests(act));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if app.downcast_ref::<Manager>().is_some_and(|m| crate::ws_vm_picker::names_due(&m.ws, now())) {
        let _updated = run_timed(app, &mut info.callback_info, Act::Vm(crate::ws_vm_picker::VmAct::LookNames));
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    if redraw {
        return TimerCallbackReturn::continue_and_refresh_dom();
    }
    TimerCallbackReturn::continue_unchanged()
}

#[cfg(test)]
#[path = "ws_actions_test.rs"]
mod ws_actions_test;
