//! A newer version in the place of the one that runs, and the way back when it is worse.
//!
//! The order only looks and begins. The work is done by a service, `azlin-root upgrade-mail`, so it goes on when the connection of the app breaks and when
//! the server starts again in the middle. A file says how far it is, and it is written before each step:
//!
//! ```text
//! begun      the mail server is off, and /var/lib/stalwart is copied
//! copied     the service is told to start the new version, which nobody but this server reaches
//! started    the new version changes the data as it needs them, and is compared with the old one
//!   good       it is opened, and from now on it has mail of its own
//!   goes-back  the copy takes the place of the data, and the old version starts
//! ```
//!
//! Mail that arrives in the meantime is not lost: the server that sends it finds nobody at the port and tries again later. It would be lost when the new
//! version took it and went away again. So a rule of the kernel keeps everybody out until the new version is found good, and the way back is closed when
//! the rule goes.
//!
//! The mail server does not start by itself with the machine while this works, because the rule does not outlast a new start and this service does.
//!
//! The same service copies the mail of a version that was taken away, before a newer one is set up on it ([`copy_before`]). An order must not do that
//! itself: it would keep every other order away for hours, also the one that takes the key of a person out who has to go.

use std::{
    collections::BTreeSet,
    fs, io,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use azlin_known::Read;
use azlin_orders::{
    program_path,
    server::{account, kernel, Account, Content, Place, Right},
    OrderSet as _,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    super::{
        administrator::{until_it_answers, SERVICE, TO_START},
        Here, MAIL_USER,
    },
    data, disk, files, its_ports, settings, told,
};
use crate::{
    mail::{
        program::{Data, Domain, No as ProgramNo, OlderMail, Program, Step, Trouble, Upgrade, Version, PORTS},
        No,
    },
    server::{
        firewall,
        system::{Answered, System},
        Root,
    },
    Firewall, Order, Seen,
};

/// The word for `main` that does the work.
pub const WORD: &str = "upgrade-mail";
/// A folder of root. It is on the same disk as the data, so a folder changes its place in one step.
const FOLDER: &str = "/var/lib/azlin-root/mail";
/// Is there while an upgrade works.
const PLAN: &str = "/var/lib/azlin-root/mail/upgrade";
/// What became of the last one.
const ENDED: &str = "/var/lib/azlin-root/mail/upgrade-ended";
/// Is there while the mail of a version that was taken away is copied, and after a copy that did not work.
const BEFORE: &str = "/var/lib/azlin-root/mail/copy-before";
/// The end of the name of data that a new version left when it went again.
const WENT_BACK: &str = "-went-back";
/// A copy that is not whole yet.
const COPYING: &str = "/var/lib/azlin-root/mail/copying";
const WORKER: &str = "azlin-mail-upgrade.service";
const WORKER_UNIT: &str = "/etc/systemd/system/azlin-mail-upgrade.service";
/// Settings of the mail server's service for the test. It is in memory and gone after a new start of the machine.
const FOR_THE_TEST: &str = "/run/systemd/system/stalwart.service.d/azlin-upgrade.conf";
const FILE_MOST: u64 = 256 << 10;
/// What stays free beside the data and their copy.
const SPARE: u64 = 256 << 20;
/// A large mailbox server takes hours.
const TO_COPY: Duration = Duration::from_secs(6 * 60 * 60);
/// How often the new version is waited for, a minute each time. It changes all data at its first start.
const PATIENCE: u32 = 10;
/// So often it may end by itself and be started again by systemd before it is given up. A version that only needs long for the data does not end.
const FALLS: u32 = 5;
/// How often it is compared, once a second. It opens its ports one after the other.
const LOOKS: u32 = 30;

/// How the mail server was before.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Was {
    ports: BTreeSet<u16>,
    domains: Vec<Domain>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    from: Version,
    to: Version,
    /// Seconds since 1970. It stands in the names of the folders, so that no upgrade meets the ones of another.
    began: u64,
    was: Was,
    stage: Stage,
    /// Why the last try of this stage did not work.
    trouble: BTreeSet<Trouble>,
}

/// What is behind the upgrade. The next step can be done again when the server went off in its middle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Stage {
    Begun,
    Copied,
    /// From here on the new version may have changed the data.
    Started,
    /// From here on it may have mail of its own.
    Good,
    GoesBack { why: BTreeSet<Trouble>, data: Changed },
}

/// Whether the new version may have changed the data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Changed {
    No,
    Maybe,
}

/// The copy of the mail of `of`, which was taken away, before `to` is set up on it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Before {
    of: Version,
    to: Version,
    /// As in [`Plan`].
    began: u64,
    goes: Goes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Goes {
    On,
    /// It did not work. This stays to be shown until the next set-up.
    Wrong,
}

/// How a run of the service ended.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Went {
    /// No upgrade is left to work on.
    Ended,
    /// systemd starts the service again after a minute.
    Again,
}

fn content(text: String, mode: u32) -> Content {
    Content { bytes: Zeroizing::new(text.into_bytes()), mode }
}

fn stored<T: DeserializeOwned>(place: &Place, path: &str) -> Read<T> {
    place.read(Path::new(path), FILE_MOST).and_then(|content| match serde_json::from_slice(&content.bytes) {
        Ok(stored) => Read::Known(stored),
        Err(_) => Read::NotKnown(azlin_known::Why::Unreadable),
    })
}

fn store(place: &Place, path: &str, what: &impl Serialize) -> Result<(), Trouble> {
    let text = serde_json::to_string(what).map_err(|_| Trouble::NotWritten)?;
    place.put(Path::new(path), &content(text, 0o600)).map_err(|_| Trouble::NotWritten)
}

/// Whether an upgrade works. When the new version is worse, everything that was made in the mail server meanwhile goes again with it. A copy of older mail
/// counts too: nothing may change that mail now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Works {
    No,
    Yes,
    NotKnown,
}

pub fn works(place: &Place) -> Works {
    match (stored::<Plan>(place, PLAN), older_mail(place)) {
        (Read::NotKnown(_), _) | (_, OlderMail::NotKnown) => Works::NotKnown,
        (Read::Known(_), _) | (_, OlderMail::Copies { .. }) => Works::Yes,
        (Read::NotThere, OlderMail::None | OlderMail::NotCopied { .. }) => Works::No,
    }
}

/// How the copy of older mail is.
pub(super) fn older_mail(place: &Place) -> OlderMail {
    match stored::<Before>(place, BEFORE) {
        Read::Known(Before { of, to, goes: Goes::On, .. }) => OlderMail::Copies { of, to },
        Read::Known(Before { of, goes: Goes::Wrong, .. }) => OlderMail::NotCopied { of },
        Read::NotThere => OlderMail::None,
        Read::NotKnown(_) => OlderMail::NotKnown,
    }
}

/// Refuses while an upgrade works.
pub fn may_change(place: &Place) -> Result<(), ProgramNo> {
    match works(place) {
        Works::No => Ok(()),
        Works::Yes => Err(ProgramNo::Upgrading),
        Works::NotKnown => Err(ProgramNo::UpgradeNotKnown),
    }
}

/// How far the upgrade is, or what became of the last one.
pub(super) fn stands(place: &Place) -> Upgrade {
    match stored::<Plan>(place, PLAN) {
        Read::Known(Plan { from, to, stage, trouble, .. }) => {
            let step = match stage {
                Stage::Begun => Step::Copies,
                Stage::Copied | Stage::Started => Step::Tests,
                Stage::Good => Step::Opens,
                Stage::GoesBack { .. } => Step::GoesBack,
            };
            Upgrade::Works { from, to, step, trouble }
        }
        Read::NotThere => match stored(place, ENDED) {
            Read::Known(ended) => ended,
            Read::NotThere => Upgrade::None,
            Read::NotKnown(_) => Upgrade::NotKnown,
        },
        Read::NotKnown(_) => Upgrade::NotKnown,
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what is left of the ones before

/// Whether this is a name of [`Plan::copy`], [`Plan::left`] or [`COPYING`]: `1.3.0-1790000000`, `1.4.0-1790000000-went-back`, `copying`.
fn is_old(name: &str) -> bool {
    let folder = name.strip_suffix(WENT_BACK).unwrap_or(name);
    let of_a_version = |(version, began): (&str, &str)| Version::try_from(version).is_ok() && !began.is_empty() && began.bytes().all(|byte| byte.is_ascii_digit());
    Path::new(COPYING).file_name().is_some_and(|copying| copying == name) || folder.split_once('-').is_some_and(of_a_version)
}

/// The folders with data that no mail server uses. They are that only while no upgrade works.
fn old_folders(place: &Place) -> Result<Vec<String>, No> {
    may_change(place).map_err(No::Program)?;
    let failed = |_: io::Error| No::NotWritten;
    let entries = match fs::read_dir(place.at(Path::new(FOLDER))) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(failed(error)),
    };
    let mut folders = Vec::new();
    for entry in entries {
        let entry = entry.map_err(failed)?;
        // the type of the entry itself: what a link names is none of ours
        if let (Some(name), true) = (entry.file_name().to_str(), entry.file_type().map_err(failed)?.is_dir()) {
            if is_old(name) {
                folders.push(format!("{FOLDER}/{name}"));
            }
        }
    }
    Ok(folders)
}

/// How much [`delete_old_data`] would delete.
pub(super) fn old_data(system: &dyn System, place: &Place) -> Seen<u64> {
    let Ok(folders) = old_folders(place) else { return Seen::NotKnown };
    folders.iter().try_fold(0_u64, |sum, folder| sum.checked_add(size(system, folder)?)).map_or(Seen::NotKnown, Seen::Known)
}

/// Deletes the data that upgrades left behind. An upgrade that works needs its copy for the way back, so then nothing is deleted.
pub(super) fn delete_old_data(place: &Place) -> Result<(), No> {
    for folder in old_folders(place)? {
        // the mail server's account owns what is in there. This does not follow a link, and only root comes into the folder above
        fs::remove_dir_all(place.at(Path::new(&folder))).map_err(|_| No::NotWritten)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------
// the order

/// Whether the data can change places with a copy of them: they are a folder on the same disk as [`FOLDER`], and so is the one inside it.
fn can_change_places(place: &Place) -> bool {
    let disk_of = |path: &str| match fs::symlink_metadata(place.at(Path::new(path))) {
        Ok(about) if about.is_dir() => Some(about.dev()),
        Ok(_) | Err(_) => None,
    };
    let inside = format!("{}/data", files::DATA);
    let ours = disk_of(FOLDER);
    ours.is_some() && [files::DATA, inside.as_str()].iter().all(|path| disk_of(path) == ours)
}

/// The bytes that a folder takes.
fn size(system: &dyn System, folder: &str) -> Option<u64> {
    match system.run("du", &["-s", "-k", "--", folder], "", TO_START) {
        Answered::Well(printed) => printed.split_whitespace().next()?.parse::<u64>().ok()?.checked_mul(1024),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => None,
    }
}

/// The file of the service that does the work. It comes back after each start of the server, and a minute after an error, until there is nothing left to do.
fn worker() -> String {
    format!(
        "[Unit]\nDescription=Upgrade of the mail server (azlin-root)\nAfter=network.target azlin-root-firewall.service\nStartLimitIntervalSec=0\n\n\
        [Service]\nType=oneshot\nExecStart={} {WORD}\nRestart=on-failure\nRestartSec=60\nNoNewPrivileges=yes\nProtectHome=yes\nPrivateTmp=yes\n\n\
        [Install]\nWantedBy=multi-user.target\n",
        program_path(Order::NAME)
    )
}

/// Everything that can refuse, and how the mail server is now.
fn ready(here: Here<'_>, to: Version) -> Result<(Version, Was), No> {
    let Here { server, system, place, .. } = here;
    let from = match files::program(place) {
        Program::Is(from) if from < to => from,
        Program::Is(_) => return Err(No::Program(ProgramNo::NotNewer)),
        Program::None => return Err(No::NotThere),
        Program::Other | Program::NotKnown => return Err(No::Program(ProgramNo::OtherService)),
    };
    match place.open(&files::program_of(to)) {
        Read::Known(_) => {}
        Read::NotThere | Read::NotKnown(_) => return Err(No::Program(ProgramNo::NotBrought)),
    }
    match firewall::stands(system, place) {
        Firewall::On { .. } | Firewall::Differs { .. } => {}
        Firewall::None | Firewall::Off { .. } | Firewall::NotKnown => return Err(No::Program(ProgramNo::NotLockedDown)),
    }
    may_copy(system, place)?;
    let domains = settings::read(server, place)?.domains();
    match its_ports(here) {
        Seen::Known(ports) => Ok((from, Was { ports, domains })),
        Seen::NotKnown => Err(No::Program(ProgramNo::PortsNotKnown)),
    }
}

/// Whether there is room for a copy of the data that can take their place.
fn may_copy(system: &dyn System, place: &Place) -> Result<(), No> {
    place.make_folder(Path::new(FOLDER), 0o700).map_err(|_| No::NotWritten)?;
    if !can_change_places(place) {
        return Err(No::Program(ProgramNo::DataElsewhere));
    }
    match (size(system, files::DATA), disk(system)) {
        // the copy, and the new version may need as much again while it changes the data
        (Some(size), Some((free, _))) if free >= size.saturating_mul(2).saturating_add(SPARE) => Ok(()),
        (Some(_), Some(_)) => Err(No::Program(ProgramNo::NoRoom)),
        (None, _) | (_, None) => Err(No::Program(ProgramNo::RoomNotKnown)),
    }
}

/// Seconds since 1970.
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// What has to be done about older mail before a mail server is set up on it.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum First {
    /// The version never started, so there is no mail.
    Nothing,
    /// The service copies it from now on.
    CopyBegun,
}

/// Has the mail of the version `of` copied, which was taken away, before `to` is set up on it. The copy has the name that an upgrade gives, so it is shown
/// as old data and [`delete_old_data`] deletes it.
///
/// There is no way back by itself as after [`begin`]: no mail server runs here that the new one could be compared with.
pub(super) fn copy_before(here: Here<'_>, of: Version, to: Version) -> Result<First, No> {
    let Here { system, place, .. } = here;
    match is_there(place, &Path::new(files::DATA).join("data")) {
        Ok(true) => {}
        Ok(false) => return Ok(First::Nothing),
        Err(_) => return Err(No::Program(ProgramNo::DataNotKnown)),
    }
    may_copy(system, place)?;
    give(here, BEFORE, &Before { of, to, began: now(), goes: Goes::On })?;
    Ok(First::CopyBegun)
}

/// A mail server is set up now, so what became of a copy before does not matter any more. While one is made, no order comes here.
pub(super) fn forget_copy(place: &Place) -> Result<(), No> {
    place.remove(Path::new(BEFORE)).map_err(|_| No::NotWritten)
}

/// Looks whether the upgrade can be done, and starts the service that does it.
pub(super) fn begin(here: Here<'_>, to: Version) -> Result<(), No> {
    let (from, was) = ready(here, to)?;
    give(here, PLAN, &Plan { from, to, began: now(), was, stage: Stage::Begun, trouble: BTreeSet::new() })
}

/// Starts the service with this work, which it finds in the file `path`.
fn give(here: Here<'_>, path: &str, work: &impl Serialize) -> Result<(), No> {
    let Here { system, place, .. } = here;
    let started = || -> Result<(), ProgramNo> {
        place.put(Path::new(WORKER_UNIT), &content(worker(), 0o644)).map_err(|_| ProgramNo::NotWritten)?;
        store(place, path, work).map_err(|_| ProgramNo::NotWritten)?;
        for words in [&["daemon-reload"][..], &["enable", "--quiet", WORKER]] {
            told(system, words)?;
        }
        match system.ask("systemctl", &["start", "--no-block", WORKER]) {
            // Without an answer it may work already, so the file has to stay: it keeps every other change away from the mail server. When it does not work
            // yet, it begins with the next start of the machine, and the app shows that nothing is done so far.
            Answered::Well(_) | Answered::NoAnswer => Ok(()),
            Answered::Badly | Answered::NotThere => Err(ProgramNo::NotAtStart),
        }
    };
    started().map_err(|no| {
        // Nothing has touched the mail server yet, and without the file the service has nothing to do. When the file stays, the app sees that it is there,
        // and the service takes it up when it starts.
        // drop: the first error counts
        let _ = place.remove(Path::new(path));
        No::Program(no)
    })
}

// ---------------------------------------------------------------------------------------------------------------
// the service

/// The `main` of the service.
#[must_use]
pub fn main() -> ExitCode {
    if kernel::user() != 0 {
        eprintln!("this part of the program runs as root");
        return ExitCode::from(2);
    }
    let ready = kernel::harden().and_then(|()| std::env::set_current_dir("/")).and_then(|()| kernel::keep_only(&[Right::Files, Right::Network]));
    if ready.is_err() {
        return ExitCode::FAILURE;
    }
    let (root, place) = (Root::here(), Place::machine());
    match work(Here { server: &*root.mail, system: &*root.system, place: &place, proc: &root.proc }) {
        Went::Ended => ExitCode::SUCCESS,
        Went::Again => ExitCode::FAILURE,
    }
}

/// Where a copy of the data of this version is, for example `1.3.0-1790000000`.
fn copy_of(version: Version, began: u64) -> PathBuf {
    Path::new(FOLDER).join(format!("{version}-{began}"))
}

impl Plan {
    fn copy(&self) -> PathBuf {
        copy_of(self.from, self.began)
    }

    /// Where the data of a new version go that was worse.
    fn left(&self) -> PathBuf {
        Path::new(FOLDER).join(format!("{}-{}{WENT_BACK}", self.to, self.began))
    }
}

/// Does what is left of the copy or of the upgrade. There is never both: an order that begins one of them is refused while the other one works.
pub(super) fn work(here: Here<'_>) -> Went {
    let place = here.place;
    match (stored::<Before>(place, BEFORE), stored::<Plan>(place, PLAN)) {
        // systemd shows the service as failed, and the app shows that nobody knows
        (Read::NotKnown(_), _) | (_, Read::NotKnown(_)) => Went::Again,
        (Read::Known(before), _) if before.goes == Goes::On => copies(here, before),
        (Read::Known(_) | Read::NotThere, Read::Known(plan)) => upgrades(here, plan),
        (Read::Known(_) | Read::NotThere, Read::NotThere) => rest(here),
    }
}

/// Makes the copy of older mail.
fn copies(here: Here<'_>, before: Before) -> Went {
    let Here { system, place, .. } = here;
    let whole = copy_of(before.of, before.began);
    let copied = match is_there(place, &whole) {
        // the server went off right after it, and no mail server was set up since then
        Ok(true) => Ok(()),
        Ok(false) => copy_to(system, place, &whole),
        Err(_) => Err(Trouble::NoCopy),
    };
    let noted = match copied {
        // From here on the new version may start on this mail, and the older one may not. `began` stands in the name of the copy, so when the server goes
        // off between these two, both are done again.
        Ok(()) => data::are_of(place, before.to).and_then(|()| place.remove(Path::new(BEFORE))).is_ok(),
        Err(_) => store(place, BEFORE, &Before { goes: Goes::Wrong, ..before }).is_ok(),
    };
    if noted { rest(here) } else { Went::Again }
}

fn upgrades(here: Here<'_>, mut plan: Plan) -> Went {
    let place = here.place;
    loop {
        let back = |trouble, data| Stage::GoesBack { why: BTreeSet::from([trouble]), data };
        let again = |mut plan: Plan, trouble| {
            plan.trouble = BTreeSet::from([trouble]);
            // drop: the step is tried again with the plan that is there, and only the reason is missing in it
            let _ = store(place, PLAN, &plan);
            Went::Again
        };
        plan.stage = match plan.stage.clone() {
            Stage::Begun => copy(here, &plan).map_or_else(|trouble| back(trouble, Changed::No), |()| Stage::Copied),
            Stage::Copied => new_version(here, &plan).map_or_else(|trouble| back(trouble, Changed::No), |()| Stage::Started),
            Stage::Started => {
                let why = test(here, &plan);
                if why.is_empty() { Stage::Good } else { Stage::GoesBack { why, data: Changed::Maybe } }
            }
            Stage::Good => match open(here, plan.to) {
                Ok(()) => return end(here, plan.clone(), Upgrade::Done { from: plan.from, to: plan.to, copy: shown(&plan.copy()) }),
                Err(trouble) => return again(plan, trouble),
            },
            Stage::GoesBack { why, data } => match go_back(here, &plan, data) {
                Ok(now) => {
                    let data = match data {
                        Changed::No => Data::Untouched,
                        Changed::Maybe => Data::FromTheCopy { new: shown(&plan.left()) },
                    };
                    return end(here, plan.clone(), Upgrade::WentBack { from: plan.from, to: plan.to, why, now, data });
                }
                Err(trouble) => return again(plan, trouble),
            },
        };
        plan.trouble.clear();
        // The next step begins only when the file says so. Until then the last one can be done again.
        if store(place, PLAN, &plan).is_err() {
            return Went::Again;
        }
    }
}

fn shown(path: &Path) -> azlin_orders::Shown {
    path.display().to_string().into()
}

/// Writes down what became of the upgrade, and lets orders change the mail server again.
fn end(here: Here<'_>, mut plan: Plan, ended: Upgrade) -> Went {
    let place = here.place;
    let written = store(place, ENDED, &ended).and_then(|()| place.remove(Path::new(PLAN)).map_err(|_| Trouble::NotWritten));
    match written {
        Ok(()) => rest(here),
        Err(trouble) => {
            plan.trouble = BTreeSet::from([trouble]);
            // drop: the disk refuses, and the last step is tried again
            let _ = store(place, PLAN, &plan);
            Went::Again
        }
    }
}

/// Takes the service away that did the work.
fn rest(here: Here<'_>) -> Went {
    let gone = told(here.system, &["disable", "--quiet", WORKER]).is_ok() && here.place.remove(Path::new(WORKER_UNIT)).is_ok();
    if gone { Went::Ended } else { Went::Again }
}

/// The mail server is off and does not start by itself.
fn off(system: &dyn System) -> Result<(), Trouble> {
    told(system, &["disable", "--quiet", SERVICE]).map_err(|_| Trouble::NotAtStart)?;
    match system.run("systemctl", &["stop", SERVICE], "", TO_START) {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(Trouble::DoesNotStop),
    }
}

fn is_there(place: &Place, path: &Path) -> Result<bool, io::Error> {
    match fs::symlink_metadata(place.at(path)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Copies the data while nobody changes them.
fn copy(here: Here<'_>, plan: &Plan) -> Result<(), Trouble> {
    let Here { system, place, .. } = here;
    off(system)?;
    let whole = plan.copy();
    if is_there(place, &whole).map_err(|_| Trouble::NoCopy)? {
        // the server went off right after it. The mail server was off since then, so the data are still the same
        return Ok(());
    }
    copy_to(system, place, &whole)
}

/// Takes the beginning of a copy away, from a try that did not come to its end.
fn no_half_copy(place: &Place) -> Result<(), Trouble> {
    match fs::remove_dir_all(place.at(Path::new(COPYING))) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(Trouble::NoCopy),
    }
}

/// Copies the data into the folder `whole`, which is there only when the copy is.
fn copy_to(system: &dyn System, place: &Place, whole: &Path) -> Result<(), Trouble> {
    no_half_copy(place)?;
    let copied = whole_copy(system, place, whole);
    if copied.is_err() {
        // The disk may be full by now, and the mail server that runs on needs the room.
        // drop: the copy did not work, and that is said. What stays here is counted as old data, and the next copy takes it away
        let _ = no_half_copy(place);
    }
    copied
}

fn whole_copy(system: &dyn System, place: &Place, whole: &Path) -> Result<(), Trouble> {
    // with the owner, the rights and the times of every file. A link is copied as a link, so what the mail server's account can put into its folder does
    // not lead this copy elsewhere
    for (program, words) in [("cp", &["--archive", "--reflink=auto", "--no-target-directory", "--", files::DATA, COPYING][..]), ("sync", &["--file-system", "--", COPYING][..])] {
        match system.run(program, words, "", TO_COPY) {
            Answered::Well(_) => {}
            Answered::Badly | Answered::NotThere | Answered::NoAnswer => return Err(Trouble::NoCopy),
        }
    }
    place.rename(Path::new(COPYING), whole).map_err(|_| Trouble::NoCopy)
}

/// The words for `nft` about the rule that keeps others away. They take it away, also when it is not there.
const OPEN: &str = "table inet azlin_mail_test\ndelete table inet azlin_mail_test\n";

/// Nobody comes in at the ports of the mail server, and it calls nobody: a letter that waits would be sent twice when the old version comes back.
fn keep_away(system: &dyn System, place: &Place) -> Result<(), Trouble> {
    let Read::Known(Account { user, .. }) = account(place, MAIL_USER) else { return Err(Trouble::Firewall) };
    let ports = PORTS.map(|port| port.to_string()).join(", ");
    let rules = format!(
        "{OPEN}table inet azlin_mail_test {{\n\
        \tchain input {{\n\t\ttype filter hook input priority -6; policy accept;\n\t\tiif != \"lo\" tcp dport {{ {ports} }} drop\n\t}}\n\
        \tchain output {{\n\t\ttype filter hook output priority -6; policy accept;\n\t\toif != \"lo\" meta skuid {user} drop\n\t}}\n}}\n"
    );
    rule(system, &rules)
}

fn rule(system: &dyn System, rules: &str) -> Result<(), Trouble> {
    match system.run("nft", &["-f", "-"], rules, Duration::from_secs(60)) {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(Trouble::Firewall),
    }
}

/// Tells the service which version it starts.
fn service(here: Here<'_>, version: Version) -> Result<(), Trouble> {
    here.place.put(Path::new(files::UNIT), &content(files::unit(version), 0o644)).map_err(|_| Trouble::NotWritten)?;
    told(here.system, &["daemon-reload"]).map_err(|_| Trouble::NotAtStart)
}

/// Everything for the start of the new version, with others kept away first.
fn new_version(here: Here<'_>, plan: &Plan) -> Result<(), Trouble> {
    let Here { system, place, .. } = here;
    off(system)?;
    keep_away(system, place)?;
    let test = Path::new(FOR_THE_TEST);
    for folder in test.ancestors().skip(1).take(3).collect::<Vec<_>>().into_iter().rev() {
        // the first two belong to systemd
        place.find_or_make_folder(folder, 0o755).map_err(|_| Trouble::NotWritten)?;
    }
    // A role that is there keeps the rights that it had in the old version. With this, it gets the ones that are new, except those that somebody took away
    // from it. The mail server looks at this at its start.
    place.put(test, &content("[Service]\nEnvironment=STALWART_UPDATE_ROLE_PERMISSIONS=true\n".to_string(), 0o644)).map_err(|_| Trouble::NotWritten)?;
    // from the first start on, the data are the ones of the new version
    data::are_of(place, plan.to).map_err(|_| Trouble::NotWritten)?;
    service(here, plan.to)
}

fn start(system: &dyn System) -> Result<(), Trouble> {
    match system.run("systemctl", &["start", SERVICE], "", TO_START) {
        Answered::Well(_) => Ok(()),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Err(Trouble::DoesNotStart),
    }
}

/// Starts the new version and says what is worse than before.
fn test(here: Here<'_>, plan: &Plan) -> BTreeSet<Trouble> {
    // again, because the server may have started anew since then: the rule and the settings for the test are in memory
    match new_version(here, plan).and_then(|()| start(here.system)) {
        Ok(()) => worse(here, &plan.was, PATIENCE),
        Err(trouble) => BTreeSet::from([trouble]),
    }
}

/// How often systemd started the mail server again because it had ended by itself.
fn falls(system: &dyn System) -> Seen<u32> {
    match system.run("systemctl", &["show", "--property=NRestarts", SERVICE], "", TO_START) {
        Answered::Well(printed) => printed.trim().strip_prefix("NRestarts=").and_then(|count| count.parse().ok()).map_or(Seen::NotKnown, Seen::Known),
        Answered::Badly | Answered::NotThere | Answered::NoAnswer => Seen::NotKnown,
    }
}

/// Waits some minutes until the version that runs answers.
fn comes_up(here: Here<'_>, minutes: u32) -> Result<(), Trouble> {
    let Here { server, system, place, .. } = here;
    for _ in 0..minutes {
        if until_it_answers(server, place).is_ok() {
            return Ok(());
        }
        match falls(system) {
            // nobody gets mail while it is waited for
            Seen::Known(count) if count >= FALLS => return Err(Trouble::DoesNotStart),
            Seen::Known(_) | Seen::NotKnown => {}
        }
    }
    Err(Trouble::DoesNotAnswer)
}

/// What is worse than before with the version that runs.
fn worse(here: Here<'_>, was: &Was, minutes: u32) -> BTreeSet<Trouble> {
    if let Err(trouble) = comes_up(here, minutes) {
        return BTreeSet::from([trouble]);
    }
    let server = here.server;
    let mut worse = BTreeSet::new();
    for look in 0..LOOKS {
        if look > 0 {
            server.wait();
        }
        worse = compared(here, was);
        if worse.is_empty() {
            break;
        }
    }
    worse
}

fn compared(here: Here<'_>, was: &Was) -> BTreeSet<Trouble> {
    let mut worse = BTreeSet::new();
    match its_ports(here) {
        Seen::Known(ports) => worse.extend(was.ports.difference(&ports).map(|port| Trouble::PortClosed(*port))),
        Seen::NotKnown => {
            worse.insert(Trouble::PortsNotKnown);
        }
    }
    let Ok(settings) = settings::read(here.server, here.place) else {
        worse.insert(Trouble::DoesNotAnswer);
        return worse;
    };
    let domains = settings.domains();
    for before in &was.domains {
        match domains.iter().find(|domain| domain.name == before.name) {
            None => {
                worse.insert(Trouble::DomainGone(before.name.clone()));
            }
            // the DNS has the old keys, so mail that is signed with others is refused elsewhere
            Some(domain) => worse.extend(before.keys.iter().filter(|key| !domain.keys.contains(key)).map(|key| Trouble::KeyGone(key.selector.clone()))),
        }
    }
    worse
}

/// The version runs as before the upgrade, and everybody reaches it.
fn open(here: Here<'_>, version: Version) -> Result<(), Trouble> {
    let Here { system, place, .. } = here;
    place.remove(Path::new(FOR_THE_TEST)).map_err(|_| Trouble::NotWritten)?;
    service(here, version)?;
    told(system, &["enable", "--quiet", SERVICE]).map_err(|_| Trouble::NotAtStart)?;
    rule(system, OPEN)?;
    // it runs already, except when the server started anew
    start(system)
}

/// The old version runs again, with the data as they were when it stopped. The answer is what is worse than before with it.
fn go_back(here: Here<'_>, plan: &Plan, data: Changed) -> Result<BTreeSet<Trouble>, Trouble> {
    let Here { system, place, .. } = here;
    off(system)?;
    match data {
        Changed::No => {}
        Changed::Maybe => put_back(place, plan).map_err(|()| Trouble::NotPutBack)?,
    }
    data::are_of(place, plan.from).map_err(|_| Trouble::NotWritten)?;
    open(here, plan.from)?;
    Ok(worse(here, &plan.was, 1))
}

/// The copy takes the place of the data. While the copy is in its folder, this is not done yet.
fn put_back(place: &Place, plan: &Plan) -> Result<(), ()> {
    let (data, copy) = (Path::new(files::DATA), plan.copy());
    match (is_there(place, &copy), is_there(place, data)) {
        (Ok(true), Ok(true)) => place.rename(data, &plan.left()).and_then(|()| place.rename(&copy, data)).map_err(|_| ()),
        (Ok(true), Ok(false)) => place.rename(&copy, data).map_err(|_| ()),
        (Ok(false), Ok(true)) => Ok(()),
        (Ok(false), Ok(false)) | (Err(_), _) | (_, Err(_)) => Err(()),
    }
}

#[cfg(test)]
#[path = "upgrade_test.rs"]
mod upgrade_test;
