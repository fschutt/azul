//! What a proxy does with signed records ([`crate::records`]).
//!
//! The proxy keeps three files in `<root>/control/`:
//!
//! * `owner.pub`: the public control key of the owner, the only key a record is taken from. It is set once (by
//!   `azproxy trust`, later by the key exchange of the install) and changed only on purpose.
//! * `seen.txt`: the highest `seq` applied for each counter (`proxy`, and `page:HOST`, `rollout:HOST` and `preview:HOST` for each site). A record whose `seq`
//!   is not above it is refused, so a record cannot be played again. A file that is damaged stops every record: it is
//!   never made new silently, because that would let old records in again.
//! * `limits.txt`: the settings of the last `proxy` record. They are read when the proxy starts, over the built-in
//!   settings and the settings file, and under the `--limit` flags of the person at the server.
//!
//! A record is valid for the setting `record-days` of the proxy (30 days unless the owner changed it) after it was issued, or
//! until the end it names itself (`until`). An older record is refused with `record-expired`, so a record that was kept
//! for a long time is not played later; the owner signs it again.
//!
//! A record is applied whole or not at all. A refused record changes nothing, takes no `seq`, and is a line in the
//! report, never a crash. The records of one bundle are taken in order and do not stop each other.

use std::{collections::BTreeMap, fs, path::PathBuf};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azul_crypto::sig::VerifyKeys;

use crate::{
    app_database::Holds,
    limits::Limits,
    plan::{Grant, Mode, Plan, Rollout},
    records::{self, Body, Entry, ForServer, NotFor, PageState, PreviewGrant, Record, Refusal, MAX_SKEW_SECONDS},
    released::Database,
    site::AppOf,
    store::{served, Store},
};

/// The first line of `control/seen.txt`.
pub const SEEN_HEADER: &str = "azproxy-seen 1";
/// The first line of `control/limits.txt`.
pub const LIMITS_HEADER: &str = "azproxy-limits 1";
/// What `apply` says when settings were written: the sentence a person reads, and the words the owner's side looks for to
/// restart the service.
pub const RESTART_HINT: &str = "sudo systemctl restart azproxy";
/// The most counters the proxy remembers: one for the proxy and up to seven for each site.
pub const MAX_SEEN: usize = 4096;
/// The most bytes of the files of this folder that are read.
const MAX_FILE_BYTES: u64 = 256 * 1024;

pub(crate) fn dir(store: &Store) -> PathBuf {
    store.base_root().join("control")
}

fn owner_file(store: &Store) -> PathBuf {
    dir(store).join("owner.pub")
}

fn seen_file(store: &Store) -> PathBuf {
    dir(store).join("seen.txt")
}

fn limits_file(store: &Store) -> PathBuf {
    dir(store).join("limits.txt")
}

/// Whether the proxy has an owner key to take records from.
#[must_use]
pub fn has_owner(store: &Store) -> bool {
    owner_file(store).is_file()
}

/// What `trust` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trusted {
    /// The key is set now.
    Set,
    /// The same key was set already.
    Unchanged,
    /// Another key was set, and it is replaced (`replace` was given).
    Replaced,
}

/// Makes `text` (the public control key of the owner) the key records are taken from.
///
/// # Errors
///
/// A usage failure (64) for text that is no such key, a refusal (2) for a proxy that trusts another key already (unless
/// `replace`), an IO failure (74).
pub fn trust(store: &Store, text: &str, replace: bool) -> Result<Trusted, Failure> {
    let new = records::public_from_text(text).map_err(|refusal| Failure::usage(format!("trust: {refusal}")))?;
    let file = owner_file(store);
    let state = match read_trusted(store)? {
        Some(old) if old.to_bytes() == new.to_bytes() => return Ok(Trusted::Unchanged),
        Some(_) if !replace => {
            return Err(Failure::new(
                exit::REFUSED,
                "owner-key-set",
                "this proxy takes records from another owner key already. To change it on purpose, run trust again with --replace",
            ))
        }
        Some(_) => Trusted::Replaced,
        None => Trusted::Set,
    };
    perm::make_private_dir(&dir(store))?;
    if state == Trusted::Replaced {
        keep_former(store)?;
    }
    perm::write_file(&file, records::public_text(&new).as_bytes(), 0o600, true)?;
    Ok(state)
}

/// The folder of the owner keys that were replaced.
fn former_dir(store: &Store) -> PathBuf {
    dir(store).join("former")
}

/// The most replaced owner keys that are remembered.
const MOST_FORMER: usize = 8;

/// Remembers the owner key of now before another one takes its place: what the server holds from that owner (the access settings of a site)
/// can still be checked. Nothing new is taken from it.
fn keep_former(store: &Store) -> Result<(), Failure> {
    let Some(old) = read_trusted(store)? else { return Ok(()) };
    let text = records::public_text(&old);
    perm::make_private_dir(&former_dir(store))?;
    let name = azlin_sdt::text::hex(&azul_crypto::hash::blake3_256(text.as_bytes())[..8]);
    perm::write_file(&former_dir(store).join(format!("{name}.pub")), text.as_bytes(), 0o600, true)
}

/// The owner keys that were replaced on purpose, for checking what the server took from them.
pub(crate) fn former_owners(store: &Store) -> Vec<VerifyKeys> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(former_dir(store)).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|kind| kind == "pub")).collect();
    files.sort();
    files.iter().take(MOST_FORMER).filter_map(|path| perm::read_capped(path, MAX_FILE_BYTES).ok()).filter_map(|bytes| String::from_utf8(bytes).ok()).filter_map(|text| records::public_from_text(&text).ok()).collect()
}

pub(crate) fn read_trusted(store: &Store) -> Result<Option<VerifyKeys>, Failure> {
    let file = owner_file(store);
    if !file.is_file() {
        return Ok(None);
    }
    let bytes = perm::read_capped(&file, MAX_FILE_BYTES)?;
    let text = String::from_utf8(bytes).map_err(|_| Failure::config("owner-key-damaged", format!("{} is not text", file.display())))?;
    records::public_from_text(&text).map(Some).map_err(|refusal| Failure::config("owner-key-damaged", format!("{}: {refusal}", file.display())))
}

/// The counters of the records that were applied, and the highest `seq` of each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    counters: BTreeMap<String, u64>,
}

impl Seen {
    /// The highest `seq` applied for `counter`, or 0.
    #[must_use]
    pub fn get(&self, counter: &str) -> u64 {
        self.counters.get(counter).copied().unwrap_or(0)
    }

    /// Notes that `seq` was applied for `counter`.
    pub fn set(&mut self, counter: &str, seq: u64) {
        self.counters.insert(counter.to_string(), seq);
    }

    /// Every counter of `other` that is higher than the one here.
    pub fn raise(&mut self, other: &Seen) {
        for (counter, seq) in &other.counters {
            if *seq > self.get(counter) {
                self.set(counter, *seq);
            }
        }
    }

    /// Reads the file of the proxy. No file is no counter yet.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file that is damaged: it is not read as empty.
    pub fn load(store: &Store) -> Result<Seen, Failure> {
        Seen::load_file(&seen_file(store))
    }

    /// Writes the file of the proxy.
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save(&self, store: &Store) -> Result<(), Failure> {
        perm::make_private_dir(&dir(store))?;
        self.save_file(&seen_file(store))
    }

    /// Reads a file of counters at `file` (the owner keeps one for the counters it has issued).
    ///
    /// # Errors
    ///
    /// As [`Seen::load`].
    pub fn load_file(file: &std::path::Path) -> Result<Seen, Failure> {
        if !file.is_file() {
            return Ok(Seen::default());
        }
        let bytes = perm::read_capped(file, MAX_FILE_BYTES)?;
        let damaged = |why: String| Failure::config("seen-damaged", format!("{} is damaged ({why}). Records are refused until you look at it: it holds what was applied, and a new empty file would take old records again", file.display()));
        let text = String::from_utf8(bytes).map_err(|_| damaged("not text".to_string()))?;
        let mut lines = text.lines();
        if lines.next() != Some(SEEN_HEADER) {
            return Err(damaged(format!("the first line is not {SEEN_HEADER:?}")));
        }
        let mut seen = Seen::default();
        for line in lines {
            let (counter, number) = line.rsplit_once(' ').ok_or_else(|| damaged(format!("the line {line:?} is not \"COUNTER NUMBER\"")))?;
            let number: u64 = number.parse().map_err(|_| damaged(format!("{number:?} is no number")))?;
            if seen.counters.len() >= MAX_SEEN || seen.counters.insert(counter.to_string(), number).is_some() {
                return Err(damaged(format!("the counter {counter:?} is there twice, or there are too many")));
            }
        }
        Ok(seen)
    }

    /// Writes the counters to `file` (its folder must be there).
    ///
    /// # Errors
    ///
    /// An IO failure (74).
    pub fn save_file(&self, file: &std::path::Path) -> Result<(), Failure> {
        let mut text = format!("{SEEN_HEADER}\n");
        for (counter, number) in &self.counters {
            text.push_str(&format!("{counter} {number}\n"));
        }
        perm::write_file(file, text.as_bytes(), 0o600, true)
    }
}

/// What a bundle did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// One line for each record, in order.
    pub lines: Vec<String>,
    /// The records that were applied.
    pub applied: usize,
    /// The records that were refused, the `replayed` ones included.
    pub refused: usize,
    /// Of the refused records, the ones whose counter is not above the one applied: the same record again, or an older one.
    /// A bundle that is made again with the records of before holds such records, and they are not an error.
    pub replayed: usize,
    /// Of the refused records, the ones that are for a site this proxy does not have yet. They wait: a bundle that is read
    /// again later (the link is looked at again) applies them when the site is there.
    pub waiting: usize,
    /// The settings changed: they are read when the proxy starts again.
    pub restart: bool,
}

/// The text of a bundle file, capped at the size of a bundle (a bundle that is longer is refused by [`apply`] with its own sentence).
///
/// # Errors
///
/// An IO failure (74), a config failure (78) for a file that is not text.
pub fn read_bundle(path: &std::path::Path) -> Result<String, Failure> {
    let bytes = perm::read_capped(path, records::MAX_BUNDLE_BYTES as u64 + 1)?;
    String::from_utf8(bytes).map_err(|_| Failure::config("bundle-not-text", format!("{} is not text", path.display())))
}

/// Checks and applies the records of a bundle, with the days of validity that the settings of the proxy name (the file
/// `limits.txt` of the last `proxy` record, or 30 days when the proxy has none).
///
/// # Errors
///
/// A config failure (78) for a `limits.txt` that is damaged: the days of validity are the owner's setting, and a file that cannot be read
/// is not a reason to take records of the last 30 days; otherwise as [`apply_with`].
pub fn apply(store: &Store, bundle: &str, now: u64) -> Result<Report, Failure> {
    let mut limits = Limits::default();
    load_limits(store, &mut limits)?;
    apply_with(store, bundle, now, limits.record_days)
}

/// Checks and applies the records of a bundle. A record with no end of its own is valid for `record_days` days after it was
/// issued.
///
/// # Errors
///
/// A refusal (2) for a proxy that trusts no owner key yet, or a bundle that is none; a config failure (78) for a
/// damaged `seen.txt` or key file; an IO failure (74). A record that is refused is not an error: it is a line of the
/// report.
///
/// The counters are read, changed and written under a lock on `control/seen.lock`: the proxy that serves applies the records of its link
/// while `azproxy apply` runs by hand, and without the lock one of them could write back the counters it read before the other
/// wrote, so that a record that was applied is accepted again.
pub fn apply_with(store: &Store, bundle: &str, now: u64, record_days: u64) -> Result<Report, Failure> {
    let owner = read_trusted(store)?.ok_or_else(|| Failure::new(exit::REFUSED, "no-owner-control-key", "this proxy trusts no owner key yet: run azproxy trust with the public control key of the owner"))?;
    let proxy = crate::serverlist::here(store)?;
    let entries = records::parse_bundle(bundle).map_err(|refusal| Failure::new(exit::REFUSED, refusal.code, refusal.text))?;
    perm::make_private_dir(&dir(store))?;
    let _counters = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&seen_file(store))).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    let mut seen = Seen::load(store)?;
    let mut report = Report::default();
    for entry in &entries {
        match one(store, &owner, &proxy, &seen, now, record_days, entry) {
            Ok((record, said, restart)) => {
                seen.set(&record.counter(), record.seq);
                seen.save(store)?;
                report.applied += 1;
                report.restart |= restart;
                report.lines.push(format!("applied {} seq {}: {said}", record.kind(), record.seq));
                if let Err(failure) = crate::changes::note_record(store, now, &owner, &record) {
                    report.lines.push(format!("the record {} is applied and not in the log of changes: {}", record.seq, failure.message));
                }
            }
            Err(refusal) => {
                report.refused += 1;
                report.replayed += usize::from(refusal.code == "record-replayed");
                report.waiting += usize::from(refusal.code == "record-wait");
                report.lines.push(format!("refused: {refusal}"));
            }
        }
    }
    Ok(report)
}

/// The fingerprint of the proxy of `store`: what a record for it names.
///
/// # Errors
///
/// A failure when the proxy has no key yet or the key file is damaged.
pub fn proxy_fingerprint(store: &Store) -> Result<String, Failure> {
    Ok(records::fingerprint(&store.bridge_public()?))
}

/// One record: its checks, and what it does. Nothing is changed unless every check passes.
fn one(store: &Store, owner: &VerifyKeys, proxy: &ForServer, seen: &Seen, now: u64, record_days: u64, entry: &Entry) -> Result<(Record, String, bool), Refusal> {
    let record = records::open(owner, now, entry)?;
    match records::not_for(std::slice::from_ref(&record.proxy), proxy) {
        None => {}
        Some(NotFor::OtherServers) => return Err(Refusal::new("record-proxy", "this record is made for another proxy")),
        Some(NotFor::OtherNetwork) => return Err(Refusal::new("record-network", "this record is made for this proxy in another network than it is in now: give the order again")),
    }
    if record.issued > now.saturating_add(MAX_SKEW_SECONDS) {
        return Err(Refusal::new("record-future", format!("this record is dated {} seconds ahead of the clock of this proxy (the most is {MAX_SKEW_SECONDS})", record.issued - now)));
    }
    let have = seen.get(&record.counter());
    if record.seq <= have {
        return Err(Refusal::new("record-replayed", format!("seq {} is not above {have}, which was applied already", record.seq)));
    }
    check_valid(&record, now, record_days)?;
    let apply_failed = |failure: Failure| Refusal::new("record-apply", failure.message);
    let (said, restart) = match &record.body {
        Body::Page { host, state: PageState::Removed } => (remove_site(store, host, now, record.issued).map_err(apply_failed)?, false),
        Body::Page { host, state: PageState::Live } => (set_mode(store, host, Mode::Auto)?, false),
        Body::Page { host, state: PageState::Staged } => (set_mode(store, host, Mode::Staged)?, false),
        Body::Proxy { limits } => (write_limits(store, limits).map_err(apply_failed)?, true),
        Body::Rollout { host, new, old, percent } => (set_rollout(store, host, &Rollout { new: *new, old: *old, percent: *percent, issued: record.issued })?, false),
        Body::Preview { host, grants } => (set_grants(store, host, grants, now)?, false),
        Body::Pin { host, pinned } => (set_pin(store, host, *pinned, now)?, false),
        Body::Client { host, order } => {
            crate::webclient::switch::take(&site_of(store, host)?, *order, record.issued).map_err(apply_failed)?;
            (format!("site {host}: the browsers that keep it are told {}", order.word()), false)
        }
        Body::AskAgain { host, publisher } => (crate::approval::ask_again(store, host, publisher).map_err(apply_failed)?, false),
        Body::Setup { host, order } => (crate::firstrun::take(&site_of(store, host)?, host, order, crate::firstrun::Giver::Owner, record.issued, now).map_err(apply_failed)?, false),
        Body::Approval { host, build } => (crate::approval::set(store, host, build.as_ref(), &azlin_sdt::Limits::default()).map_err(apply_failed)?, false),
    };
    Ok((record, said, restart))
}

/// How long a record is valid: until the end it names, or `record_days` days after it was issued.
fn check_valid(record: &Record, now: u64, record_days: u64) -> Result<(), Refusal> {
    let (ends, why) = match record.until {
        Some(until) => (until, "the end the record names itself".to_string()),
        None => (record.issued.saturating_add(record_days.saturating_mul(86_400)), format!("the setting record-days={record_days} of this proxy")),
    };
    if now <= ends {
        return Ok(());
    }
    Err(Refusal::new(
        "record-expired",
        format!(
            "the record {} seq {} was issued {} ago and ran out {} ago ({why}): the owner signs it again",
            record.counter(),
            record.seq,
            span_words(now.saturating_sub(record.issued)),
            span_words(now - ends)
        ),
    ))
}

/// A span of seconds in the largest whole unit: `5 minutes`, `3 hours`, `40 days`.
fn span_words(seconds: u64) -> String {
    let (count, unit) = match seconds {
        0..=119 => (seconds, "second"),
        120..=7_199 => (seconds / 60, "minute"),
        7_200..=172_799 => (seconds / 3_600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

/// The store of the site `host`, which must be there. A record for a site that is not there yet waits: nothing is changed and no
/// counter is taken, so the same record is applied when the site has come.
fn site_of(store: &Store, host: &str) -> Result<Store, Refusal> {
    let site = store.site(host).map_err(|failure| Refusal::new("record-apply", failure.message))?;
    if site.root().is_dir() {
        return Ok(site);
    }
    Err(match served::is_former(store, host) {
        // Not one that waits: when the site comes, what this order says may not fit it any more.
        Ok(true) => Refusal::new("record-former", served::no_site(store, host).message),
        Ok(false) => Refusal::new("record-wait", format!("this proxy has no site {host} yet: follow it first (azproxy follow LINK --site {host}); a bundle of a control link is read again at the next look")),
        Err(failure) => Refusal::new("record-apply", failure.message),
    })
}

/// A failure of a change of the plan as the refusal of the record: the words `record-mode` and `site-needs-database` stay, everything else is `record-apply`.
fn refusal_of(failure: Failure) -> Refusal {
    Refusal::new(["record-mode", crate::app_database::NEEDS_ONE].into_iter().find(|code| failure.code == *code).unwrap_or("record-apply"), failure.message)
}

/// Refuses a version whose app has no database address yet ([`crate::app_database`]).
fn may_go_live(site: &Store, version: &std::path::Path) -> Result<(), Failure> {
    match crate::app_database::holds_version(site, version) {
        Ok(Holds::Nothing) => Ok(()),
        Ok(holds @ Holds::NoAddress { .. }) => Err(Failure::new(exit::REFUSED, crate::app_database::NEEDS_ONE, holds.to_string())),
        // The loop of the site loads it before anybody sees it, and says what is wrong with it.
        Err(_) => Ok(()),
    }
}

/// Ends the wait of the version that the adopter kept back for its database ([`Store::note_waits`]): the site is in the mode auto again and the
/// version is live. The number of it; `None` when none waits, when it still has to, or when a rollout says what everybody gets.
fn end_wait(site: &Store, plan: &mut Plan) -> Result<Option<u64>, Failure> {
    let Some(name) = site.waits()? else { return Ok(None) };
    let number = name.split_once('-').and_then(|(number, _)| number.parse::<u64>().ok());
    let (Some(number), None, true) = (number, &plan.rollout, site.versions().contains(&name)) else { return Ok(None) };
    let live = site.current()?.and_then(|dir| crate::site::Live::read(&dir).ok()).map_or(0, |live| live.version);
    if live.max(site.floor()?) >= number {
        // Something newer was live since.
        site.note_waits(None)?;
        return Ok(None);
    }
    if !is_approved(site, &name, number)? {
        return Ok(None);
    }
    match crate::app_database::holds_version(site, &site.versions_dir().join(&name)) {
        Ok(Holds::Nothing) => {}
        // The status of the site says what it waits for, or why it does not load.
        Ok(Holds::NoAddress { .. }) | Err(_) => return Ok(None),
    }
    site.set_current(&name)?;
    site.note_floor(number, false)?;
    plan.mode = Mode::Auto;
    site.note_waits(None)?;
    Ok(Some(number))
}

/// Whether an admin still wants the version `name`: he may have asked for approvals after it came, or approved another build.
fn is_approved(site: &Store, name: &str, number: u64) -> Result<bool, Failure> {
    let Some(host) = site.site_name() else { return Ok(true) };
    let Some(approval) = crate::approval::load(&site.proxy(), &host)? else { return Ok(true) };
    let root = name.split_once('-').and_then(|(_, root)| azlin_sdt::text::unhex::<32>(root));
    let of_its_publisher = crate::status::load_publisher(site)? == Some(approval.build.publisher);
    Ok(of_its_publisher && (root == Some(approval.build.root) || (approval.build.later && approval.version.is_some_and(|approved| approved < number))))
}

/// Lets the version go live that waited for the database that the site has now ([`end_wait`]).
///
/// # Errors
///
/// The failures of the lock and the files.
pub(crate) fn database_came(site: &Store) -> Result<Option<u64>, Failure> {
    let _lock = crate::adopt::lock_adoption(site)?;
    Plan::update(site, |plan| end_wait(site, plan))
}

/// Sets the mode of a site. The mode auto is refused while a share of the visitors gets a new version: finish that first.
fn set_mode(store: &Store, host: &str, mode: Mode) -> Result<String, Refusal> {
    let site = site_of(store, host)?;
    site.ensure().map_err(refusal_of)?;
    // `state/current` is written below. The locks are taken in this order everywhere.
    let lock = crate::adopt::lock_adoption(&site).map_err(refusal_of)?;
    let done = Plan::update(&site, |plan| {
        if mode == Mode::Auto {
            if let Some(rollout) = plan.rollout.as_ref().filter(|rollout| rollout.percent != 0 && rollout.percent != 100) {
                return Err(Failure::new(exit::REFUSED, "record-mode", format!("{}% of the visitors of {host} get a new version: finish the rollout first (azproxy deploy --percent 100 or azproxy deploy --percent 0), then set the mode auto", rollout.percent)));
            }
            // Without the rollout `state/current` alone says what is live. The server may still make the pages of the version that everybody
            // was to get, and has not written it there yet.
            let rollout = plan.rollout.take();
            // A rollout decides what everybody gets, even when that is no version at all, so a version that waits does not go live after it.
            // Without a rollout the version that waited goes live now.
            if rollout.is_none() {
                // drop: the answer of the command names what is live after it
                let _ = end_wait(&site, plan)?;
            } else {
                site.note_waits(None)?;
            }
            let named = rollout.and_then(|rollout| if rollout.percent == 100 { Some(rollout.new) } else { rollout.old });
            let dir = named.and_then(|root| site.version_dir(&root));
            if let Some(dir) = &dir {
                may_go_live(&site, dir)?;
            }
            if let Some(name) = dir.as_ref().and_then(|dir| dir.file_name()).and_then(|name| name.to_str()) {
                site.set_current(name)?;
            }
        }
        if mode == Mode::Staged {
            // The owner says himself what goes live.
            site.note_waits(None)?;
        }
        plan.mode = mode;
        Ok(())
    });
    drop(lock);
    done.map_err(refusal_of)?;
    Ok(match mode {
        Mode::Auto => format!("site {host} takes a new verified version at once (mode auto)"),
        Mode::Staged => format!("site {host} keeps a new verified version until a rollout names it (mode staged)"),
    })
}

/// Sets the share of the visitors that gets a new version. Only a site in the mode staged takes one.
fn set_rollout(store: &Store, host: &str, rollout: &Rollout) -> Result<String, Refusal> {
    let site = site_of(store, host)?;
    for dir in rollout.shown().iter().filter_map(|root| site.version_dir(root)) {
        may_go_live(&site, &dir).map_err(refusal_of)?;
    }
    let database = match site.version_dir(&rollout.new).map(|dir| crate::app_database::database_of(&site, &dir)) {
        Some(Database::OnAFile) => format!(" {}", crate::app_database::ON_A_FILE),
        Some(Database::NotOnAFile) | None => String::new(),
    };
    if let (1..=99, Some(old)) = (rollout.percent, &rollout.old) {
        // The setup of a site belongs to its live version: a share for a version that waits for it would show these visitors a closed site. Beside
        // an older version of the app the site is there already.
        let app_of = |root: &[u8; 32]| site.version_dir(root).map(|dir| AppOf::read(&dir)).transpose().map_err(refusal_of);
        let is_new = match (app_of(&rollout.new)?, app_of(old)?) {
            (Some(AppOf::WithSetup), Some(AppOf::NoApp) | None) => true,
            (Some(AppOf::WithSetup), Some(AppOf::App | AppOf::WithSetup)) | (Some(AppOf::NoApp | AppOf::App) | None, _) => false,
        };
        if is_new {
            return Err(Refusal::new("rollout-setup", format!("the new version of {host} is an app that has to be set up, and the old one is none: give it to everybody (azproxy deploy --percent 100)")));
        }
    }
    Plan::update(&site, |plan| {
        if plan.mode != Mode::Staged {
            return Err(Failure::new(exit::REFUSED, "record-mode", format!("{host} takes new versions at once (mode auto). Set the mode staged first: azproxy site mode {host} staged")));
        }
        // In here, so that no release of a network is put into the plan between the two.
        crate::released::ordered(store, host, rollout.issued)?;
        plan.rollout = Some(rollout.clone());
        Ok(())
    })
    .map_err(refusal_of)?;
    Ok(match (rollout.percent, rollout.old) {
        (100, _) => format!("site {host}: everyone gets the new version (100%){database}"),
        (percent, _) => format!("site {host}: {percent}% of the visitors get the new version{database}"),
    })
}

/// Replaces the preview grants of a site. A grant that is over already is refused: the owner's clock and this one are far apart.
fn set_grants(store: &Store, host: &str, grants: &[PreviewGrant], now: u64) -> Result<String, Refusal> {
    let site = site_of(store, host)?;
    if let Some(over) = grants.iter().find(|grant| grant.until <= now) {
        return Err(Refusal::new("record-expired", format!("a grant of this record ended {} seconds ago by the clock of this proxy", now - over.until)));
    }
    Plan::update(&site, |plan| {
        plan.grants = grants.iter().map(|grant| Grant { root: grant.root, token: grant.token, until: grant.until }).collect();
        Ok(())
    })
    .map_err(refusal_of)?;
    Ok(if grants.is_empty() { format!("site {host}: every preview grant is taken back") } else { format!("site {host}: {} preview grants", grants.len()) })
}

/// Pins or unpins a site in memory (`control/pinned.txt`), refusing if pinning would exceed `pin_budget_bytes`.
fn set_pin(store: &Store, host: &str, pinned: bool, now: u64) -> Result<String, Refusal> {
    if pinned {
        let site = site_of(store, host)?;
        let mut limits = Limits::default();
        load_limits(store, &mut limits).map_err(|failure| Refusal::new("record-apply", failure.message))?;
        // The proxy that runs knows its config file and its flags too: what it wrote a moment ago is what counts.
        if let Some(running) = crate::status::MemoryStatus::load_fresh(store, now) {
            limits.memory_mb = running.total_bytes / (1024 * 1024);
            limits.surge_headroom_mb = running.surge_headroom_bytes / (1024 * 1024);
        }
        let required = match site.current().map_err(|failure| Refusal::new("record-apply", failure.message))? {
            Some(dir) => {
                let (index_bytes, body_bytes) = crate::memory::measure_version_memory(&dir);
                index_bytes.saturating_add(body_bytes)
            }
            None => 0,
        };
        let (_, changed) = crate::memory::PinnedList::update(store, |list| {
            let other = crate::memory::other_pinned_bytes(store, list, Some(host));
            if other.saturating_add(required) > limits.pin_budget_bytes() {
                return Err(crate::memory::pin_budget_error(&limits, required, other));
            }
            list.set(host, true)
        })
        .map_err(|failure| Refusal::new(if failure.code == "pin-budget-exceeded" { "pin-budget-exceeded" } else { "record-apply" }, failure.message))?;
        Ok(if changed {
            format!("site {host} pinned in memory")
        } else {
            format!("site {host} is already pinned in memory")
        })
    } else {
        let (_, changed) = crate::memory::PinnedList::update(store, |list| list.set(host, false))
            .map_err(|failure| Refusal::new("record-apply", failure.message))?;
        Ok(if changed {
            format!("site {host} unpinned from memory")
        } else {
            format!("site {host} was not pinned in memory")
        })
    }
}

/// Takes a site away: its folder moves to `sites/.removed/HOST-TIME`, and the proxy stops serving it within a second.
/// The files of its app stay where they are, and of its secrets only [`drop_keys`] go. A site that is not there is taken away already. Also removes the host from `control/pinned.txt`.
pub(crate) fn remove_site(store: &Store, host: &str, now: u64, issued: u64) -> Result<String, Failure> {
    remove_copies(store, host, now, issued, Which::All)
}

/// [`remove_site`] for the site of the network that the server is in, and the copies from the networks before stay: the owner took the site out of the network
/// before this server came into it.
pub(crate) fn remove_site_of_now(store: &Store, host: &str, now: u64, issued: u64) -> Result<String, Failure> {
    remove_copies(store, host, now, issued, Which::OfNow)
}

/// Which copies of a site go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    All,
    OfNow,
}

fn remove_copies(store: &Store, host: &str, now: u64, issued: u64, which: Which) -> Result<String, Failure> {
    let others = || match which {
        Which::All => remove_from_before(store, Some(host), now),
        Which::OfNow => Ok(Vec::new()),
    };
    let from = store.site(host)?.root().to_path_buf();
    // Before the folder goes: no release from before the removal is taken from another server from here on.
    crate::released::forget(store, host, issued)?;
    crate::netsite::forget(store, host, issued)?;
    // The copies in the folders of the networks before this one do not come up in its place.
    if which == Which::All {
        served::end_before(store, host)?;
    }
    if !from.is_dir() {
        let former = others()?;
        crate::netsite::followed(store, host)?;
        if crate::memory::pinned_file(store).is_file() {
            let _ = crate::memory::PinnedList::update(store, |list| Ok(list.remove(host)));
        }
        crate::pause::forget(store, host)?;
        drop_keys(store, host)?;
        return Ok(if former.is_empty() { format!("site {host} was not there") } else { former.join("; ") });
    }
    let to = take_out(store, host, now)?;
    // After the site of now, which may still show the certificate of such a copy.
    let also = others()?.iter().fold(String::new(), |all, line| format!("{all}; {line}"));
    crate::netsite::followed(store, host)?;
    if crate::memory::pinned_file(store).is_file() {
        crate::memory::PinnedList::update(store, |list| Ok(list.remove(host)))?;
    }
    // Last: while the folder is there, the pause is.
    crate::pause::forget(store, host)?;
    drop_keys(store, host)?;
    Ok(format!("site {host} taken away; its folder is kept as {}{also}", to.display()))
}

/// Ends the copies of `host` from the networks before this one, or of every site that has one, and says which ones went. As with a site of now, the folders and
/// what the apps wrote stay on the server, and the certificates and the passwords of other services are deleted. A copy that the site of now still needs stays, and
/// the line about it says why.
///
/// # Errors
///
/// An IO failure (74), and a folder of a network before that cannot be read.
pub(crate) fn remove_from_before(store: &Store, host: Option<&str>, now: u64) -> Result<Vec<String>, Failure> {
    let served = served::Served::look(store)?;
    let mut gone = Vec::new();
    for name in served.hosts_of_before().into_keys().filter(|name| host.is_none_or(|host| host == name)) {
        if let Some(why) = still_needed(store, &served, &name)? {
            gone.push(format!("the copy of {name} from the network before stays: {why}"));
            continue;
        }
        // The mark first: when the power goes after it, the copy is over, and the same order does the rest.
        served::end_before(store, &name)?;
        for room in served.older() {
            if room.store().site(&name)?.root().is_dir() {
                let to = take_out(room.store(), &name, now)?;
                gone.push(format!("the copy of {name} from the network before is taken away; its folder is kept as {}", to.display()));
            }
            drop_keys(room.store(), &name)?;
        }
    }
    Ok(gone)
}

/// Why the site of now needs the copy from before still; `None` when it does not, or when there is no site of now.
fn still_needed(store: &Store, served: &served::Served, host: &str) -> Result<Option<String>, Failure> {
    let site = store.site(host)?;
    if !site.root().is_dir() {
        return Ok(None);
    }
    if let Some(old) = served.before(host)? {
        if served::waits(store, host, &old) == Some(served::Waits::ForTheUploads) {
            return Ok(Some(format!("the site is about to take its files over. To begin without them: azproxy site uploads {host} --empty")));
        }
    }
    let has_one = |room: &Store| room.site(host).is_ok_and(|site| site.bundle_file().is_file());
    let shows_the_old_one = crate::store::live_of(&site).is_some() && !has_one(store) && served.older().iter().any(|room| has_one(room.store()));
    Ok(shows_the_old_one.then(|| format!("the site still shows its certificate. Order one first: azproxy cert {host} --acme --network NAME")))
}

/// Moves the folder of a site to the ones that were taken away, and says where it is.
fn take_out(store: &Store, host: &str, now: u64) -> Result<std::path::PathBuf, Failure> {
    let from = store.site(host)?.root().to_path_buf();
    // The folder is kept, so what renews its certificate goes first, the token of its DNS zone with it.
    crate::acme_site::leave(&store.site(host)?)?;
    let graveyard = store.sites_dir().join(".removed");
    perm::make_private_dir(&graveyard)?;
    let mut to = graveyard.join(format!("{host}-{now}"));
    let mut number = 1;
    while to.exists() {
        number += 1;
        if number > 1000 {
            return Err(Failure::new(exit::REFUSED, "graveyard-full", format!("{} holds 1000 folders of {host} from the same second", graveyard.display())));
        }
        to = graveyard.join(format!("{host}-{now}-{number}"));
    }
    fs::rename(&from, &to).map_err(|error| Failure::io(&from.display().to_string(), &error))?;
    Ok(to)
}

/// Deletes what opens a door elsewhere and is of no use to a site that is gone: the private key of its certificate, and the passwords of other
/// services. The own keys of its app stay with its files, which cannot be read without them.
fn drop_keys(store: &Store, host: &str) -> Result<(), Failure> {
    for path in crate::takeaway::doors(store, host)? {
        let gone = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
        if let Some(error) = gone.err().filter(|error| error.kind() != std::io::ErrorKind::NotFound) {
            return Err(Failure::io(&path.display().to_string(), &error));
        }
    }
    Ok(())
}

/// Writes the settings of a `proxy` record, after every one of them was checked the way `--limit` is.
fn write_limits(store: &Store, limits: &[(String, u64)]) -> Result<String, Failure> {
    let mut check = Limits::default();
    for (name, value) in limits {
        check.set(name, &value.to_string()).map_err(|failure| Failure::usage(failure.message.replace("--limit ", "")))?;
    }
    check.check()?;
    let pinned = crate::memory::PinnedList::load(store)?;
    if !pinned.is_empty() {
        let used = crate::memory::total_pinned_bytes(store, &pinned);
        if used > check.pin_budget_bytes() {
            return Err(crate::memory::pin_budget_error(&check, used, 0));
        }
    }
    let mut text = format!("{LIMITS_HEADER}\n");
    let mut sorted: Vec<&(String, u64)> = limits.iter().collect();
    sorted.sort();
    for (name, value) in sorted {
        text.push_str(&format!("{name} {value}\n"));
    }
    perm::make_private_dir(&dir(store))?;
    perm::write_file(&limits_file(store), text.as_bytes(), 0o600, true)?;
    Ok(format!("{} settings written; they take effect when the proxy starts again", limits.len()))
}

/// Puts the settings of the last `proxy` record over `limits`. No file leaves `limits` as it is.
///
/// # Errors
///
/// A config failure (78) for a file that is damaged or holds a setting this program does not know.
pub fn load_limits(store: &Store, limits: &mut Limits) -> Result<(), Failure> {
    let file = limits_file(store);
    if !file.is_file() {
        return Ok(());
    }
    let bytes = perm::read_capped(&file, MAX_FILE_BYTES)?;
    let damaged = |why: String| Failure::config("limits-damaged", format!("{} is damaged ({why})", file.display()));
    let text = String::from_utf8(bytes).map_err(|_| damaged("not text".to_string()))?;
    let mut lines = text.lines();
    if lines.next() != Some(LIMITS_HEADER) {
        return Err(damaged(format!("the first line is not {LIMITS_HEADER:?}")));
    }
    for line in lines {
        let (name, value) = line.split_once(' ').ok_or_else(|| damaged(format!("the line {line:?} is not \"NAME VALUE\"")))?;
        limits.set(name, value).map_err(|failure| damaged(failure.message))?;
    }
    limits.check().map_err(|failure| damaged(failure.message))
}

#[cfg(test)]
#[path = "control_test.rs"]
mod tests;
