//! Reading an issue or a pull request from the set of op packs that belong to it ([`crate::ops`]).
//!
//! The fold is a PURE function of the SET of packs. The same set gives the same [`Entity`] on
//! every device, whatever order the packs arrived in and however the set was merged: the union of
//! two sets is the merge, and it has no conflicts by construction. The tests shuffle the arrival
//! order and split the set in two to prove it.
//!
//! The rules:
//!
//! - ORDER. The ops of all packs are sorted by `(lamport, pack id, index in the pack)`. The pack id
//!   breaks a tie between two writers with the same clock, so the order is total.
//! - FIELDS (title, state, milestone, lock, draft, head, number, the text of an edited comment)
//!   take the value of the LAST op in that order: last writer wins.
//! - SETS (labels, assignees, links, reactions) are add-wins OR-sets. A remove covers an add only
//!   when the add is in the CAUSAL PAST of the remove (an ancestor through `parents`, or an earlier
//!   op of the same pack). An add the remover never saw survives. So two people who add and remove
//!   at the same time end with the add. A pack's clock is greater than its parents' clocks (the
//!   hybrid clock makes it so, and an importer takes `next_lamport` along its chain); a parent that
//!   is not earlier in the fold order is not counted and is reported, the same on every device.
//!   Only packs of the entity itself count in the past.
//! - LISTS (comments, reviews, threads, attachments) are append-only, in the order above. An edit
//!   is a new op; a delete is a tombstone that stays (the place is kept, the text is gone, a later
//!   edit does not bring it back).
//! - A broken or odd pack never stops the fold. It is skipped for what it cannot say and the
//!   fold reports a [`Problem`]: a parent that is missing, an op code this build does not know,
//!   an edit of something that is not there.
//!
//! The clock is hybrid: `max(seen + 1, now in ms)`. So `lamport` is close to the time of day in
//! milliseconds, but it is not a timestamp; the views show it as "about".

use std::collections::{BTreeMap, BTreeSet};

use crate::algs::HashId;
use crate::model::{Anchor, ItemState, ReviewState};
use crate::ops::{EntityKind, LinkKind, Op, OpRef, Pack, PullInfo, Source, Target};

/// The most packs of one entity the fold reads: the first ones in the fold order. A longer history
/// is cut with a [`ProblemKind::TooManyPacks`], the same cut on every device.
pub const MAX_FOLD_PACKS: usize = 20_000;

/// A set of packs: the content of the shard trees of one repository. Inserting is idempotent and
/// the order of inserts does not matter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackSet {
    packs: BTreeMap<HashId, Pack>,
    by_entity: BTreeMap<HashId, BTreeSet<HashId>>,
}

impl PackSet {
    #[must_use]
    pub fn new() -> Self {
        PackSet::default()
    }

    /// Adds a pack. `false` when the set already had it.
    pub fn insert(&mut self, id: HashId, pack: Pack) -> bool {
        if self.packs.contains_key(&id) {
            return false;
        }
        let entity = pack.entity.clone().unwrap_or_else(|| id.clone());
        self.by_entity.entry(entity).or_default().insert(id.clone());
        self.packs.insert(id, pack);
        true
    }

    /// The union with `other`: how many packs were new. This IS the merge of two shard tips.
    pub fn merge(&mut self, other: &PackSet) -> usize {
        let mut added = 0;
        for (id, pack) in &other.packs {
            if self.insert(id.clone(), pack.clone()) {
                added += 1;
            }
        }
        added
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.packs.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.packs.is_empty()
    }

    #[must_use]
    pub fn get(&self, id: &HashId) -> Option<&Pack> {
        self.packs.get(id)
    }

    /// The ids of every pack of the set, in id order.
    #[must_use]
    pub fn ids(&self) -> Vec<HashId> {
        self.packs.keys().cloned().collect()
    }

    /// The ids of every entity the set has a pack for, in id order.
    #[must_use]
    pub fn entities(&self) -> Vec<HashId> {
        self.by_entity.keys().cloned().collect()
    }
}

/// A comment, or the first comment of a thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentView {
    pub id: OpRef,
    pub author: String,
    /// The hybrid clock of the pack that wrote it.
    pub lamport: u64,
    pub body: String,
    pub edited: bool,
    pub deleted: bool,
    pub source: Option<Source>,
}

/// A discussion on code with its comments (the first one is the thread's own op).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadView {
    pub id: OpRef,
    pub anchor: Anchor,
    pub resolved: bool,
    pub deleted: bool,
    pub comments: Vec<CommentView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewView {
    pub id: OpRef,
    pub author: String,
    pub lamport: u64,
    pub state: ReviewState,
    pub body: String,
    pub commit: Option<String>,
    pub edited: bool,
    pub deleted: bool,
    pub source: Option<Source>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachView {
    pub id: OpRef,
    pub author: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub digest: Option<HashId>,
    pub url: Option<String>,
    pub deleted: bool,
}

/// Why the fold skipped or doubted something. Never an error: the rest still folds.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProblemKind {
    /// The creating pack is missing, or its first op is not a Create.
    NoCreate,
    /// A Create that is not the first op of the creating pack.
    StrayCreate,
    /// A pack of the other kind (an issue's id used by a pull request's pack).
    KindMismatch,
    /// A parent that is not in the set (the pack is read; its causal past is partial).
    MissingParent(HashId),
    /// A parent whose clock is not smaller than the pack's own: it does not count as seen.
    ParentNotEarlier(HashId),
    /// An op code this build does not know.
    UnknownOp(u64),
    /// An edit, delete, reaction, reply or resolve of something that is not there.
    BadTarget,
    /// An op that only the other kind of entity has (a draft flag on an issue).
    WrongKind(u64),
    /// More packs than [`MAX_FOLD_PACKS`]: the later ones are not read.
    TooManyPacks,
}

/// One problem, at the op that caused it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Problem {
    pub pack: HashId,
    pub index: u32,
    pub kind: ProblemKind,
}

/// An issue or a pull request, read from its packs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    pub id: HashId,
    pub kind: EntityKind,
    /// The creating pack is present and starts with a Create. An entity that is not complete has
    /// only what the other packs said (a partial clone).
    pub complete: bool,
    /// The whole item was deleted (a tombstone).
    pub deleted: bool,
    /// The forge's number (an import) or the one the numbers chain gave.
    pub number: Option<u64>,
    pub title: String,
    pub body: String,
    pub author: String,
    /// The hybrid clock of the creating pack, and the latest one of any pack.
    pub created: u64,
    pub lamport_max: u64,
    pub source: Option<Source>,
    pub state: ItemState,
    pub state_reason: Option<String>,
    /// Base, head and the draft flag of a pull request.
    pub pull: Option<PullInfo>,
    pub milestone: Option<String>,
    pub locked: bool,
    pub lock_reason: Option<String>,
    pub labels: BTreeSet<String>,
    pub assignees: BTreeSet<String>,
    pub links: BTreeSet<(LinkKind, String)>,
    /// Reactions by target, then by content, then who gave them.
    pub reactions: BTreeMap<Target, BTreeMap<String, BTreeSet<String>>>,
    pub comments: Vec<CommentView>,
    pub threads: Vec<ThreadView>,
    pub reviews: Vec<ReviewView>,
    pub attachments: Vec<AttachView>,
    /// The packs nobody names as a parent: the parents of the next pack a writer adds.
    pub heads: Vec<HashId>,
    pub problems: Vec<Problem>,
}

struct Event<'a> {
    id: &'a HashId,
    pack: &'a Pack,
    index: u32,
    op: &'a Op,
}

#[derive(Default)]
struct Rec {
    adds: Vec<(HashId, u32)>,
    removes: Vec<(HashId, u32)>,
}

impl Rec {
    fn note(&mut self, id: &HashId, index: u32, add: bool) {
        let list = if add {
            &mut self.adds
        } else {
            &mut self.removes
        };
        list.push((id.clone(), index));
    }
}

/// The causal past of the packs of one entity, as one bit set per pack, built the first time a
/// remove asks (an entity that removes nothing never pays for it). A pack's set holds its
/// ancestors through the parents that come EARLIER in the fold order.
struct Past<'a> {
    list: &'a [(&'a HashId, &'a Pack)],
    index: BTreeMap<&'a HashId, usize>,
    closure: Option<Vec<Vec<u64>>>,
}

impl<'a> Past<'a> {
    fn new(list: &'a [(&'a HashId, &'a Pack)], index: BTreeMap<&'a HashId, usize>) -> Self {
        Past {
            list,
            index,
            closure: None,
        }
    }

    fn build(&self) -> Vec<Vec<u64>> {
        let words = self.list.len().div_ceil(64);
        let mut closure: Vec<Vec<u64>> = Vec::with_capacity(self.list.len());
        for (i, (_, pack)) in self.list.iter().enumerate() {
            let mut bits = vec![0_u64; words];
            for parent in &pack.parents {
                let Some(&p) = self.index.get(parent) else {
                    continue;
                };
                if p >= i {
                    continue;
                }
                set_bit(&mut bits, p);
                if let Some(earlier) = closure.get(p) {
                    for (word, other) in bits.iter_mut().zip(earlier) {
                        *word |= *other;
                    }
                }
            }
            closure.push(bits);
        }
        closure
    }

    /// Whether the remove `r` saw the add `a`.
    fn covers(&mut self, r: &(HashId, u32), a: &(HashId, u32)) -> bool {
        if r.0 == a.0 {
            return r.1 > a.1;
        }
        let (Some(&ri), Some(&ai)) = (self.index.get(&r.0), self.index.get(&a.0)) else {
            return false;
        };
        if self.closure.is_none() {
            self.closure = Some(self.build());
        }
        self.closure
            .as_ref()
            .and_then(|c| c.get(ri))
            .is_some_and(|bits| test_bit(bits, ai))
    }
}

fn set_bit(bits: &mut [u64], i: usize) {
    if let Some(word) = bits.get_mut(i / 64) {
        *word |= 1_u64 << (i % 64);
    }
}

fn test_bit(bits: &[u64], i: usize) -> bool {
    bits.get(i / 64)
        .is_some_and(|word| word & (1_u64 << (i % 64)) != 0)
}

/// The elements that are present: one with an add that no remove covers.
fn present<K: Ord>(map: BTreeMap<K, Rec>, past: &mut Past<'_>) -> BTreeSet<K> {
    let mut out = BTreeSet::new();
    for (key, rec) in map {
        let mut alive = false;
        for add in &rec.adds {
            let mut covered = false;
            for remove in &rec.removes {
                if past.covers(remove, add) {
                    covered = true;
                    break;
                }
            }
            if !covered {
                alive = true;
                break;
            }
        }
        if alive {
            out.insert(key);
        }
    }
    out
}

fn op_ref(id: &HashId, index: u32) -> OpRef {
    OpRef {
        pack: id.clone(),
        index,
    }
}

/// Reads the entity `entity` from the packs. `None` when the set has no pack for it.
#[must_use]
pub fn fold(set: &PackSet, entity: &HashId) -> Option<Entity> {
    let ids = set.by_entity.get(entity)?;
    let creating = set.packs.get(entity).filter(|p| p.entity.is_none());
    let kind = match creating {
        Some(p) => p.kind,
        None => ids
            .iter()
            .find_map(|id| set.packs.get(id))
            .map(|p| p.kind)?,
    };

    let mut problems: Vec<Problem> = Vec::new();
    let mut list: Vec<(&HashId, &Pack)> = Vec::new();
    for id in ids {
        if let Some(pack) = set.packs.get(id) {
            if pack.kind == kind {
                list.push((id, pack));
            } else {
                problems.push(Problem {
                    pack: id.clone(),
                    index: 0,
                    kind: ProblemKind::KindMismatch,
                });
            }
        }
    }
    list.sort_by(|a, b| (a.1.lamport, a.0).cmp(&(b.1.lamport, b.0)));
    if list.len() > MAX_FOLD_PACKS {
        let first_cut = list.get(MAX_FOLD_PACKS).map(|(id, _)| (*id).clone());
        list.truncate(MAX_FOLD_PACKS);
        if let Some(pack) = first_cut {
            problems.push(Problem {
                pack,
                index: 0,
                kind: ProblemKind::TooManyPacks,
            });
        }
    }

    let index: BTreeMap<&HashId, usize> = list
        .iter()
        .enumerate()
        .map(|(i, (id, _))| (*id, i))
        .collect();
    let mut named: BTreeSet<&HashId> = BTreeSet::new();
    for (i, (id, pack)) in list.iter().enumerate() {
        for parent in &pack.parents {
            named.insert(parent);
            let kind = match index.get(parent) {
                Some(&p) if p >= i => Some(ProblemKind::ParentNotEarlier(parent.clone())),
                Some(_) => None,
                None if !set.packs.contains_key(parent) => {
                    Some(ProblemKind::MissingParent(parent.clone()))
                }
                None => None,
            };
            if let Some(kind) = kind {
                problems.push(Problem {
                    pack: (*id).clone(),
                    index: 0,
                    kind,
                });
            }
        }
    }
    let heads: Vec<HashId> = index
        .keys()
        .filter(|id| !named.contains(**id))
        .map(|id| (*id).clone())
        .collect();

    let mut events: Vec<Event<'_>> = Vec::new();
    for (id, pack) in &list {
        for (i, op) in pack.ops.iter().enumerate() {
            events.push(Event {
                id,
                pack,
                index: u32::try_from(i).unwrap_or(u32::MAX),
                op,
            });
        }
    }

    let mut e = Entity {
        id: entity.clone(),
        kind,
        complete: false,
        deleted: false,
        number: None,
        title: String::new(),
        body: String::new(),
        author: creating.map(|p| p.author.clone()).unwrap_or_default(),
        created: creating.map_or(0, |p| p.lamport),
        lamport_max: list.iter().map(|(_, p)| p.lamport).max().unwrap_or(0),
        source: creating.and_then(|p| p.source.clone()),
        state: ItemState::Open,
        state_reason: None,
        pull: None,
        milestone: None,
        locked: false,
        lock_reason: None,
        labels: BTreeSet::new(),
        assignees: BTreeSet::new(),
        links: BTreeSet::new(),
        reactions: BTreeMap::new(),
        comments: Vec::new(),
        threads: Vec::new(),
        reviews: Vec::new(),
        attachments: Vec::new(),
        heads,
        problems: Vec::new(),
    };

    create_objects(&mut e, &events, entity, &mut problems);
    apply_changes(&mut e, &events, &mut problems);
    collect_sets(&mut e, &events, Past::new(&list, index), &mut problems);

    if !e.complete {
        problems.push(Problem {
            pack: entity.clone(),
            index: 0,
            kind: ProblemKind::NoCreate,
        });
    }
    problems.sort();
    problems.dedup();
    e.problems = problems;
    Some(e)
}

fn problem(problems: &mut Vec<Problem>, ev: &Event<'_>, kind: ProblemKind) {
    problems.push(Problem {
        pack: ev.id.clone(),
        index: ev.index,
        kind,
    });
}

fn comment_of(ev: &Event<'_>, body: &str) -> CommentView {
    CommentView {
        id: op_ref(ev.id, ev.index),
        author: ev.pack.author.clone(),
        lamport: ev.pack.lamport,
        body: body.to_string(),
        edited: false,
        deleted: false,
        source: ev.pack.source.clone(),
    }
}

/// Pass 1: the things that exist (comments, threads, reviews, attachments) and the Create.
fn create_objects(
    e: &mut Entity,
    events: &[Event<'_>],
    entity: &HashId,
    problems: &mut Vec<Problem>,
) {
    let mut replies: Vec<(OpRef, CommentView, u32)> = Vec::new();
    for ev in events {
        match ev.op {
            Op::Create {
                title,
                body,
                number,
                pull,
                ..
            } => {
                if ev.id == entity && ev.pack.entity.is_none() && ev.index == 0 && !e.complete {
                    e.complete = true;
                    e.title.clone_from(title);
                    e.body.clone_from(body);
                    e.number = *number;
                    e.pull.clone_from(pull);
                } else {
                    problem(problems, ev, ProblemKind::StrayCreate);
                }
            }
            Op::Comment { body, reply_to } => {
                let view = comment_of(ev, body);
                match reply_to {
                    None => e.comments.push(view),
                    Some(thread) => replies.push((thread.clone(), view, ev.index)),
                }
            }
            Op::Thread { anchor, body } => {
                e.threads.push(ThreadView {
                    id: op_ref(ev.id, ev.index),
                    anchor: anchor.clone(),
                    resolved: false,
                    deleted: false,
                    comments: vec![comment_of(ev, body)],
                });
            }
            Op::Review {
                state,
                body,
                commit,
            } => e.reviews.push(ReviewView {
                id: op_ref(ev.id, ev.index),
                author: ev.pack.author.clone(),
                lamport: ev.pack.lamport,
                state: *state,
                body: body.clone(),
                commit: commit.clone(),
                edited: false,
                deleted: false,
                source: ev.pack.source.clone(),
            }),
            Op::Attach {
                name,
                mime,
                size,
                digest,
                url,
            } => e.attachments.push(AttachView {
                id: op_ref(ev.id, ev.index),
                author: ev.pack.author.clone(),
                name: name.clone(),
                mime: mime.clone(),
                size: *size,
                digest: digest.clone(),
                url: url.clone(),
                deleted: false,
            }),
            _ => {}
        }
    }
    for (thread, view, index) in replies {
        let pack = view.id.pack.clone();
        match e.threads.iter_mut().find(|t| t.id == thread) {
            Some(t) => t.comments.push(view),
            None => problems.push(Problem {
                pack,
                index,
                kind: ProblemKind::BadTarget,
            }),
        }
    }
}

fn comment_mut<'a>(e: &'a mut Entity, r: &OpRef) -> Option<&'a mut CommentView> {
    if let Some(c) = e.comments.iter_mut().find(|c| &c.id == r) {
        return Some(c);
    }
    e.threads
        .iter_mut()
        .flat_map(|t| t.comments.iter_mut())
        .find(|c| &c.id == r)
}

fn exists(e: &Entity, r: &OpRef) -> bool {
    e.comments.iter().any(|c| &c.id == r)
        || e.threads
            .iter()
            .any(|t| &t.id == r || t.comments.iter().any(|c| &c.id == r))
        || e.reviews.iter().any(|v| &v.id == r)
        || e.attachments.iter().any(|a| &a.id == r)
}

/// Pass 2: the fields, in the fold order, the last one wins; edits, deletes and resolves.
fn apply_changes(e: &mut Entity, events: &[Event<'_>], problems: &mut Vec<Problem>) {
    let is_pull = e.kind == EntityKind::Pull;
    for ev in events {
        match ev.op {
            Op::SetTitle(title) => e.title.clone_from(title),
            Op::SetState { state, reason } => {
                if *state == ItemState::Merged && !is_pull {
                    problem(problems, ev, ProblemKind::WrongKind(ev.op.code()));
                } else {
                    e.state = *state;
                    e.state_reason.clone_from(reason);
                }
            }
            Op::Milestone(name) => e.milestone.clone_from(name),
            Op::Lock { locked, reason } => {
                e.locked = *locked;
                e.lock_reason.clone_from(reason);
            }
            Op::Draft(draft) => {
                if is_pull {
                    e.pull.get_or_insert_with(PullInfo::default).draft = *draft;
                } else {
                    problem(problems, ev, ProblemKind::WrongKind(ev.op.code()));
                }
            }
            Op::Head(sha) => {
                if is_pull {
                    e.pull.get_or_insert_with(PullInfo::default).head_sha = Some(sha.clone());
                } else {
                    problem(problems, ev, ProblemKind::WrongKind(ev.op.code()));
                }
            }
            Op::Number(n) => e.number = Some(*n),
            Op::Branches { base, head } => {
                if is_pull {
                    let info = e.pull.get_or_insert_with(PullInfo::default);
                    info.base.clone_from(base);
                    info.head.clone_from(head);
                } else {
                    problem(problems, ev, ProblemKind::WrongKind(ev.op.code()));
                }
            }
            Op::Edit { target, text } => edit(e, ev, target, text, problems),
            Op::Delete { target } => delete(e, ev, target, problems),
            Op::Resolve { thread, resolved } => {
                match e.threads.iter_mut().find(|t| &t.id == thread) {
                    Some(t) => t.resolved = *resolved,
                    None => problem(problems, ev, ProblemKind::BadTarget),
                }
            }
            Op::Unknown { code, .. } => problem(problems, ev, ProblemKind::UnknownOp(*code)),
            _ => {}
        }
    }
}

fn edit(e: &mut Entity, ev: &Event<'_>, target: &Target, text: &str, problems: &mut Vec<Problem>) {
    match target {
        Target::Body => {
            if !e.deleted {
                e.body = text.to_string();
            }
        }
        Target::Op(r) => {
            if let Some(c) = comment_mut(e, r) {
                if !c.deleted {
                    c.body = text.to_string();
                    c.edited = true;
                }
            } else if let Some(v) = e.reviews.iter_mut().find(|v| &v.id == r) {
                if !v.deleted {
                    v.body = text.to_string();
                    v.edited = true;
                }
            } else if !exists(e, r) {
                problem(problems, ev, ProblemKind::BadTarget);
            }
        }
    }
}

fn delete(e: &mut Entity, ev: &Event<'_>, target: &Target, problems: &mut Vec<Problem>) {
    let Target::Op(r) = target else {
        e.deleted = true;
        return;
    };
    let mut found = false;
    if let Some(t) = e.threads.iter_mut().find(|t| &t.id == r) {
        t.deleted = true;
        found = true;
    }
    if let Some(c) = comment_mut(e, r) {
        c.deleted = true;
        c.body.clear();
        found = true;
    }
    if let Some(v) = e.reviews.iter_mut().find(|v| &v.id == r) {
        v.deleted = true;
        v.body.clear();
        found = true;
    }
    if let Some(a) = e.attachments.iter_mut().find(|a| &a.id == r) {
        a.deleted = true;
        found = true;
    }
    if !found {
        problem(problems, ev, ProblemKind::BadTarget);
    }
}

/// Pass 3: the add-wins sets.
fn collect_sets(
    e: &mut Entity,
    events: &[Event<'_>],
    mut past: Past<'_>,
    problems: &mut Vec<Problem>,
) {
    let mut labels: BTreeMap<String, Rec> = BTreeMap::new();
    let mut assignees: BTreeMap<String, Rec> = BTreeMap::new();
    let mut links: BTreeMap<(LinkKind, String), Rec> = BTreeMap::new();
    let mut reactions: BTreeMap<(Target, String, String), Rec> = BTreeMap::new();
    for ev in events {
        match ev.op {
            Op::Label { name, add } => labels
                .entry(name.clone())
                .or_default()
                .note(ev.id, ev.index, *add),
            Op::Assignee { who, add } => assignees
                .entry(who.clone())
                .or_default()
                .note(ev.id, ev.index, *add),
            Op::Link { kind, to, add } => links
                .entry((*kind, to.clone()))
                .or_default()
                .note(ev.id, ev.index, *add),
            Op::React {
                target,
                content,
                add,
            } => {
                if let Target::Op(r) = target {
                    if !exists(e, r) {
                        problem(problems, ev, ProblemKind::BadTarget);
                        continue;
                    }
                }
                reactions
                    .entry((target.clone(), content.clone(), ev.pack.author.clone()))
                    .or_default()
                    .note(ev.id, ev.index, *add);
            }
            _ => {}
        }
    }
    e.labels = present(labels, &mut past);
    e.assignees = present(assignees, &mut past);
    e.links = present(links, &mut past);
    for (target, content, author) in present(reactions, &mut past) {
        e.reactions
            .entry(target)
            .or_default()
            .entry(content)
            .or_default()
            .insert(author);
    }
}

#[cfg(test)]
#[path = "fold_test.rs"]
mod fold_test;
