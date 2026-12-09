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

use std::path::PathBuf;

use azul::{
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};
use azul_workspace_core::{
    admin_model::{self, ConnectPath, Workspace},
    checks::{Check, Level},
    dns::Kind,
    dns_records::{self, Expected, MailSpec, State},
    domain_connect::{self, ApplyRequest, Discovery, Route, Service},
    limits::Limits,
    ssh::{self, HostKey, HostTrust, Target},
    ssh_keys::{self, Given, KeyRef},
    stalwart_ssh::{self, HostCheck},
    words::Words,
};

use crate::{
    ws::{Services, Sheet, Ws},
    ws_onboard::Quick,
};

/// One piece of work.
pub(crate) enum WsJob {
    /// Write the workspace to `dir`.
    Save { dir: PathBuf, workspace: Box<Workspace> },
    /// Find out who looks after the names of `domain` and whether the provider takes our lines.
    Discover { domain: String, services: Services },
    /// Read the lines of `domain` back from DNS. `name_servers` are asked each one by itself
    /// (`Some`), or the public resolvers are asked (`None`).
    Look { domain: String, records: Vec<Expected>, name_servers: Option<Vec<String>>, services: Services },
    /// Make the link that has the provider add the lines of `domain` (signed by the signing service).
    ApplyLink { domain: String, discovery: Box<Discovery>, spec: MailSpec, services: Services },
    /// Write `text` to `path`.
    SaveText { path: PathBuf, text: String },
    /// Keep the key the user pasted (written to the keys folder, never to the workspace file).
    ImportKey { keys_dir: PathBuf, label: String, pasted: String },
    /// Make a key the user puts on the server.
    MakeKey { keys_dir: PathBuf, label: String },
    /// Read the key a server shows and compare it with what was confirmed.
    ScanHostKey { server: String, host: String, port: u16, known_hosts: PathBuf, services: Services },
    /// Remember the key the user confirmed.
    PinHostKey { server: String, known_hosts: PathBuf, key: HostKey },
    /// Look at the server: system, space, ports.
    HostCheck { server: String, target: Target, services: Services },
}

impl WsJob {
    /// What the job is, for a log and a test: it never holds a secret.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            WsJob::Save { .. } => "save",
            WsJob::Discover { .. } => "discover",
            WsJob::Look { .. } => "look",
            WsJob::ApplyLink { .. } => "apply-link",
            WsJob::SaveText { .. } => "save-text",
            WsJob::ImportKey { .. } => "import-key",
            WsJob::MakeKey { .. } => "make-key",
            WsJob::ScanHostKey { .. } => "scan-host-key",
            WsJob::PinHostKey { .. } => "pin-host-key",
            WsJob::HostCheck { .. } => "host-check",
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

/// What a job found.
#[derive(Clone, Debug)]
pub(crate) enum WsResult {
    Saved(Result<(), Words>),
    Discovered { domain: String, result: Result<Discovery, Words>, can_sign: bool },
    Looked { domain: String, records: Vec<Expected>, answered: Vec<(String, bool)>, at: u64 },
    ApplyLink { domain: String, result: Result<String, Words> },
    TextSaved(Result<PathBuf, Words>),
    KeyReady(Result<KeyRef, Words>),
    HostScanned { server: String, result: Result<HostTrust, Words> },
    HostPinned { server: String, fingerprint: String, result: Result<(), Words> },
    HostChecked { server: String, result: Result<HostCheck, Words>, at: u64 },
}

/// What the window does after an answer was put in.
#[derive(Debug, Default)]
pub(crate) struct Next {
    /// The workspace changed: write it.
    pub(crate) save: bool,
    /// More work that follows from the answer.
    pub(crate) jobs: Vec<WsJob>,
}

impl Next {
    fn nothing() -> Next {
        Next::default()
    }

    fn save() -> Next {
        Next { save: true, jobs: Vec::new() }
    }
}

/// Seconds since 1970.
fn now() -> u64 {
    azul_appkit::update::unix_now()
}

/// The addresses of the name servers, asked of the public resolvers: the servers of a zone are
/// named, and a name server is asked at its address.
fn addresses_of(services: &Services, name_servers: &[String]) -> Vec<(String, Vec<String>)> {
    let dns = services.discovery_dns();
    name_servers
        .iter()
        .map(|name| {
            // a server typed as an address is asked at that address
            if name.parse::<std::net::IpAddr>().is_ok() {
                return (name.clone(), vec![name.clone()]);
            }
            let mut found = Vec::new();
            for kind in [Kind::A, Kind::Aaaa] {
                if let Ok(mut values) = dns.lookup(name, kind) {
                    found.append(&mut values);
                }
            }
            (name.clone(), found)
        })
        .collect()
}

/// Whether a look gave any verdict: at least one line that is not "could not ask".
fn answered(records: &[Expected]) -> bool {
    records.iter().any(|r| r.state != State::CouldNotAsk)
}

fn rank(state: &State) -> u8 {
    match state {
        State::CouldNotAsk => 0,
        State::Waiting => 1,
        State::Missing => 2,
        State::Wrong(_) => 3,
        State::Found => 4,
    }
}

/// Reads the lines back from each of `name_servers` by itself (the zone's own), or from the public
/// resolvers when there are none named. A line is right when any server found it right.
fn look(services: &Services, records: &[Expected], name_servers: Option<&[String]>) -> (Vec<Expected>, Vec<(String, bool)>) {
    let Some(servers) = name_servers.filter(|s| !s.is_empty()) else {
        let mut once = records.to_vec();
        dns_records::verify(services.zone_dns(&[], records).as_ref(), &mut once);
        let ok = answered(&once);
        return (once, vec![("-".to_string(), ok)]);
    };
    let mut result: Vec<Expected> = records.to_vec();
    for record in &mut result {
        record.state = State::CouldNotAsk;
    }
    let mut who = Vec::new();
    for (name, addresses) in addresses_of(services, servers) {
        let mut mine = records.to_vec();
        dns_records::verify(services.zone_dns(&addresses, records).as_ref(), &mut mine);
        who.push((name, answered(&mine)));
        for (slot, found) in result.iter_mut().zip(mine) {
            // the best verdict of any server stands: right beats wrong beats missing beats unasked
            if rank(&found.state) > rank(&slot.state) {
                slot.state = found.state;
            }
        }
    }
    (result, who)
}

/// The link that has the provider add the lines, signed.
fn apply_link(found: &Discovery, spec: &MailSpec, services: &Services) -> Result<String, Words> {
    let variables = domain_connect::mail_variables(spec)?;
    let settings = found.settings.as_ref().ok_or_else(|| Words::new("azworkspace-dc-no-sync"))?;
    let request = ApplyRequest {
        settings,
        service: Service::MailStalwart,
        zone: &found.zone,
        host: found.host.as_deref(),
        variables: &variables,
        state: None,
    };
    domain_connect::apply_url(&request, services.signer.as_deref())
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: WsJob, limits: &Limits) -> WsResult {
    match job {
        WsJob::Save { dir, workspace } => WsResult::Saved(admin_model::save(&dir, &workspace, limits)),
        WsJob::Discover { domain, services } => {
            let dns = services.discovery_dns();
            let result = domain_connect::discover(dns.as_ref(), services.http.as_ref(), &domain, Service::MailStalwart, limits);
            WsResult::Discovered { domain, result, can_sign: services.can_sign() }
        }
        WsJob::Look { domain, records, name_servers, services } => {
            let (records, answered) = look(&services, &records, name_servers.as_deref());
            WsResult::Looked { domain, records, answered, at: now() }
        }
        WsJob::ApplyLink { domain, discovery, spec, services } => {
            let result = apply_link(&discovery, &spec, &services);
            WsResult::ApplyLink { domain, result }
        }
        WsJob::SaveText { path, text } => {
            let saved = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, text));
            WsResult::TextSaved(match saved {
                Ok(()) => Ok(path),
                Err(_) => Err(Words::new("azworkspace-model-save-failed").arg("path", path.display())),
            })
        }
        WsJob::ImportKey { keys_dir, label, pasted } => WsResult::KeyReady(ssh_keys::import(&keys_dir, &label, Given::Pasted(&pasted), limits)),
        WsJob::MakeKey { keys_dir, label } => WsResult::KeyReady(ssh_keys::generate_and_store(&keys_dir, &label)),
        WsJob::ScanHostKey { server, host, port, known_hosts, services } => {
            let result = ssh::check_host_key(services.ssh.as_ref(), &known_hosts, &host, port);
            WsResult::HostScanned { server, result }
        }
        WsJob::PinHostKey { server, known_hosts, key } => {
            let result = ssh::pin(&known_hosts, &key);
            WsResult::HostPinned { server, fingerprint: key.fingerprint, result }
        }
        WsJob::HostCheck { server, target, services } => {
            let result = stalwart_ssh::check_host(services.ssh.as_ref(), &target, limits);
            WsResult::HostChecked { server, result, at: now() }
        }
    }
}

/// Puts an answer into the state.
#[allow(clippy::too_many_lines)] // one match: an answer, its effect
pub(crate) fn apply(ws: &mut Ws, result: WsResult) -> Next {
    match result {
        WsResult::Saved(Ok(())) => Next::nothing(),
        WsResult::Saved(Err(words)) => {
            ws.notice = Some(words);
            Next::nothing()
        }
        WsResult::Discovered { domain, result, can_sign } => {
            quick_from_discovery(ws, &domain, &result);
            let view = ws.domain_view(&domain);
            view.can_sign = can_sign;
            match result {
                Ok(found) => {
                    view.failed = None;
                    let route = found.route(can_sign);
                    let provider = found.provider_name();
                    view.discovery = Some(found);
                    if let Some(entry) = ws.workspace.domain_mut(&domain) {
                        entry.provider = provider;
                        entry.path = match route {
                            Route::Automatic => ConnectPath::Connect,
                            Route::Checklist { .. } => ConnectPath::Checklist,
                        };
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
        WsResult::Looked { domain, records, answered, at } => {
            let view = ws.domain_view(&domain);
            view.answered = answered;
            view.looked_at = at;
            if let Some(entry) = ws.workspace.domain_mut(&domain) {
                entry.records = records;
                entry.checked_at = at;
            }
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
        WsResult::TextSaved(result) => {
            ws.notice = Some(match result {
                Ok(path) => Words::new("azworkspace-adv-saved").arg("path", path.display()),
                Err(words) => words,
            });
            Next::nothing()
        }
        WsResult::KeyReady(result) => {
            // the pasted text is let go whatever came of it
            ws.drafts.key_text.clear();
            match result {
                Ok(key) => {
                    ws.pending_key = Some(key);
                    ws.sheet = Sheet::AddServer;
                }
                Err(words) => ws.notice = Some(words),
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
                next.jobs.extend(host_check_job(ws, &server));
                next
            }
            Err(words) => {
                ws.notice = Some(words);
                Next::nothing()
            }
        },
        WsResult::HostChecked { server, result, at } => {
            let Some(entry) = ws.workspace.server_mut(&server) else {
                return Next::nothing();
            };
            entry.checked_at = at;
            match result {
                Ok(found) => {
                    if !found.report.ipv4.is_empty() {
                        entry.ipv4 = Some(found.report.ipv4.clone());
                    }
                    entry.checks = found.checks;
                }
                Err(words) => entry.checks = vec![Check::new("connect", Level::Fail, words)],
            }
            Next::save()
        }
    }
}

/// The quick check of the web address page: what the one look at the name found, in a sentence.
fn quick_from_discovery(ws: &mut Ws, domain: &str, result: &Result<Discovery, Words>) {
    if ws.onboard.quick != Quick::Running || ws.drafts.domain.trim().to_ascii_lowercase() != domain {
        return;
    }
    ws.onboard.quick = match result {
        Ok(found) => match found.provider_name() {
            Some(provider) => Quick::Good(Words::new("azworkspace-ob-quick-address-provider").arg("provider", provider)),
            None => Quick::Good(Words::new("azworkspace-ob-quick-address-found")),
        },
        Err(words) => Quick::Problem(words.clone()),
    };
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
            next.jobs.extend(host_check_job(ws, server));
            next
        }
        Err(words) => {
            if let Some(entry) = ws.workspace.server_mut(server) {
                entry.checks = vec![Check::new("connect", Level::Fail, words.clone())];
            }
            ws.notice = Some(words);
            Next::save()
        }
    }
}

/// The job that looks at `server`, when it has a key to sign in with.
pub(crate) fn host_check_job(ws: &Ws, server: &str) -> Option<WsJob> {
    let entry = ws.workspace.server(server)?;
    let key = entry.key.as_ref()?;
    Some(WsJob::HostCheck {
        server: entry.id.clone(),
        target: Target {
            host: entry.host.clone(),
            port: entry.port,
            user: entry.user.clone(),
            key_path: PathBuf::from(&key.path),
            known_hosts: ws.known_hosts(),
        },
        services: ws.services.clone(),
    })
}

/// What a job takes with it to its thread.
struct JobInit {
    job: Option<WsJob>,
    limits: Limits,
}

/// Starts `job` on a thread; its answer arrives at [`on_result`].
pub(crate) fn spawn(info: &mut CallbackInfo, app: &RefAny, job: WsJob, limits: Limits) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(RefAny::new(JobInit { job: Some(job), limits }), app.clone(), worker),
    );
}

extern "C" fn worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((job, limits)) = init.downcast_mut::<JobInit>().and_then(|mut i| Some((i.job.take()?, i.limits.clone()))) else {
        return;
    };
    let result = run(job, &limits);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_result, RefAny::new(result))));
}

/// An answer came back from the worker.
pub(crate) extern "C" fn on_result(mut data: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(result) = msg.downcast_ref::<WsResult>().map(|r| WsResult::clone(&r)) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = data.downcast_mut::<crate::Manager>() else {
        return Update::DoNothing;
    };
    let m = &mut *guard;
    // a save is no work the window shows: only the other answers end a "running"
    if !matches!(result, WsResult::Saved(_)) {
        m.ws.running = m.ws.running.saturating_sub(1);
    }
    let next = apply(&mut m.ws, result);
    m.ws.running += next.jobs.len();
    if m.ws.running == 0 {
        m.ws.busy = None;
    }
    let save = (next.save && m.ws.unreadable.is_none()).then(|| (m.ws.dir.clone(), m.ws.workspace.clone()));
    let limits = m.ws.limits.clone();
    drop(guard);
    for job in next.jobs {
        spawn(&mut info, &app, job, limits.clone());
    }
    if let Some((dir, workspace)) = save {
        spawn(&mut info, &app, WsJob::Save { dir, workspace: Box::new(workspace) }, limits);
    }
    Update::RefreshDom
}

#[cfg(test)]
#[path = "ws_jobs_test.rs"]
mod ws_jobs_test;
