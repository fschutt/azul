#[allow(unused_imports)]
pub use super::*;

/// A text block for the tests: element `n` of the root DOM, standing in for
/// the layout's resolver (see `TextBlock::from_resolved`).
#[cfg(test)]
fn test_block(n: usize) -> TextBlock {
    TextBlock::from_resolved(DomId::ROOT_ID, TextBlockKey::Element(NodeId::new(n)))
}
#[cfg(test)]
mod autotest_generated {
    use super::*;

    // Fixtures

    /// Cursor in run 0 at `byte`, Leading affinity.
    fn c(byte: u32) -> TextCursor {
        TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: 0,
                start_byte_in_run: byte,
            },
            affinity: CursorAffinity::Leading,
        }
    }

    /// Cursor with explicit run + affinity (for ordering / boundary probes).
    fn c_full(run: u32, byte: u32, affinity: CursorAffinity) -> TextCursor {
        TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: run,
                start_byte_in_run: byte,
            },
            affinity,
        }
    }

    fn rng(a: u32, b: u32) -> SelectionRange {
        SelectionRange {
            start: c(a),
            end: c(b),
        }
    }

    // SelectionId::new

    #[test]
    fn selection_id_new_is_unique_and_strictly_increasing() {
        let mut prev = SelectionId::new();
        assert!(prev.inner > 0, "counter starts at 1, never the 0 sentinel");
        for _ in 0..1000 {
            let next = SelectionId::new();
            // Other tests share the global atomic, so ids may skip — but within
            // one thread they must be strictly increasing and never repeat.
            assert!(
                next.inner > prev.inner,
                "SelectionId counter must be strictly monotonic"
            );
            assert_ne!(next, prev);
            prev = next;
        }
    }

    #[test]
    fn selection_id_default_mints_a_fresh_id() {
        // Documented: Default does NOT return a zero/sentinel value.
        let a = SelectionId::default();
        let b = SelectionId::default();
        let d = SelectionId::new();
        assert_ne!(a, b);
        assert_ne!(b, d);
        assert!(a.inner > 0 && b.inner > 0);
    }

    // SelectionState::add

    // MultiCursorState::new_with_cursor

    // selection_start_pos / selection_end_pos

    #[test]
    fn selection_pos_helpers_normalize_reversed_ranges() {
        let forward = Selection::Range(rng(3, 9));
        assert_eq!(selection_start_pos(&forward), c(3));
        assert_eq!(selection_end_pos(&forward), c(9));

        let backward = Selection::Range(SelectionRange {
            start: c(9),
            end: c(3),
        });
        assert_eq!(selection_start_pos(&backward), c(3));
        assert_eq!(selection_end_pos(&backward), c(9));

        let cursor = Selection::Cursor(c(5));
        assert_eq!(selection_start_pos(&cursor), c(5));
        assert_eq!(selection_end_pos(&cursor), c(5));
    }

    #[test]
    fn selection_pos_helpers_start_never_exceeds_end() {
        let mut seed: u32 = 0xACE1_BEEF;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed
        };
        let extremes = [0u32, 1, u32::MAX - 1, u32::MAX];
        let mut cases: Vec<Selection> = Vec::new();
        for a in extremes {
            for b in extremes {
                cases.push(Selection::Range(SelectionRange {
                    start: c_full(a, b, CursorAffinity::Trailing),
                    end: c_full(b, a, CursorAffinity::Leading),
                }));
                cases.push(Selection::Cursor(c_full(a, b, CursorAffinity::Leading)));
            }
        }
        for _ in 0..200 {
            cases.push(Selection::Range(SelectionRange {
                start: c(next()),
                end: c(next()),
            }));
        }
        for sel in &cases {
            assert!(
                selection_start_pos(sel) <= selection_end_pos(sel),
                "start must never sort after end: {sel:?}"
            );
        }
    }

    #[test]
    fn selection_pos_helpers_respect_affinity_ordering() {
        // Same byte, different affinity: Leading < Trailing.
        let sel = Selection::Range(SelectionRange {
            start: c_full(0, 4, CursorAffinity::Trailing),
            end: c_full(0, 4, CursorAffinity::Leading),
        });
        assert_eq!(
            selection_start_pos(&sel),
            c_full(0, 4, CursorAffinity::Leading)
        );
        assert_eq!(
            selection_end_pos(&sel),
            c_full(0, 4, CursorAffinity::Trailing)
        );
    }

    // TextSelection

    #[test]
    fn new_collapsed_invariants_hold() {
        let block = test_block(3);
        let sel = TextSelection::new_collapsed(block, c(7));
        assert!(sel.is_collapsed());
        assert!(sel.is_forward);
        assert_eq!(sel.dom_id, DomId::ROOT_ID);
        assert_eq!(sel.anchor.block, block);
        assert_eq!(sel.focus.block, block);
        assert_eq!(sel.anchor.cursor, c(7));
        assert_eq!(sel.focus.cursor, c(7));
        assert_eq!(sel.affected_blocks.len(), 1);
        // The collapsed block maps to a zero-width range at the cursor.
        assert_eq!(
            sel.get_range_for_block(&block),
            Some(&SelectionRange {
                start: c(7),
                end: c(7),
            })
        );
    }

    #[test]
    fn new_collapsed_with_an_extreme_cursor_does_not_panic() {
        let block = test_block(0);
        let sel = TextSelection::new_collapsed(
            block,
            c_full(u32::MAX, u32::MAX, CursorAffinity::Trailing),
        );
        assert!(sel.is_collapsed());
        assert!(sel.get_range_for_block(&block).is_some());
    }

    #[test]
    fn get_range_for_block_returns_none_for_an_unaffected_block() {
        let sel = TextSelection::new_collapsed(test_block(3), c(0));
        assert!(sel.get_range_for_block(&test_block(4)).is_none());
        assert!(sel.get_range_for_block(&test_block(0)).is_none());
        assert!(sel
            .get_range_for_block(&test_block(usize::MAX / 4))
            .is_none());
    }

    #[test]
    fn get_range_for_block_on_an_empty_map_returns_none() {
        let block = test_block(3);
        let mut sel = TextSelection::new_collapsed(block, c(0));
        sel.affected_blocks.clear();
        assert!(sel.get_range_for_block(&block).is_none());
        assert!(
            sel.is_collapsed(),
            "collapsedness does not depend on the map"
        );
    }

    #[test]
    fn ranges_for_block_returns_every_range_the_block_carries() {
        // Multi-occurrence selection (e.g. Ctrl+D) requires multiple ranges per block.
        let block = test_block(3);
        let mut sel = TextSelection::new_collapsed(block, c(0));
        let first = SelectionRange {
            start: c(0),
            end: c(2),
        };
        let second = SelectionRange {
            start: c(5),
            end: c(7),
        };
        sel.affected_blocks.insert(block, vec![first, second]);

        assert_eq!(sel.ranges_for_block(&block), &[first, second]);
        assert_eq!(
            sel.get_range_for_block(&block),
            Some(&first),
            "the single-range accessor answers with the FIRST range"
        );
        assert!(sel.ranges_for_block(&test_block(4)).is_empty());

        sel.affected_blocks.insert(block, Vec::new());
        assert!(sel.ranges_for_block(&block).is_empty());
        assert!(
            sel.get_range_for_block(&block).is_none(),
            "an empty list is not a range"
        );
    }

    #[test]
    fn is_collapsed_is_false_when_the_focus_cursor_moves() {
        let mut sel = TextSelection::new_collapsed(test_block(3), c(7));
        assert!(sel.is_collapsed());
        sel.focus.cursor = c(8);
        assert!(!sel.is_collapsed());
    }

    #[test]
    fn is_collapsed_is_false_when_the_focus_crosses_into_another_block() {
        let mut sel = TextSelection::new_collapsed(test_block(3), c(7));
        sel.focus.block = test_block(4); // same cursor, different block
        assert!(
            !sel.is_collapsed(),
            "same cursor offset in a different block is not a collapsed selection"
        );
    }
}

/// Peer caret shifting across text edits.
#[cfg(test)]
mod peer_shift_tests {
    use super::*;

    fn cursor(byte: u32) -> TextCursor {
        TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: 0,
                start_byte_in_run: byte,
            },
            affinity: CursorAffinity::Leading,
        }
    }

    fn change(start: u32, end: u32, inserted: u32) -> RunTextChange {
        RunTextChange {
            run: 0,
            start,
            end,
            inserted,
        }
    }

    /// Runs that are merged, split or deleted across a seam leave a caret at its letter.
    #[test]
    fn a_run_remap_carries_carets_across_merges_splits_and_spanning_deletes() {
        use crate::selection::{RunRemap, RunTextDiff};
        let at = |run: u32, byte: u32| TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: run,
                start_byte_in_run: byte,
            },
            affinity: CursorAffinity::Leading,
        };
        // ["ab", "cd", "ef"] -> ["abcd", "ef"]: runs 0..2 merged.
        let merge = RunRemap {
            first: 0,
            old_lens: vec![2, 2],
            new_lens: vec![4],
            middle: None,
            prev_len: None,
        };
        assert_eq!(
            merge.map_cursor(at(1, 1)),
            at(0, 3),
            "'d' is byte 3 of the merged run"
        );
        assert_eq!(
            merge.map_cursor(at(2, 1)),
            at(1, 1),
            "the run after moves down by one"
        );
        // ["abcd", "ef"] -> ["ab", "cd", "ef"]: run 0 split.
        let split = RunRemap {
            first: 0,
            old_lens: vec![4],
            new_lens: vec![2, 2],
            middle: None,
            prev_len: None,
        };
        assert_eq!(split.map_cursor(at(0, 3)), at(1, 1));
        assert_eq!(
            split.map_cursor(at(0, 2)),
            at(0, 2),
            "a boundary caret stays at the end of the first piece"
        );
        assert_eq!(split.map_cursor(at(1, 0)), at(2, 0));
        // ["hello", "world"] -> ["heorld"]: "llo" + "w" deleted across the seam.
        let spanning = RunRemap {
            first: 0,
            old_lens: vec![5, 5],
            new_lens: vec![6],
            middle: RunTextChange::between(0, "helloworld", "heorld"),
            prev_len: None,
        };
        assert_eq!(
            spanning.map_cursor(at(1, 3)),
            at(0, 4),
            "the 'l' of \"world\" is byte 4 of \"heorld\""
        );
        assert_eq!(
            spanning.map_cursor(at(0, 4)),
            at(0, 2),
            "inside the deleted span collapses to its start"
        );
        // The whole middle vanished: land at the end of the run before it.
        let gone = RunRemap {
            first: 1,
            old_lens: vec![3],
            new_lens: vec![],
            middle: RunTextChange::between(0, "xyz", ""),
            prev_len: Some(5),
        };
        assert_eq!(gone.map_cursor(at(1, 2)), at(0, 5));
        assert_eq!(gone.map_cursor(at(2, 1)), at(1, 1));

        // Through the multi-cursor: Bob's caret and Carol's range both move.
        let (mut mc, bob) = with_peer_at(Selection::Cursor(at(1, 1)));
        mc.shift_peers_across_diff(&RunTextDiff {
            remap: Some(merge.clone()),
            changes: Vec::new(),
        });
        assert_eq!(peer(&mc, bob), Selection::Cursor(at(0, 3)));
    }

    #[test]
    fn the_diff_between_two_texts_is_the_replaced_middle() {
        assert_eq!(
            RunTextChange::between(0, "hello", "hexllo"),
            Some(change(2, 2, 1))
        );
        assert_eq!(
            RunTextChange::between(0, "abc", "ac"),
            Some(change(1, 2, 0))
        );
        assert_eq!(
            RunTextChange::between(0, "abcd", "aXYd"),
            Some(change(1, 3, 2))
        );
        assert_eq!(RunTextChange::between(0, "same", "same"), None);
        assert_eq!(RunTextChange::between(0, "", "new"), Some(change(0, 0, 3)));
        assert_eq!(RunTextChange::between(0, "gone", ""), Some(change(0, 4, 0)));
    }

    /// Inserting a repeated character places the edit after the existing prefix without overlap.
    #[test]
    fn a_repeated_character_is_placed_after_its_twin() {
        assert_eq!(
            RunTextChange::between(0, "aa", "aaa"),
            Some(change(2, 2, 1))
        );
        assert_eq!(
            RunTextChange::between(0, "aaa", "aa"),
            Some(change(2, 3, 0))
        );
    }

    /// A change never starts or ends inside a multi-byte character.
    #[test]
    fn the_diff_respects_char_boundaries() {
        // 'é' (C3 A9) -> 'è' (C3 A8): the first byte is shared, but the
        // change must cover the whole character.
        assert_eq!(
            RunTextChange::between(0, "\u{e9}", "\u{e8}"),
            Some(change(0, 2, 2))
        );
    }

}

#[cfg(test)]
mod text_block_tests {
    use super::*;

    fn element(n: usize) -> TextBlock {
        TextBlock::from_resolved(DomId::ROOT_ID, TextBlockKey::Element(NodeId::new(n)))
    }

    fn anonymous(parent: usize, first_child: usize) -> TextBlock {
        TextBlock::from_resolved(
            DomId::ROOT_ID,
            TextBlockKey::Anonymous {
                parent: NodeId::new(parent),
                first_child: NodeId::new(first_child),
            },
        )
    }

    /// `li(1) > ["Item"(2), ul(3) > li(4) > "sub"(5)]`: the anonymous block
    /// holding "Item" comes before the nested list item, which comes after
    /// its container - document order.
    #[test]
    fn blocks_sort_in_document_order() {
        let mut blocks = vec![element(4), anonymous(1, 2), element(1)];
        blocks.sort();
        assert_eq!(blocks, vec![element(1), anonymous(1, 2), element(4)]);
    }

    /// An anonymous block whose first node is an element starts before that
    /// element: the element is inside it.
    #[test]
    fn an_anonymous_block_starts_before_its_first_element() {
        assert!(anonymous(1, 2) < element(2));
    }

    #[test]
    fn the_accessors_name_the_element_container_and_first_node() {
        let e = element(7);
        assert_eq!(e.element(), Some(NodeId::new(7)));
        assert_eq!(e.container(), NodeId::new(7));
        assert_eq!(e.first_node(), NodeId::new(7));
        assert!(!e.is_anonymous());

        let a = anonymous(3, 4);
        assert_eq!(a.element(), None);
        assert_eq!(a.container(), NodeId::new(3));
        assert_eq!(a.first_node(), NodeId::new(4));
        assert!(a.is_anonymous());
        assert_eq!(a.element_dom_node(), None);
        assert_eq!(
            a.container_dom_node().node.into_crate_internal(),
            Some(NodeId::new(3))
        );
    }

    #[test]
    fn remap_follows_every_naming_node_and_drops_on_a_missing_one() {
        let shift = |n: NodeId| Some(NodeId::new(n.index() + 10));
        assert_eq!(element(2).remap(shift), Some(element(12)));
        assert_eq!(anonymous(1, 2).remap(shift), Some(anonymous(11, 12)));

        let only_parent_survives = |n: NodeId| (n.index() == 1).then_some(n);
        assert_eq!(anonymous(1, 2).remap(only_parent_survives), None);
        assert_eq!(element(2).remap(only_parent_survives), None);
    }
}

/// The carets of one person, in several paragraphs.
#[cfg(test)]
mod carets_in_several_blocks {
    use super::*;

    fn at(byte: u32) -> TextCursor {
        let cluster_id = GraphemeClusterId { source_run: 0, start_byte_in_run: byte };
        TextCursor { cluster_id, affinity: CursorAffinity::Leading }
    }

    fn caret(byte: u32) -> Selection {
        Selection::Cursor(at(byte))
    }

    fn range(start: u32, end: u32) -> Selection {
        Selection::Range(SelectionRange { start: at(start), end: at(end) })
    }

    /// Carets at these places, set one after the other: a block and a byte.
    fn carets(places: &[(usize, Selection)]) -> MultiCursorState {
        let mut mc = MultiCursorState::new(SelectionOwner::LOCAL, test_block(places[0].0), places[0].1, 7);
        for (block, selection) in &places[1..] {
            let _ = mc.add(test_block(*block), *selection);
        }
        mc
    }

    fn places(mc: &MultiCursorState) -> Vec<(TextBlock, Selection)> {
        mc.selections.iter().map(|s| (s.block, s.selection)).collect()
    }

    #[test]
    fn stand_in_the_order_of_the_document_and_the_last_one_set_is_the_primary() {
        let mc = carets(&[(5, caret(1)), (2, caret(9)), (3, caret(0)), (2, caret(4))]);
        let wanted = [(2, caret(4)), (2, caret(9)), (3, caret(0)), (5, caret(1))];
        assert_eq!(places(&mc), wanted.map(|(block, s)| (test_block(block), s)));
        assert_eq!((mc.block(), mc.get_primary_cursor()), (Some(test_block(2)), Some(at(4))));
        assert_eq!(mc.blocks(), [2, 3, 5].map(test_block));
    }

    /// The same byte in two paragraphs is two places; what touches in one is one selection.
    #[test]
    fn become_one_only_inside_a_block() {
        let mc = carets(&[(2, caret(4)), (3, caret(4)), (3, caret(4))]);
        assert_eq!(places(&mc), [(test_block(2), caret(4)), (test_block(3), caret(4))]);
        let mc = carets(&[(2, range(9, 5)), (3, range(0, 3)), (2, range(1, 6)), (2, caret(9))]);
        assert_eq!(places(&mc), [(test_block(2), range(1, 9)), (test_block(3), range(0, 3))]);
        assert_eq!(mc.block(), Some(test_block(2)), "the primary was one of them");
    }

    #[test]
    fn an_edit_of_one_block_leaves_the_others() {
        let mut mc = carets(&[(2, caret(1)), (2, caret(3)), (4, caret(1))]);
        let ids: Vec<SelectionId> = mc.selections.iter().map(|s| s.id).collect();
        mc.update_from_edit_result(test_block(2), &[caret(2), caret(5)]);
        assert_eq!(places(&mc), [(2, caret(2)), (2, caret(5)), (4, caret(1))].map(|(b, s)| (test_block(b), s)));
        assert_eq!(mc.selections.iter().map(|s| s.id).collect::<Vec<_>>(), ids);
        assert_eq!(mc.selections_in(test_block(4)), [caret(1)]);
    }

    /// Somebody else writes in one block: a place in it stays at its letter, one in the text that goes is where
    /// that text was, the other blocks stay.
    #[test]
    fn move_along_when_somebody_else_writes() {
        let after = |start: u32, end: u32, inserted: u32| {
            let mut mc = carets(&[(2, caret(4)), (2, range(6, 8)), (3, caret(4))]);
            let change = RunTextChange { run: 0, start, end, inserted };
            mc.shift_across_diff(test_block(2), &RunTextDiff { changes: vec![change], remap: None });
            assert_eq!(mc.selections_in(test_block(3)), [caret(4)]);
            mc.selections_in(test_block(2))
        };
        assert_eq!(after(4, 4, 2), [caret(6), range(8, 10)], "text put in at a caret goes in front of it");
        assert_eq!(after(3, 7, 1), [caret(3), range(3, 5)]);
        assert_eq!(after(5, 12, 0), [caret(4), caret(5)], "a selection that is gone is a caret");
    }

    #[test]
    fn move_each_in_its_own_text() {
        // The block 3 has two letters, the others many.
        let step = |block: TextBlock, c: &TextCursor| {
            let end = if block == test_block(3) { 2 } else { 90 };
            at((c.cluster_id.start_byte_in_run + 1).min(end))
        };
        let mut mc = carets(&[(2, caret(1)), (3, caret(2)), (4, range(3, 6))]);
        mc.move_all_cursors(false, true, step);
        assert_eq!(places(&mc), [(2, caret(2)), (3, caret(2)), (4, caret(6))].map(|(b, s)| (test_block(b), s)));
        mc.move_all_cursors(true, true, step);
        assert_eq!(places(&mc), [(2, range(2, 3)), (3, caret(2)), (4, range(6, 7))].map(|(b, s)| (test_block(b), s)));
    }

    /// A paragraph that is gone takes its caret along; the nearest one before it is the primary then.
    #[test]
    fn go_with_their_block() {
        let mut mc = carets(&[(2, caret(1)), (6, caret(1)), (4, caret(1))]);
        let moved = |n: NodeId| (n.index() != 4).then(|| NodeId::new(n.index() + 10));
        assert!(mc.remap_node_ids(DomId { inner: 1 }, moved), "another page");
        assert_eq!(mc.blocks(), [2, 4, 6].map(test_block));
        assert!(mc.remap_node_ids(DomId::ROOT_ID, moved));
        assert_eq!((mc.blocks(), mc.block()), (vec![test_block(12), test_block(16)], Some(test_block(12))));
        assert!(!mc.remap_node_ids(DomId::ROOT_ID, |_| None), "none is left");
    }

    #[test]
    fn one_is_left_after_a_click() {
        let mut mc = carets(&[(2, caret(1)), (3, caret(5))]);
        mc.set_single_cursor(at(0));
        assert_eq!(places(&mc), [(test_block(3), caret(0))]);
        assert_eq!(mc.primary_id, mc.selections[0].id);
    }
}
