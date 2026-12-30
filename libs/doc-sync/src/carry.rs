//! A person's own steps, done again on another state of the document.
//!
//! Steps name ids. When what they name is let go of (a device was away for longer than the document keeps
//! removed text), when a peer's steps they build on never reached the log, or when a copied device wrote
//! under the same session, they cannot be applied as they are. Then each thing the person did and that
//! still stands on their screen is done again, next to what is still there of what stood around it. Whose
//! a thing is, its id says; nothing of somebody else is done again as one's own.
//!
//! An edit beats a deletion here too: a row, a slide or a table that is gone and that the person wrote in
//! is put in again as they had it.
//!
//! A step that cannot be done again stops none of those behind it. Its words go into the list of kept texts, and when the document is so full that it takes
//! no item any more, to the end of its text.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use crate::{
    edit::{Edit, Refused},
    id::{Actor, Id},
    model::cells_by_rows,
    op::{Attrs, Kind, Name, Op, Owner, Part, Place, Run, Value},
    seq::{byte_at, Stuff},
    state::{State, Write, KEPT},
};

/// The field of a kept text that has the text.
pub(crate) const TEXT: &str = "text";
/// The field that says where it was: the name of the field or the text.
pub(crate) const WAS: &str = "was";

struct Carry<'a, 'b, 'c> {
    to: &'a mut Edit<'b>,
    /// The document of the log before the person's steps.
    base: &'c State,
    /// The person's screen, with their steps.
    mine: &'c State,
    /// The session the steps were made in.
    me: Actor,
    /// New ids of what is put in again, as runs.
    ids: BTreeMap<Id, (u64, Id)>,
    /// Items that are put in again as a whole, with what others wrote in them.
    whole: BTreeSet<Id>,
    cells: BTreeMap<Place, BTreeSet<(Id, Id)>>,
    /// The cells there are now, by row and by column.
    crossing: BTreeMap<Id, BTreeSet<Owner>>,
    /// The words that found no place, each with the name of the field or the text it was in.
    left: Vec<(Name, String)>,
}

/// Does on `to` what the session `me` did on `mine` and what is not in the log.
///
/// # Errors
///
/// Only when the person of `to` may not write. What else is refused takes its words to [`keep`], and the steps behind it are done.
pub(crate) fn carry(to: &mut Edit<'_>, base: &State, mine: &State, me: Actor) -> Result<(), Refused> {
    let mut crossing: BTreeMap<Id, BTreeSet<Owner>> = BTreeMap::new();
    for (row, col) in cells_by_rows(to.state).into_values().flatten() {
        crossing.entry(row).or_default().insert(Owner::Cell(row, col));
        crossing.entry(col).or_default().insert(Owner::Cell(row, col));
    }
    let cells = cells_by_rows(mine);
    let mut carry = Carry { to, base, mine, me, ids: BTreeMap::new(), whole: BTreeSet::new(), cells, crossing, left: Vec::new() };
    carry.owner(Owner::Root, false)?;
    let left = std::mem::take(&mut carry.left);
    keep(to, left)
}

/// What a step gave; `None`: the document cannot take it, and the next steps go on. An error is one about the person, and then none is done.
fn if_it_fits<T>(done: Result<T, Refused>) -> Result<Option<T>, Refused> {
    match done {
        Ok(done) => Ok(Some(done)),
        Err(Refused::NotThere | Refused::TooBig) => Ok(None),
        Err(why @ (Refused::NotAllowed | Refused::Stopped)) => Err(why),
    }
}

/// The value as words, for a value whose field is gone.
pub(crate) fn words(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.to_string()),
        // Its rows and columns are not known here; its words are.
        Value::Formula(parts) => Some(parts.iter().map(|p| if let Part::Text(t) = p { &**t } else { "?" }).collect()),
        Value::Num(bits) => Some(f64::from_bits(*bits).to_string()),
        Value::Int(n) => Some(n.to_string()),
        Value::Bytes(bytes) => Some(format!("({} bytes)", bytes.len())),
        _ => None,
    }
}

/// Puts texts into the list of kept ones. A document that takes no item any more has them at the end of its text.
pub(crate) fn keep(to: &mut Edit<'_>, texts: Vec<(Name, String)>) -> Result<(), Refused> {
    let place = Place::new(Owner::Root, Kind::List, KEPT);
    for (was, text) in texts {
        // A field holds less than a text can have.
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let (head, tail) = rest.split_at(byte_at(rest, 8_000));
            let Some(id) = if_it_fits(to.items(&place, to.count(&place), 1))? else {
                // Text needs no item. A document without any text gets one that is called like the field.
                let there = to.state.places_of(Owner::Root).map(|(p, _)| p).find(|p| p.kind == Kind::Text).cloned();
                let place = there.unwrap_or_else(|| Place { owner: Owner::Root, kind: Kind::Text, name: was.clone() });
                let end = to.count(&place);
                let gap = if end == 0 { "" } else { " " };
                to.text(&place, end, &format!("{gap}{rest}"), &Attrs::default())?;
                break;
            };
            to.set(Owner::Item(id), TEXT, Value::text(head))?;
            to.set(Owner::Item(id), WAS, Value::Text(was.clone()))?;
            rest = tail;
        }
    }
    Ok(())
}

impl<'c> Carry<'_, '_, 'c> {
    /// Whether the step is one that has to be done again.
    fn own(&self, id: Id) -> bool {
        id.actor == self.me && self.mine.is_live(id)
    }

    /// Whether the person took the step back, and the log does not know it yet.
    fn taken_back(&self, id: Id) -> bool {
        id.actor == self.me && self.mine.is_undone(id) && !self.base.is_undone(id)
    }

    fn there(&self, id: Id) -> bool {
        self.to.state.home_of(id).is_some() && self.to.state.shows(id)
    }

    /// The new id of something that was put in again.
    fn put_again(&self, id: Id) -> Option<Id> {
        let (at, (len, new)) = self.ids.range(..=id).next_back()?;
        (at.actor == id.actor && id.n - at.n < *len).then(|| new.plus(id.n - at.n))
    }

    /// What the item is called now; `None`: it is gone.
    fn id(&self, id: Id) -> Option<Id> {
        self.put_again(id).or_else(|| self.there(id).then_some(id))
    }

    fn new_owner(&self, owner: Owner) -> Option<Owner> {
        Some(match owner {
            Owner::Root => Owner::Root,
            Owner::Item(id) => Owner::Item(self.id(id)?),
            Owner::Cell(row, col) => Owner::Cell(self.id(row)?, self.id(col)?),
        })
    }

    fn value(&self, value: &Value) -> Value {
        let new = |id: &Id| self.id(*id).unwrap_or(*id);
        match value {
            Value::Owner(o) => self.new_owner(*o).map_or(Value::Null, Value::Owner),
            Value::Range(place, from, to) => {
                let place = self.new_owner(place.owner).map(|owner| Place { owner, ..place.clone() });
                let seq = place.as_ref().and_then(|p| self.to.state.places.get(p));
                let end = |id: &Id| self.put_again(*id).or(Some(*id)).filter(|id| seq.is_some_and(|s| s.has(*id)));
                match (&place, end(from), end(to)) {
                    (Some(place), Some(from), Some(to)) => Value::Range(place.clone(), from, to),
                    _ => Value::Null,
                }
            }
            Value::Formula(parts) => Value::Formula(
                parts
                    .iter()
                    .map(|p| match p {
                        Part::Text(t) => Part::Text(t.clone()),
                        Part::Row(id) => Part::Row(new(id)),
                        Part::Col(id) => Part::Col(new(id)),
                        Part::Sheet(id) => Part::Sheet(new(id)),
                    })
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// Whether the item, which is not there now, is put in again.
    fn again(&self, item: Id, whole: bool) -> bool {
        whole
            || self.own(item)
            || self.brought_back(item)
            || self.mine.wrote_live(item, self.me)
            || (self.mine.typed_live(item, self.me) && !self.to.state.is_joined(item))
    }

    /// Whether the person took their own deletion of it back.
    fn brought_back(&self, id: Id) -> bool {
        let seq = self.mine.home_of(id).and_then(|p| self.mine.places.get(p));
        seq.and_then(|s| s.find(id).map(|(ix, _)| s.span(ix))).is_some_and(|s| s.dels.iter().any(|d| self.taken_back(*d)))
    }

    /// Everything of the person in `owner`. `whole`: everything there is in it.
    fn owner(&mut self, owner: Owner, whole: bool) -> Result<(), Refused> {
        let Some(new) = self.new_owner(owner) else { return Ok(()) };
        self.fields(owner, new, whole);
        let mine = self.mine;
        let places: Vec<&'c Place> = mine.places_of(owner).map(|(p, _)| p).collect();
        for place in places.iter().filter(|p| p.kind == Kind::Axis) {
            self.sequence(place, new, whole)?;
        }
        for place in places.iter().filter(|p| p.kind != Kind::Axis) {
            self.sequence(place, new, whole)?;
        }
        for place in places.iter().filter(|p| p.kind == Kind::Axis) {
            for (row, col) in self.cells.get(*place).cloned().unwrap_or_default() {
                if mine.shows(row) && mine.shows(col) {
                    let whole = whole || self.whole.contains(&row) || self.whole.contains(&col);
                    self.owner(Owner::Cell(row, col), whole)?;
                }
            }
        }
        Ok(())
    }

    fn fields(&mut self, owner: Owner, new: Owner, whole: bool) {
        let mine = self.mine;
        let first = (owner, Arc::from(""));
        for ((_, name), writes) in mine.regs.range(first..).take_while(|((o, _), _)| *o == owner) {
            if name.starts_with('@') {
                continue;
            }
            let (shown, beside) = mine.pick(writes);
            let shown = shown.and_then(|ix| writes.get(ix));
            let beside: Vec<&Write> = beside.iter().filter_map(|ix| writes.get(*ix)).collect();
            let now = self.to.state.shown_write(new, name).cloned();
            let same = |v: &Value| now.as_ref().map_or(&Value::Null, |n| &n.value) == v;
            // Whether all that is there now was on the person's screen when they wrote `by`: a write replaces
            // what waits beside a field as well.
            let standing = self.to.state.standing_writes(new, name);
            let known = |n: &Id| writes.iter().any(|x| x.id == *n);
            let replaces = |by: Id| standing.iter().all(|n| known(n) && mine.seen(by, *n));
            if let Some(w) = shown.filter(|w| whole || self.own(w.id)) {
                let value = self.value(&w.value);
                if same(&value) {
                    // Somebody wrote the same.
                } else if standing.is_empty() || replaces(w.id) {
                    self.to.push(Op::Set { owner: new, field: name.clone(), value, light: w.light });
                } else if value != Value::Null {
                    self.to.push(Op::Keep { owner: new, field: name.clone(), value });
                }
            } else if now.as_ref().is_some_and(|n| standing == [n.id] && self.taken_back(n.id)) {
                // (If somebody's value waits beside it, that stays, and the field as it is.)
                let value = shown.map_or(Value::Null, |w| self.value(&w.value));
                self.to.push(Op::Set { owner: new, field: name.clone(), value, light: false });
            }
            for w in beside {
                if whole || self.own(w.id) {
                    let value = self.value(&w.value);
                    let field = self.to.state.field(new, name);
                    if field.shown != value && !field.beside.iter().any(|b| b.1 == value) {
                        self.to.push(Op::Keep { owner: new, field: name.clone(), value });
                    }
                }
            }
        }
    }

    /// Whether everything that is in `owner` now was on the person's screen: then they may delete it.
    fn known(&self, owner: Owner) -> bool {
        let (now, mine) = (&*self.to.state, self.mine);
        let first = (owner, Arc::from(""));
        let fields = now.regs.range(first..).take_while(|((o, _), _)| *o == owner).all(|(key, writes)| {
            let (shown, beside) = now.pick(writes);
            let known = |w: &Write| w.light || mine.regs.get(key).is_some_and(|m| m.iter().any(|x| x.id == w.id));
            shown.into_iter().chain(beside).filter_map(|ix| writes.get(ix)).all(known)
        });
        let places = || {
            now.places_of(owner).all(|(place, seq)| {
                seq.iter().filter(|s| s.shown).all(|s| {
                    let known = mine.places.get(place).is_some_and(|m| m.has_run(s.id, s.len));
                    known
                        && match (&s.stuff, place.kind) {
                            (Stuff::Text(_), _) => true,
                            // The cells of a grid are found by its rows.
                            (_, Kind::Axis) => {
                                let mut cells = self.crossing.range(s.id..=s.last()).flat_map(|(_, cells)| cells);
                                cells.all(|cell| self.known(*cell))
                            }
                            (Stuff::Slot(item), _) => self.known(Owner::Item(*item)),
                            _ => (0..s.len).all(|k| self.known(Owner::Item(s.id.plus(k)))),
                        }
                })
            })
        };
        let cells = || match owner {
            Owner::Item(id) => self.crossing.get(&id).into_iter().flatten().all(|cell| self.known(*cell)),
            _ => true,
        };
        fields && places() && cells()
    }

    /// Notes the words of the person in `owner`, which the document cannot take. `whole`: all words in it.
    fn leave(&mut self, owner: Owner, whole: bool) {
        let mine = self.mine;
        // Of a kept text its words, and not where it once was.
        let is_kept = matches!(owner, Owner::Item(id) if mine.home_of(id).is_some_and(|place| &*place.name == KEPT));
        let first = (owner, Arc::from(""));
        for ((_, name), writes) in mine.regs.range(first..).take_while(|((o, _), _)| *o == owner) {
            if name.starts_with('@') || (is_kept && &**name == WAS) {
                continue;
            }
            let (shown, beside) = mine.pick(writes);
            for w in shown.into_iter().chain(beside).filter_map(|ix| writes.get(ix)) {
                // (How a thing looks is no text.)
                if !w.light && (whole || self.own(w.id)) {
                    self.left.extend(words(&w.value).map(|text| (name.clone(), text)));
                }
            }
        }
        let places: Vec<&'c Place> = mine.places_of(owner).map(|(p, _)| p).collect();
        for place in places {
            if place.kind == Kind::Axis {
                for (row, col) in self.cells.get(place).cloned().unwrap_or_default() {
                    if mine.shows(row) && mine.shows(col) {
                        self.leave(Owner::Cell(row, col), whole);
                    }
                }
                continue;
            }
            // One text for each paragraph.
            let mut line = String::new();
            for seg in mine.segments(place) {
                let mut at = 0;
                while at < seg.len {
                    let (id, item) = (seg.id.plus(at), seg.item.plus(at));
                    if let Some(text) = seg.text {
                        let n = mine.same_change(id).min(seg.len - at);
                        if whole || self.own(id) {
                            let rest = text.get(byte_at(text, at)..).unwrap_or_default();
                            line.push_str(rest.get(..byte_at(rest, n)).unwrap_or_default());
                        }
                        at += n;
                        continue;
                    }
                    self.left.push((place.name.clone(), std::mem::take(&mut line)));
                    if self.again(item, whole) {
                        self.leave(Owner::Item(item), whole || !self.own(item));
                    }
                    at += 1;
                }
            }
            self.left.push((place.name.clone(), line));
        }
    }

    /// Types `text` again. Its last character; `None`: there is no place for it.
    fn text(&mut self, to: &Place, at: u64, text: &str, attrs: &Attrs) -> Result<Option<Id>, Refused> {
        if let Some(last) = if_it_fits(self.to.text(to, at, text, attrs))? {
            return Ok(last);
        }
        // Text is typed with few attributes. It can have got more by formats, and gets them by formats again.
        let Some(last) = if_it_fits(self.to.text(to, at, text, &Attrs::default()))? else {
            self.left.push((to.name.clone(), text.to_string()));
            return Ok(None);
        };
        let first = last.and_then(|l| Some(Id { n: (l.n + 1).checked_sub(text.chars().count() as u64)?, ..l }));
        if let (Some(from), Some(last)) = (first, last) {
            for (key, value) in attrs.iter() {
                self.to.push(Op::Format { place: to.clone(), from, to: last, key: key.clone(), value: value.clone() });
            }
        }
        Ok(last)
    }

    /// How a piece of the person's screen goes on: for how many ids nothing changes.
    fn piece(&self, to: &Place, id: Id, most: u64) -> (Option<bool>, u64) {
        let (now, len) = self.to.state.places.get(to).map_or((None, u64::MAX), |s| s.reach(id));
        (now, len.min(self.mine.same_change(id)).min(most))
    }

    fn sequence(&mut self, place: &'c Place, owner: Owner, whole: bool) -> Result<(), Refused> {
        let mine = self.mine;
        let to = Place { owner, ..place.clone() };
        let segments = mine.segments(place);
        // Places are kept by id: what is put in can bring a paragraph beside it back, or take it away.
        // What is on the person's screen before the first thing that is still there goes before that.
        let mut before: Option<Id> = None;
        let mut first: Option<Id> = None;
        'find: for seg in &segments {
            let mut at = 0;
            while at < seg.len {
                if place.kind == Kind::List {
                    first = Some(seg.item.plus(at)).filter(|i| self.to.index_of_item(&to, *i).is_some());
                    at += 1;
                } else {
                    let (now, n) = self.piece(&to, seg.id.plus(at), seg.len - at);
                    first = Some(seg.id.plus(at)).filter(|_| now == Some(true));
                    at += n;
                }
                if first.is_some() {
                    break 'find;
                }
            }
        }
        // What is still there, by its place on the person's screen.
        let mut stays: Vec<(u64, Id, u64)> = Vec::new();
        let mut inner: Vec<Id> = Vec::new();
        let mut screen = 0;
        for seg in &segments {
            let mut at = 0;
            while at < seg.len {
                let (id, item) = (seg.id.plus(at), seg.item.plus(at));
                if place.kind == Kind::List {
                    at += 1;
                    match self.to.index_of_item(&to, item) {
                        Some(now) => {
                            if mine.slot_of(item).is_some_and(|slot| self.own(slot)) {
                                let next = before.and_then(|b| self.to.index_of_item(&to, b)).map_or(0, |b| b + 1);
                                // (An item that cannot go there stays where it is, with all that is in it.)
                                let _done = if_it_fits(self.to.move_item(&to, item, if now < next { next - 1 } else { next }))?;
                            }
                            before = Some(item);
                        }
                        None if self.again(item, whole) => {
                            let next = self.behind(&to, before, first);
                            let Some(new) = if_it_fits(self.to.items(&to, next, 1))? else {
                                self.leave(Owner::Item(item), whole || !self.own(item));
                                continue;
                            };
                            self.put(item, 1, new);
                            before = Some(new);
                        }
                        None => continue,
                    }
                    inner.push(item);
                    continue;
                }
                let (now, mut n) = self.piece(&to, id, seg.len - at);
                if now == Some(true) {
                    before = Some(id.plus(n - 1));
                    stays.push((screen + at, id, n));
                    if seg.text.is_none() && place.kind == Kind::Text {
                        inner.extend((0..n).map(|k| id.plus(k)));
                    }
                    at += n;
                    continue;
                }
                let next = self.behind(&to, before, first);
                if let Some(text) = seg.text {
                    let (span, _) = mine.places.get(place).and_then(|s| s.find(id)).unwrap_or_default();
                    let back = mine.places.get(place).is_some_and(|s| s.span(span).dels.iter().any(|d| self.taken_back(*d)));
                    if whole || back || self.own(id) {
                        let rest = text.get(byte_at(text, at)..).unwrap_or_default();
                        let attrs: &Attrs = &seg.attrs;
                        // drop: byte_at is always the beginning of a character or the end of the text, so there is such a part
                        let last = self.text(&to, next, rest.get(..byte_at(rest, n)).unwrap_or_default(), attrs)?;
                        if let Some(first) = last.and_then(|l| Some(Id { n: l.n.checked_sub(n - 1)?, ..l })) {
                            self.ids.insert(id, (n, first));
                        }
                        before = last.or(before);
                    }
                } else {
                    // Rows and marks: all of a piece, or one by one those that are put in again.
                    if !(whole || self.own(id)) {
                        let later = (0..n).find(|k| self.again(id.plus(*k), false));
                        match later {
                            Some(0) => n = 1,
                            Some(k) => {
                                at += k;
                                continue;
                            }
                            None => {
                                at += n;
                                continue;
                            }
                        }
                    }
                    let Some(new) = if_it_fits(self.to.items(&to, next, n))? else {
                        // The text behind a mark goes on without it, in the paragraph before.
                        for item in (0..n).map(|k| id.plus(k)) {
                            self.leave(Owner::Item(item), whole || !self.own(item));
                        }
                        at += n;
                        continue;
                    };
                    self.put(id, n, new);
                    before = Some(new.plus(n - 1));
                    if place.kind == Kind::Text {
                        inner.extend((0..n).map(|k| id.plus(k)));
                    }
                }
                at += n;
            }
            screen += seg.len;
        }
        for item in inner {
            let whole = whole || self.whole.contains(&item);
            self.owner(Owner::Item(item), whole)?;
        }
        if !whole {
            self.formats(place, &to, &stays);
            self.removed(place, &to);
        }
        Ok(())
    }

    /// The place behind `before`, or else the one before `first`, or the end.
    fn behind(&self, to: &Place, before: Option<Id>, first: Option<Id>) -> u64 {
        let index = |id: Id| match to.kind {
            Kind::List => self.to.index_of_item(to, id).map(|i| (i, true)),
            _ => self.to.state.places.get(to).and_then(|s| s.index_of(id)),
        };
        match (before.and_then(index), first.and_then(index)) {
            (Some((at, shown)), _) => at + u64::from(shown),
            (None, Some((at, _))) => at,
            (None, None) => self.to.count(to),
        }
    }

    fn put(&mut self, id: Id, n: u64, new: Id) {
        self.ids.insert(id, (n, new));
        if !self.own(id) {
            self.whole.extend((0..n).map(|k| id.plus(k)));
        }
    }

    /// The person's formats, on what is still there of what they covered. (What is put in again has them.)
    fn formats(&mut self, place: &Place, to: &Place, stays: &[(u64, Id, u64)]) {
        let mine = self.mine;
        let Some(seq) = mine.places.get(place) else { return };
        for (id, mark) in mine.marks.iter().filter(|(_, m)| m.place == *place) {
            if !self.own(*id) || mine.is_undone(*id) {
                continue;
            }
            let (Some((from, _)), Some((last, shown))) = (seq.index_of(mark.from), seq.index_of(mark.to)) else { continue };
            let end = last + u64::from(shown);
            let mut inside = stays.iter().filter_map(|(at, id, n)| {
                let (a, b) = ((*at).max(from), (at + n).min(end));
                (a < b).then(|| (id.plus(a - at), id.plus(b - 1 - at)))
            });
            if let Some((first, mut last)) = inside.next() {
                if let Some(l) = inside.last() {
                    last = l.1;
                }
                self.to.push(Op::Format {
                    place: to.clone(),
                    from: first,
                    to: last,
                    key: mark.key.clone(),
                    value: mark.value.clone(),
                });
            }
        }
    }

    /// Deletes what the person deleted and is still there. Not a row or an object that somebody wrote in
    /// since.
    fn removed(&mut self, place: &Place, to: &Place) {
        let mine = self.mine;
        let Some(seq) = mine.places.get(place) else { return };
        let mut runs: Vec<Run> = Vec::new();
        let mut blocks: Vec<Run> = Vec::new();
        for span in seq.iter().filter(|s| !s.dead && !matches!(s.stuff, Stuff::Slot(_) | Stuff::Gone)) {
            let deleted = span.dels.iter().any(|d| self.own(*d) && !mine.is_undone(*d));
            let mut at = 0;
            while at < span.len {
                let id = span.id.plus(at);
                let is_text = matches!(span.stuff, Stuff::Text(_));
                let (now, n) = self.piece(to, id, span.len - at);
                at += n;
                if !(deleted || self.taken_back(id)) || (is_text && now != Some(true)) || now.is_none() {
                    continue;
                }
                if is_text {
                    runs.push(Run { from: id, len: n });
                    continue;
                }
                if place.kind == Kind::Text && span.dels.iter().any(|d| self.own(*d) && mine.whole.contains(d)) {
                    // Whole paragraphs, but those somebody else wrote in.
                    let news = |mark: Id| {
                        let typed = self.to.state.inside.get(&mark);
                        typed.is_some_and(|runs| !runs.iter().all(|r| seq.has_run(r.from, r.len)))
                    };
                    let marks = (0..n).map(|k| id.plus(k)).filter(|m| self.there(*m) && !mine.shows(*m));
                    let gone = marks.filter(|m| self.known(Owner::Item(*m)) && !news(*m));
                    blocks.extend(gone.map(|m| Run { from: m, len: 1 }));
                    continue;
                }
                let mut from = id;
                for item in (0..n).map(|k| id.plus(k)) {
                    if !(self.there(item) && mine.home_of(item).is_some() && !mine.shows(item) && self.known(Owner::Item(item))) {
                        if item > from {
                            runs.push(Run { from, len: item.n - from.n });
                        }
                        from = item.plus(1);
                    }
                }
                if from < id.plus(n) {
                    runs.push(Run { from, len: id.n + n - from.n });
                }
            }
        }
        for (mut runs, whole) in [(runs, false), (blocks, true)] {
            runs.sort_unstable();
            self.to.delete_ids(to, &runs, whole);
        }
    }
}
