//! The carets of one drawn cluster.
//!
//! A cluster is what the shaper draws as one: a letter, a letter with its accents, or a ligature -
//! the letters of "ffi" in one picture. The text side (`text3::edit`) knows letters only: `Trailing`
//! is "behind the letter that starts at this byte". So the caret behind a ligature is named by the
//! ligature's LAST letter, and a caret can stand between two of its letters, each at its share of the
//! width, as in a browser. Named by the first letter, Ctrl+A and Backspace on "off" left an "f".
//!
//! `UnifiedLayout` and `DenseText` both ask here, so their carets agree.

use azul_core::selection::{CursorAffinity, GraphemeClusterId, TextCursor};
use unicode_segmentation::UnicodeSegmentation;

use super::{is_word_char, PositionedItem, ShapedCluster, ShapedItem, UnifiedLayout};

/// The letters (graphemes) of one drawn cluster.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ClusterLetters<'a> {
    /// Where the first letter starts: the cluster's id.
    pub(crate) id: GraphemeClusterId,
    /// The cluster's text; empty for a cluster that is made up (a hyphen at the end of a line).
    pub(crate) text: &'a str,
    /// Whether it is read from right to left.
    pub(crate) rtl: bool,
}

/// Whether `source_run` is the run of a cluster the layout put in itself: the hyphen at the end of a
/// line that breaks inside a word, the kashida that stretches one. It is drawn and it is no part of
/// the text, so no caret stands at it: the End key set one behind such a hyphen, and what was typed
/// there was lost.
pub(crate) const fn is_made_up(source_run: u32) -> bool {
    source_run == u32::MAX
}

impl<'a> ClusterLetters<'a> {
    /// The cluster, unless the layout made it up ([`is_made_up`]).
    pub(crate) fn of_the_text(self) -> Option<Self> {
        (!is_made_up(self.id.source_run)).then_some(self)
    }

    /// Whether a step by words goes over the cluster: no character of a word is in it (white space and
    /// punctuation).
    pub(crate) fn is_word_boundary(self) -> bool {
        !self.text.chars().any(is_word_char)
    }

    /// Where the letters start, in bytes from the cluster's start. One at least.
    fn starts(self) -> impl Iterator<Item = u32> + 'a {
        let made_up = self.text.is_empty();
        self.text
            .grapheme_indices(true)
            .filter_map(|(at, _)| u32::try_from(at).ok())
            .chain(made_up.then_some(0))
    }

    /// The ids of the letters.
    pub(crate) fn ids(self) -> impl Iterator<Item = GraphemeClusterId> + 'a {
        let id = self.id;
        self.starts().map(move |at| GraphemeClusterId {
            source_run: id.source_run,
            start_byte_in_run: id.start_byte_in_run.saturating_add(at),
        })
    }

    /// The caret in front of the cluster.
    pub(crate) const fn start(self) -> TextCursor {
        TextCursor {
            cluster_id: self.id,
            affinity: CursorAffinity::Leading,
        }
    }

    /// The caret behind the cluster.
    pub(crate) fn end(self) -> TextCursor {
        TextCursor {
            cluster_id: self.ids().last().unwrap_or(self.id),
            affinity: CursorAffinity::Trailing,
        }
    }

    /// Whether the byte `id` names is in this cluster.
    pub(crate) fn holds(self, id: GraphemeClusterId) -> bool {
        let own = self.id;
        !is_made_up(own.source_run)
            && own.source_run == id.source_run
            && id
                .start_byte_in_run
                .checked_sub(own.start_byte_in_run)
                .is_some_and(|at| at == 0 || (at as usize) < self.text.len())
    }

    /// How much of the cluster stands before `cursor`, a caret it holds, in the order it is read:
    /// 0.0 in front of it, 1.0 behind it.
    #[allow(clippy::cast_precision_loss)] // the letters of one cluster: a handful
    pub(crate) fn share_before(self, cursor: &TextCursor) -> f32 {
        let at = cursor
            .cluster_id
            .start_byte_in_run
            .saturating_sub(self.id.start_byte_in_run);
        let (mut letters, mut before) = (0_usize, 0_usize);
        for start in self.starts() {
            letters += 1;
            before += usize::from(start <= at);
        }
        if cursor.affinity == CursorAffinity::Leading {
            before = before.saturating_sub(1);
        }
        before as f32 / letters.max(1) as f32
    }

    /// Where `cursor`, a caret the cluster holds, stands when the cluster is drawn from `left`,
    /// `width` wide.
    pub(crate) fn caret_x(self, left: f32, width: f32, cursor: &TextCursor) -> f32 {
        let share = self.share_before(cursor);
        left + width * if self.rtl { 1.0 - share } else { share }
    }

    /// The caret of the cluster nearest to `x`, when the cluster is drawn from `left`, `width` wide.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )] // the letters of one cluster, clamped to their number
    pub(crate) fn caret_near(self, left: f32, width: f32, x: f32) -> TextCursor {
        let letters = self.starts().count();
        if letters < 2 || width <= 0.0 {
            let on_left_half = x < left + width / 2.0;
            return if on_left_half == self.rtl { self.end() } else { self.start() };
        }
        let from_left = ((x - left) / width * letters as f32 + 0.5)
            .floor()
            .clamp(0.0, letters as f32) as usize;
        let before = if self.rtl { letters.saturating_sub(from_left) } else { from_left };
        self.ids().nth(before).map_or_else(
            || self.end(),
            |cluster_id| TextCursor {
                cluster_id,
                affinity: CursorAffinity::Leading,
            },
        )
    }
}

impl ShapedCluster {
    /// The cluster as the carets see it.
    pub(crate) fn letters(&self) -> ClusterLetters<'_> {
        ClusterLetters {
            id: self.source_cluster_id,
            // A hyphen at the end of a line carries its own text, not a slice of the run.
            text: if is_made_up(self.source_cluster_id.source_run) { "" } else { self.text() },
            rtl: self.direction.is_rtl(),
        }
    }
}

impl ShapedItem {
    /// The cluster of the text the item is: what a caret can stand at. `None` for a cluster the layout
    /// made up ([`is_made_up`]) as for everything else that is no character.
    pub(crate) const fn as_text_cluster(&self) -> Option<&ShapedCluster> {
        match self {
            Self::Cluster(cluster) if !is_made_up(cluster.source_cluster_id.source_run) => Some(cluster),
            Self::Cluster(_)
            | Self::CombinedBlock { .. }
            | Self::Object { .. }
            | Self::Tab { .. }
            | Self::Break { .. } => None,
        }
    }
}

impl UnifiedLayout {
    /// The clusters of the text, with their places.
    pub(super) fn text_clusters(&self) -> impl Iterator<Item = (&PositionedItem, &ShapedCluster)> {
        self.items
            .iter()
            .filter_map(|item| item.item.as_text_cluster().map(|cluster| (item, cluster)))
    }
}

#[cfg(test)]
#[path = "cluster_carets_test.rs"]
mod cluster_carets_test;
