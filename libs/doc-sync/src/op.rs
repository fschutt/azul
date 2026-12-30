//! The steps a document is made of, and their bytes.
//!
//! A step ([`Op`]) is applied by every replica in the same way. A [`Change`] is a run of steps of one
//! session with what their author had seen ([`Change::base`], [`Change::extra`]). A [`Line`] is what one
//! line of the document's log holds.
//!
//! **What a new version may do.** The rules by which a known kind is refused or applied never change, or two
//! versions of the app would read one log differently. Something new is a new kind behind a higher level: a
//! manager raises the document's level first ([`Line::Raise`]), and an app that does not know the level stops
//! there and says so, when the signed list of releases names the level. Without that word it goes on, signs no
//! snapshot, and reads the log again when the list names it. A kind above the document's level is refused by
//! everybody, old and new.

use std::{collections::BTreeMap, sync::Arc};

use azul_crypto::{hash::Digest, AlgId};

use crate::{
    id::{Actor, Id},
    wire::{Bad, Reader, Writer, MAX_N},
};

/// The highest level of the format this version reads and writes.
pub const LEVEL: u16 = 1;
/// The most bytes of one line of the log. (A line of the space's log takes 64 KiB as text.)
pub const LINE_MAX: usize = 48_000;
/// The most bytes of one value of a field.
pub const VALUE_MAX: usize = 36_000;
/// The most characters one step inserts; longer text is several steps.
pub const TEXT_STEP: usize = 8_000;
/// The most items one step inserts: the rows of the largest sheet.
pub const ITEMS_MAX: u64 = 1 << 20;
/// How deep places lie in each other (a slide, its object, its table, a cell, its text).
pub const DEPTH_MAX: usize = 12;
/// The most attributes of one character.
pub const ATTRS_MAX: usize = 64;

/// The name of a field, a place or an attribute.
pub type Name = Arc<str>;
/// The attributes characters are born with, or have at last.
pub type Attrs = Arc<BTreeMap<Name, Value>>;

/// What has fields and places of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    /// The document.
    Root,
    /// An item of a list, or the mark that begins a block of text.
    Item(Id),
    /// A cell, by the ids of its row and its column.
    Cell(Id, Id),
}

/// What a sequence holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// Characters, and an item where a block begins.
    Text,
    /// Items: slides, objects, sheets, comments.
    List,
    /// The rows or the columns of a grid.
    Axis,
}

/// A sequence, by its owner and its name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place {
    pub owner: Owner,
    pub kind: Kind,
    pub name: Name,
}

impl Place {
    #[must_use]
    pub fn new(owner: Owner, kind: Kind, name: &str) -> Place {
        Place { owner, kind, name: Arc::from(name) }
    }
}

/// A piece of a formula: its words, and the rows, columns and sheets it names by id, so that it follows
/// them when somebody inserts a row.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Text(Arc<str>),
    Row(Id),
    Col(Id),
    Sheet(Id),
}

/// The value of a field or an attribute.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Value {
    /// The field is not there.
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    /// The bits of a number; make one with [`Value::num`], so that equal numbers have equal bits.
    Num(u64),
    Text(Arc<str>),
    Bytes(Arc<[u8]>),
    /// Something of the document.
    Owner(Owner),
    /// A stretch of a sequence, both ends in it.
    Range(Place, Id, Id),
    Formula(Arc<[Part]>),
}

impl Value {
    #[must_use]
    pub fn text(text: &str) -> Value {
        Value::Text(Arc::from(text))
    }

    #[must_use]
    pub fn num(n: f64) -> Value {
        Value::Num(if n.is_nan() { f64::NAN.to_bits() } else { (n + 0.0).to_bits() })
    }

    #[must_use]
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Value::Text(t) => Some(t),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_num(&self) -> Option<f64> {
        match self {
            Value::Num(bits) => Some(f64::from_bits(*bits)),
            _ => None,
        }
    }

    /// About how many bytes it takes in a line.
    #[must_use]
    pub fn size(&self) -> usize {
        match self {
            Value::Text(t) => t.len() + 4,
            Value::Bytes(b) => b.len() + 4,
            Value::Owner(_) => 60,
            Value::Range(p, ..) => 90 + p.name.len(),
            Value::Formula(parts) => parts.iter().map(|p| if let Part::Text(t) = p { t.len() + 4 } else { 12 }).sum(),
            _ => 10,
        }
    }
}

/// Which side of its parent something hangs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    Left,
    Right,
}

/// Where something new goes: before or after something that is there, or into an empty sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct At {
    pub parent: Option<Id>,
    pub side: Side,
}

/// What an insertion brings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Text(String),
    Items(u64),
}

/// A run of ids of one session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Run {
    pub from: Id,
    pub len: u64,
}

/// One step. It takes as many ids as it brings characters or items, and one id if it brings none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// Text says which paragraph it was typed in (`block`, its mark): somebody who deletes that paragraph as a
    /// whole at the same time does not make its words part of the one before.
    Insert { place: Place, at: At, what: What, attrs: Attrs, block: Option<Id> },
    /// Removes what its author saw, by id: what somebody else typed in between stays. With `whole` the marks
    /// among it go with all the text behind them: a paragraph somebody else writes in at the same time
    /// stays a paragraph. (Without it, two paragraphs are joined.)
    Delete { place: Place, runs: Vec<Run>, whole: bool },
    /// Writes a field. A `light` one (the alignment of a paragraph) does not bring back what somebody
    /// else deleted at the same time; the others do.
    Set { owner: Owner, field: Name, value: Value, light: bool },
    /// Puts a value beside a field's own: somebody has to choose.
    Keep { owner: Owner, field: Name, value: Value },
    /// Gives an attribute to everything between two characters.
    Format { place: Place, from: Id, to: Id, key: Name, value: Value },
    /// Puts an item at another place of its list.
    Move { item: Id, place: Place, at: At },
    /// Takes the session's own steps `from..to` back, or does them again.
    Toggle { from: u64, to: u64, undone: bool },
}

impl Op {
    /// How many ids the step takes.
    #[must_use]
    pub fn ids(&self) -> u64 {
        match self {
            Op::Insert { what: What::Text(t), .. } => t.chars().count() as u64,
            Op::Insert { what: What::Items(n), .. } => *n,
            _ => 1,
        }
    }
}

/// Steps of one session, and what their author had seen: everything up to the line [`base`](Change::base),
/// its own steps before, and [`extra`](Change::extra).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub actor: Actor,
    /// The id of the first step; the others follow without a gap.
    pub start: u64,
    pub base: u64,
    /// What came over a peer before it was in the log and these steps need: per session, up to which id.
    pub extra: Vec<(Actor, u64)>,
    /// Milliseconds since 1970 by the author's clock, and later than everything the author had seen. It
    /// only decides between values neither of whose authors saw the other.
    pub stamp: u64,
    pub ops: Vec<Op>,
}

impl Change {
    /// The id after the last step.
    #[must_use]
    pub fn end(&self) -> u64 {
        self.ops.iter().fold(self.start, |n, op| n.saturating_add(op.ids()))
    }

    /// How many steps it takes back or does again.
    #[must_use]
    pub fn reach(&self) -> u64 {
        let ranges = self.ops.iter().map(|op| if let Op::Toggle { from, to, .. } = op { to.saturating_sub(*from) } else { 0 });
        ranges.fold(0, u64::saturating_add)
    }

    /// Whether the two were made with the same knowledge, so that one goes on where the other ends.
    #[must_use]
    pub fn same_head(&self, other: &Change) -> bool {
        self.actor == other.actor && self.base == other.base && self.extra == other.extra && self.stamp == other.stamp
    }

    /// Adds a step. Text typed on behind the last step's is one step with it.
    pub fn push(&mut self, op: Op) {
        let last = Id { actor: self.actor, n: self.end() }.before();
        if let (
            Some(Op::Insert { place, what: What::Text(text), attrs, block, .. }),
            Op::Insert { place: p, at, what: What::Text(more), attrs: a, block: b },
            Some(last),
        ) = (self.ops.last_mut(), &op, last)
        {
            if *place == *p
                && *attrs == *a
                && block == b
                && at.side == Side::Right
                && at.parent == Some(last)
                && text.len() + more.len() <= TEXT_STEP
            {
                text.push_str(more);
                return;
            }
        }
        self.ops.push(op);
    }

    /// Up to which id `other`, which begins at the same one, has the same steps.
    #[must_use]
    pub fn same_until(&self, other: &Change) -> u64 {
        if self.start != other.start || !self.same_head(other) {
            return self.start;
        }
        let mut n = self.start;
        for (a, b) in self.ops.iter().zip(&other.ops) {
            if a == b {
                n += a.ids();
                continue;
            }
            if let (
                Op::Insert { place, at, what: What::Text(x), attrs, block },
                Op::Insert { place: p, at: q, what: What::Text(y), attrs: r, block: b },
            ) = (a, b)
            {
                if place == p && at == q && attrs == r && block == b {
                    n += x.chars().zip(y.chars()).take_while(|(x, y)| x == y).count() as u64;
                }
            }
            break;
        }
        n
    }

    /// The change without the steps before the id `from`; `None` when nothing is left.
    #[must_use]
    pub fn rest(&self, from: u64) -> Option<Change> {
        if from <= self.start {
            return Some(self.clone());
        }
        let mut out = Change { start: from, ops: Vec::new(), ..self.clone() };
        let mut n = self.start;
        for op in &self.ops {
            let ids = op.ids();
            if n >= from {
                out.ops.push(op.clone());
            } else if n + ids > from {
                // Text that was typed on: the rest hangs on the last character before it.
                let cut = from - n;
                match op {
                    Op::Insert { place, what, attrs, block, .. } => out.ops.push(Op::Insert {
                        place: place.clone(),
                        at: At { parent: Some(Id { actor: self.actor, n: from - 1 }), side: Side::Right },
                        what: match what {
                            What::Text(t) => What::Text(t.chars().skip(usize::try_from(cut).unwrap_or(0)).collect()),
                            What::Items(n) => What::Items(n - cut),
                        },
                        attrs: attrs.clone(),
                        block: *block,
                    }),
                    other => out.ops.push(other.clone()),
                }
            }
            n += ids;
        }
        (!out.ops.is_empty()).then_some(out)
    }

    /// The change without the steps from the id `to` on; `None` when nothing is left.
    #[must_use]
    pub fn until(&self, to: u64) -> Option<Change> {
        let mut out = Change { ops: Vec::new(), ..self.clone() };
        let mut n = self.start;
        for op in &self.ops {
            let left = to.saturating_sub(n);
            n += op.ids();
            if op.ids() <= left {
                out.ops.push(op.clone());
                continue;
            }
            if let (Op::Insert { place, at, what, attrs, block }, 1..) = (op, left) {
                let what = match what {
                    What::Text(t) => What::Text(t.chars().take(usize::try_from(left).unwrap_or(usize::MAX)).collect()),
                    What::Items(_) => What::Items(left),
                };
                out.ops.push(Op::Insert { place: place.clone(), at: *at, what, attrs: attrs.clone(), block: *block });
            }
            break;
        }
        (!out.ops.is_empty()).then_some(out)
    }

    /// Its bytes, for a peer or a journal.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        put_change(&mut w, self);
        w.done()
    }

    /// # Errors
    ///
    /// The bytes are no change of this version.
    pub fn decode(bytes: &[u8]) -> Result<Change, Bad> {
        let mut r = Reader::new(bytes);
        let change = get_change(&mut r)?;
        r.end()?;
        Ok(change)
    }
}

/// What a line of a document's log holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Changes(Vec<Change>),
    /// A snapshot of the state after the line `covers` is stored under `digest`. Everybody lets go of
    /// what only an author who had not read the line `floor` could still need. It is at least [`HISTORY`](crate::HISTORY) lines before `covers`, or 0.
    Mark { covers: u64, digest: Digest, floor: u64 },
    /// The snapshot is not what the log says; nobody opens it.
    Reject { digest: Digest },
    /// From here on steps of this level are allowed. It counts when it is the level right after the document's.
    Raise { level: u16 },
}

impl Line {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            Line::Changes(changes) => {
                w.num(1);
                w.size(changes.len());
                for c in changes {
                    put_change(&mut w, c);
                }
            }
            Line::Mark { covers, digest, floor } => {
                w.num(2);
                w.num(*covers);
                put_digest(&mut w, digest);
                w.num(*floor);
            }
            Line::Reject { digest } => {
                w.num(3);
                put_digest(&mut w, digest);
            }
            Line::Raise { level } => {
                w.num(4);
                w.num(u64::from(*level));
            }
        }
        w.done()
    }

    /// # Errors
    ///
    /// The bytes are no line of this version.
    pub fn decode(bytes: &[u8]) -> Result<Line, Bad> {
        if bytes.len() > LINE_MAX {
            return Err(Bad::Length);
        }
        let mut r = Reader::new(bytes);
        let line = match r.num()? {
            1 => {
                let n = r.count()?;
                Line::Changes((0..n).map(|_| get_change(&mut r)).collect::<Result<_, _>>()?)
            }
            2 => Line::Mark { covers: r.small()?, digest: get_digest(&mut r)?, floor: r.small()? },
            3 => Line::Reject { digest: get_digest(&mut r)? },
            4 => Line::Raise { level: u16::try_from(r.num()?).map_err(|_| Bad::Form)? },
            other => return Err(Bad::Unknown(other)),
        };
        r.end()?;
        Ok(line)
    }
}

pub(crate) fn put_digest(w: &mut Writer, d: &Digest) {
    w.num(u64::from(d.alg.0));
    w.bytes(&d.bytes);
}

pub(crate) fn get_digest(r: &mut Reader<'_>) -> Result<Digest, Bad> {
    let alg = AlgId(u16::try_from(r.num()?).map_err(|_| Bad::Form)?);
    let d = Digest { alg, bytes: r.bytes()?.to_vec() };
    if d.well_formed() && !d.bytes.is_empty() { Ok(d) } else { Err(Bad::Form) }
}

pub(crate) fn put_owner(w: &mut Writer, o: &Owner) {
    match o {
        Owner::Root => w.num(0),
        Owner::Item(id) => {
            w.num(1);
            w.id(*id);
        }
        Owner::Cell(row, col) => {
            w.num(2);
            w.id(*row);
            w.id(*col);
        }
    }
}

pub(crate) fn get_owner(r: &mut Reader<'_>) -> Result<Owner, Bad> {
    Ok(match r.num()? {
        0 => Owner::Root,
        1 => Owner::Item(r.id()?),
        2 => Owner::Cell(r.id()?, r.id()?),
        _ => return Err(Bad::Form),
    })
}

pub(crate) fn put_place(w: &mut Writer, p: &Place) {
    w.num(match p.kind {
        Kind::Text => 0,
        Kind::List => 1,
        Kind::Axis => 2,
    });
    w.name(&p.name);
    put_owner(w, &p.owner);
}

pub(crate) fn get_place(r: &mut Reader<'_>) -> Result<Place, Bad> {
    let kind = match r.num()? {
        0 => Kind::Text,
        1 => Kind::List,
        2 => Kind::Axis,
        _ => return Err(Bad::Form),
    };
    let name = r.name()?;
    Ok(Place { owner: get_owner(r)?, kind, name })
}

pub(crate) fn put_value(w: &mut Writer, v: &Value) {
    match v {
        Value::Null => w.num(0),
        Value::Bool(b) => w.num(1 + u64::from(*b)),
        Value::Int(n) => {
            w.num(3);
            w.signed(*n);
        }
        Value::Num(bits) => {
            w.num(4);
            w.raw(&bits.to_le_bytes());
        }
        Value::Text(t) => {
            w.num(5);
            w.bytes(t.as_bytes());
        }
        Value::Bytes(b) => {
            w.num(6);
            w.bytes(b);
        }
        Value::Owner(o) => {
            w.num(7);
            put_owner(w, o);
        }
        Value::Range(p, from, to) => {
            w.num(8);
            put_place(w, p);
            w.id(*from);
            w.id(*to);
        }
        Value::Formula(parts) => {
            w.num(9);
            w.size(parts.len());
            for part in parts.iter() {
                match part {
                    Part::Text(t) => {
                        w.num(0);
                        w.bytes(t.as_bytes());
                    }
                    Part::Row(id) => {
                        w.num(1);
                        w.id(*id);
                    }
                    Part::Col(id) => {
                        w.num(2);
                        w.id(*id);
                    }
                    Part::Sheet(id) => {
                        w.num(3);
                        w.id(*id);
                    }
                }
            }
        }
    }
}

pub(crate) fn get_value(r: &mut Reader<'_>) -> Result<Value, Bad> {
    Ok(match r.num()? {
        0 => Value::Null,
        1 => Value::Bool(false),
        2 => Value::Bool(true),
        3 => Value::Int(r.signed()?),
        4 => {
            let bits = u64::from_le_bytes(r.raw(8)?.try_into().map_err(|_| Bad::Length)?);
            let value = Value::num(f64::from_bits(bits));
            if value != Value::Num(bits) {
                return Err(Bad::Form);
            }
            value
        }
        5 => Value::Text(Arc::from(r.text()?)),
        6 => Value::Bytes(Arc::from(r.bytes()?)),
        7 => Value::Owner(get_owner(r)?),
        8 => Value::Range(get_place(r)?, r.id()?, r.id()?),
        9 => {
            let n = r.count()?;
            let parts = (0..n)
                .map(|_| {
                    Ok(match r.num()? {
                        0 => Part::Text(Arc::from(r.text()?)),
                        1 => Part::Row(r.id()?),
                        2 => Part::Col(r.id()?),
                        3 => Part::Sheet(r.id()?),
                        _ => return Err(Bad::Form),
                    })
                })
                .collect::<Result<Vec<_>, Bad>>()?;
            Value::Formula(Arc::from(parts))
        }
        _ => return Err(Bad::Form),
    })
}

pub(crate) fn put_attrs(w: &mut Writer, attrs: &Attrs) {
    w.size(attrs.len());
    for (key, value) in attrs.iter() {
        w.name(key);
        put_value(w, value);
    }
}

pub(crate) fn get_attrs(r: &mut Reader<'_>) -> Result<Attrs, Bad> {
    let n = r.count()?;
    if n > ATTRS_MAX {
        return Err(Bad::Form);
    }
    let mut attrs = BTreeMap::new();
    for _ in 0..n {
        let key = r.name()?;
        if attrs.insert(key, get_value(r)?).is_some() {
            return Err(Bad::Form);
        }
    }
    Ok(Arc::new(attrs))
}

pub(crate) fn put_at(w: &mut Writer, at: At) {
    match (at.parent, at.side) {
        (None, _) => w.num(0),
        (Some(id), side) => {
            w.num(if side == Side::Left { 1 } else { 2 });
            w.id(id);
        }
    }
}

pub(crate) fn get_at(r: &mut Reader<'_>) -> Result<At, Bad> {
    Ok(match r.num()? {
        0 => At { parent: None, side: Side::Right },
        1 => At { parent: Some(r.id()?), side: Side::Left },
        2 => At { parent: Some(r.id()?), side: Side::Right },
        _ => return Err(Bad::Form),
    })
}

pub(crate) fn put_extra(w: &mut Writer, extra: &[(Actor, u64)]) {
    w.size(extra.len());
    for (actor, to) in extra {
        w.id(Id { actor: *actor, n: *to });
    }
}

pub(crate) fn get_extra(r: &mut Reader<'_>) -> Result<Vec<(Actor, u64)>, Bad> {
    let n = r.count()?;
    let mut extra: Vec<(Actor, u64)> = Vec::new();
    for _ in 0..n {
        let id = r.id()?;
        if extra.last().is_some_and(|last| last.0 >= id.actor) {
            return Err(Bad::Form);
        }
        extra.push((id.actor, id.n));
    }
    Ok(extra)
}

fn put_change(w: &mut Writer, c: &Change) {
    w.id(Id { actor: c.actor, n: c.start });
    w.num(c.base);
    put_extra(w, &c.extra);
    w.num(c.stamp);
    w.size(c.ops.len());
    for op in &c.ops {
        match op {
            Op::Insert { place, at, what, attrs, block } => {
                w.num(match (what, block) {
                    (What::Text(_), None) => 1,
                    (What::Text(_), Some(_)) => 12,
                    (What::Items(_), _) => 2,
                });
                put_place(w, place);
                put_at(w, *at);
                match what {
                    What::Text(t) => w.bytes(t.as_bytes()),
                    What::Items(n) => w.num(*n),
                }
                put_attrs(w, attrs);
                if let (What::Text(_), Some(mark)) = (what, block) {
                    w.id(*mark);
                }
            }
            Op::Delete { place, runs, whole } => {
                w.num(if *whole { 11 } else { 3 });
                put_place(w, place);
                w.size(runs.len());
                for run in runs {
                    w.id(run.from);
                    w.num(run.len);
                }
            }
            Op::Set { owner, field, value, light } => {
                w.num(if *light { 5 } else { 4 });
                put_owner(w, owner);
                w.name(field);
                put_value(w, value);
            }
            Op::Keep { owner, field, value } => {
                w.num(6);
                put_owner(w, owner);
                w.name(field);
                put_value(w, value);
            }
            Op::Format { place, from, to, key, value } => {
                w.num(7);
                put_place(w, place);
                w.id(*from);
                w.id(*to);
                w.name(key);
                put_value(w, value);
            }
            Op::Move { item, place, at } => {
                w.num(8);
                w.id(*item);
                put_place(w, place);
                put_at(w, *at);
            }
            Op::Toggle { from, to, undone } => {
                w.num(if *undone { 9 } else { 10 });
                w.num(*from);
                w.num(*to);
            }
        }
    }
}

fn get_change(r: &mut Reader<'_>) -> Result<Change, Bad> {
    let first = r.id()?;
    let base = r.small()?;
    let extra = get_extra(r)?;
    let stamp = r.small()?;
    let n = r.count()?;
    if n == 0 {
        return Err(Bad::Form);
    }
    let mut change = Change { actor: first.actor, start: first.n, base, extra, stamp, ops: Vec::new() };
    let mut next = first.n;
    for _ in 0..n {
        let tag = r.num()?;
        let op = match tag {
            1 | 2 | 12 => {
                let (place, at) = (get_place(r)?, get_at(r)?);
                let what = if tag != 2 {
                    What::Text(r.text()?.to_string())
                } else {
                    What::Items(r.small()?)
                };
                let attrs = get_attrs(r)?;
                let block = if tag == 12 { Some(r.id()?) } else { None };
                Op::Insert { place, at, what, attrs, block }
            }
            3 | 11 => {
                let place = get_place(r)?;
                let n = r.count()?;
                let runs = (0..n)
                    .map(|_| Ok(Run { from: r.id()?, len: r.small()? }))
                    .collect::<Result<Vec<_>, Bad>>()?;
                Op::Delete { place, runs, whole: tag == 11 }
            }
            4 | 5 => {
                let owner = get_owner(r)?;
                Op::Set { owner, field: r.name()?, value: get_value(r)?, light: tag == 5 }
            }
            6 => {
                let owner = get_owner(r)?;
                Op::Keep { owner, field: r.name()?, value: get_value(r)? }
            }
            7 => {
                let place = get_place(r)?;
                Op::Format { place, from: r.id()?, to: r.id()?, key: r.name()?, value: get_value(r)? }
            }
            8 => {
                let item = r.id()?;
                Op::Move { item, place: get_place(r)?, at: get_at(r)? }
            }
            9 | 10 => Op::Toggle { from: r.small()?, to: r.small()?, undone: tag == 9 },
            other => return Err(Bad::Unknown(other)),
        };
        if op.ids() == 0 {
            return Err(Bad::Form);
        }
        next = next.saturating_add(op.ids());
        if next > MAX_N {
            return Err(Bad::Form);
        }
        change.ops.push(op);
    }
    Ok(change)
}
