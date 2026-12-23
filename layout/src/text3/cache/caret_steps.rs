//! Caret steps the movement functions of [`UnifiedLayout`] have no cluster to start from: the caret
//! typing leaves behind the last character, and the carets of lines without a character.
//!
//! An Enter splices `[.., LineBreak, Text("")]` into the content: a break that is a run of its own,
//! and an empty run for the line behind it. A stretch of runs between two such breaks is a
//! *paragraph* here.

use std::collections::{BTreeMap, BTreeSet};

use azul_core::{
    events::SelectionStep,
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    selection::{CursorAffinity, GraphemeClusterId, TextCursor},
};

use super::{distance_outside, BlankLineStarts, PositionedItem, ShapedCluster, ShapedItem, UnifiedLayout};

/// The run an item of the layout comes from; `None` for one the layout made up (a hyphen at the end of
/// a line).
fn item_source_run(item: &ShapedItem) -> Option<u32> {
    match item {
        ShapedItem::Cluster(_) => item.as_text_cluster().map(|c| c.source_cluster_id.source_run),
        ShapedItem::CombinedBlock { source, .. }
        | ShapedItem::Object { source, .. }
        | ShapedItem::Tab { source, .. }
        | ShapedItem::Break { source, .. } => Some(source.run_index),
    }
}

/// Where a caret can stand in a paragraph.
enum Place<'a> {
    /// At its characters.
    Text(Vec<(&'a PositionedItem, &'a ShapedCluster)>),
    /// On its empty line.
    Blank(TextCursor),
}

/// The runs of one paragraph: from `first`, before `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Paragraph {
    first: u32,
    end: u32,
}

impl Paragraph {
    /// The caret of a paragraph without a character: the empty run of the content that is its line.
    /// `None` when the content has none there - two breaks of an app's text with nothing between them, a
    /// `<br>` that ends its block and opens no line.
    fn empty_caret(self, blank: &BTreeSet<u32>) -> Option<TextCursor> {
        if self.first >= self.end {
            return None;
        }
        let run = *blank.range(self.first..self.end).next()?;
        Some(TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: run,
                start_byte_in_run: 0,
            },
            affinity: CursorAffinity::Leading,
        })
    }
}

/// Where the lines of a text stand, read in one walk over its items: a text of thousands of lines
/// asks this for every line without a character at each click.
struct LinePlaces {
    /// The top and the height of every line with text.
    with_text: BTreeMap<usize, (f32, f32)>,
    /// The run of every line break, in the order of the text, and the line that begins behind the
    /// breaks up to it.
    behind_break: Vec<(u32, usize)>,
    /// Where a line without a character begins.
    blank: BlankLineStarts,
}

impl LinePlaces {
    fn of(layout: &UnifiedLayout) -> Self {
        let mut with_text = BTreeMap::new();
        for (item, _) in layout.text_clusters() {
            let (top, height) = with_text.entry(item.line_index).or_insert((f32::INFINITY, 0.0_f32));
            *top = top.min(item.position.y);
            *height = height.max(item.item.bounds().height);
        }
        let mut behind_break: Vec<(u32, usize)> = layout
            .items
            .iter()
            .filter_map(|item| match &item.item {
                ShapedItem::Break { source, .. } => Some((source.run_index, item.line_index + 1)),
                _ => None,
            })
            .collect();
        behind_break.sort_unstable();
        let mut furthest = 0;
        for (_, line) in &mut behind_break {
            furthest = furthest.max(*line);
            *line = furthest;
        }
        Self { with_text, behind_break, blank: layout.overflow.blank_lines }
    }

    /// How far the line behind a line with text stands below it, near `line`: from the lines with text
    /// themselves, as the glyphs are taller than the line (or lower) whenever the line height says so. The
    /// height of the text where there is one line of it.
    fn pitch_near(&self, line: usize) -> Option<f32> {
        let above = self.with_text.range(..=line).next_back();
        let below = self.with_text.range(line..).next();
        let pair = match (above, below) {
            (Some(above), Some(below)) if above.0 != below.0 => Some((above, below)),
            (Some(last), _) => self.with_text.range(..*last.0).next_back().map(|before| (before, last)),
            (None, Some(first)) => self.with_text.range(first.0 + 1..).next().map(|next| (first, next)),
            (None, None) => None,
        };
        let one = above.or(below).map(|(_, (_, height))| *height);
        #[allow(clippy::cast_precision_loss)] // line counts are small
        pair.map(|((from, (top, _)), (to, (bottom, _)))| (bottom - top) / (to - from) as f32)
            .filter(|pitch| pitch.is_finite() && *pitch > 0.0)
            .or(one)
    }

    /// The place of the line without a character that `run` is: at the start of its line, counted from
    /// the nearest line with text (all lines of such a text have one style).
    fn of_blank_line(&self, run: u32) -> Option<LogicalRect> {
        let before = self.behind_break.partition_point(|(at, _)| *at < run);
        let line = before.checked_sub(1).map_or(0, |at| self.behind_break[at].1);
        let above = self.with_text.range(..=line).next_back();
        let below = self.with_text.range(line..).next();
        let (near, (top, height)) = match (above, below) {
            (Some(above), Some(below)) if below.0 - line < line - above.0 => below,
            (above, below) => above.or(below)?,
        };
        if *height <= 0.0 {
            return None;
        }
        #[allow(clippy::cast_precision_loss)] // line counts are small
        let away = near.abs_diff(line) as f32 * self.pitch_near(line)?;
        Some(LogicalRect {
            origin: LogicalPosition {
                x: self.blank.at(line),
                y: if line > *near { top + away } else { top - away },
            },
            size: LogicalSize { width: 1.0, height: *height },
        })
    }
}

/// The first and the last of some clusters in the order the text is read.
fn first_and_last(clusters: &[(&PositionedItem, &ShapedCluster)]) -> Option<(TextCursor, TextCursor)> {
    let all = || clusters.iter().map(|(_, cluster)| cluster);
    Some((
        all().min_by_key(|c| c.source_cluster_id)?.letters().start(),
        all().max_by_key(|c| c.source_cluster_id)?.letters().end(),
    ))
}

impl UnifiedLayout {
    /// `cursor`, or - when it stands behind the last character of its run, where typing leaves it
    /// and where no cluster begins - the trailing edge of that character: the same place, named by a
    /// cluster that can be drawn and that a step can start from. In a run without a character that has
    /// others on its line (an Enter in front of a bold word leaves one) it is the edge beside it.
    pub(crate) fn on_a_cluster(&self, cursor: TextCursor) -> TextCursor {
        let at = cursor.cluster_id;
        let mut before: Option<&ShapedCluster> = None;
        for (_, cluster) in self.text_clusters() {
            let letters = cluster.letters();
            if letters.holds(at) {
                return cursor;
            }
            if letters.id.source_run == at.source_run
                && letters.id < at
                && before.is_none_or(|b| b.source_cluster_id < letters.id)
            {
                before = Some(cluster);
            }
        }
        if let Some(cluster) = before {
            return cluster.letters().end();
        }
        // An empty run stands among the runs of the text or right behind them: further on is a caret of
        // a text that is gone.
        let last_run = self.items.iter().filter_map(|item| item_source_run(&item.item)).max();
        if last_run.is_none_or(|last| at.source_run > last.saturating_add(1)) {
            return cursor;
        }
        let (all, here) = self.paragraphs(at.source_run);
        let mut own = all.get(here).map_or_else(Vec::new, |paragraph| self.clusters_of(*paragraph));
        // A list item's marker is no text the caret goes to.
        own.retain(|(_, c)| c.marker_position_outside.is_none());
        let beside = |behind: bool| own.iter().map(|(_, c)| *c).filter(move |c| (c.source_cluster_id > at) == behind);
        beside(false)
            .max_by_key(|c| c.source_cluster_id)
            .map(|c| c.letters().end())
            .or_else(|| {
                let next = beside(true).min_by_key(|c| c.source_cluster_id)?;
                Some(next.letters().start())
            })
            .unwrap_or(cursor)
    }

    /// The two ends of a selection on clusters it can be drawn between, in the order of the text, and
    /// the empty lines an end stands on (their carets): those have no character to highlight. `None`
    /// for the ends when no character is between them.
    pub(crate) fn drawable_ends(
        &self,
        start: TextCursor,
        end: TextCursor,
    ) -> (Option<(TextCursor, TextCursor)>, Vec<TextCursor>) {
        let (start, end) = (self.on_a_cluster(start), self.on_a_cluster(end));
        let mut first: Option<&ShapedCluster> = None;
        let mut last: Option<&ShapedCluster> = None;
        let (mut has_start, mut has_end) = (false, false);
        for (_, cluster) in self.text_clusters() {
            let letters = cluster.letters();
            has_start |= letters.holds(start.cluster_id);
            has_end |= letters.holds(end.cluster_id);
            if letters.id >= start.cluster_id
                && first.is_none_or(|f| letters.id < f.source_cluster_id)
            {
                first = Some(cluster);
            }
            if letters.id <= end.cluster_id && last.is_none_or(|l| letters.id > l.source_cluster_id) {
                last = Some(cluster);
            }
        }
        let mut empty = Vec::new();
        let from = if has_start {
            Some(start)
        } else {
            empty.push(start);
            first.map(|cluster| cluster.letters().start())
        };
        let to = if has_end {
            Some(end)
        } else {
            if end != start {
                empty.push(end);
            }
            last.map(|cluster| cluster.letters().end())
        };
        let ends = match (from, to) {
            (Some(from), Some(to)) if from.cluster_id <= to.cluster_id => Some((from, to)),
            _ => None,
        };
        (ends, empty)
    }

    /// The paragraphs of the text, and the one `run` is in.
    fn paragraphs(&self, run: u32) -> (Vec<Paragraph>, usize) {
        let with_text: BTreeSet<u32> = self
            .text_clusters()
            .map(|(_, c)| c.source_cluster_id.source_run)
            .collect();
        let mut breaks: Vec<u32> = self
            .items
            .iter()
            .filter_map(|item| match &item.item {
                ShapedItem::Break { source, .. } => Some(source.run_index),
                _ => None,
            })
            // A newline inside of a text's own run is no run of its own.
            .filter(|index| !with_text.contains(index))
            .collect();
        breaks.sort_unstable();
        breaks.dedup();
        let here = breaks.iter().filter(|index| **index < run).count();
        let mut first = 0;
        let mut all = Vec::with_capacity(breaks.len() + 1);
        for index in breaks {
            all.push(Paragraph { first, end: index });
            first = index.saturating_add(1);
        }
        all.push(Paragraph { first, end: u32::MAX });
        (all, here)
    }

    /// Whether anything is drawn in `p`: a character, a tab, a picture.
    fn holds_something(&self, p: Paragraph) -> bool {
        self.items.iter().any(|item| {
            !matches!(&item.item, ShapedItem::Break { .. })
                && item_source_run(&item.item).is_some_and(|run| (p.first..p.end).contains(&run))
        })
    }

    fn clusters_of(&self, p: Paragraph) -> Vec<(&PositionedItem, &ShapedCluster)> {
        self.text_clusters()
            .filter(|(_, c)| (p.first..p.end).contains(&c.source_cluster_id.source_run))
            .collect()
    }

    /// The caret of the text's first line - with `last` of its last one - when that line has no character.
    pub(crate) fn blank_edge(&self, last: bool, blank: &BTreeSet<u32>) -> Option<TextCursor> {
        let (all, _) = self.paragraphs(0);
        if all.len() < 2 {
            return None;
        }
        let edge = *if last { all.last()? } else { all.first()? };
        if self.holds_something(edge) {
            return None;
        }
        edge.empty_caret(blank)
    }

    /// The caret of the line without a character at the height of `point`: nearer to it than any line
    /// with text. A click there is meant for that line.
    pub(crate) fn blank_line_at(
        &self,
        point: LogicalPosition,
        blank: &BTreeSet<u32>,
    ) -> Option<TextCursor> {
        if blank.is_empty() {
            return None;
        }
        let (all, _) = self.paragraphs(0);
        if all.len() < 2 {
            return None;
        }
        // The paragraphs in which something is drawn (`holds_something`), all in one walk.
        let mut held = vec![false; all.len()];
        for item in self.items.iter().filter(|item| !matches!(&item.item, ShapedItem::Break { .. })) {
            let Some(run) = item_source_run(&item.item) else {
                continue;
            };
            let at = all.partition_point(|paragraph| paragraph.end <= run);
            if all.get(at).is_some_and(|paragraph| paragraph.first <= run) {
                held[at] = true;
            }
        }
        let places = LinePlaces::of(self);
        let away = |top: f32, height: f32| distance_outside(point.y, top, height);
        let (distance, caret) = all
            .iter()
            .zip(&held)
            .filter(|(_, held)| !**held)
            .filter_map(|(paragraph, _)| {
                let caret = paragraph.empty_caret(blank)?;
                let rect = places.of_blank_line(caret.cluster_id.source_run)?;
                Some((away(rect.origin.y, rect.size.height), caret))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let text = places
            .with_text
            .values()
            .map(|(top, height)| away(*top, *height))
            .min_by(f32::total_cmp)?;
        (distance < text).then_some(caret)
    }

    /// Where the caret of a line without a character stands ([`LinePlaces::of_blank_line`]). The layout makes
    /// no line box for it - CSS removes an empty one, and a `pre` text nobody edits must not grow.
    pub(super) fn blank_line_rect(&self, cursor: &TextCursor) -> Option<LogicalRect> {
        let run = cursor.cluster_id.source_run;
        let (all, here) = self.paragraphs(run);
        let paragraph = *all.get(here)?;
        if all.len() < 2 || !self.clusters_of(paragraph).is_empty() {
            return None;
        }
        LinePlaces::of(self).of_blank_line(run)
    }

    /// The line of a text that has nothing but line breaks where `cursor` stands: 0 for the first.
    /// `None` when the layout has anything else, which gives the caret its place.
    pub(crate) fn blank_line_of(&self, cursor: &TextCursor) -> Option<usize> {
        let mut line = 0;
        for item in &self.items {
            let ShapedItem::Break { source, .. } = &item.item else {
                return None;
            };
            if source.run_index < cursor.cluster_id.source_run {
                line = line.max(item.line_index + 1);
            }
        }
        Some(line)
    }

    /// The nearest paragraph after (`forward`) or before the paragraph `here` where a caret can stand:
    /// its clusters, or its empty line. `None` at the end of the text, and in front of a line that holds
    /// only a tab or a picture, which the movement functions step to.
    fn next_place(
        &self,
        all: &[Paragraph],
        here: usize,
        forward: bool,
        blank: &BTreeSet<u32>,
    ) -> Option<Place<'_>> {
        let mut at = here;
        loop {
            at = if forward { at.checked_add(1)? } else { at.checked_sub(1)? };
            let paragraph = *all.get(at)?;
            let clusters = self.clusters_of(paragraph);
            if !clusters.is_empty() {
                return Some(Place::Text(clusters));
            }
            if self.holds_something(paragraph) {
                return None;
            }
            if let Some(caret) = paragraph.empty_caret(blank) {
                return Some(Place::Blank(caret));
            }
        }
    }

    /// Where `step` leads when a line break is in its way: from and to a line without a character, and
    /// from the end of a line to the start of the next one or back - one place each, not one. `blank`
    /// are the runs of the content that hold no character ([`Paragraph::empty_caret`]). `None`: no break
    /// is in the way, the movement functions answer ([`Self::held_at_a_break`]).
    pub(crate) fn step_over_a_break(
        &self,
        cursor: &TextCursor,
        forward: bool,
        step: SelectionStep,
        blank: &BTreeSet<u32>,
    ) -> Option<TextCursor> {
        if step == SelectionStep::Document {
            return self.blank_edge(forward, blank);
        }
        let by_character = matches!(step, SelectionStep::Character | SelectionStep::Word);
        if !by_character && !matches!(step, SelectionStep::VisualLine | SelectionStep::Line) {
            return None;
        }
        let (all, here) = self.paragraphs(cursor.cluster_id.source_run);
        if all.len() < 2 {
            return None;
        }
        let paragraph = *all.get(here)?;
        let own = self.clusters_of(paragraph);

        if own.is_empty() {
            if self.holds_something(paragraph) || paragraph.empty_caret(blank).is_none() {
                return None;
            }
            // Home and End of an empty line are where the caret is; in front of the first and behind the
            // last line there is nothing.
            if step == SelectionStep::Line {
                return Some(*cursor);
            }
            return Some(match self.next_place(&all, here, forward, blank) {
                None => *cursor,
                Some(Place::Blank(caret)) => caret,
                Some(Place::Text(there)) if by_character => {
                    let (first, last) = first_and_last(&there)?;
                    if forward { first } else { last }
                }
                // Straight up or down from where the caret of the empty line stands.
                Some(Place::Text(there)) => {
                    let x = LinePlaces::of(self)
                        .of_blank_line(cursor.cluster_id.source_run)
                        .map_or(0.0, |caret| caret.origin.x);
                    let lines = there.iter().map(|(item, _)| item.line_index);
                    let line = if forward { lines.min()? } else { lines.max()? };
                    let away = |item: &PositionedItem| distance_outside(x, item.position.x, item.item.bounds().width);
                    let (item, cluster) = there
                        .iter()
                        .filter(|(item, _)| item.line_index == line)
                        .min_by(|a, b| away(a.0).total_cmp(&away(b.0)))?;
                    cluster.letters().caret_near(item.position.x, cluster.advance, x)
                }
            });
        }

        // From a line with characters, over its edge.
        let from = self.on_a_cluster(*cursor);
        if by_character {
            let edge = self.edge_of(paragraph, &own, forward)?;
            if from != edge {
                return None;
            }
            return match self.next_place(&all, here, forward, blank)? {
                Place::Blank(caret) => Some(caret),
                Place::Text(there) => {
                    let (first, last) = first_and_last(&there)?;
                    Some(if forward { first } else { last })
                }
            };
        }
        if step == SelectionStep::Line {
            return None;
        }
        let line = own
            .iter()
            .find(|(_, c)| c.letters().holds(from.cluster_id))
            .map(|(item, _)| item.line_index)?;
        let mut lines = own.iter().map(|(item, _)| item.line_index);
        let leaves = if forward {
            lines.all(|other| other <= line)
        } else {
            lines.all(|other| other >= line)
        };
        match self.next_place(&all, here, forward, blank)? {
            Place::Blank(caret) if leaves => Some(caret),
            _ => None,
        }
    }

    /// The last (`forward`) or first caret of a paragraph's characters. `None` when a tab or a picture
    /// stands behind (in front of) them: the edge is not a character's.
    fn edge_of(
        &self,
        paragraph: Paragraph,
        own: &[(&PositionedItem, &ShapedCluster)],
        forward: bool,
    ) -> Option<TextCursor> {
        let (first, last) = first_and_last(own)?;
        let beyond = self.items.iter().any(|item| {
            !matches!(&item.item, ShapedItem::Break { .. } | ShapedItem::Cluster(_))
                && item_source_run(&item.item).is_some_and(|run| {
                    (paragraph.first..paragraph.end).contains(&run)
                        && if forward {
                            run > last.cluster_id.source_run
                        } else {
                            run < first.cluster_id.source_run
                        }
                })
        });
        (!beyond).then_some(if forward { last } else { first })
    }

    /// The step from `from` to `stepped` by a character or a word, held at the edge of its line when it
    /// went over a line break: the end of a line is a place of its own, and a break ends a word -
    /// Ctrl+Backspace behind "Jon" took the line before it as well.
    pub(crate) fn held_at_a_break(
        &self,
        from: &TextCursor,
        stepped: TextCursor,
        forward: bool,
    ) -> TextCursor {
        let (all, here) = self.paragraphs(from.cluster_id.source_run);
        let there = self.paragraphs(stepped.cluster_id.source_run).1;
        if here == there {
            return stepped;
        }
        all.get(here)
            .and_then(|paragraph| self.edge_of(*paragraph, &self.clusters_of(*paragraph), forward))
            .unwrap_or(stepped)
    }
}

#[cfg(test)]
#[path = "caret_steps_test.rs"]
mod caret_steps_test;
