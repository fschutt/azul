//! A document as the steps that were applied to it make it.
//!
//! What a state shows follows from the set of its steps and what their authors had seen, not from the
//! order they were applied in. Two rules decide everything:
//!
//! - **Seen.** A step replaces or removes only what its author had seen ([`State::seen`]). Where neither of
//!   two authors saw the other, both values stay, and the later stamp shows.
//! - **An edit beats a deletion.** An item somebody deleted while somebody else wrote in it stays
//!   ([`State::revived`]), as a task that is being typed into does in the task store. And an item whose
//!   insertion is taken back stays as long as something of somebody else is in it ([`State::unborn`]).
//!
//! [`State::cut`] lets go of what nobody can name any more.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use azul_crypto::hash::{hash_role, Digest, HashRole};

use crate::{
    id::{Actor, Id, Person},
    op::{
        get_at, get_attrs, get_extra, get_owner, get_place, get_value, put_at, put_attrs, put_extra, put_owner,
        put_place, put_value, At, Attrs, Change, Kind, Name, Op, Owner, Part, Place, Run, Side, Value, What, ATTRS_MAX,
        DEPTH_MAX, ITEMS_MAX, TEXT_STEP, VALUE_MAX,
    },
    seq::{byte_at, Seq, Span, Stuff},
    wire::{Bad, Reader, Writer, MAX_N},
};

/// The line of a change that is in no log yet.
pub(crate) const LIVE: u64 = u64::MAX;
/// The most items one step puts into a list or a text (an axis takes [`ITEMS_MAX`]): a line makes no more
/// paragraphs than it has bytes for.
pub(crate) const LIST_STEP: u64 = 16;
/// The most items (paragraphs, slides, objects, comments; not the rows of a sheet) a document has.
pub(crate) const ITEMS_ALL: u64 = 1 << 19;
/// The most steps the takings-back of one line reach, all together. (One of them alone may reach more.)
pub(crate) const REACH_MAX: u64 = 1 << 22;
/// So far a clock may be ahead of another one, in milliseconds.
pub(crate) const DAY: u64 = 86_400_000;
/// The most sessions a change names in [`Change::extra`].
const EXTRA_MAX: usize = 256;

/// The names this crate keeps for itself.
pub(crate) const COMMENTS: &str = "@comments";
pub(crate) const NOTES: &str = "@notes";
pub(crate) const KEPT: &str = "@kept";
const MOVED: &str = "@at";

/// What a person may do with a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    None,
    View,
    Comment,
    Edit,
    Manage,
}

/// Why a change is refused. Every client refuses the same ones: the reasons come from the log alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The author may not do this.
    NotAllowed,
    /// The line was signed with older rights than a line before it.
    StaleRights,
    /// The ids belong to another person.
    NotYours,
    /// These ids are taken: the change came before.
    Twice,
    /// Ids are missing before it.
    Gap,
    /// Its author says to have read lines that are not there yet.
    Early,
    /// Its author had read less than what everybody has let go of.
    Forgotten,
    /// It needs a change that is not there.
    Missing,
    /// It names something that is not there.
    Target,
    /// Its bytes or its values are out of bounds.
    Form,
}

/// What is known of a change that may still be named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rec {
    pub len: u64,
    pub base: u64,
    pub extra: Vec<(Actor, u64)>,
    pub stamp: u64,
    pub line: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Write {
    pub id: Id,
    pub stamp: u64,
    pub value: Value,
    pub light: bool,
    /// It stands beside the field's value, and is it only when there is no other.
    pub side: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub place: Place,
    pub from: Id,
    pub to: Id,
    pub key: Name,
    pub value: Value,
    pub stamp: u64,
}

/// What has to be looked at again when a step is taken back.
#[derive(Clone, Debug)]
enum Trace {
    Born(Place, u64),
    Deleted(Place, Vec<Run>),
    Wrote(Owner),
    Moved(Id),
}

/// The value of a field, and the values that were written at the same time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    pub shown: Value,
    /// Who wrote which other value; empty when nothing is to be decided.
    pub beside: Vec<(Id, Value)>,
}

/// A stretch of shown elements of one kind with one set of attributes.
#[derive(Clone, Debug)]
pub(crate) struct Seg<'a> {
    pub id: Id,
    pub len: u64,
    /// The characters; `None`: items.
    pub text: Option<&'a str>,
    /// The item shown here (it is not `id` when it was moved).
    pub item: Id,
    pub attrs: Attrs,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct State {
    pub line: u64,
    /// Every change after this line was made by somebody who had read up to it.
    pub horizon: u64,
    /// The newest rights a line was signed with.
    pub high: u64,
    pub level: u16,
    /// A manager raised the document to this level. This program does not know it, and no list of releases named it, so the line was passed over. The state
    /// may lack steps because of it: it is saved on the device only, and is never a snapshot for others.
    pub unjudged: Option<u16>,
    pub next: BTreeMap<Actor, u64>,
    pub recs: BTreeMap<Id, Rec>,
    pub places: BTreeMap<Place, Seq>,
    pub regs: BTreeMap<(Owner, Name), Vec<Write>>,
    pub marks: BTreeMap<Id, Mark>,
    /// The deletions that took whole paragraphs.
    pub whole: BTreeSet<Id>,
    /// The text that was typed in the paragraph of a mark, as far as its steps may still be taken back.
    pub inside: BTreeMap<Id, Vec<Run>>,
    /// The steps that are taken back, per session, as runs that do not touch.
    pub undone: BTreeMap<Actor, Vec<(u64, u64)>>,
    // ---- follows from the above ----
    /// The latest stamp there is.
    pub clock: u64,
    home: BTreeMap<Id, (u64, Place)>,
    /// How many items `home` has, without rows and columns.
    pub items: u64,
    trace: BTreeMap<Id, Trace>,
    /// What was written in an item, or in what it holds.
    touch: BTreeMap<Id, Vec<Run>>,
}

/// Notes that `run` wrote in `item`.
fn note(all: &mut BTreeMap<Id, Vec<Run>>, item: Id, run: Run) {
    let runs = all.entry(item).or_default();
    match runs.last_mut() {
        Some(last) if last.from.plus(last.len) == run.from => last.len += run.len,
        _ => runs.push(run),
    }
}

/// Runs in order, and those that go on from each other as one.
fn tidy(runs: &[Run]) -> Vec<Run> {
    let mut runs = runs.to_vec();
    runs.sort_unstable();
    runs.dedup_by(|next, last| {
        let joins = last.from.plus(last.len) == next.from;
        if joins {
            last.len += next.len;
        }
        joins
    });
    runs
}

/// What a change that is being checked has made so far.
struct Fresh<'a> {
    state: &'a State,
    actor: Actor,
    start: u64,
    born: Vec<(u64, u64, &'a Place, bool)>,
    items: u64,
}

impl Fresh<'_> {
    fn own(&self, id: Id) -> bool {
        id.actor == self.actor && id.n >= self.start
    }

    fn placed(&self, id: Id, place: &Place) -> bool {
        if self.own(id) {
            return self.born.iter().any(|(at, len, p, _)| *at <= id.n && id.n < at + len && *p == place);
        }
        self.state.places.get(place).is_some_and(|s| s.has(id))
    }

    fn run_placed(&self, run: Run, place: &Place) -> bool {
        if self.own(run.from) {
            let end = run.from.n + run.len;
            let mut at = run.from.n;
            for (from, len, p, _) in &self.born {
                if *from <= at && at < from + len && *p == place {
                    at = from + len;
                }
            }
            return at >= end;
        }
        // A run may go on from what was there into what is new.
        let old = if run.from.actor == self.actor { self.start.saturating_sub(run.from.n).min(run.len) } else { run.len };
        self.state.places.get(place).is_some_and(|s| s.has_run(run.from, old))
            && (old == run.len || self.run_placed(Run { from: run.from.plus(old), len: run.len - old }, place))
    }

    fn home(&self, id: Id) -> Option<&Place> {
        if self.own(id) {
            return self
                .born
                .iter()
                .find(|(at, len, _, items)| *items && *at <= id.n && id.n < at + len)
                .map(|(_, _, p, _)| *p);
        }
        self.state.home_of(id)
    }

    fn owner(&self, owner: &Owner) -> Result<(), Why> {
        let ok = match owner {
            Owner::Root => true,
            Owner::Item(id) => self.home(*id).is_some(),
            Owner::Cell(row, col) => match (self.home(*row), self.home(*col)) {
                (Some(r), Some(c)) => r.kind == Kind::Axis && c.kind == Kind::Axis && r.owner == c.owner && r.name != c.name,
                _ => false,
            },
        };
        if ok { Ok(()) } else { Err(Why::Target) }
    }

    /// The sequence of the document itself that `owner` is in, and how deep.
    fn top<'b>(&'b self, owner: &'b Owner) -> Option<(Option<&'b Place>, usize)> {
        let (mut owner, mut top) = (owner, None);
        for depth in 0..=DEPTH_MAX {
            let item = match owner {
                Owner::Root => return Some((top, depth)),
                Owner::Item(id) | Owner::Cell(id, _) => *id,
            };
            let place = self.home(item)?;
            (owner, top) = (&place.owner, Some(place));
        }
        None
    }

    fn value(&self, value: &Value) -> Result<(), Why> {
        if value.size() > VALUE_MAX {
            return Err(Why::Form);
        }
        match value {
            Value::Owner(o) => self.owner(o),
            Value::Range(p, from, to) if !(self.placed(*from, p) && self.placed(*to, p)) => Err(Why::Target),
            _ => Ok(()),
        }
    }
}

/// Names that begin with `@` are this crate's.
fn field_name(name: &Name) -> bool {
    !name.starts_with('@')
}

fn place_name(place: &Place) -> bool {
    field_name(&place.name) || (place.kind == Kind::List && [COMMENTS, NOTES, KEPT].contains(&&*place.name))
}

impl State {
    pub(crate) fn new() -> State {
        State { level: 1, ..State::default() }
    }

    // ==== what was seen ====

    pub(crate) fn rec_of(&self, id: Id) -> Option<(Id, &Rec)> {
        let (at, rec) = self.recs.range(..=id).next_back()?;
        (at.actor == id.actor && id.n - at.n < rec.len).then_some((*at, rec))
    }

    /// Whether the author of `step` had seen `other`. A step without a record is older than the horizon:
    /// everybody who wrote after it had seen it.
    pub(crate) fn seen(&self, step: Id, other: Id) -> bool {
        if step.actor == other.actor {
            return other.n < step.n;
        }
        match (self.rec_of(step), self.rec_of(other)) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some((_, s)), Some((_, o))) => {
                o.line <= s.base || s.extra.iter().any(|(a, to)| *a == other.actor && other.n < *to)
            }
        }
    }

    /// Whether the step is in no log yet.
    pub(crate) fn is_live(&self, id: Id) -> bool {
        self.rec_of(id).is_some_and(|(_, r)| r.line == LIVE)
    }

    /// For how many ids from `id` on the change they came with is the same.
    pub(crate) fn same_change(&self, id: Id) -> u64 {
        let end = match self.rec_of(id) {
            Some((at, rec)) => at.n + rec.len,
            None => self.recs.range(id..).next().filter(|(at, _)| at.actor == id.actor).map_or(u64::MAX, |(at, _)| at.n),
        };
        end.saturating_sub(id.n).max(1)
    }

    /// Whether `actor` wrote in `item` with a step that is in no log yet and stands.
    pub(crate) fn wrote_live(&self, item: Id, actor: Actor) -> bool {
        self.stands_live(self.touch.get(&item), actor)
    }

    /// The same for the text of a paragraph.
    pub(crate) fn typed_live(&self, mark: Id, actor: Actor) -> bool {
        self.stands_live(self.inside.get(&mark), actor)
    }

    /// Whether the mark was deleted without its text: its paragraph is one with the one before.
    pub(crate) fn is_joined(&self, mark: Id) -> bool {
        let seq = self.home_of(mark).and_then(|p| self.places.get(p));
        let span = seq.and_then(|s| s.find(mark).map(|(ix, _)| s.span(ix)));
        span.is_some_and(|s| s.dels.iter().any(|d| !self.whole.contains(d) && !self.is_undone(*d)))
    }

    fn stands_live(&self, runs: Option<&Vec<Run>>, actor: Actor) -> bool {
        runs.into_iter().flatten().filter(|r| r.from.actor == actor).any(|run| {
            let end = run.from.plus(run.len);
            let first = self.rec_of(run.from).map_or(run.from, |r| r.0);
            self.recs.range(first..end).any(|(at, rec)| {
                rec.line == LIVE && self.stands(actor, at.n.max(run.from.n), end.n.min(at.n + rec.len))
            })
        })
    }

    pub(crate) fn is_undone(&self, id: Id) -> bool {
        self.undone.get(&id.actor).is_some_and(|runs| {
            let at = runs.partition_point(|r| r.1 <= id.n);
            runs.get(at).is_some_and(|r| r.0 <= id.n)
        })
    }

    pub(crate) fn home_of(&self, id: Id) -> Option<&Place> {
        let (at, (len, place)) = self.home.range(..=id).next_back()?;
        (at.actor == id.actor && id.n - at.n < *len).then_some(place)
    }

    /// The rows or columns `id` is one of. A removed one that a formula names is still among them.
    pub(crate) fn home_axis(&self, id: Id) -> Option<&Seq> {
        match self.home_of(id) {
            Some(place) => self.places.get(place),
            None => self.places.iter().filter(|(p, _)| p.kind == Kind::Axis).map(|(_, s)| s).find(|s| s.has(id)),
        }
    }

    /// Whether the item is there: neither it nor what it is in is deleted.
    pub(crate) fn shows(&self, item: Id) -> bool {
        let there = |id: Id| {
            let seq = self.home_of(id).and_then(|p| self.places.get(p));
            seq.and_then(|s| s.find(id).map(|(ix, _)| s.span(ix))).is_some_and(|s| self.stays(id, s))
        };
        self.ancestors(Owner::Item(item)).into_iter().all(there)
    }

    /// The items `owner` is in, the closest first.
    pub(crate) fn ancestors(&self, owner: Owner) -> Vec<Id> {
        let (mut owner, mut out) = (owner, Vec::new());
        for _ in 0..=DEPTH_MAX {
            let item = match owner {
                Owner::Root => break,
                Owner::Item(id) => id,
                Owner::Cell(row, col) => {
                    out.push(col);
                    row
                }
            };
            out.push(item);
            match self.home_of(item) {
                Some(place) => owner = place.owner,
                None => break,
            }
        }
        out
    }

    /// Whether `owner` is in more items, one in the other, than a step may write in. A window that shows a document goes down into each item, and a
    /// document that is a hundred thousand items deep would end the program.
    fn is_too_deep(&self, mut owner: Owner) -> bool {
        for _ in 0..=DEPTH_MAX {
            let (Owner::Item(item) | Owner::Cell(item, _)) = owner else { return false };
            let Some(place) = self.home_of(item) else { return false };
            owner = place.owner;
        }
        true
    }

    /// Whether something stands in `item` that the author of the deletion `del` had not seen: they did not
    /// mean to delete that. (Also what somebody wrote there later, in an item that stayed for this reason.)
    fn revived(&self, item: Id, del: Id) -> bool {
        self.news(self.touch.get(&item), del)
    }

    /// Whether one of `runs` stands and the author of `del` had not seen it.
    fn news(&self, runs: Option<&Vec<Run>>, del: Id) -> bool {
        let Some((_, d)) = self.rec_of(del) else { return false };
        runs.is_some_and(|runs| {
            runs.iter().any(|run| {
                let end = run.from.n + run.len;
                let first = self.rec_of(run.from).map_or(run.from, |r| r.0);
                self.recs.range(first..run.from.plus(run.len)).any(|(at, rec)| {
                    let own = at.actor == del.actor;
                    if rec.line <= d.base && !own {
                        return false;
                    }
                    let known = d.extra.iter().find(|e| e.0 == at.actor).map_or(0, |e| e.1);
                    let known = if own { del.n } else { known };
                    let (from, to) = (run.from.n.max(at.n).max(known), end.min(at.n + rec.len));
                    self.stands(at.actor, from, to)
                })
            })
        })
    }

    /// Whether the insertion of `item` was taken back and nothing stands in it: undo takes back the own
    /// steps, not the words another person wrote in the table. (The own ones in it were taken back before
    /// it, the last step first; if some stand, they were written later.)
    fn unborn(&self, item: Id) -> bool {
        let stands = |run: &Run| self.stands(run.from.actor, run.from.n, run.from.n + run.len);
        self.is_undone(item) && !self.touch.get(&item).into_iter().flatten().any(stands)
    }

    /// Whether the item in `span` is there.
    fn stays(&self, item: Id, span: &Span) -> bool {
        !span.dead && !self.unborn(item) && !self.taken(item, &span.dels)
    }

    /// Whether `del` took the paragraph of `mark` as a whole and something stands in it that its author had not
    /// seen.
    fn rewritten(&self, mark: Id, del: Id) -> bool {
        self.whole.contains(&del) && self.news(self.inside.get(&mark), del)
    }

    /// Whether one of the steps `from..to` is not taken back.
    fn stands(&self, actor: Actor, from: u64, to: u64) -> bool {
        let mut at = from;
        for run in self.undone.get(&actor).into_iter().flatten() {
            if run.1 <= at {
                continue;
            }
            if run.0 > at || at >= to {
                break;
            }
            at = run.1;
        }
        at < to
    }

    // ==== fields ====

    /// Of `writes` (id, stamp, beside), those nobody who saw them replaced, the latest first.
    fn tops(&self, mut writes: Vec<(u64, Id, bool, usize)>) -> Vec<(Id, bool, usize)> {
        writes.sort_unstable_by(|a, b| b.cmp(a));
        let mut tops: Vec<(Id, bool, usize)> = Vec::new();
        for (_, id, side, ix) in writes {
            if tops.iter().any(|t| !t.1 && self.seen(t.0, id)) {
                continue;
            }
            if !side {
                tops.retain(|t| !self.seen(id, t.0));
            }
            tops.push((id, side, ix));
        }
        tops
    }

    fn standing(&self, writes: &[Write]) -> Vec<(Id, bool, usize)> {
        let list = writes.iter().enumerate().filter(|(_, w)| !self.is_undone(w.id));
        self.tops(list.map(|(ix, w)| (w.stamp, w.id, w.side, ix)).collect())
    }

    /// The write a field shows.
    pub(crate) fn shown_write(&self, owner: Owner, name: &Name) -> Option<&Write> {
        let writes = self.regs.get(&(owner, name.clone()))?;
        writes.get(self.pick(writes).0?)
    }

    /// The ids of the writes of a field that nobody who saw them replaced.
    pub(crate) fn standing_writes(&self, owner: Owner, name: &Name) -> Vec<Id> {
        let writes = self.regs.get(&(owner, name.clone())).map_or(&[][..], Vec::as_slice);
        self.standing(writes).into_iter().map(|t| t.0).collect()
    }

    /// The writes a field shows and has beside it, as places in `writes`.
    pub(crate) fn pick(&self, writes: &[Write]) -> (Option<usize>, Vec<usize>) {
        let tops = self.standing(writes);
        let shown = tops.iter().find(|t| !t.1).or(tops.first()).map(|t| t.2);
        let value = |ix: usize| writes.get(ix).map(|w| &w.value);
        let mut beside: Vec<usize> = Vec::new();
        for (_, _, ix) in tops {
            let v = value(ix);
            let says = !matches!(v, None | Some(Value::Null)) && v.and_then(Value::as_text) != Some("");
            if says && Some(ix) != shown && v != shown.and_then(value) && !beside.iter().any(|b| value(*b) == v) {
                beside.push(ix);
            }
        }
        (shown, beside)
    }

    pub(crate) fn field(&self, owner: Owner, name: &str) -> Field {
        let Some(writes) = self.regs.get(&(owner, Arc::from(name))) else { return Field::default() };
        let (shown, beside) = self.pick(writes);
        Field {
            shown: shown.and_then(|ix| writes.get(ix)).map(|w| w.value.clone()).unwrap_or_default(),
            beside: beside.iter().filter_map(|ix| writes.get(*ix)).map(|w| (w.id, w.value.clone())).collect(),
        }
    }

    /// The fields of `owner` that have a value, without this crate's own.
    pub(crate) fn fields(&self, owner: Owner) -> BTreeMap<Name, Value> {
        self.regs
            .range((owner, Arc::from(""))..)
            .take_while(|((o, _), _)| *o == owner)
            .filter(|((_, name), _)| field_name(name))
            .filter_map(|((_, name), writes)| {
                let value = writes.get(self.pick(writes).0?)?.value.clone();
                (value != Value::Null).then(|| (name.clone(), value))
            })
            .collect()
    }

    /// The sequences of `owner`.
    pub(crate) fn places_of(&self, owner: Owner) -> impl Iterator<Item = (&Place, &Seq)> {
        let first = Place { owner, kind: Kind::Text, name: Arc::from("") };
        self.places.range(first..).take_while(move |(p, _)| p.owner == owner)
    }

    // ==== may it be applied ====

    /// Whether `owner` (or `place`, if the document itself owns that) is in the comments.
    fn in_comments(&self, owner: Owner, place: Option<&Place>) -> bool {
        let top = self.ancestors(owner).last().and_then(|i| self.home_of(*i)).or(place);
        top.is_some_and(|t| t.owner == Owner::Root && t.kind == Kind::List && &*t.name == COMMENTS)
    }

    /// Whether the steps `from..to` of `actor` wrote in the comments and nowhere else.
    pub(crate) fn only_comments(&self, actor: Actor, from: u64, to: u64) -> bool {
        let mut at = from;
        while at < to {
            let Some((first, trace)) = self.trace.range(..=Id { actor, n: at }).next_back() else { return false };
            let (len, fine) = match trace {
                Trace::Born(place, len) => (*len, self.in_comments(place.owner, Some(place))),
                Trace::Deleted(place, _) => (1, self.in_comments(place.owner, Some(place))),
                Trace::Wrote(owner) => (1, self.in_comments(*owner, None)),
                Trace::Moved(item) => (1, self.in_comments(Owner::Item(*item), None)),
            };
            // A step without a trace is a format, of text.
            if first.actor != actor || first.n + len <= at || !fine {
                return false;
            }
            at = first.n + len;
        }
        true
    }

    /// Whether the threads of the run are the person's, and nobody else said anything in them.
    pub(crate) fn said_alone(&self, run: Run, by: Person) -> bool {
        run.from.actor.person == by
            && (0..run.len).all(|k| {
                let notes = Place::new(Owner::Item(run.from.plus(k)), Kind::List, NOTES);
                self.places.get(&notes).is_none_or(|s| s.iter().all(|s| s.dead || s.id.actor.person == by))
            })
    }

    /// Whether `change` of `by`, who has the role `role`, fits here.
    pub(crate) fn check(&self, change: &Change, by: Person, role: Role) -> Result<(), Why> {
        if change.actor.person != by {
            return Err(Why::NotYours);
        }
        if role < Role::Comment {
            return Err(Why::NotAllowed);
        }
        let next = self.next.get(&change.actor).copied().unwrap_or(0);
        if change.start < next {
            return Err(Why::Twice);
        }
        if change.base < self.horizon {
            return Err(Why::Forgotten);
        }
        if change.start > next {
            return Err(Why::Gap);
        }
        if change.base > self.line {
            return Err(Why::Early);
        }
        if change.extra.len() > EXTRA_MAX {
            return Err(Why::Form);
        }
        for (actor, to) in &change.extra {
            if *actor == change.actor {
                return Err(Why::Form);
            }
            if self.next.get(actor).copied().unwrap_or(0) < *to {
                return Err(Why::Missing);
            }
        }
        let mut fresh = Fresh { state: self, actor: change.actor, start: change.start, born: Vec::new(), items: 0 };
        let mut n = change.start;
        for op in &change.ops {
            self.check_op(&mut fresh, op, n, by, role)?;
            n = n.saturating_add(op.ids());
        }
        Ok(())
    }

    fn check_op<'a>(&'a self, fresh: &mut Fresh<'a>, op: &'a Op, n: u64, by: Person, role: Role) -> Result<(), Why> {
        let place = match op {
            Op::Insert { place, .. } | Op::Delete { place, .. } | Op::Format { place, .. } | Op::Move { place, .. } => {
                if !place_name(place) {
                    return Err(Why::Form);
                }
                fresh.owner(&place.owner)?;
                Some(place)
            }
            Op::Set { owner, field, value, .. } | Op::Keep { owner, field, value } => {
                if !field_name(field) {
                    return Err(Why::Form);
                }
                fresh.owner(owner)?;
                fresh.value(value)?;
                None
            }
            Op::Toggle { .. } => None,
        };
        let owner = match (op, place) {
            (_, Some(place)) => Some(place.owner),
            (Op::Set { owner, .. } | Op::Keep { owner, .. }, _) => Some(*owner),
            _ => None,
        };
        if let Some(owner) = owner {
            let (top, _) = fresh.top(&owner).ok_or(Why::Form)?;
            let top = top.or(place);
            if role < Role::Edit && !top.is_some_and(|t| t.kind == Kind::List && &*t.name == COMMENTS) {
                return Err(Why::NotAllowed);
            }
            // What somebody said in a comment is theirs.
            if let Owner::Item(note) = owner {
                let said = fresh.home(note).is_some_and(|p| p.kind == Kind::List && &*p.name == NOTES);
                if said && note.actor.person != by && role < Role::Manage {
                    return Err(Why::NotAllowed);
                }
            }
        }
        match op {
            Op::Insert { place, at, what, attrs, block } => {
                let ids = op.ids();
                let fits = match (place.kind, what) {
                    (Kind::Text, What::Text(_)) => ids <= TEXT_STEP as u64,
                    (_, What::Text(_)) => false,
                    (Kind::Axis, What::Items(n)) => *n <= ITEMS_MAX,
                    (_, What::Items(n)) => *n <= LIST_STEP,
                };
                if !fits || ids == 0 || attrs.len() > ATTRS_MAX {
                    return Err(Why::Form);
                }
                if place.kind != Kind::Axis && matches!(what, What::Items(_)) {
                    fresh.items += ids;
                    if self.items + fresh.items > ITEMS_ALL {
                        return Err(Why::Form);
                    }
                }
                if attrs.iter().any(|(k, v)| !field_name(k) || v.size() > VALUE_MAX) {
                    return Err(Why::Form);
                }
                self.check_at(fresh, *at, place)?;
                if block.is_some_and(|mark| fresh.home(mark) != Some(place)) {
                    return Err(Why::Target);
                }
                fresh.born.push((n, ids, place, matches!(what, What::Items(_))));
            }
            Op::Delete { place, runs, .. } => {
                let mut end: Option<Id> = None;
                for run in runs {
                    if run.len == 0 || end.is_some_and(|e| run.from < e) {
                        return Err(Why::Form);
                    }
                    if !fresh.run_placed(*run, place) {
                        return Err(Why::Target);
                    }
                    if &*place.name == NOTES && run.from.actor.person != by && role < Role::Manage {
                        return Err(Why::NotAllowed);
                    }
                    if &*place.name == COMMENTS && role < Role::Edit && !self.said_alone(*run, by) {
                        return Err(Why::NotAllowed);
                    }
                    end = Some(run.from.plus(run.len));
                }
                if runs.is_empty() {
                    return Err(Why::Form);
                }
            }
            Op::Format { place, from, to, key, value } => {
                if place.kind != Kind::Text || !field_name(key) || value.size() > VALUE_MAX {
                    return Err(Why::Form);
                }
                if !(fresh.placed(*from, place) && fresh.placed(*to, place)) {
                    return Err(Why::Target);
                }
            }
            Op::Move { item, place, at } => {
                if place.kind != Kind::List {
                    return Err(Why::Form);
                }
                if fresh.home(*item) != Some(place) {
                    return Err(Why::Target);
                }
                self.check_at(fresh, *at, place)?;
                fresh.born.push((n, 1, place, false));
            }
            Op::Toggle { from, to, .. } => {
                if from >= to || *to > n {
                    return Err(Why::Form);
                }
                // A step everybody has let go of the undoing of is done for good.
                if *from < fresh.start && self.rec_of(Id { actor: fresh.actor, n: *from }).is_none() {
                    return Err(Why::Forgotten);
                }
                // Who may only comment (any more) takes back only what they commented. (The steps of this
                // change were looked at one by one.)
                if role < Role::Edit && !self.only_comments(fresh.actor, *from, (*to).min(fresh.start)) {
                    return Err(Why::NotAllowed);
                }
            }
            Op::Set { .. } | Op::Keep { .. } => {}
        }
        Ok(())
    }

    fn check_at(&self, fresh: &Fresh<'_>, at: At, place: &Place) -> Result<(), Why> {
        match at.parent {
            None if at.side == Side::Right => Ok(()),
            Some(p) if fresh.placed(p, place) => Ok(()),
            _ => Err(Why::Target),
        }
    }

    /// The steps whose authors a step must come after, each with all before it: what it names, and what it
    /// replaces. A change that names them all in what it had seen says everything that matters; saying
    /// less than the author saw changes nothing else.
    pub(crate) fn needs(&self, op: &Op) -> Vec<Id> {
        let mut out: Vec<Id> = Vec::new();
        let owner = match op {
            Op::Insert { place, .. } | Op::Delete { place, .. } | Op::Format { place, .. } | Op::Move { place, .. } => {
                Some(place.owner)
            }
            Op::Set { owner, .. } | Op::Keep { owner, .. } => Some(*owner),
            Op::Toggle { .. } => None,
        };
        match owner {
            Some(Owner::Item(id)) => out.push(id),
            Some(Owner::Cell(row, col)) => out.extend([row, col]),
            _ => {}
        }
        match op {
            Op::Insert { place, at, block, .. } => {
                out.extend(at.parent);
                out.extend(self.marks.iter().filter(|(_, m)| m.place == *place).map(|(id, _)| *id));
                out.extend(*block);
            }
            Op::Delete { runs, whole, .. } => {
                for run in runs {
                    if *whole {
                        let inside = self.inside.range(run.from..run.from.plus(run.len));
                        out.extend(inside.flat_map(|(_, runs)| runs.iter()).flat_map(|r| self.parts(*r)));
                    }
                    out.extend(self.parts(*run));
                    let touched = self.touch.range(run.from..run.from.plus(run.len));
                    out.extend(touched.flat_map(|(_, runs)| runs.iter()).flat_map(|r| self.parts(*r)));
                }
            }
            Op::Set { owner, field, value, .. } | Op::Keep { owner, field, value } => {
                out.extend(self.regs.get(&(*owner, field.clone())).into_iter().flatten().map(|w| w.id));
                let named = match value {
                    Value::Owner(o) => Some(*o),
                    Value::Range(place, from, to) => {
                        out.extend([*from, *to]);
                        Some(place.owner)
                    }
                    _ => None,
                };
                match named {
                    Some(Owner::Item(id)) => out.push(id),
                    Some(Owner::Cell(row, col)) => out.extend([row, col]),
                    _ => {}
                }
            }
            Op::Format { place, from, to, key, .. } => {
                out.extend([*from, *to]);
                out.extend(self.marks.iter().filter(|(_, m)| m.place == *place && m.key == *key).map(|(id, _)| *id));
            }
            Op::Move { item, at, .. } => {
                out.push(*item);
                out.extend(at.parent);
                out.extend(self.slots(*item));
            }
            Op::Toggle { .. } => {}
        }
        out
    }

    /// The last id of each change the run reaches into.
    fn parts(&self, run: Run) -> Vec<Id> {
        let end = run.from.plus(run.len);
        let first = self.rec_of(run.from).map_or(run.from, |r| r.0);
        self.recs
            .range(first..end)
            .map(|(at, rec)| Id { actor: at.actor, n: (at.n + rec.len).min(end.n).saturating_sub(1) })
            .collect()
    }

    /// The changes among `ids` that are in the log after the line `base`, or not in it yet: per session, up to which id.
    pub(crate) fn after(&self, base: u64, ids: &[Id]) -> Vec<(Actor, u64)> {
        let mut out: BTreeMap<Actor, u64> = BTreeMap::new();
        for id in ids {
            if self.rec_of(*id).is_some_and(|(_, r)| r.line > base) {
                let to = out.entry(id.actor).or_default();
                *to = (*to).max(id.n + 1);
            }
        }
        out.into_iter().collect()
    }

    /// Whether an author who had seen what `change` says had seen every one of `ids`.
    pub(crate) fn knew(&self, change: &Change, ids: &[Id]) -> bool {
        ids.iter().all(|id| {
            id.actor == change.actor
                || self.rec_of(*id).is_none_or(|(_, r)| {
                    r.line <= change.base || change.extra.iter().any(|(a, to)| *a == id.actor && id.n < *to)
                })
        })
    }

    // ==== applying ====

    /// Applies a change that [`check`](State::check) let through.
    pub(crate) fn apply(&mut self, change: &Change, line: u64) {
        self.begin(change, line);
        for op in &change.ops {
            self.step(change.actor, op);
        }
    }

    /// Begins a change; its steps follow with [`step`](State::step).
    pub(crate) fn begin(&mut self, change: &Change, line: u64) {
        let at = Id { actor: change.actor, n: change.start };
        self.next.insert(change.actor, change.start);
        self.clock = self.clock.max(change.stamp);
        let rec = Rec { len: 0, base: change.base, extra: change.extra.clone(), stamp: change.stamp, line };
        self.recs.insert(at, rec);
    }

    /// The next step of the change `actor` began last.
    pub(crate) fn step(&mut self, actor: Actor, op: &Op) {
        let n = self.next.get(&actor).copied().unwrap_or(0);
        let id = Id { actor, n };
        let len = op.ids();
        self.next.insert(actor, n + len);
        let mut stamp = 0;
        if let Some((_, rec)) = self.recs.range_mut(..=id).next_back() {
            rec.len += len;
            stamp = rec.stamp;
        }
        match op {
            Op::Insert { place, at, what, attrs, block } => {
                let stuff = match what {
                    What::Text(t) => Stuff::Text(t.clone()),
                    What::Items(_) => {
                        self.home.insert(id, (len, place.clone()));
                        self.items += if place.kind == Kind::Axis { 0 } else { len };
                        Stuff::Items
                    }
                };
                self.places.entry(place.clone()).or_default().insert(Span::new(id, len, stuff, *at, attrs.clone()));
                self.born(id, len, place);
                self.touched(place.owner, Run { from: id, len });
                if let (Some(mark), What::Text(_)) = (block, what) {
                    note(&mut self.inside, *mark, Run { from: id, len });
                    self.refresh_deleted(*mark);
                }
            }
            Op::Delete { place, runs, whole } => {
                if *whole {
                    self.whole.insert(id);
                }
                if let Some(seq) = self.places.get_mut(place) {
                    for run in runs {
                        for ix in seq.carve(run.from, run.len) {
                            seq.update(ix, |s| {
                                let at = s.dels.partition_point(|d| *d < id);
                                s.dels.insert(at, id);
                            });
                        }
                    }
                }
                self.trace.insert(id, Trace::Deleted(place.clone(), runs.clone()));
                for run in runs {
                    self.refresh(place, *run);
                }
            }
            Op::Set { owner, field, value, light } => {
                self.write(*owner, field, Write { id, stamp, value: value.clone(), light: *light, side: false });
            }
            Op::Keep { owner, field, value } => {
                self.write(*owner, field, Write { id, stamp, value: value.clone(), light: false, side: true });
            }
            Op::Format { place, from, to, key, value } => {
                let mark =
                    Mark { place: place.clone(), from: *from, to: *to, key: key.clone(), value: value.clone(), stamp };
                self.marks.insert(id, mark);
            }
            Op::Move { item, place, at } => {
                let mut slot = Span::new(id, 1, Stuff::Slot(*item), *at, Arc::default());
                slot.shown = false;
                self.places.entry(place.clone()).or_default().insert(slot);
                let write = Write { id, stamp, value: Value::Null, light: true, side: false };
                self.regs.entry((Owner::Item(*item), Arc::from(MOVED))).or_default().push(write);
                self.trace.insert(id, Trace::Moved(*item));
                self.refresh(place, Run { from: *item, len: 1 });
            }
            Op::Toggle { from, to, undone } => {
                self.toggle(actor, *from, *to, *undone);
                self.again(actor, *from, *to);
            }
        }
    }

    fn born(&mut self, id: Id, len: u64, place: &Place) {
        if let Some((at, Trace::Born(p, l))) = self.trace.range_mut(..id).next_back() {
            if at.plus(*l) == id && p == place {
                *l += len;
                return;
            }
        }
        self.trace.insert(id, Trace::Born(place.clone(), len));
    }

    fn write(&mut self, owner: Owner, field: &Name, write: Write) {
        let (id, light) = (write.id, write.light);
        self.regs.entry((owner, field.clone())).or_default().push(write);
        self.trace.insert(id, Trace::Wrote(owner));
        if !light {
            self.touched(owner, Run { from: id, len: 1 });
        }
    }

    /// Notes that `run` wrote in `owner`, and looks again at the items around it that somebody deleted.
    fn touched(&mut self, owner: Owner, run: Run) {
        for item in self.ancestors(owner) {
            note(&mut self.touch, item, run);
            self.refresh_deleted(item);
        }
    }

    fn refresh_deleted(&mut self, item: Id) {
        let Some(place) = self.home_of(item).cloned() else { return };
        let deleted = self
            .places
            .get(&place)
            .and_then(|s| s.find(item).map(|(ix, _)| s.span(ix)))
            .is_some_and(|s| !s.dels.is_empty());
        if deleted || self.is_undone(item) {
            self.refresh(&place, Run { from: item, len: 1 });
        }
    }

    fn toggle(&mut self, actor: Actor, from: u64, to: u64, undone: bool) {
        let runs = self.undone.entry(actor).or_default();
        let mut out: Vec<(u64, u64)> = Vec::with_capacity(runs.len() + 1);
        for run in runs.iter() {
            if run.0 < from {
                out.push((run.0, run.1.min(from)));
            }
            if run.1 > to {
                out.push((run.0.max(to), run.1));
            }
        }
        if undone {
            out.push((from, to));
        }
        out.sort_unstable();
        out.dedup_by(|next, last| {
            let touch = next.0 <= last.1;
            if touch {
                last.1 = last.1.max(next.1);
            }
            touch
        });
        *runs = out;
        if runs.is_empty() {
            self.undone.remove(&actor);
        }
    }

    /// Looks again at everything the steps `from..to` did.
    fn again(&mut self, actor: Actor, from: u64, to: u64) {
        let (first, end) = (Id { actor, n: from }, Id { actor, n: to });
        let mut todo: Vec<(Id, Trace)> = Vec::new();
        if let Some((at, Trace::Born(place, len))) = self.trace.range(..first).next_back() {
            if at.actor == actor && at.n + len > from {
                todo.push((*at, Trace::Born(place.clone(), *len)));
            }
        }
        todo.extend(self.trace.range(first..end).map(|(at, t)| (*at, t.clone())));
        for (at, trace) in todo {
            match trace {
                Trace::Born(place, len) => {
                    let (a, b) = (at.n.max(from), (at.n + len).min(to));
                    self.refresh(&place, Run { from: Id { actor, n: a }, len: b.saturating_sub(a) });
                    self.around(place.owner);
                    // The paragraphs the steps were typed in.
                    if !self.whole.is_empty() && place.kind == Kind::Text {
                        let (a, b) = (Id { actor, n: a }, Id { actor, n: b });
                        let has = |r: &Run| r.from < b && a < r.from.plus(r.len);
                        let marks = self.inside.iter().filter(|(_, runs)| runs.iter().any(has)).map(|(m, _)| *m);
                        marks.collect::<Vec<_>>().into_iter().for_each(|m| self.refresh_deleted(m));
                    }
                }
                Trace::Deleted(place, runs) => {
                    for run in runs {
                        self.refresh(&place, run);
                    }
                }
                Trace::Wrote(owner) => self.around(owner),
                Trace::Moved(item) => {
                    if let Some(place) = self.home_of(item).cloned() {
                        self.refresh(&place, Run { from: item, len: 1 });
                    }
                }
            }
        }
    }

    fn around(&mut self, owner: Owner) {
        for item in self.ancestors(owner) {
            self.refresh_deleted(item);
        }
    }

    /// Whether a deletion that stands takes `item` away.
    fn taken(&self, item: Id, dels: &[Id]) -> bool {
        dels.iter().any(|d| !self.is_undone(*d) && !self.revived(item, *d) && !self.rewritten(item, *d))
    }

    /// Decides again which elements of the run are shown. (All of a span's elements are taken back or
    /// none: taking back cuts the spans.)
    fn refresh(&mut self, place: &Place, run: Run) {
        let Some(mut seq) = self.places.get_mut(place).map(std::mem::take) else { return };
        for ix in seq.carve(run.from, run.len) {
            let span = seq.span(ix).clone();
            let gone = span.dead || self.is_undone(span.id);
            let deleted = !gone && span.dels.iter().any(|d| !self.is_undone(*d));
            match (&span.stuff, place.kind) {
                (Stuff::Gone, _) => {}
                (Stuff::Text(_), _) => seq.update(ix, |s| s.shown = !gone && !deleted),
                // Whether a slot shows is its item's to say.
                (Stuff::Slot(item), _) => {
                    let shown = self.slot_shows(&seq, *item, span.id);
                    seq.update(ix, |s| s.shown = shown);
                }
                (Stuff::Items, Kind::Axis) => {
                    seq.update(ix, |s| s.shown = !gone && !deleted);
                    if gone || deleted {
                        let touched: Vec<Id> = self.touch.range(span.id..=span.last()).map(|t| *t.0).collect();
                        for item in touched.into_iter().filter(|i| self.stays(*i, &span)).collect::<Vec<_>>() {
                            for ix in seq.carve(item, 1) {
                                seq.update(ix, |s| s.shown = true);
                            }
                        }
                    }
                }
                (Stuff::Items, _) => {
                    for k in 0..span.len {
                        let item = span.id.plus(k);
                        let there = self.stays(item, &span);
                        let slot = self.slot_of(item);
                        for ix in seq.carve(item, 1) {
                            seq.update(ix, |s| s.shown = there && slot.is_none());
                        }
                        for other in self.slots(item) {
                            for ix in seq.carve(other, 1) {
                                seq.update(ix, |s| s.shown = there && slot == Some(other));
                            }
                        }
                    }
                }
            }
        }
        if let Some(s) = self.places.get_mut(place) {
            *s = seq;
        }
    }

    fn slots(&self, item: Id) -> Vec<Id> {
        self.regs.get(&(Owner::Item(item), Arc::from(MOVED))).map_or_else(Vec::new, |w| w.iter().map(|w| w.id).collect())
    }

    /// Where the item was moved to last.
    pub(crate) fn slot_of(&self, item: Id) -> Option<Id> {
        let writes = self.regs.get(&(Owner::Item(item), Arc::from(MOVED)))?;
        self.pick(writes).0.and_then(|ix| writes.get(ix)).map(|w| w.id)
    }

    fn slot_shows(&self, seq: &Seq, item: Id, slot: Id) -> bool {
        self.slot_of(item) == Some(slot)
            && seq.find(item).is_some_and(|(ix, _)| self.stays(item, seq.span(ix)))
    }

    /// The steps of `change` before the id `to` are in the log, and the others are not.
    pub(crate) fn land_until(&mut self, change: &Change, to: u64, line: u64) {
        let at = Id { actor: change.actor, n: change.start };
        let Some(rec) = self.recs.get(&at).cloned() else { return };
        let len = to.saturating_sub(change.start).min(rec.len);
        if len == 0 {
            return;
        }
        if len < rec.len {
            self.recs.insert(at.plus(len), Rec { len: rec.len - len, ..rec.clone() });
        }
        self.recs.insert(at, Rec { len, line, ..rec });
    }

    /// The change `actor` made from `from` to `to` is the line `line` of the log.
    pub(crate) fn land(&mut self, change: &Change, line: u64) {
        let (from, to) = (Id { actor: change.actor, n: change.start }, Id { actor: change.actor, n: change.end() });
        let parts: Vec<Id> = self.recs.range(from..to).map(|(at, _)| *at).collect();
        for at in parts {
            self.recs.remove(&at);
        }
        let rec = Rec {
            len: to.n - from.n,
            base: change.base,
            extra: change.extra.clone(),
            stamp: change.stamp,
            line,
        };
        self.recs.insert(from, rec);
    }

    /// The steps of `actor` from the id `from` on are in no log any more, and the answer is how many changes that are. Example: the list of members has
    /// another history now, and the line they stood in does not count by it. (What is older than the horizon has no record here and is not among them.)
    pub(crate) fn unland(&mut self, actor: Actor, from: u64) -> usize {
        let theirs = self.recs.range_mut(Id { actor, n: from }..=Id { actor, n: u64::MAX });
        theirs.map(|(_, rec)| rec.line = LIVE).count()
    }

    // ==== what is shown ====

    /// Walks `seq` with the attributes `marks` give; `each` gets a span, a stretch of it and its attributes.
    fn painted(&self, seq: &Seq, marks: &[(Id, &Mark)], mut each: impl FnMut(&Span, u64, u64, &Attrs)) {
        if marks.is_empty() {
            seq.iter().for_each(|s| each(s, 0, s.len, &s.attrs));
            return;
        }
        let mut edges: BTreeMap<Id, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
        for (ix, (_, m)) in marks.iter().enumerate() {
            edges.entry(m.from).or_default().0.push(ix);
            edges.entry(m.to).or_default().1.push(ix);
        }
        let mut open: BTreeSet<usize> = BTreeSet::new();
        let mut ended: BTreeSet<usize> = BTreeSet::new();
        for span in seq.iter() {
            let mut at = 0;
            for (id, (starts, ends)) in edges.range(span.id..=span.last()) {
                let off = id.n - span.id.n;
                if !starts.is_empty() && off > at {
                    self.paint(span, at, off - at, marks, &open, &mut each);
                    at = off;
                }
                open.extend(starts.iter().filter(|ix| !ended.contains(ix)));
                if !ends.is_empty() {
                    if off + 1 > at {
                        self.paint(span, at, off + 1 - at, marks, &open, &mut each);
                    }
                    at = off + 1;
                    for ix in ends {
                        open.remove(ix);
                        ended.insert(*ix);
                    }
                }
            }
            if at < span.len {
                self.paint(span, at, span.len - at, marks, &open, &mut each);
            }
        }
    }

    fn paint(
        &self,
        span: &Span,
        off: u64,
        len: u64,
        marks: &[(Id, &Mark)],
        open: &BTreeSet<usize>,
        each: &mut impl FnMut(&Span, u64, u64, &Attrs),
    ) {
        if open.is_empty() {
            each(span, off, len, &span.attrs);
            return;
        }
        // Whether a character knew of a format is the same for a whole change.
        let mut at = off;
        while at < off + len {
            let id = span.id.plus(at);
            let end = match self.rec_of(id) {
                Some((from, rec)) => from.n + rec.len,
                None => self.recs.range(id..=span.last()).next().map_or(u64::MAX, |(next, _)| next.n),
            };
            let step = (off + len - at).min(end.saturating_sub(id.n).max(1));
            let mut by_key: BTreeMap<&Name, Vec<(u64, Id, bool, usize)>> = BTreeMap::new();
            for ix in open {
                let Some((mark_id, mark)) = marks.get(*ix) else { continue };
                if !self.is_undone(*mark_id) && !self.seen(id, *mark_id) {
                    by_key.entry(&mark.key).or_default().push((mark.stamp, *mark_id, false, *ix));
                }
            }
            if by_key.is_empty() {
                each(span, at, step, &span.attrs);
            } else {
                let mut attrs = (*span.attrs).clone();
                for (key, list) in by_key {
                    match self.tops(list).first().and_then(|t| marks.get(t.2)).map(|m| &m.1.value) {
                        Some(Value::Null) => {
                            attrs.remove(key);
                        }
                        Some(value) => {
                            attrs.insert(key.clone(), value.clone());
                        }
                        None => {}
                    }
                }
                each(span, at, step, &Arc::new(attrs));
            }
            at += step;
        }
    }

    pub(crate) fn segments<'a>(&'a self, place: &Place) -> Vec<Seg<'a>> {
        let Some(seq) = self.places.get(place) else { return Vec::new() };
        let marks: Vec<(Id, &Mark)> =
            self.marks.iter().filter(|(_, m)| m.place == *place).map(|(id, m)| (*id, m)).collect();
        let mut pieces: Vec<(Id, u64, u64, Attrs)> = Vec::new();
        self.painted(seq, &marks, |span, off, len, attrs| {
            if span.shown {
                pieces.push((span.id, off, len, attrs.clone()));
            }
        });
        pieces
            .into_iter()
            .filter_map(|(id, off, len, attrs)| {
                let span = seq.find(id).map(|(ix, _)| seq.span(ix))?;
                let (text, item) = match &span.stuff {
                    Stuff::Text(t) => {
                        let from = byte_at(t, off);
                        let rest = t.get(from..)?;
                        (Some(rest.get(..byte_at(rest, len))?), id)
                    }
                    Stuff::Slot(item) => (None, *item),
                    _ => (None, id.plus(off)),
                };
                Some(Seg { id: id.plus(off), len, text, item, attrs })
            })
            .collect()
    }

    // ==== letting go ====

    /// Lets go of what only an author who had not read up to `floor` could name. The line it really cuts at
    /// is the last one, up to `floor`, that every later change had seen: so whatever is decided here about
    /// older steps no later step can change.
    pub(crate) fn cut(&mut self, floor: u64) {
        let mut h = floor.min(self.line);
        let mut changes: Vec<(u64, u64)> = self.recs.values().map(|r| (r.line, r.base)).collect();
        changes.sort_unstable();
        while let Some((_, base)) = changes.pop_if(|c| c.0 > h) {
            h = h.min(base);
        }
        if h <= self.horizon {
            return;
        }
        let old = |id: Id| self.rec_of(id).is_none_or(|(_, r)| r.line <= h);

        // Formats become attributes of what they cover.
        let old_marks: Vec<(Id, &Mark)> = self.marks.iter().filter(|(id, _)| old(**id)).map(|(id, m)| (*id, m)).collect();
        let mut lists: BTreeMap<Place, Seq> = BTreeMap::new();
        for (place, seq) in &self.places {
            let here: Vec<(Id, &Mark)> = old_marks.iter().filter(|(_, m)| m.place == *place).copied().collect();
            if here.is_empty() {
                lists.insert(place.clone(), seq.clone());
                continue;
            }
            let mut spans: Vec<Span> = Vec::new();
            self.painted(seq, &here, |span, off, len, attrs| {
                let mut piece = span.clone();
                if off > 0 {
                    let id = span.id.plus(off);
                    (piece.id, piece.key, piece.parent, piece.side) = (id, id, id.before(), Side::Right);
                }
                piece.len = len;
                piece.attrs = attrs.clone();
                if let Stuff::Text(t) = &mut piece.stuff {
                    let from = byte_at(t, off);
                    let rest = t.get(from..).unwrap_or_default();
                    *t = rest.get(..byte_at(rest, len)).unwrap_or_default().to_string();
                }
                spans.push(piece);
            });
            lists.insert(place.clone(), Seq::build(spans).unwrap_or_else(|_| seq.clone()));
        }

        // What is removed for good. `dead` has the items among it, as runs.
        let mut dead: BTreeMap<Id, u64> = BTreeMap::new();
        for (place, seq) in &mut lists {
            let spans: Vec<(Id, u64)> = seq.iter().filter(|s| !s.dead).map(|s| (s.id, s.len)).collect();
            for (id, len) in spans {
                // One change after the other: some are old and some are not.
                let mut at = 0;
                while at < len {
                    let from = id.plus(at);
                    let end = match self.rec_of(from) {
                        Some((r, rec)) => r.n + rec.len,
                        None => self.recs.range(from..id.plus(len)).next().map_or(u64::MAX, |(next, _)| next.n),
                    };
                    let step = (len - at).min(end.saturating_sub(from.n).max(1));
                    at += step;
                    let Some((ix, _)) = seq.find(from) else { continue };
                    let dels = seq.span(ix).dels.clone();
                    let unborn = old(from) && self.is_undone(from);
                    let slot = matches!(seq.span(ix).stuff, Stuff::Slot(_));
                    let done = dels.iter().copied().filter(|d| !slot && old(*d) && !self.is_undone(*d));
                    let done: Vec<Id> = done.collect();
                    if !unborn && !dels.iter().any(|d| old(*d)) {
                        continue;
                    }
                    let items = !matches!(seq.span(ix).stuff, Stuff::Text(_) | Stuff::Slot(_));
                    let back: Vec<Id> = if items && (unborn || !done.is_empty()) {
                        let back = |i: Id, d: Id| self.revived(i, d) || self.rewritten(i, d);
                        let stays = |i: &Id| !(unborn && self.unborn(*i)) && done.iter().all(|d| back(*i, *d));
                        if place.kind == Kind::Axis {
                            self.touch.range(from..from.plus(step)).map(|t| *t.0).filter(stays).collect()
                        } else {
                            (0..step).map(|k| from.plus(k)).filter(stays).collect()
                        }
                    } else {
                        Vec::new()
                    };
                    let is_dead = unborn || !done.is_empty();
                    for ix in seq.carve(from, step) {
                        seq.update(ix, |s| {
                            s.dels.retain(|d| !old(*d));
                            s.dead = is_dead;
                        });
                    }
                    if is_dead && items {
                        let mut free = from;
                        for item in back.iter().copied().chain([from.plus(step)]) {
                            if item > free {
                                dead.insert(free, item.n - free.n);
                            }
                            free = item.plus(1);
                        }
                        for item in back {
                            for ix in seq.carve(item, 1) {
                                seq.update(ix, |s| s.dead = false);
                            }
                        }
                    }
                }
            }
        }
        let is_dead = |id: Id| {
            let run = dead.range(..=id).next_back();
            run.is_some_and(|(at, len)| at.actor == id.actor && id.n - at.n < *len)
        };
        let is_gone = |owner: Owner| self.ancestors(owner).into_iter().any(is_dead);

        // Fields: of the old writes only what shows, or waits for a decision.
        let mut regs: BTreeMap<(Owner, Name), Vec<Write>> = BTreeMap::new();
        let mut slots: BTreeSet<Id> = BTreeSet::new();
        for ((owner, name), writes) in &self.regs {
            if is_gone(*owner) {
                continue;
            }
            let (before, after): (Vec<Write>, Vec<Write>) = writes.iter().cloned().partition(|w| old(w.id));
            let (shown, mut beside) = self.pick(&before);
            if &**name == MOVED {
                beside.clear();
            }
            let keep: Vec<usize> = shown.into_iter().chain(beside).collect();
            let mut left: Vec<Write> =
                before.into_iter().enumerate().filter(|(ix, _)| keep.contains(ix)).map(|(_, w)| w).collect();
            left.extend(after);
            if left.is_empty() {
                continue;
            }
            if &**name == MOVED {
                slots.extend(left.iter().map(|w| w.id));
            } else if left.iter().all(|w| w.value == Value::Null && old(w.id)) {
                continue;
            }
            regs.insert((*owner, name.clone()), left);
        }

        // The sequences without what nobody can name.
        let marks: BTreeMap<Id, Mark> = self
            .marks
            .iter()
            .filter(|(id, m)| !old(**id) && !is_gone(m.place.owner))
            .map(|(id, m)| (*id, m.clone()))
            .collect();
        let mut pins: BTreeMap<&Place, BTreeSet<Id>> = BTreeMap::new();
        for m in marks.values() {
            pins.entry(&m.place).or_default().extend([m.from, m.to]);
        }
        let mut lines: BTreeSet<Id> = BTreeSet::new();
        for write in regs.values().flatten() {
            match &write.value {
                Value::Range(place, from, to) => pins.entry(place).or_default().extend([*from, *to]),
                Value::Formula(parts) => lines.extend(parts.iter().filter_map(|p| match p {
                    Part::Row(id) | Part::Col(id) => Some(*id),
                    _ => None,
                })),
                _ => {}
            }
        }
        for (place, seq) in lists.iter().filter(|(p, _)| p.kind == Kind::Axis) {
            pins.entry(place).or_default().extend(lines.iter().copied().filter(|id| seq.has(*id)));
        }
        let pins: BTreeMap<Place, BTreeSet<Id>> = pins.into_iter().map(|(p, ids)| (p.clone(), ids)).collect();
        let mut places: BTreeMap<Place, Seq> = BTreeMap::new();
        for (place, mut seq) in lists {
            if is_gone(place.owner) {
                continue;
            }
            let left: Vec<(Id, Id)> = seq
                .iter()
                .filter_map(|s| if let Stuff::Slot(item) = &s.stuff { Some((s.id, *item)) } else { None })
                .collect();
            for (slot, item) in left {
                if !slots.contains(&slot) || is_dead(item) {
                    for ix in seq.carve(slot, 1) {
                        seq.update(ix, |s| s.dead = true);
                    }
                }
            }
            let spans = seq.clone().prune(pins.get(&place).unwrap_or(&BTreeSet::new()));
            if !spans.is_empty() {
                places.insert(place, Seq::build(spans).unwrap_or(seq));
            }
        }

        let recs: BTreeMap<Id, Rec> =
            self.recs.iter().filter(|(_, r)| r.line > h).map(|(id, r)| (*id, r.clone())).collect();
        let first = |actor: Actor| {
            let from = Id { actor, n: 0 };
            recs.range(from..).next().filter(|(id, _)| id.actor == actor).map_or(u64::MAX, |(id, _)| id.n)
        };
        let mut undone = self.undone.clone();
        for (actor, runs) in &mut undone {
            let from = first(*actor);
            runs.retain(|r| r.1 > from);
            if let Some(run) = runs.first_mut() {
                run.0 = run.0.max(from);
            }
        }
        undone.retain(|_, runs| !runs.is_empty());
        let inside = |(mark, runs): (&Id, &Vec<Run>)| {
            let young = runs.iter().filter_map(|run| {
                let from = run.from.n.max(first(run.from.actor));
                let end = run.from.n + run.len;
                (from < end).then(|| Run { from: Id { n: from, ..run.from }, len: end - from })
            });
            let young: Vec<Run> = young.collect();
            (!young.is_empty() && !is_dead(*mark)).then_some((*mark, young))
        };
        let inside: BTreeMap<Id, Vec<Run>> = self.inside.iter().filter_map(inside).collect();
        // The counters stay, also of sessions of which nothing is left: a number is never given twice.
        let next = self.next.clone();
        *self = State {
            line: self.line,
            horizon: h,
            high: self.high,
            level: self.level,
            unjudged: self.unjudged,
            next,
            recs,
            places,
            regs,
            marks,
            whole: self.whole.iter().copied().filter(|d| !old(*d)).collect(),
            inside,
            undone,
            clock: self.clock,
            home: BTreeMap::new(),
            items: 0,
            trace: BTreeMap::new(),
            touch: BTreeMap::new(),
        };
        self.derive();
    }

    /// Works out again what follows from the rest.
    fn derive(&mut self) {
        (self.home, self.trace, self.touch, self.items) = Default::default();
        let stamps = self.recs.values().map(|r| r.stamp).chain(self.regs.values().flatten().map(|w| w.stamp));
        self.clock = self.clock.max(stamps.max().unwrap_or(0));
        let mut deleted: BTreeMap<Id, (Place, Vec<Run>)> = BTreeMap::new();
        let mut look: Vec<(Place, Run)> = Vec::new();
        let mut born: Vec<(Owner, Run)> = Vec::new();
        for (place, seq) in &self.places {
            for span in seq.iter().filter(|s| !s.dead) {
                let run = Run { from: span.id, len: span.len };
                if matches!(span.stuff, Stuff::Items) {
                    self.items += if place.kind == Kind::Axis { 0 } else { span.len };
                    self.home.insert(span.id, (span.len, place.clone()));
                }
                for del in &span.dels {
                    let entry = deleted.entry(*del).or_insert_with(|| (place.clone(), Vec::new()));
                    entry.1.push(run);
                }
                // The part of it whose steps may still be taken back.
                let first = self.rec_of(span.id).map(|_| span.id);
                let first = first.or_else(|| self.recs.range(span.id..=span.last()).next().map(|(id, _)| *id));
                if let Some(from) = first {
                    let run = Run { from, len: span.len - (from.n - span.id.n) };
                    match &span.stuff {
                        Stuff::Slot(item) => {
                            self.trace.insert(from, Trace::Moved(*item));
                        }
                        _ => {
                            self.trace.insert(from, Trace::Born(place.clone(), run.len));
                            born.push((place.owner, run));
                        }
                    }
                }
                if !span.dels.is_empty() || matches!(span.stuff, Stuff::Slot(_)) {
                    look.push((place.clone(), run));
                }
            }
        }
        for (del, (place, mut runs)) in deleted {
            runs.sort_unstable();
            self.trace.insert(del, Trace::Deleted(place, runs));
        }
        let wrote: Vec<(Owner, Id, bool)> = self
            .regs
            .iter()
            .filter(|((_, name), _)| &**name != MOVED)
            .flat_map(|((owner, _), writes)| writes.iter().map(|w| (*owner, w.id, w.light)))
            .filter(|(_, id, _)| self.rec_of(*id).is_some())
            .collect();
        for (owner, id, light) in wrote {
            self.trace.insert(id, Trace::Wrote(owner));
            if !light {
                born.push((owner, Run { from: id, len: 1 }));
            }
        }
        for (owner, run) in born {
            for item in self.ancestors(owner) {
                note(&mut self.touch, item, run);
            }
        }
        // First cut the spans where steps are taken back, then decide what shows.
        for (actor, runs) in self.undone.clone() {
            for (from, to) in runs {
                self.again(actor, from, to);
            }
        }
        for (place, run) in look {
            self.refresh(&place, run);
        }
        let moved: Vec<Id> = self
            .regs
            .keys()
            .filter(|(_, name)| &**name == MOVED)
            .filter_map(|(owner, _)| if let Owner::Item(id) = owner { Some(*id) } else { None })
            .collect();
        for item in moved {
            if let Some(place) = self.home_of(item).cloned() {
                self.refresh(&place, Run { from: item, len: 1 });
            }
        }
    }

    /// The last line before the first change that is younger than `keep` milliseconds. A stamp of the day after
    /// tomorrow is a wrong clock's, and says nothing.
    pub(crate) fn line_before(&self, now: u64, keep: u64) -> u64 {
        let young = |r: &&Rec| r.stamp > now.saturating_sub(keep) && r.stamp <= now.saturating_add(DAY);
        let young = self.recs.values().filter(young).map(|r| r.line).min();
        young.map_or(self.line, |l| l.saturating_sub(1).min(self.line))
    }

    // ==== bytes ====

    pub(crate) fn digest(&self) -> Digest {
        hash_role(HashRole::Content, &self.encode())
    }

    /// The bytes of a snapshot: the same for the same steps, however they arrived. A state with a raise that was passed over has another form, so no program
    /// takes it for a snapshot of the document.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self.unjudged {
            None => w.num(1),
            Some(level) => {
                w.num(2);
                w.num(u64::from(level));
            }
        }
        w.num(u64::from(self.level));
        w.num(self.line);
        w.num(self.horizon);
        w.num(self.high);
        w.size(self.next.len());
        for (actor, n) in &self.next {
            w.id(Id { actor: *actor, n: *n });
        }
        w.size(self.recs.len());
        for (id, r) in &self.recs {
            w.id(*id);
            w.num(r.len);
            w.num(r.base);
            put_extra(&mut w, &r.extra);
            w.num(r.stamp);
            w.num(r.line);
        }
        w.size(self.undone.len());
        for (actor, runs) in &self.undone {
            w.actor(*actor);
            w.size(runs.len());
            for (from, to) in runs {
                w.num(*from);
                w.num(*to);
            }
        }
        w.size(self.whole.len());
        self.whole.iter().for_each(|id| w.id(*id));
        w.size(self.inside.len());
        for (mark, runs) in &self.inside {
            w.id(*mark);
            let runs = tidy(runs);
            w.size(runs.len());
            for run in runs {
                w.id(run.from);
                w.num(run.len);
            }
        }
        w.size(self.marks.len());
        for (id, m) in &self.marks {
            w.id(*id);
            put_place(&mut w, &m.place);
            w.id(m.from);
            w.id(m.to);
            w.name(&m.key);
            put_value(&mut w, &m.value);
            w.num(m.stamp);
        }
        w.size(self.regs.len());
        for ((owner, name), writes) in &self.regs {
            put_owner(&mut w, owner);
            w.name(name);
            w.size(writes.len());
            let mut writes: Vec<&Write> = writes.iter().collect();
            writes.sort_unstable_by_key(|x| x.id);
            for x in writes {
                w.id(x.id);
                w.num(u64::from(x.light) | u64::from(x.side) << 1);
                w.num(x.stamp);
                put_value(&mut w, &x.value);
            }
        }
        w.size(self.places.len());
        for (place, seq) in &self.places {
            put_place(&mut w, place);
            put_seq(&mut w, seq);
        }
        w.done()
    }

    /// # Errors
    ///
    /// The bytes are no snapshot of this version.
    pub(crate) fn decode(bytes: &[u8]) -> Result<State, Bad> {
        let mut r = Reader::new(bytes);
        let r = &mut r;
        let unjudged = match r.num()? {
            1 => None,
            2 => Some(u16::try_from(r.num()?).map_err(|_| Bad::Form)?),
            other => return Err(Bad::Unknown(other)),
        };
        let level = u16::try_from(r.num()?).map_err(|_| Bad::Form)?;
        if level == 0 || level > crate::op::LEVEL {
            return Err(Bad::Unknown(u64::from(level)));
        }
        if unjudged.is_some_and(|unjudged| unjudged.checked_sub(1) != Some(level)) {
            return Err(Bad::Form);
        }
        let mut s = State { level, unjudged, line: r.small()?, horizon: r.small()?, high: r.num()?, ..State::default() };
        for _ in 0..r.count()? {
            let id = r.id()?;
            s.next.insert(id.actor, id.n);
        }
        for _ in 0..r.count()? {
            let id = r.id()?;
            let rec = Rec { len: r.small()?, base: r.small()?, extra: get_extra(r)?, stamp: r.small()?, line: r.small()? };
            if s.next.get(&id.actor).copied().unwrap_or(0) < id.n + rec.len || s.rec_of(id).is_some() {
                return Err(Bad::Form);
            }
            s.recs.insert(id, rec);
        }
        for _ in 0..r.count()? {
            let actor = r.actor()?;
            let mut runs: Vec<(u64, u64)> = Vec::new();
            for _ in 0..r.count()? {
                let run = (r.small()?, r.small()?);
                if run.0 >= run.1 || runs.last().is_some_and(|l| l.1 >= run.0) {
                    return Err(Bad::Form);
                }
                runs.push(run);
            }
            s.undone.insert(actor, runs);
        }
        for _ in 0..r.count()? {
            s.whole.insert(r.id()?);
        }
        for _ in 0..r.count()? {
            let mark = r.id()?;
            let runs = (0..r.count()?).map(|_| Ok(Run { from: r.id()?, len: r.small()? })).collect::<Result<Vec<_>, Bad>>()?;
            s.inside.insert(mark, runs);
        }
        for _ in 0..r.count()? {
            let id = r.id()?;
            let mark = Mark {
                place: get_place(r)?,
                from: r.id()?,
                to: r.id()?,
                key: r.name()?,
                value: get_value(r)?,
                stamp: r.small()?,
            };
            s.marks.insert(id, mark);
        }
        for _ in 0..r.count()? {
            let owner = get_owner(r)?;
            let name = r.name()?;
            let mut writes = Vec::new();
            for _ in 0..r.count()? {
                let id = r.id()?;
                let flags = r.num()?;
                let write = Write {
                    id,
                    light: flags & 1 != 0,
                    side: flags & 2 != 0,
                    stamp: r.small()?,
                    value: get_value(r)?,
                };
                writes.push(write);
            }
            s.regs.insert((owner, name), writes);
        }
        let (mut all, mut items) = (0u64, 0u64);
        let mut runs: Vec<Run> = Vec::new();
        for _ in 0..r.count()? {
            let place = get_place(r)?;
            let spans = get_spans(r)?;
            for span in &spans {
                // Each length is a number that somebody else wrote. Example: 4,096 runs of 2^52 items each are 2^64 together, which a sum in 64 bits
                // takes for none at all.
                all = all.saturating_add(span.len);
                if place.kind != Kind::Axis && span.stuff == Stuff::Items {
                    items = items.saturating_add(span.len);
                }
                let given = s.next.get(&span.id.actor).copied().unwrap_or(0);
                if all > MAX_N || items > ITEMS_ALL || span.id.n.saturating_add(span.len) > given {
                    return Err(Bad::Form);
                }
                runs.push(Run { from: span.id, len: span.len });
            }
            s.places.insert(place, Seq::build(spans)?);
        }
        // One step made each element, in one place. (An item that is in itself, too, would have no end for whoever shows it.)
        runs.sort_unstable();
        if runs.windows(2).any(|two| matches!(two, [a, b] if b.from < a.from.plus(a.len))) {
            return Err(Bad::Form);
        }
        r.end()?;
        s.derive();
        if s.places.keys().any(|place| s.is_too_deep(place.owner)) {
            return Err(Bad::Form);
        }
        Ok(s)
    }
}

fn put_seq(w: &mut Writer, seq: &Seq) {
    let mut runs: Vec<Vec<&Span>> = Vec::new();
    for span in seq.iter() {
        match runs.last_mut() {
            Some(run) if run.last().is_some_and(|l| l.joins(span)) => run.push(span),
            _ => runs.push(vec![span]),
        }
    }
    w.size(runs.len());
    for run in runs {
        let Some(s) = run.first() else { continue };
        let kind = match s.stuff {
            Stuff::Text(_) => 0,
            Stuff::Items => 1,
            Stuff::Slot(_) => 2,
            Stuff::Gone => 3,
        };
        let (chained, own_key) = (s.chained(), s.key == s.id);
        w.num(
            kind | u64::from(chained) << 2
                | u64::from(own_key) << 3
                | u64::from(!s.dels.is_empty()) << 4
                | u64::from(!s.attrs.is_empty()) << 5
                | u64::from(s.dead) << 6,
        );
        w.id(s.id);
        match &s.stuff {
            Stuff::Text(_) => {
                let texts = run.iter().filter_map(|s| if let Stuff::Text(t) = &s.stuff { Some(t.as_str()) } else { None });
                let text: String = texts.collect();
                w.bytes(text.as_bytes());
            }
            Stuff::Slot(item) => w.id(*item),
            _ => w.num(run.iter().map(|s| s.len).sum()),
        }
        if !chained {
            put_at(w, At { parent: s.parent, side: s.side });
            if !own_key {
                w.id(s.key);
            }
        }
        if !s.dels.is_empty() {
            w.size(s.dels.len());
            s.dels.iter().for_each(|d| w.id(*d));
        }
        if !s.attrs.is_empty() {
            put_attrs(w, &s.attrs);
        }
    }
}

fn get_spans(r: &mut Reader<'_>) -> Result<Vec<Span>, Bad> {
    let n = r.count()?;
    let mut spans = Vec::new();
    for _ in 0..n {
        let flags = r.num()?;
        let id = r.id()?;
        let (stuff, len) = match flags & 3 {
            0 => {
                let text = r.text()?;
                (Stuff::Text(text.to_string()), text.chars().count() as u64)
            }
            1 => (Stuff::Items, r.small()?),
            2 => (Stuff::Slot(r.id()?), 1),
            _ => (Stuff::Gone, r.small()?),
        };
        let mut key = id;
        let at = if flags & 4 != 0 {
            At { parent: Some(id.before().ok_or(Bad::Form)?), side: Side::Right }
        } else {
            let at = get_at(r)?;
            if flags & 8 == 0 {
                key = r.id()?;
            }
            at
        };
        let mut span = Span::new(id, len, stuff, at, Arc::default());
        span.key = key;
        span.dead = flags & 64 != 0;
        if span.dead != (span.stuff == Stuff::Gone) {
            return Err(Bad::Form);
        }
        span.shown = !span.dead;
        if flags & 16 != 0 {
            for _ in 0..r.count()? {
                let del = r.id()?;
                if span.dels.last().is_some_and(|l| *l >= del) {
                    return Err(Bad::Form);
                }
                span.dels.push(del);
            }
        }
        if flags & 32 != 0 {
            span.attrs = get_attrs(r)?;
        }
        spans.push(span);
    }
    Ok(spans)
}

#[cfg(test)]
#[path = "state_test.rs"]
mod state_test;
