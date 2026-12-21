//! Caret steps the movement functions of [`UnifiedLayout`] have no cluster to start from: the caret
//! typing leaves behind the last character, and the carets of lines without a character.
//!
//! An Enter splices `[.., LineBreak, Text("")]` into the content: a break that is a run of its own,
//! and an empty run for the line behind it. A stretch of runs between two such breaks is a
//! *paragraph* here.

use std::collections::BTreeSet;

use azul_core::{
    events::SelectionStep,
    selection::{CursorAffinity, GraphemeClusterId, TextCursor},
};

use super::{PositionedItem, ShapedCluster, ShapedItem, UnifiedLayout};

/// The run an item of the layout comes from; `None` for one that is made up (a list's marker).
const fn item_source_run(item: &ShapedItem) -> Option<u32> {
    match item {
        ShapedItem::Cluster(cluster) => Some(cluster.source_cluster_id.source_run),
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

/// The first and the last of some clusters in the order the text is read.
fn first_and_last(clusters: &[(&PositionedItem, &ShapedCluster)]) -> Option<(TextCursor, TextCursor)> {
    let ids = || clusters.iter().map(|(_, c)| c.source_cluster_id);
    Some((
        TextCursor {
            cluster_id: ids().min()?,
            affinity: CursorAffinity::Leading,
        },
        TextCursor {
            cluster_id: ids().max()?,
            affinity: CursorAffinity::Trailing,
        },
    ))
}

impl UnifiedLayout {
    fn clusters(&self) -> impl Iterator<Item = (&PositionedItem, &ShapedCluster)> {
        self.items
            .iter()
            .filter_map(|item| item.item.as_cluster().map(|cluster| (item, cluster)))
    }

    /// `cursor`, or - when it stands behind the last character of its run, where typing leaves it
    /// and where no cluster begins - the trailing edge of that character: the same place, named by a
    /// cluster that can be drawn and that a step can start from.
    pub(crate) fn on_a_cluster(&self, cursor: TextCursor) -> TextCursor {
        let at = cursor.cluster_id;
        let mut before: Option<GraphemeClusterId> = None;
        for (_, cluster) in self.clusters() {
            let id = cluster.source_cluster_id;
            if id == at {
                return cursor;
            }
            if id.source_run == at.source_run && id < at && before.is_none_or(|b| b < id) {
                before = Some(id);
            }
        }
        before.map_or(cursor, |cluster_id| TextCursor {
            cluster_id,
            affinity: CursorAffinity::Trailing,
        })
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
        let mut first: Option<GraphemeClusterId> = None;
        let mut last: Option<GraphemeClusterId> = None;
        let (mut has_start, mut has_end) = (false, false);
        for (_, cluster) in self.clusters() {
            let id = cluster.source_cluster_id;
            has_start |= id == start.cluster_id;
            has_end |= id == end.cluster_id;
            if id >= start.cluster_id && first.is_none_or(|f| id < f) {
                first = Some(id);
            }
            if id <= end.cluster_id && last.is_none_or(|l| id > l) {
                last = Some(id);
            }
        }
        let mut empty = Vec::new();
        let from = if has_start {
            Some(start)
        } else {
            empty.push(start);
            first.map(|cluster_id| TextCursor { cluster_id, affinity: CursorAffinity::Leading })
        };
        let to = if has_end {
            Some(end)
        } else {
            if end != start {
                empty.push(end);
            }
            last.map(|cluster_id| TextCursor { cluster_id, affinity: CursorAffinity::Trailing })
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
            .clusters()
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
        self.clusters()
            .filter(|(_, c)| (p.first..p.end).contains(&c.source_cluster_id.source_run))
            .collect()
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
                // The caret of an empty line stands at its left edge: so does the next one.
                Some(Place::Text(there)) => {
                    let lines = there.iter().map(|(item, _)| item.line_index);
                    let line = if forward { lines.min()? } else { lines.max()? };
                    let (_, cluster) = there
                        .iter()
                        .filter(|(item, _)| item.line_index == line)
                        .min_by(|a, b| a.0.position.x.total_cmp(&b.0.position.x))?;
                    TextCursor {
                        cluster_id: cluster.source_cluster_id,
                        affinity: if cluster.direction.is_rtl() {
                            CursorAffinity::Trailing
                        } else {
                            CursorAffinity::Leading
                        },
                    }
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
            .find(|(_, c)| c.source_cluster_id == from.cluster_id)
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
