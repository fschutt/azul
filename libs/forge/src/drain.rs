//! The drain: copies the issues, pull requests, comments, reviews and code threads of a forge into
//! op packs ([`crate::ops`]), through the neutral [`Provider`]. It does not care which forge
//! answers. GitHub first; GitLab fills the same records.
//!
//! WHAT IS ONE RECORD. Two devices that drain the same forge must not end with two copies of one
//! comment. A pack's id is the hash of its bytes, so a pack that holds something the forge can
//! change (a title, a body, a label) would be a new pack after every edit. So every imported thing
//! is written in two parts:
//!
//! - its BIRTH: a pack with only what never changes (who, when, which number, the forge's own id,
//!   and for a thread the commit and lines of the first comment). The same forge record always
//!   gives the same birth pack, byte for byte, on every device and on every run.
//! - its CONTENT: ONE pack per issue (the "content pack") with the things that change: title,
//!   description, state, labels, assignees, milestone, lock, branches, and the text of every
//!   comment, review and thread. They are last-writer-wins or add-wins sets, so a copy of a content
//!   pack that two devices made at different times is harmless: the fold takes the later one.
//!
//! A second drain finds the births (they are in the set already) and writes a content pack only for
//! what differs from what the set says now. A run with no change on the forge writes nothing.
//!
//! The forge is the truth while the drain runs ("mirror"): a label removed on the forge is removed
//! here by a remove op that names the packs it saw as its parents. When the user leaves the forge
//! the drain simply stops.
//!
//! What the forge does not say is not invented: reactions come as counts without who (not
//! imported), edit history is not there (only the text now), a review a person has not submitted
//! is theirs alone (not imported).
//!
//! Limits: a run reads at most [`MAX_PAGES`] pages of each list (100 items a page) unless the
//! caller raises it. A longer list is cut with a [`crate::limits::Note`]. A failing item does not
//! stop the run; a rate limit does, and the run says where to start again ([`DrainState`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::algs::HashId;
use crate::error::ForgeError;
use crate::fold::{fold, Entity, PackSet};
use crate::http::RateState;
use crate::limits::{cap_text, Notes, MAX_BODY_LEN, MAX_KEY_ID_LEN, MAX_PAGES, MAX_TITLE_LEN};
use crate::model::{
    display_ref, Comment, ForgeKind, Item, ItemKind, ItemState, Review, ReviewState, Thread, User,
};
use crate::ops::{
    next_lamport, seal, EntityKind, Op, OpRef, OpsError, Pack, PackHasher, Sealed, Source, Target,
    MAX_NAME_LEN,
};
use crate::provider::{ItemFilter, Provider, RepoPath, SortBy, StateFilter};

/// Which repository of which forge is read.
#[derive(Debug, Clone)]
pub struct DrainContext {
    pub forge: ForgeKind,
    pub host: String,
    pub repo: RepoPath,
}

impl DrainContext {
    #[must_use]
    pub fn new(forge: ForgeKind, host: &str, repo: RepoPath) -> Self {
        DrainContext {
            forge,
            host: host.to_string(),
            repo,
        }
    }

    fn forge_name(&self) -> &'static str {
        match self.forge {
            ForgeKind::Github => "github",
            ForgeKind::Gitlab => "gitlab",
            ForgeKind::Forgejo => "forgejo",
            ForgeKind::Bitbucket => "bitbucket",
        }
    }

    /// The forge's name for an item: `acme/payments-api#431` (`!7` for a GitLab merge request).
    #[must_use]
    pub fn key(&self, kind: ItemKind, number: u64) -> String {
        format!(
            "{}{}",
            self.repo.full(),
            display_ref(self.forge, kind, number)
        )
    }

    fn source(&self, remote_id: String, at: i64) -> Source {
        Source {
            forge: self.forge_name().to_string(),
            host: self.host.clone(),
            remote_id,
            updated_at: ms(at),
        }
    }

    /// The identity that writes content packs: "the forge says so".
    #[must_use]
    pub fn forge_identity(&self) -> String {
        format!("import:{}:forge", self.host)
    }
}

/// The person behind an identity id, as the forge named them. The identities ref keeps these
/// (login, display name; never an email).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    pub login: String,
    pub name: Option<String>,
    pub bot: bool,
    /// Where the forge keeps their picture.
    pub avatar: Option<String>,
}

/// What the forge says about one item.
#[derive(Debug, Clone, Copy)]
pub struct ItemRecord<'a> {
    pub item: &'a Item,
    pub comments: &'a [Comment],
    pub reviews: &'a [Review],
    pub threads: &'a [Thread],
}

/// What one item needs: the packs the set does not have yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemPlan {
    /// The entity id (the id of the birth pack of the item).
    pub entity: HashId,
    /// The entity is not in the set yet.
    pub created: bool,
    pub packs: Vec<Sealed>,
    pub people: Vec<Person>,
    pub notes: Notes,
}

fn ms(t: i64) -> u64 {
    u64::try_from(t).unwrap_or(0)
}

fn fit(text: &str, max: usize) -> String {
    cap_text(text, max).0
}

/// The identity id of a person: `import:<host>:<numeric id>`, or the login when the forge gave no
/// id, or `ghost` for an account that is gone.
#[must_use]
pub fn identity(host: &str, user: Option<&User>) -> String {
    let tail = match user {
        Some(u) => {
            u.id.as_deref()
                .filter(|id| !id.is_empty())
                .unwrap_or(u.login.as_str())
        }
        None => "ghost",
    };
    fit(&format!("import:{host}:{tail}"), MAX_KEY_ID_LEN)
}

struct Planner<'a> {
    ctx: &'a DrainContext,
    set: &'a PackSet,
    hasher: &'a dyn PackHasher,
    out: Vec<Sealed>,
    ids: BTreeSet<HashId>,
    people: BTreeMap<String, Person>,
    notes: Notes,
}

/// A birth of a comment, a reply, a review or a thread.
struct Birth<'b> {
    kind: EntityKind,
    entity: &'b HashId,
    parent: &'b HashId,
    parent_lamport: u64,
    remote: String,
    author: Option<&'b User>,
    at: i64,
    op: Op,
}

impl Planner<'_> {
    fn person(&mut self, user: Option<&User>) -> String {
        let id = identity(&self.ctx.host, user);
        if !self.people.contains_key(&id) {
            let person = match user {
                Some(u) => Person {
                    id: id.clone(),
                    login: u.login.clone(),
                    name: u.name.clone(),
                    bot: u.bot,
                    avatar: u.avatar_url.clone(),
                },
                None => Person {
                    id: id.clone(),
                    login: String::from("ghost"),
                    name: None,
                    bot: false,
                    avatar: None,
                },
            };
            self.people.insert(id.clone(), person);
        }
        id
    }

    /// Seals a pack and keeps it when the set does not have it. Returns its id and clock.
    fn born(&mut self, pack: Pack) -> Result<(HashId, u64), OpsError> {
        let (pack, notes) = pack.capped();
        self.notes.0.extend(notes.0);
        let lamport = pack.lamport;
        let sealed = seal(pack, self.hasher, None)?;
        let id = sealed.id.clone();
        if self.set.get(&id).is_none() && self.ids.insert(id.clone()) {
            self.out.push(sealed);
        }
        Ok((id, lamport))
    }

    fn birth(&mut self, b: Birth<'_>) -> Result<(OpRef, u64), OpsError> {
        let who = self.person(b.author);
        let pack = Pack {
            kind: b.kind,
            entity: Some(b.entity.clone()),
            author: who,
            lamport: next_lamport(b.parent_lamport, ms(b.at)),
            parents: vec![b.parent.clone()],
            ops: vec![b.op],
            source: Some(self.ctx.source(b.remote, b.at)),
        };
        let (id, lamport) = self.born(pack)?;
        Ok((OpRef { pack: id, index: 0 }, lamport))
    }

    fn comment_birth(
        &mut self,
        shape: &Shape<'_>,
        remote: String,
        c: &Comment,
        reply_to: Option<OpRef>,
    ) -> Result<(OpRef, u64), OpsError> {
        self.birth(Birth {
            kind: shape.kind,
            entity: shape.entity,
            parent: shape.parent,
            parent_lamport: shape.parent_lamport,
            remote,
            author: c.author.as_ref(),
            at: c.created_at,
            op: Op::Comment {
                body: String::new(),
                reply_to,
            },
        })
    }
}

/// Where the births of one item hang.
struct Shape<'b> {
    kind: EntityKind,
    entity: &'b HashId,
    parent: &'b HashId,
    parent_lamport: u64,
}

/// A thread with the refs of its births.
struct ThreadParts<'r> {
    thread: &'r Thread,
    id: OpRef,
    replies: Vec<(&'r Comment, OpRef)>,
}

/// Whether a head is only a birth: written by the drain, with nothing a later remove could cover.
fn is_birth(pack: &Pack) -> bool {
    pack.source.is_some()
        && pack.ops.iter().all(|op| {
            matches!(
                op,
                Op::Create { .. } | Op::Comment { .. } | Op::Review { .. } | Op::Thread { .. }
            )
        })
}

/// Reads what the set would say now for each text the drain writes, and what the forge says.
struct Diff<'e> {
    existing: Option<&'e Entity>,
    ops: Vec<Op>,
    notes: Notes,
}

impl<'e> Diff<'e> {
    fn comment_text(&self, r: &OpRef) -> Option<(&'e str, bool)> {
        let e = self.existing?;
        e.comments
            .iter()
            .find(|c| &c.id == r)
            .map(|c| (c.body.as_str(), c.deleted))
    }

    fn thread_text(&self, thread: &OpRef, r: &OpRef) -> Option<(&'e str, bool)> {
        let e = self.existing?;
        e.threads
            .iter()
            .find(|t| &t.id == thread)?
            .comments
            .iter()
            .find(|c| &c.id == r)
            .map(|c| (c.body.as_str(), c.deleted))
    }

    fn review_text(&self, r: &OpRef) -> Option<(&'e str, bool)> {
        let e = self.existing?;
        e.reviews
            .iter()
            .find(|v| &v.id == r)
            .map(|v| (v.body.as_str(), v.deleted))
    }

    /// The text cut to its bound; the cut is noted.
    fn cap(&mut self, what: &'static str, text: &str, max: usize) -> String {
        let (cut, was_cut) = cap_text(text, max);
        if was_cut {
            self.notes.add(what, max as u64, text.len() as u64);
        }
        cut
    }

    /// An edit when the text in the set is not the text of the forge. A deleted record stays
    /// deleted: nothing to say.
    fn edit(&mut self, target: &OpRef, have: Option<(&str, bool)>, want: &str) {
        let want = self.cap("text", want, MAX_BODY_LEN);
        let (text, deleted) = have.unwrap_or(("", false));
        if !deleted && text != want {
            self.ops.push(Op::Edit {
                target: Target::Op(target.clone()),
                text: want,
            });
        }
    }
}

fn set_diff(have: &BTreeSet<String>, want: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    (
        want.difference(have).cloned().collect(),
        have.difference(want).cloned().collect(),
    )
}

impl Planner<'_> {
    fn plan(&mut self, rec: &ItemRecord<'_>) -> Result<(HashId, bool), OpsError> {
        let item = rec.item;
        let kind = if item.kind == ItemKind::Change {
            EntityKind::Pull
        } else {
            EntityKind::Issue
        };
        let key = self.ctx.key(item.kind, item.number);
        let author = self.person(item.author.as_ref());
        let (c_id, c_lamport) = self.born(birth_of(self.ctx, item, author))?;
        let existing: Option<Entity> = if self.set.get(&c_id).is_some() {
            fold(self.set, &c_id)
        } else {
            None
        };
        let created_now = existing.is_none();
        let shape = Shape {
            kind,
            entity: &c_id,
            parent: &c_id,
            parent_lamport: c_lamport,
        };
        let mut top = c_lamport;

        // The births.
        let mut comments: Vec<(&Comment, OpRef)> = Vec::new();
        for c in rec.comments {
            let (r, l) = self.comment_birth(&shape, format!("{key}/c{}", c.id), c, None)?;
            top = top.max(l);
            comments.push((c, r));
        }
        let mut reviews: Vec<(&Review, OpRef)> = Vec::new();
        for v in rec
            .reviews
            .iter()
            .filter(|v| v.state != ReviewState::Pending)
        {
            let at = v.submitted_at.unwrap_or(item.created_at);
            let (r, l) = self.birth(Birth {
                kind,
                entity: &c_id,
                parent: &c_id,
                parent_lamport: c_lamport,
                remote: format!("{key}/r{}", v.id),
                author: v.author.as_ref(),
                at,
                op: Op::Review {
                    state: v.state,
                    body: String::new(),
                    commit: v.commit.clone(),
                },
            })?;
            top = top.max(l);
            reviews.push((v, r));
        }
        let mut threads: Vec<ThreadParts<'_>> = Vec::new();
        for t in rec.threads {
            let anchor = t.origin.clone().or_else(|| t.anchor.clone());
            let (Some(anchor), Some(first)) = (anchor, t.comments.first()) else {
                // A discussion without a place in the code is a plain comment.
                for c in &t.comments {
                    let (r, l) =
                        self.comment_birth(&shape, format!("{key}/rc{}", c.id), c, None)?;
                    top = top.max(l);
                    comments.push((c, r));
                }
                continue;
            };
            let (tref, tl) = self.birth(Birth {
                kind,
                entity: &c_id,
                parent: &c_id,
                parent_lamport: c_lamport,
                remote: format!("{key}/rc{}", first.id),
                author: first.author.as_ref(),
                at: first.created_at,
                op: Op::Thread {
                    anchor,
                    body: String::new(),
                },
            })?;
            top = top.max(tl);
            let under = Shape {
                kind,
                entity: &c_id,
                parent: &tref.pack,
                parent_lamport: tl,
            };
            let mut replies = Vec::new();
            for r in t.comments.iter().skip(1) {
                let (rref, rl) =
                    self.comment_birth(&under, format!("{key}/rc{}", r.id), r, Some(tref.clone()))?;
                top = top.max(rl);
                replies.push((r, rref));
            }
            threads.push(ThreadParts {
                thread: t,
                id: tref,
                replies,
            });
        }

        if existing.as_ref().is_some_and(|e| e.deleted) {
            return Ok((c_id, created_now));
        }

        // The content pack: only what differs from what the set says now.
        let mut diff = Diff {
            existing: existing.as_ref(),
            ops: Vec::new(),
            notes: Notes::default(),
        };
        self.item_fields(&mut diff, item, kind);
        for (c, r) in &comments {
            let have = diff.comment_text(r);
            diff.edit(r, have, &c.body);
        }
        for (v, r) in &reviews {
            let have = diff.review_text(r);
            diff.edit(r, have, &v.body);
        }
        for t in &threads {
            if let Some(first) = t.thread.comments.first() {
                let have = diff.thread_text(&t.id, &t.id);
                diff.edit(&t.id, have, &first.body);
            }
            for (c, r) in &t.replies {
                let have = diff.thread_text(&t.id, r);
                diff.edit(r, have, &c.body);
            }
            if let Some(resolved) = t.thread.resolved {
                let now = existing
                    .as_ref()
                    .and_then(|e| e.threads.iter().find(|x| x.id == t.id))
                    .is_some_and(|x| x.resolved);
                if now != resolved {
                    diff.ops.push(Op::Resolve {
                        thread: t.id.clone(),
                        resolved,
                    });
                }
            }
        }
        self.notes.0.extend(diff.notes.0);
        if diff.ops.is_empty() {
            return Ok((c_id, created_now));
        }
        let mut parents: BTreeSet<HashId> = BTreeSet::new();
        if let Some(e) = &existing {
            top = top.max(e.lamport_max);
            for head in &e.heads {
                if self.set.get(head).is_some_and(|p| !is_birth(p)) {
                    parents.insert(head.clone());
                }
            }
        }
        if parents.is_empty() {
            parents.insert(c_id.clone());
        }
        let pack = Pack {
            kind,
            entity: Some(c_id.clone()),
            author: self.ctx.forge_identity(),
            lamport: next_lamport(top, ms(item.updated_at)),
            parents: parents.into_iter().collect(),
            ops: diff.ops,
            source: Some(self.ctx.source(key, item.updated_at)),
        };
        self.born(pack)?;
        Ok((c_id, created_now))
    }

    /// The fields of the item itself: the ops that bring the set to what the forge says.
    fn item_fields(&mut self, diff: &mut Diff<'_>, item: &Item, kind: EntityKind) {
        let e = diff.existing;
        let title = diff.cap("title", &item.title, MAX_TITLE_LEN);
        if e.map_or("", |e| e.title.as_str()) != title {
            diff.ops.push(Op::SetTitle(title));
        }
        let body = diff.cap("body", &item.body, MAX_BODY_LEN);
        if e.map_or("", |e| e.body.as_str()) != body {
            diff.ops.push(Op::Edit {
                target: Target::Body,
                text: body,
            });
        }
        if e.map_or(ItemState::Open, |e| e.state) != item.state {
            diff.ops.push(Op::SetState {
                state: item.state,
                reason: None,
            });
        }
        let want: BTreeSet<String> = item
            .labels
            .iter()
            .map(|l| fit(&l.name, MAX_NAME_LEN))
            .collect();
        let have = e.map(|e| e.labels.clone()).unwrap_or_default();
        let (add, remove) = set_diff(&have, &want);
        for name in add {
            diff.ops.push(Op::Label { name, add: true });
        }
        for name in remove {
            diff.ops.push(Op::Label { name, add: false });
        }
        let want: BTreeSet<String> = item
            .assignees
            .iter()
            .map(|u| self.person(Some(u)))
            .collect();
        let have = e.map(|e| e.assignees.clone()).unwrap_or_default();
        let (add, remove) = set_diff(&have, &want);
        for who in add {
            diff.ops.push(Op::Assignee { who, add: true });
        }
        for who in remove {
            diff.ops.push(Op::Assignee { who, add: false });
        }
        let milestone = item.milestone.as_ref().map(|m| fit(&m.title, MAX_NAME_LEN));
        if e.and_then(|e| e.milestone.clone()) != milestone {
            diff.ops.push(Op::Milestone(milestone));
        }
        if e.is_some_and(|e| e.locked) != item.locked {
            diff.ops.push(Op::Lock {
                locked: item.locked,
                reason: None,
            });
        }
        if kind == EntityKind::Pull {
            if let Some(change) = &item.change {
                let have = e.and_then(|e| e.pull.as_ref());
                let base = fit(&change.base.name, MAX_NAME_LEN);
                let head = fit(&change.head.name, MAX_NAME_LEN);
                if have.map_or(("", ""), |p| (p.base.as_str(), p.head.as_str()))
                    != (base.as_str(), head.as_str())
                {
                    diff.ops.push(Op::Branches { base, head });
                }
                let sha = fit(&change.head.sha, MAX_NAME_LEN);
                if !sha.is_empty() && have.and_then(|p| p.head_sha.as_deref()) != Some(sha.as_str())
                {
                    diff.ops.push(Op::Head(sha));
                }
                if have.is_some_and(|p| p.draft) != change.draft {
                    diff.ops.push(Op::Draft(change.draft));
                }
            }
        }
    }
}

/// The packs one item needs, given the packs the set already has. Pure: it reads the set and
/// writes nothing.
///
/// # Errors
///
/// A pack that could not be written (the hash is missing, for one).
pub fn plan_item(
    ctx: &DrainContext,
    rec: &ItemRecord<'_>,
    set: &PackSet,
    hasher: &dyn PackHasher,
) -> Result<ItemPlan, OpsError> {
    let mut planner = Planner {
        ctx,
        set,
        hasher,
        out: Vec::new(),
        ids: BTreeSet::new(),
        people: BTreeMap::new(),
        notes: Notes::default(),
    };
    let (entity, created) = planner.plan(rec)?;
    Ok(ItemPlan {
        entity,
        created,
        packs: planner.out,
        people: planner.people.into_values().collect(),
        notes: planner.notes,
    })
}

/// Where a run left off. `watermark`: everything updated up to then is in the set. `resume`: a run
/// that stopped half way (a rate limit) has done the items updated after `cursor` up to `high`; the
/// next run does the rest and then moves the watermark to `high`. `retry`: the numbers of items
/// that failed and are tried again first (they do not hold the watermark back).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DrainState {
    pub watermark: Option<i64>,
    pub resume: Option<Resume>,
    pub retry: Vec<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resume {
    pub high: i64,
    pub cursor: i64,
}

#[derive(Debug, Clone)]
pub struct DrainOptions {
    pub state: DrainState,
    /// The most items one run copies (the rest waits for the next run).
    pub max_items: usize,
    /// The most list pages one run reads.
    pub max_pages: usize,
}

impl Default for DrainOptions {
    fn default() -> Self {
        DrainOptions {
            state: DrainState::default(),
            max_items: 100_000,
            max_pages: MAX_PAGES,
        }
    }
}

/// An item that could not be copied, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub number: u64,
    pub key: String,
    pub code: &'static str,
}

/// What one run did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrainReport {
    /// Items copied or checked.
    pub items: usize,
    /// Entities that were not in the set before.
    pub created: usize,
    /// Items the state said were done already.
    pub skipped: usize,
    /// The new packs, in the order they were made. They are in the set already.
    pub packs: Vec<Sealed>,
    pub people: Vec<Person>,
    pub failed: Vec<Failure>,
    /// A limit that stopped the run (the hourly quota, a lost connection).
    pub stopped: Option<ForgeError>,
    /// The state to keep: the watermark moved when the run finished, `resume` set when it did not.
    pub state: DrainState,
    pub notes: Notes,
}

pub(crate) fn stops_the_run(e: &ForgeError) -> bool {
    matches!(
        e,
        ForgeError::RateLimited { .. }
            | ForgeError::Unauthorized
            | ForgeError::Transport(_)
            | ForgeError::Cancelled
            | ForgeError::SsoRequired { .. }
    )
}

fn pages<T>(
    mut get: impl FnMut(u32) -> Result<crate::provider::Page<T>, ForgeError>,
    max: usize,
    notes: &mut Notes,
    what: &'static str,
) -> Result<Vec<T>, ForgeError> {
    let mut all = Vec::new();
    for page in 1..=u32::try_from(max).unwrap_or(u32::MAX) {
        let got = get(page)?;
        all.extend(got.items);
        if !got.has_next {
            return Ok(all);
        }
    }
    notes.add(what, max as u64, max as u64 + 1);
    Ok(all)
}

/// What a run hands over while it goes on: everything since the last hand-over, and where the next
/// run would start if this one ended here.
#[derive(Debug, Clone)]
pub struct Chunk {
    pub packs: Vec<Sealed>,
    pub people: Vec<Person>,
    /// Items this chunk copied or checked.
    pub items: usize,
    pub state: DrainState,
}

/// Where a run keeps its work before it is over: after every `every` items `save` gets a [`Chunk`].
/// A run that is killed loses at most the items since then. `save` says `false` to stop the run.
pub struct Saver<'a> {
    pub every: usize,
    pub save: &'a mut dyn FnMut(Chunk) -> bool,
}

/// What a run needs besides the provider: the repository, the hash, the page bound.
struct Run<'a> {
    ctx: &'a DrainContext,
    hasher: &'a dyn PackHasher,
    max_pages: usize,
}

/// Copies the items of one kind (issues, or pull requests) into `set`, newest update first, and
/// reports what it wrote. It first tries again the items that failed last time, stops at the
/// watermark, skips what an unfinished earlier run did, and goes on past an item that fails. A rate
/// limit stops it with the state to start again from.
pub fn drain(
    provider: &mut dyn Provider,
    ctx: &DrainContext,
    kind: ItemKind,
    set: &mut PackSet,
    hasher: &dyn PackHasher,
    options: &DrainOptions,
) -> DrainReport {
    drain_saving(provider, ctx, kind, set, hasher, options, None)
}

/// [`drain`] with a [`Saver`]: what was handed over is not in the report's `packs` and `people`
/// again.
pub fn drain_saving(
    provider: &mut dyn Provider,
    ctx: &DrainContext,
    kind: ItemKind,
    set: &mut PackSet,
    hasher: &dyn PackHasher,
    options: &DrainOptions,
    mut saver: Option<Saver<'_>>,
) -> DrainReport {
    let run = Run {
        ctx,
        hasher,
        max_pages: options.max_pages,
    };
    let mut report = DrainReport::default();
    let mut people: BTreeMap<String, Person> = BTreeMap::new();
    let old = &options.state;
    let mut stopped = false;

    // What failed last time goes first.
    let mut retry_left: Vec<u64> = Vec::new();
    // Not there any more, if the list of the items is: without access nothing is there.
    let mut deleted: Vec<u64> = Vec::new();
    let mut listed = false;
    // What this run has read already, as of which update.
    let mut just_read: BTreeMap<u64, i64> = BTreeMap::new();
    for (i, number) in old.retry.iter().enumerate() {
        match provider.item(&ctx.repo, kind, *number) {
            Ok(item) => {
                stopped = !run.take(provider, kind, &item, set, &mut report, &mut people);
                if stopped {
                    // The item that met the limit was not copied: it stays on the list too.
                    retry_left.extend(old.retry.iter().skip(i).copied());
                    break;
                }
                just_read.insert(*number, item.updated_at);
            }
            Err(e) if stops_the_run(&e) => {
                report.stopped = Some(e);
                stopped = true;
                retry_left.extend(old.retry.iter().skip(i).copied());
                break;
            }
            // It was deleted on the source since: nothing is left to read.
            Err(ForgeError::NotFound | ForgeError::Status { status: 410, .. }) => {
                deleted.push(*number);
            }
            Err(e) => report.failed.push(Failure {
                number: *number,
                key: ctx.key(kind, *number),
                code: e.code(),
            }),
        }
    }

    let filter = ItemFilter {
        state: StateFilter::All,
        sort: SortBy::Updated,
        ..ItemFilter::default()
    };
    let mut high: Option<i64> = old.resume.map(|r| r.high);
    let mut cursor: Option<i64> = old.resume.map(|r| r.cursor);
    // Items newer than the newest of the run this one goes on from. While they are read, the place to
    // start again is still the old one: a range that reaches up to them would call them done.
    let mut newer = old.resume.is_some();
    let place = |newer: bool, high: Option<i64>, cursor: Option<i64>| match (high, cursor) {
        (Some(high), Some(cursor)) if !newer => Some(Resume { high, cursor }),
        _ => old.resume,
    };
    let mut finished = !stopped;
    let mut saved_items = 0;
    'pages: for page in 1..=u32::try_from(options.max_pages).unwrap_or(u32::MAX) {
        if stopped {
            break;
        }
        let list = match provider.items(&ctx.repo, kind, &filter, page) {
            Ok(list) => list,
            Err(e) => {
                report.stopped = Some(e);
                finished = false;
                break;
            }
        };
        listed = true;
        for summary in &list.items {
            let updated = summary.updated_at;
            if old.watermark.is_some_and(|w| updated <= w) {
                break 'pages;
            }
            high = Some(high.map_or(updated, |h| h.max(updated)));
            if let Some(r) = old.resume {
                newer = newer && updated > r.high;
                // Of the newer items, and of those of the two edges' own moments, the set knows.
                let done = if newer || updated == r.high || updated == r.cursor {
                    in_the_set(ctx, summary, set, hasher)
                } else {
                    updated > r.cursor
                };
                if done {
                    report.skipped += 1;
                    continue;
                }
            }
            if just_read.get(&summary.number) == Some(&updated)
                && !report.failed.iter().any(|f| f.number == summary.number)
            {
                report.skipped += 1;
                cursor = Some(cursor.map_or(updated, |c| c.min(updated)));
                continue;
            }
            if report.items >= options.max_items {
                report
                    .notes
                    .add("items", options.max_items as u64, report.items as u64 + 1);
                finished = false;
                break 'pages;
            }
            if !run.take(provider, kind, summary, set, &mut report, &mut people) {
                finished = false;
                break 'pages;
            }
            cursor = Some(cursor.map_or(updated, |c| c.min(updated)));
            if let Some(s) = &mut saver {
                if report.items - saved_items >= s.every.max(1) {
                    let mut retry: BTreeSet<u64> = retry_left.iter().copied().collect();
                    retry.extend(report.failed.iter().map(|f| f.number));
                    if retry.len() > crate::sources::MAX_RETRY {
                        // A state cannot name them all, so no state may say how far this run came.
                        report.stopped = Some(ForgeError::Limit(String::from("too many items cannot be read")));
                        finished = false;
                        break 'pages;
                    }
                    let chunk = Chunk {
                        packs: std::mem::take(&mut report.packs),
                        people: std::mem::take(&mut people).into_values().collect(),
                        items: report.items - saved_items,
                        state: DrainState {
                            watermark: old.watermark,
                            resume: place(newer, high, cursor),
                            retry: retry.into_iter().collect(),
                        },
                    };
                    saved_items = report.items;
                    if !(s.save)(chunk) {
                        report.stopped = Some(ForgeError::Cancelled);
                        finished = false;
                        break 'pages;
                    }
                }
            }
        }
        if !list.has_next {
            break;
        }
        if page as usize == options.max_pages {
            report.notes.add(
                "pages",
                options.max_pages as u64,
                options.max_pages as u64 + 1,
            );
            finished = false;
        }
    }
    report.people = people.into_values().collect();
    if listed {
        if !deleted.is_empty() {
            report.notes.add("items deleted on the source", 0, deleted.len() as u64);
        }
    } else {
        retry_left.extend(deleted);
    }
    let mut retry: BTreeSet<u64> = retry_left.into_iter().collect();
    retry.extend(report.failed.iter().map(|f| f.number));
    let retry: Vec<u64> = retry.into_iter().collect();
    report.state = if finished {
        DrainState {
            watermark: [old.watermark, high].into_iter().flatten().max(),
            resume: None,
            retry,
        }
    } else {
        DrainState {
            watermark: old.watermark,
            resume: place(newer, high, cursor),
            retry,
        }
    };
    report
}

/// The birth of an item: who, when and which number, nothing that can change.
fn birth_of(ctx: &DrainContext, item: &Item, author: String) -> Pack {
    let key = ctx.key(item.kind, item.number);
    Pack {
        kind: if item.kind == ItemKind::Change {
            EntityKind::Pull
        } else {
            EntityKind::Issue
        },
        entity: None,
        author,
        lamport: ms(item.created_at),
        parents: Vec::new(),
        ops: vec![Op::Create {
            title: String::new(),
            body: String::new(),
            number: Some(item.number),
            nonce: key.clone().into_bytes(),
            pull: None,
        }],
        source: Some(ctx.source(key, item.created_at)),
    }
}

/// The entity of `item`, when the set has it.
fn born_as(ctx: &DrainContext, item: &Item, set: &PackSet, hasher: &dyn PackHasher) -> Option<HashId> {
    let author = identity(&ctx.host, item.author.as_ref());
    let birth = seal(birth_of(ctx, item, author).capped().0, hasher, None).ok()?;
    set.get(&birth.id).map(|_| birth.id)
}

/// Whether the set has the content of `item` as of its last update. `false` when in doubt: the item
/// is then read once more, which writes nothing new.
pub(crate) fn in_the_set(ctx: &DrainContext, item: &Item, set: &PackSet, hasher: &dyn PackHasher) -> bool {
    let Some(birth) = born_as(ctx, item, set, hasher) else {
        return false;
    };
    fold(set, &birth).is_some_and(|entity| {
        entity.heads.iter().filter_map(|h| set.get(h)).any(|p| {
            !is_birth(p)
                && p.source
                    .as_ref()
                    .is_some_and(|s| s.updated_at == ms(item.updated_at))
        })
    })
}

impl Run<'_> {
    /// Reads one item completely, plans it and puts the packs in the set. `false` when the run
    /// must stop (a limit); an item that only fails is listed and the run goes on.
    fn take(
        &self,
        provider: &mut dyn Provider,
        kind: ItemKind,
        summary: &Item,
        set: &mut PackSet,
        report: &mut DrainReport,
        people: &mut BTreeMap<String, Person>,
    ) -> bool {
        let number = summary.number;
        let failure = |code: &'static str| Failure {
            number,
            key: self.ctx.key(kind, number),
            code,
        };
        match self.read(provider, kind, summary, set, &mut report.notes) {
            Ok(plan) => {
                report.items += 1;
                if plan.created {
                    report.created += 1;
                }
                report.notes.0.extend(plan.notes.0);
                for s in plan.packs {
                    set.insert(s.id.clone(), s.pack.clone());
                    report.packs.push(s);
                }
                for p in plan.people {
                    people.entry(p.id.clone()).or_insert(p);
                }
                true
            }
            Err(CopyError::Forge(e)) if stops_the_run(&e) => {
                report.stopped = Some(e);
                false
            }
            Err(CopyError::Forge(e)) => {
                report.failed.push(failure(e.code()));
                true
            }
            Err(CopyError::Ops(e)) => {
                report.failed.push(failure(e.code()));
                true
            }
        }
    }

    fn read(
        &self,
        provider: &mut dyn Provider,
        kind: ItemKind,
        summary: &Item,
        set: &PackSet,
        notes: &mut Notes,
    ) -> Result<ItemPlan, CopyError> {
        let ctx = self.ctx;
        let number = summary.number;
        let full;
        let item = if kind == ItemKind::Change {
            full = provider.item(&ctx.repo, kind, number)?;
            &full
        } else {
            summary
        };
        let comments = if item.comment_count == 0 {
            Vec::new()
        } else {
            pages(
                |p| provider.comments(&ctx.repo, kind, number, p),
                self.max_pages,
                notes,
                "comment pages",
            )?
        };
        let (reviews, threads) = if kind == ItemKind::Change {
            (
                provider.reviews(&ctx.repo, number)?,
                provider.threads(&ctx.repo, number)?,
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let rec = ItemRecord {
            item,
            comments: &comments,
            reviews: &reviews,
            threads: &threads,
        };
        Ok(plan_item(ctx, &rec, set, self.hasher)?)
    }
}

enum CopyError {
    Forge(ForgeError),
    Ops(OpsError),
}

impl From<ForgeError> for CopyError {
    fn from(e: ForgeError) -> Self {
        CopyError::Forge(e)
    }
}

impl From<OpsError> for CopyError {
    fn from(e: OpsError) -> Self {
        CopyError::Ops(e)
    }
}

/// Both kinds in a row: issues, then pull requests. The reports add up; `stopped` is the first
/// that stopped, and the two states are kept apart.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RepoDrain {
    pub issues: DrainReport,
    pub changes: DrainReport,
}

/// The state of a repository: one per kind (their update orders are separate).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepoState {
    pub issues: DrainState,
    pub changes: DrainState,
}

/// Drains the issues, then the pull requests (not when the issues stopped on a limit).
pub fn drain_repo(
    provider: &mut dyn Provider,
    ctx: &DrainContext,
    set: &mut PackSet,
    hasher: &dyn PackHasher,
    state: RepoState,
    options: &DrainOptions,
) -> RepoDrain {
    let mut opts = options.clone();
    opts.state = state.issues;
    let issues = drain(provider, ctx, ItemKind::Issue, set, hasher, &opts);
    if issues.stopped.as_ref().is_some_and(stops_the_run) {
        return RepoDrain {
            changes: DrainReport {
                state: state.changes,
                ..DrainReport::default()
            },
            issues,
        };
    }
    opts.state = state.changes;
    let changes = drain(provider, ctx, ItemKind::Change, set, hasher, &opts);
    RepoDrain { issues, changes }
}

/// What a run would read, counted from the list pages only (about one request per hundred items).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Survey {
    pub issues: u64,
    pub changes: u64,
    /// The comments of all items, as the lists say.
    pub comments: u64,
    /// Items with at least one comment.
    pub with_comments: u64,
    pub list_requests: u64,
    pub notes: Notes,
}

/// Counts the items of a repository without reading one: the dry run.
///
/// # Errors
///
/// The provider's error on a list page.
pub fn survey(
    provider: &mut dyn Provider,
    ctx: &DrainContext,
    max_pages: usize,
) -> Result<Survey, ForgeError> {
    let mut out = Survey::default();
    let filter = ItemFilter {
        state: StateFilter::All,
        ..ItemFilter::default()
    };
    for kind in [ItemKind::Issue, ItemKind::Change] {
        for page in 1..=u32::try_from(max_pages).unwrap_or(u32::MAX) {
            let list = provider.items(&ctx.repo, kind, &filter, page)?;
            out.list_requests += 1;
            for item in &list.items {
                if kind == ItemKind::Change {
                    out.changes += 1;
                } else {
                    out.issues += 1;
                }
                out.comments += u64::from(item.comment_count);
                out.with_comments += u64::from(item.comment_count > 0);
            }
            if !list.has_next {
                break;
            }
            if page as usize == max_pages {
                out.notes
                    .add("pages", max_pages as u64, max_pages as u64 + 1);
            }
        }
    }
    Ok(out)
}

/// What a run costs, in numbers the dry run shows (picture 14). The figures are estimates from the
/// counts: each pull request is read once more for its branches, its reviews and its threads;
/// comments come a hundred to a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Estimate {
    pub items: u64,
    pub requests: u64,
    /// Bytes read, roughly.
    pub bytes: u64,
    /// Seconds, at about three requests a second.
    pub seconds: u64,
    /// More requests than the hourly quota has left: the run will wait for the reset.
    pub over_quota: bool,
}

/// Roughly how many bytes one item, one comment and one request's overhead read.
const BYTES_PER_ITEM: u64 = 3 * 1024;
const BYTES_PER_COMMENT: u64 = 2 * 1024;
const REQUESTS_PER_SECOND: u64 = 3;

#[must_use]
pub fn estimate(survey: &Survey, rate: &RateState) -> Estimate {
    let comment_pages = survey.with_comments.max(survey.comments.div_ceil(100));
    let requests = survey.list_requests + survey.changes * 3 + comment_pages;
    Estimate {
        items: survey.issues + survey.changes,
        requests,
        bytes: (survey.issues + survey.changes) * BYTES_PER_ITEM
            + survey.comments * BYTES_PER_COMMENT,
        seconds: requests.div_ceil(REQUESTS_PER_SECOND),
        over_quota: rate.remaining.is_some_and(|left| requests > left),
    }
}

#[cfg(test)]
#[path = "drain_test.rs"]
mod drain_test;
