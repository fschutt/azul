//! Taking a file into the proxy: the part of a look that is the same whether the file came from a drive, from a
//! public link or from `azproxy deploy`.
//!
//! The rules, in the order they are applied:
//!
//! 1. The file is opened: the shape of the zip and its caps, the signature over the exact bytes of `sdt.toml`, the publisher
//!    the signature names against the one that is pinned (by the place file, which for a public link is the `pk` of the link,
//!    or by the first version this proxy took), `min_azproxy` against this program, and the digests of `[files]` against the
//!    entries. A file of the form that the first version of azproxy made is refused with the command that writes it again.
//! 2. The kind of the site: a site of the kind wasix needs the app runner, so it is taken on a proxy that has one and refused with
//!    a sentence that says what to install on any other.
//! 3. Against the live version: another site id is refused. The same version with the same build id is the same file
//!    again. With `refuse-older` (on by default) an older version is refused, and the same version with other
//!    content is refused too; with it off the proxy serves what it is given as long as the signature is valid. The live
//!    version is known by its number, its root and its site id, read from its `sdt.toml` ([`Live`]), not by reading its files. A
//!    proxy that has no live version to compare with (a new one, one whose live version cannot be read) compares with its floor:
//!    the highest version it made live for the site ([`Store::floor`]).
//!    A file whose signed `until` has passed is refused (`sdt-expired`): the signed text says it is not to be taken after it.
//! 4. The table of the files must fit the share of memory of one site (`memory-mb` divided among `sites`); a file with more rows
//!    is refused, naming both settings.
//! 5. Every entry is read once and compared with its digest as it is written into `versions/<n>-<root>.partial` (each file is
//!    synced), the marker `complete` is written last, the folder is renamed, and `state/current` is replaced. Until that last
//!    step the old version answers.
//!
//! A site in the mode staged ([`crate::plan`]) stops before the last step: the version is decoded and kept, and a
//! rollout record makes it live. A version that the plan names is not refused for being older than the live one: the
//! owner may go back to it.
//!
//! A refusal is not an error: it is a sentence for `status.txt`, and the live version keeps answering. A failure of
//! the disk is an error.

use std::fs;
use std::path::Path;

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    sdtfile::{self, OpenOptions, SdtFile},
    sitemeta::Kind as SiteKind,
    text::unhex,
    FileSource, Kind, SdtError,
};

use crate::{
    app_database::Holds,
    approval::{self, Approval},
    deploykey::{
        self,
        ticket::{Do, Signed},
    },
    limits::Limits,
    plan::{Mode, Plan},
    site::{decode, index_memory, Live, Site, ETAG_BYTES},
    status::{load_publisher, save_publisher, Seen},
    store::{version_name, Store},
};

/// The bytes of an ETag: the first 16 bytes of a digest, as base64url.

/// Whether the file starts like the form that the first version of azproxy made.
pub(crate) fn first_form(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 8];
    fs::File::open(path).and_then(|mut file| file.read_exact(&mut head)).is_ok() && head == azlin_sdt::prelude::MAGIC
}

/// Whether a site is known to live somewhere before its file is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Already {
    NotKnown,
    /// Another server of the network has this version live, or the author serves it to himself. Then a database in a file ([`crate::app_database`])
    /// holds nothing back.
    Lives,
}

/// What a look found. A look makes one of these and hands it on at once, so the size of the largest
/// variant costs nothing worth a box.
#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    /// There is no file at the place.
    Missing,
    /// The file is the one the last look saw, or the live version again.
    Unchanged,
    /// The file changed while it was read.
    Busy,
    /// A new version is live.
    Switched(Site),
    /// A new version was checked and kept, and is not live: the site is in the mode staged.
    Staged(Site),
    /// The file was refused: the sentence says why.
    Refused(String),
    /// The link answered that the page is gone (404 or 410): the status of the answer and the words the server wrote in
    /// its body (shown, never acted on).
    Gone(u16, String),
}

/// Why a version that was taken is not live.
pub(crate) fn staged_words(store: &Store, site: &Site) -> String {
    format!("version {} is not live: {}", site.version, crate::app_database::holds(store, site.meta.as_deref()))
}

/// Everything taking a file needs.
pub struct Adopter<'a> {
    pub store: &'a Store,
    pub limits: &'a Limits,
    /// The publisher the place file pins, if it does.
    pub publisher: Option<[u8; 32]>,
    /// What to call the place in a refusal: "the place", "the link", "the pushed file".
    pub what: &'a str,
    /// Whether what was seen is written to `state/seen.txt` (the look at a place or a link: yes; a pushed file is not
    /// something the next look at the place has seen).
    pub remember: bool,
    /// Whether the site is set to the mode staged when the file is taken (`azproxy accept --staged`): the version is kept and nobody sees
    /// it until a rollout names it. A file that is refused leaves the mode as it was.
    pub stage: bool,
    /// The time now, in seconds since 1970: the signed end of a file is held against it.
    pub now: u64,
    pub already: Already,
    /// The checked ticket of a file that a deploy key signed ([`crate::deploykey`]). Its key stands in for the publisher of the site and never
    /// becomes that one, and only a ticket for live makes the version live.
    pub key: Option<&'a Signed>,
}

fn io_failure(error: &SdtError) -> Failure {
    Failure::new(exit::IO, "io", error.detail.clone())
}

/// Takes the lock of `state/adopt.lock`: the one who holds it changes `state/current`. The lock ends when the file is dropped.
///
/// # Errors
///
/// An IO failure (74).
pub(crate) fn lock_adoption(store: &Store) -> Result<fs::File, Failure> {
    let path = store.state_dir().join("adopt.lock");
    let lock = azul_storage::durable::open_private(&path, fs::OpenOptions::new().create(true).truncate(false).write(true)).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
    lock.lock().map_err(|error| Failure::io(&path.display().to_string(), &error))?;
    Ok(lock)
}

/// Makes the decoded folder `partial` the version folder `target`. The name of the target holds the version and the root
/// of the file, so a folder that is there already and loads has the same content: it is kept and `partial` is dropped.
/// (A push and the follower of a link that take the same file meet here, and the second must not take the folder away
/// from under the answers that the first one already gives.) A folder that does not load is what a crash left: it is
/// replaced.
fn put_in_place(partial: &Path, target: &Path, limits: &Limits, body_budget: Option<u64>) -> Result<Site, Failure> {
    let io = |path: &Path, error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    let load_existing = |path: &Path| match body_budget {
        Some(budget) => Site::load_with_budget(path, budget),
        None => Site::load_with(path, Some(limits)),
    };
    let load_fresh = |path: &Path| match body_budget {
        Some(budget) => Site::load_decoded_with_budget(path, budget),
        None => Site::load_decoded(path, Some(limits)),
    };
    if let Ok(site) = load_existing(target) {
        let _ = fs::remove_dir_all(partial);
        return Ok(site);
    }
    if target.exists() {
        fs::remove_dir_all(target).map_err(|error| io(target, &error))?;
    }
    match fs::rename(partial, target) {
        // The folder was written by this process a moment ago, each file after its digest was compared with the signed one: the load reads
        // the files for the bodies it keeps and does not hash them a second time.
        Ok(()) => load_fresh(target),
        // Another process put the same folder in place between the look and the rename: take its folder.
        Err(error) => match load_existing(target) {
            Ok(site) => {
                let _ = fs::remove_dir_all(partial);
                Ok(site)
            }
            Err(_) => Err(io(target, &error)),
        },
    }
}

/// The publisher that `site` is pinned to, by its place or by the file that names the publisher of its first version; `None` for a site that
/// is nobody's yet.
pub(crate) fn publisher_of(site: &Store) -> Option<[u8; 32]> {
    let placed = site.place().ok().and_then(|place| place.publisher);
    placed.or_else(|| load_publisher(site).ok().flatten())
}

impl Adopter<'_> {
    /// Why a file with an app may not be taken because of the hosts it names: the runner, the secrets and the database of an app go by
    /// the host, and the hosts are written by the publisher. The site's own host must be among them, and none may be a site of this
    /// proxy that is pinned to another publisher. `None` for a file that is fine.
    fn foreign_host(&self, hosts: &[String], publisher: &[u8; 32]) -> Result<Option<String>, Failure> {
        let Some(own) = self.store.site_name() else { return Ok(None) };
        if !hosts.contains(&own) {
            return Ok(Some(format!("the file is an app for {} and this site is {own}: name {own} in site.hosts of its azproxy.json and package it again (sdt-foreign-host)", hosts.join(", "))));
        }
        let proxy = Store::new(self.store.proxy_root());
        for host in hosts.iter().filter(|host| **host != own && crate::store::valid_site_name(host)) {
            let other = proxy.site(host)?;
            // the owner approved this publisher for that host too: the site moves with this one
            let moves = approval::load(&proxy, host)?.is_some_and(|approval| approval.build.publisher == *publisher);
            if !moves && publisher_of(&other).is_some_and(|key| key != *publisher) {
                return Ok(Some(format!("the file names {host}, which is a site of another publisher on this server: take it out of site.hosts in its azproxy.json (sdt-foreign-host)")));
            }
        }
        Ok(None)
    }

    /// Remembers that `seen` was refused, and says why.
    ///
    /// # Errors
    ///
    /// An IO failure (74) when the note cannot be written.
    pub fn refuse(&self, seen: &Seen, why: String) -> Result<Outcome, Failure> {
        self.remember(seen)?;
        Ok(Outcome::Refused(why))
    }

    fn remember(&self, seen: &Seen) -> Result<(), Failure> {
        if self.remember {
            seen.save(self.store)
        } else {
            Ok(())
        }
    }

    fn refused_by(&self, seen: &Seen, error: &SdtError) -> Result<Outcome, Failure> {
        if matches!(error.kind, Kind::Io) {
            return Err(io_failure(error));
        }
        self.refuse(seen, format!("{} ({})", error.detail, error.code))
    }

    /// Whether the file may replace the live version `live`: `Some` is the answer when it may not (the same file again,
    /// another site, an older version, a file whose signed end has passed). Only the identity of the live version is needed
    /// ([`Live`]); its files are read only when the same file comes again, to see that they are whole.
    fn compare(&self, file: &SdtFile, live: Option<&Live>, seen: &Seen) -> Result<Option<Outcome>, Failure> {
        let Some(generated) = file.meta.generated.as_ref() else { return Ok(None) };
        // A version that a signed record of the owner names (a rollout, a preview) is wanted: the rule is for files nobody named.
        // So is the build that the owner approved by a record, until it was taken: its publisher may have made the site id and the number on
        // another computer.
        let approval = self.approval()?;
        let approved = approval.as_ref().is_some_and(|approval| approval.waits_for(&file.build_id));
        // A version of a deploy key that is not to be live may have any number: a preview of a branch that is behind.
        let beside = self.key.is_some_and(|signed| signed.ticket.what != Do::Live);
        let named = beside || approved || self.named(&file.build_id, approval.is_some())?;
        let same = live.is_some_and(|live| generated.version == live.version && file.build_id == live.root);
        if let Some(end) = generated.valid_until.filter(|end| self.now >= *end && !same) {
            return self.refuse(seen, format!("the file was valid until {} and that is over: the owner signs it again, with a later end (sdt-expired)", crate::http::http_date(end))).map(Some);
        }
        let Some(live) = live else {
            // No live version to compare with: a proxy that is new, or one whose live version cannot be read. The floor is what it
            // served before, so that a file of an earlier build is not taken because the live one is missing.
            let floor = self.store.floor()?;
            if generated.version < floor && self.limits.refuse_older && !named {
                return self.refuse(seen, format!("the file is version {} and this proxy made version {floor} live before: an older version is refused (the setting refuse-older is on)", generated.version)).map(Some);
            }
            return Ok(None);
        };
        if unhex::<16>(&generated.site_id) != Some(live.site_id) && !approved {
            return self.refuse(seen, format!("the file at {} is another site than the one that is live (its site id differs); this site follows one page", self.what)).map(Some);
        }
        match generated.version.cmp(&live.version) {
            // The same file again: the live version stays, unless the live folder is no longer what was signed (a file of it changed on
            // the disk). Then the file is taken again and its folder replaces the damaged one.
            std::cmp::Ordering::Equal if same => {
                if live.dir.as_deref().is_some_and(|dir| Site::load(dir).is_err()) {
                    return Ok(None);
                }
                self.remember(seen)?;
                Ok(Some(Outcome::Unchanged))
            }
            std::cmp::Ordering::Less if self.limits.refuse_older && !named => self.refuse(seen, format!("the file is version {} and version {} is live: an older version is refused (the setting refuse-older is on)", generated.version, live.version)).map(Some),
            std::cmp::Ordering::Equal if self.limits.refuse_older && !named => self.refuse(seen, format!("the file is version {} like the live one but holds other content: a version number is used once (the setting refuse-older is on)", live.version)).map(Some),
            _ => Ok(None),
        }
    }

    /// Whether a signed record of the owner names this build. Where builds need an approval (`strict`), only a rollout counts: a preview
    /// link is for one browser, and it opens the site to no version.
    fn named(&self, build: &[u8; 32], strict: bool) -> Result<bool, Failure> {
        let plan = Plan::load(self.store)?;
        Ok(if strict { plan.rolls(build) } else { plan.names(build) })
    }

    /// The approval of this site, when an admin approves its versions ([`crate::approval`]). A deploy key has rules of its own, which the owner
    /// signed too ([`crate::deploykey::take`]).
    fn approval(&self) -> Result<Option<Approval>, Failure> {
        if self.key.is_some() {
            return Ok(None);
        }
        match self.store.site_name() {
            Some(host) => approval::load(&Store::new(self.store.proxy_root()), &host),
            None => Ok(None),
        }
    }

    /// Whether the approval of this site lets `file` on it; the inner error is the sentence that says why not.
    fn approved(&self, proxy: &Store, file: &SdtFile, source: &FileSource) -> Result<Result<(), String>, Failure> {
        if let Some(signed) = self.key {
            return deploykey::take::admits(self.store, file, source, signed, &self.limits.sdt, self.now);
        }
        let (Some(approval), Some(host)) = (self.approval()?, self.store.site_name()) else { return Ok(Ok(())) };
        let named = self.named(&file.build_id, true)?;
        approval.admits(proxy, &host, file, source, named)
    }

    /// The version that `state/current` names now, by its identity. A version whose head cannot be read is none: the floor then
    /// stands in for it.
    fn live_now(&self) -> Result<Option<Live>, Failure> {
        Ok(match self.store.current()? {
            Some(dir) => Live::read(&dir).ok(),
            None => None,
        })
    }

    /// Opens, checks and decodes the file at `part`, and switches to it when it is allowed.
    ///
    /// The choice and the switch are made under a lock on `state/adopt.lock`, so a push and the follower of a link, two
    /// processes, never switch at the same time, and each decides against the version that is live when it holds the
    /// lock, not the one it saw when it began. The decode, which takes the time, is outside the lock.
    ///
    /// # Errors
    ///
    /// A failure (74) of the disk.
    pub fn adopt(&self, part: &Path, seen: &Seen, current: Option<&Live>) -> Result<Outcome, Failure> {
        let source = FileSource::open(part).map_err(|error| io_failure(&error))?;
        if first_form(part) {
            return self.refuse(seen, format!("the file at {} is of the form that the first version of azproxy made (sealed to a proxy): write it again with azproxy package OLD.sdt NEW.sdt --site HOST (sdt-old-form)", self.what));
        }
        let approval = self.approval()?;
        let saved = load_publisher(self.store)?;
        // The owner's approval names the publisher; else the place file does, else the first version did.
        let pinned = self.key.map(|signed| signed.key).or(approval.as_ref().map(|approval| approval.build.publisher)).or(self.publisher).or(saved);
        let options = OpenOptions { limits: self.limits.sdt.clone(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: pinned };
        let file = match sdtfile::open(&source, &options) {
            Ok(file) => file,
            Err(error) => return self.refused_by(seen, &error),
        };
        let Some(generated) = file.meta.generated.clone() else {
            return self.refuse(seen, "the file has no tables of azproxy package (sdt-toml-missing)".to_string());
        };
        // Before anything else is said of the file: a ticket for one build never lets another one pass, also not the live one.
        if let Some(signed) = self.key.filter(|signed| file.sig.publisher != signed.key || file.build_id != signed.ticket.build || generated.version != signed.ticket.version) {
            return self.refuse(seen, format!("the file is not the one that the ticket names: version {} (deploy-other-file)", signed.ticket.version));
        }
        if file.meta.site.kind == SiteKind::Wasix {
            if file.meta.run.as_ref().is_some_and(|run| !run.server) {
                return self.refuse(seen, format!("{} (sdt-run-no-port)", azrun::words::NO_PORT));
            }
            if let Some(sentence) = self.foreign_host(&file.meta.site.hosts, &file.sig.publisher)? {
                return self.refuse(seen, sentence);
            }
            if let Some(sentence) = crate::runner_says::missing_runner(self.store.proxy_root()) {
                return self.refuse(seen, sentence);
            }
        }
        if let Some(early) = self.compare(&file, current, seen)? {
            return Ok(early);
        }
        let host = self.store.site_name();
        let proxy = Store::new(self.store.proxy_root());
        if let Err(why) = self.approved(&proxy, &file, &source)? {
            return self.refuse(seen, why);
        }
        let memory = index_memory(generated.files.iter().filter_map(|(name, _)| name.strip_prefix("files")).map(|path| (path.len(), azlin_sdt::path::content_type(path).len(), ETAG_BYTES)));
        let rows = generated.files.iter().filter(|(name, _)| name.starts_with("files/")).count();
        // A damaged list pins nothing, and it is no reason to refuse a page; `azproxy serve` says so in its log.
        let pinned_list = crate::memory::PinnedList::load(&proxy).unwrap_or_default();
        let is_pinned = host.as_deref().is_some_and(|h| pinned_list.contains(h));
        let body_budget = if is_pinned {
            let other_pinned = crate::memory::other_pinned_bytes(&proxy, &pinned_list, host.as_deref());
            let body_bytes = crate::memory::estimate_sdt_body_bytes(&file);
            // The version that is live now stays as the one before, without its bodies: its table counts.
            let before = self.store.current().ok().flatten().map_or(0, |dir| crate::memory::measure_version_memory(&dir).0);
            let required = memory.saturating_add(body_bytes).saturating_add(before);
            if other_pinned.saturating_add(required) > self.limits.pin_budget_bytes() {
                return self.refuse(seen, crate::memory::pin_budget_error(self.limits, required, other_pinned).message);
            }
            Some(self.limits.pin_budget_bytes().saturating_sub(other_pinned).saturating_sub(memory).saturating_sub(before))
        } else {
            if memory > self.limits.site_memory_bytes() {
                return self.refuse(
                    seen,
                    format!(
                        "the table of the file ({rows} files) would hold {memory} bytes in memory and a site has {} (memory-mb={} shared by sites={}): raise memory-mb, or lower sites",
                        self.limits.site_memory_bytes(),
                        self.limits.memory_mb,
                        self.limits.sites
                    ),
                );
            }
            None
        };
        let name = version_name(generated.version, &file.build_id);
        // A folder of its own for each process and thread: a push and the follower of a link may decode the same file at
        // the same time.
        let thread: String = format!("{:?}", std::thread::current().id()).chars().filter(char::is_ascii_digit).collect();
        let partial = self.store.versions_dir().join(format!("{name}.{}-{thread}.partial", std::process::id()));
        let target = self.store.versions_dir().join(&name);
        // The disk is there for all sites: what comes with a key leaves room. Held until the files are on the disk.
        let room = self.key.map(|_| deploykey::room::take(self.store, deploykey::room::unpacked(&file), self.limits)).transpose()?;
        match decode(&file, &source, &partial) {
            Ok(_) => {}
            Err(failure) if failure.exit == exit::REFUSED => {
                let _ = fs::remove_dir_all(&partial);
                return self.refuse(seen, format!("{} ({})", failure.message, failure.code));
            }
            Err(failure) => return Err(failure),
        }
        drop(room);
        if let Some(signed) = self.key {
            // In the folder before it is a version: whose it is is known from its first moment.
            perm::write_file(&partial.join(deploykey::take::KEY_FILE), deploykey::take::mark(signed).as_bytes(), 0o600, true)?;
        }
        let lock = lock_adoption(self.store)?;
        let live = self.live_now()?;
        if let Some(done) = self.compare(&file, live.as_ref(), seen)? {
            let _ = fs::remove_dir_all(&partial);
            return Ok(done);
        }
        // The approval is asked again under the lock: it may have been replaced or taken back while the file was decoded.
        let approval = self.approval()?;
        if approval.as_ref().is_some_and(|approval| approval.build.publisher != file.sig.publisher) {
            let _ = fs::remove_dir_all(&partial);
            return self.refuse(seen, "the approval of this site changed while the file was read, and it names another publisher (sdt-needs-approval)".to_string());
        }
        if let Err(why) = self.approved(&proxy, &file, &source)? {
            let _ = fs::remove_dir_all(&partial);
            return self.refuse(seen, why);
        }
        let holds = match self.already {
            Already::Lives => Holds::Nothing,
            Already::NotKnown => crate::app_database::holds(self.store, Some(&file.meta)),
        };
        if holds != Holds::Nothing && self.key.is_some_and(|signed| signed.ticket.what == Do::Live) {
            // drop: what stays of it is cleared by the store once this process is gone
            let _ = fs::remove_dir_all(&partial);
            return self.refuse(seen, format!("{holds} ({})", crate::app_database::NEEDS_ONE));
        }
        if self.key.is_none() {
            deploykey::take::make_room(self.store, generated.version, &file.build_id)?;
        }
        let site = put_in_place(&partial, &target, &self.limits, body_budget)?;
        if let Some(signed) = self.key {
            deploykey::take::add_mark(&target, signed, signed.ticket.what)?;
        }
        // The signed file stays beside its version: a peer of the network that was off asks for it (`crate::catchup`) and checks it as
        // a push is checked.
        crate::catchup::keep_signed(part, &target);
        if self.key.is_none() && (pinned.is_none() || (approval.is_some() && saved != Some(file.sig.publisher))) {
            save_publisher(self.store, &file.sig.publisher)?;
        }
        // A version that waits for a database goes live by a rollout, which only a site in the mode staged takes.
        if self.stage || (holds != Holds::Nothing && self.key.is_none()) {
            Plan::update(self.store, |plan| {
                // It was the database that made the site staged, not the owner: the version goes live by itself when that comes.
                let by_itself = !self.stage && (plan.mode == Mode::Auto || self.store.waits()?.is_some());
                self.store.note_waits(by_itself.then_some(name.as_str()))?;
                plan.mode = Mode::Staged;
                Ok(())
            })?;
        }
        // A newer one that needs no database ends the wait of the one before.
        if !self.stage && holds == Holds::Nothing && self.key.is_none() && self.store.waits()?.is_some() {
            Plan::update(self.store, |plan| {
                if plan.rollout.is_none() {
                    plan.mode = Mode::Auto;
                }
                self.store.note_waits(None)
            })?;
        }
        // The mode is for the files of the owner. What a key brings is live, or it is beside what is live.
        let staged = match self.key {
            Some(signed) => signed.ticket.what != Do::Live,
            None => Plan::load(self.store)?.mode == Mode::Staged,
        };
        if !staged {
            if self.key.is_some() {
                deploykey::take::put_live(self.store, &name)?;
            } else {
                self.store.set_current(&name)?;
            }
            // The floor moves with a version that went live; a version that the owner named by a record, older than the floor, takes it back.
            let exact = self.named(&file.build_id, approval.is_some())? || approval.as_ref().is_some_and(|approval| approval.waits_for(&file.build_id));
            self.store.note_floor(generated.version, exact)?;
        }
        // Last: a stop before this line leaves an approval that still waits for its build, never one that is used up without it.
        if let Some(host) = host.as_deref().filter(|_| approval.is_some()) {
            approval::note_taken(&proxy, host, &file, &source)?;
        }
        self.remember(seen)?;
        self.store.prune(self.limits.versions_kept, &name);
        drop(lock);
        let who = self.key.map_or_else(|| crate::changes::publisher(&file.sig.publisher), |signed| deploykey::take::who_signed(self.store, signed, self.now));
        let number = generated.version.to_string();
        let kind = if self.key.is_some_and(|signed| signed.ticket.what == Do::Preview) {
            crate::changes::what::KEY_PREVIEW
        } else if staged { crate::changes::what::WAITING } else { crate::changes::what::VERSION };
        let digest: String = azlin_sdt::text::hex(&file.build_id).chars().take(12).collect();
        crate::changes::note_or_say(self.store.proxy_root(), self.now, &crate::changes::Change { who: &who, what: kind, site: host.as_deref().unwrap_or(""), name: &number, more: &digest });
        Ok(if staged { Outcome::Staged(site) } else { Outcome::Switched(site) })
    }
}

#[cfg(all(test, unix))]
#[path = "adopt_test.rs"]
mod tests;
