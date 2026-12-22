//! A sequence with stable ids: the characters of a text, the items of a list, the rows of a sheet.
//!
//! Every element hangs on another one, to its left or its right (the tree of Fugue, Weidner and Kleppmann
//! 2023). The order is the walk of the tree: what hangs left, the element, what hangs right, and among
//! those on one side the smaller key first. So the order follows from the elements alone, not from the way
//! they arrived, and text two people type at one place does not mix letter by letter.
//!
//! Elements with ids in a row, each to the right of the one before, are one [`Span`]. A removed element
//! stays as long as somebody may still name it; [`Seq::prune`] takes out the ones nobody can.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use crate::{
    id::Id,
    op::{At, Attrs, Run, Side},
    wire::Bad,
};

/// The most spans of a chunk; a chunk knows how many shown elements it has.
const CHUNK: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stuff {
    Text(String),
    Items,
    /// The place an item was moved to.
    Slot(Id),
    /// A removed element that only holds the order.
    Gone,
}

#[derive(Clone, Debug)]
pub(crate) struct Span {
    pub id: Id,
    pub len: u64,
    pub stuff: Stuff,
    pub parent: Option<Id>,
    pub side: Side,
    /// What it is sorted by among its siblings: its id, or that of the removed element it stands in for.
    pub key: Id,
    pub attrs: Attrs,
    /// The deletions that name it and may still be taken back, sorted.
    pub dels: Vec<Id>,
    /// Removed for good.
    pub dead: bool,
    pub shown: bool,
    chunk: u32,
}

impl Span {
    pub(crate) fn new(id: Id, len: u64, stuff: Stuff, at: At, attrs: Attrs) -> Span {
        Span {
            id,
            len,
            stuff,
            parent: at.parent,
            side: at.side,
            key: id,
            attrs,
            dels: Vec::new(),
            dead: false,
            shown: true,
            chunk: 0,
        }
    }

    pub(crate) fn last(&self) -> Id {
        self.id.plus(self.len.saturating_sub(1))
    }

    /// Whether it simply goes on where the id before it ends.
    pub(crate) fn chained(&self) -> bool {
        self.side == Side::Right && self.key == self.id && self.parent.is_some() && self.parent == self.id.before()
    }

    /// Whether `next`, the span behind it, is one with it.
    pub(crate) fn joins(&self, next: &Span) -> bool {
        next.chained()
            && next.id == self.id.plus(self.len)
            && self.dead == next.dead
            && self.dels == next.dels
            && self.attrs == next.attrs
            && matches!(
                (&self.stuff, &next.stuff),
                (Stuff::Text(_), Stuff::Text(_)) | (Stuff::Items, Stuff::Items) | (Stuff::Gone, Stuff::Gone)
            )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Kid {
    key: Id,
    id: Id,
}

/// What hangs on an element, besides the one that goes on behind it.
#[derive(Clone, Debug, Default)]
struct Kids {
    left: Vec<Kid>,
    right: Vec<Kid>,
}

#[derive(Clone, Debug, Default)]
struct Chunk {
    spans: Vec<u32>,
    shown: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct Seq {
    spans: Vec<Span>,
    index: BTreeMap<Id, u32>,
    kids: BTreeMap<Id, Kids>,
    tops: Vec<Kid>,
    chunks: Vec<Chunk>,
    order: Vec<u32>,
    none: Span,
}

impl Default for Seq {
    fn default() -> Seq {
        Seq {
            spans: Vec::new(),
            index: BTreeMap::new(),
            kids: BTreeMap::new(),
            tops: Vec::new(),
            chunks: vec![Chunk::default()],
            order: vec![0],
            none: Span {
                dead: true,
                shown: false,
                ..Span::new(Id::default(), 0, Stuff::Gone, At { parent: None, side: Side::Right }, Arc::default())
            },
        }
    }
}

/// The byte the character `k` of `text` begins at.
pub(crate) fn byte_at(text: &str, k: u64) -> usize {
    let k = usize::try_from(k).unwrap_or(usize::MAX);
    if text.is_ascii() {
        return k.min(text.len());
    }
    text.char_indices().nth(k).map_or(text.len(), |(at, _)| at)
}

impl Seq {
    pub(crate) fn span(&self, ix: u32) -> &Span {
        self.spans.get(ix as usize).unwrap_or(&self.none)
    }

    /// The span `id` is in, and how far in.
    pub(crate) fn find(&self, id: Id) -> Option<(u32, u64)> {
        let (from, ix) = self.index.range(..=id).next_back()?;
        let off = id.n - from.n.min(id.n);
        (from.actor == id.actor && off < self.span(*ix).len).then_some((*ix, off))
    }

    pub(crate) fn has(&self, id: Id) -> bool {
        self.find(id).is_some()
    }

    /// Whether `id` is shown (`None`: it is not here), and for how many ids from it on that is so.
    pub(crate) fn reach(&self, id: Id) -> (Option<bool>, u64) {
        if let Some((ix, off)) = self.find(id) {
            let span = self.span(ix);
            return (Some(span.shown), span.len - off);
        }
        let next = self.index.range(id..).next().filter(|(at, _)| at.actor == id.actor);
        (None, next.map_or(u64::MAX, |(at, _)| at.n - id.n))
    }

    /// The character `id`; `None`: it is not here, or it was let go of.
    pub(crate) fn char_at(&self, id: Id) -> Option<char> {
        let (ix, off) = self.find(id)?;
        match &self.span(ix).stuff {
            Stuff::Text(t) => t.get(byte_at(t, off)..)?.chars().next(),
            _ => None,
        }
    }

    /// Whether every id of the run is here.
    pub(crate) fn has_run(&self, from: Id, len: u64) -> bool {
        let mut at = from;
        let end = from.plus(len);
        while at < end {
            let Some((ix, off)) = self.find(at) else { return false };
            at = at.plus(self.span(ix).len - off);
        }
        true
    }

    /// The spans in order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Span> {
        self.order
            .iter()
            .filter_map(|c| self.chunks.get(*c as usize))
            .flat_map(|c| c.spans.iter())
            .map(|ix| self.span(*ix))
    }

    /// How many shown elements there are.
    pub(crate) fn len(&self) -> u64 {
        self.order.iter().filter_map(|c| self.chunks.get(*c as usize)).map(|c| c.shown).sum()
    }

    /// The shown element at `index`.
    pub(crate) fn id_at(&self, index: u64) -> Option<Id> {
        let mut left = index;
        for c in &self.order {
            let chunk = self.chunks.get(*c as usize)?;
            if left >= chunk.shown {
                left -= chunk.shown;
                continue;
            }
            for ix in &chunk.spans {
                let span = self.span(*ix);
                if !span.shown {
                    continue;
                }
                if left < span.len {
                    return Some(span.id.plus(left));
                }
                left -= span.len;
            }
        }
        None
    }

    /// The spans the shown elements `index..index + count` are in: from which one of the span on, how many.
    fn window(&self, index: u64, count: u64) -> Vec<(&Span, u64, u64)> {
        let (mut skip, mut left, mut out) = (index, count, Vec::new());
        for chunk in self.order.iter().filter_map(|c| self.chunks.get(*c as usize)) {
            if left == 0 {
                break;
            }
            if skip >= chunk.shown {
                skip -= chunk.shown;
                continue;
            }
            for span in chunk.spans.iter().map(|ix| self.span(*ix)).filter(|s| s.shown) {
                if skip >= span.len {
                    skip -= span.len;
                    continue;
                }
                let len = (span.len - skip).min(left);
                if len == 0 {
                    break;
                }
                out.push((span, skip, len));
                (skip, left) = (0, left - len);
            }
        }
        out
    }

    /// The marks among the shown elements `index..index + count` whose block is among them as a whole.
    pub(crate) fn whole_blocks(&self, index: u64, count: u64) -> Vec<Id> {
        let mut marks: Vec<Id> = Vec::new();
        for (span, off, len) in self.window(index, count) {
            if matches!(span.stuff, Stuff::Items) {
                marks.extend((off..off + len).map(|k| span.id.plus(k)));
            }
        }
        // The last one's text goes on, unless the next thing is a mark.
        let next = self.window(index.saturating_add(count), 1);
        if next.first().is_some_and(|(span, ..)| !matches!(span.stuff, Stuff::Items)) {
            marks.pop();
        }
        marks.sort_unstable();
        marks
    }

    /// The shown elements `index..index + count`, as runs of ids; a moved item by its own id.
    pub(crate) fn shown_runs(&self, index: u64, count: u64) -> Vec<Run> {
        let mut out: Vec<Run> = Vec::new();
        for (span, off, len) in self.window(index, count) {
            let from = if let Stuff::Slot(item) = &span.stuff { *item } else { span.id.plus(off) };
            out.push(Run { from, len });
        }
        out.sort_unstable();
        let mut runs: Vec<Run> = Vec::new();
        for run in out {
            match runs.last_mut() {
                Some(last) if last.from.plus(last.len) == run.from => last.len += run.len,
                _ => runs.push(run),
            }
        }
        runs
    }

    /// How many shown elements are before `id`, and whether it is shown itself.
    pub(crate) fn index_of(&self, id: Id) -> Option<(u64, bool)> {
        let (ix, off) = self.find(id)?;
        let span = self.span(ix);
        let mut n = 0;
        for c in &self.order {
            let chunk = self.chunks.get(*c as usize)?;
            if *c != span.chunk {
                n += chunk.shown;
                continue;
            }
            for other in &chunk.spans {
                if *other == ix {
                    return Some(if span.shown { (n + off, true) } else { (n, false) });
                }
                let other = self.span(*other);
                n += if other.shown { other.len } else { 0 };
            }
        }
        None
    }

    fn chain_after(&self, last: Id) -> Option<Id> {
        let next = last.plus(1);
        self.index.get(&next).filter(|ix| self.span(**ix).chained()).map(|_| next)
    }

    fn has_right(&self, id: Id) -> bool {
        self.kids.get(&id).is_some_and(|k| !k.right.is_empty())
            || self.find(id).is_some_and(|(ix, off)| off + 1 < self.span(ix).len || self.chain_after(id).is_some())
    }

    /// Whether `id`, which comes after `on`, is in what hangs on it.
    fn hangs_on(&self, mut id: Id, on: Id) -> bool {
        let place = |id: Id| {
            let (ix, off) = self.find(id)?;
            let (at, pos) = self.spot_of(ix)?;
            Some((at, pos, off))
        };
        let limit = place(on);
        while let Some((ix, off)) = self.find(id) {
            let span = self.span(ix);
            if span.id.actor == on.actor && span.id.n <= on.n && on.n - span.id.n < off {
                return true;
            }
            match span.parent {
                Some(p) if p == on => return true,
                // All that hangs on it comes after it.
                Some(p) if place(p) > limit => id = p,
                _ => return false,
            }
        }
        false
    }

    /// Where something goes that is to be shown at `index`. Only shown elements are named: a removed one
    /// may be gone when the step arrives.
    pub(crate) fn at(&self, index: u64) -> At {
        let left = index.checked_sub(1).and_then(|i| self.id_at(i));
        let right = self.id_at(index);
        match (left, right) {
            (Some(l), Some(r)) if self.has_right(l) && self.hangs_on(r, l) => At { parent: Some(r), side: Side::Left },
            (Some(l), _) => At { parent: Some(l), side: Side::Right },
            (None, Some(r)) => At { parent: Some(r), side: Side::Left },
            (None, None) => At { parent: None, side: Side::Right },
        }
    }

    /// The last element of what hangs on `id` and behind it.
    fn last_of(&self, mut id: Id) -> Id {
        'down: loop {
            let Some((ix, _)) = self.find(id) else { return id };
            let end = self.span(ix).last();
            for (at, kids) in self.kids.range(id..=end) {
                let Some(last) = kids.right.last() else { continue };
                let chain = if *at < end { Some(at.plus(1)) } else { self.chain_after(end) };
                if chain.is_none_or(|c| last.key > c) {
                    id = last.id;
                    continue 'down;
                }
            }
            match self.chain_after(end) {
                Some(next) => id = next,
                None => return end,
            }
        }
    }

    /// The first element of what hangs on `id` and before it.
    fn first_of(&self, mut id: Id) -> Id {
        while let Some(first) = self.kids.get(&id).and_then(|k| k.left.first()) {
            id = first.id;
        }
        id
    }

    /// Puts a new span where its parent, side and key say. Its ids are new here and its parent is not.
    pub(crate) fn insert(&mut self, mut span: Span) {
        let after = self.spot(&span);
        let chained = span.chained();
        // Typing goes on: one span grows instead of a new one for each letter.
        if let (Some(ix), true) = (after, span.shown) {
            let before = self.span(ix);
            if before.shown && before.joins(&span) {
                let (len, chunk) = (span.len, before.chunk);
                if let Some(before) = self.spans.get_mut(ix as usize) {
                    before.len += len;
                    if let (Stuff::Text(a), Stuff::Text(b)) = (&mut before.stuff, &span.stuff) {
                        a.push_str(b);
                    }
                }
                if let Some(c) = self.chunks.get_mut(chunk as usize) {
                    c.shown += len;
                }
                return;
            }
        }
        if !chained {
            self.hang(span.parent, span.side, Kid { key: span.key, id: span.id });
        }
        span.chunk = 0;
        self.place(after, span);
    }

    fn hang(&mut self, parent: Option<Id>, side: Side, kid: Kid) {
        let list = match parent {
            None => &mut self.tops,
            Some(p) => {
                let kids = self.kids.entry(p).or_default();
                if side == Side::Left { &mut kids.left } else { &mut kids.right }
            }
        };
        let at = list.partition_point(|k| *k < kid);
        list.insert(at, kid);
    }

    /// The span the new one goes behind; `None` at the start.
    fn spot(&mut self, span: &Span) -> Option<u32> {
        let empty = Vec::new();
        let list = match span.parent {
            None => &self.tops,
            Some(p) => self.kids.get(&p).map_or(&empty, |k| if span.side == Side::Left { &k.left } else { &k.right }),
        };
        let cut = list.partition_point(|k| k.key < span.key);
        let mut before = cut.checked_sub(1).and_then(|i| list.get(i)).copied();
        let behind = list.get(cut).copied();
        if let (Some(p), Side::Right) = (span.parent, span.side) {
            let next = p.plus(1);
            let goes_on =
                self.find(p).is_some_and(|(ix, off)| off + 1 < self.span(ix).len) || self.chain_after(p).is_some();
            if goes_on && next < span.key && before.is_none_or(|b| b.key < next) {
                before = Some(Kid { key: next, id: next });
            }
        }
        if let Some(b) = before {
            let last = self.last_of(b.id);
            return self.find(last).map(|(ix, _)| ix);
        }
        match (span.parent, span.side) {
            (None, _) => None,
            (Some(p), Side::Right) => {
                let (ix, off) = self.find(p)?;
                self.split(ix, off + 1);
                Some(ix)
            }
            (Some(p), Side::Left) => {
                let first = self.first_of(behind.map_or(p, |k| k.id));
                let (ix, off) = self.find(first)?;
                if off > 0 {
                    self.split(ix, off);
                    return Some(ix);
                }
                self.ahead(ix)
            }
        }
    }

    /// The span before `ix`.
    fn ahead(&self, ix: u32) -> Option<u32> {
        let chunk = self.span(ix).chunk;
        let at = self.order.iter().position(|c| *c == chunk)?;
        let spans = &self.chunks.get(chunk as usize)?.spans;
        let pos = spans.iter().position(|s| *s == ix)?;
        if let Some(before) = pos.checked_sub(1) {
            return spans.get(before).copied();
        }
        self.order.get(..at)?.iter().rev().find_map(|c| self.chunks.get(*c as usize)?.spans.last().copied())
    }

    fn place(&mut self, after: Option<u32>, mut span: Span) -> u32 {
        let ix = self.spans.len() as u32;
        let chunk = after.map_or_else(|| self.order.first().copied().unwrap_or(0), |a| self.span(a).chunk);
        span.chunk = chunk;
        let shown = if span.shown { span.len } else { 0 };
        self.index.insert(span.id, ix);
        self.spans.push(span);
        let Some(c) = self.chunks.get_mut(chunk as usize) else { return ix };
        let at = after.and_then(|a| c.spans.iter().position(|s| *s == a)).map_or(0, |p| p + 1);
        c.spans.insert(at, ix);
        c.shown += shown;
        if c.spans.len() > CHUNK {
            let tail = c.spans.split_off(CHUNK / 2);
            let new = self.chunks.len() as u32;
            let mut moved = 0;
            for s in &tail {
                if let Some(s) = self.spans.get_mut(*s as usize) {
                    s.chunk = new;
                    moved += if s.shown { s.len } else { 0 };
                }
            }
            if let Some(c) = self.chunks.get_mut(chunk as usize) {
                c.shown -= moved;
            }
            self.chunks.push(Chunk { spans: tail, shown: moved });
            let at = self.order.iter().position(|c| *c == chunk).map_or(self.order.len(), |p| p + 1);
            self.order.insert(at, new);
        }
        ix
    }

    /// Cuts the span `ix` so that it ends before its element `off`; the new span is behind it.
    fn split(&mut self, ix: u32, off: u64) {
        let Some(span) = self.spans.get_mut(ix as usize) else { return };
        if off == 0 || off >= span.len {
            return;
        }
        let id = span.id.plus(off);
        let stuff = match &mut span.stuff {
            Stuff::Text(t) => {
                let at = byte_at(t, off);
                Stuff::Text(t.split_off(at))
            }
            other => other.clone(),
        };
        let tail = Span {
            id,
            len: span.len - off,
            stuff,
            parent: id.before(),
            side: Side::Right,
            key: id,
            ..span.clone()
        };
        span.len = off;
        let (shown, chunk, moved) = (tail.shown, span.chunk, tail.len);
        if let (true, Some(c)) = (shown, self.chunks.get_mut(chunk as usize)) {
            c.shown -= moved;
        }
        self.place(Some(ix), tail);
    }

    /// The spans of the run, cut so that none reaches out of it.
    pub(crate) fn carve(&mut self, from: Id, len: u64) -> Vec<u32> {
        let end = from.plus(len);
        for edge in [from, end] {
            if let Some((ix, off)) = self.find(edge) {
                self.split(ix, off);
            }
        }
        self.index.range(from..end).map(|(_, ix)| *ix).collect()
    }

    /// Where the span `ix` is: its chunk's place, and its own in it.
    fn spot_of(&self, ix: u32) -> Option<(usize, usize)> {
        let chunk = self.span(ix).chunk;
        let at = self.order.iter().position(|c| *c == chunk)?;
        Some((at, self.chunks.get(chunk as usize)?.spans.iter().position(|s| *s == ix)?))
    }

    fn chunk_spans(&self, at: usize) -> &[u32] {
        self.order.get(at).and_then(|c| self.chunks.get(*c as usize)).map_or(&[], |c| &c.spans)
    }

    /// The mark of the paragraph something is in that is put in at the shown place `index`.
    pub(crate) fn mark_at(&self, index: u64) -> Option<Id> {
        let last = self.id_at(index.checked_sub(1)?)?;
        let (ix, off) = self.find(last)?;
        if matches!(self.span(ix).stuff, Stuff::Items) {
            return Some(self.span(ix).id.plus(off));
        }
        let (at, pos) = self.spot_of(ix)?;
        let first = self.chunk_spans(at).get(..pos).unwrap_or_default();
        let rest = (0..at).rev().flat_map(|at| self.chunk_spans(at).iter().rev());
        let mut spans = first.iter().rev().chain(rest).map(|ix| self.span(*ix));
        spans.find(|s| s.shown && matches!(s.stuff, Stuff::Items)).map(Span::last)
    }

    pub(crate) fn update(&mut self, ix: u32, change: impl FnOnce(&mut Span)) {
        let Some(span) = self.spans.get_mut(ix as usize) else { return };
        let was = if span.shown { span.len } else { 0 };
        change(span);
        let now = if span.shown { span.len } else { 0 };
        if let Some(c) = self.chunks.get_mut(span.chunk as usize) {
            c.shown = c.shown - was + now;
        }
    }

    /// A sequence of `spans`, which are in order.
    ///
    /// # Errors
    ///
    /// They are not: the order is not the one of their parents, or an id is there twice.
    pub(crate) fn build(spans: Vec<Span>) -> Result<Seq, Bad> {
        let mut seq = Seq { chunks: Vec::new(), order: Vec::new(), ..Seq::default() };
        for (ix, mut span) in spans.into_iter().enumerate() {
            if ix % (CHUNK / 2) == 0 {
                seq.order.push(seq.chunks.len() as u32);
                seq.chunks.push(Chunk::default());
            }
            span.chunk = seq.chunks.len() as u32 - 1;
            if span.len == 0 || (span.parent.is_none() && span.side == Side::Left) {
                return Err(Bad::Form);
            }
            if !span.chained() {
                seq.hang(span.parent, span.side, Kid { key: span.key, id: span.id });
            }
            if let Some(c) = seq.chunks.last_mut() {
                c.spans.push(ix as u32);
                c.shown += if span.shown { span.len } else { 0 };
            }
            if seq.index.insert(span.id, ix as u32).is_some() {
                return Err(Bad::Form);
            }
            seq.spans.push(span);
        }
        if seq.chunks.is_empty() {
            return Ok(Seq::default());
        }
        let mut end: Option<Id> = None;
        for (id, ix) in &seq.index {
            if end.is_some_and(|e| *id < e) {
                return Err(Bad::Form);
            }
            end = Some(id.plus(seq.span(*ix).len));
        }
        if seq.in_order() { Ok(seq) } else { Err(Bad::Form) }
    }

    /// Walks the tree and compares: the order kept is the order of the tree, and nothing is left out.
    pub(crate) fn in_order(&self) -> bool {
        enum Todo {
            Enter(Id),
            Body(Id),
        }
        let mut spans = self.iter();
        let mut now: Option<(Id, Id)> = None;
        let mut seen = |mut from: Id, to: Id| -> bool {
            while from < to {
                let (at, end) = match now {
                    Some(n) if n.0 < n.1 => n,
                    _ => match spans.next() {
                        Some(s) => (s.id, s.id.plus(s.len)),
                        None => return false,
                    },
                };
                if at != from {
                    return false;
                }
                let step = (to.n - from.n).min(end.n - at.n);
                from = from.plus(step);
                now = Some((at.plus(step), end));
            }
            true
        };
        let mut todo: Vec<Todo> = self.tops.iter().rev().map(|k| Todo::Enter(k.id)).collect();
        let mut kids_met = self.tops.len();
        while let Some(next) = todo.pop() {
            match next {
                Todo::Enter(id) => {
                    todo.push(Todo::Body(id));
                    if let Some(k) = self.kids.get(&id) {
                        kids_met += k.left.len();
                        todo.extend(k.left.iter().rev().map(|k| Todo::Enter(k.id)));
                    }
                }
                Todo::Body(id) => {
                    let Some((ix, _)) = self.find(id) else { return false };
                    let end = self.span(ix).last();
                    // Up to the first element something hangs on behind it, or before the next one.
                    let stop = self
                        .kids
                        .range(id..=end)
                        .find_map(|(at, k)| {
                            if *at > id && !k.left.is_empty() {
                                return at.before();
                            }
                            (!k.right.is_empty()).then_some(*at)
                        })
                        .unwrap_or(end);
                    if !seen(id, stop.plus(1)) {
                        return false;
                    }
                    let mut kids = self.kids.get(&stop).map_or_else(Vec::new, |k| k.right.clone());
                    kids_met += kids.len();
                    let chain = if stop < end { Some(stop.plus(1)) } else { self.chain_after(end) };
                    if let Some(c) = chain {
                        kids.push(Kid { key: c, id: c });
                        kids.sort_unstable();
                    }
                    todo.extend(kids.iter().rev().map(|k| Todo::Enter(k.id)));
                }
            }
        }
        // Every element was met, and so was everything that hangs on one.
        let all = self.tops.len() + self.kids.values().map(|k| k.left.len() + k.right.len()).sum::<usize>();
        now.is_none_or(|n| n.0 == n.1) && spans.next().is_none() && kids_met == all
    }

    /// The spans without the dead ones the order does not need. A dead element with one thing left on it
    /// gives that its place; one with more stays, without its content. So at most as many stay as there are
    /// living spans and `pins` (elements a comment or a format names).
    ///
    /// The rule is one for single elements, and what stays must not depend on how this copy happened to cut
    /// its spans: so every dead element that something hangs on, and every pin, is a span of its own first.
    pub(crate) fn prune(mut self, pins: &BTreeSet<Id>) -> Vec<Span> {
        let cuts: Vec<Id> = self.kids.keys().chain(pins).copied().collect();
        for at in cuts {
            if self.find(at).is_some_and(|(ix, _)| self.span(ix).dead) {
                self.carve(at, 1);
            }
        }
        let mut gone: BTreeSet<u32> = BTreeSet::new();
        let mut todo: Vec<u32> = self.index.values().copied().filter(|ix| self.span(*ix).dead).collect();
        while let Some(ix) = todo.pop() {
            let span = self.span(ix).clone();
            if !span.dead || gone.contains(&ix) || pins.range(span.id..=span.last()).next().is_some() {
                continue;
            }
            let mut kids: Vec<Id> = self.kids.get(&span.id).map_or_else(Vec::new, |k| k.left.iter().map(|k| k.id).collect());
            if let Some(k) = self.kids.get(&span.last()) {
                kids.extend(k.right.iter().map(|k| k.id));
            }
            kids.extend(self.chain_after(span.last()));
            if kids.len() > 1 {
                continue;
            }
            self.unhang(&span);
            self.kids.remove(&span.id);
            self.kids.remove(&span.last());
            self.index.remove(&span.id);
            gone.insert(ix);
            if let Some((kid, _)) = kids.first().and_then(|k| self.find(*k)) {
                if let Some(kid) = self.spans.get_mut(kid as usize) {
                    (kid.parent, kid.side, kid.key) = (span.parent, span.side, span.key);
                }
                let id = self.span(kid).id;
                self.hang(span.parent, span.side, Kid { key: span.key, id });
            }
            if let Some((up, _)) = span.parent.and_then(|p| self.find(p)) {
                todo.push(up);
            }
        }
        let order: Vec<u32> = self
            .order
            .iter()
            .filter_map(|c| self.chunks.get(*c as usize))
            .flat_map(|c| c.spans.iter().copied())
            .filter(|ix| !gone.contains(ix))
            .collect();
        let mut out: Vec<Span> = Vec::with_capacity(order.len());
        for ix in order {
            let mut span = self.span(ix).clone();
            if span.dead {
                (span.stuff, span.attrs, span.shown) = (Stuff::Gone, Arc::default(), false);
                span.dels.clear();
            }
            match out.last_mut() {
                Some(last) if last.shown == span.shown && last.joins(&span) => {
                    last.len += span.len;
                    if let (Stuff::Text(a), Stuff::Text(b)) = (&mut last.stuff, &span.stuff) {
                        a.push_str(b);
                    }
                }
                _ => out.push(span),
            }
        }
        out
    }

    fn unhang(&mut self, span: &Span) {
        let list = match span.parent {
            None => Some(&mut self.tops),
            Some(p) => self.kids.get_mut(&p).map(|k| if span.side == Side::Left { &mut k.left } else { &mut k.right }),
        };
        if let Some(list) = list {
            list.retain(|k| k.id != span.id);
        }
    }
}

#[cfg(test)]
#[path = "seq_test.rs"]
mod seq_test;
