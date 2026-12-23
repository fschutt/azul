//! Somebody else changes the document an editor shows: where the places of this person are afterwards, and how
//! another version of the document (an older one, kept for the undo) takes the same change in.

use alloc::{string::String, vec::Vec};
use core::ops::Range;

use crate::widgets::rich_text::doc::{normalize_runs, slice_runs, RichBlock, RichBlockVec, RichTextDoc};

/// The most things that may have gone or come for the change to be told apart; with more, everything from the
/// first to the last of them is one change.
const MOST_EDITS: usize = 400;

/// What went, and what came in its place.
type Change = (Range<usize>, Range<usize>);

/// The changes that make `new` of `old`, in order.
fn changes<T: PartialEq>(old: &[T], new: &[T]) -> Vec<Change> {
    let same = |(a, b): &(&T, &T)| a == b;
    let head = old.iter().zip(new).take_while(same).count();
    let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(same).count();
    let (a, b) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let mut out: Vec<Change> = Vec::new();
    let mut from = (0, 0);
    for to in what_stayed(a, b).into_iter().chain([(a.len(), b.len())]) {
        if from != to {
            out.push((head + from.0..head + to.0, head + from.1..head + to.1));
        }
        from = (to.0 + 1, to.1 + 1);
    }
    out
}

/// The pairs of the same things in `a` and `b`, in order, as many as there are (Myers, "An O(ND) Difference
/// Algorithm": the time goes with the number of edits, not with the length). None with too many edits.
fn what_stayed<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    // `far[k]`: how far in `a` one gets with so many edits, `k` more taken from `b`'s side than from `a`'s.
    let most = MOST_EDITS.min(a.len() + b.len());
    let mut far = vec![0usize; 2 * most + 3];
    let mut steps: Vec<Vec<usize>> = Vec::new();
    // The diagonals are `k = x - y`, kept at `most + 1 + k`.
    let comes_from_above = |far: &[usize], edits: usize, k: usize| {
        let (lowest, highest) = (most + 1 - edits, most + 1 + edits);
        k == lowest || k != highest && far[k - 1] < far[k + 1]
    };
    for edits in 0..=most {
        steps.push(far[most - edits..=most + 2 + edits].to_vec());
        for k in (most + 1 - edits..=most + 1 + edits).step_by(2) {
            let mut x = if comes_from_above(&far, edits, k) { far[k + 1] } else { far[k - 1] + 1 };
            let Some(mut y) = (x + most + 1).checked_sub(k) else {
                continue;
            };
            while x < a.len() && y < b.len() && a[x] == b[y] {
                (x, y) = (x + 1, y + 1);
            }
            far[k] = x;
            if x >= a.len() && y >= b.len() {
                return way_back(&steps, most, a.len(), b.len());
            }
        }
    }
    Vec::new()
}

/// The pairs on the way [`what_stayed`] found, from its end to its start.
fn way_back(steps: &[Vec<usize>], most: usize, mut x: usize, mut y: usize) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    for (edits, far) in steps.iter().enumerate().rev() {
        let at = |k: usize| far[k + edits - most];
        let k = x + most + 1 - y;
        let is_above = k == most + 1 - edits || k != most + 1 + edits && at(k - 1) < at(k + 1);
        let before = if is_above { k + 1 } else { k - 1 };
        let start = if edits == 0 { (0, 0) } else { (at(before), at(before) + most + 1 - before) };
        while x > start.0 && y > start.1 {
            (x, y) = (x - 1, y - 1);
            pairs.push((x, y));
        }
        (x, y) = start;
    }
    pairs.reverse();
    pairs
}

/// The blocks that changed. As many blocks as there were are the same ones with other words in them.
fn block_changes(old: &[RichBlock], new: &[RichBlock]) -> Vec<Change> {
    let one_by_one = |(from, to): Change| -> Vec<Change> {
        if from.len() == to.len() {
            from.zip(to).map(|(i, j)| (i..i + 1, j..j + 1)).collect()
        } else {
            vec![(from, to)]
        }
    };
    changes(old, new).into_iter().flat_map(one_by_one).collect()
}

/// The bytes that changed, whole characters.
fn text_changes(old: &str, new: &str) -> Vec<Change> {
    let bytes = |text: &str| text.char_indices().map(|(at, _)| at).chain([text.len()]).collect::<Vec<_>>();
    let chars = |text: &str| text.chars().collect::<Vec<_>>();
    let (from, to) = (bytes(old), bytes(new));
    let in_bytes = |(a, b): Change| (from[a.start]..from[a.end], to[b.start]..to[b.end]);
    changes(&chars(old), &chars(new)).into_iter().map(in_bytes).collect()
}

/// Where the place `at` is after `changes`: in front of what came in right there, and at the start of a change in
/// the middle of which it was.
///
/// In front: a caret stays behind the letter this person typed last. If it went along with what a colleague types at the same
/// place, the next letter would stand behind the colleague's, theirs behind that one, and the two words would mix letter by letter.
fn after_changes(changes: &[Change], at: usize) -> usize {
    match changes.iter().rfind(|(from, _)| from.start < at) {
        Some((from, to)) if from.end <= at => at - from.end + to.end,
        Some((_, to)) => to.start,
        None => at,
    }
}

/// Where the byte `byte` of block `block` of `old` is in `new`.
pub(crate) fn place_after(old: &[RichBlock], new: &[RichBlock], (block, byte): (usize, usize)) -> (usize, usize) {
    let changes = block_changes(old, new);
    let Some((from, to)) = changes.iter().rfind(|(from, _)| from.start <= block && !from.is_empty() || from.end <= block)
    else {
        return (block, byte);
    };
    if block >= from.end {
        return (block - from.end + to.end, byte);
    }
    // In a text that was changed: its paragraphs one behind the other, as a split and a join see them.
    let joined = |blocks: &[RichBlock]| blocks.iter().map(RichBlock::flat).collect::<Vec<_>>().join("\n");
    let (was, is) = (&old[from.clone()], &new[to.clone()]);
    if is.is_empty() {
        // The block is gone: the end of the one above it, else the start of the document.
        return to.start.checked_sub(1).map_or((0, 0), |above| (above, new[above].flat().len()));
    }
    let before: usize = was[..block - from.start].iter().map(|b| b.flat().len() + 1).sum();
    let mut at = after_changes(&text_changes(&joined(was), &joined(is)), before + byte);
    for (index, block) in is.iter().enumerate() {
        let len = block.flat().len();
        if at <= len {
            return (to.start + index, at);
        }
        at -= len + 1;
    }
    (to.end - 1, is.last().map_or(0, |block| block.flat().len()))
}

/// `mine`, another version of the text `before`, with the change that made `after` of it. `None` when both
/// changed the same words, or the look of the same block.
fn block_with(mine: &RichBlock, before: &RichBlock, after: &RichBlock) -> Option<RichBlock> {
    if mine == before {
        return Some(after.clone());
    }
    let (was, own, is) = (before.flat(), mine.flat(), after.flat());
    let has_look_of_before = |block: &RichBlock| {
        (&block.kind, block.align, block.quote_depth) == (&before.kind, before.align, before.quote_depth)
    };
    let only_formats = |block: &RichBlock, text: &str| text == was && block.runs != before.runs;
    let is_mine_in_formats = only_formats(mine, &own);
    if is_mine_in_formats && only_formats(after, &is) || !has_look_of_before(mine) && !has_look_of_before(after) {
        return None;
    }
    // Who changed formats alone is the ground, and the words of the other one go in.
    let (ground, ground_text, change, change_text) =
        if is_mine_in_formats { (mine, &own, after, &is) } else { (after, &is, mine, &own) };
    let ground_changes = text_changes(&was, ground_text);
    let mut runs = ground.runs.as_ref().to_vec();
    for (from, to) in text_changes(&was, change_text).into_iter().rev() {
        if ground_changes.iter().any(|(other, _)| other.start < from.end && from.start < other.end) {
            return None;
        }
        let start = after_changes(&ground_changes, from.start);
        let end = start + from.len();
        let len = runs.iter().map(|run| run.as_str().len()).sum();
        let mut with = slice_runs(&runs, 0, start);
        with.extend(slice_runs(change.runs.as_ref(), to.start, to.end));
        with.extend(slice_runs(&runs, end, len));
        runs = with;
    }
    normalize_runs(&mut runs);
    let mut block = if has_look_of_before(mine) { after.clone() } else { mine.clone() };
    block.set_runs(runs);
    Some(block)
}

/// Each of `docs`, other versions of `before`, with the change that made `after` of it. One that cannot be put
/// together with it without losing what somebody wrote is `None`.
pub(crate) fn docs_with(docs: Vec<RichTextDoc>, before: &[RichBlock], after: &[RichBlock]) -> Vec<Option<RichTextDoc>> {
    let theirs = block_changes(before, after);
    docs.into_iter().map(|doc| doc_with(doc, before, after, &theirs)).collect()
}

fn doc_with(
    mut doc: RichTextDoc,
    before: &[RichBlock],
    after: &[RichBlock],
    theirs: &[Change],
) -> Option<RichTextDoc> {
    let own = block_changes(before, doc.blocks());
    // Where the blocks from `at` on begin in `doc`; `None` inside of what is different there.
    let in_doc = |at: usize| {
        let passed = own.iter().rfind(|(from, _)| from.start < at || from.is_empty() && from.start <= at);
        match passed {
            None => Some(at),
            Some((from, to)) => (at >= from.end).then(|| at - from.end + to.end),
        }
    };
    let mut blocks = doc.take_blocks();
    for (from, to) in theirs.iter().rev() {
        let touched = own.iter().find(|(own, _)| own.start < from.end && from.start < own.end);
        let (at, new) = match touched {
            None => {
                let start = in_doc(from.start).or_else(|| in_doc(from.end))?;
                (start..start + from.len(), after[to.clone()].to_vec())
            }
            // One paragraph both changed.
            Some((own, there)) if own == from && from.len() == 1 && to.len() == 1 && there.len() == 1 => {
                let block = block_with(&blocks[there.start], &before[from.start], &after[to.start])?;
                (there.clone(), vec![block])
            }
            Some(_) => return None,
        };
        blocks.splice(at, new);
    }
    if blocks.is_empty() {
        // A document has a line to write in.
        blocks.push(RichBlock::paragraph(""));
    }
    doc.put_blocks(blocks);
    Some(doc)
}

/// What two people made of `before` at the same time. Where they changed the same words, the paragraphs of
/// `mine` stand behind those of `after`: nothing is lost.
pub(crate) fn both_of(mine: RichTextDoc, before: &[RichBlock], after: &[RichBlock]) -> RichTextDoc {
    let mut blocks = after.to_vec();
    for (from, to) in block_changes(before, mine.blocks()).into_iter().rev() {
        let end_of = |last: usize| place_after(before, after, (last, before[last].flat().len())).0;
        let behind = from.end.checked_sub(1).map_or(0, |last| end_of(last) + 1);
        blocks.splice(behind..behind, mine.blocks()[to].to_vec());
    }
    let beside = RichTextDoc::from_blocks(blocks);
    docs_with(vec![mine], before, after).pop().flatten().unwrap_or(beside)
}

/// The place `(block, byte)`, or the nearest one with a text when that block has none (a table, a picture):
/// the end of the one above, else the start of the one below.
pub(crate) fn place_with_text(blocks: &[RichBlock], (block, byte): (usize, usize)) -> Option<(usize, usize)> {
    let has_text = |block: &RichBlock| block.kind.has_text();
    if blocks.get(block).is_some_and(has_text) {
        return Some((block, byte.min(blocks[block].flat().len())));
    }
    let above = blocks[..block.min(blocks.len())].iter().rposition(has_text);
    above.map(|at| (at, blocks[at].flat().len())).or_else(|| blocks.iter().position(has_text).map(|at| (at, 0)))
}

#[cfg(test)]
#[path = "together_test.rs"]
mod together_test;
