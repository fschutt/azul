//! The work behind the orders about the program of the mail server: it comes onto the server, gets its account, its files and its service, and its first
//! settings.
//!
//! The first settings need a detour. A new mail server listens nowhere until its settings say where, and its settings are changed by asking it. So it
//! runs once in a mode of its own for that, in which it listens on the server itself only:
//!
//! ```text
//! SetUp
//!   -> useradd, /etc/stalwart/..., stalwart.service      each only when it is not as it should be
//!   -> stalwart-recovery.service                         the same program with the same rights, at 127.0.0.1:8080
//!        x:Domain/set, x:NetworkListener/set, ...
//!   -> systemctl enable, restart stalwart.service        from now on it listens at its ports
//! ```
//!
//! Without that detour it would make listeners of its own at its first start, one of them for its administration and for everybody. So its service does not
//! run before it has settings.

mod archive;
mod data;
mod files;
#[cfg(test)]
mod fake;
mod settings;
pub mod upgrade;

use std::{
    collections::BTreeSet,
    fs,
    path::Path,
};

use azlin_known::Read;
use azlin_orders::{
    send::Processor,
    server::{
        account,
        sockets::{sockets, Protocol, Socket, Use},
        Account, Carried, FileOf, Right,
    },
    Left, Rng, SecretText,
};

use self::{
    files::Wanted,
    settings::{Did, Stop},
    upgrade::First,
};
use super::{
    administrator::{restart, until_it_answers, SERVICE, TO_START},
    made, Here, MAIL_USER,
};
use crate::{
    mail::{
        program::{Answers, Difference, Done as ProgramDone, Is, Machine, No as ProgramNo, Order, Part, Program, Runs, Stand, Version, PORTS},
        Done, No,
    },
    names::DnsName,
    server::{
        firewall, packages,
        programs::{self, Coming, NotIn},
        seen,
        system::{as_service, Answered, System},
    },
    Firewall, Seen,
};

/// The one that this program was made for. There is no release of it for another one.
const PROCESSOR: Processor = if cfg!(target_arch = "aarch64") { Processor::Aarch64 } else { Processor::X86_64 };
/// The service of the first settings.
const RECOVERY: &str = "stalwart-recovery.service";
/// The port of the administration, on the server itself.
const ADMINISTRATION: u16 = 8080;
/// How often the new mail server is asked for the keys of its domain, once a second. It makes them after its start.
const TRIES: u32 = 30;

fn done(done: ProgramDone) -> Carried<Done, No> {
    Carried::Done(Done::Program(done))
}

/// What the disk with the mail has: the free bytes, and how much is in use in percent. Before the first start there is only the folder above it.
fn disk(system: &dyn System) -> Option<(u64, u8)> {
    let printed = [files::DATA, "/var/lib"].into_iter().find_map(|folder| match system.ask("df", &["-P", "-k", "--", folder]) {
        Answered::Well(printed) => Some(printed),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => None,
    })?;
    // Filesystem 1024-blocks Used Available Capacity Mounted on
    let fields: Vec<&str> = printed.lines().nth(1)?.split_whitespace().collect();
    let free: u64 = fields.get(3)?.parse().ok()?;
    Some((free.checked_mul(1024)?, fields.get(4)?.strip_suffix('%')?.parse().ok()?))
}

fn look_at_machine(here: Here<'_>) -> Machine {
    // `/etc/os-release` is a link to this one
    let system = match here.place.read(Path::new("/usr/lib/os-release"), 64 << 10) {
        Read::Known(content) => {
            let text = String::from_utf8_lossy(&content.bytes).into_owned();
            text.lines().find_map(|line| line.strip_prefix("PRETTY_NAME=")).map(|name| name.trim_matches(['"', '\'']).into())
        }
        Read::NotThere | Read::NotKnown(_) => None,
    };
    let memory = fs::read_to_string(here.proc.join("meminfo")).ok().and_then(|text| {
        let line = text.lines().find_map(|line| line.strip_prefix("MemTotal:"))?;
        line.trim().strip_suffix(" kB")?.trim().parse::<u64>().ok()?.checked_mul(1024)
    });
    Machine {
        system: seen(system),
        processor: PROCESSOR,
        memory: seen(memory),
        free: seen(disk(here.system).map(|(free, _)| free)),
        address: seen(here.system.own_address()),
        openssh: packages::version(here.system, "openssh-server"),
        waiting: packages::waiting(here.system, here.place),
        program: files::program(here.place),
    }
}

/// What listens for connections at a port of the mail server.
fn at_our_ports(proc: &Path) -> Option<Vec<Socket>> {
    let ours = |socket: &Socket| {
        socket.protocol == Protocol::Tcp && socket.does == Use::Listens && (PORTS.contains(&socket.port) || socket.port == ADMINISTRATION)
    };
    match sockets(proc) {
        Read::Known(all) => Some(all.into_iter().filter(ours).collect()),
        Read::NotThere | Read::NotKnown(_) => None,
    }
}

fn its_ports(here: Here<'_>) -> Seen<BTreeSet<u16>> {
    let user = match account(here.place, MAIL_USER) {
        Read::Known(Account { user, .. }) => user,
        Read::NotThere => return Seen::Known(BTreeSet::new()),
        Read::NotKnown(_) => return Seen::NotKnown,
    };
    let from_outside = |socket: &Socket| socket.user == user && PORTS.contains(&socket.port) && !socket.address.is_loopback();
    seen(at_our_ports(here.proc).map(|all| all.into_iter().filter(from_outside).map(|socket| socket.port).collect()))
}

fn account_differs(here: Here<'_>) -> Option<Difference> {
    let is = match account(here.place, MAIL_USER) {
        Read::Known(_) => return None,
        Read::NotThere => Is::Missing,
        Read::NotKnown(_) => Is::NotKnown,
    };
    Some(Difference { part: Part::Account, is })
}

/// The files as they should be for the password that is there. Without one, nothing can be said about the two files with it.
fn files_differ(here: Here<'_>, host: &DnsName) -> Vec<Difference> {
    let service = |is| vec![Difference { part: Part::Service, is }];
    let version = match files::program(here.place) {
        Program::Is(version) => version,
        Program::None => return service(Is::Missing),
        Program::Other => return service(Is::Different),
        Program::NotKnown => return service(Is::NotKnown),
    };
    let (password, unknown) = match super::administrator(here.place) {
        Ok((_, password)) => (password, None),
        Err(No::NotThere) => (SecretText::new(String::new()), Some(Is::Missing)),
        Err(_) => (SecretText::new(String::new()), Some(Is::NotKnown)),
    };
    let differs = |wanted: &Wanted| match (wanted.part, unknown) {
        (Part::Environment | Part::Administrator, Some(is)) => Some(Difference { part: wanted.part, is }),
        _ => wanted.differs(here.place),
    };
    files::all(version, host, &password).iter().filter_map(differs).collect()
}

fn look(here: Here<'_>, domain: &DnsName, host: &DnsName) -> Stand {
    let runs = match here.system.ask("systemctl", &["is-active", "--quiet", SERVICE]) {
        Answered::Well(_) => Seen::Known(Runs::Yes),
        Answered::Badly => Seen::Known(Runs::No),
        Answered::NotThere | Answered::NoAnswer => Seen::NotKnown,
    };
    let mut stand = Stand {
        program: files::program(here.place),
        brought: files::brought(here.place),
        runs,
        answers: Answers::No,
        ports: its_ports(here),
        differs: account_differs(here).into_iter().chain(files_differ(here, host)).collect(),
        used: seen(disk(here.system).map(|(_, used)| used)),
        certificate: Seen::NotKnown,
        domains: Seen::NotKnown,
        upgrade: upgrade::stands(here.place),
        older_mail: upgrade::older_mail(here.place),
        old_data: upgrade::old_data(here.system, here.place),
    };
    if let Ok(settings) = settings::read(here.server, here.place) {
        stand.answers = Answers::Yes;
        stand.differs.extend(settings.differs(domain, host));
        stand.certificate = Seen::Known(settings.certificate(host));
        stand.domains = Seen::Known(settings.domains());
    }
    stand
}

/// Puts the program into its folder, when it says of itself that it is this version.
fn bring(here: Here<'_>, version: Version, file: &FileOf) -> Result<(), ProgramNo> {
    let Here { system, place, .. } = here;
    let FileOf::Here(archive) = file else { return Err(ProgramNo::Archive) };
    let archive = archive.from_the_start().map_err(|_| ProgramNo::Archive)?;
    let program = files::program_of(version);
    // the mail server runs it with an account of its own, so that one has to come in
    if place.find_or_make_folder(Path::new("/opt"), 0o755).map_err(|_| ProgramNo::NotWritten)? & 0o001 == 0 {
        return Err(ProgramNo::FolderClosed);
    }
    for folder in [Some(Path::new(files::PROGRAMS)), program.parent()].into_iter().flatten() {
        place.make_folder(folder, 0o755).map_err(|_| ProgramNo::NotWritten)?;
    }
    let coming = Coming { to: &program, asked: "--version", version };
    programs::bring(system, place, coming, |to| archive::unpack(archive, to)).map_err(|no| match no {
        NotIn::File => ProgramNo::Archive,
        NotIn::NoRoom => ProgramNo::NoRoom,
        NotIn::NotWritten => ProgramNo::NotWritten,
        NotIn::OtherVersion => ProgramNo::OtherVersion,
        NotIn::DoesNotStart => ProgramNo::DoesNotStart,
    })
}

/// What a mail server that is set up starts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartsOn {
    /// No mail yet, or mail of the same version.
    ItsOwn,
    /// The mail of an older version, which was taken away. It changes that mail at its first start, and the older one cannot read it afterwards.
    MailOf(Version),
}

/// Everything that can refuse, before anything is changed.
fn may_set_up(here: Here<'_>, version: Version) -> Result<StartsOn, ProgramNo> {
    let on = match files::program(here.place) {
        // the mail of one that was taken away is still there
        Program::None => match data::version(here.place) {
            Read::NotThere => StartsOn::ItsOwn,
            Read::Known(of) if of < version => StartsOn::MailOf(of),
            Read::Known(of) if of == version => StartsOn::ItsOwn,
            Read::Known(of) => return Err(ProgramNo::OlderThanData(of)),
            Read::NotKnown(_) => return Err(ProgramNo::DataNotKnown),
        },
        Program::Is(runs) if runs == version => StartsOn::ItsOwn,
        Program::Is(runs) => return Err(ProgramNo::OtherRuns(runs)),
        Program::Other | Program::NotKnown => return Err(ProgramNo::OtherService),
    };
    match here.place.open(&files::program_of(version)) {
        Read::Known(_) => {}
        Read::NotThere | Read::NotKnown(_) => return Err(ProgramNo::NotBrought),
    }
    match firewall::stands(here.system, here.place) {
        Firewall::On { .. } | Firewall::Differs { .. } => {}
        Firewall::None | Firewall::Off { .. } | Firewall::NotKnown => return Err(ProgramNo::NotLockedDown),
    }
    let user = match (account(here.place, MAIL_USER), on) {
        // nothing may change the mail while it is copied, also no mail server that runs without its service
        (Read::Known(_), StartsOn::MailOf(_)) | (Read::NotThere, _) => None,
        (Read::Known(Account { user, .. }), StartsOn::ItsOwn) => Some(user),
        (Read::NotKnown(_), _) => return Err(ProgramNo::NoAccount),
    };
    let listens = at_our_ports(here.proc).ok_or(ProgramNo::PortsNotKnown)?;
    match listens.iter().find(|socket| Some(socket.user) != user) {
        Some(socket) => Err(ProgramNo::PortTaken(socket.port)),
        None => Ok(on),
    }
}

/// The account and the files. `did` says whether one of them was not as it should be.
fn write_files(here: Here<'_>, version: Version, host: &DnsName, rng: &mut dyn Rng, did: &mut Did) -> Result<(), No> {
    let Here { system, place, .. } = here;
    if account_differs(here).is_some() {
        let words = ["useradd", "--system", "--user-group", "--no-create-home", "--home-dir", files::DATA, "--shell", "/usr/sbin/nologin", MAIL_USER];
        as_service(system, &words, No::Program(ProgramNo::NoAccount))?;
        *did = Did::Something;
    }
    // a password that is there stays: the apps and the copy of the mail may have it
    let password = match super::administrator(place) {
        Ok((_, password)) => password,
        Err(No::NotThere) => made(rng)?,
        Err(no) => return Err(no),
    };
    place.make_folder(Path::new(files::FOLDER), 0o755).map_err(|_| No::NotWritten)?;
    for wanted in files::all(version, host, &password) {
        if wanted.differs(place).is_some() {
            place.put(Path::new(wanted.path), &wanted.content).map_err(|_| No::NotWritten)?;
            *did = Did::Something;
        }
    }
    told(system, &["daemon-reload"]).map_err(No::Program)
}

/// Tells systemd something about a service.
fn told(system: &dyn System, words: &[&str]) -> Result<(), ProgramNo> {
    match system.ask("systemctl", words) {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(ProgramNo::NotAtStart),
    }
}

/// Runs the mail server so that it can be told its first settings, and ends that again however `work` ends.
fn in_recovery(here: Here<'_>, version: Version, work: impl FnOnce() -> Result<(), Stop>) -> Result<(), Stop> {
    let stop = |service: &str| match here.system.run("systemctl", &["stop", service], "", TO_START) {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(Stop::No(No::Program(ProgramNo::FirstStart))),
    };
    stop(SERVICE)?;
    // drop: it runs only when an order before was cut off, and there is no such service otherwise
    let _ = stop(RECOVERY);
    let [program, config] = files::start(version);
    let mut words: Vec<String> = ["--quiet", "--collect", "--unit=stalwart-recovery"].map(str::to_string).to_vec();
    words.extend([format!("--property=User={MAIL_USER}"), format!("--property=Group={MAIL_USER}")]);
    words.extend(files::WALLS.iter().map(|wall| format!("--property={wall}")));
    // it ends with this order. When this program is killed in between, it ends by itself
    words.push("--property=RuntimeMaxSec=1h".to_string());
    words.push(format!("--property=EnvironmentFile={}", super::administrator::ENVIRONMENT));
    // without the last one it listens for the outside too
    words.extend(["MODE=1", "MODE_PORT=8080", "MODE_BIND=127.0.0.1"].map(|setting| format!("--setenv=STALWART_RECOVERY_{setting}")));
    words.extend(["--".to_string(), program, config]);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let told = match here.system.ask("systemd-run", &words) {
        Answered::Well(_) => until_it_answers(here.server, here.place).map_err(Stop::No).and_then(|()| work()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(Stop::No(No::Program(ProgramNo::FirstStart))),
    };
    // two of them cannot have the data, so the service would not start beside it
    let stopped = stop(RECOVERY);
    told.and(stopped)
}

fn set_up(here: Here<'_>, version: Version, domain: &DnsName, host: &DnsName, rng: &mut dyn Rng) -> Carried<Done, No> {
    let Here { server, system, place, .. } = here;
    let first = may_set_up(here, version).map_err(No::Program).and_then(|on| match on {
        StartsOn::ItsOwn => Ok(First::Nothing),
        StartsOn::MailOf(of) => upgrade::copy_before(here, of, version),
    });
    // the version is noted before it starts, so that no data are there without one
    let ready = first.and_then(|first| match first {
        First::Nothing => upgrade::forget_copy(place).and_then(|()| data::ran(place, version).map_err(|_| No::NotWritten)).map(|()| first),
        First::CopyBegun => Ok(first),
    });
    match ready {
        Ok(First::Nothing) => {}
        Ok(First::CopyBegun) => return done(ProgramDone::CopyBegun),
        Err(no) => return Carried::No(no),
    }
    let mut did = Did::Nothing;
    let stopped = |stop: Stop, did: Did| match (stop, did) {
        (Stop::No(why), Did::Nothing) => Carried::No(why),
        (Stop::No(why), Did::Something) => Carried::Stopped { why, left: Left::Changed },
        (Stop::NotSeen, _) => Carried::NotSeen,
    };
    // it gets there only with all its settings
    let in_use = told(system, &["is-enabled", "--quiet", SERVICE]).is_ok();
    if let Err(no) = write_files(here, version, host, rng, &mut did) {
        return stopped(Stop::No(no), did);
    }
    let as_it_runs = match did {
        Did::Nothing => settings::read(server, place).is_ok(),
        // it may run with the old files, and it may have no settings yet
        Did::Something => false,
    };
    let settled = if as_it_runs {
        settings::settle(server, place, domain, host, &mut did)
    } else {
        did = Did::Something;
        in_recovery(here, version, || settings::settle(server, place, domain, host, &mut Did::Nothing))
    };
    let started = match (&settled, did) {
        (Ok(()), Did::Nothing) => told(system, &["enable", "--quiet", SERVICE]).map_err(No::Program),
        (Ok(()), Did::Something) => told(system, &["enable", "--quiet", SERVICE]).map_err(No::Program).and_then(|()| restart(server, system, place)),
        // a mail server that somebody uses must not stay off for an error, and one without its settings must not run
        (Err(_), Did::Something) if in_use => restart(server, system, place),
        (Err(_), Did::Something | Did::Nothing) => Ok(()),
    };
    match settled.and(started.map_err(Stop::No)) {
        Ok(()) => {}
        Err(stop) => return stopped(stop, did),
    }
    for _ in 0..TRIES {
        match settings::read(server, place) {
            Ok(settings) if settings.has_keys(domain) => break,
            Ok(_) | Err(_) => server.wait(),
        }
    }
    done(ProgramDone::SetUp(look(here, domain, host)))
}

fn take_away(here: Here<'_>) -> Carried<Done, No> {
    match files::program(here.place) {
        Program::None => return done(ProgramDone::TakenAway),
        // one that was set up before the version was noted
        Program::Is(runs) => match data::ran(here.place, runs) {
            Ok(()) => {}
            Err(_) => return Carried::No(No::NotWritten),
        },
        Program::Other | Program::NotKnown => return Carried::No(No::Program(ProgramNo::OtherService)),
    }
    let stopped = || Carried::Stopped { why: No::Program(ProgramNo::NotAtStart), left: Left::NotKnown };
    // A set up that was cut off can leave this one behind. `is-active` ends with an error for a service that does not run, and that one needs no end.
    match here.system.ask("systemctl", &["is-active", "--quiet", RECOVERY]) {
        Answered::Well(_) => match here.system.run("systemctl", &["stop", RECOVERY], "", TO_START) {
            Answered::Well(_) => {}
            Answered::Badly | Answered::NotThere | Answered::NoAnswer => return stopped(),
        },
        Answered::Badly => {}
        Answered::NotThere | Answered::NoAnswer => return stopped(),
    }
    match here.system.run("systemctl", &["disable", "--now", "--quiet", SERVICE], "", TO_START) {
        Answered::Well(_) => {}
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => return stopped(),
    }
    if here.place.remove(Path::new(files::UNIT)).is_err() {
        return Carried::Stopped { why: No::NotWritten, left: Left::Changed };
    }
    match here.system.ask("systemctl", &["daemon-reload"]) {
        Answered::Well(_) => done(ProgramDone::TakenAway),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => stopped(),
    }
}

pub(super) fn rights(order: &Order) -> &'static [Right] {
    match order {
        Order::LookAtMachine | Order::Bring { .. } | Order::TakeAway => &[],
        Order::Look { .. } | Order::GetCertificate { .. } | Order::Restart | Order::DeleteOldData | Order::ShowAdministrator => &[Right::Files],
        // to read the rules of the kernel one has to be allowed to change them. The data of the mail server are its own
        Order::SetUp { .. } | Order::Upgrade { .. } => &[Right::Files, Right::Network],
    }
}

pub(super) fn carry_out(order: Order, here: Here<'_>, file: &FileOf, rng: &mut dyn Rng) -> Carried<Done, No> {
    let Here { server, system, place, .. } = here;
    match order {
        Order::LookAtMachine => done(ProgramDone::Machine(look_at_machine(here))),
        Order::Look { domain, host } => done(ProgramDone::Looked(look(here, &domain, &host))),
        Order::Bring { version, sha384: _, bytes: _ } => match bring(here, version, file) {
            Ok(()) => done(ProgramDone::Brought),
            Err(no) => Carried::No(No::Program(no)),
        },
        Order::SetUp { version, domain, host } => set_up(here, version, &domain, &host, rng),
        Order::Upgrade { to } => match upgrade::begin(here, to) {
            Ok(()) => done(ProgramDone::UpgradeBegun),
            Err(no) => Carried::No(no),
        },
        Order::GetCertificate { domain, contact } => {
            let mut did = Did::Nothing;
            match (settings::get_certificate(server, place, &domain, &contact, &mut did), did) {
                (Ok(()), _) => done(ProgramDone::CertificateAsked),
                (Err(Stop::No(no)), Did::Nothing) => Carried::No(no),
                (Err(Stop::No(why)), Did::Something) => Carried::Stopped { why, left: Left::Changed },
                (Err(Stop::NotSeen), _) => Carried::NotSeen,
            }
        }
        Order::Restart => match super::administrator(place) {
            Ok(_) => match restart(server, system, place) {
                Ok(()) => done(ProgramDone::Restarted),
                Err(why) => Carried::Stopped { why, left: Left::NotKnown },
            },
            Err(no) => Carried::No(no),
        },
        Order::DeleteOldData => match upgrade::delete_old_data(place) {
            Ok(()) => done(ProgramDone::OldDataDeleted),
            // some of them may be gone, and the order can be given again
            Err(why) => Carried::Stopped { why, left: Left::Changed },
        },
        Order::ShowAdministrator => match super::administrator(place) {
            Ok((user, password)) => done(ProgramDone::Administrator { user, password }),
            Err(no) => Carried::No(no),
        },
        Order::TakeAway => take_away(here),
    }
}

#[cfg(test)]
#[path = "program_test.rs"]
mod program_test;
