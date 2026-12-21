//! The whole move of a repository's items, releases and files into its own refs, in one call that can
//! be killed at any moment and started again.
//!
//! ORDER. Issues, pull requests, releases, then the files: pictures of people, files that hang on
//! items, release files (newest release first), and last what is only linked in a text. Anybody can
//! write a comment full of links, and that must not use up the size the person agreed to.
//!
//! WORK IS KEPT AS IT GOES. After every [`MigrateOptions::save_every`] items the packs, the people and
//! the place in the list are in the repository; a file is kept when it is complete, and a big one
//! block by block. A second run finds all of it and asks only for the rest. What it ends with is the
//! same as that of a run nobody disturbed: the packs, the file records and the blocks are made from
//! the source alone, never from the clock.
//!
//! LIMITS AND BREAKS. A limit of the host is waited for ([`Backoff`]) and told to the page with the
//! time it goes on ([`Event::Waiting`]). A token that runs out in the middle is renewed by opening the
//! account again ([`Source::open`]). A file that cannot be had stays a link, with the reason in its
//! record; it never ends the run.
//!
//! SIZE. [`FileOptions::cap`] is what the person agreed to for all files together (2 GiB unless they
//! say otherwise); a file over [`FileOptions::ask_over`] is copied only when its address is in
//! [`FileOptions::approved`]. [`plan_files`] lists both before the start.

use std::collections::{BTreeMap, BTreeSet};

use crate::algs::HashId;
use crate::drain::{
    drain_saving, in_the_set, Chunk, DrainContext, DrainOptions, DrainState, Failure, Person, RepoState, Saver,
};
use crate::error::ForgeError;
use crate::filelinks::{is_on_host, name_in, place_of, plain_name, uploads_in, FileUse, Place};
use crate::files::{Content, FileIndex, FileRecord, LinkReason, Owner, Partial, Whole, BLOCK, MAX_BLOCKS, MAX_FILES};
use crate::fold::{fold, Entity, PackSet};
use crate::http::classify;
use crate::identities::{Identity, IdentityBook};
use crate::limits::Notes;
use crate::migrate::source_key;
use crate::model::{ForgeKind, ItemKind, Release};
use crate::ops::{hex, EntityKind, PackHasher, Sealed};
use crate::provider::{Attached, AttachedTo, ItemFilter, Page, Provider, RepoPath, SortBy, StateFilter, UploadOn};
use crate::ratelimit::{Backoff, Next};
use crate::sources::{SourceState, MAX_RETRY};
use crate::store::{ShardKind, ShardRepo, ShardStore, StoreError};
use crate::transport::{part_request, ApiReply, ApiTransport};

/// The size of all files together unless the person says otherwise.
pub const DEFAULT_CAP: u64 = 2 * 1024 * 1024 * 1024;
/// A file over this is asked for.
pub const DEFAULT_ASK_OVER: u64 = 500 * 1000 * 1000;
/// Small files are kept in groups of this many, or of one block's size.
const FILES_AT_ONCE: usize = 20;
/// A half-read file is remembered after this many blocks (32 MiB).
const BLOCKS_AT_ONCE: usize = 4;
/// How often the items that failed are tried again before the run ends.
const RETRY_PASSES: u32 = 2;
/// Files in a row whose host does not answer before the run asks whether the source itself is there.
const DEAD_FILES_IN_A_ROW: u32 = 3;
/// Where GitHub serves the signed uploads of private repositories.
const SIGNED_HOST: &str = "private-user-images.githubusercontent.com";
/// The releases one copy keeps.
pub(crate) const MAX_RELEASES: usize = 50_000;
/// Files in a row a host may leave without an answer; the rest of its files are links of this run.
const SILENT_FILES: u32 = 8;
/// Entries of a list page of a copy. More than fifty long texts could be over the size of one answer.
pub(crate) const PAGE_SIZE: u32 = 50;
/// A change this close before the start of the run may have come after the read: the next run
/// reads it again.
const WATERMARK_MARGIN_MS: i64 = 2000;

/// The account the source is read with. It can be opened again when its token ran out.
pub trait Source {
    /// The provider, with a fresh token.
    ///
    /// # Errors
    ///
    /// As [`crate::connect::Connector::reach`].
    fn open(&mut self) -> Result<Box<dyn Provider + Send>, ForgeError>;

    /// A door to the website of `host`. `signed`: with the account's token; it is asked for only
    /// with the host of the account.
    ///
    /// # Errors
    ///
    /// As [`Source::open`].
    fn file_door(&mut self, host: &str, signed: bool) -> Result<Box<dyn ApiTransport>, ForgeError>;
}

/// What a run tells while it goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Items of one kind that are in the copy, of this run.
    Items { kind: ItemKind, done: usize },
    /// The releases are kept.
    Releases { count: usize },
    /// `done` of `total` files are looked at; `bytes` were copied so far.
    Files { done: usize, total: usize, bytes: u64 },
    /// The run waits: "continues at 14:20" ([`crate::time::clock_text`]).
    Waiting {
        until_ms: i64,
        /// A limit of the host, not a lost connection.
        limit: bool,
        secondary: bool,
    },
}

/// The clock, the waiting and the page of a run.
pub trait Watch {
    /// UTC milliseconds now.
    fn now_ms(&self) -> i64;
    /// Waits `secs` seconds. `false`: stop the run.
    fn sleep(&self, secs: u64) -> bool;
    /// `false`: the person stopped the run. Asked between two steps.
    fn go_on(&self) -> bool {
        true
    }
    fn tell(&self, _event: &Event) {}
}

/// What the person agreed to about the files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileOptions {
    /// `false`: no file is read; every one is in [`Migrated::links`] as "not yet".
    pub copy: bool,
    pub cap: u64,
    pub ask_over: u64,
    /// The addresses of the big files that are wanted.
    pub approved: BTreeSet<String>,
    /// The pictures of the people.
    pub avatars: bool,
}

impl Default for FileOptions {
    fn default() -> Self {
        FileOptions {
            copy: true,
            cap: DEFAULT_CAP,
            ask_over: DEFAULT_ASK_OVER,
            approved: BTreeSet::new(),
            avatars: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrateOptions {
    /// Pages of a list that are read. A longer list ends the run with a [`ForgeError::Limit`]: a list
    /// that was cut is never called complete.
    pub max_pages: usize,
    /// Items between two saves.
    pub save_every: usize,
    pub files: FileOptions,
}

impl Default for MigrateOptions {
    fn default() -> Self {
        MigrateOptions {
            max_pages: 1_000_000,
            save_every: 50,
            files: FileOptions::default(),
        }
    }
}

/// The items of one kind after a run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KindDone {
    /// Copied or checked in this run.
    pub items: usize,
    /// Not in the copy before.
    pub created: usize,
    /// Could not be read; the next run tries them first.
    pub failed: Vec<Failure>,
    /// The repository has this kind switched off.
    pub off: bool,
}

/// A file that is still a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StillLink {
    pub url: String,
    pub owner: Owner,
    pub name: String,
    pub size: Option<u64>,
    pub reason: LinkReason,
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Migrated {
    pub issues: KindDone,
    pub changes: KindDone,
    pub releases: usize,
    /// Files this run copied.
    pub files_copied: usize,
    pub bytes_copied: u64,
    /// Every file of the source that is a link now.
    pub links: Vec<StillLink>,
    /// Why the run ended early; `None` when it is complete.
    pub stopped: Option<ForgeError>,
    pub notes: Notes,
}

/// A file a plan names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    pub url: String,
    pub name: String,
    pub size: u64,
    /// The release it belongs to; `None` for a file of an item.
    pub tag: Option<String>,
}

/// The files a copy would read, before it starts. The uploads that are only links in a text have no
/// size in any list; [`crate::migrate::DryRun::attachments`] counts them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilePlan {
    pub releases: u64,
    pub files: u64,
    pub bytes: u64,
    /// Files whose size the host does not say.
    pub unknown: u64,
    /// The files that need the person's word.
    pub ask: Vec<PlannedFile>,
    /// The known bytes are more than the cap: the oldest release files would stay links.
    pub over_cap: bool,
}

/// Reads the release list and the lists of attached files; copies nothing.
///
/// # Errors
///
/// The provider's error.
pub fn plan_files(
    provider: &mut dyn Provider,
    ctx: &DrainContext,
    max_pages: usize,
    options: &FileOptions,
) -> Result<FilePlan, ForgeError> {
    let mut plan = FilePlan::default();
    let mut add = |file: PlannedFile, known: bool| {
        plan.files += 1;
        plan.bytes = plan.bytes.saturating_add(file.size);
        plan.unknown += u64::from(!known);
        if file.size > options.ask_over && plan.ask.len() < MAX_FILES {
            plan.ask.push(file);
        }
    };
    let last = u32::try_from(max_pages).unwrap_or(u32::MAX);
    let mut releases = 0;
    for page in 1..=last {
        let list = or_empty(page, provider.releases(&ctx.repo, page))?;
        for release in list.items {
            releases += 1;
            for a in release.assets {
                let known = a.size > 0 || ctx.forge != ForgeKind::Gitlab;
                add(
                    PlannedFile {
                        url: a.url,
                        name: plain_name(&a.name),
                        size: a.size,
                        tag: Some(release.tag.clone()),
                    },
                    known,
                );
            }
        }
        if !list.has_next {
            break;
        }
    }
    for place in [AttachedTo::Items, AttachedTo::Comments] {
        for page in 1..=last {
            let list = or_empty(page, provider.attached(&ctx.repo, place, page))?;
            for a in list.items {
                let size = a.size;
                add(
                    PlannedFile {
                        url: a.url,
                        name: plain_name(&a.name),
                        size: size.unwrap_or(0),
                        tag: None,
                    },
                    size.is_some(),
                );
            }
            if !list.has_next {
                break;
            }
        }
    }
    plan.releases = releases;
    plan.over_cap = plan.bytes > options.cap;
    Ok(plan)
}

/// A list the repository has switched off (its first page is not there) is an empty one.
pub(crate) fn or_empty<T>(page: u32, answer: Result<Page<T>, ForgeError>) -> Result<Page<T>, ForgeError> {
    match answer {
        Err(ForgeError::NotFound | ForgeError::Status { status: 410, .. }) if page == 1 => Ok(Page::default()),
        other => other,
    }
}

/// Why a step gave up: the run ends with an error of the host, or the repository failed.
pub(crate) enum Halt {
    Forge(ForgeError),
    Store(StoreError),
}

impl From<StoreError> for Halt {
    fn from(e: StoreError) -> Self {
        Halt::Store(e)
    }
}

/// A file of the source.
#[derive(Clone)]
pub(crate) struct Want {
    pub(crate) url: String,
    pub(crate) owner: Owner,
    pub(crate) name: String,
    pub(crate) announced: Option<u64>,
    use_: FileUse,
    /// The host's own list names it, so it is there; a link in a text may be a dead one.
    pub(crate) listed: bool,
    /// An address that is good for a few minutes, when the file's own is closed. It is a key: it is
    /// used and never kept.
    signed_at: Option<String>,
}

/// Every file the source has for this repository: pictures still to get, uploads, release files, in the
/// order they are copied. The second number is how many are beyond [`MAX_FILES`].
pub(crate) fn wanted(
    ctx: &DrainContext,
    set: &PackSet,
    releases: &[Release],
    attached: Vec<Attached>,
    index: &FileIndex,
    avatars: bool,
) -> (Vec<Want>, usize) {
    let mut out: Vec<Want> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut cut = 0;
    let mut add = |url: String, owner: Owner, name: String, announced: Option<u64>, use_: FileUse, listed: bool| {
        if out.len() >= MAX_FILES {
            cut += 1;
        } else if seen.insert(url.clone()) {
            out.push(Want {
                url,
                owner,
                name,
                announced,
                use_,
                listed,
                signed_at: None,
            });
        }
    };
    if avatars {
        for r in index.files.values() {
            if let (Owner::Person(_), Err(_)) = (&r.owner, &r.state) {
                add(r.url.clone(), r.owner.clone(), r.name.clone(), None, FileUse::Avatar, false);
            }
        }
    }
    let uploads = |text: &str| uploads_in(ctx.forge, &ctx.host, &ctx.repo, text);
    // Attached files first: they carry the name and the size a link does not.
    for a in attached {
        let at = place_of(ctx.forge, &ctx.host, &ctx.repo, &a.url, FileUse::Attachment);
        let url = at.map_or(a.url, |p| p.url);
        add(url, Owner::Item(a.number), plain_name(&a.name), a.size, FileUse::Attachment, true);
    }
    // Then the files of the releases, newest first. What is only linked in a text comes last: anybody
    // can write a comment full of links, and that must not use up the room.
    for release in releases {
        for a in &release.assets {
            // A GitLab release link has no size.
            let size = Some(a.size).filter(|s| *s > 0 || ctx.forge != ForgeKind::Gitlab);
            let owner = Owner::Release(release.tag.clone());
            add(a.url.clone(), owner, plain_name(&a.name), size, FileUse::Release, true);
        }
    }
    for release in releases {
        for place in uploads(&release.body) {
            let name = name_in(&place.url);
            let owner = Owner::Release(release.tag.clone());
            add(place.url, owner, name, None, FileUse::Attachment, false);
        }
    }
    for (number, entity) in entities_in_order(set) {
        for place in texts_of(&entity).into_iter().flat_map(uploads) {
            let name = name_in(&place.url);
            add(place.url, Owner::Item(number), name, None, FileUse::Attachment, false);
        }
    }
    (out, cut)
}

/// What came of a file.
enum Got {
    Content(Content),
    Link(LinkReason),
}

/// The source behind a run: it asks, waits for limits, and opens the account again when its token ran out.
pub(crate) struct Line<'a> {
    source: &'a mut dyn Source,
    pub(crate) provider: Option<Box<dyn Provider + Send>>,
    watch: &'a dyn Watch,
    backoff: Backoff,
    /// The account was opened again because of a 401, and nothing has worked since.
    renewed: bool,
    /// The provider was opened and has not read the release list yet.
    fresh: bool,
    /// How often the account was opened.
    opened: u64,
}

struct Job<'a, R> {
    line: Line<'a>,
    /// Which opening of the account [`Job::doors`] are of.
    doors_of: u64,
    doors: BTreeMap<(String, bool), Box<dyn ApiTransport>>,
    ctx: &'a DrainContext,
    store: &'a mut ShardStore<R>,
    hasher: &'a dyn PackHasher,
    options: &'a MigrateOptions,
    watch: &'a dyn Watch,
    /// The website that was asked last; `None` while the API is asked.
    asked: Option<String>,
    /// Bytes of files that did not get complete: they take room too.
    unfinished: u64,
    /// The repository is not for everybody: what a stranger gets a 404 for may be there.
    private: bool,
    /// The files of the source, once their list is made.
    wanted: Vec<Want>,
    /// The time in the newest saved state.
    saved_at: u64,
    out: Migrated,
}

/// Copies everything `ctx` names into `store`, or goes on with an earlier copy. See the module.
///
/// # Errors
///
/// A source with no ref name, or what the repository says. What the forge says is in
/// [`Migrated::stopped`]; what was copied until then is kept.
pub fn migrate<R: ShardRepo>(
    source: &mut dyn Source,
    ctx: &DrainContext,
    store: &mut ShardStore<R>,
    hasher: &dyn PackHasher,
    options: &MigrateOptions,
    watch: &dyn Watch,
) -> Result<Migrated, StoreError> {
    source_key(ctx).ref_name()?;
    let mut job = Job {
        line: Line::new(source, watch),
        doors_of: 0,
        doors: BTreeMap::new(),
        ctx,
        store,
        hasher,
        options,
        watch,
        asked: None,
        unfinished: 0,
        private: true,
        wanted: Vec::new(),
        saved_at: 0,
        out: Migrated::default(),
    };
    match job.run() {
        Ok(()) => {}
        Err(Halt::Forge(e)) => job.out.stopped = Some(e),
        Err(Halt::Store(e)) => return Err(e),
    }
    if let Some(provider) = &job.line.provider {
        let notes = provider.notes();
        job.out.notes.0.extend(notes.0);
    }
    Ok(job.out)
}

impl<'a> Line<'a> {
    pub(crate) fn new(source: &'a mut dyn Source, watch: &'a dyn Watch) -> Self {
        Line {
            source,
            provider: None,
            watch,
            backoff: Backoff::default(),
            renewed: false,
            fresh: true,
            opened: 0,
        }
    }

    /// The lists of files that hang on items beside the texts.
    pub(crate) fn attached(&mut self, repo: &RepoPath, last_page: u32) -> Result<Vec<Attached>, Halt> {
        let mut out = Vec::new();
        for place in [AttachedTo::Items, AttachedTo::Comments] {
            for page in 1..=last_page {
                let list = self.ask(|p| or_empty(page, p.attached(repo, place, page)))?;
                out.extend(list.items);
                if out.len() > MAX_FILES {
                    return Err(cut_short("attached files"));
                }
                if !list.has_next {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Waits for what `error` asks for. `false`: end the run with it.
    fn pause(&mut self, error: &ForgeError) -> bool {
        if *error == ForgeError::Unauthorized && !self.renewed {
            self.renewed = true;
            self.provider = None;
            return true;
        }
        let now = self.watch.now_ms();
        match self.backoff.after(error, now) {
            Next::Stop => false,
            Next::Wait {
                until_ms,
                limit,
                secondary,
            } => {
                self.watch.tell(&Event::Waiting {
                    until_ms,
                    limit,
                    secondary,
                });
                self.wait_until(now, until_ms)
            }
        }
    }

    /// Waits in short steps, so that a stop is seen and a computer that slept does not wait again.
    fn wait_until(&self, now: i64, until_ms: i64) -> bool {
        const STEP: u64 = 5;
        let mut left = u64::try_from(until_ms.saturating_sub(now)).unwrap_or(0).div_ceil(1000);
        while left > 0 {
            let step = left.min(STEP);
            if !self.watch.sleep(step) || !self.watch.go_on() {
                return false;
            }
            left -= step;
            if self.watch.now_ms() >= until_ms {
                break;
            }
        }
        self.watch.go_on()
    }

    pub(crate) fn worked(&mut self) {
        self.backoff.worked();
        self.renewed = false;
    }

    fn take_provider(&mut self) -> Result<Box<dyn Provider + Send>, Halt> {
        loop {
            if let Some(provider) = self.provider.take() {
                return Ok(provider);
            }
            match self.source.open() {
                Ok(mut provider) => {
                    provider.set_page_size(PAGE_SIZE);
                    self.fresh = true;
                    self.opened += 1;
                    self.provider = Some(provider);
                }
                Err(e) => {
                    if !self.pause(&e) {
                        return Err(Halt::Forge(e));
                    }
                }
            }
        }
    }

    /// One question to the provider, asked again after a wait.
    pub(crate) fn ask<T>(&mut self, mut f: impl FnMut(&mut dyn Provider) -> Result<T, ForgeError>) -> Result<T, Halt> {
        loop {
            if !self.watch.go_on() {
                return Err(Halt::Forge(ForgeError::Cancelled));
            }
            let mut provider = self.take_provider()?;
            let answer = f(provider.as_mut());
            self.provider = Some(provider);
            match answer {
                Ok(value) => {
                    self.worked();
                    return Ok(value);
                }
                Err(e) => {
                    if !self.pause(&e) {
                        return Err(Halt::Forge(e));
                    }
                }
            }
        }
    }
}

impl<R: ShardRepo> Job<'_, R> {
    fn run(&mut self) -> Result<(), Halt> {
        let mut index = self.store.file_index(self.hasher)?;
        let result = self.steps(&mut index);
        self.out.links = index
            .files
            .values()
            .filter_map(|r| {
                Some(StillLink {
                    url: r.url.clone(),
                    owner: r.owner.clone(),
                    name: r.name.clone(),
                    size: r.announced,
                    reason: *r.state.as_ref().err()?,
                })
            })
            .collect();
        // What the run did not get to.
        for w in std::mem::take(&mut self.wanted) {
            if index.get(&w.url).is_none() {
                self.out.links.push(StillLink {
                    url: w.url,
                    owner: w.owner,
                    name: w.name,
                    size: w.announced,
                    reason: LinkReason::NotYet,
                });
            }
        }
        result
    }

    fn steps(&mut self, index: &mut FileIndex) -> Result<(), Halt> {
        let mut set = self
            .store
            .load(self.hasher, &[ShardKind::Issues, ShardKind::Pulls])?
            .set;
        self.items(&mut set, index)?;
        let releases = self.releases(index)?;
        self.files(&set, &releases, index)
    }

    fn ask<T>(&mut self, f: impl FnMut(&mut dyn Provider) -> Result<T, ForgeError>) -> Result<T, Halt> {
        self.line.ask(f)
    }

    // ---- items

    fn items(&mut self, set: &mut PackSet, index: &mut FileIndex) -> Result<(), Halt> {
        let before = self
            .store
            .load_source_state(&source_key(self.ctx), self.hasher)?
            .state;
        self.saved_at = before.as_ref().map_or(0, |s| s.at_ms);
        let mut state = before.map_or_else(RepoState::default, |s| RepoState {
            issues: s.issues,
            changes: s.changes,
        });
        let mut book = self.store.identities(self.hasher)?;
        // One time for all of it: an edit after the question below must stay after the watermark of
        // both kinds, though hours of the one lie before the other.
        let started = self.watch.now_ms();
        self.edited_comments(set, &mut state)?;
        for kind in [ItemKind::Issue, ItemKind::Change] {
            let done = self.one_kind(kind, started, set, &mut state, &mut book, index);
            let (done, halt) = match done {
                (done, None) => (done, None),
                (done, halt) => (done, halt),
            };
            match kind {
                ItemKind::Issue => self.out.issues = done,
                ItemKind::Change => self.out.changes = done,
            }
            if let Some(halt) = halt {
                return Err(halt);
            }
        }
        Ok(())
    }

    /// Puts the items on the list to read again whose comments were edited since the last run, where
    /// the host does not count that as an update of the item.
    fn edited_comments(&mut self, set: &PackSet, state: &mut RepoState) -> Result<(), Halt> {
        let read_up_to = |s: &DrainState| s.watermark.or(s.resume.map(|r| r.high));
        let since = [&state.issues, &state.changes].into_iter().filter_map(read_up_to).min();
        let Some(since) = since else {
            return Ok(());
        };
        let repo = self.ctx.repo.clone();
        let mut newest: BTreeMap<u64, i64> = BTreeMap::new();
        for page in 1..=self.last_page() {
            let list = self.ask(|p| or_empty(page, p.commented_since(&repo, since, page)))?;
            for (number, at) in list.items {
                let last = newest.entry(number).or_insert(at);
                *last = at.max(*last);
            }
            if !list.has_next {
                break;
            }
        }
        if newest.is_empty() {
            return Ok(());
        }
        // An item that is not in the copy is new, and the list has it.
        for (number, entity) in entities_in_order(set) {
            let kind = match entity.kind {
                EntityKind::Pull => &mut state.changes,
                EntityKind::Issue => &mut state.issues,
            };
            // What was edited up to the place this kind was read to was in the answers already.
            let edited = newest.get(&number).is_some_and(|at| read_up_to(kind).is_none_or(|w| *at > w));
            if edited && !kind.retry.contains(&number) {
                kind.retry.push(number);
            }
        }
        Ok(())
    }

    /// The items the list has and the copy has not, or not as of their last update. While a long list is read page by page, an item
    /// that is deleted moves the next page up by one, and the one at the edge is never seen.
    fn missed(&mut self, kind: ItemKind, set: &PackSet, since: Option<i64>) -> Result<Vec<u64>, Halt> {
        let repo = self.ctx.repo.clone();
        let filter = ItemFilter {
            state: StateFilter::All,
            sort: SortBy::Updated,
            ..ItemFilter::default()
        };
        let mut out = Vec::new();
        for page in 1..=self.last_page() {
            let list = self.ask(|p| p.items(&repo, kind, &filter, page))?;
            for item in &list.items {
                if since.is_some_and(|w| item.updated_at <= w) {
                    return Ok(out);
                }
                if !in_the_set(self.ctx, item, set, self.hasher) {
                    out.push(item.number);
                }
            }
            if !list.has_next {
                return Ok(out);
            }
        }
        Err(cut_short("items"))
    }

    fn one_kind(
        &mut self,
        kind: ItemKind,
        started: i64,
        set: &mut PackSet,
        state: &mut RepoState,
        book: &mut IdentityBook,
        index: &mut FileIndex,
    ) -> (KindDone, Option<Halt>) {
        let mut done = KindDone::default();
        let halt = self.drain_kind(kind, started, set, state, book, index, &mut done).err();
        (done, halt)
    }

    fn drain_kind(
        &mut self,
        kind: ItemKind,
        started: i64,
        set: &mut PackSet,
        state: &mut RepoState,
        book: &mut IdentityBook,
        index: &mut FileIndex,
        done: &mut KindDone,
    ) -> Result<(), Halt> {
        let since = part(state, kind).watermark;
        let mut passes = 0;
        let mut looked = false;
        loop {
            if !self.watch.go_on() {
                return Err(Halt::Forge(ForgeError::Cancelled));
            }
            let mut provider = self.line.take_provider()?;
            let options = DrainOptions {
                state: part(state, kind).clone(),
                max_pages: self.options.max_pages,
                max_items: usize::MAX,
            };
            let mut failed: Option<StoreError> = None;
            let (hasher, watch, ctx, avatars) = (
                self.hasher,
                self.watch,
                self.ctx,
                self.options.files.copy && self.options.files.avatars,
            );
            let already = done.items;
            let mut kept = 0;
            let store = &mut *self.store;
            let saved_at = &mut self.saved_at;
            let mut save = |chunk: Chunk| {
                kept += chunk.items;
                *part(state, kind) = chunk.state;
                let saved = keep(store, hasher, ctx, watch, &chunk.packs, &chunk.people, state, kind, book, index, avatars, saved_at);
                watch.tell(&Event::Items {
                    kind,
                    done: already + kept,
                });
                match saved {
                    Ok(()) => watch.go_on(),
                    Err(e) => {
                        failed = Some(e);
                        false
                    }
                }
            };
            let report = drain_saving(
                provider.as_mut(),
                ctx,
                kind,
                set,
                hasher,
                &options,
                Some(Saver {
                    every: self.options.save_every,
                    save: &mut save,
                }),
            );
            self.line.provider = Some(provider);
            if let Some(e) = failed {
                return Err(Halt::Store(e));
            }
            let mut end = report.state.clone();
            // What changed while the first page was read may carry the same second as an item that
            // was read before the change.
            end.watermark = end.watermark.map(|w| w.min(started - WATERMARK_MARGIN_MS));
            let complete = report.stopped.is_none() && report.failed.is_empty() && end.resume.is_none();
            if complete && !looked && report.items + report.skipped > PAGE_SIZE as usize {
                looked = true;
                end.retry = self.missed(kind, set, since)?;
            }
            let again = !end.retry.is_empty();
            let too_many = end.retry.len() > MAX_RETRY;
            if too_many {
                // More than a state keeps: the next run reads the whole list again.
                end = DrainState {
                    watermark: since,
                    ..DrainState::default()
                };
            }
            let cut = report.stopped.is_none() && end.resume.is_some();
            *part(state, kind) = end;
            keep(
                self.store,
                self.hasher,
                self.ctx,
                self.watch,
                &report.packs,
                &report.people,
                state,
                kind,
                book,
                index,
                avatars,
                &mut self.saved_at,
            )?;
            done.items += report.items;
            done.created += report.created;
            done.failed.clone_from(&report.failed);
            self.out.notes.0.extend(report.notes.0);
            self.watch.tell(&Event::Items { kind, done: done.items });
            if report.items > 0 {
                self.line.worked();
            }
            if too_many {
                return Err(Halt::Forge(ForgeError::Limit(String::from("too many items cannot be read"))));
            }
            match report.stopped {
                Some(e) => {
                    if self.switched_off(kind, &e)? {
                        done.off = true;
                        return Ok(());
                    }
                    if !self.line.pause(&e) {
                        return Err(Halt::Forge(e));
                    }
                }
                None if cut => return Err(cut_short("items")),
                None if again && passes < RETRY_PASSES => {
                    passes += 1;
                    if !self.watch.sleep(u64::from(passes) * 5) {
                        return Err(Halt::Forge(ForgeError::Cancelled));
                    }
                }
                None => return Ok(()),
            }
        }
    }

    /// Whether a refused list means that the repository has no such list: its issues are switched
    /// off (GitHub says 410, others 404) while the repository itself answers.
    fn switched_off(&mut self, kind: ItemKind, e: &ForgeError) -> Result<bool, Halt> {
        if !matches!(e, ForgeError::NotFound | ForgeError::Status { status: 410, .. }) {
            return Ok(false);
        }
        let repo = self.ctx.repo.clone();
        match self.ask(|p| p.repo(&repo)) {
            Ok(_) => {
                let what = match kind {
                    ItemKind::Issue => "issues are switched off",
                    ItemKind::Change => "pull requests are switched off",
                };
                self.out.notes.add(what, 0, 0);
                Ok(true)
            }
            Err(Halt::Forge(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    // ---- releases

    /// The provider finds a release file by the list it read. After it was opened again it has read
    /// none, and would call every file gone.
    fn know_the_releases(&mut self) -> Result<(), Halt> {
        while self.line.provider.is_none() || self.line.fresh {
            self.release_list()?;
        }
        Ok(())
    }

    fn releases(&mut self, index: &mut FileIndex) -> Result<Vec<Release>, Halt> {
        let mut all = self.release_list()?;
        while self.line.fresh {
            all = self.release_list()?;
        }
        self.store.save_releases(&all, index, self.hasher)?;
        self.out.releases = all.len();
        self.watch.tell(&Event::Releases { count: all.len() });
        Ok(all)
    }

    /// Every release. [`Job::fresh`] is `true` afterwards when the account was opened again meanwhile.
    fn release_list(&mut self) -> Result<Vec<Release>, Halt> {
        let provider = self.line.take_provider()?;
        self.line.provider = Some(provider);
        self.line.fresh = false;
        let repo = self.ctx.repo.clone();
        let mut all: Vec<Release> = Vec::new();
        for page in 1..=self.last_page() {
            let list = self.ask(|p| or_empty(page, p.releases(&repo, page)))?;
            all.extend(list.items);
            if !list.has_next {
                return Ok(all);
            }
            if all.len() > MAX_RELEASES {
                break;
            }
        }
        Err(cut_short("releases"))
    }

    // ---- files

    fn last_page(&self) -> u32 {
        u32::try_from(self.options.max_pages).unwrap_or(u32::MAX)
    }

    fn files(&mut self, set: &PackSet, releases: &[Release], index: &mut FileIndex) -> Result<(), Halt> {
        let attached = self.line.attached(&self.ctx.repo, self.last_page())?;
        let avatars = self.options.files.copy && self.options.files.avatars;
        let (wanted, cut) = wanted(self.ctx, set, releases, attached, index, avatars);
        if cut > 0 {
            self.out.notes.add("files", MAX_FILES as u64, (MAX_FILES + cut) as u64);
        }
        self.wanted.clone_from(&wanted);
        if !self.options.files.copy {
            return Ok(());
        }
        let repo = self.ctx.repo.clone();
        self.private = self.ask(|p| p.repo(&repo))?.private;
        let total = wanted.len();
        let mut silent: BTreeMap<String, u32> = BTreeMap::new();
        let mut group = Group::default();
        let mut used = index.bytes();
        let mut contents: BTreeSet<HashId> =
            index.files.values().filter_map(|r| r.state.as_ref().ok()).map(|c| c.id.clone()).collect();
        let mut dead = 0;
        for (done, want) in wanted.into_iter().enumerate() {
            if !self.watch.go_on() {
                self.flush(&mut group, index)?;
                return Err(Halt::Forge(ForgeError::Cancelled));
            }
            if want.use_ == FileUse::Release {
                self.know_the_releases()?;
            }
            let version = self.line.provider.as_ref().and_then(|p| p.file_version(&want.url));
            let old = index.get(&want.url).cloned();
            if old.as_ref().is_some_and(|o| self.settled(o, &want, version.as_deref(), used)) {
                continue;
            }
            // The website this file is read at; the API answers for itself.
            let by_api = match self.ctx.forge {
                ForgeKind::Github => want.use_ == FileUse::Release && version.is_some(),
                ForgeKind::Gitlab => want.use_ != FileUse::Avatar,
                _ => false,
            };
            let host = place_of(self.ctx.forge, &self.ctx.host, &self.ctx.repo, &want.url, want.use_)
                .filter(|_| !by_api)
                .map(|p| p.host);
            let is_silent = |silent: &BTreeMap<String, u32>, host: &str| silent.get(host).is_some_and(|n| *n >= SILENT_FILES);
            let skipped = host.as_deref().is_some_and(|h| is_silent(&silent, h));
            self.asked = None;
            let mut got = if skipped {
                Ok(Got::Link(LinkReason::Refused))
            } else {
                self.fetch(&want, version.as_deref(), used, &mut group)
            };
            let closed = matches!(got, Ok(Got::Link(LinkReason::Gone | LinkReason::Hidden | LinkReason::Refused)));
            let on = match &want.owner {
                Owner::Item(number) => Some(UploadOn::Item(*number)),
                Owner::Release(tag) => Some(UploadOn::Release(tag.clone())),
                Owner::Person(_) => None,
            };
            let worth_it = closed && !skipped && self.private && !is_silent(&silent, SIGNED_HOST);
            if let Some(on) = on.filter(|_| worth_it && want.use_ == FileUse::Attachment) {
                let (repo, url) = (self.ctx.repo.clone(), want.url.clone());
                let signed = match self.ask(|p| p.signed_upload(&repo, &on, &url)) {
                    Ok(signed) => signed,
                    // The item is gone or hidden: the link stays.
                    Err(Halt::Forge(e)) if !crate::drain::stops_the_run(&e) => None,
                    Err(e) => {
                        self.flush(&mut group, index)?;
                        return Err(e);
                    }
                };
                if signed.is_some() {
                    let again = Want {
                        signed_at: signed,
                        ..want.clone()
                    };
                    got = self.fetch(&again, version.as_deref(), used, &mut group);
                }
            }
            let got = match got {
                Ok(got) => {
                    if let Some(host) = self.asked.as_ref().filter(|h| !is_silent(&silent, h)) {
                        silent.remove(host);
                    }
                    dead = 0;
                    self.line.backoff.once_only(false);
                    got
                }
                // The host of this file does not answer: it alone, or the connection is gone.
                Err(Halt::Forge(ForgeError::Transport(why))) => {
                    self.line.backoff.worked();
                    if let Some(host) = self.asked.take() {
                        *silent.entry(host).or_default() += 1;
                    }
                    dead += 1;
                    if dead == DEAD_FILES_IN_A_ROW {
                        // The source answers: only the host of the files does not. The others get one
                        // try each, so the run ends today and says which are links.
                        let repo = self.ctx.repo.clone();
                        if self.ask(|p| p.repo(&repo)).is_err() {
                            self.flush(&mut group, index)?;
                            return Err(Halt::Forge(ForgeError::Transport(why)));
                        }
                    }
                    self.line.backoff.once_only(dead >= DEAD_FILES_IN_A_ROW);
                    Got::Link(LinkReason::Refused)
                }
                Err(e) => {
                    self.flush(&mut group, index)?;
                    return Err(e);
                }
            };
            let state = match got {
                Got::Content(content) => {
                    self.out.files_copied += 1;
                    self.out.bytes_copied += content.size;
                    if contents.insert(content.id.clone()) {
                        used = used.saturating_add(content.size);
                    }
                    Ok(content)
                }
                Got::Link(reason) => Err(reason),
            };
            let record = FileRecord {
                url: want.url,
                owner: want.owner,
                name: want.name,
                seq: old.as_ref().map_or(1, |o| o.seq + 1),
                state,
                announced: want.announced,
                version,
            };
            let same = old.is_some_and(|o| FileRecord { seq: record.seq, ..o } == record);
            if !same {
                group.records.push(record);
            }
            if group.records.len() >= FILES_AT_ONCE || group.bytes >= BLOCK {
                self.flush(&mut group, index)?;
            }
            self.watch.tell(&Event::Files {
                done: done + 1,
                total,
                bytes: self.out.bytes_copied,
            });
        }
        self.flush(&mut group, index)
    }

    /// Whether the record says all there is to say about the file now.
    fn settled(&self, old: &FileRecord, want: &Want, version: Option<&str>, used: u64) -> bool {
        let replaced = (version.is_some() && old.version.as_deref() != version)
            || (want.announced.is_some() && old.announced.is_some() && want.announced != old.announced);
        if replaced {
            return false;
        }
        match &old.state {
            Ok(_) => true,
            Err(LinkReason::Ask) => self.must_ask(want, old.announced.unwrap_or(u64::MAX)),
            Err(LinkReason::OverCap) => old
                .announced
                .is_some_and(|size| used.saturating_add(size) > self.options.files.cap),
            Err(LinkReason::Gone) => !want.listed,
            Err(reason) => !reason.try_again(),
        }
    }

    fn must_ask(&self, want: &Want, size: u64) -> bool {
        size > self.options.files.ask_over && !self.options.files.approved.contains(&want.url)
    }

    /// The reason a file of this size is not copied.
    fn too_much(&self, want: &Want, size: u64, taken: u64) -> Option<LinkReason> {
        if size.div_ceil(BLOCK as u64) > MAX_BLOCKS as u64 {
            Some(LinkReason::TooBig)
        } else if self.must_ask(want, size) {
            Some(LinkReason::Ask)
        } else if taken.saturating_add(size) > self.options.files.cap {
            Some(LinkReason::OverCap)
        } else {
            None
        }
    }

    /// Keeps the blocks, then the records that name them.
    fn flush(&mut self, group: &mut Group, index: &mut FileIndex) -> Result<(), Halt> {
        let mut taken = std::mem::take(group);
        // A host also says 404 when the account may not see the repository any more. "Gone" is only
        // written while the repository itself is there.
        let gone = |r: &FileRecord| matches!(r.state, Err(LinkReason::Gone));
        let mut lost = None;
        if taken.records.iter().any(gone) {
            let repo = self.ctx.repo.clone();
            if let Err(e) = self.ask(|p| p.repo(&repo)) {
                taken.records.retain(|r| !gone(r));
                lost = Some(e);
            }
        }
        if !taken.blocks.is_empty() {
            let blocks: Vec<&[u8]> = taken.blocks.iter().map(Vec::as_slice).collect();
            self.store.put_blocks(&blocks, self.hasher)?;
        }
        if !taken.records.is_empty() {
            self.store.save_files(&taken.records, self.hasher)?;
            for record in taken.records {
                index.files.insert(record.url.clone(), record);
            }
        }
        lost.map_or(Ok(()), Err)
    }

    /// Asks for a part of the file: through the API where it serves the address, else at the address.
    fn part(&mut self, want: &Want, from: u64) -> Result<Result<ApiReply, LinkReason>, Halt> {
        let to = from + BLOCK as u64 - 1;
        let mut renewals = 0;
        loop {
            if !self.watch.go_on() {
                return Err(Halt::Forge(ForgeError::Cancelled));
            }
            if want.use_ == FileUse::Release {
                self.know_the_releases()?;
            }
            let repo = self.ctx.repo.clone();
            let mut provider = self.line.take_provider()?;
            let home = provider.file_home(&want.url);
            let through_api = provider.api_file(&repo, home.as_ref().unwrap_or(&want.url), from, to);
            self.line.provider = Some(provider);
            // An older GitLab has no call for uploads: its 404 is no word on the file.
            let no_word = want.use_ == FileUse::Attachment && matches!(through_api, Some(Err(ForgeError::NotFound)));
            let mut by_account = through_api.is_some();
            let answer = match through_api.filter(|_| !no_word) {
                Some(answer) => answer,
                None => {
                    let at = want.signed_at.as_ref().or(home.as_ref()).unwrap_or(&want.url);
                    let place = place_of(self.ctx.forge, &self.ctx.host, &self.ctx.repo, at, want.use_);
                    let Some(place) = place else {
                        // On another host it is no file of the source. On the account's own it is one
                        // that this version cannot get.
                        let own = is_on_host(&self.ctx.host, at);
                        return Ok(Err(if own { LinkReason::Refused } else { LinkReason::Elsewhere }));
                    };
                    by_account = place.signed;
                    self.at_place(&place, from, to)
                }
            };
            let error = match answer {
                Ok(reply) => {
                    self.line.worked();
                    // Anything but the bytes (a redirect a door did not follow) is no file.
                    return Ok(if reply.is_success() { Ok(reply) } else { Err(LinkReason::Refused) });
                }
                Err(e) => e,
            };
            match error {
                ForgeError::NotFound | ForgeError::Status { status: 410, .. } => {
                    let hidden = !by_account && self.private && want.use_ != FileUse::Avatar;
                    return Ok(Err(if hidden { LinkReason::Hidden } else { LinkReason::Gone }));
                }
                // An empty file has no first byte to send.
                ForgeError::Status { status: 416, .. } if from == 0 && want.announced == Some(0) => {
                    return Ok(Ok(ApiReply {
                        status: 200,
                        ..ApiReply::default()
                    }))
                }
                ForgeError::Forbidden { .. } | ForgeError::SsoRequired { .. } => return Ok(Err(LinkReason::Refused)),
                ForgeError::Unauthorized if renewals > 0 || !by_account => return Ok(Err(LinkReason::Refused)),
                other => {
                    renewals += u32::from(other == ForgeError::Unauthorized);
                    if self.line.pause(&other) {
                        continue;
                    }
                    return match other {
                        ForgeError::Status { status: 500..=599, .. } => {
                            self.line.backoff.worked();
                            Ok(Err(LinkReason::Refused))
                        }
                        ForgeError::Status { .. } | ForgeError::Limit(_) | ForgeError::Parse(_) => {
                            Ok(Err(LinkReason::Refused))
                        }
                        other => Err(Halt::Forge(other)),
                    };
                }
            }
        }
    }

    fn at_place(&mut self, place: &Place, from: u64, to: u64) -> Result<ApiReply, ForgeError> {
        if self.doors_of != self.line.opened {
            self.doors.clear();
            self.doors_of = self.line.opened;
        }
        self.asked = Some(place.host.clone());
        let key = (place.host.clone(), place.signed);
        if !self.doors.contains_key(&key) {
            let door = self.line.source.file_door(&place.host, place.signed)?;
            self.doors.insert(key.clone(), door);
        }
        let door = self
            .doors
            .get(&key)
            .ok_or_else(|| ForgeError::Limit(String::from("no door to this host")))?;
        let reply = door.send(&part_request(&place.path, from, to))?;
        match classify(&reply) {
            Some(error) => Err(error),
            None => Ok(reply),
        }
    }

    /// Reads a file: its blocks go into `group` (a small file) or straight into the store (a big one).
    fn fetch(&mut self, want: &Want, version: Option<&str>, used: u64, group: &mut Group) -> Result<Got, Halt> {
        if let Some(reason) = want.announced.and_then(|size| self.too_much(want, size, used.saturating_add(self.unfinished))) {
            return Ok(Got::Link(reason));
        }
        // A file that was replaced while it was read starts again, once.
        for _ in 0..2 {
            match self.fetch_once(want, version, used, group)? {
                Some(Got::Link(LinkReason::Damaged)) => {
                    // The blocks that are remembered belong to what was wrong: the next run must begin
                    // anew, or it ends here each time.
                    if let Some(part) = self.store.partial(&want.url, self.hasher)?.filter(|p| !p.blocks.is_empty()) {
                        let none = Partial {
                            seq: part.seq + 1,
                            ..Partial::default()
                        };
                        self.store.save_partial(&want.url, &none, self.hasher)?;
                    }
                    return Ok(Got::Link(LinkReason::Damaged));
                }
                Some(got) => return Ok(got),
                None => continue,
            }
        }
        Ok(Got::Link(LinkReason::Damaged))
    }

    /// `None`: the host has another file at the address now than the one the first blocks are of.
    fn fetch_once(&mut self, want: &Want, version: Option<&str>, used: u64, group: &mut Group) -> Result<Option<Got>, Halt> {
        let mut whole = Whole::new();
        let mut check = version
            .and_then(|v| v.strip_prefix("sha256:"))
            .map(|hex| (hex.to_ascii_lowercase(), azul_crypto::hash::Hasher::new(azul_crypto::hash::HashAlg::Sha256)));
        let mut blocks = Vec::new();
        let mut waiting: Vec<Vec<u8>> = Vec::new();
        let mut etag: Option<String> = None;
        let mut total: Option<u64> = None;
        let mut seq = 0;
        // What this file puts into the store counts as unfinished until the file is complete.
        let (before, mut put) = (self.unfinished, 0u64);
        // A big file of an earlier run: its blocks are read back, so the hash of the whole is right.
        if want.announced.is_none_or(|s| s > BLOCK as u64) {
            if let Some(part) = self.store.partial(&want.url, self.hasher)? {
                seq = part.seq;
                for id in &part.blocks {
                    let Ok(bytes) = self.store.block(id, self.hasher) else {
                        whole = Whole::new();
                        blocks.clear();
                        break;
                    };
                    whole.update(&bytes);
                    blocks.push(id.clone());
                }
                if !blocks.is_empty() {
                    if let Some((_, sha)) = &mut check {
                        for id in &blocks {
                            sha.update(&self.store.block(id, self.hasher)?);
                        }
                    }
                    etag = Some(part.etag);
                    total = Some(part.total);
                }
            }
        }
        let resumed = !blocks.is_empty();
        let mut at = (blocks.len() * BLOCK) as u64;
        loop {
            if total.is_some_and(|t| at >= t) {
                break;
            }
            let reply = match self.part(want, at)? {
                Ok(reply) => reply,
                Err(LinkReason::Gone) if resumed => return Ok(Some(Got::Link(LinkReason::Gone))),
                Err(reason) => return Ok(Some(Got::Link(reason))),
            };
            if is_a_page(&reply, &want.name) {
                return Ok(Some(Got::Link(LinkReason::Refused)));
            }
            let (first, size) = if reply.status == 206 {
                match reply.header("content-range").and_then(content_range) {
                    Some(range) => range,
                    None => return Ok(Some(Got::Link(LinkReason::Damaged))),
                }
            } else {
                (0, reply.body.len() as u64)
            };
            let tag = tag_of(&reply);
            let other = etag.is_some() && tag != etag;
            if at > 0 && (first != at || other || total.is_some_and(|t| t != size)) {
                // The file behind the address was replaced: forget the first blocks.
                let none = Partial {
                    seq: seq + 1,
                    ..Partial::default()
                };
                self.store.save_partial(&want.url, &none, self.hasher)?;
                return Ok(None);
            }
            if first != at {
                return Ok(Some(Got::Link(LinkReason::Damaged)));
            }
            if want.announced.is_some_and(|a| a != size) && want.use_ == FileUse::Release {
                return Ok(Some(Got::Link(LinkReason::Damaged)));
            }
            // Its own blocks that are in the store already are a part of `size`.
            if let Some(reason) = self.too_much(want, size, used.saturating_add(before)) {
                return Ok(Some(Got::Link(reason)));
            }
            let expected = (size - at).min(BLOCK as u64);
            let whole_answer = reply.status != 206;
            if !whole_answer && reply.body.len() as u64 != expected {
                return Ok(Some(Got::Link(LinkReason::Damaged)));
            }
            total = Some(size);
            etag = tag;
            for block in reply.body.chunks(BLOCK) {
                whole.update(block);
                if let Some((_, sha)) = &mut check {
                    sha.update(block);
                }
                at += block.len() as u64;
                waiting.push(block.to_vec());
            }
            if waiting.len() >= BLOCKS_AT_ONCE {
                let slices: Vec<&[u8]> = waiting.iter().map(Vec::as_slice).collect();
                blocks.extend(self.store.put_blocks(&slices, self.hasher)?);
                put += slices.iter().map(|b| b.len() as u64).sum::<u64>();
                self.unfinished = before + put;
                waiting.clear();
                // Without a tag nobody can say later that the rest belongs to the same file.
                if let Some(etag) = &etag {
                    seq += 1;
                    let part = Partial {
                        seq,
                        etag: etag.clone(),
                        total: size,
                        blocks: blocks.clone(),
                    };
                    self.store.save_partial(&want.url, &part, self.hasher)?;
                }
            }
        }
        if let Some((wanted, sha)) = check {
            if hex(&sha.finalize().bytes) != wanted {
                return Ok(Some(Got::Link(LinkReason::Damaged)));
            }
        }
        for block in &waiting {
            blocks.push(crate::records::content_id(block, self.hasher).map_err(StoreError::from)?);
        }
        group.bytes += waiting.iter().map(Vec::len).sum::<usize>();
        group.blocks.append(&mut waiting);
        let (id, size) = whole.finish();
        self.unfinished = before;
        Ok(Some(Got::Content(Content { id, size, blocks })))
    }
}

/// Files that wait to be kept together.
#[derive(Default)]
struct Group {
    blocks: Vec<Vec<u8>>,
    bytes: usize,
    records: Vec<FileRecord>,
}

fn part(state: &mut RepoState, kind: ItemKind) -> &mut DrainState {
    match kind {
        ItemKind::Issue => &mut state.issues,
        ItemKind::Change => &mut state.changes,
    }
}

/// What names this version of the file: its tag, or its time where the server has no tags (a release
/// file of Forgejo). A weak tag cannot name bytes.
fn tag_of(reply: &ApiReply) -> Option<String> {
    reply
        .header("etag")
        .filter(|e| !e.starts_with("W/"))
        .or_else(|| reply.header("last-modified"))
        .map(str::to_string)
}

fn cut_short(what: &str) -> Halt {
    Halt::Forge(ForgeError::Limit(format!("the list of {what} is longer than this run reads")))
}

/// A web page where a file should be: the host asks for a sign-in instead of saying no.
fn is_a_page(reply: &ApiReply, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    reply
        .header("content-type")
        .is_some_and(|t| t.trim_start().to_ascii_lowercase().starts_with("text/html"))
        && reply.header("content-disposition").is_none()
        && ![".html", ".htm", ".xhtml"].iter().any(|e| lower.ends_with(e))
}

/// The first byte and the full size of `bytes 0-9/1008`.
fn content_range(text: &str) -> Option<(u64, u64)> {
    let (range, total) = text.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (first, _) = range.split_once('-')?;
    Some((first.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// The entities of the set with a number, issues first, by number.
fn entities_in_order(set: &PackSet) -> Vec<(u64, Entity)> {
    let mut all: Vec<(bool, u64, Entity)> = set
        .entities()
        .iter()
        .filter_map(|id| fold(set, id))
        .filter(|e| !e.deleted)
        .filter_map(|e| e.number.map(|n| (e.kind == EntityKind::Pull, n, e)))
        .collect();
    all.sort_by_key(|(pull, number, _)| (*pull, *number));
    all.into_iter().map(|(_, number, e)| (number, e)).collect()
}

/// Every text of an item in a fixed order.
fn texts_of(entity: &Entity) -> Vec<&str> {
    let mut out = vec![entity.body.as_str()];
    out.extend(entity.comments.iter().filter(|c| !c.deleted).map(|c| c.body.as_str()));
    out.extend(entity.reviews.iter().filter(|r| !r.deleted).map(|r| r.body.as_str()));
    for thread in &entity.threads {
        out.extend(thread.comments.iter().filter(|c| !c.deleted).map(|c| c.body.as_str()));
    }
    out
}

/// Keeps a part of a drain: the packs, the people that are new or changed, the pictures to get, and
/// last the place in the list, which says that the rest is there.
#[allow(clippy::too_many_arguments)]
fn keep<R: ShardRepo>(
    store: &mut ShardStore<R>,
    hasher: &dyn PackHasher,
    ctx: &DrainContext,
    watch: &dyn Watch,
    packs: &[Sealed],
    people: &[Person],
    state: &RepoState,
    kind: ItemKind,
    book: &mut IdentityBook,
    index: &mut FileIndex,
    avatars: bool,
    saved_at: &mut u64,
) -> Result<(), StoreError> {
    store.append(packs)?;
    let of_kind = match kind {
        ItemKind::Issue => &state.issues,
        ItemKind::Change => &state.changes,
    };
    // The forge's time, not the clock, so that two runs write the same record.
    let newest = of_kind.resume.map(|r| r.high).or(of_kind.watermark).unwrap_or(0);
    let at = u64::try_from(newest).unwrap_or(0);
    let mut fresh = Vec::new();
    let mut pictures = Vec::new();
    for person in people {
        let (identity, _) = Identity::from_person(person, &ctx.host, at).capped();
        let known = book.get(&identity.id).is_some_and(|have| {
            (have.kind, &have.login, &have.name) == (identity.kind, &identity.login, &identity.name)
        });
        if !known {
            book.people.insert(identity.id.clone(), identity.clone());
            fresh.push(identity);
        }
        let place = person
            .avatar
            .as_deref()
            .filter(|_| avatars)
            .and_then(|url| place_of(ctx.forge, &ctx.host, &ctx.repo, url, FileUse::Avatar));
        if let Some(place) = place.filter(|p| index.get(&p.url).is_none()) {
            let record = FileRecord {
                name: name_in(&place.url),
                url: place.url,
                owner: Owner::Person(person.id.clone()),
                seq: 1,
                state: Err(LinkReason::NotYet),
                announced: None,
                version: None,
            };
            index.files.insert(record.url.clone(), record.clone());
            pictures.push(record);
        }
    }
    store.save_identities(&fresh, hasher)?;
    store.save_files(&pictures, hasher)?;
    // The newest state is the one with the highest time. Two saves in one millisecond, or a clock
    // that was set back, must not let an older place win.
    *saved_at = u64::try_from(watch.now_ms()).unwrap_or(0).max(saved_at.saturating_add(1));
    let state = SourceState {
        issues: state.issues.clone(),
        changes: state.changes.clone(),
        at_ms: *saved_at,
    };
    store.save_source_state(&source_key(ctx), &state, hasher)?;
    Ok(())
}

#[cfg(test)]
#[path = "migrate_run_test.rs"]
mod migrate_run_test;
