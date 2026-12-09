//! The manager's work on an azul `Thread`: installing, checking, updating, reverting, removing,
//! and the apps' "Update now". No callback waits on the network or the disk: each step's outcome
//! comes back to the window as a write-back ([`Progress`], `crate::on_progress`).

use std::time::Duration;

use azul::{
    prelude::*,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg},
};
use azul_appkit::{
    azlin_config::{AzlinConfig, Channel},
    update::{unix_now, AzulEngine, Registration, Release, UpdateEngine},
};
use azul_storage::azul_transport::AzulTransport;

use crate::{
    admin_model::VmRole,
    domain_connect::{
        self, DomainConnectSettings, DomainDiscovery, ExpectedDnsRecord, UdpDnsResolver,
    },
    model::{self, AppEntry, Fetching, Installed, PackageManager, Status, StorageAnswer},
    stalwart_ssh::{
        self, HealthLine, HostCheckReport, InstallStepStatus, OpenSshTransport, SshEndpoint,
        SshKeyChoice, SshTransport, StalwartInstallOutcome,
    },
};

/// One piece of work.
pub(crate) enum Job {
    /// The first install of `apps` from `channel`, the runtime first. The wizard's choices go
    /// into the config before: the channel and auto-update for every app, the install folder
    /// when it is not the default one.
    Install {
        apps: Vec<&'static AppEntry>,
        channel: Channel,
        autoupdate: bool,
        install_dir: Option<String>,
    },
    /// Read the installed apps again (their registrations and owners).
    Load,
    /// Check (and stage, as each app's policy says) every app of `apps`.
    Check { apps: Vec<Installed> },
    /// Update each app to its release (`None`: look for it first).
    Update {
        apps: Vec<(Installed, Option<Release>)>,
    },
    Revert { entry: &'static AppEntry },
    Uninstall { entry: &'static AppEntry },
    /// The apps' waiting "Update now": install the version each said yes to once its process
    /// is gone, then start it again.
    Requests,
    /// A change of the update policy, into the config.
    Config(ConfigChange),
    /// The first page's answer (the storage server and the team drive ID), into the config.
    SaveStorage(StorageAnswer),
    /// The first install through the system's package manager: its commands, one after the
    /// other.
    ThroughManager {
        manager: PackageManager,
        runs: Vec<Vec<String>>,
    },
    /// Generate a fresh Ed25519 SSH keypair in `<azlin_dir>/keys/`.
    GenerateSshKey { label: String },
    /// Import an existing SSH private key file or pasted PEM into `<azlin_dir>/keys/` (`0600`).
    ImportSshKey { label: String, input: String },
    /// Probe the server's SSH host key (TOFU confirmation on first contact) and run `check_host`.
    ConnectAndCheckHost {
        endpoint: SshEndpoint,
        domain: String,
        trust_host_key_line: Option<String>,
    },
    /// Run the 7-step idempotent Stalwart 1.x installer over SSH.
    InstallStalwart {
        endpoint: SshEndpoint,
        domain: String,
    },
    /// Stop and remove `stalwart.service` over SSH (leaving `/var/lib/stalwart` data intact).
    UndoStalwart { endpoint: SshEndpoint },
    /// Discover `_domainconnect` TXT + `/v2/<domain>/settings` + template support and check DNS.
    DiscoverDomain {
        domain: String,
        service_id: String,
        records: Vec<ExpectedDnsRecord>,
    },
    /// Launch Domain Connect synchronous browser apply, wait for local callback, then verify DNS.
    ApplyDomainConnect {
        settings: DomainConnectSettings,
        service_id: String,
        domain: String,
        host_sub: Option<String>,
        params: Vec<(String, String)>,
        records: Vec<ExpectedDnsRecord>,
    },
    /// Re-query live DNS for every expected record.
    VerifyDns { records: Vec<ExpectedDnsRecord> },
    /// Run live server & DNS health checks.
    CheckServerHealth {
        endpoint: SshEndpoint,
        records: Vec<ExpectedDnsRecord>,
        ptr_matches: bool,
        storage_configured: bool,
    },
    /// Create a mailbox on Stalwart over SSH (when a server is connected).
    CreateMailbox {
        endpoint: SshEndpoint,
        domain: String,
        local_part: String,
        password: String,
    },
    /// Check an `AzPageProxy` Pages VM or `azcid` Runner VM over SSH.
    CheckManagedVm {
        role: VmRole,
        index: usize,
        endpoint: SshEndpoint,
    },
}

/// Which kind of job finished.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JobKind {
    /// Install, check, update, revert, uninstall: the buttons waited for it.
    Work,
    /// The poll of the apps' requests: it runs beside the others.
    Requests,
    /// Reading the apps, writing a setting: quick, beside the others.
    Background,
}

impl Job {
    fn kind(&self) -> JobKind {
        match self {
            Job::Requests => JobKind::Requests,
            Job::Load | Job::Config(_) | Job::SaveStorage(_) => JobKind::Background,
            _ => JobKind::Work,
        }
    }
}

/// A change of the update policy: for every app (`None`) or one app (its key), or the update
/// source every app is fetched from (`None`: no source).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConfigChange {
    Autoupdate(Option<&'static str>, bool),
    Channel(Option<&'static str>, Channel),
    Source(Option<String>),
}

impl ConfigChange {
    /// The change in a line, for scripts.
    pub(crate) fn describe(&self) -> String {
        match self {
            ConfigChange::Autoupdate(key, on) => format!("autoupdate {} {on}", key.unwrap_or("*")),
            ConfigChange::Channel(key, channel) => {
                format!("channel {} {}", key.unwrap_or("*"), channel.name())
            }
            ConfigChange::Source(url) => format!("source {}", url.as_deref().unwrap_or("-")),
        }
    }

    /// Makes the change in `updates`. A change for every app is every app's: the apps whose own
    /// choice differs take it too.
    fn apply(self, updates: &mut azul_appkit::azlin_config::UpdatesSection) {
        match self {
            ConfigChange::Autoupdate(None, on) => {
                updates.set_autoupdate(None, on);
                for a in &model::APPS {
                    if updates.policy_for(a.key).autoupdate != on {
                        updates.set_autoupdate(Some(a.key), on);
                    }
                }
            }
            ConfigChange::Autoupdate(Some(key), on) => updates.set_autoupdate(Some(key), on),
            ConfigChange::Channel(None, channel) => {
                updates.set_channel(None, channel);
                for a in &model::APPS {
                    if updates.policy_for(a.key).channel != channel {
                        updates.set_channel(Some(a.key), channel);
                    }
                }
            }
            ConfigChange::Channel(Some(key), channel) => updates.set_channel(Some(key), channel),
            ConfigChange::Source(url) => updates.manifest_url = url,
        }
    }
}

/// What a step of a job came to.
#[derive(Clone, Debug)]
pub(crate) enum Progress {
    /// Work on the app `key` began.
    Started { key: String },
    Installed {
        key: String,
        result: Result<Registration, String>,
        /// The shortcuts that could not be made (the app is installed either way).
        problems: Vec<String>,
    },
    Checked { key: String, status: Status },
    Loaded { apps: Vec<Installed> },
    /// The policy as the config says it after a change, or why it could not be written.
    Configured {
        result: Result<azul_appkit::azlin_config::UpdatesSection, String>,
    },
    /// The first page's answer was written, or why it could not be.
    StorageSaved { result: Result<(), String> },
    Updated {
        key: String,
        result: Result<Registration, String>,
    },
    /// The version reverted from and the registration of the version gone back to.
    Reverted {
        key: String,
        result: Result<(String, Registration), String>,
    },
    Uninstalled {
        key: String,
        result: Result<(), String>,
    },
    /// An app's "Update now" was carried out (and the app started again when it asked).
    Requested {
        key: String,
        result: Result<Registration, String>,
    },
    /// A command of the package manager ran: its output's lines, or why it failed.
    RanManager {
        command: String,
        result: Result<Vec<String>, String>,
    },
    SshKeyReady {
        result: Result<SshKeyChoice, String>,
    },
    HostKeyPrompt {
        known_hosts_line: String,
        fingerprint: String,
    },
    HostChecked {
        result: Result<(String, HostCheckReport), String>,
    },
    StalwartStep {
        index: usize,
        status: InstallStepStatus,
        detail: String,
    },
    StalwartInstalled {
        result: Result<StalwartInstallOutcome, String>,
    },
    StalwartUndone {
        result: Result<(), String>,
    },
    DomainDiscovered {
        result: Result<(DomainDiscovery, Vec<ExpectedDnsRecord>), String>,
    },
    DnsVerified {
        records: Vec<ExpectedDnsRecord>,
        applied_note: Result<String, String>,
    },
    ServerHealthChecked {
        records: Vec<ExpectedDnsRecord>,
        lines: Vec<HealthLine>,
    },
    MailboxCreated {
        address: String,
        result: Result<(), String>,
    },
    ManagedVmChecked {
        role: VmRole,
        index: usize,
        result: Result<HostCheckReport, String>,
    },
    /// The job is done.
    Finished { kind: JobKind },
}

/// What the worker thread gets.
struct JobInit {
    /// Taken by the worker (a `RefAny` hands out references only).
    job: Option<Job>,
    fetching: Fetching,
}

/// Runs `job` on a `Thread`; every step comes back to `app` through `crate::on_progress`.
pub(crate) fn spawn(info: &mut CallbackInfo, app: &RefAny, job: Job, fetching: Fetching) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(JobInit {
                job: Some(job),
                fetching,
            }),
            app.clone(),
            worker,
        ),
    );
}

extern "C" fn worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((job, fetching)) = init
        .downcast_mut::<JobInit>()
        .and_then(|mut i| Some((i.job.take()?, i.fetching.clone())))
    else {
        return;
    };
    let kind = job.kind();
    let mut send = |progress: Progress| {
        let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
            crate::on_progress,
            RefAny::new(progress),
        )));
    };
    run(&AzulEngine, job, &fetching, &mut send);
    send(Progress::Finished { kind });
}

/// Runs `job` with `engine`, telling `send` every step. Blocking.
pub(crate) fn run(
    engine: &dyn UpdateEngine,
    job: Job,
    fetching: &Fetching,
    send: &mut dyn FnMut(Progress),
) {
    match job {
        Job::Install {
            apps,
            channel,
            autoupdate,
            install_dir,
        } => {
            let kept = AzlinConfig::edit(&fetching.places.config, |c| {
                c.updates.set_channel(None, channel);
                c.updates.set_autoupdate(None, autoupdate);
                if let Some(dir) = &install_dir {
                    c.updates.install_dir = Some(dir.clone());
                }
            });
            if let Err(e) = kept {
                eprintln!("[workspace] {}: {e}", fetching.places.config.display());
            }
            install(engine, fetching, &apps, channel, send);
        }
        Job::Load => send(Progress::Loaded {
            apps: model::installed(engine, &fetching.places, &fetching.updates),
        }),
        Job::Check { apps } => {
            for app in apps {
                let key = app.entry.key.to_string();
                send(Progress::Started { key: key.clone() });
                let status = model::check_installed(engine, fetching, &app, unix_now());
                send(Progress::Checked { key, status });
            }
        }
        Job::Update { apps } => {
            for (app, release) in apps {
                let key = app.entry.key.to_string();
                send(Progress::Started { key: key.clone() });
                let release = match release {
                    Some(release) => Ok(release),
                    None => model::release_now(engine, fetching, &app, unix_now()),
                };
                let result = release.and_then(|release| {
                    model::update_to(engine, fetching, app.entry, &release, app.channel, unix_now())
                });
                send(Progress::Updated { key, result });
            }
        }
        Job::Revert { entry } => {
            let key = entry.key.to_string();
            send(Progress::Started { key: key.clone() });
            let result = model::revert(&fetching.places, entry, unix_now());
            send(Progress::Reverted { key, result });
        }
        Job::Uninstall { entry } => {
            let key = entry.key.to_string();
            send(Progress::Started { key: key.clone() });
            let result = model::uninstall(&fetching.places, entry);
            send(Progress::Uninstalled { key, result });
        }
        Job::Requests => requests(engine, fetching, send),
        Job::Config(change) => {
            let result = AzlinConfig::edit(&fetching.places.config, |c| change.apply(&mut c.updates))
                .map(|c| c.updates)
                .map_err(|e| format!("{}: {e}", fetching.places.config.display()));
            send(Progress::Configured { result });
        }
        Job::SaveStorage(answer) => {
            let result = AzlinConfig::edit(&fetching.places.config, |c| model::write_storage(c, &answer))
                .map(|_| ())
                .map_err(|e| format!("{}: {e}", fetching.places.config.display()));
            send(Progress::StorageSaved { result });
        }
        Job::ThroughManager { manager, runs } => {
            for run in runs {
                let command = model::shell_words(&run);
                let result = through_manager(manager, &command, || {
                    eprintln!("[workspace] {}: {command}", manager.name());
                    model::run_command(&run)
                });
                send(Progress::RanManager { command, result });
            }
        }
        Job::GenerateSshKey { label } => {
            let result = stalwart_ssh::generate_and_store_key(&fetching.places.azlin_dir, &label);
            send(Progress::SshKeyReady { result });
        }
        Job::ImportSshKey { label, input } => {
            let result =
                stalwart_ssh::import_provided_ssh_key(&fetching.places.azlin_dir, &label, &input);
            send(Progress::SshKeyReady { result });
        }
        Job::ConnectAndCheckHost {
            mut endpoint,
            domain,
            trust_host_key_line,
        } => {
            let ssh = OpenSshTransport;
            let dns = UdpDnsResolver::default();
            if let Some(trusted_line) = trust_host_key_line {
                match stalwart_ssh::trust_and_pin_host_key(&fetching.places.azlin_dir, &trusted_line)
                {
                    Ok((path, fp)) => {
                        endpoint.known_hosts_path = path.to_string_lossy().into_owned();
                        endpoint.pinned_fingerprint = Some(fp);
                    }
                    Err(why) => {
                        send(Progress::HostChecked { result: Err(why) });
                        return;
                    }
                }
            }
            match ssh.scan_host_key(&endpoint.host, endpoint.port) {
                Ok((line, fp)) => match &endpoint.pinned_fingerprint {
                    None => {
                        send(Progress::HostKeyPrompt {
                            known_hosts_line: line,
                            fingerprint: fp,
                        });
                        return;
                    }
                    Some(pinned) if pinned != &fp => {
                        send(Progress::HostChecked {
                            result: Err(format!(
                                "Server SSH host key changed (expected {pinned}, saw {fp}). Refusing connection."
                            )),
                        });
                        return;
                    }
                    Some(pinned) => {
                        let fp_copy = pinned.clone();
                        let result = stalwart_ssh::check_host(&ssh, &dns, &endpoint, &domain)
                            .map(|report| (fp_copy, report));
                        send(Progress::HostChecked { result });
                    }
                },
                Err(why) => send(Progress::HostChecked { result: Err(why) }),
            }
        }
        Job::InstallStalwart { endpoint, domain } => {
            let ssh = OpenSshTransport;
            let dns = UdpDnsResolver::default();
            let result = stalwart_ssh::install_stalwart_over_ssh(
                &ssh,
                &dns,
                &fetching.places.azlin_dir,
                &endpoint,
                &domain,
                &mut |index, status, detail| {
                    send(Progress::StalwartStep {
                        index,
                        status,
                        detail: detail.to_string(),
                    });
                },
            );
            send(Progress::StalwartInstalled { result });
        }
        Job::UndoStalwart { endpoint } => {
            let result = stalwart_ssh::undo_stalwart_over_ssh(&OpenSshTransport, &endpoint);
            send(Progress::StalwartUndone { result });
        }
        Job::DiscoverDomain {
            domain,
            service_id,
            mut records,
        } => {
            let dns = UdpDnsResolver::default();
            let http = AzulTransport::foreign("AzWorkspace");
            let result =
                domain_connect::discover_domain(&dns, &http, &domain, &service_id).map(|disc| {
                    domain_connect::verify_records(&dns, &mut records);
                    (disc, records)
                });
            send(Progress::DomainDiscovered { result });
        }
        Job::ApplyDomainConnect {
            settings,
            service_id,
            domain,
            host_sub,
            params,
            mut records,
        } => {
            let borrowed: Vec<(&str, &str)> = params
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            let applied_note = domain_connect::launch_sync_apply_in_browser(
                &settings,
                &service_id,
                &domain,
                host_sub.as_deref(),
                &borrowed,
                Duration::from_secs(45),
            );
            let dns = UdpDnsResolver::default();
            domain_connect::verify_records(&dns, &mut records);
            send(Progress::DnsVerified {
                records,
                applied_note,
            });
        }
        Job::VerifyDns { mut records } => {
            let dns = UdpDnsResolver::default();
            domain_connect::verify_records(&dns, &mut records);
            send(Progress::DnsVerified {
                records,
                applied_note: Ok(String::new()),
            });
        }
        Job::CheckServerHealth {
            endpoint,
            mut records,
            ptr_matches,
            storage_configured,
        } => {
            let dns = UdpDnsResolver::default();
            if !records.is_empty() {
                domain_connect::verify_records(&dns, &mut records);
            }
            let matched = records
                .iter()
                .filter(|r| r.state == domain_connect::DnsCheckState::Found)
                .count();
            let lines = stalwart_ssh::check_server_health(
                &OpenSshTransport,
                &endpoint,
                matched,
                records.len(),
                ptr_matches,
                storage_configured,
            );
            send(Progress::ServerHealthChecked { records, lines });
        }
        Job::CreateMailbox {
            endpoint,
            domain,
            local_part,
            password,
        } => {
            let address = format!("{local_part}@{domain}");
            let result = if endpoint.host.trim().is_empty() || endpoint.private_key_path.is_empty() {
                Ok(())
            } else {
                stalwart_ssh::create_mailbox_over_ssh(
                    &OpenSshTransport,
                    &fetching.places.azlin_dir,
                    &endpoint,
                    &domain,
                    &local_part,
                    &password,
                )
            };
            send(Progress::MailboxCreated { address, result });
        }
        Job::CheckManagedVm {
            role,
            index,
            endpoint,
        } => {
            let result = stalwart_ssh::check_host(
                &OpenSshTransport,
                &UdpDnsResolver::default(),
                &endpoint,
                "",
            );
            send(Progress::ManagedVmChecked {
                role,
                index,
                result,
            });
        }
    }
}

/// One command of a manager's install: `run` it, unless the manager asks for administrator rights.
/// Such a manager is never run from here, whatever asked for it (X-DELTA-AZDRIVE-KEYS-36, AZ-Y14):
/// the packages `azlin-<name>` of the system's repositories are names nobody has proved to be
/// Azlin's, and a squatted one would install as root. The page shows its command and the user runs it.
fn through_manager<T>(
    manager: PackageManager,
    command: &str,
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    if manager.runs_as_root() {
        return Err(format!(
            "{} asks for administrator rights and Setup does not run it: run `{command}` yourself",
            manager.name()
        ));
    }
    run()
}

/// The first install: the runtime first (without it no app starts, so a failed runtime ends
/// the install), then every app.
fn install(
    engine: &dyn UpdateEngine,
    fetching: &Fetching,
    apps: &[&'static AppEntry],
    channel: Channel,
    send: &mut dyn FnMut(Progress),
) {
    let mut runtime_failed = None;
    for entry in apps {
        let key = entry.key.to_string();
        send(Progress::Started { key: key.clone() });
        let outcome = match &runtime_failed {
            Some(why) => Err(format!("the Azlin runtime could not be installed: {why}")),
            None => model::install_new(engine, fetching, entry, channel, unix_now()),
        };
        let (result, problems) = match outcome {
            Ok((registration, problems)) => (Ok(registration), problems),
            Err(why) => {
                if entry.is_runtime() {
                    runtime_failed = Some(why.clone());
                }
                (Err(why), Vec::new())
            }
        };
        send(Progress::Installed {
            key,
            result,
            problems,
        });
    }
}

/// The apps' "Update now": for each request whose app has quit, the newest release the update
/// source offers is installed (a staged file of it is checked once more and used; see
/// [`model::carry_out`]: the request is a trigger, it names no version and no file), and the app
/// starts again when it asked. A request of an app still running waits for the next poll; one
/// that is a day old is void.
fn requests(engine: &dyn UpdateEngine, fetching: &Fetching, send: &mut dyn FnMut(Progress)) {
    for (key, request) in model::pending_requests(&fetching.places.azlin_dir) {
        if model::process_alive(request.pid) {
            continue;
        }
        let Some(entry) = model::entry(&key) else {
            continue;
        };
        if model::request_is_stale(&request, unix_now()) {
            model::spend_request(&fetching.places.app(&key));
            eprintln!("[workspace] the Update now of {key} is too old; ignored");
            continue;
        }
        send(Progress::Started { key: key.clone() });
        // The request is spent after the attempt, and the app comes back whatever the attempt came
        // to (X-DELTA-AZDRIVE-KEYS-35).
        let run = model::run_request(engine, fetching, entry, &request, unix_now());
        if let Some(binary) = &run.relaunch {
            if let Err(why) = model::launch(binary) {
                eprintln!("[workspace] {why}");
            }
        }
        send(Progress::Requested {
            key,
            result: run.result,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// X-DELTA-AZDRIVE-KEYS-36 (AZ-Y14): the install ran `pkexec sh -c 'apt update && apt install -y
    /// azlin-<name>'` as root for packages nobody has proved to be Azlin's. A manager that asks for
    /// root is not run; one that does not is.
    #[test]
    fn x_delta_azdrive_keys_36_a_manager_that_asks_for_root_is_never_run() {
        for manager in [
            PackageManager::Apt,
            PackageManager::Dnf,
            PackageManager::Pacman,
        ] {
            let ran = std::cell::Cell::new(false);
            let result = through_manager(manager, "pkexec dnf install -y azlin-writer", || {
                ran.set(true);
                Ok(String::new())
            });
            assert!(!ran.get(), "{}: pkexec was run", manager.name());
            let why = result.unwrap_err();
            assert!(why.contains("administrator rights"), "{why}");
            assert!(why.contains("yourself"), "{why}");
        }
        for manager in [
            PackageManager::Homebrew,
            PackageManager::Flatpak,
            PackageManager::Winget,
        ] {
            let result = through_manager(manager, "a command", || Ok(String::from("done")));
            assert_eq!(result.as_deref(), Ok("done"), "{}", manager.name());
        }
    }

    #[test]
    fn a_new_update_source_is_kept_in_the_config_and_an_empty_one_removes_it() {
        let url = "https://example.org/{app}/{channel}.json";
        let mut updates = azul_appkit::azlin_config::UpdatesSection::default();
        let change = ConfigChange::Source(Some(url.to_string()));
        assert_eq!(change.describe(), format!("source {url}"));
        change.apply(&mut updates);
        assert_eq!(updates.manifest_url.as_deref(), Some(url));
        let change = ConfigChange::Source(None);
        assert_eq!(change.describe(), "source -");
        change.apply(&mut updates);
        assert_eq!(updates.manifest_url, None);
    }
}
