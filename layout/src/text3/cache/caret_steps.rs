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

/// The runs of one paragraph: from `first`, before `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Paragraph {
    first: u32,
    end: u32,
}

impl Paragraph {
    /// The caret of a paragraph without a character: its empty run, or - behind the last break of a
    /// text the app set - the run an edit there makes (`LayoutWindow::seed_run_at_caret`). `None`
    /// between two breaks with nothing at all between them.
    const fn empty_caret(self) -> Option<TextCursor> {
        if self.first >= self.end {
            return None;
        }
        Some(TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: self.first,
                start_byte_in_run: 0,
            },
            affinity: CursorAffinity::Leading,
        })
    }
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

    /// Where `step` leads when it starts on a line without a character or ends on one. `None`:
    /// neither, the movement functions answer.
    pub(crate) fn step_at_an_empty_line(
        &self,
        cursor: &TextCursor,
        forward: bool,
        step: SelectionStep,
    ) -> Option<TextCursor> {
        if !matches!(step, SelectionStep::Character | SelectionStep::VisualLine | SelectionStep::Line) {
            return None;
        }
        let (all, here) = self.paragraphs(cursor.cluster_id.source_run);
        if all.len() < 2 {
            return None;
        }
        let next = if forward { here.checked_add(1) } else { here.checked_sub(1) }
            .and_then(|index| all.get(index))
            .copied();
        let own = self.clusters_of(*all.get(here)?);

        if own.is_empty() && self.holds_something(*all.get(here)?) {
            return None;
        }
        if own.is_empty() {
            // Home and End of an empty line are where the caret is; before the first and behind the
            // last line there is nothing.
            let (false, Some(next)) = (step == SelectionStep::Line, next) else {
                return Some(*cursor);
            };
            let there = self.clusters_of(next);
            if there.is_empty() {
                // A tab or a picture alone: no character to stand at.
                return if self.holds_something(next) {
                    Some(*cursor)
                } else {
                    next.empty_caret().or(Some(*cursor))
                };
            }
            return if step == SelectionStep::Character {
                let ends = |(_, c): &&(&PositionedItem, &ShapedCluster)| {
                    (c.source_cluster_id.source_run, c.source_cluster_id.start_byte_in_run)
                };
                let (cluster, affinity) = if forward {
                    (there.iter().min_by_key(ends)?, CursorAffinity::Leading)
                } else {
                    (there.iter().max_by_key(ends)?, CursorAffinity::Trailing)
                };
                Some(TextCursor {
                    cluster_id: cluster.1.source_cluster_id,
                    affinity,
                })
            } else {
                // The caret of an empty line stands at its left edge: so does the next one.
                let lines = there.iter().map(|(item, _)| item.line_index);
                let line = if forward { lines.min()? } else { lines.max()? };
                let (_, cluster) = there
                    .iter()
                    .filter(|(item, _)| item.line_index == line)
                    .min_by(|a, b| a.0.position.x.total_cmp(&b.0.position.x))?;
                Some(TextCursor {
                    cluster_id: cluster.source_cluster_id,
                    affinity: if cluster.direction.is_rtl() {
                        CursorAffinity::Trailing
                    } else {
                        CursorAffinity::Leading
                    },
                })
            };
        }

        // From a line with characters onto one without.
        let next = next?;
        if step == SelectionStep::Line || self.holds_something(next) {
            return None;
        }
        let from = self.on_a_cluster(*cursor);
        let leaves = if step == SelectionStep::Character {
            let ids = own.iter().map(|(_, c)| {
                (c.source_cluster_id.source_run, c.source_cluster_id.start_byte_in_run)
            });
            let at = (from.cluster_id.source_run, from.cluster_id.start_byte_in_run);
            if forward {
                ids.max() == Some(at) && from.affinity == CursorAffinity::Trailing
            } else {
                ids.min() == Some(at) && from.affinity == CursorAffinity::Leading
            }
        } else {
            let line = own
                .iter()
                .find(|(_, c)| c.source_cluster_id == from.cluster_id)
                .map(|(item, _)| item.line_index)?;
            let mut lines = own.iter().map(|(item, _)| item.line_index);
            if forward {
                lines.all(|other| other <= line)
            } else {
                lines.all(|other| other >= line)
            }
        };
        if leaves {
            next.empty_caret()
        } else {
            None
        }
    }
}
