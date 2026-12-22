//! What a person did to a document, found by comparing it with what it was: which blocks are the same ones, which were moved, and where every
//! character of the new text was in the old one.
//!
//! [`crate::docx_keep`] uses it to change a Word file in place. A character that was there keeps its run, its formatting and everything that
//! stands beside it in the file.

use std::collections::{HashMap, VecDeque};

/// One step from the old list to the new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Keep(usize, usize),
    Del(usize),
    Ins(usize),
}

/// The most steps a comparison takes. Its memory grows with the square (16 MiB here).
const MAX_STEPS: usize = 2_000;

/// The shortest script (Myers) from `a` to `b`, or `None` when it needs more than `max_d` steps.
pub(crate) fn myers(a: &[u32], b: &[u32], max_d: usize) -> Option<Vec<Op>> {
    let (n, m) = (isize::try_from(a.len()).ok()?, isize::try_from(b.len()).ok()?);
    let max = usize::try_from(n + m).ok()?.min(max_d);
    let width = 2 * max + 3;
    let offset = isize::try_from(max).ok()? + 1;
    let mut v = vec![0isize; width];
    // after each step d, the furthest x on the diagonals -d..=d
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let at = |k: isize| usize::try_from(k + offset).unwrap_or(0);
    let mut reached = false;
    for d in 0..=isize::try_from(max).ok()? {
        let mut k = -d;
        while k <= d {
            let mut x = if k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]) { v[at(k + 1)] } else { v[at(k - 1)] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[usize::try_from(x).ok()?] == b[usize::try_from(y).ok()?] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n && y >= m {
                reached = true;
            }
            k += 2;
        }
        trace.push((-d..=d).map(|k| v[at(k)]).collect());
        if reached {
            break;
        }
    }
    if !reached {
        return None;
    }
    // back from the end: each step d came from a diagonal next to this one
    let (mut x, mut y) = (n, m);
    let mut ops: Vec<Op> = Vec::new();
    for d in (1..trace.len()).rev() {
        let d = isize::try_from(d).ok()?;
        let prev = &trace[usize::try_from(d - 1).ok()?];
        let value = |k: isize| prev[usize::try_from(k + d - 1).unwrap_or(0)];
        let k = x - y;
        let prev_k = if k == -d || (k != d && value(k - 1) < value(k + 1)) { k + 1 } else { k - 1 };
        let (prev_x, prev_y) = (value(prev_k), value(prev_k) - prev_k);
        while x > prev_x && y > prev_y {
            ops.push(Op::Keep(usize::try_from(x - 1).ok()?, usize::try_from(y - 1).ok()?));
            x -= 1;
            y -= 1;
        }
        if x == prev_x {
            ops.push(Op::Ins(usize::try_from(prev_y).ok()?));
        } else {
            ops.push(Op::Del(usize::try_from(prev_x).ok()?));
        }
        x = prev_x;
        y = prev_y;
    }
    while x > 0 && y > 0 {
        ops.push(Op::Keep(usize::try_from(x - 1).ok()?, usize::try_from(y - 1).ok()?));
        x -= 1;
        y -= 1;
    }
    ops.reverse();
    Some(ops)
}

/// Numbers for things: equal things have the same one.
#[derive(Default)]
pub(crate) struct Ids(HashMap<String, u32>);

impl Ids {
    pub(crate) fn of(&mut self, thing: &str) -> u32 {
        let next = u32::try_from(self.0.len()).unwrap_or(u32::MAX);
        *self.0.entry(thing.to_string()).or_insert(next)
    }
}

/// The longest rising run of the second numbers, in the order of the pairs: which pairs keep their order.
fn in_order(pairs: &[(usize, usize)]) -> Vec<usize> {
    // the pair that ends the best run of each length, and the pair before each pair
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; pairs.len()];
    for (n, pair) in pairs.iter().enumerate() {
        let at = ends.partition_point(|&e| pairs[e].1 < pair.1);
        before[n] = at.checked_sub(1).map(|x| ends[x]);
        if at == ends.len() {
            ends.push(n);
        } else {
            ends[at] = n;
        }
    }
    let mut out = Vec::new();
    let mut at = ends.last().copied();
    while let Some(n) = at {
        out.push(n);
        at = before[n];
    }
    out.reverse();
    out
}

/// The things that are in both lists once, as far as they keep their order.
fn anchors(a: &[u32], b: &[u32]) -> Vec<(usize, usize)> {
    let places = |list: &[u32]| {
        let mut out: HashMap<u32, Option<usize>> = HashMap::new();
        for (n, id) in list.iter().enumerate() {
            out.entry(*id).and_modify(|p| *p = None).or_insert(Some(n));
        }
        out
    };
    let (x, y) = (places(a), places(b));
    let mut pairs: Vec<(usize, usize)> = x.iter().filter_map(|(id, at)| Some(((*at)?, (*y.get(id)?)?))).collect();
    pairs.sort_unstable();
    in_order(&pairs).into_iter().map(|n| pairs[n]).collect()
}

/// The steps for which the shortest script is looked for right away.
const FEW_STEPS: usize = 300;
/// How deep the lists are cut at their anchors.
const MAX_CUTS: usize = 24;

/// The script from `a` to `b`. A few changes get the shortest one. Many are cut first at the things that are in both lists once: what was
/// there and is there stays what it is, however much was written between.
pub(crate) fn script(a: &[u32], b: &[u32]) -> Vec<Op> {
    let mut out = Vec::new();
    steps(a, b, (0, 0), 0, &mut out);
    out
}

fn steps(a: &[u32], b: &[u32], at: (usize, usize), depth: usize, out: &mut Vec<Op>) {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - head;
    let tail = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
    let (mid_a, mid_b) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    out.extend((0..head).map(|n| Op::Keep(at.0 + n, at.1 + n)));
    let start = (at.0 + head, at.1 + head);
    let mut push = |ops: Vec<Op>| {
        out.extend(ops.into_iter().map(|op| match op {
            Op::Keep(i, k) => Op::Keep(i + start.0, k + start.1),
            Op::Del(i) => Op::Del(i + start.0),
            Op::Ins(k) => Op::Ins(k + start.1),
        }));
    };
    let all_new = || (0..mid_a.len()).map(Op::Del).chain((0..mid_b.len()).map(Op::Ins)).collect::<Vec<Op>>();
    if mid_a.is_empty() || mid_b.is_empty() {
        push(all_new());
    } else if let Some(ops) = myers(mid_a, mid_b, FEW_STEPS) {
        push(ops);
    } else {
        let cuts = if depth < MAX_CUTS { anchors(mid_a, mid_b) } else { Vec::new() };
        if cuts.is_empty() {
            push(myers(mid_a, mid_b, MAX_STEPS).unwrap_or_else(all_new));
        } else {
            let (mut i, mut k) = (0, 0);
            for (x, y) in cuts {
                steps(&mid_a[i..x], &mid_b[k..y], (start.0 + i, start.1 + k), depth + 1, out);
                out.push(Op::Keep(start.0 + x, start.1 + y));
                (i, k) = (x + 1, y + 1);
            }
            steps(&mid_a[i..], &mid_b[k..], (start.0 + i, start.1 + k), depth + 1, out);
        }
    }
    out.extend((0..tail).map(|n| Op::Keep(at.0 + a.len() - tail + n, at.1 + b.len() - tail + n)));
}

/// Where a character of the new text comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// It is this character of this old text.
    Kept(usize, usize),
    /// It is new. It stands in the place of this old character, when something was typed over.
    New(Option<(usize, usize)>),
}

/// A word, a space, or the end of a text: its text number and its characters.
struct Token {
    id: u32,
    text: usize,
    from: usize,
    to: usize,
    end: bool,
}

fn tokens(texts: &[Vec<char>], ids: &mut Ids) -> Vec<Token> {
    let mut out = Vec::new();
    for (n, text) in texts.iter().enumerate() {
        let mut at = 0;
        while at < text.len() {
            let from = at;
            at += 1;
            if text[from].is_alphanumeric() {
                while at < text.len() && text[at].is_alphanumeric() {
                    at += 1;
                }
            }
            let word: String = text[from..at].iter().collect();
            out.push(Token { id: ids.of(&word), text: n, from, to: at, end: false });
        }
        out.push(Token { id: ids.of("\u{0}end"), text: n, from: text.len(), to: text.len(), end: true });
    }
    out
}

/// For every character of the texts `new`, where it was in the texts `old`.
///
/// Words are compared first, so that a changed word does not take letters of its neighbours. In a changed word the equal start and the
/// equal end are kept.
pub(crate) fn origins(old: &[Vec<char>], new: &[Vec<char>]) -> Vec<Vec<Origin>> {
    let mut ids = Ids::default();
    let (a, b) = (tokens(old, &mut ids), tokens(new, &mut ids));
    let numbers = |list: &[Token]| list.iter().map(|t| t.id).collect::<Vec<u32>>();
    let mut ops = script(&numbers(&a), &numbers(&b));
    drop_islands(&mut ops, &a, &b, old);
    let mut out: Vec<Vec<Origin>> = new.iter().map(|t| vec![Origin::New(None); t.len()]).collect();
    let (mut gone, mut made): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    for op in ops {
        match op {
            Op::Del(i) => gone.push(i),
            Op::Ins(k) => made.push(k),
            Op::Keep(i, k) => {
                replace(&a, &b, old, new, &gone, &made, &mut out);
                gone.clear();
                made.clear();
                let (x, y) = (&a[i], &b[k]);
                for at in 0..x.to - x.from {
                    out[y.text][y.from + at] = Origin::Kept(x.text, x.from + at);
                }
            }
        }
    }
    replace(&a, &b, old, new, &gone, &made, &mut out);
    out
}

/// A few equal letters between two larger changes are chance: they are not kept, so that one change stays one.
fn drop_islands(ops: &mut Vec<Op>, a: &[Token], b: &[Token], old: &[Vec<char>]) {
    let changed = |list: &[Op]| (list.iter().any(|o| matches!(o, Op::Del(_))), list.iter().any(|o| matches!(o, Op::Ins(_))));
    let mut out: Vec<Op> = Vec::with_capacity(ops.len());
    let mut i = 0;
    while i < ops.len() {
        if !matches!(ops[i], Op::Keep(..)) {
            out.push(ops[i]);
            i += 1;
            continue;
        }
        let end = i + ops[i..].iter().take_while(|o| matches!(o, Op::Keep(..))).count();
        let before = out.iter().rposition(|o| matches!(o, Op::Keep(..))).map_or(0, |p| p + 1);
        let after = end + ops[end..].iter().take_while(|o| !matches!(o, Op::Keep(..))).count();
        let (left, right) = (changed(&out[before..]), changed(&ops[end..after]));
        let mut letters = 0;
        let mut ends = false;
        for op in &ops[i..end] {
            if let Op::Keep(x, _) = op {
                ends |= a[*x].end;
                letters += old[a[*x].text][a[*x].from..a[*x].to].iter().filter(|c| c.is_alphanumeric()).count();
            }
        }
        if letters < 3 && !ends && left == (true, true) && right == (true, true) {
            for op in &ops[i..end] {
                if let Op::Keep(x, y) = *op {
                    debug_assert!(y < b.len());
                    out.push(Op::Del(x));
                    out.push(Op::Ins(y));
                }
            }
        } else {
            out.extend_from_slice(&ops[i..end]);
        }
        i = end;
    }
    *ops = out;
}

/// The tokens `made` stand where the tokens `gone` stood: the characters that are the same at the start and at the end are kept, the others
/// know what they replace.
fn replace(a: &[Token], b: &[Token], old: &[Vec<char>], new: &[Vec<char>], gone: &[usize], made: &[usize], out: &mut [Vec<Origin>]) {
    let places = |list: &[usize], tokens: &[Token]| -> Vec<(usize, usize)> { list.iter().flat_map(|&i| (tokens[i].from..tokens[i].to).map(move |c| (i, c))).map(|(i, c)| (tokens[i].text, c)).collect() };
    let (x, y) = (places(gone, a), places(made, b));
    if y.is_empty() {
        return;
    }
    let same = |p: &(usize, usize), q: &(usize, usize)| old[p.0][p.1] == new[q.0][q.1];
    // not over the end of a text: what follows it is another paragraph
    let head = match (x.first(), y.first()) {
        (Some(p0), Some(q0)) => x.iter().zip(&y).take_while(|(p, q)| p.0 == p0.0 && q.0 == q0.0 && same(p, q)).count(),
        _ => 0,
    };
    let room = x.len().min(y.len()) - head;
    let tail = match (x.last(), y.last()) {
        (Some(p1), Some(q1)) => x.iter().rev().zip(y.iter().rev()).take(room).take_while(|(p, q)| p.0 == p1.0 && q.0 == q1.0 && same(p, q)).count(),
        _ => 0,
    };
    let replaced = (head < x.len() - tail).then(|| x[head]);
    for (n, q) in y.iter().enumerate() {
        out[q.0][q.1] = if n < head {
            Origin::Kept(x[n].0, x[n].1)
        } else if n >= y.len() - tail {
            let p = x[x.len() - (y.len() - n)];
            Origin::Kept(p.0, p.1)
        } else {
            Origin::New(replaced)
        };
    }
}

/// How much of the words of two texts is the same, whatever their order, from 0 to 1.
pub(crate) fn likeness(a: &str, b: &str) -> f64 {
    let words = |t: &str| -> Vec<String> { t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect() };
    let (x, y) = (words(a), words(b));
    let longest = x.len().max(y.len());
    if longest == 0 {
        return if a.trim() == b.trim() { 1.0 } else { 0.0 };
    }
    let mut count: HashMap<&str, isize> = HashMap::new();
    for w in &x {
        *count.entry(w.as_str()).or_default() += 1;
    }
    let mut same = 0usize;
    for w in &y {
        if let Some(n) = count.get_mut(w.as_str()).filter(|n| **n > 0) {
            *n -= 1;
            same += 1;
        }
    }
    same as f64 / longest as f64
}

/// A block as the comparison of blocks sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Face {
    /// Everything about the block: two blocks with the same are the same block.
    pub(crate) all: String,
    /// The text of a text block, the cells of a table.
    pub(crate) text: String,
    /// What the block is, as far as one may become the other: `t` text, `T` a table, a picture by its name; anything else alone.
    pub(crate) class: String,
}

/// What became of the old blocks.
#[derive(Debug, Clone, Default)]
pub(crate) struct Fate {
    /// For each new block, the old one it is, when nothing about it changed.
    pub(crate) same: Vec<Option<usize>>,
    /// For each new block, whether that old block stood elsewhere.
    pub(crate) moved: Vec<bool>,
    /// The stretches of blocks that changed: old text blocks and the new ones in their place.
    pub(crate) stretches: Vec<(Vec<usize>, Vec<usize>)>,
    /// Tables and pictures that changed: the old one and the new one.
    pub(crate) pairs: Vec<(usize, usize)>,
}

/// The most old blocks times new blocks that are compared for a move with a change.
const MAX_MOVE_PAIRS: usize = 40_000;
/// How alike two texts are for one to be the other, moved and changed.
const MOVED_LIKENESS: f64 = 0.6;

/// Finds what became of the blocks `old` in the blocks `new`.
pub(crate) fn fate(old: &[Face], new: &[Face]) -> Fate {
    let mut ids = Ids::default();
    let a: Vec<u32> = old.iter().map(|f| ids.of(&f.all)).collect();
    let b: Vec<u32> = new.iter().map(|f| ids.of(&f.all)).collect();
    let ops = script(&a, &b);
    let mut fate = Fate { same: vec![None; new.len()], moved: vec![false; new.len()], ..Fate::default() };
    // the stretches between the blocks that stayed
    let mut raw: Vec<(Vec<usize>, Vec<usize>)> = vec![(Vec::new(), Vec::new())];
    for op in ops {
        let last = raw.len() - 1;
        match op {
            Op::Keep(i, k) => {
                fate.same[k] = Some(i);
                raw.push((Vec::new(), Vec::new()));
            }
            Op::Del(i) => raw[last].0.push(i),
            Op::Ins(k) => raw[last].1.push(k),
        }
    }
    // a block that is gone here and stands there was moved; a page break and a rule are made again
    let movable = |f: &Face| matches!(f.class.as_str(), "t" | "T") && !f.text.trim().is_empty() || f.class.starts_with("image");
    let mut gone: HashMap<&str, VecDeque<usize>> = HashMap::new();
    for &i in raw.iter().flat_map(|(olds, _)| olds).filter(|&&i| movable(&old[i])) {
        gone.entry(old[i].all.as_str()).or_default().push_back(i);
    }
    let mut taken = vec![false; old.len()];
    let mut placed = vec![false; new.len()];
    for k in raw.iter().flat_map(|(_, news)| news).copied().filter(|&k| movable(&new[k])).collect::<Vec<_>>() {
        if let Some(i) = gone.get_mut(new[k].all.as_str()).and_then(VecDeque::pop_front) {
            fate.same[k] = Some(i);
            fate.moved[k] = true;
            taken[i] = true;
            placed[k] = true;
        }
    }
    // the shortest script leaves no two equal blocks in one stretch. Where it was not looked for, what kept its order did not move
    let mut cut: Vec<(Vec<usize>, Vec<usize>)> = Vec::new();
    for (olds, news) in raw {
        let pairs: Vec<(usize, usize)> = news.iter().filter_map(|&k| Some((k, fate.same[k].filter(|i| olds.contains(i))?))).collect();
        let kept: Vec<(usize, usize)> = in_order(&pairs).into_iter().map(|n| pairs[n]).collect();
        let (mut o, mut w) = (0, 0);
        for (k, i) in kept {
            fate.moved[k] = false;
            let (to_o, to_w) = (o + olds[o..].iter().take_while(|&&x| x < i).count(), w + news[w..].iter().take_while(|&&x| x < k).count());
            cut.push((olds[o..to_o].to_vec(), news[w..to_w].to_vec()));
            (o, w) = (to_o + 1, to_w + 1);
        }
        cut.push((olds[o..].to_vec(), news[w..].to_vec()));
    }
    let mut raw = cut;
    for (olds, news) in &mut raw {
        olds.retain(|&i| !taken[i]);
        news.retain(|&k| !placed[k]);
    }
    moved_and_changed(old, new, &mut raw, &mut fate);
    for (olds, news) in raw {
        split_at_pairs(old, new, &olds, &news, &mut fate);
    }
    fate
}

/// A paragraph that is new in one stretch and much like one that is gone in another is that one: a stretch of its own.
fn moved_and_changed(old: &[Face], new: &[Face], raw: &mut [(Vec<usize>, Vec<usize>)], fate: &mut Fate) {
    let long = |f: &Face| f.class == "t" && f.text.chars().filter(|c| c.is_alphanumeric()).count() >= 6;
    let olds: Vec<(usize, usize)> = raw.iter().enumerate().flat_map(|(s, (o, _))| o.iter().map(move |&i| (s, i))).filter(|&(_, i)| long(&old[i])).collect();
    let news: Vec<(usize, usize)> = raw.iter().enumerate().flat_map(|(s, (_, n))| n.iter().map(move |&k| (s, k))).filter(|&(_, k)| long(&new[k])).collect();
    if olds.is_empty() || news.is_empty() || olds.len().saturating_mul(news.len()) > MAX_MOVE_PAIRS {
        return;
    }
    let mut used = vec![false; olds.len()];
    for (s, k) in news {
        // one that has its like in its own stretch was changed in place
        let best_in = |inside: bool, used: &[bool]| {
            olds.iter()
                .enumerate()
                .filter(|(n, (at, _))| !used[*n] && (*at == s) == inside)
                .map(|(n, &(_, i))| (n, i, likeness(&old[i].text, &new[k].text)))
                .max_by(|x, y| x.2.total_cmp(&y.2))
        };
        let inside = best_in(true, &used).map_or(0.0, |b| b.2);
        if let Some((n, i, _)) = best_in(false, &used).filter(|b| b.2 >= MOVED_LIKENESS && b.2 > inside) {
            used[n] = true;
            fate.stretches.push((vec![i], vec![k]));
            fate.moved[k] = true;
            for (o, w) in raw.iter_mut() {
                o.retain(|&x| x != i);
                w.retain(|&x| x != k);
            }
        }
    }
}

/// Pairs the tables and pictures of a stretch in their order, and cuts the stretch at them.
fn split_at_pairs(old: &[Face], new: &[Face], olds: &[usize], news: &[usize], fate: &mut Fate) {
    let solid = |list: &[usize], faces: &[Face]| -> Vec<usize> { list.iter().copied().filter(|&i| faces[i].class != "t").collect() };
    let (x, y) = (solid(olds, old), solid(news, new));
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let mut from = 0;
    for (n, &k) in y.iter().enumerate() {
        let fits = |i: usize| old[i].class == new[k].class;
        let best = x[from..].iter().enumerate().filter(|(_, &i)| fits(i)).map(|(at, &i)| (at, i, likeness(&old[i].text, &new[k].text))).max_by(|p, q| p.2.total_cmp(&q.2).then(q.0.cmp(&p.0)));
        // the only one left, or one that is much like it
        let lonely = y[n..].iter().filter(|&&other| new[other].class == new[k].class).count() >= x[from..].iter().filter(|&&i| fits(i)).count();
        if let Some((at, i, score)) = best.filter(|b| b.2 >= 0.3 || lonely) {
            let _ = score;
            pairs.push((i, k));
            from += at + 1;
        }
    }
    let (mut o, mut w) = (0, 0);
    let text = |list: &[usize], faces: &[Face]| -> Vec<usize> { list.iter().copied().filter(|&i| faces[i].class == "t").collect() };
    for &(i, k) in &pairs {
        let (at_o, at_w) = (olds.iter().position(|&z| z == i).unwrap_or(o), news.iter().position(|&z| z == k).unwrap_or(w));
        let stretch = (text(&olds[o..at_o], old), text(&news[w..at_w], new));
        if !stretch.0.is_empty() || !stretch.1.is_empty() {
            fate.stretches.push(stretch);
        }
        (o, w) = (at_o + 1, at_w + 1);
    }
    let stretch = (text(&olds[o..], old), text(&news[w..], new));
    if !stretch.0.is_empty() || !stretch.1.is_empty() {
        fate.stretches.push(stretch);
    }
    fate.pairs.extend(pairs);
}

#[cfg(test)]
#[path = "keep_diff_test.rs"]
mod keep_diff_test;
