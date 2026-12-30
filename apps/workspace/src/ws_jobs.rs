//! The work of the workspace window that waits on something: the disk, the network, a server. It
//! runs on an azul `Thread`; the answer comes back as a [`WsResult`] that [`apply`] puts into the
//! window's state. No callback waits on any of it.
//!
//! `apply` is a plain function of the state and the answer, so the tests run it without a window.
//! `run` is a plain function of a job and the services, so the tests run it against the stand-ins
//! of `ws_fakes`.
//!
//! A pasted private key goes into a job and nowhere else: [`WsJob`] prints no more than its name,
//! so the key is in no log.

use std::{path::PathBuf, sync::Arc};

use azul::{
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};
use azul_storage::keyring::KeyringStore;
use azworkspace_core::{
    admin_model::{self, ConnectPath, Install, Mailbox, Page, PersonMail, StepStatus, TakesOrders, Went, Workspace},
    advanced::{self, AdvancedRequest, AdvancedView, PtrSpec, RowKind},
    checks::{Check, Fix, Level},
    cloudflare::{Endpoints, InTheWay},
    dns_path::{self, Applied, PathInput},
    dns_records::{self, Expected, MailMove, MailSpec, State},
    dns_writer::{Wanted, WriteReport},
    domain_connect::{self, ApplyRequest, Discovery, Route, Service, SignatureOrder},
    domain_facts::{self, Availability, DomainFacts, WaitStep},
    drift,
    key_store::{KeyStore, MemoryKeyStore},
    limits::Limits,
    mail_setup::{look_at_host, MailServer, SetUp},
    page_link::SharePart,
    rdap::{Bootstrap, Rdap},
    server_orders::{
        mail::{EndedSignIns, Got, Made, GONE, UNSURE},
        ports,
        watch::Asks,
    },
    ssh::{self, HostKey, HostTrust, Target},
    ssh_keys::{self, KeyRef},
    ssh_vault::Name,
    stalwart_approved::Approved,
    stalwart_plan::{CheckReport, Secret, Spec, StepId},
    stalwart_ssh::{self, Event, HostCheck},
    test_mail,
    upgrade::{self, Refresh, RefreshState, ReleaseCache, ServerFacts},
    words::{Outcome, Words},
    zone_net::CheckSource,
};

use crate::{
    ws::{DriftLook, MailTest, Releases, Services, Sheet, VersionsLook, Ws},
    ws_claims::{self, Claim, Word},
    ws_keystore::KeyringKeys,
    ws_onboard::Quick,
    ws_orders::{self, Door, Looks, Place, Told, Way, Whose},
    ws_password::Asked,
    ws_sign_out,
};

/// What becomes of the file of a shared workspace (`team_file`) with a save.
#[derive(Clone)]
pub(crate) enum TeamSave {
    Write(Box<azworkspace_core::team_file::TeamFile>),
    /// Its owner gave the list up.
    Forget,
    /// This window knows nothing of it.
    Leave,
}

/// One piece of work.
#[derive(Clone)]
pub(crate) enum WsJob {
    /// Write the workspace to `dir`, and the state of the list that it is shared by.
    Save { dir: PathBuf, workspace: Box<Workspace>, team: TeamSave },
    /// Find out who looks after the names of `domain` and whether the provider takes our lines.
    Discover { domain: String, services: Services },
    /// Look up who keeps the DNS of the domain the user typed and who sold it (`typed` is what was
    /// asked, lower case, so that an answer that comes late can be told from the field).
    Identify { typed: String, services: Services },
    /// Ask whether a name the user would like looks free.
    Available { name: String, services: Services },
    /// One look of the waiting screen at a name that was bought.
    Wait { name: String, services: Services },
    /// Check a key at the company that keeps the names (`company`: another one than Cloudflare): it works, and the
    /// domain is in its account. The key is in this job and nowhere else; the job prints no more than its name.
    CfCheck { domain: String, company: crate::ws_cloudflare::Company, token: crate::ws_cloudflare::KeyFrom, services: Services },
    /// Check the typed key once more and save it in the keychain.
    CfKeep { domain: String, company: crate::ws_cloudflare::Company, typed: Secret, services: Services },
    /// Write the lines at that company.
    CfWrite { domain: String, company: crate::ws_cloudflare::Company, token: crate::ws_cloudflare::KeyFrom, records: Vec<Expected>, in_the_way: InTheWay, services: Services },
    /// Read the lines of `domain` back from DNS: `source` says whom to ask (the zone's own name
    /// servers, each one by itself, a public resolver, or a server the user named), `ptr` the
    /// reverse name of the mail server to look at too.
    Look { domain: String, records: Vec<Expected>, source: CheckSource, ptr: Option<PtrSpec>, services: Services },
    /// Make the link that has the provider add the lines of `domain` (signed by the signing service).
    ApplyLink { domain: String, discovery: Box<Discovery>, spec: MailSpec, mail: MailMove, services: Services },
    /// Take the key the user pasted into the key store of the device. The text is in this job and
    /// nowhere else; it is no file and never in the workspace file. `keyring`: the keyring of the
    /// services that made the job; `None` in a sample run, which keeps it in memory and touches no keyring.
    ImportKey { label: String, pasted: Secret, keyring: Option<Arc<dyn KeyringStore>> },
    /// Make a key the user puts on the server, and keep its private half in the key store of the
    /// device. `keyring`: as for `ImportKey`.
    MakeKey { label: String, keyring: Option<Arc<dyn KeyringStore>> },
    /// Read the key a server shows and compare it with what was confirmed.
    ScanHostKey { server: String, host: String, port: u16, known_hosts: PathBuf, services: Services },
    /// Remember the key the user confirmed.
    PinHostKey { server: String, known_hosts: PathBuf, key: HostKey },
    /// Look at the server: system, space, ports.
    HostCheck { server: String, asked: AskHost, services: Services },
    /// Installs the mail server. Steps that an earlier run finished are kept, the others are done now. First the job downloads the signed
    /// list that names the approved version (for example 1.4.0) and saves it in the folder `lists`. A run with sample data has `None` there
    /// and uses the version built into the app.
    Install { server: String, way: Way, domain: String, install: Box<Install>, lists: Option<PathBuf>, services: Services },
    /// Look at the running mail server: from inside (service, ports, disk, certificate) and from here
    /// (whether the mail ports answer). It changes nothing.
    Health { server: String, host: String, way: Way, domain: String, services: Services },
    /// Do what a fix says on the server (start the service again, open the ports, ask for the
    /// certificate). The look at the server follows.
    ServerFix { server: String, fix: Fix, way: Way, domain: String, services: Services },
    /// Make the mailbox `local@domain` on the server, or give it a new password. The server makes the password; the answer
    /// carries it once.
    MakeMailbox { of: Whose, at: Place, door: Arc<dyn Door>, domain: String, local: String, asked: Asked },
    /// Send one mail to a mailbox that was just made and read it back from there. The password is in
    /// this job and nowhere else.
    TestMail { way: Way, address: String, password: Secret },
    /// Ask for the newest published version of the mail program (a conditional request to the
    /// project's public release list; nothing of the user is sent). `previous` is the last answer,
    /// `store` the file it is kept in (none in a sample run).
    Releases { previous: Option<ReleaseCache>, store: Option<PathBuf>, services: Services },
    /// Read the versions and the system state on a server (nothing is changed).
    Facts { server: String, way: Way, domain: String, services: Services },
    /// Work of the Sync tab of Mail: look at the copy program, write its rule, stop its deleting.
    Sync(Box<crate::ws_sync::Job>),
    /// Keep the part of a share link that opens a page in the key store (`Some`), or forget what was
    /// kept (`None`). `keyring`: as for `ImportKey`.
    KeepShare { name: String, part: Option<SharePart>, keyring: Option<Arc<dyn KeyringStore>> },
    /// Work of the Sending tab of Mail: look at port 25, keep or use the key for a ticket, send it.
    Mail(Box<crate::ws_mail_work::Job>),
    /// The steps of the copy to the drive.
    Drive(Box<crate::ws_drive::Job>),
    /// The signing and writing of the groups file, or the reading of it.
    GroupsFile(Box<crate::ws_groups_file::Job>),
    /// Work of "Add server": the key for the next one, the tokens that an earlier version left, the delete of a server it ordered.
    Vm(Box<crate::ws_vm_jobs::Job>),
    /// Work of the upgrade of the mail server: the look at the server, the steps.
    Upgrade(Box<crate::ws_upgrade::Job>),
    /// Work of the move of a domain's DNS to Cloudflare: the key, the zone, the lines, the look at the registry.
    Move(Box<crate::ws_move_dns::Job>),
    /// Work of "Get a domain": the key, the price, the call that buys a name, the looks at a purchase that waits.
    Buy(Box<crate::ws_buy_jobs::Job>),
    /// Work of the stores of secrets: the look, the connect with its token test, a value saved, read or deleted. A token or a value is in this job and nowhere else.
    Secrets(Box<crate::ws_secrets::Job>),
    /// A look at the runs of AzCI on this computer, after a stop when one was asked for.
    Runs(Box<crate::ws_runs::Job>),
    /// The CI jobs tab: reads the list, opens a repository or a file, or looks where the jobs of a workflow run.
    Ci(Box<crate::ws_ci::Job>),
    /// Work of the monitor: a look at the sources, the install of the history timer.
    Monitor(Box<crate::ws_monitor::Job>),
    /// The install of a program (azproxy, azci) on a server: four counted steps.
    Programs(Box<crate::ws_programs::Job>),
    /// Calls to the machines that serve the pages: deploy, rollout, preview, the look.
    Pages(Box<crate::ws_deploy::Job>),
    /// The work of the SSH keys: the audit, the move to the hybrid key, the removal of an old key.
    Ssh(Box<crate::ws_sshkeys::SshJob>),
    /// Calls to the mesh of the runners: the look, accept, refuse, ask, update, remove.
    Mesh(Box<crate::ws_mesh::Job>),
    Fleet(Box<crate::ws_fleet::Job>),
    /// Work of "New site": the making of a site, a new password for its admin. A password is in this job and nowhere else.
    NewSite(Box<crate::ws_newsite::Work>),
    File(Box<crate::ws_openfile::Job>),
    /// The work of a press of the login screen: the key made or read, and proven. The key store is in it.
    Login(Box<crate::ws_login::Job>),
    /// One step of "Connect" of a page: the provider, the token, the records, DNS, the site, the certificate. A token is in
    /// this job and nowhere else.
    PageConnect(Box<crate::ws_connect::Job>),
    /// "Advanced" of a domain: the token, the records of its zone.
    Zone(Box<crate::ws_zone::Job>),
    /// The requests of the people who send a page: the look at the drive, the check of a page, the answer.
    Requests(Box<crate::ws_host_requests::Job>),
    /// Calls to the SQL relay for databases: bind, set secret, check, statements, audit.
    Databases(Box<crate::ws_databases::Job>),
    /// The numbers of a site, and the servers of its database.
    Site(Box<crate::ws_site::Job>),
    /// A look at who gets in where, or a step that takes access away.
    Access(Box<crate::ws_access::Job>),
    /// What the jobs of the runners cost.
    Times(Box<crate::ws_times::Job>),
    /// A word about an alert of the watch, for the server that has it.
    Watch(Box<crate::ws_watch::Job>),
    Recovery(Box<crate::ws_recovery::Job>),
    /// Keys that an earlier version kept without an account go to the accounts that the person chose.
    OldKeys(Box<crate::ws_old_keys::Job>),
    Account(Box<crate::ws_accounts::Job>),
    /// The check of the password of the local account. The question it was typed for has the answer.
    Password(Box<crate::ws_person::PasswordJob>),
    /// Waits for the person who is to show himself before an action.
    Proof(Box<crate::ws_proof::Job>),
    Team(Box<crate::ws_team_work::Job>),
    /// Look at the steps of the install on the server, change nothing.
    LookInstall { server: String, way: Way, domain: String, services: Services },
    /// Do one step of the install again (a press of "Apply this step" or "Put it back").
    ApplyStep { server: String, way: Way, domain: String, step: StepId, services: Services },
}

/// How a server is asked what it is made of.
#[derive(Clone)]
pub(crate) enum AskHost {
    /// It takes orders.
    Order(Way),
    /// It has no program for orders yet. A script that is the same for every server asks it, and leaves nothing there.
    Script(Target),
}

impl WsJob {
    /// What the job is, for a log and a test: it never holds a secret.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            WsJob::Save { .. } => "save",
            WsJob::Discover { .. } => "discover",
            WsJob::Identify { .. } => "identify",
            WsJob::Available { .. } => "available",
            WsJob::Wait { .. } => "wait",
            WsJob::CfCheck { .. } => "cf-check",
            WsJob::CfKeep { .. } => "cf-keep",
            WsJob::CfWrite { .. } => "cf-write",
            WsJob::Look { .. } => "look",
            WsJob::ApplyLink { .. } => "apply-link",
            WsJob::ImportKey { .. } => "import-key",
            WsJob::MakeKey { .. } => "make-key",
            WsJob::ScanHostKey { .. } => "scan-host-key",
            WsJob::PinHostKey { .. } => "pin-host-key",
            WsJob::HostCheck { .. } => "host-check",
            WsJob::Install { .. } => "install",
            WsJob::Health { .. } => "health",
            WsJob::ServerFix { .. } => "server-fix",
            WsJob::MakeMailbox { .. } => "make-mailbox",
            WsJob::TestMail { .. } => "test-mail",
            WsJob::Releases { .. } => "releases",
            WsJob::Facts { .. } => "facts",
            WsJob::Sync(_) => "sync",
            WsJob::KeepShare { .. } => "keep-share",
            WsJob::Mail(_) => "mail",
            WsJob::Drive(_) => "drive",
            WsJob::GroupsFile(_) => "groups-file",
            WsJob::Vm(_) => "vm",
            WsJob::Upgrade(_) => "upgrade",
            WsJob::Move(_) => "move",
            WsJob::Buy(_) => "buy",
            WsJob::Secrets(_) => "secrets",
            WsJob::Runs(_) => "runs",
            WsJob::Ci(_) => "ci",
            WsJob::Programs(_) => "programs",
            WsJob::Pages(_) => "pages",
            WsJob::Mesh(_) => "mesh",
            WsJob::Fleet(_) => "fleet",
            WsJob::NewSite(_) => "new-site",
            WsJob::File(_) => "file",
            WsJob::Login(_) => "login",
            WsJob::Ssh(_) => "ssh-keys",
            WsJob::PageConnect(_) => "page-connect",
            WsJob::Zone(_) => "zone",
            WsJob::Requests(_) => "requests",
            WsJob::Databases(_) => "databases",
            WsJob::Site(_) => "site",
            WsJob::Access(_) => "access",
            WsJob::Times(_) => "times",
            WsJob::Watch(_) => "watch",
            WsJob::Recovery(_) => "recovery",
            WsJob::OldKeys(_) => "old-keys",
            WsJob::Account(_) => "account",
            WsJob::Password(_) => "password",
            WsJob::Proof(_) => "proof",
            WsJob::Team(_) => "team",
            WsJob::Monitor(_) => "monitor",
            WsJob::LookInstall { .. } => "look-install",
            WsJob::ApplyStep { .. } => "apply-step",
        }
    }
}

impl std::fmt::Debug for WsJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WsJob::{}", self.name())
    }
}

impl PartialEq for WsJob {
    fn eq(&self, other: &WsJob) -> bool {
        self.name() == other.name()
    }
}

/// What a look at the steps of an install found: one report per step, or why a step could not be looked at.
pub(crate) type StepReports = Vec<(StepId, Result<CheckReport, Words>)>;

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum WsResult {
    Saved(Result<(), Words>),
    /// Whether the person at the computer showed that it is him.
    Proof(crate::ws_proof::Answer),
    Discovered { domain: String, result: Result<Discovery, Words>, can_sign: bool },
    /// Who keeps the DNS of what was typed, and who sold it.
    Identified { typed: String, result: Result<Box<DomainFacts>, Words> },
    /// Whether a name looks free.
    Available { result: Result<Box<Availability>, Words> },
    /// One look at a name that was bought.
    Waited { result: Result<Box<WaitStep>, Words>, at: u64 },
    /// What the check of the key at Cloudflare found.
    CfChecked { domain: String, company: crate::ws_cloudflare::Company, key: crate::ws_cloudflare::KeyFrom, result: Result<crate::ws_cloudflare::Works, Words> },
    /// Whether the typed key is in the keychain now.
    CfKept { domain: String, company: crate::ws_cloudflare::Company, typed: Secret, result: Result<(), Words> },
    /// What was written at Cloudflare.
    CfWritten { domain: String, company: crate::ws_cloudflare::Company, result: Result<WriteReport, Words> },
    Looked { domain: String, records: Vec<Expected>, view: Box<AdvancedView>, at: u64 },
    ApplyLink { domain: String, result: Result<String, Words> },
    KeyReady(Result<KeyRef, Words>),
    HostScanned { server: String, result: Result<HostTrust, Words> },
    HostPinned { server: String, fingerprint: String, result: Result<(), Words> },
    HostChecked { server: String, result: Result<HostCheck, Words>, at: u64 },
    /// The look at the running server ended.
    Healthy { server: String, result: Result<Vec<Check>, Words>, at: u64 },
    /// A fix ran on the server.
    Fixed { server: String, fix: Fix, result: Result<(), Words>, at: u64 },
    /// What servers that take orders said of themselves while a piece of work ran.
    Heard(Vec<Told>),
    /// A mailbox was made, or why not. The password is the one the server made: it is shown once.
    MailboxMade { domain: String, local: String, result: Result<Option<Secret>, Words>, ended: Option<Box<EndedSignIns>> },
    /// What the test mail found: one line of the checks.
    MailTested { address: String, check: Check },
    /// The answer about the newest published version, or the reason there is none.
    Released { refresh: Box<Refresh>, list: Option<Box<Approved>> },
    /// The signed list that names the approved version, downloaded at the start of an installation.
    MailList(Box<Approved>),
    /// What a server said about its versions and its system.
    Facts { server: String, result: Result<Box<ServerFacts>, Words>, at: u64 },
    /// What the work of the Sync tab found.
    Sync(Box<crate::ws_sync::Answer>),
    /// The key store kept (or forgot) the part of a share link that opens a page.
    ShareKept { name: String, result: Result<(), Words> },
    /// What the work of the Sending tab found.
    Mail(Box<crate::ws_mail_work::Answer>),
    /// What the steps of the copy to the drive found.
    Drive(Box<crate::ws_drive::Answer>),
    /// What the groups file work wrote or read.
    GroupsFile(Box<crate::ws_groups_file::Answer>),
    /// What the work of "Add server" found.
    Vm(Box<crate::ws_vm_jobs::Answer>),
    /// What the work of the upgrade found, or a step of it that began or ended.
    Upgrade(Box<crate::ws_upgrade::Answer>),
    /// What the work of the move of a domain's DNS found.
    Move(Box<crate::ws_move_dns::Answer>),
    /// What the work of "Get a domain" found.
    Buy(Box<crate::ws_buy_jobs::Answer>),
    /// What the work of the stores of secrets found. A value that was read is in it and is printed as `***`.
    Secrets(Box<crate::ws_secrets::Answer>),
    /// What a look at the runs found.
    Runs(Box<crate::ws_runs::Answer>),
    Ci(Box<crate::ws_ci::Answer>),
    /// What the monitor found.
    Monitor(Box<crate::ws_monitor::Answer>),
    /// A step of an install began, or the install ended.
    Programs(Box<crate::ws_programs::Answer>),
    /// What the machines that serve the pages answered.
    Pages(Box<crate::ws_deploy::Answer>),
    /// What the mesh of the runners answered.
    Mesh(Box<crate::ws_mesh::Answer>),
    Fleet(Box<crate::ws_fleet::Answer>),
    NewSite(Box<crate::ws_newsite::Answer>),
    File(Box<crate::ws_openfile::Answer>),
    /// What a press of the login screen came to.
    Login(Box<crate::ws_login::Answer>),
    Ssh(Box<crate::ws_sshkeys::SshAnswer>),
    /// What one step of "Connect" of a page found.
    PageConnect { flow: u64, answer: Box<crate::ws_connect::Answer> },
    Zone { flow: u64, answer: Box<crate::ws_zone::Answer> },
    /// What the work on the requests found.
    Requests(Box<crate::ws_requests_work::Answer>),
    /// What the SQL relay backend answered.
    Databases(Box<crate::ws_databases::Answer>),
    Site(Box<crate::ws_site::Answer>),
    Access(Box<crate::ws_access::Answer>),
    Times(Box<crate::ws_times::Answer>),
    Watch(Box<crate::ws_watch::Answer>),
    Recovery(crate::ws_recovery::Answer),
    OldKeys(crate::ws_old_keys::Answer),
    Account(Box<crate::ws_accounts::Answer>),
    /// The question has its answer: the window is drawn anew.
    PasswordChecked,
    Team(crate::ws_team_work::Answer),
    /// One step of the install began, ended or stopped (sent while the job still runs).
    InstallStep { server: String, step: StepId, status: StepStatus },
    /// The install ended; `install` is what the steps came to.
    Installed { server: String, domain: String, install: Box<Install>, result: Result<Box<(HostCheck, SetUp)>, Words> },
    /// The look at the install ended.
    InstallLooked { server: String, result: Result<StepReports, Words>, at: u64 },
    /// One step was done again.
    StepApplied { server: String, step: StepId, result: Result<StepStatus, Words> },
}

/// What the window does after an answer was put in.
#[derive(Debug, Default)]
pub(crate) struct Next {
    /// The workspace changed: write it.
    pub(crate) save: bool,
    /// More work that follows from the answer.
    pub(crate) jobs: Vec<WsJob>,
    /// Links to open in the system browser after the window state lock is dropped.
    pub(crate) open_urls: Vec<String>,
    /// Texts for the clipboard, with what is said when they are there.
    pub(crate) copy: Vec<(String, crate::ws_copying::Copied)>,
    /// What the person wanted next when he logged in: it is done like a press.
    pub(crate) act: Option<crate::ws_actions::Act>,
    /// The dialog of the system is opened with this reason: one of the jobs waits for its answer.
    pub(crate) ask: Option<Words>,
}

impl Next {
    pub(crate) fn nothing() -> Next {
        Next::default()
    }

    pub(crate) fn save() -> Next {
        Next { save: true, ..Next::default() }
    }
}

/// The key store a job keeps keys in: the keyring the job was given (the device's, behind the gate), and
/// in a sample run (`None`) one in memory (nothing is kept anywhere).
fn key_store(keyring: Option<Arc<dyn KeyringStore>>) -> Box<dyn KeyStore> {
    match keyring {
        Some(keyring) => Box::new(KeyringKeys::new(keyring)),
        None => Box::new(MemoryKeyStore::new()),
    }
}

/// Seconds since 1970.
fn now() -> u64 {
    azul_appkit::update::unix_now()
}

/// The records with the states a look found: every record row of the view says how its line stands.
/// The rows are in the order of the records; the reverse name, when asked, comes last and is no record.
fn states_from(records: &[Expected], view: &AdvancedView) -> Vec<Expected> {
    let mut out = records.to_vec();
    for (record, row) in out.iter_mut().zip(view.rows.iter().filter(|r| r.kind == RowKind::Record)) {
        record.state = match row.state.key.as_str() {
            "azworkspace-adv-state-found" => State::Found,
            "azworkspace-adv-state-missing" => State::Missing,
            "azworkspace-adv-state-wrong" => State::Wrong(row.state.get("found").unwrap_or_default().to_string()),
            "azworkspace-adv-state-needs-change" => State::Wrong(row.old_lines.join(", ")),
            "azworkspace-adv-state-could-not-ask" => State::CouldNotAsk,
            _ => State::Waiting,
        };
    }
    out
}

/// The link that has the provider add the lines, signed. When that way is not there (no signing
/// service, one that does not answer or refuses, a provider without our template, name servers of
/// the user's own) the answer is the calm sentence of the lines to copy, never a failure.
fn apply_link(found: &Discovery, spec: &MailSpec, mail: MailMove, services: &Services) -> Result<String, Words> {
    let variables = domain_connect::mail_variables(spec)?;
    let dns = services.discovery_dns();
    // the company's page replaces what is in the way without a question about the mail: what DNS says now decides which lines it gets
    let mut lines = dns_records::mail_records(spec);
    if mail == MailMove::NotYet {
        dns_records::verify(dns.as_ref(), &mut lines);
    }
    let settings = found.settings.as_ref().ok_or_else(|| Words::new("azworkspace-dc-no-sync"))?;
    let request = ApplyRequest {
        settings,
        service: Service::MailStalwart,
        zone: &found.zone,
        host: found.host.as_deref(),
        variables: &variables,
        groups: domain_connect::mail_groups(&lines, mail),
        state: None,
        order: SignatureOrder::default(),
    };
    let server_ips: Vec<String> = spec.server_ip.iter().cloned().collect();
    let input = PathInput {
        discovery: found,
        can_sign: false,
        // the page offers the link only where the app cannot write the lines itself
        cloudflare_token: false,
        own_servers: dns_path::own_servers(dns.as_ref(), &found.zone, &found.name_servers, &server_ips),
        lines: lines.len(),
    };
    match dns_path::apply_or_rows(&input, &request, services.signer.as_deref()) {
        Applied::Link { url, .. } => Ok(url),
        Applied::Rows(choice) => Err(choice.sentence),
    }
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: WsJob, limits: &Limits) -> WsResult {
    run_with(job, limits, &mut |_| {})
}

/// The target a server is reached at: its address, its user, its key and the workspace's own
/// `known_hosts`. `None` while the server has no key.
pub(crate) fn target_of(ws: &Ws, server: &str) -> Option<Target> {
    let entry = ws.workspace.server(server)?;
    let key = entry.key.as_ref()?;
    Some(Target {
        host: entry.host.clone(),
        port: entry.port,
        user: entry.user.clone(),
        key_path: PathBuf::from(&key.path),
        known_hosts: ws.known_hosts(),
    })
}

/// The domain the mail of `server` is for: the one of the first setup, else the one it is set up for
/// ([`azworkspace_core::half`]), else the first domain.
pub(crate) fn mail_domain_of(ws: &Ws, server: &str) -> Option<String> {
    let setup = &ws.workspace.onboarding;
    if setup.server.as_deref() == Some(server) && !setup.domain.is_empty() {
        return Some(setup.domain.clone());
    }
    ws.workspace.domain_to_set_up(server).or_else(|| ws.workspace.domains.first()).map(|d| d.name.clone())
}

/// The job that sets up the mail program on `server`, once it has a key and its code was confirmed.
pub(crate) fn install_job(ws: &Ws, server: &str) -> Option<WsJob> {
    let entry = ws.workspace.server(server)?;
    entry.host_key.as_ref()?;
    Some(WsJob::Install {
        server: server.to_string(),
        way: Way::to(ws, server)?,
        domain: mail_domain_of(ws, server)?,
        install: Box::new(entry.install.clone()),
        lists: ws.services.sample_dns.is_none().then(|| ws.dir.clone()),
        services: ws.services_for(server),
    })
}

/// The job that runs `fix` on `server`: it needs the key and the confirmed code of the server.
pub(crate) fn fix_job(ws: &Ws, server: &str, fix: Fix) -> Option<WsJob> {
    ws.workspace.server(server)?.host_key.as_ref()?;
    Some(WsJob::ServerFix { server: server.to_string(), fix, way: Way::to(ws, server)?, domain: mail_domain_of(ws, server)?, services: ws.services_for(server) })
}

/// The mail of the person whose address is `local@domain`.
fn mail_at<'a>(ws: &'a mut Ws, local: &str, domain: &str) -> Option<&'a mut PersonMail> {
    ws.workspace.people.iter_mut().filter_map(|person| person.mail.as_mut()).find(|mail| mail.local_part == local && mail.is_at(domain))
}

/// The job that makes the mailbox of `local@domain` on `server`.
pub(crate) fn mailbox_job(ws: &Ws, server: &str, domain: &str, local: &str, asked: Asked) -> Option<WsJob> {
    ws.workspace.server(server)?.host_key.as_ref()?;
    let (of, at) = ws_orders::place_of(ws, server)?;
    Some(WsJob::MakeMailbox { of, at, door: ws.services.door.clone(), domain: domain.to_string(), local: local.to_string(), asked })
}

/// The job that sends a test mail to `address`, a mailbox of `domain` that was just made, with the
/// password the server made. It asks the page to say "sending".
fn test_mail_job(ws: &mut Ws, domain: &str, address: &str, password: Secret) -> Option<WsJob> {
    let server = mail_server_of(ws, domain)?;
    let way = Way::to(ws, &server)?;
    ws.mail_test = Some(MailTest { address: address.to_string(), check: None });
    Some(WsJob::TestMail { way, address: address.to_string(), password })
}

/// The server that holds the mail of `domain`: the one the domain names, else the one of the first
/// setup, else the first one that is a mail server.
pub(crate) fn mail_server_of(ws: &Ws, domain: &str) -> Option<String> {
    let named = ws.workspace.domain(domain).and_then(|d| d.mail_server.clone());
    let setup = ws.workspace.onboarding.server.clone();
    let first = ws.workspace.servers.iter().find(|s| s.roles.contains(&admin_model::ServerRole::Mail)).map(|s| s.id.clone());
    named.or(setup).or(first)
}

/// Does `work` with the mail server of `domain` on the server of `way`.
pub(crate) fn with_mail<T>(services: &Services, way: &Way, domain: &str, limits: &Limits, work: impl FnOnce(&MailServer<'_>) -> Outcome<T>) -> Outcome<T> {
    let spec = Spec::approved(domain, &services.approved, limits)?;
    work(&MailServer { orders: way, http: services.http.as_ref(), spec: &spec })
}

/// What a fix does on the server.
fn server_fix(mail: &MailServer<'_>, fix: Fix) -> Outcome<()> {
    match fix {
        Fix::RestartService => mail.restart(),
        Fix::OpenPorts => mail.open_ports(),
        Fix::GetCertificate => mail.get_certificate(),
        Fix::AddDnsRecords | Fix::AtTheHost | Fix::InstallAgain | Fix::AddKey | Fix::SendAgain | Fix::SaveBackup => Err(Words::new("azworkspace-fix-not-here")),
    }
}

/// The job that asks for the newest published version of the mail program.
pub(crate) fn releases_job(ws: &Ws) -> WsJob {
    WsJob::Releases {
        previous: ws.releases.cache.clone(),
        store: ws.services.sample_dns.is_none().then(|| ws.dir.join(crate::ws::RELEASES_FILE)),
        services: ws.services.clone(),
    }
}

/// The job that reads the versions on `server`: it needs the key and the confirmed code of the server.
pub(crate) fn facts_job(ws: &Ws, server: &str) -> Option<WsJob> {
    ws.workspace.server(server)?.host_key.as_ref()?;
    Some(WsJob::Facts { server: server.to_string(), way: Way::to(ws, server)?, domain: mail_domain_of(ws, server)?, services: ws.services_for(server) })
}

/// The job that looks at the install of `server`.
pub(crate) fn look_install_job(ws: &Ws, server: &str) -> Option<WsJob> {
    ws.workspace.server(server)?.host_key.as_ref()?;
    Some(WsJob::LookInstall {
        server: server.to_string(),
        way: Way::to(ws, server)?,
        domain: mail_domain_of(ws, server)?,
        services: ws.services_for(server),
    })
}

/// The job that looks at the running mail server.
pub(crate) fn health_job(ws: &Ws, server: &str) -> Option<WsJob> {
    let entry = ws.workspace.server(server)?;
    entry.host_key.as_ref()?;
    Some(WsJob::Health { server: server.to_string(), host: entry.host.clone(), way: Way::to(ws, server)?, domain: mail_domain_of(ws, server)?, services: ws.services_for(server) })
}

/// The look a press of "Check" on a server starts: the health of the mail server when the install
/// is done, else the look at the host.
pub(crate) fn check_job(ws: &Ws, server: &str) -> Option<WsJob> {
    // nobody confirmed the key of the server yet: it is read again, and the question comes back
    if let Some(entry) = ws.workspace.server(server).filter(|s| s.host_key.is_none()) {
        return Some(WsJob::ScanHostKey { server: entry.id.clone(), host: entry.host.clone(), port: entry.port, known_hosts: ws.known_hosts(), services: ws.services.clone() });
    }
    let installed = ws.workspace.server(server).is_some_and(|s| s.install.next_to_run().is_none());
    if installed {
        if let Some(job) = health_job(ws, server) {
            return Some(job);
        }
    }
    host_check_job(ws, server)
}

/// The job that does `step` of the install on `server` again.
pub(crate) fn apply_step_job(ws: &Ws, server: &str, step: StepId) -> Option<WsJob> {
    ws.workspace.server(server)?.host_key.as_ref()?;
    Some(WsJob::ApplyStep {
        server: server.to_string(),
        way: Way::to(ws, server)?,
        domain: mail_domain_of(ws, server)?,
        step,
        services: ws.services_for(server),
    })
}

/// Keeps the last answer about the newest version in its file, so that "last checked" outlives a
/// run. A file that cannot be written costs nothing: the next run asks again.
fn keep_releases(path: &std::path::Path, cache: &ReleaseCache) {
    if let Ok(text) = serde_json::to_vec(cache) {
        let _kept = azul_appkit::update::write_bytes(path, &text);
    }
}

/// Runs `job`, handing `emit` what the job has to say before it ends.
#[allow(clippy::too_many_lines)] // one match: a job, its work
pub(crate) fn run_with(job: WsJob, limits: &Limits, emit: &mut dyn FnMut(WsResult)) -> WsResult {
    match job {
        // The workspace first: it has the state of the other file (`team_file`).
        WsJob::Save { dir, workspace, team } => WsResult::Saved(admin_model::save(&dir, &workspace, limits).and_then(|()| match team {
            TeamSave::Write(file) => azworkspace_core::team_file::save(&dir, &file),
            TeamSave::Forget => azworkspace_core::team_file::forget(&dir),
            TeamSave::Leave => Ok(()),
        })),
        WsJob::Discover { domain, services } => {
            let dns = services.discovery_dns();
            let result = domain_connect::discover(dns.as_ref(), services.http.as_ref(), &domain, Service::MailStalwart, limits);
            WsResult::Discovered { domain, result, can_sign: services.can_sign() }
        }
        WsJob::Identify { typed, services } => {
            let dns = services.discovery_dns();
            let bootstrap = Bootstrap::builtin();
            let rdap = Rdap::new(services.http.as_ref(), &bootstrap, limits.clone());
            let result = domain_facts::identify(dns.as_ref(), &rdap, &typed, limits).map(Box::new);
            WsResult::Identified { typed, result }
        }
        WsJob::Available { name, services } => {
            let dns = services.discovery_dns();
            let bootstrap = Bootstrap::builtin();
            let rdap = Rdap::new(services.http.as_ref(), &bootstrap, limits.clone());
            WsResult::Available { result: domain_facts::availability(dns.as_ref(), &rdap, &name, limits).map(Box::new) }
        }
        WsJob::Wait { name, services } => {
            let at = now();
            let dns = services.discovery_dns();
            let bootstrap = Bootstrap::builtin();
            let rdap = Rdap::new(services.http.as_ref(), &bootstrap, limits.clone());
            let result = domain_facts::look(dns.as_ref(), &rdap, &name, i64::try_from(at).unwrap_or(i64::MAX), limits).map(Box::new);
            WsResult::Waited { result, at }
        }
        WsJob::CfCheck { domain, company, token, services } => {
            let result = token.clone().read(services.keyring.as_ref(), &domain, company).and_then(|key| crate::ws_cloudflare::check(services.http.as_ref(), limits, &domain, &key));
            WsResult::CfChecked { domain, company, key: token, result }
        }
        WsJob::CfKeep { domain, company, typed, services } => {
            let result = crate::ws_cloudflare::keep(services.http.as_ref(), services.keyring.as_ref(), limits, &domain, company, &typed);
            WsResult::CfKept { domain, company, typed, result }
        }
        WsJob::CfWrite { domain, company, token, records, in_the_way, services } => {
            let wanted = Wanted { zone: domain.clone(), records, template: None };
            let result = crate::ws_cloudflare::write_from(services.http.as_ref(), services.keyring.as_ref(), limits, &wanted, company, token, in_the_way);
            WsResult::CfWritten { domain, company, result }
        }
        WsJob::Look { domain, records, source, ptr, services } => {
            let at = now();
            let net = services.zone_net_for(&records);
            let request = AdvancedRequest { zone: domain.clone(), records: records.clone(), source, ptr };
            let view = advanced::advanced(net.as_ref(), &request, i64::try_from(at).unwrap_or(i64::MAX));
            let records = states_from(&records, &view);
            WsResult::Looked { domain, records, view: Box::new(view), at }
        }
        WsJob::ApplyLink { domain, discovery, spec, mail, services } => {
            let result = apply_link(&discovery, &spec, mail, &services);
            WsResult::ApplyLink { domain, result }
        }
        WsJob::KeepShare { name, part, keyring } => {
            let keys = key_store(keyring);
            let result = match &part {
                Some(part) => keys.put(&name, part.secret()),
                None => keys.remove(&name),
            };
            WsResult::ShareKept { name, result }
        }
        WsJob::ImportKey { label, pasted, keyring } => WsResult::KeyReady(ssh_keys::import_pasted(key_store(keyring).as_ref(), &label, pasted, limits)),
        WsJob::MakeKey { label, keyring } => WsResult::KeyReady(ssh_keys::generate_in_store(key_store(keyring).as_ref(), &label)),
        WsJob::ScanHostKey { server, host, port, known_hosts, services } => {
            let result = ssh::check_host_key(services.ssh.as_ref(), &known_hosts, &host, port);
            WsResult::HostScanned { server, result }
        }
        WsJob::PinHostKey { server, known_hosts, key } => {
            let result = ssh::pin(&known_hosts, &key);
            WsResult::HostPinned { server, fingerprint: key.fingerprint, result }
        }
        WsJob::HostCheck { server, asked, services } => {
            let result = match &asked {
                AskHost::Order(way) => {
                    let result = look_at_host(way);
                    way.tell(emit);
                    result
                }
                AskHost::Script(target) => stalwart_ssh::check_host(services.ssh.as_ref(), target, limits),
            };
            WsResult::HostChecked { server, result, at: now() }
        }
        WsJob::Install { server, way, domain, mut install, lists, mut services } => {
            let result: Result<Box<(HostCheck, SetUp)>, Words> = (|| {
                let host = look_at_host(&way)?;
                let time = i64::try_from(now()).unwrap_or(i64::MAX);
                if let Some(list) = lists.zip(services.azlin.as_deref()).and_then(|(dir, azlin)| crate::ws_mail_release::fetch(azlin, &dir, services.approved.serial, time)) {
                    services.approved = Arc::new(Approved::default().with_list(Some(list.clone())));
                    emit(WsResult::MailList(Box::new(list)));
                }
                // the version Azlin checked last, not the one a first try wrote down: its files may be gone. A server that has
                // a version keeps it (the Download step)
                let set_up = with_mail(&services, &way, &domain, limits, |mail| {
                    mail.set_up(&host, time, &mut install, &mut |step, event| {
                        let status = match event {
                            Event::Started => StepStatus::Running,
                            Event::Done(state) => StepStatus::Done(*state),
                            Event::Failed(words) => StepStatus::Failed(words.clone()),
                        };
                        emit(WsResult::InstallStep { server: server.clone(), step, status });
                    })
                })?;
                Ok(Box::new((host, set_up)))
            })();
            way.tell(emit);
            WsResult::Installed { server, domain, install, result }
        }
        WsJob::Health { server, host, way, domain, services } => {
            let at = now();
            let time = i64::try_from(at).unwrap_or(i64::MAX);
            let result = with_mail(&services, &way, &domain, limits, |mail| mail.health(&host, services.reach.as_ref(), time));
            way.tell(emit);
            WsResult::Healthy { server, result, at }
        }
        WsJob::ServerFix { server, fix, way, domain, services } => {
            let result = with_mail(&services, &way, &domain, limits, |mail| server_fix(mail, fix));
            way.tell(emit);
            WsResult::Fixed { server, fix, result, at: now() }
        }
        WsJob::MakeMailbox { of, at, door, domain, local, asked } => {
            let came = door.password(&at, &format!("{local}@{domain}"), asked);
            // the number of the order is used up also when the server refused it
            emit(WsResult::Heard(vec![Told { of, orders: came.orders, met: came.met }]));
            let (result, ended) = match came.result {
                Ok(Got::NewPassword { password, ended }) => (Ok(Some(password)), Some(ended)),
                Ok(Got::Mailbox(Made::ByTheServer(password))) => (Ok(Some(password)), None),
                Ok(Got::Mailbox(Made::AsTyped)) => (Ok(None), None),
                Err(words) => (Err(words), None),
            };
            WsResult::MailboxMade { domain, local, result, ended }
        }
        WsJob::TestMail { way, address, password } => {
            let check = match way.give(|door, at| door.try_mailbox(at, &address, &password)) {
                Ok(found) => test_mail::check_of(&found),
                Err(words) => Check::new("test-mail", Level::Fail, words),
            };
            way.tell(emit);
            WsResult::MailTested { address, check }
        }
        WsJob::Releases { previous, store, services } => {
            let at = now();
            let refresh = upgrade::refresh(services.http.as_ref(), &Endpoints::production(), upgrade::RELEASES_API, previous.as_ref(), i64::try_from(at).unwrap_or(i64::MAX), limits);
            let folder = store.as_deref().and_then(std::path::Path::parent).map(std::path::Path::to_path_buf);
            if let Some(path) = store.filter(|_| !matches!(refresh.state, RefreshState::Offline(_))) {
                keep_releases(&path, &refresh.cache);
            }
            // the signed list of the approved version lies beside it; a sample run asks for none
            let time = i64::try_from(at).unwrap_or(i64::MAX);
            let list = folder.zip(services.azlin.as_deref()).and_then(|(dir, azlin)| crate::ws_mail_release::fetch(azlin, &dir, services.approved.serial, time));
            WsResult::Released { refresh: Box::new(refresh), list: list.map(Box::new) }
        }
        WsJob::Facts { server, way, domain, services } => {
            let result = way.look_drive().and_then(|drive| with_mail(&services, &way, &domain, limits, |mail| mail.facts(&drive))).map(Box::new);
            way.tell(emit);
            WsResult::Facts { server, result, at: now() }
        }
        WsJob::Sync(job) => WsResult::Sync(Box::new(crate::ws_sync::run(*job, emit))),
        WsJob::Mail(job) => WsResult::Mail(Box::new(crate::ws_mail_work::run(*job, limits, emit))),
        WsJob::Drive(job) => WsResult::Drive(Box::new(crate::ws_drive::run(*job, emit))),
        WsJob::GroupsFile(job) => WsResult::GroupsFile(Box::new(crate::ws_groups_file::run(*job))),
        WsJob::Vm(job) => WsResult::Vm(Box::new(crate::ws_vm_jobs::run(*job, limits))),
        WsJob::Upgrade(job) => WsResult::Upgrade(Box::new(crate::ws_upgrade::run(*job, limits, emit))),
        WsJob::Move(job) => WsResult::Move(Box::new(crate::ws_move_dns::run(*job, limits))),
        WsJob::Buy(job) => WsResult::Buy(Box::new(crate::ws_buy_jobs::run(*job, limits))),
        WsJob::Runs(job) => WsResult::Runs(Box::new(crate::ws_runs::run(*job))),
        WsJob::Ci(job) => WsResult::Ci(Box::new(crate::ws_ci::run(*job))),
        WsJob::Secrets(job) => WsResult::Secrets(Box::new(crate::ws_secrets::run(*job, limits))),
        WsJob::Monitor(job) => WsResult::Monitor(Box::new(crate::ws_monitor::run(*job))),
        WsJob::Programs(job) => WsResult::Programs(Box::new(crate::ws_programs::run(*job, &mut |answer| emit(WsResult::Programs(Box::new(answer)))))),
        WsJob::Pages(job) => WsResult::Pages(Box::new(crate::ws_deploy::run(*job))),
        WsJob::NewSite(job) => WsResult::NewSite(Box::new(crate::ws_newsite::run_in_turn(*job, crate::ws_accounts::TURN, &mut |said| emit(WsResult::NewSite(Box::new(said)))))),
        WsJob::File(job) => WsResult::File(Box::new(crate::ws_openfile::run(*job, &mut |said| emit(WsResult::File(Box::new(said)))))),
        WsJob::Fleet(job) => WsResult::Fleet(Box::new(crate::ws_fleet::run(*job, &mut |said| emit(WsResult::Fleet(Box::new(said)))))),
        WsJob::Mesh(job) => WsResult::Mesh(Box::new(crate::ws_mesh::run(*job))),
        WsJob::Login(job) => WsResult::Login(Box::new(crate::ws_login::run(*job, limits))),
        WsJob::Ssh(job) => WsResult::Ssh(Box::new(crate::ws_sshkeys::run(*job, limits, emit))),
        WsJob::Site(job) => WsResult::Site(Box::new(crate::ws_site::run(*job))),
        WsJob::PageConnect(job) => WsResult::PageConnect { flow: job.flow, answer: Box::new(crate::ws_connect::run(*job)) },
        WsJob::Zone(job) => WsResult::Zone { flow: job.flow, answer: Box::new(crate::ws_zone::run(*job)) },
        WsJob::Requests(job) => WsResult::Requests(Box::new(crate::ws_host_requests::run(*job))),
        WsJob::Times(job) => WsResult::Times(Box::new(crate::ws_times::run(*job))),
        WsJob::Watch(job) => WsResult::Watch(Box::new(crate::ws_watch::run(*job))),
        WsJob::Recovery(job) => WsResult::Recovery(crate::ws_recovery::run(*job)),
        WsJob::OldKeys(job) => WsResult::OldKeys(crate::ws_old_keys::run(*job)),
        WsJob::Account(job) => WsResult::Account(Box::new(crate::ws_accounts::run(&job, limits))),
        WsJob::Password(job) => {
            crate::ws_person::check_password(&job, &mut || emit(WsResult::PasswordChecked));
            WsResult::PasswordChecked
        }
        WsJob::Proof(job) => WsResult::Proof(crate::ws_proof::run(&job)),
        WsJob::Team(job) => WsResult::Team(crate::ws_team_work::run(*job)),
        WsJob::Databases(job) => WsResult::Databases(Box::new(crate::ws_databases::run(*job))),
        WsJob::Access(job) => WsResult::Access(Box::new(crate::ws_access::run(*job, &mut |answer| emit(WsResult::Access(Box::new(answer)))))),
        WsJob::LookInstall { server, way, domain, services } => {
            let result = with_mail(&services, &way, &domain, limits, |mail| mail.check_all());
            way.tell(emit);
            WsResult::InstallLooked { server, result, at: now() }
        }
        WsJob::ApplyStep { server, way, domain, step, services } => {
            let result = with_mail(&services, &way, &domain, limits, |mail| mail.apply_step(step)).map(StepStatus::Done);
            way.tell(emit);
            WsResult::StepApplied { server, step, result }
        }
    }
}

/// Puts an answer into the state. The jobs that follow are counted by the one that starts them, not here.
pub(crate) fn apply(ws: &mut Ws, result: WsResult) -> Next {
    let next = ws.uncounted(|ws| put_in(ws, result));
    // whatever the job was: a key that it made or took away changes what a backup still needs
    if ws.services.proven.take_changed() {
        ws.look_keys();
    }
    next
}

#[allow(clippy::too_many_lines)] // one match: an answer, its effect
fn put_in(ws: &mut Ws, result: WsResult) -> Next {
    match result {
        WsResult::Saved(result) => {
            ws.saving = false;
            let again = std::mem::take(&mut ws.save_again);
            // what was decided about access is carried out once the newest state is on the disk
            let is_newest = result.is_ok() && !again;
            let mut next = crate::ws_access::saved(ws, result, again);
            if is_newest {
                next.jobs.extend(crate::ws_key_work::after_save(ws));
            }
            Next { save: next.save || again, ..next }
        }
        WsResult::Identified { typed, result } => {
            // the user typed on: the answer is for another name
            if ws.drafts.domain.trim().to_ascii_lowercase() != typed {
                return Next::nothing();
            }
            match result {
                Ok(facts) => {
                    let calm = matches!(facts.next(), domain_facts::Next::Provider(_));
                    let words = facts.sentence();
                    ws.onboard.quick = if calm { Quick::Good(words) } else { Quick::Problem(words) };
                    ws.onboard.picker.identified(facts);
                }
                Err(words) => ws.onboard.quick = Quick::Problem(words),
            }
            Next::nothing()
        }
        WsResult::Available { result } => {
            match result {
                Ok(found) => ws.onboard.picker.available(found),
                Err(words) => ws.onboard.picker.failed_name = Some(words),
            }
            Next::nothing()
        }
        WsResult::CfChecked { domain, company, key, result } => {
            crate::ws_cloudflare::check_ended(ws, &domain, company, &key, crate::ws_cloudflare::checked(result));
            Next::nothing()
        }
        WsResult::CfKept { domain, company, typed, result } => {
            crate::ws_cloudflare::kept(ws, &domain, company, &typed, result);
            Next::nothing()
        }
        WsResult::CfWritten { domain, company, result } => {
            let wrote = result.is_ok();
            crate::ws_cloudflare::said(ws, &domain, company, crate::ws_cloudflare::written(result));
            // a sample run: the sample zone now holds every line
            if wrote && ws.services.sample_dns.is_some() {
                ws.services.sample_dns = Some(usize::MAX);
            }
            // the lines are read back from DNS at once: only that turns a line green
            let jobs = if wrote { crate::ws_actions::look_job(ws, &domain).into_iter().collect() } else { Vec::new() };
            Next { jobs, ..Next::default() }
        }
        WsResult::Waited { result, at } => {
            if let Some(domain) = ws.onboard.picker.waited(result, at) {
                ws.drafts.domain = domain;
            }
            Next::nothing()
        }
        WsResult::Discovered { domain, result, can_sign } => {
            let company = crate::ws_cloudflare::company_of(ws, &domain);
            let view = ws.domain_view(&domain);
            view.can_sign = can_sign;
            match result {
                Ok(found) => {
                    view.failed = None;
                    let route = found.route(can_sign);
                    let provider = found.provider_name();
                    view.discovery = Some(found);
                    if let Some(entry) = ws.workspace.domain_mut(&domain) {
                        // the company the user chose on page 1 stays when the provider's page says nothing, and when the page calls itself
                        // something else ("IONOS (domainconnect.ionos.com)"): the field for its key goes by the name that the app knows
                        let known = |name: &Option<String>| name.as_deref().is_some_and(|name| crate::ws_cloudflare::known(name).is_some());
                        if provider.is_some() && (known(&provider) || !known(&entry.provider)) {
                            entry.provider = provider;
                        }
                        entry.path = match route {
                            Route::Automatic => ConnectPath::Connect,
                            Route::Checklist { .. } => ConnectPath::Checklist,
                        };
                    }
                    if company != crate::ws_cloudflare::company_of(ws, &domain) {
                        crate::ws_cloudflare::company_changed(ws, &domain);
                    }
                    Next::save()
                }
                Err(words) => {
                    view.discovery = None;
                    view.failed = Some(words);
                    Next::nothing()
                }
            }
        }
        WsResult::Looked { domain, records, view: found, at } => {
            let view = ws.domain_view(&domain);
            view.adv = Some(found);
            view.looked_at = at;
            ws.workspace.note_lines(&domain, records, at);
            Next::save()
        }
        WsResult::ApplyLink { domain, result } => match result {
            Ok(url) => {
                ws.sheet = Sheet::Connect { domain, url };
                Next::nothing()
            }
            Err(words) => {
                // the provider's page is not on offer now: the lines to copy are the page
                let view = ws.domain_view(&domain);
                view.can_sign = false;
                view.advanced = true;
                ws.notice = Some(words);
                Next::nothing()
            }
        },
        WsResult::ShareKept { name, result } => {
            // the link of a page whose key could not be kept is no link: the page waits for a new one
            if let Err(words) = result {
                if let Some(page) = name.strip_prefix(azworkspace_core::page_link::SHARE_STORE_PREFIX) {
                    let _gone = ws.workspace.drop_page_link(page);
                }
                ws.notice = Some(words);
                return Next::save();
            }
            Next::nothing()
        }
        WsResult::KeyReady(result) => {
            match result {
                Ok(key) if key.generated => {
                    ws.key_work = crate::ws_servers::KeyWork::Idle;
                    crate::ws_sshkeys::note_key(ws, &key, Name::ForNow(String::new()));
                    // whoever pasted a key of their own meanwhile keeps it, and the sheet they type in stays as it is
                    if ws.pending_key.is_none() {
                        ws.pending_key = Some(key);
                    }
                    // its public half may be at the provider before the server is in the list
                    return Next::save();
                }
                Ok(key) => {
                    // the pasted text is let go
                    azworkspace_core::secrets_flow::wipe(&mut ws.drafts.key_text);
                    ws.key_more = crate::ws_servers::KeyMore::Shut;
                    // back to the page that asked
                    if ws.sheet == Sheet::Key {
                        ws.notice = None;
                        ws.close_sheet();
                    }
                    // in the list by the name that it has in the keychain, wherever it is used
                    let name = Name::Fixed(key.label.clone());
                    crate::ws_sshkeys::note_key(ws, &key, name);
                    // outside the first setup it is for "Add server"
                    if !ws.onboarding_open {
                        crate::ws_vm_picker::take_own(ws, key);
                        return Next::save();
                    }
                    ws.pending_key = Some(key);
                    return Next::save();
                }
                Err(words) => {
                    // a pasted text is let go whatever came of it
                    azworkspace_core::secrets_flow::wipe(&mut ws.drafts.key_text);
                    ws.key_work = crate::ws_servers::KeyWork::Idle;
                    ws.notice = Some(words);
                }
            }
            Next::nothing()
        }
        WsResult::HostScanned { server, result } => host_scanned(ws, &server, result),
        WsResult::HostPinned { server, fingerprint, result } => match result {
            Ok(()) => {
                ws.sheet = Sheet::None;
                // the first setup goes on to the look at the server
                if ws.onboarding_open && ws.workspace.onboarding.page == admin_model::Page::Fingerprint {
                    ws.workspace.onboarding.next();
                }
                let mut next = Next::save();
                if let Some(entry) = ws.workspace.server_mut(&server) {
                    entry.host_key = Some(fingerprint);
                }
                next.jobs.extend(crate::ws_vm_picker::first_job(ws, &server));
                next
            }
            Err(words) => {
                ws.notice = Some(words);
                Next::nothing()
            }
        },
        WsResult::InstallStep { server, step, status } => {
            let finished = !matches!(status, StepStatus::Running);
            if let Some(entry) = ws.workspace.server_mut(&server) {
                entry.install.set(step, status);
            }
            if finished {
                Next::save()
            } else {
                Next::nothing()
            }
        }
        WsResult::Installed { server, domain, install, result } => installed(ws, &server, &domain, *install, result),
        WsResult::Fixed { server, fix, result, at } => match result {
            Ok(()) => {
                let words = Words::new(match fix {
                    Fix::RestartService => "azworkspace-fix-done-restart",
                    Fix::OpenPorts => "azworkspace-fix-done-open-ports",
                    _ => "azworkspace-fix-done-certificate",
                });
                if fix == Fix::GetCertificate && !ws.cert_asked.contains(&server) {
                    ws.cert_asked.push(server.clone());
                }
                ws.workspace.note_done(&server, at, Went::Well, words.clone());
                ws.notice = Some(words);
                // the look at the server shows what the fix changed
                let mut next = Next::save();
                next.jobs.extend(health_job(ws, &server));
                next
            }
            Err(words) => {
                ws.workspace.note_done(&server, at, Went::Wrong, words.clone());
                ws.notice = Some(words);
                Next::save()
            }
        },
        WsResult::Heard(heard) => {
            ws_orders::keep_all(ws, heard);
            Next::save()
        }
        WsResult::MailboxMade { domain, local, result, ended } => {
            ws.password_runs = false;
            let address = format!("{local}@{domain}");
            let mut next = Next::save();
            let log = if ended.is_some() { "azworkspace-password-made-log" } else { "azworkspace-mailbox-made-log" };
            let ways = ended.clone();
            let made = match result {
                Ok(Some(secret)) => {
                    // the password is shown once, in the sheet, and kept nowhere; a test mail with it follows
                    for words in ended.iter().flat_map(|ended| ended.open.clone()) {
                        // the sheet may be closed before this is read
                        ws.log(now(), words);
                    }
                    ws.sheet = Sheet::Password { address: address.clone(), password: secret.expose().to_string(), ended };
                    next.jobs.extend(test_mail_job(ws, &domain, &address, secret));
                    if crate::ws_drive_key::note_of(ws).is_some() {
                        // the look finds a mailbox without a rule and sends the rules
                        next.jobs.extend(crate::ws_sync::look_job(ws));
                    }
                    Mailbox::Yes
                }
                Ok(None) => Mailbox::Failed(Words::new("azworkspace-mailbox-no-password").arg("address", &address)),
                Err(words) => {
                    if let Some(mail) = mail_at(ws, &local, &domain) {
                        // a mailbox that is there stays made, whatever kept it from a new password
                        mail.mailbox = match &mail.mailbox {
                            _ if words.key == GONE => Mailbox::No,
                            Mailbox::Yes => Mailbox::Yes,
                            _ => Mailbox::Failed(words.clone()),
                        };
                    }
                    if words.key == UNSURE {
                        // nobody has the new password: that stays in the activity when the notice is gone
                        ws.log(now(), words.clone());
                    }
                    ws.notice = Some(words);
                    return next;
                }
            };
            match &made {
                Mailbox::Failed(words) => ws.notice = Some(words.clone()),
                _ => ws.log(now(), Words::new(log).arg("address", &address)),
            }
            let made_now = made == Mailbox::Yes;
            if made_now {
                crate::ws_access::mailbox_made(ws, &address, ways.as_deref());
            }
            if let Some(mail) = mail_at(ws, &local, &domain) {
                mail.mailbox = made;
            }
            if made_now && ws.onboarding_open && ws.workspace.onboarding.page == Page::FirstAddress {
                ws.workspace.onboarding.next();
            }
            next
        }
        WsResult::MailTested { address, check } => {
            // the line goes to the activity as well: the sheet that shows it may be closed by now
            ws.log(now(), check.words.clone());
            if let Some(test) = ws.mail_test.as_mut().filter(|test| test.address == address) {
                test.check = Some(check);
            }
            Next::nothing()
        }
        WsResult::MailList(list) => {
            ws.services.approved = Arc::new(Approved::default().with_list(Some(*list)));
            Next::nothing()
        }
        WsResult::Released { refresh, list } => {
            let Refresh { cache, state } = *refresh;
            ws.releases = Releases { cache: (cache != ReleaseCache::default()).then_some(cache), last: Some(state), asked_at: ws.releases.asked_at };
            if let Some(list) = list {
                ws.services.approved = Arc::new(Approved::default().with_list(Some(*list)));
            }
            Next::nothing()
        }
        WsResult::Facts { server, result, at } => {
            let look = VersionsLook { server: server.clone(), at, facts: result.map(|f| *f) };
            // the saved version follows the server: the Overview reads it before the first look of a run
            let found = crate::ws_versions::stalwart_of(&look).map(|version| format!("stalwart {version}"));
            let saved = ws.workspace.server_mut(&server).map(|entry| &mut entry.install.version);
            let save = match (saved, found) {
                (Some(saved), Some(found)) if saved.as_deref().and_then(upgrade::parse_version) != upgrade::parse_version(&found) => {
                    *saved = Some(found);
                    true
                }
                _ => false,
            };
            match ws.versions.iter_mut().find(|l| l.server == server) {
                Some(entry) => *entry = look,
                None => ws.versions.push(look),
            }
            Next { save, ..Next::nothing() }
        }
        WsResult::Sync(answer) => crate::ws_sync::apply(ws, *answer),
        WsResult::Mail(answer) => crate::ws_mail_work::apply(ws, *answer),
        WsResult::Drive(answer) => crate::ws_drive::apply(ws, *answer),
        WsResult::GroupsFile(answer) => crate::ws_groups_file::apply(ws, *answer),
        WsResult::Vm(answer) => crate::ws_vm_picker::apply(ws, *answer),
        WsResult::Upgrade(answer) => crate::ws_upgrade::apply(ws, *answer),
        WsResult::Move(answer) => crate::ws_move_dns::apply(ws, *answer),
        WsResult::Buy(answer) => crate::ws_buy::apply(ws, *answer),
        WsResult::Secrets(answer) => crate::ws_secrets::apply(ws, *answer),
        WsResult::Runs(answer) => crate::ws_runs::apply(ws, *answer),
        WsResult::Ci(answer) => crate::ws_ci::apply(ws, *answer),
        WsResult::Monitor(answer) => crate::ws_monitor::apply(ws, *answer),
        WsResult::Programs(answer) => crate::ws_host_programs::apply(ws, *answer),
        WsResult::Pages(answer) => crate::ws_host_deploy::apply(ws, *answer),
        WsResult::NewSite(answer) => crate::ws_host_newsite::apply(ws, *answer),
        WsResult::File(answer) => crate::ws_host_openfile::apply(ws, *answer),
        WsResult::Fleet(answer) => crate::ws_host_fleet::apply(ws, *answer),
        WsResult::Mesh(answer) => crate::ws_host_mesh::apply(ws, *answer),
        WsResult::Login(answer) => crate::ws_host_login::apply(ws, *answer),
        WsResult::Ssh(answer) => crate::ws_sshkeys::apply(ws, *answer),
        WsResult::Site(answer) => crate::ws_host_site::apply(ws, *answer),
        WsResult::PageConnect { flow, answer } => crate::ws_host_connect::apply(ws, flow, *answer),
        WsResult::Zone { flow, answer } => crate::ws_host_zone::apply(ws, flow, *answer),
        WsResult::Requests(answer) => crate::ws_host_requests::apply(ws, *answer),
        WsResult::Times(answer) => crate::ws_host_times::apply(ws, *answer),
        WsResult::Watch(answer) => crate::ws_watch::apply(ws, *answer),
        WsResult::Recovery(answer) => crate::ws_recovery::apply(ws, answer),
        WsResult::OldKeys(answer) => crate::ws_old_keys::apply(ws, answer),
        WsResult::Account(answer) => crate::ws_accounts::apply(ws, *answer),
        WsResult::PasswordChecked => Next::nothing(),
        WsResult::Proof(answer) => crate::ws_proof::apply(ws, answer),
        WsResult::Team(answer) => crate::ws_team::apply(ws, answer),
        WsResult::Databases(answer) => crate::ws_host_databases::apply(ws, *answer),
        WsResult::Access(answer) => crate::ws_access::apply(ws, *answer),
        WsResult::InstallLooked { server, result, at, .. } => {
            install_looked(ws, &server, result, at);
            Next::nothing()
        }
        WsResult::StepApplied { server, step, result } => match result {
            Ok(status) => {
                if let Some(entry) = ws.workspace.server_mut(&server) {
                    entry.install.set(step, status);
                }
                let mut next = Next::save();
                next.jobs.extend(look_install_job(ws, &server));
                next
            }
            Err(words) => {
                if let Some(entry) = ws.workspace.server_mut(&server) {
                    entry.install.set(step, StepStatus::Failed(words.clone()));
                }
                ws.notice = Some(words);
                Next::save()
            }
        },
        WsResult::Healthy { server, result, at } => {
            let Some(entry) = ws.workspace.server_mut(&server) else {
                return Next::nothing();
            };
            entry.checked_at = at;
            entry.checks = match result {
                Ok(checks) => checks,
                Err(words) => vec![no_connection(words)],
            };
            Next::save()
        }
        WsResult::HostChecked { server, result, at } => {
            let Some(entry) = ws.workspace.server_mut(&server) else {
                return Next::nothing();
            };
            entry.checked_at = at;
            match result {
                Ok(found) => {
                    let moved = !found.report.ipv4.is_empty() && entry.ipv4.as_deref() != Some(found.report.ipv4.as_str());
                    if moved {
                        entry.ipv4 = Some(found.report.ipv4.clone());
                    }
                    entry.checks = found.checks;
                    if moved {
                        ws.workspace.plan_lines_of(&server);
                    }
                    // the line of the sign-in key, and the move to the hybrid key where the server takes it
                    let mut next = Next::save();
                    next.jobs.extend(crate::ws_sshkeys::after_look(ws, &server, &found.report.openssh));
                    next.jobs.extend(crate::ws_host_fleet::find_job(ws, &server));
                    next.jobs.extend(ws_orders::close_left_shell(ws, &server, Looks::Person));
                    next
                }
                Err(words) => {
                    entry.checks = vec![no_connection(words)];
                    Next::save()
                }
            }
        }
    }
}

/// Whether the server answered and took neither the key nor the password.
fn refused_key(words: &Words) -> bool {
    matches!(words.key.as_str(), "azworkspace-ssh-auth-failed" | "azworkspace-ssh-password-refused" | "azworkspace-ssh-password-expired")
}

/// Why a server could not be looked at. One that refused the key gets the button that puts the key there with the password.
pub(crate) fn no_connection(words: Words) -> Check {
    let refused = refused_key(&words);
    let check = Check::new("connect", Level::Fail, words);
    if refused { check.fixed_by(Fix::AddKey) } else { check }
}

/// The install ended: what the steps came to, the keys the server made, the lines to add.
fn installed(ws: &mut Ws, server: &str, domain: &str, install: Install, result: Result<Box<(HostCheck, SetUp)>, Words>) -> Next {
    let Some(entry) = ws.workspace.server_mut(server) else {
        return Next::nothing();
    };
    entry.install = install;
    let mut next = Next::save();
    match result {
        Ok(done) => {
            let (host, SetUp { installed, drift }) = *done;
            let version = format!("stalwart {}", installed.version);
            entry.checks = installed.checks;
            entry.checked_at = now();
            entry.note(now(), Went::Well, Words::new("azworkspace-history-mail").arg("version", &version));
            entry.install.version = Some(version);
            if !host.report.ipv4.is_empty() {
                entry.ipv4 = Some(host.report.ipv4.clone());
            }
            if let Some(found) = ws.workspace.domain_mut(domain) {
                found.dkim = installed.keys;
            }
            let _planned = ws.workspace.plan_mail_records(domain, server);
            // the steps that are done but differ from what this version writes stay as they are
            ws.drift.retain(|look| look.server != server);
            if !drift.is_empty() {
                install_looked(ws, server, Ok(drift.into_iter().map(|(step, report)| (step, Ok(report))).collect()), now());
            }
            if ws.onboarding_open && ws.workspace.onboarding.page == admin_model::Page::Install {
                ws.workspace.onboarding.next();
            }
            // a server that was locked down before lets in no mail yet
            next.jobs.extend(crate::ws_orders::open_for(ws, server, ports::mail()));
        }
        Err(words) => {
            entry.note(now(), Went::Wrong, words.clone());
            ws.notice = Some(words);
        }
    }
    next
}

/// Keeps what a look at the install found, as the rows of the drift view.
fn install_looked(ws: &mut Ws, server: &str, result: Result<StepReports, Words>, at: u64) {
    ws.drift.retain(|look| look.server != server);
    let Some(entry) = ws.workspace.server(server) else {
        return;
    };
    let look = match result {
        Ok(reports) => DriftLook { server: server.to_string(), at, rows: drift::drift_view(&reports, &entry.install), failed: None },
        Err(words) => DriftLook { server: server.to_string(), at, rows: Vec::new(), failed: Some(words) },
    };
    ws.drift.push(look);
}

/// What the server showed: a key to confirm, one that is pinned already, or one that changed.
fn host_scanned(ws: &mut Ws, server: &str, result: Result<HostTrust, Words>) -> Next {
    let Some((host, port)) = ws.workspace.server(server).map(|s| (s.host.clone(), s.port)) else {
        return Next::nothing();
    };
    match result {
        Ok(HostTrust::New(key)) => {
            ws.sheet = Sheet::HostKey { host, port, key, changed: false };
            Next::nothing()
        }
        Ok(HostTrust::Changed { seen, .. }) => {
            ws.sheet = Sheet::HostKey { host, port, key: seen, changed: true };
            Next::nothing()
        }
        Ok(HostTrust::Pinned { fingerprint }) => {
            let mut next = Next::save();
            if let Some(entry) = ws.workspace.server_mut(server) {
                entry.host_key = Some(fingerprint);
            }
            // its code was confirmed on this computer before: a password that was typed for it signs in now
            next.jobs.extend(crate::ws_vm_picker::first_job(ws, server));
            next
        }
        Err(words) => {
            if let Some(entry) = ws.workspace.server_mut(server) {
                entry.checks = vec![no_connection(words.clone())];
            }
            ws.notice = Some(words);
            Next::save()
        }
    }
}

/// The job that looks at `server`, when it has a key to sign in with.
pub(crate) fn host_check_job(ws: &Ws, server: &str) -> Option<WsJob> {
    let asked = match ws.workspace.server(server)?.orders {
        TakesOrders::Yes { .. } => AskHost::Order(Way::to(ws, server)?),
        TakesOrders::NotYet => AskHost::Script(target_of(ws, server)?),
    };
    Some(WsJob::HostCheck { server: server.to_string(), asked, services: ws.services_for(server) })
}

/// What a job takes with it to its thread.
struct JobInit {
    job: WsJob,
    limits: Limits,
    turn: Option<u64>,
    claim: Option<Claim>,
}

/// What a job sends back, for the workspace of which account it was started ([`Ws::turn`]), and whether the job goes on.
struct Said {
    turn: Option<u64>,
    result: WsResult,
    word: Word,
}

/// Starts `job` on a thread; its answer arrives at [`on_result`].
pub(crate) fn spawn(info: &mut CallbackInfo, app: &RefAny, job: WsJob, limits: Limits) {
    let (turn, claim) = app.clone().downcast_mut::<crate::Manager>().map_or((None, None), |mut m| (Some(m.ws.turn), m.ws.claim_for(&job)));
    let init = JobInit { job, limits, turn, claim };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(Some(init)), app.clone(), worker));
}

extern "C" fn worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(JobInit { job, limits, turn, claim }) = init.downcast_mut::<Option<JobInit>>().and_then(|mut init| init.take()) else {
        return;
    };
    let mut say = |result: WsResult, word: Word| {
        let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_result, RefAny::new(Some(Said { turn, result, word })))));
    };
    let result = run_with(job, &limits, &mut |said| say(said, Word::Step));
    say(result, ws_claims::at_the_end(claim));
}

/// Puts an answer into the window, and says what follows it: behind the page that signs in only what may follow there ([`ws_sign_out::hold_back`]).
pub(crate) fn settle(ws: &mut Ws, result: WsResult) -> Next {
    let is_list = matches!(result, WsResult::Team(_));
    let is_sign_in = matches!(result, WsResult::Login(_) | WsResult::Account(_));
    let mut next = if is_sign_in { apply(ws, result) } else { ws.with_his_keys(|ws| apply(ws, result)) };
    // What other work changed goes to the others too. What came from them does not go back.
    ws.team.changed |= next.save && !is_list;
    if ws.login.shown() {
        ws_sign_out::hold_back(ws, &mut next);
        if !is_sign_in && ws.login.locked.is_some() {
            ws.put_aside();
        }
    }
    next
}

/// The window after the last word of work that began in its turn `turn`: what was found for the workspace of another account is not put into
/// this one, and the window is free when nothing runs any more.
pub(crate) fn answered(ws: &mut Ws, turn: Option<u64>, result: WsResult) -> Next {
    heard(ws, Said { turn, result, word: ws_claims::at_the_end(Some(Claim::default())) })
}

fn heard(ws: &mut Ws, said: Said) -> Next {
    let Said { turn, result, word } = said;
    // the window went on without it already
    let is_stopped = match &result {
        WsResult::Login(answer) => answer.stop.is_set(),
        WsResult::Account(answer) => answer.is_stopped(),
        _ => false,
    };
    match word {
        Word::Last(claim) => {
            drop(claim);
            if !is_stopped {
                ws.last_word();
            }
        }
        Word::Step | Word::Quiet => {}
    }
    let next = if turn.is_none_or(|turn| turn == ws.turn) {
        // who signs in is not the one who worked before
        if matches!(&result, WsResult::Login(_) | WsResult::Account(_)) {
            settle(ws, result)
        } else {
            ws.as_who_acted(|ws| settle(ws, result))
        }
    } else {
        if let WsResult::Login(answer) = &result {
            crate::ws_host_login::thrown_away(ws, answer);
        }
        Next::nothing()
    };
    ws.waits_for_all(&next.jobs);
    next
}

/// An answer came back from the worker.
pub(crate) extern "C" fn on_result(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(said) = msg.downcast_mut::<Option<Said>>().and_then(|mut said| said.take()) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<crate::Manager>() else {
        return Update::DoNothing;
    };
    let m = &mut *guard;
    let next = heard(&mut m.ws, said);
    if let Some((_, copied)) = next.copy.last() {
        m.copies(copied.clone());
    }
    let _counted = m.ws.recount(&next.jobs);
    let save = if next.save { m.ws.take_save() } else { None };
    let limits = m.ws.limits.clone();
    let alerts = std::mem::take(&mut m.ws.monitor.to_notify);
    let outgoing = std::mem::take(&mut m.ws.outbox);
    drop(guard);
    for words in &alerts {
        crate::ws_monitor::post(&mut info, words);
    }
    for notice in &outgoing {
        crate::ws_notify::post(&mut info, notice);
    }
    for url in &next.open_urls {
        crate::ws_actions::open_url(&app, url);
    }
    for (text, _) in &next.copy {
        crate::ws_look::copy_text(&mut info, text);
    }
    if let Some(why) = &next.ask {
        crate::ws_person::ask(&mut info, why);
    }
    for job in next.jobs {
        spawn(&mut info, &app, job, limits.clone());
    }
    if let Some(save) = save {
        spawn(&mut info, &app, save, limits);
    }
    if let Some(act) = next.act {
        let mut app = app;
        let _update = crate::ws_actions::run(&mut app, &mut info, act); // drop: the window is drawn anew below
    } else {
        let mut app = app;
        let _update = crate::ws_waiting::go_on(&mut app, &mut info, crate::ws_waiting::When::Later); // drop: the same
    }
    Update::RefreshDom
}

#[cfg(test)]
#[path = "ws_jobs_test.rs"]
mod ws_jobs_test;

#[cfg(test)]
#[path = "ws_jobs_signer_test.rs"]
mod ws_jobs_signer_test;
