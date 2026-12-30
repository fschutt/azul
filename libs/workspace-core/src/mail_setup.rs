//! The set-up of the mail server on a server that takes orders ([`crate::server_orders`]), one visible step at a time, and the look at one that runs.
//!
//! ```text
//! Download    the app fetches the archive, compares its hash, and sends it with `Bring`
//! Service     `SetUp`: account, files, service and settings in one go. On the mail of an older version the server copies that mail first, by itself, and
//!             the step says so. With much mail that takes hours, so nobody waits for it here: a later set-up goes on when the copy is there
//! Configure   what `SetUp` says about the settings. After it there is nothing left to do here
//! Firewall    `OpenPort` for each port of a mail server
//! Verify      `Look`
//! ```
//!
//! The server is the truth, so each step is looked at first and done only when something is missing. A step that is done but differs from what this app
//! makes is left alone until a person presses "Restore". Run twice, the second run changes nothing.

use std::collections::BTreeSet;

use azlin_orders::{send::Processor, Digest};
use azul_storage::transport::Transport;

use crate::{
    admin_model::{Install, StepStatus},
    checks::{Check, Fix, Level},
    dns_records::{DkimAlgorithm, DkimKey},
    download::{fetch, Fetched},
    server_orders::{
        drive::Looked,
        ports,
        program::{Address, Answers, Certificate, Difference, Done, Is, KeyKind, Listener, Machine, OlderMail, Order, Part, Program, Runs, Stand, Upgrade, Version},
        watch::DnsName,
        Around, Firewall, Opened, Port, Protocol, Seen,
    },
    stalwart_files,
    stalwart_plan::{host_checks, triple_for, CheckReport, CheckState, HostReport, Spec, StepId, StepState, MAIL_PORTS},
    stalwart_ssh::{Event, HostCheck, Reach},
    timing::unix_from_iso,
    upgrade::{facts_of, ServerFacts},
    words::{Outcome, Words},
};

/// A certificate that ends sooner than this many seconds from now is worth a word.
const SOON: i64 = 14 * 86_400;

/// One server that the app gives orders about its mail server. The window has one for each server that it has a key for, and a test has one that it made up.
pub trait MailOrders: Send + Sync {
    /// Gives this order. `file` is the archive of [`Order::Bring`], and empty for every other order.
    ///
    /// # Errors
    ///
    /// As [`crate::server_orders::OwnedServer::mail_program`].
    fn mail(&self, order: Order, file: &[u8]) -> Outcome<Done>;

    /// How the server stands.
    ///
    /// # Errors
    ///
    /// As [`crate::server_orders::OwnedServer::look_around`].
    fn around(&self) -> Outcome<Around>;

    /// Lets these ports in.
    ///
    /// # Errors
    ///
    /// The words of the connection.
    fn open(&self, ports: &BTreeSet<Port>) -> Outcome<Opened>;
}

/// The mail server of one domain on one server.
pub struct MailServer<'a> {
    pub orders: &'a dyn MailOrders,
    pub http: &'a dyn Transport,
    /// The domain, and the version with its files.
    pub spec: &'a Spec,
}

/// What a set-up left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub checks: Vec<Check>,
    /// The keys that the server signs the mail of this domain with.
    pub keys: Vec<DkimKey>,
    pub version: Version,
}

/// What a set-up found and did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetUp {
    pub installed: Installed,
    /// The steps that are done but differ from what this app makes. They were left as they are.
    pub drift: Vec<(StepId, CheckReport)>,
}

/// The steps that a look is asked of.
pub static LOOKED_AT: [StepId; 4] = [StepId::Download, StepId::Service, StepId::Configure, StepId::Firewall];

/// The server answered, and nothing in the answer can be used.
fn unreadable() -> Words {
    crate::server_orders::watch::unreadable()
}

fn no_answer(step: StepId) -> Words {
    Words::new("azworkspace-check-no-answer").arg("step", step.name())
}

/// The version of a release tag, `v1.4.0`.
///
/// # Errors
///
/// `azworkspace-install-version`: it is none.
pub fn version_of(tag: &str) -> Outcome<Version> {
    tag.strip_prefix('v').and_then(|number| Version::try_from(number).ok()).ok_or_else(|| Words::new("azworkspace-install-version").arg("version", tag))
}

fn name_of(name: &str) -> Outcome<DnsName> {
    DnsName::try_from(name.to_string()).map_err(|_| Words::new("azworkspace-install-script-unsafe"))
}

/// For which kind of computer a program for this server has to be built, for example `x86_64-unknown-linux-musl`.
///
/// # Errors
///
/// The words of the connection.
pub fn triple_of(orders: &dyn MailOrders) -> Outcome<&'static str> {
    let Done::Machine(machine) = orders.mail(Order::LookAtMachine, &[])? else { return Err(unreadable()) };
    triple_for(processor_name(machine.processor))
}

/// What a server is made of and what listens there, for the check before an install. Nothing is changed.
///
/// # Errors
///
/// The words of the connection, or `azworkspace-gap-answer-unreadable`.
pub fn look_at_host(orders: &dyn MailOrders) -> Outcome<HostCheck> {
    let Done::Machine(machine) = orders.mail(Order::LookAtMachine, &[])? else { return Err(unreadable()) };
    let report = host_report(&machine, &orders.around()?)?;
    let checks = host_checks(&report);
    Ok(HostCheck { report, checks })
}

fn host_report(machine: &Machine, around: &Around) -> Outcome<HostReport> {
    let Seen::Known(listens) = &around.listens else { return Err(unreadable()) };
    let mut listening: Vec<(u16, String)> = listens
        .iter()
        .filter(|listener| listener.port.protocol == Protocol::Tcp)
        .map(|listener| (listener.port.number, if let Seen::Known(program) = &listener.program { program.clone() } else { String::new() }))
        .collect();
    listening.sort();
    listening.dedup();
    let megabytes = |bytes: &Seen<u64>| if let Seen::Known(bytes) = bytes { bytes >> 20 } else { 0 };
    let shown = |text: &Seen<azlin_root::Shown>| if let Seen::Known(text) = text { text.as_str().to_string() } else { String::new() };
    Ok(HostReport {
        // the program for orders is there, so it is a Linux with systemd, and the program runs as root
        kernel: "Linux".to_string(),
        systemd: true,
        privilege: "root".to_string(),
        arch: processor_name(machine.processor).to_string(),
        os: shown(&machine.system),
        ram_mb: megabytes(&machine.memory),
        disk_free_mb: megabytes(&machine.free),
        ipv4: if let Seen::Known(address) = machine.address { address.to_string() } else { String::new() },
        listening,
        installed: match machine.program {
            Program::Is(version) => Some(version.to_string()),
            Program::None | Program::Other | Program::NotKnown => None,
        },
        service: String::new(),
        openssh: if let Seen::Known(version) = &machine.openssh { openssh_of(version.as_str()) } else { String::new() },
    })
}

fn processor_name(processor: Processor) -> &'static str {
    match processor {
        Processor::X86_64 => "x86_64",
        Processor::Aarch64 => "aarch64",
    }
}

/// `OpenSSH_10.0p1`, as the program calls itself, from the version of its package, `1:10.0p1-7`.
fn openssh_of(package: &str) -> String {
    let after_epoch = package.split_once(':').map_or(package, |(_, version)| version);
    format!("OpenSSH_{}", after_epoch.split_once('-').map_or(after_epoch, |(version, _)| version))
}

/// The file or the setting of a part, as [`crate::stalwart_plan::missing_word`] and [`crate::stalwart_plan::drift_word`] read it.
fn code_of(part: Part, spec: &Spec) -> String {
    match part {
        Part::Account => "user:stalwart".to_string(),
        Part::Settings => "file:/etc/stalwart/config.json".to_string(),
        Part::Environment => "file:/etc/stalwart/stalwart.env".to_string(),
        Part::Administrator => "file:/etc/stalwart/cli.env".to_string(),
        Part::Service => "unit:/etc/systemd/system/stalwart.service".to_string(),
        Part::Domain => format!("domain:{}", spec.domain),
        Part::Names => format!("names:{}", spec.mail_host),
        Part::Listener(listener) => format!("listener:{}", listener_name(listener)),
        Part::Postmaster => "account:postmaster".to_string(),
        Part::Doors => "doors:open".to_string(),
        Part::Pages => "pages:on".to_string(),
        Part::Keys => "dkim:none".to_string(),
    }
}

fn listener_name(listener: Listener) -> &'static str {
    match listener {
        Listener::Smtp => "smtp",
        Listener::Submission => "submission",
        Listener::Submissions => "submissions",
        Listener::Imaps => "imaps",
        Listener::Http => "http",
        Listener::Https => "https",
        Listener::Admin => "admin",
    }
}

/// Which step makes a part.
fn step_of(part: Part) -> StepId {
    match part {
        Part::Account | Part::Settings | Part::Environment | Part::Administrator | Part::Service => StepId::Service,
        Part::Domain | Part::Names | Part::Listener(_) | Part::Postmaster | Part::Doors | Part::Pages | Part::Keys => StepId::Configure,
    }
}

fn report(drift: Vec<String>, missing: Vec<String>) -> CheckReport {
    let state = match (drift.is_empty(), missing.is_empty()) {
        (false, _) => CheckState::Drift,
        (true, false) => CheckState::Needed,
        (true, true) => CheckState::Unchanged,
    };
    CheckReport { state: Some(state), drift, missing }
}

/// What the set-up found out so far.
struct Found {
    stand: Stand,
    around: Around,
}

impl MailServer<'_> {
    /// How the mail server stands. Nothing is changed.
    ///
    /// # Errors
    ///
    /// The words of the connection, or `azworkspace-gap-answer-unreadable`.
    pub fn look(&self) -> Outcome<Stand> {
        let order = Order::Look { domain: name_of(&self.spec.domain)?, host: name_of(&self.spec.mail_host)? };
        let Done::Looked(stand) = self.orders.mail(order, &[])? else { return Err(unreadable()) };
        Ok(stand)
    }

    fn found(&self) -> Outcome<Found> {
        Ok(Found { stand: self.look()?, around: self.orders.around()? })
    }

    /// The version that belongs on the server: the one that is there, because only an upgrade replaces it, and otherwise the one of the spec.
    fn version(&self, stand: &Stand) -> Outcome<Version> {
        match stand.program {
            Program::Is(version) => Ok(version),
            Program::None | Program::Other | Program::NotKnown => version_of(&self.spec.release.stalwart),
        }
    }

    /// What `step` would do.
    fn check(&self, step: StepId, found: &Found) -> Outcome<CheckReport> {
        let Found { stand, around } = found;
        match step {
            StepId::Download => {
                let Seen::Known(brought) = &stand.brought else { return Err(no_answer(step)) };
                let version = self.version(stand)?;
                Ok(report(Vec::new(), if brought.contains(&version) { Vec::new() } else { vec![format!("binary:stalwart {version}")] }))
            }
            StepId::Service | StepId::Configure => {
                let of_step: Vec<&Difference> = stand.differs.iter().filter(|difference| step_of(difference.part) == step).collect();
                if of_step.iter().any(|difference| difference.is == Is::NotKnown) {
                    return Err(no_answer(step));
                }
                // it says nothing of its settings, for example because it never ran
                if step == StepId::Configure && stand.answers == Answers::No {
                    return Ok(report(Vec::new(), vec!["running:stalwart".to_string()]));
                }
                // somebody took a setting away that was there, while a file that is missing was never made
                let is_drift = |difference: &&&Difference| step == StepId::Configure || difference.is == Is::Different;
                let codes = |wanted: bool| of_step.iter().filter(|d| is_drift(d) == wanted).map(|d| code_of(d.part, self.spec)).collect::<Vec<String>>();
                Ok(report(codes(true), codes(false)))
            }
            StepId::Firewall => {
                let missing = match &around.firewall {
                    Firewall::On { open } | Firewall::Differs { open } => ports::mail().difference(open).map(|port| format!("port:{}", port.number)).collect(),
                    // nothing keeps a port shut
                    Firewall::None | Firewall::Off { .. } => Vec::new(),
                    Firewall::NotKnown => return Err(no_answer(step)),
                };
                Ok(report(Vec::new(), missing))
            }
            StepId::Connect | StepId::HostCheck | StepId::Verify | StepId::Deliver | StepId::Names | StepId::Drive | StepId::SyncRule => {
                Err(Words::new("azworkspace-install-step-has-no-script").arg("step", step.name()))
            }
        }
    }

    /// Looks at every step in [`LOOKED_AT`]. One that the server says nothing about does not hide the others.
    ///
    /// # Errors
    ///
    /// The words of the connection.
    pub fn check_all(&self) -> Outcome<Vec<(StepId, Outcome<CheckReport>)>> {
        let found = self.found()?;
        Ok(LOOKED_AT.iter().map(|&step| (step, self.check(step, &found))).collect())
    }

    /// Gets the archive of `version` for the processor of the server. Its hash was known before, so it does not matter where it comes from.
    ///
    /// # Errors
    ///
    /// `azworkspace-install-not-checked`: no hash is known. `azworkspace-install-checksum`: every address has another file.
    /// `azworkspace-install-download`: no address has one.
    fn archive(&self, version: Version, triple: &str) -> Outcome<Vec<u8>> {
        let builds = stalwart_files::find_all(&self.spec.files, &format!("v{version}"), triple);
        if builds.is_empty() {
            return Err(Words::new("azworkspace-install-not-checked").arg("version", version));
        }
        let mut why = "azworkspace-install-download";
        for file in builds {
            for address in &file.addresses {
                match fetch(self.http, address, &file.sha256, file.size) {
                    Fetched::Whole(bytes) => return Ok(bytes),
                    Fetched::Other => why = "azworkspace-install-checksum",
                    Fetched::Nothing => {}
                }
            }
        }
        Err(Words::new(why).arg("file", stalwart_files::archive(triple)))
    }

    /// Puts the program of `version` on the server. Nothing starts it.
    ///
    /// # Errors
    ///
    /// The archive could not be fetched, or the words of the order.
    pub fn bring(&self, version: Version) -> Outcome<()> {
        let archive = self.archive(version, triple_of(self.orders)?)?;
        let order = Order::Bring { version, sha384: Digest::of(&archive), bytes: archive.len() as u64 };
        let Done::Brought = self.orders.mail(order, &archive)? else { return Err(unreadable()) };
        Ok(())
    }

    /// Gives the order that makes the account, the files, the service and the settings.
    ///
    /// # Errors
    ///
    /// `azworkspace-mail-setup-copies`: the server copies the mail of an older version, and nothing is set up yet.
    fn give_set_up(&self, stand: &Stand) -> Outcome<Stand> {
        let copies = match stand.older_mail {
            OlderMail::Copies { .. } => return Err(Words::new("azworkspace-mail-setup-copies")),
            OlderMail::NotCopied { .. } => "azworkspace-mail-setup-copies-again",
            OlderMail::None | OlderMail::NotKnown => "azworkspace-mail-setup-copies",
        };
        let order = Order::SetUp { version: self.version(stand)?, domain: name_of(&self.spec.domain)?, host: name_of(&self.spec.mail_host)? };
        match self.orders.mail(order, &[])? {
            Done::SetUp(stand) => Ok(stand),
            Done::CopyBegun => Err(Words::new(copies)),
            Done::Machine(_)
            | Done::Looked(_)
            | Done::Brought
            | Done::UpgradeBegun
            | Done::CertificateAsked
            | Done::Restarted
            | Done::OldDataDeleted
            | Done::Administrator { .. }
            | Done::TakenAway => Err(unreadable()),
        }
    }

    /// Does `step` and looks at the server again.
    fn act(&self, step: StepId, found: &Found) -> Outcome<Found> {
        match step {
            StepId::Download => {
                self.bring(self.version(&found.stand)?)?;
                Ok(Found { stand: self.look()?, around: found.around.clone() })
            }
            StepId::Service | StepId::Configure => Ok(Found { stand: self.give_set_up(&found.stand)?, around: found.around.clone() }),
            StepId::Firewall => {
                self.open_ports()?;
                Ok(Found { stand: found.stand.clone(), around: self.orders.around()? })
            }
            StepId::Connect | StepId::HostCheck | StepId::Verify | StepId::Deliver | StepId::Names | StepId::Drive | StepId::SyncRule => {
                Err(Words::new("azworkspace-install-step-has-no-script").arg("step", step.name()))
            }
        }
    }

    /// Does one step, whatever a look says.
    ///
    /// # Errors
    ///
    /// The words of the connection, or why the step was not done.
    pub fn apply_step(&self, step: StepId) -> Outcome<StepState> {
        self.act(step, &self.found()?).map(|_| StepState::Changed)
    }

    /// Lets others reach the ports of the mail server.
    ///
    /// # Errors
    ///
    /// The words of the connection, or `azworkspace-mail-setup-port` for a port at which the mail server does not listen.
    pub fn open_ports(&self) -> Outcome<()> {
        match self.orders.open(&ports::mail())? {
            Opened::NotLockedDown => Ok(()),
            Opened::Tried(tried) => {
                tried.rest?;
                if tried.silent.is_empty() { Ok(()) } else { Err(Words::new("azworkspace-mail-setup-port").arg("ports", ports::text(&tried.silent))) }
            }
        }
    }

    /// Sets the mail server up. `install` records every step, and `on_event` is told before and after each one. `host` is what [`look_at_host`] found.
    ///
    /// # Errors
    ///
    /// The host cannot take the install (`azworkspace-install-blocked`); a step fails (its words; it is `Failed` in `install` and the later ones stay
    /// `Pending`); or the mail server is not as it should be after the steps (`azworkspace-install-not-running`, `azworkspace-install-no-keys`).
    pub fn set_up(&self, host: &HostCheck, now: i64, install: &mut Install, on_event: &mut dyn FnMut(StepId, &Event)) -> Outcome<SetUp> {
        if let Some(blocker) = host.checks.iter().find(|check| check.level == Level::Fail) {
            return Err(Words::new("azworkspace-install-blocked").arg("why", &blocker.id));
        }
        install.release = self.spec.release.clone();
        install.set(StepId::Connect, StepStatus::Done(StepState::Unchanged));
        install.set(StepId::HostCheck, StepStatus::Done(StepState::Unchanged));
        let mut found = self.found()?;
        let mut drift = Vec::new();
        // one order does both of its steps
        let mut settled = StepState::Unchanged;
        for step in LOOKED_AT {
            install.set(step, StepStatus::Running);
            on_event(step, &Event::Started);
            let did = self.check(step, &found).and_then(|report| {
                let kept = install.accepted_for(step);
                match report.state {
                    Some(CheckState::Unchanged) => Ok(Did::Nothing),
                    Some(CheckState::Drift) if report.drift.iter().all(|code| kept.contains(code)) => Ok(Did::Nothing),
                    Some(CheckState::Drift) => Ok(Did::Differs(report)),
                    // this order writes the files too, and somebody changed one of them
                    Some(CheckState::Needed) if step == StepId::Configure && self.check(StepId::Service, &found)?.state == Some(CheckState::Drift) => {
                        Err(Words::new("azworkspace-mail-setup-differs"))
                    }
                    Some(CheckState::Needed) => Ok(Did::Must),
                    None => Err(no_answer(step)),
                }
            });
            let ended = match did {
                Ok(Did::Must) => self.act(step, &found).map(|new| {
                    found = new;
                    if step == StepId::Service {
                        settled = StepState::Changed;
                    }
                    Some(StepState::Changed)
                }),
                Ok(Did::Nothing) => Ok(Some(if step == StepId::Configure { settled } else { StepState::Unchanged })),
                Ok(Did::Differs(report)) => {
                    drift.push((step, report));
                    Ok(None)
                }
                Err(words) => Err(words),
            };
            match ended {
                Ok(Some(state)) => {
                    install.set(step, StepStatus::Done(state));
                    on_event(step, &Event::Done(state));
                }
                Ok(None) => install.set(step, StepStatus::Pending),
                Err(words) => return Err(failed(step, words, install, on_event)),
            }
        }
        install.set(StepId::Verify, StepStatus::Running);
        on_event(StepId::Verify, &Event::Started);
        match self.look().and_then(|stand| self.installed(&stand, now)) {
            Ok(installed) => {
                install.set(StepId::Verify, StepStatus::Done(StepState::Unchanged));
                on_event(StepId::Verify, &Event::Done(StepState::Unchanged));
                install.version = Some(installed.version.to_string());
                Ok(SetUp { installed, drift })
            }
            Err(words) => Err(failed(StepId::Verify, words, install, on_event)),
        }
    }

    /// A mail server that runs and has its keys.
    fn installed(&self, stand: &Stand, now: i64) -> Outcome<Installed> {
        let state = match (&stand.runs, stand.answers) {
            (Seen::Known(Runs::Yes), Answers::Yes) => None,
            (Seen::Known(Runs::Yes), Answers::No) => Some("active"),
            (Seen::Known(Runs::No), _) => Some("inactive"),
            (Seen::NotKnown, _) => Some("unknown"),
        };
        if let Some(state) = state {
            return Err(Words::new("azworkspace-install-not-running").arg("state", state));
        }
        let keys = keys_of(stand, &self.spec.domain);
        if keys.is_empty() {
            return Err(Words::new("azworkspace-install-no-keys"));
        }
        Ok(Installed { checks: health_checks(stand, now), keys, version: self.version(stand)? })
    }

    /// Looks at a mail server from inside, and from this computer whether its ports answer. A port that does not answer here is a warning, because many
    /// home networks block port 25. `host` is the address of the server.
    ///
    /// # Errors
    ///
    /// The words of the connection.
    pub fn health(&self, host: &str, reach: &dyn Reach, now: i64) -> Outcome<Vec<Check>> {
        let stand = self.look()?;
        let mut checks = health_checks(&stand, now);
        if stand.runs == Seen::Known(Runs::Yes) {
            for (port, name) in MAIL_PORTS.iter().filter(|(port, _)| *port != 80) {
                let (key, level) = if reach.can_connect(host, *port) { ("azworkspace-check-reachable", Level::Ok) } else { ("azworkspace-check-unreachable", Level::Warn) };
                checks.push(Check::new(&format!("reach-{port}"), level, Words::new(key).arg("port", port).arg("name", name)));
            }
        }
        Ok(checks)
    }

    /// Which versions are on the server, what its system waits for, and how long the certificate lasts. `drive` is what the server says of the copies.
    ///
    /// # Errors
    ///
    /// The words of the connection.
    pub fn facts(&self, drive: &Looked) -> Outcome<ServerFacts> {
        let Done::Machine(machine) = self.orders.mail(Order::LookAtMachine, &[])? else { return Err(unreadable()) };
        let Found { stand, around } = self.found()?;
        Ok(facts_of(&machine, &around, &stand, drive))
    }

    /// # Errors
    ///
    /// The words of the connection, or why it did not start.
    pub fn restart(&self) -> Outcome<()> {
        let Done::Restarted = self.orders.mail(Order::Restart, &[])? else { return Err(unreadable()) };
        Ok(())
    }

    /// Deletes the data that upgrades left on the server.
    ///
    /// # Errors
    ///
    /// The words of the connection, or why they are not all gone.
    pub fn delete_old_data(&self) -> Outcome<()> {
        let Done::OldDataDeleted = self.orders.mail(Order::DeleteOldData, &[])? else { return Err(unreadable()) };
        Ok(())
    }

    /// The mail server gets a certificate by itself from now on. Call it when the names of the domain lead to the server, because the authority checks that.
    ///
    /// # Errors
    ///
    /// The words of the connection, or why the mail server did not take it.
    pub fn get_certificate(&self) -> Outcome<()> {
        // every domain has this address
        let contact = Address::try_from(format!("postmaster@{}", self.spec.domain)).map_err(|_| Words::new("azworkspace-install-script-unsafe"))?;
        let Done::CertificateAsked = self.orders.mail(Order::GetCertificate { domain: name_of(&self.spec.domain)?, contact }, &[])? else { return Err(unreadable()) };
        Ok(())
    }
}

/// What a look at one step came to.
enum Did {
    Nothing,
    Must,
    Differs(CheckReport),
}

fn failed(step: StepId, words: Words, install: &mut Install, on_event: &mut dyn FnMut(StepId, &Event)) -> Words {
    install.set(step, StepStatus::Failed(words.clone()));
    on_event(step, &Event::Failed(words.clone()));
    words
}

/// The keys that sign the mail of `domain`.
#[must_use]
pub fn keys_of(stand: &Stand, domain: &str) -> Vec<DkimKey> {
    let Seen::Known(domains) = &stand.domains else { return Vec::new() };
    let of_domain = domains.iter().filter(|known| known.name.as_str().eq_ignore_ascii_case(domain)).flat_map(|known| &known.keys);
    of_domain
        .map(|key| DkimKey {
            selector: key.selector.as_str().to_string(),
            algorithm: match key.kind {
                KeyKind::Rsa => DkimAlgorithm::Rsa,
                KeyKind::Ed25519 => DkimAlgorithm::Ed25519,
            },
            public_key: key.key.clone(),
        })
        .collect()
}

/// How a mail server is, as lines for a person. `now`: seconds since 1970.
#[must_use]
pub fn health_checks(stand: &Stand, now: i64) -> Vec<Check> {
    let line = |id: &str, level: Level, key: &str| Check::new(id, level, Words::new(key));
    if let Upgrade::Works { .. } = stand.upgrade {
        // it is off for a while, or nobody else reaches it, and that is as it should be
        return std::iter::once(line("upgrade", Level::Warn, "azworkspace-upgrade-card-running")).chain(disk_check(stand)).collect();
    }
    let mut checks = Vec::new();
    match stand.older_mail {
        // the mail server is not set up yet, and that is as it should be
        OlderMail::Copies { .. } => return std::iter::once(line("older-mail", Level::Warn, "azworkspace-mail-setup-copies")).chain(disk_check(stand)).collect(),
        OlderMail::NotCopied { .. } => checks.push(line("older-mail", Level::Fail, "azworkspace-upgrade-trouble-copy")),
        OlderMail::NotKnown => checks.push(line("older-mail", Level::Warn, "azworkspace-upgrade-marker-unreadable")),
        OlderMail::None => {}
    }
    // a closed port of a mail server that is off is no fault of its own
    let closed = match stand.runs {
        Seen::Known(Runs::Yes) => {
            let version = match stand.program {
                Program::Is(version) => version.to_string(),
                Program::None | Program::Other | Program::NotKnown => "?".to_string(),
            };
            checks.push(Check::new("service", Level::Ok, Words::new("azworkspace-check-service-running").arg("version", version)));
            checks.push(match stand.answers {
                Answers::Yes => line("ready", Level::Ok, "azworkspace-check-ready"),
                Answers::No => line("ready", Level::Warn, "azworkspace-check-not-ready").fixed_by(Fix::RestartService),
            });
            Level::Fail
        }
        Seen::Known(Runs::No) => {
            checks.push(line("service", Level::Fail, "azworkspace-check-service-stopped").fixed_by(Fix::RestartService));
            Level::Warn
        }
        Seen::NotKnown => {
            checks.push(line("service", Level::Warn, "azworkspace-check-service-unknown"));
            Level::Warn
        }
    };
    match &stand.ports {
        Seen::Known(open) => checks.extend(MAIL_PORTS.iter().map(|(port, name)| {
            let check = |level: Level, key: &str| Check::new(&format!("port-{port}"), level, Words::new(key).arg("port", port).arg("name", name));
            if open.contains(port) { check(Level::Ok, "azworkspace-check-port-open") } else { check(closed, "azworkspace-check-port-closed").fixed_by(Fix::OpenPorts) }
        })),
        Seen::NotKnown => checks.push(line("ports", Level::Warn, "azworkspace-check-ports-unknown")),
    }
    let ends = |ends: &str| match unix_from_iso(ends) {
        Some(ends) if ends - now >= SOON => None,
        Some(_) => Some("azworkspace-check-certificate-expiring"),
        None => Some("azworkspace-upgrade-cert-unknown"),
    };
    let trouble = match &stand.certificate {
        Seen::Known(Certificate::Own) => Some("azworkspace-check-certificate-temporary"),
        Seen::Known(Certificate::Authority { ends: end }) => ends(end.as_str()),
        Seen::NotKnown => Some("azworkspace-upgrade-cert-unknown"),
    };
    checks.push(match trouble {
        None => line("certificate", Level::Ok, "azworkspace-check-certificate-ok"),
        Some(key) => line("certificate", Level::Warn, key).fixed_by(Fix::GetCertificate),
    });
    checks.extend(disk_check(stand));
    checks
}

fn disk_check(stand: &Stand) -> Option<Check> {
    let Seen::Known(used) = stand.used else { return None };
    let (key, level) = match used {
        97.. => ("azworkspace-check-disk-full", Level::Fail),
        90.. => ("azworkspace-check-disk-filling", Level::Warn),
        _ => ("azworkspace-check-disk-fine", Level::Ok),
    };
    Some(Check::new("disk", level, Words::new(key).arg("used", used)))
}

#[cfg(test)]
#[path = "mail_setup_test.rs"]
pub(crate) mod mail_setup_test;
