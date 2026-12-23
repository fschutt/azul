//! What a person does, as steps: typing, deleting, formatting, fields, items; and a whole new version of
//! the document as the steps that lead to it ([`Edit::become_node`]).

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    diff::{gaps, matches},
    formula,
    id::{Actor, Id},
    model::{axis, joined, read, Block, Grid, Item, Node, Piece, SHEET_COLS, SHEET_ROWS},
    op::{
        At, Attrs, Change, Kind, Name, Op, Owner, Place, Run, Side, Value, What, ATTRS_MAX, ITEMS_MAX, TEXT_STEP,
        VALUE_MAX,
    },
    seq::byte_at,
    state::{Field, Role, State, COMMENTS, DAY, ITEMS_ALL, KEPT, LIST_STEP, LIVE, NOTES, REACH_MAX},
    wire::{MAX_N, NAME_MAX},
};

/// A change is closed when its steps have about this many bytes.
const CHANGE_FULL: usize = 24_000;
/// Where the first element of a sequence goes.
const START: At = At { parent: None, side: Side::Right };
/// A step names no more sessions than this one by one, if its author's last line says the same.
const EXTRA: usize = 32;
/// The most runs one deletion names.
const RUNS: usize = 400;

/// Why an edit is not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// There is no such place, item or character.
    NotThere,
    /// A value is longer than a line of the log can hold, or a name is none.
    TooBig,
    /// The person may read the document and not change it.
    NotAllowed,
    /// The document needs a newer version of the app.
    Stopped,
}

/// A person's own steps that are in no log yet.
#[derive(Clone, Debug, Default)]
pub(crate) struct Pending {
    pub changes: Vec<Change>,
    /// The last change takes more steps.
    pub open: bool,
    weight: usize,
    /// The line up to which all who are connected have read the log. Steps name what they need from the lines
    /// after it one by one: who has not read those lines, but has the steps from their author, shows them at once.
    pub floor: Option<u64>,
}

/// The document while it is being changed. Every call shows in the next one.
pub struct Edit<'a> {
    pub(crate) state: &'a mut State,
    pub(crate) pending: &'a mut Pending,
    pub(crate) me: Actor,
    pub(crate) now: u64,
    pub(crate) role: Role,
    /// The attributes the app knows; `None`: all there are.
    pub(crate) attributes: Option<Vec<Name>>,
}

fn weight(op: &Op) -> usize {
    match op {
        Op::Insert { what: What::Text(t), attrs, .. } => 60 + t.len() + attrs_size(attrs),
        Op::Insert { attrs, .. } => 60 + attrs_size(attrs),
        Op::Delete { runs, .. } => 60 + runs.len() * 14,
        Op::Set { value, .. } | Op::Keep { value, .. } | Op::Format { value, .. } => 90 + value.size(),
        Op::Move { .. } | Op::Toggle { .. } => 90,
    }
}

fn attrs_size(attrs: &Attrs) -> usize {
    attrs.iter().map(|(k, v)| k.len() + v.size() + 2).sum()
}

fn name_ok(name: &str) -> Result<(), Refused> {
    if name.is_empty() || name.len() > NAME_MAX { Err(Refused::TooBig) } else { Ok(()) }
}

impl Edit<'_> {
    // ==== steps ====

    pub(crate) fn push(&mut self, op: Op) -> Id {
        let needs = self.state.needs(&op);
        let mut full = self.pending.weight > 0 && self.pending.weight + weight(&op) > CHANGE_FULL;
        if let (Op::Toggle { from, to, .. }, Some(last)) = (&op, self.pending.changes.last()) {
            full |= last.reach() > 0 && last.reach() + (to - from) > REACH_MAX / 4;
        }
        let goes_on = self.pending.open && !full && self.pending.changes.last().is_some_and(|c| self.state.knew(c, &needs));
        if !goes_on {
            let base = self.pending.floor.unwrap_or(u64::MAX).max(self.state.horizon).min(self.state.line);
            let mut base = base;
            let mut extra = self.state.after(base, &needs);
            if extra.len() > EXTRA {
                // So much is new since then that naming the own last line is shorter.
                base = self.state.line;
                extra = self.state.after(base, &needs);
            }
            extra.retain(|(actor, _)| *actor != self.me);
            let change = Change {
                actor: self.me,
                start: self.state.next.get(&self.me).copied().unwrap_or(0),
                base,
                extra,
                stamp: self.stamp(),
                ops: Vec::new(),
            };
            self.state.begin(&change, LIVE);
            self.pending.changes.push(change);
            (self.pending.open, self.pending.weight) = (true, 0);
        }
        self.pending.weight += weight(&op);
        let id = Id { actor: self.me, n: self.state.next.get(&self.me).copied().unwrap_or(0) };
        self.state.step(self.me, &op);
        if let Some(change) = self.pending.changes.last_mut() {
            change.push(op);
        }
        id
    }

    /// Later than everything the author has seen; but a clock that is days ahead somewhere does not become
    /// everybody's. (Whoever saw a value replaces it, whatever the stamps are.)
    fn stamp(&self) -> u64 {
        let seen = Some(self.state.clock + 1).filter(|s| *s <= self.now.saturating_add(DAY));
        self.now.max(seen.unwrap_or(0)).min(MAX_N)
    }

    fn len(&self, place: &Place) -> u64 {
        self.state.places.get(place).map_or(0, |s| s.len())
    }

    /// Whether the person may write in `owner`, or in its sequence `place`.
    fn may(&self, owner: Owner, place: Option<&Place>) -> Result<(), Refused> {
        if self.role >= Role::Manage {
            return Ok(());
        }
        // What somebody said in a comment is theirs.
        if let (Owner::Item(id), Some(home)) = (owner, self.state.ancestors(owner).first().and_then(|i| self.state.home_of(*i))) {
            if &*home.name == NOTES && id.actor.person != self.me.person {
                return Err(Refused::NotAllowed);
            }
        }
        if self.role >= Role::Edit {
            return Ok(());
        }
        let top = self.state.ancestors(owner).last().and_then(|i| self.state.home_of(*i)).or(place);
        if top.is_some_and(|t| &*t.name == COMMENTS) { Ok(()) } else { Err(Refused::NotAllowed) }
    }

    fn owner(&self, owner: Owner) -> Result<(), Refused> {
        let there = match owner {
            Owner::Root => true,
            Owner::Item(id) => self.state.home_of(id).is_some(),
            Owner::Cell(row, col) => self.state.home_of(row).is_some() && self.state.home_of(col).is_some(),
        };
        if there { Ok(()) } else { Err(Refused::NotThere) }
    }

    /// How many characters, marks or items `place` shows.
    #[must_use]
    pub fn count(&self, place: &Place) -> u64 {
        self.len(place)
    }

    /// The item shown at `index` of a list.
    #[must_use]
    pub fn item_at(&self, place: &Place, index: u64) -> Option<Id> {
        self.state.places.get(place)?.shown_runs(index, 1).first().map(|r| r.from)
    }

    /// Types `text` so that it begins at `index`. (A mark counts as one character.) Returns the id of its
    /// last character.
    ///
    /// # Errors
    ///
    /// There is no such place, or an attribute is too long.
    pub fn text(&mut self, place: &Place, index: u64, text: &str, attrs: &Attrs) -> Result<Option<Id>, Refused> {
        self.owner(place.owner)?;
        self.may(place.owner, Some(place))?;
        name_ok(&place.name)?;
        if place.kind != Kind::Text || index > self.len(place) {
            return Err(Refused::NotThere);
        }
        if attrs.len() > ATTRS_MAX || attrs_size(attrs) > 2_000 {
            return Err(Refused::TooBig);
        }
        let block = self.state.places.get(place).and_then(|s| s.mark_at(index));
        let (mut last, mut rest) = (None, text);
        while !rest.is_empty() {
            // Four bytes at most for each character: a step stays below a line's length.
            let cut = byte_at(rest, TEXT_STEP as u64);
            let (head, tail) = rest.split_at(cut);
            let spot = match last {
                // The next step goes on behind the last one, whatever is shown around it.
                Some(id) => At { parent: Some(id), side: Side::Right },
                None => self.state.places.get(place).map_or(START, |s| s.at(index)),
            };
            let id = self.push(Op::Insert {
                place: place.clone(),
                at: spot,
                what: What::Text(head.to_string()),
                attrs: attrs.clone(),
                block,
            });
            last = Some(id.plus(head.chars().count() as u64 - 1));
            rest = tail;
        }
        Ok(last)
    }

    /// Types over `count` characters: better than deleting them and typing then, because the new text stays
    /// at its place when somebody else goes on behind the old one at the same time.
    ///
    /// # Errors
    ///
    /// As [`text`](Edit::text) and [`delete`](Edit::delete).
    pub fn replace(&mut self, place: &Place, index: u64, count: u64, text: &str, attrs: &Attrs) -> Result<(), Refused> {
        self.text(place, index, text, attrs)?;
        self.delete(place, index + text.chars().count() as u64, count)
    }

    /// Puts `count` new items at `index`, or marks into a text. Returns the first one's id; the others have the
    /// next ones.
    ///
    /// # Errors
    ///
    /// There is no such place.
    pub fn items(&mut self, place: &Place, index: u64, count: u64) -> Result<Id, Refused> {
        self.owner(place.owner)?;
        self.may(place.owner, Some(place))?;
        name_ok(&place.name)?;
        if index > self.len(place) || count == 0 {
            return Err(Refused::NotThere);
        }
        if place.kind != Kind::Axis && self.state.items.saturating_add(count) > ITEMS_ALL {
            return Err(Refused::TooBig);
        }
        let most = if place.kind == Kind::Axis { ITEMS_MAX } else { LIST_STEP };
        let (mut done, mut first) = (0, None);
        while done < count {
            let n = (count - done).min(most);
            let at = self.state.places.get(place).map_or(START, |s| s.at(index + done));
            let id = self.push(Op::Insert { place: place.clone(), at, what: What::Items(n), attrs: Attrs::default(), block: None });
            first.get_or_insert(id);
            done += n;
        }
        first.ok_or(Refused::NotThere)
    }

    /// Deletes `count` characters or items from `index` on: the ones that are shown there now.
    ///
    /// # Errors
    ///
    /// There are not so many.
    pub fn delete(&mut self, place: &Place, index: u64, count: u64) -> Result<(), Refused> {
        if index.saturating_add(count) > self.len(place) {
            return Err(Refused::NotThere);
        }
        self.may(place.owner, Some(place))?;
        let seq = self.state.places.get(place);
        if self.role < Role::Edit && &*place.name == COMMENTS {
            // A thread others spoke in is not theirs to delete.
            let runs = seq.map_or_else(Vec::new, |s| s.shown_runs(index, count));
            if !runs.iter().all(|r| self.state.said_alone(*r, self.me.person)) {
                return Err(Refused::NotAllowed);
            }
        }
        let marks = seq.filter(|_| place.kind == Kind::Text).map_or_else(Vec::new, |s| s.whole_blocks(index, count));
        let runs = seq.map_or_else(Vec::new, |s| s.shown_runs(index, count));
        self.delete_seen(place, &runs, &marks);
        Ok(())
    }

    /// Where the element behind `id` is.
    fn index_behind(&self, place: &Place, id: Id) -> u64 {
        let at = self.state.places.get(place).and_then(|s| s.index_of(id));
        at.map_or_else(|| self.len(place), |(at, shown)| at + u64::from(shown))
    }

    /// Deletes `runs`; the marks among them that go with all the text behind them are `marks`.
    fn delete_seen(&mut self, place: &Place, runs: &[Run], marks: &[Id]) {
        let whole: Vec<Run> = marks.iter().map(|id| Run { from: *id, len: 1 }).collect();
        let mut parts: Vec<Run> = Vec::new();
        for run in runs {
            let mut from = run.from;
            for mark in whole.iter().filter(|m| run.from <= m.from && m.from < run.from.plus(run.len)) {
                if from < mark.from {
                    parts.push(Run { from, len: mark.from.n - from.n });
                }
                from = mark.from.plus(1);
            }
            if from < run.from.plus(run.len) {
                parts.push(Run { from, len: run.from.n + run.len - from.n });
            }
        }
        self.delete_ids(place, &parts, false);
        self.delete_ids(place, &whole, true);
    }

    pub(crate) fn delete_runs(&mut self, place: &Place, runs: &[Run]) {
        self.delete_ids(place, runs, false);
    }

    pub(crate) fn delete_ids(&mut self, place: &Place, runs: &[Run], whole: bool) {
        for runs in runs.chunks(RUNS) {
            self.push(Op::Delete { place: place.clone(), runs: runs.to_vec(), whole });
        }
    }

    /// Puts an item to where `index` is once it is gone from its old place.
    ///
    /// # Errors
    ///
    /// The item is not shown in this list, or the list is not so long.
    pub fn move_item(&mut self, place: &Place, item: Id, index: u64) -> Result<(), Refused> {
        self.may(place.owner, Some(place))?;
        let now = self.index_of_item(place, item).ok_or(Refused::NotThere)?;
        let seq = self.state.places.get(place).ok_or(Refused::NotThere)?;
        if index >= seq.len() || place.kind != Kind::List {
            return Err(Refused::NotThere);
        }
        if index != now {
            let at = seq.at(if index > now { index + 1 } else { index });
            self.push(Op::Move { item, place: place.clone(), at });
        }
        Ok(())
    }

    /// The value of a field, and what was written in it at the same time.
    #[must_use]
    pub fn field(&self, owner: Owner, field: &str) -> Field {
        self.state.field(owner, field)
    }

    /// Writes a field; [`Value::Null`] takes it away. Writing what it shows decides a conflict.
    ///
    /// # Errors
    ///
    /// There is no such owner, or the value is too long.
    pub fn set(&mut self, owner: Owner, field: &str, value: Value) -> Result<(), Refused> {
        self.write(owner, field, value, false)
    }

    /// Writes a field of the looks: a deletion somebody makes at the same time wins over it.
    ///
    /// # Errors
    ///
    /// As [`set`](Edit::set).
    pub fn set_light(&mut self, owner: Owner, field: &str, value: Value) -> Result<(), Refused> {
        self.write(owner, field, value, true)
    }

    pub(crate) fn write(&mut self, owner: Owner, field: &str, value: Value, light: bool) -> Result<(), Refused> {
        self.owner(owner)?;
        self.may(owner, None)?;
        name_ok(field)?;
        let value = match (&value, owner) {
            (Value::Text(t), Owner::Cell(row, _)) if t.starts_with('=') => formula::read(self.state, row, t),
            _ => value,
        };
        if value.size() > VALUE_MAX {
            return Err(Refused::TooBig);
        }
        let now = self.state.field(owner, field);
        if now.shown != value || !now.beside.is_empty() {
            self.push(Op::Set { owner, field: Arc::from(field), value, light });
        }
        Ok(())
    }

    /// Gives an attribute to `count` characters from `index` on, and to what somebody types between them
    /// at the same time. [`Value::Null`] takes it away.
    ///
    /// # Errors
    ///
    /// There are not so many, or the value is too long.
    pub fn format(&mut self, place: &Place, index: u64, count: u64, key: &str, value: Value) -> Result<(), Refused> {
        name_ok(key)?;
        self.may(place.owner, Some(place))?;
        if value.size() > 2_000 {
            return Err(Refused::TooBig);
        }
        let seq = self.state.places.get(place).ok_or(Refused::NotThere)?;
        let last = index.saturating_add(count).checked_sub(1).ok_or(Refused::NotThere)?;
        let (Some(from), Some(to)) = (seq.id_at(index), seq.id_at(last)) else { return Err(Refused::NotThere) };
        if count > 0 {
            self.push(Op::Format { place: place.clone(), from, to, key: Arc::from(key), value });
        }
        Ok(())
    }

    // ==== a new version ====

    /// The attributes of characters this app knows. [`become_node`](Edit::become_node) leaves the others
    /// alone: an older app does not take away what a newer one put there.
    pub fn knows_attributes(&mut self, names: &[&str]) {
        self.attributes = Some(names.iter().map(|n| Arc::from(*n)).collect());
    }

    /// Makes what `owner` has into `target`, with as few steps as it can. Fields, texts, lists and grids
    /// `target` does not name stay as they are: an app does not delete what it does not know. So an app
    /// names every field it knows, with [`Value::Null`] where there is none.
    ///
    /// # Errors
    ///
    /// A value of `target` is too long; what came before it is changed.
    pub fn become_node(&mut self, owner: Owner, target: &Node) -> Result<(), Refused> {
        let now = read(self.state, owner);
        self.node(owner, &now, target, false)
    }

    /// Adds what `file` has and the document does not. Nothing is removed and no value is replaced: where
    /// both have one, the file's goes beside it.
    pub(crate) fn add_from(&mut self, owner: Owner, file: &Node) -> Result<(), Refused> {
        let now = read(self.state, owner);
        self.add_node(owner, &now, file)
    }

    fn add_node(&mut self, owner: Owner, now: &Node, file: &Node) -> Result<(), Refused> {
        for (name, value) in file.fields.iter().filter(|(_, v)| **v != Value::Null) {
            match now.fields.get(name) {
                None => self.write(owner, name, value.clone(), false)?,
                Some(old) if old == value => {}
                Some(_) => {
                    let value = match (value, owner) {
                        (Value::Text(t), Owner::Cell(row, _)) if t.starts_with('=') => formula::read(self.state, row, t),
                        _ => value.clone(),
                    };
                    if value.size() > VALUE_MAX {
                        return Err(Refused::TooBig);
                    }
                    self.push(Op::Keep { owner, field: name.clone(), value });
                }
            }
        }
        for (name, blocks) in &file.texts {
            let place = Place { owner, kind: Kind::Text, name: name.clone() };
            let old = now.texts.get(name).map_or(&[][..], Vec::as_slice);
            let mut both: Vec<Block> = Vec::new();
            let pairs = matches(old, blocks, |a, b| a.text() == b.text());
            let mut stretches = gaps(&pairs, old.len(), blocks.len()).into_iter().peekable();
            let mut at = 0;
            while at <= old.len() {
                while let Some(((_, i1), (j0, j1))) = stretches.next_if(|((i0, _), _)| *i0 == at) {
                    both.extend(old.get(at..i1).unwrap_or_default().iter().cloned());
                    // Behind the document's own paragraphs, those only the file has.
                    both.extend(blocks.get(j0..j1).unwrap_or_default().iter().cloned().map(|b| Block { id: None, ..b }));
                    at = i1;
                }
                both.extend(old.get(at).cloned());
                at += 1;
            }
            self.blocks(&place, old, &both)?;
        }
        for (name, items) in &file.lists {
            let place = Place { owner, kind: Kind::List, name: name.clone() };
            let old = now.lists.get(name).map_or(&[][..], Vec::as_slice);
            let pairs = matches(old, items, |a, b| a.node.same(&b.node));
            let mut both: Vec<Item> = old.to_vec();
            let new = items.iter().enumerate().filter(|(ix, _)| !pairs.iter().any(|p| p.1 == *ix));
            both.extend(new.map(|(_, i)| Item { id: None, node: i.node.clone() }));
            self.list(&place, old, &both)?;
        }
        for (name, grid) in &file.grids {
            let Some(old) = now.grids.get(name) else {
                self.grid(owner, name, None, grid)?;
                continue;
            };
            let blank = Node::default();
            for (at, cell) in &grid.cells {
                let id = |rows: bool, index: u64| self.state.places.get(&axis(owner, name, rows)).and_then(|s| s.id_at(index));
                if let (Some(row), Some(col)) = (id(true, at.0), id(false, at.1)) {
                    self.add_node(Owner::Cell(row, col), old.cells.get(at).unwrap_or(&blank), cell)?;
                }
            }
        }
        Ok(())
    }

    fn node(&mut self, owner: Owner, now: &Node, target: &Node, light: bool) -> Result<(), Refused> {
        for (name, value) in &target.fields {
            if now.fields.get(name).unwrap_or(&Value::Null) != value {
                self.write(owner, name, value.clone(), light)?;
            }
        }
        for (name, blocks) in &target.texts {
            let place = Place { owner, kind: Kind::Text, name: name.clone() };
            self.blocks(&place, now.texts.get(name).map_or(&[], Vec::as_slice), blocks)?;
        }
        for (name, items) in &target.lists {
            let place = Place { owner, kind: Kind::List, name: name.clone() };
            self.list(&place, now.lists.get(name).map_or(&[], Vec::as_slice), items)?;
        }
        for (name, grid) in &target.grids {
            self.grid(owner, name, now.grids.get(name), grid)?;
        }
        Ok(())
    }

    fn blocks(&mut self, place: &Place, now: &[Block], target: &[Block]) -> Result<(), Refused> {
        // A first block that says nothing needs no mark, unless there is one.
        let marked = now.first().is_some_and(|b| b.id.is_some());
        let bare = |ix: usize, b: &Block| {
            ix == 0 && !marked && b.node.is_blank() && (target.len() == 1 || b.pieces.iter().any(|p| !p.text.is_empty()))
        };
        // First the blocks that are the same in everything, then between them those with the same text. (Tables
        // have no text of their own: they are the same when their cells are.)
        let key = |b: &Block| (b.node.clone().without_ids(), b.text());
        let a: Vec<(Node, String)> = now.iter().map(key).collect();
        let b: Vec<(Node, String)> = target.iter().map(key).collect();
        let mut pairs = matches(&a, &b, |x, y| x == y);
        let mut more: Vec<(usize, usize)> = Vec::new();
        for ((i0, i1), (j0, j1)) in gaps(&pairs, a.len(), b.len()) {
            let (a, b) = (a.get(i0..i1).unwrap_or_default(), b.get(j0..j1).unwrap_or_default());
            let alike = |x: &(Node, String), y: &(Node, String)| x.1 == y.1 && x.0.grids == y.0.grids;
            more.extend(matches(a, b, alike).into_iter().map(|(i, j)| (i0 + i, j0 + j)));
        }
        pairs.extend(more);
        pairs.sort_unstable();
        if !marked {
            // A first block without a mark that has to get one is compared character by character.
            let stays = target.first().is_some_and(|b| bare(0, b));
            pairs.retain(|p| p.0 != 0 || (p.1 == 0 && stays));
        }
        let mut starts: Vec<u64> = Vec::with_capacity(now.len() + 1);
        let mut at = 0;
        for block in now {
            starts.push(at);
            at += u64::from(block.id.is_some()) + block.pieces.iter().map(|p| p.text.chars().count() as u64).sum::<u64>();
        }
        starts.push(at);
        for ((i0, i1), (j0, j1)) in gaps(&pairs, now.len(), target.len()).into_iter().rev() {
            let none = Attrs::default();
            let mut old: Vec<El> = Vec::new();
            for block in now.get(i0..i1).unwrap_or_default() {
                if block.id.is_some() {
                    old.push(El::Mark(!block.node.grids.is_empty()));
                }
                old.extend(block.pieces.iter().flat_map(|p| p.text.chars()).map(El::Char));
            }
            let mut new: Vec<El> = Vec::new();
            let mut looks: Vec<&Attrs> = Vec::new();
            for (ix, block) in target.iter().enumerate().take(j1).skip(j0) {
                if !bare(ix, block) {
                    new.push(El::Mark(!block.node.grids.is_empty()));
                    looks.push(&none);
                }
                for piece in &block.pieces {
                    new.extend(piece.text.chars().map(El::Char));
                    looks.resize(new.len(), &piece.attrs);
                }
            }
            let base = starts.get(i0).copied().unwrap_or(at);
            for ((a0, a1), (b0, b1)) in changes(&old, &new).into_iter().rev() {
                // The new goes in before the old goes out: it stands right behind what is before the two.
                // Places are kept by id: a paragraph beside it can come back, or go, by what is put in.
                let seq = self.state.places.get(place);
                let old: Vec<Run> = seq.map_or_else(Vec::new, |s| s.shown_runs(base + a0 as u64, (a1 - a0) as u64));
                let whole = seq.map_or_else(Vec::new, |s| s.whole_blocks(base + a0 as u64, (a1 - a0) as u64));
                let mut to = base + a0 as u64;
                let mut ix = b0;
                while ix < b1 {
                    let attrs = looks.get(ix).copied().unwrap_or(&none);
                    let run = (ix..b1).take_while(|k| {
                        matches!(new.get(*k), Some(El::Char(_))) && looks.get(*k).is_some_and(|l| *l == attrs)
                    });
                    let run = run.count();
                    if run == 0 {
                        let id = self.items(place, to, 1)?;
                        (to, ix) = (self.index_behind(place, id), ix + 1);
                        continue;
                    }
                    let text: String = new
                        .get(ix..ix + run)
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|e| if let El::Char(c) = e { Some(*c) } else { None })
                        .collect();
                    if let Some(id) = self.text(place, to, &text, attrs)? {
                        to = self.index_behind(place, id);
                    }
                    ix += run;
                }
                self.delete_seen(place, &old, &whole);
            }
        }
        // The blocks are there now, and their text; what is left is how they look and what they hold.
        let holder = read(self.state, place.owner);
        let now = holder.texts.get(&place.name).map_or(&[][..], Vec::as_slice);
        let mut index = 0;
        let mut open: BTreeMap<Name, (u64, u64, Value)> = BTreeMap::new();
        for (block, wanted) in now.iter().zip(target) {
            if let Some(id) = block.id {
                index += 1;
                self.node(Owner::Item(id), &block.node, &wanted.node, true)?;
            }
            self.looks(place, &mut index, &block.pieces, &wanted.pieces, &mut open)?;
        }
        self.close_looks(place, &mut open, None)
    }

    /// Compares the attributes of two blocks with the same characters. A format that goes on from block to
    /// block is one step.
    fn looks(
        &mut self,
        place: &Place,
        index: &mut u64,
        now: &[Piece],
        target: &[Piece],
        open: &mut BTreeMap<Name, (u64, u64, Value)>,
    ) -> Result<(), Refused> {
        let target = joined(target.to_vec());
        let mut wanted = target.iter().map(|p| (p.text.chars().count() as u64, &p.attrs));
        let mut next = wanted.next();
        for piece in now {
            let mut left = piece.text.chars().count() as u64;
            while left > 0 {
                let Some((len, attrs)) = next else {
                    *index += left;
                    break;
                };
                let step = left.min(len);
                let mut differ: BTreeMap<Name, Value> = BTreeMap::new();
                for key in piece.attrs.keys().chain(attrs.keys()) {
                    if self.attributes.as_ref().is_some_and(|known| !known.contains(key)) {
                        continue;
                    }
                    let value = attrs.get(key).cloned().unwrap_or_default();
                    if piece.attrs.get(key).cloned().unwrap_or_default() != value {
                        differ.insert(key.clone(), value);
                    }
                }
                self.close_looks(place, open, Some(&differ))?;
                for (key, value) in differ {
                    let run = open.entry(key).or_insert((*index, *index, value));
                    run.1 = *index + step;
                }
                *index += step;
                left -= step;
                next = if len > step { Some((len - step, attrs)) } else { wanted.next() };
            }
        }
        Ok(())
    }

    /// Writes the formats that do not go on in `next`.
    fn close_looks(
        &mut self,
        place: &Place,
        open: &mut BTreeMap<Name, (u64, u64, Value)>,
        next: Option<&BTreeMap<Name, Value>>,
    ) -> Result<(), Refused> {
        let done: Vec<Name> =
            open.iter().filter(|(k, run)| next.and_then(|n| n.get(*k)) != Some(&run.2)).map(|(k, _)| k.clone()).collect();
        for key in done {
            if let Some((from, to, value)) = open.remove(&key) {
                self.format(place, from, to - from, &key, value)?;
            }
        }
        Ok(())
    }

    fn list(&mut self, place: &Place, now: &[Item], target: &[Item]) -> Result<(), Refused> {
        // Who is who: by id, then by what is in it, then by the place between two that are known.
        let mut of: Vec<Option<usize>> = target
            .iter()
            .map(|t| t.id.and_then(|id| now.iter().position(|n| n.id == Some(id))))
            .collect();
        let used = |of: &[Option<usize>], ix: usize| of.contains(&Some(ix));
        let by_id = of.iter().any(Option::is_some);
        let old: Vec<usize> = (0..now.len()).filter(|ix| !used(&of, *ix)).collect();
        let new: Vec<usize> = (0..target.len()).filter(|ix| of.get(*ix) == Some(&None)).collect();
        let same = |i: &usize, j: &usize| matches!((now.get(*i), target.get(*j)), (Some(a), Some(b)) if a.node.same(&b.node));
        let pairs = matches(&old, &new, same);
        let mut who: Vec<(usize, usize)> = pairs.clone();
        if !by_id {
            for ((i0, i1), (j0, j1)) in gaps(&pairs, old.len(), new.len()) {
                who.extend((i0..i1).zip(j0..j1));
            }
        }
        for (i, j) in who {
            if let (Some(i), Some(slot)) = (old.get(i), new.get(j).and_then(|j| of.get_mut(*j))) {
                *slot = Some(*i);
            }
        }
        for (ix, item) in now.iter().enumerate().rev() {
            if let (false, Some(id)) = (used(&of, ix), item.id) {
                self.delete_runs(place, &[Run { from: id, len: 1 }]);
            }
        }
        // The longest run of items that keep their order stays; the others go behind the one before them.
        let kept = rising(&of);
        let mut before: Option<Id> = None;
        let mut placed: Vec<Id> = Vec::with_capacity(target.len());
        for ix in 0..target.len() {
            let old = of.get(ix).copied().flatten().and_then(|i| now.get(i)).and_then(|n| n.id);
            let index = match before {
                None => 0,
                Some(id) => self.index_of_item(place, id).map_or(0, |i| i + 1),
            };
            let id = match old {
                Some(id) => {
                    if !kept.contains(&ix) {
                        let at = self.index_of_item(place, id).ok_or(Refused::NotThere)?;
                        self.move_item(place, id, if at < index { index - 1 } else { index })?;
                    }
                    id
                }
                None => self.items(place, index, 1)?,
            };
            placed.push(id);
            before = Some(id);
        }
        // First the fields and the empty grids of all of them: a formula names another sheet.
        let blank = Node::default();
        let was = |ix: usize| of.get(ix).copied().flatten().and_then(|i| now.get(i)).map_or(&blank, |n| &n.node);
        for (ix, (id, wanted)) in placed.iter().zip(target).enumerate() {
            let fields = Node { fields: wanted.node.fields.clone(), ..Node::default() };
            self.node(Owner::Item(*id), was(ix), &fields, false)?;
            for (name, grid) in wanted.node.grids.iter().filter(|(n, _)| !was(ix).grids.contains_key(*n)) {
                self.axes(Owner::Item(*id), name, grid)?;
            }
        }
        for (ix, (id, wanted)) in placed.iter().zip(target).enumerate() {
            let rest = Node { fields: BTreeMap::new(), ..wanted.node.clone() };
            self.node(Owner::Item(*id), was(ix), &rest, false)?;
        }
        Ok(())
    }

    /// Drops one of the texts that found no place ([`crate::Replica::kept`]).
    ///
    /// # Errors
    ///
    /// It is not there any more, or the person may not write.
    pub fn drop_kept(&mut self, id: Id) -> Result<(), Refused> {
        let place = Place::new(Owner::Root, Kind::List, KEPT);
        let index = self.index_of_item(&place, id).ok_or(Refused::NotThere)?;
        self.delete(&place, index, 1)
    }

    pub(crate) fn index_of_item(&self, place: &Place, item: Id) -> Option<u64> {
        let mut at = 0;
        for seg in self.state.segments(place) {
            if seg.item.actor == item.actor && item.n >= seg.item.n && item.n - seg.item.n < seg.len {
                return Some(at + item.n - seg.item.n);
            }
            at += seg.len;
        }
        None
    }

    /// The rows and columns of a new grid.
    fn axes(&mut self, owner: Owner, name: &Name, target: &Grid) -> Result<(), Refused> {
        for (rows, count) in [(true, target.rows.unwrap_or(SHEET_ROWS)), (false, target.cols.unwrap_or(SHEET_COLS))] {
            let place = axis(owner, name, rows);
            if self.len(&place) == 0 {
                self.items(&place, 0, count.max(1))?;
            }
        }
        Ok(())
    }

    fn grid(&mut self, owner: Owner, name: &Name, now: Option<&Grid>, target: &Grid) -> Result<(), Refused> {
        let (rows, cols) = (axis(owner, name, true), axis(owner, name, false));
        let mut now = match now {
            Some(grid) => grid.clone(),
            None => {
                self.axes(owner, name, target)?;
                Grid { rows: target.rows, cols: target.cols, cells: BTreeMap::new() }
            }
        };
        // Rows and columns that were put in or taken out, seen by what is in them.
        let cols_first = !lines_match(&now, target, true) && lines_match(&now, target, false);
        for is_row in [!cols_first, cols_first] {
            let place = if is_row { &rows } else { &cols };
            if self.lines(place, &now, target, is_row)? {
                now = read(self.state, owner).grids.remove(name).unwrap_or_default();
            }
        }
        let ids = |s: &State, at: (u64, u64)| {
            let id = |place: &Place, index: u64| s.places.get(place).and_then(|q| q.id_at(index));
            Some(Owner::Cell(id(&rows, at.0)?, id(&cols, at.1)?))
        };
        let blank = Node::default();
        for (at, cell) in &now.cells {
            if !target.cells.contains_key(at) {
                let owner = ids(self.state, *at).ok_or(Refused::NotThere)?;
                self.node(owner, cell, &emptied(cell), false)?;
            }
        }
        for (at, cell) in &target.cells {
            let old = now.cells.get(at).unwrap_or(&blank);
            if !old.same(cell) {
                let owner = ids(self.state, *at).ok_or(Refused::NotThere)?;
                self.node(owner, old, cell, false)?;
                // What the cell had and the new one does not name is gone: a grid is given whole.
                let mut rest = emptied(old);
                rest.fields.retain(|k, _| !cell.fields.contains_key(k));
                rest.texts.retain(|k, _| !cell.texts.contains_key(k));
                self.node(owner, old, &rest, false)?;
            }
        }
        Ok(())
    }

    /// Puts in and takes out rows (or columns). Returns whether it did.
    fn lines(&mut self, place: &Place, now: &Grid, target: &Grid, is_row: bool) -> Result<bool, Refused> {
        let count = |g: &Grid| if is_row { g.rows } else { g.cols };
        let (mut a, mut b) = (lines(now, is_row), lines(target, is_row));
        let open = count(target).is_none();
        let full = |g: &Grid, len: usize| usize::try_from(count(g).unwrap_or(0)).unwrap_or(usize::MAX).max(len);
        if open {
            let most = a.len().max(b.len());
            a.resize_with(most, Vec::new);
            b.resize_with(most, Vec::new);
        } else {
            // A table has its counts; they are small.
            let (n, m) = (full(now, a.len()), full(target, b.len()));
            if n.max(m) > 100_000 {
                return Err(Refused::TooBig);
            }
            a.resize_with(n, Vec::new);
            b.resize_with(m, Vec::new);
        }
        let pairs = matches(&a, &b, |x, y| same_line(x, y));
        let mut done = false;
        for ((i0, i1), (j0, j1)) in gaps(&pairs, a.len(), b.len()).into_iter().rev() {
            let (old, new) = (i1 - i0, j1 - j0);
            // Behind the last line of a sheet there is room already.
            if old == new || (open && i1 == a.len() && j1 == b.len()) {
                continue;
            }
            done = true;
            if old > new {
                self.delete(place, (i0 + new) as u64, (old - new) as u64)?;
            } else {
                self.items(place, i1 as u64, (new - old) as u64)?;
            }
        }
        Ok(done)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum El {
    /// The beginning of a block; whether it holds a grid.
    Mark(bool),
    Char(char),
}

/// The stretches in which two texts differ: word by word, then without what their ends have in common.
fn changes(a: &[El], b: &[El]) -> Vec<((usize, usize), (usize, usize))> {
    let words = |els: &[El]| -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = Vec::new();
        let mut in_word = false;
        for (ix, el) in els.iter().enumerate() {
            let letter = matches!(el, El::Char(c) if c.is_alphanumeric());
            match out.last_mut() {
                Some(last) if in_word && letter => last.1 = ix + 1,
                _ => out.push((ix, ix + 1)),
            }
            in_word = letter;
        }
        out
    };
    let (wa, wb) = (words(a), words(b));
    let pairs = matches(&wa, &wb, |x, y| a.get(x.0..x.1) == b.get(y.0..y.1));
    // A space both have between two words that are others is not the same space.
    let word = |p: &(usize, usize)| {
        wa.get(p.0).and_then(|w| a.get(w.0)).is_some_and(|e| matches!(e, El::Mark(_)) || matches!(e, El::Char(c) if c.is_alphanumeric()))
    };
    let mut kept: Vec<(usize, usize)> = Vec::with_capacity(pairs.len());
    for run in pairs.chunk_by(|p, q| q.0 == p.0 + 1 && q.1 == p.1 + 1) {
        let at_start = run.first() == Some(&(0, 0));
        let at_end = run.last().is_some_and(|l| l.0 + 1 == wa.len() && l.1 + 1 == wb.len());
        if at_start || at_end || run.iter().any(word) {
            kept.extend(run);
        }
    }
    let pairs = kept;
    let at = |words: &[(usize, usize)], ix: usize, len: usize| words.get(ix).map_or(len, |w| w.0);
    let mut out = Vec::new();
    for ((i0, i1), (j0, j1)) in gaps(&pairs, wa.len(), wb.len()) {
        let (mut a0, mut a1) = (at(&wa, i0, a.len()), at(&wa, i1, a.len()));
        let (mut b0, mut b1) = (at(&wb, j0, b.len()), at(&wb, j1, b.len()));
        // Letters put into a word leave the word there. Two words that only begin alike are two words.
        let short = (a1 - a0).min(b1 - b0);
        let head = (0..short).take_while(|k| a.get(a0 + k) == b.get(b0 + k)).count();
        let tail = (0..short - head).take_while(|k| a.get(a1 - 1 - k) == b.get(b1 - 1 - k)).count();
        if (head + tail) * 2 >= (a1 - a0).max(b1 - b0) {
            (a0, a1, b0, b1) = (a0 + head, a1 - tail, b0 + head, b1 - tail);
        }
        out.push(((a0, a1), (b0, b1)));
    }
    out
}

/// The places in `of` of the longest rising run.
fn rising(of: &[Option<usize>]) -> Vec<usize> {
    // `ends[k]`: the place of the smallest end of a rising run of k + 1.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; of.len()];
    let value = |ix: usize| of.get(ix).copied().flatten();
    for (ix, v) in of.iter().enumerate() {
        if v.is_none() {
            continue;
        }
        let k = ends.partition_point(|e| value(*e) < *v);
        if let Some(slot) = before.get_mut(ix) {
            *slot = k.checked_sub(1).and_then(|k| ends.get(k)).copied();
        }
        match ends.get_mut(k) {
            Some(end) => *end = ix,
            None => ends.push(ix),
        }
    }
    let mut out = Vec::new();
    let mut at = ends.last().copied();
    while let Some(ix) = at {
        out.push(ix);
        at = before.get(ix).copied().flatten();
    }
    out.reverse();
    out
}

type Line<'a> = Vec<(u64, &'a Node)>;

/// The rows (or columns) up to the last one that has something.
fn lines(grid: &Grid, is_row: bool) -> Vec<Line<'_>> {
    let mut out: Vec<Line<'_>> = Vec::new();
    for ((row, col), node) in grid.cells.iter().filter(|(_, n)| !n.is_blank()) {
        let (line, at) = if is_row { (*row, *col) } else { (*col, *row) };
        let line = usize::try_from(line).unwrap_or(usize::MAX).min(1 << 21);
        if out.len() <= line {
            out.resize_with(line + 1, Vec::new);
        }
        if let Some(l) = out.get_mut(line) {
            l.push((at, node));
        }
    }
    out
}

/// Whether the two have a line that is not empty in common.
fn lines_match(now: &Grid, target: &Grid, is_row: bool) -> bool {
    let (a, b) = (lines(now, is_row), lines(target, is_row));
    matches(&a, &b, |x, y| same_line(x, y)).iter().any(|(i, _)| a.get(*i).is_some_and(|l| !l.is_empty()))
}

fn same_line(a: &Line<'_>, b: &Line<'_>) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.0 == y.0 && x.1.same(y.1))
}

/// `node` with everything it has taken away.
fn emptied(node: &Node) -> Node {
    Node {
        fields: node.fields.keys().map(|k| (k.clone(), Value::Null)).collect(),
        texts: node.texts.keys().map(|k| (k.clone(), Vec::new())).collect(),
        lists: node.lists.keys().map(|k| (k.clone(), Vec::new())).collect(),
        grids: BTreeMap::new(),
    }
}

#[cfg(test)]
#[path = "edit_test.rs"]
mod edit_test;
