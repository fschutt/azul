#[allow(unused_imports)]
pub use super::*;
#[cfg(test)]
mod audit_tests {
    use super::*;
    use crate::{
        dom::{IdOrClass, NodeData},
        styled_dom::NodeHierarchyItem,
    };

    // Build a NodeHierarchyItem from optional 0-based indices (encoded 1-based).
    fn hitem(
        parent: Option<usize>,
        prev: Option<usize>,
        next: Option<usize>,
        last_child: Option<usize>,
    ) -> NodeHierarchyItem {
        NodeHierarchyItem {
            parent: parent.map_or(0, |p| p + 1),
            previous_sibling: prev.map_or(0, |p| p + 1),
            next_sibling: next.map_or(0, |p| p + 1),
            last_child: last_child.map_or(0, |p| p + 1),
        }
    }

    // A deep parent chain that would overflow the stack with the old recursion.
    #[test]
    fn reconciliation_key_deep_chain_no_overflow() {
        let build = |n: usize| -> (Vec<NodeData>, Vec<NodeHierarchyItem>) {
            let node_data = (0..n).map(|_| NodeData::create_div()).collect();
            let hierarchy = (0..n)
                .map(|i| {
                    hitem(
                        if i == 0 { None } else { Some(i - 1) },
                        None,
                        None,
                        if i + 1 < n { Some(i + 1) } else { None },
                    )
                })
                .collect();
            (node_data, hierarchy)
        };

        // A very deep linear chain: the OLD recursion overflowed the stack here.
        // A single-node key walk is O(depth) and must complete without recursing.
        let n = 100_000usize;
        let (node_data, hierarchy) = build(n);
        let _ = calculate_reconciliation_key(
            &node_data,
            &hierarchy,
            NodeId::new(n - 1),
            NodeIdentityConfig::default(),
        );
        let _ = calculate_contenteditable_key(&node_data, &hierarchy, NodeId::new(n - 1));

        // Whole-DOM precompute calls the per-node walk once per node, so over a
        // *linear* chain it is O(n²) — that only bites a pathological 100k-deep
        // DOM (never a real tree). Exercise the whole-DOM path over a modest
        // chain; correctness is covered by `reconciliation_key_single_node` and
        // `reconciliation_key_distinguishes_siblings`.
        let m = 2_000usize;
        let (nd, hi) = build(m);
        let keys = precompute_reconciliation_keys(&nd, &hi, NodeIdentityConfig::default());
        assert_eq!(keys.len(), m);
    }

    // A cyclic (corrupt) hierarchy must terminate, not hang.
    #[test]
    fn reconciliation_key_cycle_terminates() {
        let node_data = vec![
            NodeData::create_div(),
            NodeData::create_div(),
            NodeData::create_div(),
        ];
        // node1.parent = 2, node2.parent = 1 — a cycle not involving root 0.
        let hierarchy = vec![
            hitem(None, None, None, None),
            hitem(Some(2), None, None, None),
            hitem(Some(1), None, None, None),
        ];
        let _ = calculate_reconciliation_key(
            &node_data,
            &hierarchy,
            NodeId::new(1),
            NodeIdentityConfig::default(),
        );
        let _ = calculate_contenteditable_key(&node_data, &hierarchy, NodeId::new(1));
    }

    /// A tree as nested `(node, children)`.
    struct Spec(NodeData, Vec<Spec>);

    /// The tree in the arenas, pre-order: parent, previous and next sibling and last child per node.
    fn flatten(
        spec: &Spec,
        parent: Option<usize>,
        previous: Option<usize>,
        nodes: &mut Vec<NodeData>,
        items: &mut Vec<NodeHierarchyItem>,
    ) -> usize {
        let idx = nodes.len();
        nodes.push(spec.0.clone());
        items.push(hitem(parent, previous, None, None));
        let mut before: Option<usize> = None;
        for child in &spec.1 {
            let c = flatten(child, Some(idx), before, nodes, items);
            if let Some(b) = before {
                items[b].next_sibling = c + 1;
            }
            before = Some(c);
        }
        if let Some(last) = before {
            items[idx].last_child = last + 1;
        }
        idx
    }

    /// A tree of every kind of node: divs, texts, keyed nodes and nodes with an id and a class,
    /// three levels, uneven fan-out.
    fn mixed_tree() -> Spec {
        let kind = |i: usize| match i % 4 {
            0 => NodeData::create_div(),
            1 => NodeData::create_text_do_not_use_without_block_level_wrapper("text"),
            2 => NodeData::create_div().with_key(i as u64),
            _ => NodeData::create_div().with_ids_and_classes(
                vec![IdOrClass::Id(format!("i{i}").into()), IdOrClass::Class("c".into())].into(),
            ),
        };
        let mut counter = 0usize;
        let mut next = || {
            counter += 1;
            counter
        };
        Spec(
            NodeData::create_div(),
            (0..7)
                .map(|a| {
                    Spec(
                        kind(next()),
                        (0..(a % 5 + 2))
                            .map(|_| {
                                Spec(
                                    kind(next()),
                                    (0..3).map(|_| Spec(kind(next()), Vec::new())).collect(),
                                )
                            })
                            .collect(),
                    )
                })
                .collect(),
        )
    }

    /// The keys of the whole DOM are the keys of its nodes, one at a time, under every identity
    /// the app can configure: the one pass hands each node the place and the parent key the
    /// per-node walk finds by counting siblings.
    #[test]
    fn the_keys_of_a_dom_are_the_keys_of_its_nodes_under_every_identity() {
        let mut nodes = Vec::new();
        let mut items = Vec::new();
        flatten(&mixed_tree(), None, None, &mut nodes, &mut items);
        assert!(nodes.len() > 100, "harness: a tree worth comparing");
        for siblings_counted in [SiblingsCounted::All, SiblingsCounted::SameType] {
            for class_change_remounts in [false, true] {
                for id_is_key in [false, true] {
                    let identity = NodeIdentityConfig { siblings_counted, class_change_remounts, id_is_key };
                    let whole = precompute_reconciliation_keys(&nodes, &items, identity);
                    let one_by_one: Vec<u64> = (0..nodes.len())
                        .map(|i| calculate_reconciliation_key(&nodes, &items, NodeId::new(i), identity))
                        .collect();
                    assert_eq!(whole, one_by_one, "{identity:?}");
                }
            }
        }
    }

    /// One parent with k children: the keys take a number of steps linear in k. The per-node walk
    /// counts every earlier sibling of every node: k^2 / 2.
    #[test]
    fn the_keys_of_one_parent_with_many_children_take_a_step_per_node() {
        let work = |k: usize| {
            let spec = Spec(
                NodeData::create_div(),
                (0..k).map(|_| Spec(NodeData::create_div(), Vec::new())).collect(),
            );
            let mut nodes = Vec::new();
            let mut items = Vec::new();
            flatten(&spec, None, None, &mut nodes, &mut items);
            let mut steps = 0;
            let keys = precompute_reconciliation_keys_metered(
                &nodes,
                &items,
                NodeIdentityConfig::default(),
                &mut steps,
            );
            assert_eq!(keys.len(), k + 1);
            steps
        };
        let (small, large) = (work(500), work(2_000));
        assert!(small >= 500, "harness: the steps were counted ({small})");
        assert!(
            large <= small * 5,
            "four times the children took {large} steps for {small}: more than linear"
        );
    }

    #[test]
    fn reconciliation_key_single_node() {
        let node_data = vec![NodeData::create_div()];
        let hierarchy = vec![hitem(None, None, None, None)];
        let direct = calculate_reconciliation_key(
            &node_data,
            &hierarchy,
            NodeId::new(0),
            NodeIdentityConfig::default(),
        );
        let pre = precompute_reconciliation_keys(
            &node_data,
            &hierarchy,
            NodeIdentityConfig::default(),
        )[0];
        assert_eq!(direct, pre);
    }

    #[test]
    fn reconciliation_key_distinguishes_siblings() {
        // root 0 with two div children 1 and 2 — nth-of-type must differ.
        let node_data = vec![NodeData::create_div(); 3];
        let hierarchy = vec![
            hitem(None, None, None, Some(2)), // root: first_child=1, last_child=2
            hitem(Some(0), None, Some(2), None), // child 1
            hitem(Some(0), Some(1), None, None), // child 2
        ];
        let k1 = calculate_reconciliation_key(
            &node_data,
            &hierarchy,
            NodeId::new(1),
            NodeIdentityConfig::default(),
        );
        let k2 = calculate_reconciliation_key(
            &node_data,
            &hierarchy,
            NodeId::new(2),
            NodeIdentityConfig::default(),
        );
        assert_ne!(k1, k2);
    }

    #[test]
    fn cursor_offsets_are_always_char_boundaries() {
        // "héllo": h=0, é=1..3 (2 bytes), l=3, l=4, o=5 (len 6).
        let old = "héllo";
        let new = "héllo wörld"; // ö is multibyte too
        for c in 0..=old.len() {
            let r = reconcile_cursor_position(old, new, c);
            assert!(
                new.is_char_boundary(r),
                "cursor {c} mapped to non-char-boundary offset {r} in {new:?}",
            );
            assert!(r <= new.len());
        }
        // Deletion inside a multibyte suffix must not split a codepoint.
        let r = reconcile_cursor_position("aömega", "bömega", 3);
        assert!("bömega".is_char_boundary(r));
    }

    #[test]
    fn cursor_prefix_unchanged_stays_put() {
        assert_eq!(reconcile_cursor_position("Hello", "Hello World", 5), 5);
    }

    #[test]
    fn cursor_empty_cases() {
        assert_eq!(reconcile_cursor_position("", "abc", 0), 3);
        assert_eq!(reconcile_cursor_position("abc", "", 2), 0);
        assert_eq!(reconcile_cursor_position("abc", "abc", 2), 2);
    }
}

// ============================================================================
// Autotest: adversarial unit tests
// ============================================================================
//
// Generated against the autotest task spec for `core/src/diff.rs`. Strategy per
// category:
//
//   * numeric      -> 0 / MIN / MAX / overflow / NaN / saturation
//   * "parser"-ish -> malformed, huge, boundary and unicode text input (`reconcile_cursor_position`
//     is the byte-offset parser here)
//   * round-trip   -> precompute == per-node compute, fingerprint == recompute, BitOr ==
//     BitOrAssign
//   * getters /    -> invariants hold on default, empty and extreme instances predicates
//
// The module is inline (not `core/tests/`) because `has_*_callback`,
// `create_lifecycle_event` and `ChangeAccumulator::classify_change_scope` are
// private to this module.
#[cfg(test)]
mod autotest_generated {
    use azul_css::{
        css::CssPropertyValue,
        props::{layout::LayoutWidth, property::CssProperty},
    };

    use super::*;
    use crate::{
        callbacks::CoreCallback,
        dom::{DatasetMergeCallbackType, TabIndex},
        geom::{LogicalPosition, LogicalSize},
        refany::{OptionRefAny, RefAny},
        resources::{ImageRef, RawImageFormat},
    };

    // ---------------------------------------------------------------- helpers

    // `CoreCallback::cb` is a raw `usize` fn-pointer slot. `reconcile_dom` only
    // ever inspects `CoreCallbackData::event`, never calls through the pointer,
    // so `0` is a safe sentinel (same convention as
    // `core/tests/reconciliation/deep_reconciliation.rs`).
    fn noop_callback() -> CoreCallback {
        CoreCallback {
            cb: 0usize,
            ctx: OptionRefAny::None,
        }
    }

    fn with_cb(mut nd: NodeData, filter: ComponentEventFilter) -> NodeData {
        nd.add_callback(
            EventFilter::Component(filter),
            RefAny::new(0u32),
            noop_callback(),
        );
        nd
    }

    // Build a NodeHierarchyItem from optional 0-based indices (encoded 1-based).
    fn hitem(
        parent: Option<usize>,
        prev: Option<usize>,
        next: Option<usize>,
        last_child: Option<usize>,
    ) -> NodeHierarchyItem {
        NodeHierarchyItem {
            parent: parent.map_or(0, |p| p + 1),
            previous_sibling: prev.map_or(0, |p| p + 1),
            next_sibling: next.map_or(0, |p| p + 1),
            last_child: last_child.map_or(0, |p| p + 1),
        }
    }

    fn rect(w: f32, h: f32) -> LogicalRect {
        LogicalRect::new(LogicalPosition::new(0.0, 0.0), LogicalSize::new(w, h))
    }

    fn layout_of(entries: &[(usize, LogicalRect)]) -> OrderedMap<NodeId, LogicalRect> {
        let mut m = OrderedMap::default();
        for (idx, r) in entries {
            m.insert(NodeId::new(*idx), *r);
        }
        m
    }

    fn no_layout() -> OrderedMap<NodeId, LogicalRect> {
        OrderedMap::default()
    }

    // Flat diff: empty hierarchies exercise the documented "degrade gracefully"
    // path of the structural reconciliation key.
    fn diff_flat(old: &[NodeData], new: &[NodeData]) -> DiffResult {
        reconcile_dom(
            old,
            new,
            &[],
            &[],
            &no_layout(),
            &no_layout(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        )
    }

    fn count_events(r: &DiffResult, t: EventType) -> usize {
        r.events.iter().filter(|e| e.event_type == t).count()
    }

    fn id_node(id: &str) -> NodeData {
        NodeData::create_div().with_ids_and_classes(vec![IdOrClass::Id(id.into())].into())
    }

    fn class_node(class: &str) -> NodeData {
        NodeData::create_div().with_ids_and_classes(vec![IdOrClass::Class(class.into())].into())
    }

    // A representative unicode torture corpus: multi-byte, combining marks, RTL,
    // ZWJ emoji sequences, CJK, and a lone BOM.
    const UNICODE_SAMPLES: &[&str] = &[
        "",
        "a",
        "héllo",
        "e\u{0301}galite\u{0301}", // combining acute accents
        "مرحبا بالعالم",           // RTL Arabic
        "👨‍👩‍👧‍👦 family",               // ZWJ emoji sequence
        "日本語のテキスト",
        "\u{feff}bom-prefixed",
        "🇩🇪🇫🇷🇯🇵", // regional indicator pairs
        "mixed 漢字 and ascii ✅",
    ];

    // ========================================================================
    // NodeChangeSet — constructor / predicates / numeric bit ops
    // ========================================================================

    #[test]
    fn autotest_changeset_empty_is_a_neutral_element() {
        let e = NodeChangeSet::empty();
        assert_eq!(e.bits, 0);
        assert!(e.is_empty());
        assert!(!e.needs_layout());
        assert!(!e.needs_paint());
        assert!(e.is_visually_unchanged());
        // `Default` must agree with `empty()`.
        assert_eq!(NodeChangeSet::default(), e);
        // Neutral under BitOr in both directions.
        let mut some = NodeChangeSet::empty();
        some.insert(NodeChangeSet::TEXT_CONTENT);
        assert_eq!((some | e).bits, some.bits);
        assert_eq!((e | some).bits, some.bits);
    }

    #[test]
    fn autotest_changeset_contains_zero_is_vacuously_true() {
        // `contains` is an ALL-bits test: `(bits & 0) == 0` holds for every
        // value, including the empty set. Pin the semantics so a future rewrite
        // to `(bits & flag) != 0` (an ANY-bits test) is caught.
        assert!(NodeChangeSet::empty().contains(0));
        let mut s = NodeChangeSet::empty();
        s.insert(NodeChangeSet::CALLBACKS);
        assert!(s.contains(0));
        assert!(NodeChangeSet { bits: u32::MAX }.contains(0));
    }

    #[test]
    fn autotest_changeset_intersects_zero_is_always_false() {
        // `intersects` is an ANY-bits test: masking with 0 can never be non-zero.
        assert!(!NodeChangeSet::empty().intersects(0));
        assert!(!NodeChangeSet { bits: u32::MAX }.intersects(0));
    }

    #[test]
    fn autotest_changeset_contains_is_all_bits_intersects_is_any_bits() {
        let mut s = NodeChangeSet::empty();
        s.insert(NodeChangeSet::TEXT_CONTENT);

        let both = NodeChangeSet::TEXT_CONTENT | NodeChangeSet::IMAGE_CHANGED;
        assert!(!s.contains(both), "contains() must require ALL bits");
        assert!(s.intersects(both), "intersects() must require ANY bit");
        assert!(s.contains(NodeChangeSet::TEXT_CONTENT));
    }

    #[test]
    fn autotest_changeset_insert_min_max_and_idempotent() {
        // MIN (0) is a no-op.
        let mut s = NodeChangeSet::empty();
        s.insert(0);
        assert!(s.is_empty());

        // MAX must not panic and must saturate to "all bits set".
        let mut s = NodeChangeSet::empty();
        s.insert(u32::MAX);
        assert_eq!(s.bits, u32::MAX);
        // Inserting again is idempotent (OR, not ADD -> cannot overflow).
        s.insert(u32::MAX);
        assert_eq!(s.bits, u32::MAX);
        s.insert(NodeChangeSet::TEXT_CONTENT);
        assert_eq!(s.bits, u32::MAX);

        // With every bit set, all defined flags are present.
        assert!(s.contains(NodeChangeSet::NODE_TYPE_CHANGED));
        assert!(s.contains(NodeChangeSet::AFFECTS_LAYOUT));
        assert!(s.contains(NodeChangeSet::AFFECTS_PAINT));
        assert!(s.needs_layout());
        assert!(s.needs_paint());
        assert!(!s.is_visually_unchanged());
        assert!(!s.is_empty());
    }

    #[test]
    fn autotest_changeset_undefined_high_bits_trigger_no_work() {
        // Bits outside every defined flag must not be interpreted as layout or
        // paint work — but the set is still non-empty.
        let s = NodeChangeSet {
            bits: 0b1000_0000_0000_0000_0000_0000_0000_0000,
        };
        assert!(!s.is_empty());
        assert!(!s.needs_layout());
        assert!(!s.needs_paint());
        assert!(s.is_visually_unchanged());
    }

    #[test]
    fn autotest_changeset_layout_and_paint_masks_are_disjoint() {
        // A single flag must never mean "relayout AND repaint" — the two
        // composite masks partition the visual flags.
        assert_eq!(
            NodeChangeSet::AFFECTS_LAYOUT & NodeChangeSet::AFFECTS_PAINT,
            0,
            "AFFECTS_LAYOUT and AFFECTS_PAINT must not overlap",
        );

        for flag in [
            NodeChangeSet::NODE_TYPE_CHANGED,
            NodeChangeSet::TEXT_CONTENT,
            NodeChangeSet::IDS_AND_CLASSES,
            NodeChangeSet::INLINE_STYLE_LAYOUT,
            NodeChangeSet::CHILDREN_CHANGED,
            NodeChangeSet::IMAGE_CHANGED,
            NodeChangeSet::CONTENTEDITABLE,
            NodeChangeSet::CUSTOM_PROPERTIES,
            NodeChangeSet::CONTENT_LANGUAGE,
            NodeChangeSet::INLINE_STYLE_PAINT,
            NodeChangeSet::STYLED_STATE,
            NodeChangeSet::CALLBACKS,
            NodeChangeSet::DATASET,
            NodeChangeSet::ACCESSIBILITY,
        ] {
            let mut s = NodeChangeSet::empty();
            s.insert(flag);
            assert!(
                !(s.needs_layout() && s.needs_paint()),
                "flag {flag:#b} is both"
            );
            // `is_visually_unchanged` is exactly "neither layout nor paint".
            assert_eq!(
                s.is_visually_unchanged(),
                !s.needs_layout() && !s.needs_paint(),
                "is_visually_unchanged() disagrees with needs_layout/needs_paint for {flag:#b}",
            );
        }
    }

    #[test]
    fn autotest_changeset_nonvisual_flags_are_visually_unchanged() {
        let mut s = NodeChangeSet::empty();
        s.insert(NodeChangeSet::CALLBACKS);
        s.insert(NodeChangeSet::DATASET);
        s.insert(NodeChangeSet::ACCESSIBILITY);
        s.insert(NodeChangeSet::TAB_INDEX); // TAB_INDEX is in neither mask
        assert!(!s.is_empty());
        assert!(s.is_visually_unchanged());
        assert!(!s.needs_layout());
        assert!(!s.needs_paint());
    }

    #[test]
    fn autotest_changeset_bitor_matches_bitorassign() {
        // Round-trip: the two operators must agree, and BitOr must be
        // commutative + idempotent for arbitrary (including undefined) bits.
        for (a, b) in [
            (0u32, 0u32),
            (0, u32::MAX),
            (u32::MAX, u32::MAX),
            (NodeChangeSet::TEXT_CONTENT, NodeChangeSet::STYLED_STATE),
            (0xDEAD_BEEF, 0x0BAD_F00D),
        ] {
            let (sa, sb) = (NodeChangeSet { bits: a }, NodeChangeSet { bits: b });

            let by_operator = sa | sb;
            assert_eq!(by_operator.bits, a | b);

            let mut by_assign = sa;
            by_assign |= sb;
            assert_eq!(by_assign, by_operator);

            assert_eq!((sb | sa).bits, by_operator.bits, "BitOr must commute");
            assert_eq!((by_operator | by_operator).bits, by_operator.bits);
        }
    }

    // ========================================================================
    // NodeChangeReport — getters / predicates
    // ========================================================================

    #[test]
    fn autotest_change_report_default_is_inert() {
        let r = NodeChangeReport::default();
        assert!(!r.needs_layout());
        assert!(!r.needs_paint());
        assert!(r.is_visually_unchanged());
        assert_eq!(r.relayout_scope, RelayoutScope::None);
        assert!(r.changed_css_properties.is_empty());
        assert!(r.text_change.is_none());
    }

    #[test]
    fn autotest_change_report_scope_alone_forces_layout() {
        // An empty change_set with a non-None scope must still request layout:
        // `needs_layout()` ORs the two sources.
        let r = NodeChangeReport {
            relayout_scope: RelayoutScope::IfcOnly,
            ..Default::default()
        };
        assert!(r.needs_layout());
        assert!(!r.needs_paint());
        assert!(!r.is_visually_unchanged());
    }

    #[test]
    fn autotest_change_report_paint_flag_does_not_force_layout() {
        let mut r = NodeChangeReport::default();
        r.change_set.insert(NodeChangeSet::STYLED_STATE);
        assert!(!r.needs_layout());
        assert!(r.needs_paint());
        assert!(!r.is_visually_unchanged());
    }

    // ========================================================================
    // reconcile_cursor_position — the byte-offset "parser": unicode + boundary
    // ========================================================================

    #[test]
    fn autotest_cursor_result_is_always_a_valid_slice_index() {
        // The core safety invariant: whatever comes back must be <= new.len()
        // AND land on a char boundary, or a later `&new_text[..cursor]` panics.
        // Sweep every in-range cursor over every pair of the unicode corpus.
        for old in UNICODE_SAMPLES {
            for new in UNICODE_SAMPLES {
                for cursor in 0..=old.len() {
                    let r = reconcile_cursor_position(old, new, cursor);
                    assert!(
                        r <= new.len(),
                        "cursor {cursor} in {old:?} -> {r} exceeds len of {new:?}",
                    );
                    assert!(
                        new.is_char_boundary(r),
                        "cursor {cursor} in {old:?} -> {r} splits a codepoint in {new:?}",
                    );
                    // Must be usable as a real slice index.
                    let _ = &new[..r];
                }
            }
        }
    }

    #[test]
    fn autotest_cursor_is_deterministic() {
        // Same inputs must always give the same answer (no hashing / iteration
        // order leaking into the result).
        for old in UNICODE_SAMPLES {
            for new in UNICODE_SAMPLES {
                let a = reconcile_cursor_position(old, new, old.len() / 2);
                let b = reconcile_cursor_position(old, new, old.len() / 2);
                assert_eq!(a, b);
            }
        }
    }

    #[test]
    fn autotest_cursor_zero_stays_zero_when_texts_differ_at_byte_zero() {
        // cursor 0 <= common_prefix (0) -> snap(0) == 0.
        assert_eq!(reconcile_cursor_position("abc", "xyz", 0), 0);
        assert_eq!(reconcile_cursor_position("日本", "中国", 0), 0);
    }

    #[test]
    fn autotest_cursor_identical_text_clamps_to_len() {
        // Equal texts short-circuit to `snap(cursor)`, which clamps to len and
        // snaps down to a char boundary — so even an absurd cursor is safe here.
        assert_eq!(reconcile_cursor_position("abc", "abc", usize::MAX), 3);
        assert_eq!(reconcile_cursor_position("héllo", "héllo", usize::MAX), 6);
        // Snapping down: byte 2 is mid-'é' (bytes 1..3) -> snaps to 1.
        assert_eq!(reconcile_cursor_position("héllo", "héllo", 2), 1);
    }

    #[test]
    fn autotest_cursor_empty_sides_are_documented_constants() {
        // Empty old  -> end of new. Empty new -> 0. Both empty -> 0 (equal-text path).
        for new in UNICODE_SAMPLES {
            assert_eq!(reconcile_cursor_position("", new, 0), new.len());
            assert_eq!(reconcile_cursor_position("", new, usize::MAX), new.len());
        }
        for old in UNICODE_SAMPLES {
            if old.is_empty() {
                continue; // equal-text path, covered above
            }
            assert_eq!(reconcile_cursor_position(old, "", 0), 0);
            assert_eq!(reconcile_cursor_position(old, "", old.len()), 0);
        }
    }

    #[test]
    fn autotest_cursor_appended_text_keeps_prefix_cursor() {
        // Pure append: any cursor inside the common prefix is untouched.
        let old = "Hello";
        let new = "Hello, World";
        for cursor in 0..=old.len() {
            assert_eq!(reconcile_cursor_position(old, new, cursor), cursor);
        }
    }

    #[test]
    fn autotest_cursor_deleted_tail_clamps_into_new_text() {
        // Pure truncation: a cursor past the end of the new text must land at
        // the new end, never beyond it.
        let old = "Hello, World";
        let new = "Hello";
        assert_eq!(reconcile_cursor_position(old, new, old.len()), new.len());
        assert_eq!(reconcile_cursor_position(old, new, 5), 5);
    }

    #[test]
    fn autotest_cursor_multibyte_insert_before_cursor_shifts_by_suffix_rule() {
        // Insert a 2-byte 'ö' at the front; a cursor sitting in the (unchanged)
        // suffix must keep its distance from the END of the string.
        let old = "mega";
        let new = "ömega";
        let r = reconcile_cursor_position(old, new, 4); // end of old
        assert_eq!(r, new.len());
        assert!(new.is_char_boundary(r));
    }

    #[test]
    fn autotest_cursor_huge_inputs_do_not_hang_or_panic() {
        // 200k-byte strings: the prefix/suffix scans are linear, so this must
        // complete quickly and stay in-bounds.
        let old: String = std::iter::repeat_n('a', 200_000).collect();
        let mut new = old.clone();
        new.push_str("tail");

        let r = reconcile_cursor_position(&old, &new, old.len());
        assert!(r <= new.len());
        assert!(new.is_char_boundary(r));

        // Huge multibyte string: every returned offset must still be a boundary.
        let old_u: String = std::iter::repeat_n('é', 50_000).collect();
        let new_u: String = std::iter::repeat_n('é', 49_999).collect();
        let r = reconcile_cursor_position(&old_u, &new_u, old_u.len());
        assert!(r <= new_u.len());
        assert!(new_u.is_char_boundary(r));
    }

    // Regression test for a former underflow: `reconcile_cursor_position` used
    // to compute `old_text.len() - old_cursor_byte` unchecked, which panicked
    // (debug) / wrapped (release) when the caller passed a cursor byte offset
    // PAST the end of `old_text`. Reaching it needs: old != new, both non-empty,
    // cursor > common_prefix and cursor >= old_suffix_start — e.g.
    // ("abc", "abd", usize::MAX). The fix uses `saturating_sub` so an
    // out-of-range cursor clamps to the end of the new text like every other
    // path here.
    #[test]
    fn autotest_cursor_out_of_range_cursor_must_saturate_not_underflow() {
        // Expected: clamp to the end of the new text, exactly like every other path.
        assert_eq!(reconcile_cursor_position("abc", "abd", usize::MAX), 3);
        assert_eq!(reconcile_cursor_position("abc", "abd", 99), 3);
        assert_eq!(reconcile_cursor_position("héllo", "héllx", usize::MAX), 6);
    }

    // ========================================================================
    // get_node_text_content — round-trip
    // ========================================================================

    #[test]
    fn autotest_text_content_round_trips_unicode() {
        for s in UNICODE_SAMPLES {
            let node = NodeData::create_text_do_not_use_without_block_level_wrapper(*s);
            assert_eq!(
                get_node_text_content(&node),
                Some(*s),
                "create_text -> get_node_text_content must round-trip {s:?}",
            );
        }
    }

    #[test]
    fn autotest_text_content_is_none_for_non_text_nodes() {
        assert_eq!(get_node_text_content(&NodeData::create_div()), None);
        assert_eq!(get_node_text_content(&NodeData::create_body()), None);
        assert_eq!(get_node_text_content(&NodeData::create_br()), None);
        let img = NodeData::create_image(ImageRef::null_image(
            1,
            1,
            RawImageFormat::RGBA8,
            Vec::new(),
        ));
        assert_eq!(get_node_text_content(&img), None);
    }

    // ========================================================================
    // has_*_callback predicates
    // ========================================================================

    #[test]
    fn autotest_callback_predicates_all_false_without_callbacks() {
        let n = NodeData::create_div();
        assert!(!has_mount_callback(&n));
        assert!(!has_unmount_callback(&n));
        assert!(!has_resize_callback(&n));
        assert!(!has_update_callback(&n));
    }

    #[test]
    fn autotest_callback_predicates_are_mutually_exclusive_per_filter() {
        // Each predicate must recognise exactly its own ComponentEventFilter.
        let cases = [
            (
                ComponentEventFilter::AfterMount,
                [true, false, false, false],
            ),
            (
                ComponentEventFilter::BeforeUnmount,
                [false, true, false, false],
            ),
            (
                ComponentEventFilter::NodeResized,
                [false, false, true, false],
            ),
            (ComponentEventFilter::Updated, [false, false, false, true]),
            // A Component filter that none of the four predicates handle.
            (ComponentEventFilter::Selected, [false, false, false, false]),
            (
                ComponentEventFilter::DefaultAction,
                [false, false, false, false],
            ),
        ];

        for (filter, expected) in cases {
            let n = with_cb(NodeData::create_div(), filter);
            let got = [
                has_mount_callback(&n),
                has_unmount_callback(&n),
                has_resize_callback(&n),
                has_update_callback(&n),
            ];
            assert_eq!(got, expected, "predicate mismatch for {filter:?}");
        }
    }

    #[test]
    fn autotest_callback_predicates_find_target_among_many() {
        // The target callback is last of several — `any()` must still find it.
        let mut n = NodeData::create_div();
        for f in [
            ComponentEventFilter::Selected,
            ComponentEventFilter::DefaultAction,
            ComponentEventFilter::NodeResized,
        ] {
            n = with_cb(n, f);
        }
        assert!(has_resize_callback(&n));
        assert!(!has_mount_callback(&n));
    }

    // ========================================================================
    // create_lifecycle_event (private)
    // ========================================================================

    #[test]
    fn autotest_lifecycle_event_fields_are_wired_consistently() {
        let ts = Instant::now();
        let ev = create_lifecycle_event(
            EventType::Mount,
            NodeId::new(1_000_000),
            DomId::ROOT_ID,
            &ts,
            LifecycleEventData {
                reason: LifecycleReason::InitialMount,
                previous_bounds: None,
                current_bounds: rect(1.0, 2.0),
            },
        );

        assert_eq!(ev.event_type, EventType::Mount);
        assert_eq!(ev.source, EventSource::Lifecycle);
        assert_eq!(ev.phase, EventPhase::Target);
        // A lifecycle event is delivered at its target, so the two must agree.
        assert_eq!(ev.target, ev.current_target);
        assert_eq!(
            ev.target.node.into_crate_internal(),
            Some(NodeId::new(1_000_000)),
            "NodeId must survive the 1-based NodeHierarchyItemId encoding",
        );
        assert!(!ev.stopped);
        assert!(!ev.stopped_immediate);
        assert!(!ev.prevented_default);

        let EventData::Lifecycle(data) = &ev.data else {
            panic!("expected EventData::Lifecycle, got {:?}", ev.data);
        };
        assert!(data.previous_bounds.is_none());
        assert_eq!(data.current_bounds, rect(1.0, 2.0));
    }

    // ========================================================================
    // compute_node_changes
    // ========================================================================

    #[test]
    fn autotest_compute_changes_identical_nodes_report_nothing() {
        let a = NodeData::create_text_do_not_use_without_block_level_wrapper("same");
        let b = NodeData::create_text_do_not_use_without_block_level_wrapper("same");
        let changes = compute_node_changes(&a, &b, None, None);
        assert!(
            changes.is_empty(),
            "identical nodes must produce no change flags, got {:#b}",
            changes.bits,
        );
        assert!(changes.is_visually_unchanged());
    }

    #[test]
    fn autotest_compute_changes_node_type_change_short_circuits_everything() {
        // The documented early-return: when the discriminant changes, NOTHING
        // else is inspected — even though these two nodes ALSO differ in
        // classes, callbacks, inline CSS, tab index and contenteditable, and
        // sit in different styled states.
        let old = NodeData::create_div();
        let new = with_cb(
            NodeData::create_text_do_not_use_without_block_level_wrapper("now a text node")
                .with_ids_and_classes(vec![IdOrClass::Class("brand-new".into())].into())
                .with_css("width: 10px")
                .with_tab_index(TabIndex::NoKeyboardFocus)
                .with_contenteditable(true),
            ComponentEventFilter::AfterMount,
        );

        let hovered = StyledNodeState {
            hover: true,
            ..StyledNodeState::default()
        };
        let changes = compute_node_changes(
            &old,
            &new,
            Some(&StyledNodeState::default()),
            Some(&hovered),
        );
        assert_eq!(
            changes.bits,
            NodeChangeSet::NODE_TYPE_CHANGED,
            "a node-type change must be reported alone (early return)",
        );
    }

    #[test]
    fn autotest_compute_changes_text_content_unicode() {
        for (i, s) in UNICODE_SAMPLES.iter().enumerate() {
            let old = NodeData::create_text_do_not_use_without_block_level_wrapper(*s);

            // Same text -> no TEXT_CONTENT flag.
            let same = NodeData::create_text_do_not_use_without_block_level_wrapper(*s);
            assert!(
                !compute_node_changes(&old, &same, None, None)
                    .contains(NodeChangeSet::TEXT_CONTENT),
                "identical text {s:?} must not report TEXT_CONTENT",
            );

            // Different text -> TEXT_CONTENT flag.
            let other = UNICODE_SAMPLES[(i + 1) % UNICODE_SAMPLES.len()];
            if other == *s {
                continue;
            }
            let changed = NodeData::create_text_do_not_use_without_block_level_wrapper(other);
            assert!(
                compute_node_changes(&old, &changed, None, None)
                    .contains(NodeChangeSet::TEXT_CONTENT),
                "{s:?} -> {other:?} must report TEXT_CONTENT",
            );
        }
    }

    #[test]
    fn autotest_compute_changes_paint_only_css_never_sets_layout() {
        // `color` is RelayoutScope::None -> paint bucket only.
        let old = NodeData::create_div().with_css("color: red");
        let new = NodeData::create_div().with_css("color: blue");
        let changes = compute_node_changes(&old, &new, None, None);

        assert!(changes.contains(NodeChangeSet::INLINE_STYLE_PAINT));
        assert!(
            !changes.contains(NodeChangeSet::INLINE_STYLE_LAYOUT),
            "a paint-only property must not request relayout",
        );
        assert!(changes.needs_paint());
        assert!(!changes.needs_layout());
    }

    #[test]
    fn autotest_compute_changes_sizing_css_sets_layout_not_paint() {
        // `width` is RelayoutScope::SizingOnly -> layout bucket.
        let old = NodeData::create_div().with_css("width: 10px");
        let new = NodeData::create_div().with_css("width: 20px");
        let changes = compute_node_changes(&old, &new, None, None);

        assert!(changes.contains(NodeChangeSet::INLINE_STYLE_LAYOUT));
        assert!(!changes.contains(NodeChangeSet::INLINE_STYLE_PAINT));
        assert!(changes.needs_layout());
    }

    #[test]
    fn autotest_compute_changes_detects_removed_property() {
        // Regression guard for the AUDIT note at diff.rs:270 — a property that
        // exists only on the OLD node (i.e. was removed) must still be marked.
        let old = NodeData::create_div().with_css("color: red");
        let new = NodeData::create_div();
        let changes = compute_node_changes(&old, &new, None, None);
        assert!(
            changes.contains(NodeChangeSet::INLINE_STYLE_PAINT),
            "removing an inline property must be reported, got {:#b}",
            changes.bits,
        );
    }

    #[test]
    fn autotest_compute_changes_detects_added_property() {
        let old = NodeData::create_div();
        let new = NodeData::create_div().with_css("width: 5px");
        let changes = compute_node_changes(&old, &new, None, None);
        assert!(changes.contains(NodeChangeSet::INLINE_STYLE_LAYOUT));
    }

    #[test]
    fn autotest_compute_changes_ids_and_classes() {
        let changes = compute_node_changes(&class_node("a"), &class_node("b"), None, None);
        assert!(changes.contains(NodeChangeSet::IDS_AND_CLASSES));

        // Same classes -> no flag.
        let changes = compute_node_changes(&class_node("a"), &class_node("a"), None, None);
        assert!(!changes.contains(NodeChangeSet::IDS_AND_CLASSES));
    }

    #[test]
    fn autotest_compute_changes_styled_state() {
        let n = NodeData::create_div();
        let calm = StyledNodeState::default();
        let hovered = StyledNodeState {
            hover: true,
            ..StyledNodeState::default()
        };

        let changes = compute_node_changes(&n, &n, Some(&calm), Some(&hovered));
        assert!(changes.contains(NodeChangeSet::STYLED_STATE));
        assert!(changes.needs_paint());
        assert!(!changes.needs_layout());

        // Same state -> no flag; and None/None -> no flag.
        assert!(!compute_node_changes(&n, &n, Some(&calm), Some(&calm))
            .contains(NodeChangeSet::STYLED_STATE));
        assert!(!compute_node_changes(&n, &n, None, None).contains(NodeChangeSet::STYLED_STATE));

        // None vs Some(default) are *different* inputs and must be reported.
        assert!(
            compute_node_changes(&n, &n, None, Some(&calm)).contains(NodeChangeSet::STYLED_STATE)
        );
    }

    #[test]
    fn autotest_compute_changes_tab_index_and_contenteditable() {
        let plain = NodeData::create_div();

        let editable = NodeData::create_div().with_contenteditable(true);
        let changes = compute_node_changes(&plain, &editable, None, None);
        assert!(changes.contains(NodeChangeSet::CONTENTEDITABLE));
        assert!(
            changes.needs_layout(),
            "CONTENTEDITABLE is in AFFECTS_LAYOUT"
        );

        let tabbed = NodeData::create_div().with_tab_index(TabIndex::OverrideInParent(3));
        let changes = compute_node_changes(&plain, &tabbed, None, None);
        assert!(changes.contains(NodeChangeSet::TAB_INDEX));
        // TAB_INDEX is in neither composite mask -> no visual work.
        assert!(changes.is_visually_unchanged());
    }

    #[test]
    fn autotest_compute_changes_callbacks_count_and_identity() {
        let plain = NodeData::create_div();
        let one = with_cb(NodeData::create_div(), ComponentEventFilter::AfterMount);

        // Different callback counts.
        let changes = compute_node_changes(&plain, &one, None, None);
        assert!(changes.contains(NodeChangeSet::CALLBACKS));
        assert!(
            changes.is_visually_unchanged(),
            "callbacks are not a visual change"
        );

        // Same count, different event filter.
        let other = with_cb(NodeData::create_div(), ComponentEventFilter::BeforeUnmount);
        let changes = compute_node_changes(&one, &other, None, None);
        assert!(changes.contains(NodeChangeSet::CALLBACKS));

        // Same count, same filter -> no flag (cb pointer 0 == 0).
        let same = with_cb(NodeData::create_div(), ComponentEventFilter::AfterMount);
        let changes = compute_node_changes(&one, &same, None, None);
        assert!(!changes.contains(NodeChangeSet::CALLBACKS));
    }

    #[test]
    fn autotest_compute_changes_image_identity_is_by_image_id() {
        // `ImageRef` hashes its process-unique `id`: shallow clones share it,
        // every fresh `null_image()` gets a new one.
        let img = ImageRef::null_image(4, 4, RawImageFormat::RGBA8, Vec::new());
        let same = NodeData::create_image(img.clone());
        let also_same = NodeData::create_image(img.clone());
        assert!(
            !compute_node_changes(&same, &also_same, None, None)
                .contains(NodeChangeSet::IMAGE_CHANGED),
            "two nodes holding clones of the SAME ImageRef must not report a change",
        );

        // A distinct allocation, even with identical pixels/dimensions, is a
        // different image as far as reconciliation is concerned.
        let other = NodeData::create_image(ImageRef::null_image(
            4,
            4,
            RawImageFormat::RGBA8,
            Vec::new(),
        ));
        let changes = compute_node_changes(&same, &other, None, None);
        assert!(changes.contains(NodeChangeSet::IMAGE_CHANGED));
        assert!(changes.needs_layout(), "IMAGE_CHANGED is in AFFECTS_LAYOUT");
    }

    // ========================================================================
    // calculate_reconciliation_key / precompute_reconciliation_keys
    // ========================================================================

    #[test]
    fn autotest_rec_key_empty_node_data_is_safe() {
        assert!(precompute_reconciliation_keys(&[], &[], NodeIdentityConfig::default()).is_empty());
    }

    #[test]
    fn autotest_rec_key_precompute_matches_per_node_calculation() {
        // Round-trip: the O(1)-lookup table must agree with the direct call for
        // every node — the whole point of precomputing.
        let node_data = vec![
            NodeData::create_div(),
            class_node("row"),
            NodeData::create_text_do_not_use_without_block_level_wrapper("leaf"),
            id_node("footer"),
        ];
        let hierarchy = vec![
            hitem(None, None, None, Some(3)),
            hitem(Some(0), None, Some(2), None),
            hitem(Some(0), Some(1), Some(3), None),
            hitem(Some(0), Some(2), None, None),
        ];

        let keys = precompute_reconciliation_keys(
            &node_data,
            &hierarchy,
            NodeIdentityConfig::default(),
        );
        assert_eq!(keys.len(), node_data.len());
        for (i, k) in keys.iter().enumerate() {
            assert_eq!(
                *k,
                calculate_reconciliation_key(
                    &node_data,
                    &hierarchy,
                    NodeId::new(i),
                    NodeIdentityConfig::default(),
                ),
                "precomputed key for node {i} disagrees with the direct call",
            );
        }
    }

    #[test]
    fn autotest_rec_key_explicit_key_beats_css_id_and_node_type() {
        // Priority 1 is absolute: it ignores the CSS ID, the classes, the node
        // type and the position in the tree.
        let bare = NodeData::create_div().with_key(7u32);
        let decorated =
            NodeData::create_text_do_not_use_without_block_level_wrapper("totally different")
                .with_key(7u32)
                .with_ids_and_classes(
                    vec![IdOrClass::Id("hero".into()), IdOrClass::Class("x".into())].into(),
                );

        let a = calculate_reconciliation_key(
            &[bare],
            &[],
            NodeId::new(0),
            NodeIdentityConfig::default(),
        );
        let b = calculate_reconciliation_key(
            &[decorated],
            &[],
            NodeId::new(0),
            NodeIdentityConfig::default(),
        );
        assert_eq!(
            a, b,
            "an explicit .with_key() must dominate every other input"
        );
    }

    #[test]
    fn autotest_rec_key_css_id_used_when_no_explicit_key() {
        // The CSS id is a key only where the app says so (React's rules,
        // the default, treat it as an attribute like any other).
        let ids_are_keys = NodeIdentityConfig {
            id_is_key: true,
            ..NodeIdentityConfig::default()
        };
        let same_a = calculate_reconciliation_key(
            &[id_node("hero")],
            &[],
            NodeId::new(0),
            ids_are_keys,
        );
        let same_b = calculate_reconciliation_key(
            &[id_node("hero")],
            &[],
            NodeId::new(0),
            ids_are_keys,
        );
        let other = calculate_reconciliation_key(
            &[id_node("footer")],
            &[],
            NodeId::new(0),
            ids_are_keys,
        );

        assert_eq!(same_a, same_b, "the CSS-ID key must be stable");
        assert_ne!(
            same_a, other,
            "different CSS IDs must produce different keys"
        );
    }

    #[test]
    fn autotest_rec_key_classes_participate_in_the_structural_key() {
        // Classes are part of a node's identity only where the app says so
        // (React's rules, the default, keep a node whose classes change).
        let classes_remount = NodeIdentityConfig {
            class_change_remounts: true,
            ..NodeIdentityConfig::default()
        };
        let a = calculate_reconciliation_key(
            &[class_node("alpha")],
            &[],
            NodeId::new(0),
            classes_remount,
        );
        let b = calculate_reconciliation_key(
            &[class_node("beta")],
            &[],
            NodeId::new(0),
            classes_remount,
        );
        assert_ne!(a, b, "classes must feed the structural key");
    }

    #[test]
    fn autotest_rec_key_node_type_participates_in_the_structural_key() {
        let div = calculate_reconciliation_key(
            &[NodeData::create_div()],
            &[],
            NodeId::new(0),
            NodeIdentityConfig::default(),
        );
        let txt = calculate_reconciliation_key(
            &[NodeData::create_text_do_not_use_without_block_level_wrapper("x")],
            &[],
            NodeId::new(0),
            NodeIdentityConfig::default(),
        );
        assert_ne!(
            div, txt,
            "the node-type discriminant must feed the structural key"
        );
    }

    #[test]
    fn autotest_rec_key_hierarchy_shorter_than_node_data_is_safe() {
        // A truncated / absent hierarchy must degrade to the documented
        // "discriminant + classes" key instead of panicking.
        let node_data = vec![NodeData::create_div(), class_node("a"), id_node("b")];

        let with_none = precompute_reconciliation_keys(
            &node_data,
            &[],
            NodeIdentityConfig::default(),
        );
        let with_short = precompute_reconciliation_keys(
            &node_data,
            &[hitem(None, None, None, None)],
            NodeIdentityConfig::default(),
        );

        assert_eq!(with_none.len(), 3);
        assert_eq!(with_short.len(), 3);
        // Node 0 is a root either way, so both spellings must agree on it.
        assert_eq!(with_none[0], with_short[0]);
    }

    #[test]
    fn autotest_rec_key_identical_leaves_under_different_parents_differ() {
        // The parent chain must be folded in, otherwise keyless nodes under
        // unrelated parents would collide and migrate state across subtrees.
        //
        //   0 root
        //   ├── 1 (#left)   ── 3 div
        //   └── 2 (#right)  ── 4 div
        let node_data = vec![
            NodeData::create_div(),
            id_node("left"),
            id_node("right"),
            NodeData::create_div(),
            NodeData::create_div(),
        ];
        let hierarchy = vec![
            hitem(None, None, None, Some(2)),       // 0: children 1,2
            hitem(Some(0), None, Some(2), Some(3)), // 1: child 3
            hitem(Some(0), Some(1), None, Some(4)), // 2: child 4
            hitem(Some(1), None, None, None),       // 3
            hitem(Some(2), None, None, None),       // 4
        ];

        let k3 = calculate_reconciliation_key(
            &node_data,
            &hierarchy,
            NodeId::new(3),
            NodeIdentityConfig::default(),
        );
        let k4 = calculate_reconciliation_key(
            &node_data,
            &hierarchy,
            NodeId::new(4),
            NodeIdentityConfig::default(),
        );
        assert_ne!(
            k3, k4,
            "identical leaves under different parents must not share a key"
        );
    }

    // ========================================================================
    // calculate_contenteditable_key
    // ========================================================================

    #[test]
    fn autotest_contenteditable_key_is_deterministic_and_honours_explicit_keys() {
        let node_data = vec![NodeData::create_div().with_key(99u64)];
        let a = calculate_contenteditable_key(&node_data, &[], NodeId::new(0));
        let b = calculate_contenteditable_key(&node_data, &[], NodeId::new(0));
        assert_eq!(a, b, "must be deterministic");

        // Priority 1 is shared with the reconciliation key: for an explicitly
        // keyed node both functions return the SAME value.
        assert_eq!(
            a,
            calculate_reconciliation_key(
                &node_data,
                &[],
                NodeId::new(0),
                NodeIdentityConfig::default(),
            ),
            "explicit keys must be identical across both key functions",
        );
    }

    #[test]
    fn autotest_contenteditable_key_distinguishes_nth_of_type() {
        // <div><p>A</p><p contenteditable>B</p></div> — the two same-type
        // siblings must not collide (nth-of-type is folded in).
        let node_data = vec![
            NodeData::create_div(),
            NodeData::create_text_do_not_use_without_block_level_wrapper("A"),
            NodeData::create_text_do_not_use_without_block_level_wrapper("B"),
        ];
        let hierarchy = vec![
            hitem(None, None, None, Some(2)),
            hitem(Some(0), None, Some(2), None),
            hitem(Some(0), Some(1), None, None),
        ];

        let k1 = calculate_contenteditable_key(&node_data, &hierarchy, NodeId::new(1));
        let k2 = calculate_contenteditable_key(&node_data, &hierarchy, NodeId::new(2));
        assert_ne!(k1, k2, "same-type siblings must differ by nth-of-type");
    }

    #[test]
    fn autotest_contenteditable_key_empty_hierarchy_is_safe() {
        let node_data = vec![NodeData::create_div(), class_node("editor")];
        for i in 0..node_data.len() {
            let k = calculate_contenteditable_key(&node_data, &[], NodeId::new(i));
            assert_eq!(
                k,
                calculate_contenteditable_key(&node_data, &[], NodeId::new(i))
            );
        }
    }

    // ========================================================================
    // reconcile_dom
    // ========================================================================

    #[test]
    fn autotest_reconcile_empty_to_empty_is_a_no_op() {
        let r = diff_flat(&[], &[]);
        assert!(r.events.is_empty());
        assert!(r.node_moves.is_empty());
    }

    #[test]
    fn autotest_reconcile_mount_and_unmount_need_a_callback_to_fire() {
        // Without an AfterMount callback the node still mounts — it just fires
        // no event. Same for unmount. The events are opt-in.
        let silent_new = vec![NodeData::create_div()];
        let r = diff_flat(&[], &silent_new);
        assert!(r.events.is_empty(), "no callback -> no event");
        assert!(r.node_moves.is_empty());

        let loud_new = vec![with_cb(
            NodeData::create_div(),
            ComponentEventFilter::AfterMount,
        )];
        let r = diff_flat(&[], &loud_new);
        assert_eq!(count_events(&r, EventType::Mount), 1);

        let loud_old = vec![with_cb(
            NodeData::create_div(),
            ComponentEventFilter::BeforeUnmount,
        )];
        let r = diff_flat(&loud_old, &[]);
        assert_eq!(count_events(&r, EventType::Unmount), 1);
        assert!(r.node_moves.is_empty());
    }

    #[test]
    fn autotest_reconcile_node_moves_are_a_bijection() {
        // 50 indistinguishable divs on both sides: every old node must be
        // claimed exactly once and every new node must claim at most one old
        // node. A queue bug (double-consume) would break this immediately.
        let old: Vec<NodeData> = (0..50).map(|_| NodeData::create_div()).collect();
        let new: Vec<NodeData> = (0..50).map(|_| NodeData::create_div()).collect();

        let r = diff_flat(&old, &new);
        assert_eq!(r.node_moves.len(), 50);

        let mut seen_old = [false; 50];
        let mut seen_new = [false; 50];
        for m in &r.node_moves {
            assert!(!seen_old[m.old_node_id.index()], "old node claimed twice");
            assert!(!seen_new[m.new_node_id.index()], "new node matched twice");
            seen_old[m.old_node_id.index()] = true;
            seen_new[m.new_node_id.index()] = true;
        }
        assert!(
            seen_old.iter().all(|b| *b),
            "every old node must be claimed"
        );
        assert!(
            seen_new.iter().all(|b| *b),
            "every new node must be matched"
        );
        assert!(r.events.is_empty(), "no lifecycle callbacks -> no events");
    }

    #[test]
    fn autotest_reconcile_surplus_new_nodes_mount_and_surplus_old_unmount() {
        // 50 old, 60 new -> 50 matches + 10 mounts, no unmounts.
        let old: Vec<NodeData> = (0..50).map(|_| NodeData::create_div()).collect();
        let new: Vec<NodeData> = (0..60)
            .map(|_| with_cb(NodeData::create_div(), ComponentEventFilter::AfterMount))
            .collect();

        let r = diff_flat(&old, &new);
        assert_eq!(r.node_moves.len(), 50);
        assert_eq!(count_events(&r, EventType::Mount), 10);
        assert_eq!(count_events(&r, EventType::Unmount), 0);

        // 50 old, 40 new -> 40 matches + 10 unmounts.
        let old: Vec<NodeData> = (0..50)
            .map(|_| with_cb(NodeData::create_div(), ComponentEventFilter::BeforeUnmount))
            .collect();
        let new: Vec<NodeData> = (0..40).map(|_| NodeData::create_div()).collect();

        let r = diff_flat(&old, &new);
        assert_eq!(r.node_moves.len(), 40);
        assert_eq!(count_events(&r, EventType::Unmount), 10);
        assert_eq!(count_events(&r, EventType::Mount), 0);
    }

    #[test]
    fn autotest_reconcile_explicit_key_mismatch_mounts_instead_of_guessing() {
        // The documented rule: an explicit `.with_key()` that finds no partner
        // must NOT fall through to the content/structural tiers, even though
        // the two nodes are otherwise byte-identical.
        let old = vec![with_cb(
            NodeData::create_text_do_not_use_without_block_level_wrapper("same content")
                .with_key(1u32),
            ComponentEventFilter::BeforeUnmount,
        )];
        let new = vec![with_cb(
            NodeData::create_text_do_not_use_without_block_level_wrapper("same content")
                .with_key(2u32),
            ComponentEventFilter::AfterMount,
        )];

        let r = diff_flat(&old, &new);
        assert!(
            r.node_moves.is_empty(),
            "keys 1 and 2 must not match, got {:?}",
            r.node_moves,
        );
        assert_eq!(count_events(&r, EventType::Mount), 1);
        assert_eq!(count_events(&r, EventType::Unmount), 1);
    }

    #[test]
    fn autotest_reconcile_update_fires_only_on_rec_key_match_with_changed_content() {
        // Same key, changed text, Updated callback present -> Update event.
        let old =
            vec![NodeData::create_text_do_not_use_without_block_level_wrapper("v1").with_key(1u32)];
        let new = vec![with_cb(
            NodeData::create_text_do_not_use_without_block_level_wrapper("v2").with_key(1u32),
            ComponentEventFilter::Updated,
        )];

        let r = diff_flat(&old, &new);
        assert_eq!(r.node_moves.len(), 1, "the key must match across frames");
        assert_eq!(count_events(&r, EventType::Update), 1);

        // Same key, SAME content -> no Update. Both frames must be byte-identical
        // for this: `NodeData::hash` folds in the callback events too (dom.rs:1579),
        // so the Updated handler has to be present on BOTH sides — otherwise the
        // hashes differ for the callback alone and we'd be testing nothing.
        let stable = with_cb(
            NodeData::create_text_do_not_use_without_block_level_wrapper("v1").with_key(1u32),
            ComponentEventFilter::Updated,
        );
        let old = vec![stable.clone()];
        let new = vec![stable];

        let r = diff_flat(&old, &new);
        assert_eq!(r.node_moves.len(), 1);
        assert_eq!(
            count_events(&r, EventType::Update),
            0,
            "unchanged content must not fire Update",
        );
    }

    #[test]
    fn autotest_reconcile_update_requires_the_callback() {
        // Content changed under a stable key, but no Updated callback -> silent.
        let old =
            vec![NodeData::create_text_do_not_use_without_block_level_wrapper("v1").with_key(1u32)];
        let new =
            vec![NodeData::create_text_do_not_use_without_block_level_wrapper("v2").with_key(1u32)];
        let r = diff_flat(&old, &new);
        assert_eq!(r.node_moves.len(), 1);
        assert!(r.events.is_empty());
    }

    #[test]
    fn autotest_reconcile_missing_layout_entries_default_to_zero_rect() {
        // Neither side has layout data: `unwrap_or(LogicalRect::zero())` means
        // the sizes compare equal, so no Resize fires and nothing panics.
        let old = vec![NodeData::create_div()];
        let new = vec![with_cb(
            NodeData::create_div(),
            ComponentEventFilter::NodeResized,
        )];

        let r = diff_flat(&old, &new);
        assert_eq!(r.node_moves.len(), 1);
        assert_eq!(
            count_events(&r, EventType::Resize),
            0,
            "zero-vs-zero bounds must not be treated as a resize",
        );
    }

    #[test]
    fn autotest_reconcile_resize_fires_with_previous_and_current_bounds() {
        let old = vec![NodeData::create_div()];
        let new = vec![with_cb(
            NodeData::create_div(),
            ComponentEventFilter::NodeResized,
        )];

        let r = reconcile_dom(
            &old,
            &new,
            &[],
            &[],
            &layout_of(&[(0, rect(100.0, 50.0))]),
            &layout_of(&[(0, rect(100.0, 80.0))]),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );

        assert_eq!(count_events(&r, EventType::Resize), 1);
        let EventData::Lifecycle(data) = &r.events[0].data else {
            panic!("resize event must carry EventData::Lifecycle");
        };
        assert_eq!(data.reason, LifecycleReason::Resize);
        assert_eq!(data.previous_bounds, Some(rect(100.0, 50.0)));
        assert_eq!(data.current_bounds, rect(100.0, 80.0));
    }

    #[test]
    fn autotest_reconcile_resize_ignores_pure_translation() {
        // Only `size` is compared — moving a node must not fire Resize.
        let old = vec![NodeData::create_div()];
        let new = vec![with_cb(
            NodeData::create_div(),
            ComponentEventFilter::NodeResized,
        )];

        let moved = LogicalRect::new(
            LogicalPosition::new(999.0, 999.0),
            LogicalSize::new(10.0, 10.0),
        );
        let r = reconcile_dom(
            &old,
            &new,
            &[],
            &[],
            &layout_of(&[(0, rect(10.0, 10.0))]),
            &layout_of(&[(0, moved)]),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        assert_eq!(count_events(&r, EventType::Resize), 0);
    }

    #[test]
    fn autotest_reconcile_nan_bounds_do_not_fire_a_resize_every_frame() {
        // NUMERIC EDGE — the sharpest one in this file.
        //
        // The Resize check is `old_rect.size != new_rect.size`. With a DERIVED
        // f32 `PartialEq` this would be catastrophic: `NaN != NaN` is true, so a
        // node whose layout solved to NaN would be reported as "resized" on
        // EVERY frame forever, firing an endless Resize-callback storm on a
        // completely static layout.
        //
        // `LogicalSize` dodges that with a hand-written `PartialEq` that runs
        // both operands through `geom::quantize()`, which maps every NaN to the
        // single sentinel `i64::MIN` (geom.rs:218) — so all NaNs compare EQUAL.
        // This test pins that: revert `LogicalSize` to `#[derive(PartialEq)]`
        // and it goes red.
        let old = vec![NodeData::create_div()];
        let new = vec![with_cb(
            NodeData::create_div(),
            ComponentEventFilter::NodeResized,
        )];

        let nan = rect(f32::NAN, f32::NAN);
        let r = reconcile_dom(
            &old,
            &new,
            &[],
            &[],
            &layout_of(&[(0, nan)]),
            &layout_of(&[(0, nan)]),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        assert_eq!(r.node_moves.len(), 1);
        assert_eq!(
            count_events(&r, EventType::Resize),
            0,
            "an unchanged NaN size must not be reported as a resize",
        );

        // Infinities are likewise stable against themselves (they saturate to
        // i64::MAX / i64::MIN under quantize()).
        let inf = rect(f32::INFINITY, f32::NEG_INFINITY);
        let r = reconcile_dom(
            &old,
            &new,
            &[],
            &[],
            &layout_of(&[(0, inf)]),
            &layout_of(&[(0, inf)]),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        assert_eq!(
            count_events(&r, EventType::Resize),
            0,
            "infinite-but-equal bounds must not be treated as a resize",
        );

        // But a NaN -> real transition IS a genuine resize, and must still fire.
        let r = reconcile_dom(
            &old,
            &new,
            &[],
            &[],
            &layout_of(&[(0, nan)]),
            &layout_of(&[(0, rect(10.0, 20.0))]),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        assert_eq!(
            count_events(&r, EventType::Resize),
            1,
            "NaN -> a real size is a real resize",
        );
    }

    #[test]
    fn autotest_reconcile_extreme_bounds_do_not_panic() {
        // f32 MIN/MAX/subnormal bounds must flow through the Resize comparison
        // without arithmetic surprises (the code only compares, never subtracts).
        let old = vec![NodeData::create_div()];
        let new = vec![with_cb(
            NodeData::create_div(),
            ComponentEventFilter::NodeResized,
        )];

        for (a, b) in [
            (rect(f32::MIN, f32::MAX), rect(f32::MAX, f32::MIN)),
            (rect(f32::MIN_POSITIVE, 0.0), rect(0.0, f32::MIN_POSITIVE)),
            (rect(-0.0, 0.0), rect(0.0, -0.0)), // IEEE: -0.0 == 0.0
        ] {
            let r = reconcile_dom(
                &old,
                &new,
                &[],
                &[],
                &layout_of(&[(0, a)]),
                &layout_of(&[(0, b)]),
                DomId::ROOT_ID,
                Instant::now(),
                NodeIdentityConfig::default(),
            );
            assert_eq!(r.node_moves.len(), 1);
        }
    }

    #[test]
    fn autotest_reconcile_keyless_tiers_respect_the_parent_key_gate() {
        // Regression guard for the AUDIT note at diff.rs:601. Two structurally
        // identical leaves live under DIFFERENT parents. The content-hash and
        // structural-hash tiers must not match them across parents, or focus /
        // scroll / dataset state migrates into an unrelated subtree.
        //
        // The ids make the parents two different nodes where the CSS id is a
        // key, which these rules say.
        //
        // old:  0 root ── 1 (#left)  ── 2 "leaf"
        // new:  0 root ── 1 (#right) ── 2 "leaf"
        let old_nd = vec![
            NodeData::create_div(),
            id_node("left"),
            NodeData::create_text_do_not_use_without_block_level_wrapper("leaf"),
        ];
        let old_hier = vec![
            hitem(None, None, None, Some(1)),
            hitem(Some(0), None, None, Some(2)),
            hitem(Some(1), None, None, None),
        ];

        let new_nd = vec![
            NodeData::create_div(),
            id_node("right"),
            NodeData::create_text_do_not_use_without_block_level_wrapper("leaf"),
        ];
        let new_hier = old_hier.clone();

        let r = reconcile_dom(
            &old_nd,
            &new_nd,
            &old_hier,
            &new_hier,
            &no_layout(),
            &no_layout(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig {
                id_is_key: true,
                ..NodeIdentityConfig::default()
            },
        );

        // The leaf (index 2) must NOT be matched: its parent's reconciliation
        // key differs (#left vs #right), so both keyless tiers are gated off.
        let leaf_matched = r
            .node_moves
            .iter()
            .any(|m| m.new_node_id.index() == 2 && m.old_node_id.index() == 2);
        assert!(
            !leaf_matched,
            "a leaf must not migrate across parents; moves = {:?}",
            r.node_moves,
        );
    }

    #[test]
    fn a_leaf_does_not_follow_its_subtree_into_a_container_with_another_id() {
        // LAYOUT7 item 7 (AzMail's Add Account wizard, MAIL6): page 1's field
        // `#acct-name > p > "x"` is replaced by page 2's `#acct-imap-host > p
        // > "x"` at the same place. The exact-subtree tier (A2) matched the
        // text "x" across: it checked only the IMMEDIATE parent's identity
        // (the anonymous `p`, none on both sides), so the text overlay of the
        // name field - what the user typed - moved into the host field.
        //
        // The ids tell the two fields apart where the CSS id is a key, which
        // these rules say; under React's rules an app gives them keys, and
        // the keys draw the same line (the end of this test).
        //
        // old:  0 root ── 1 (#acct-name)      ── 2 p ── 3 "x"
        // new:  0 root ── 1 (#acct-imap-host) ── 2 p ── 3 "x"
        let ids_are_keys = NodeIdentityConfig {
            id_is_key: true,
            ..NodeIdentityConfig::default()
        };
        let hier = vec![
            hitem(None, None, None, Some(1)),
            hitem(Some(0), None, None, Some(2)),
            hitem(Some(1), None, None, Some(3)),
            hitem(Some(2), None, None, None),
        ];
        let field = |id: &str| {
            vec![
                NodeData::create_div(),
                id_node(id),
                NodeData::create_node(crate::dom::NodeType::P),
                NodeData::create_text_do_not_use_without_block_level_wrapper("x"),
            ]
        };
        let r = reconcile_dom(
            &field("acct-name"),
            &field("acct-imap-host"),
            &hier,
            &hier,
            &no_layout(),
            &no_layout(),
            DomId::ROOT_ID,
            Instant::now(),
            ids_are_keys,
        );
        for node in [2, 3] {
            assert!(
                !r.node_moves
                    .iter()
                    .any(|m| m.new_node_id.index() == node && m.old_node_id.index() == node),
                "node {node} lives in a container the author named differently: it is a new \
                 element; moves = {:?}",
                r.node_moves,
            );
        }

        // The same field rendered again is the same element, all the way down.
        let same = reconcile_dom(
            &field("acct-name"),
            &field("acct-name"),
            &hier,
            &hier,
            &no_layout(),
            &no_layout(),
            DomId::ROOT_ID,
            Instant::now(),
            ids_are_keys,
        );
        assert!(
            same.node_moves
                .iter()
                .any(|m| m.new_node_id.index() == 3 && m.old_node_id.index() == 3),
            "moves = {:?}",
            same.node_moves,
        );

        let keyed = |key: &str| {
            vec![
                NodeData::create_div(),
                NodeData::create_div().with_key(key),
                NodeData::create_node(crate::dom::NodeType::P),
                NodeData::create_text_do_not_use_without_block_level_wrapper("x"),
            ]
        };
        let r = reconcile_dom(
            &keyed("acct-name"),
            &keyed("acct-imap-host"),
            &hier,
            &hier,
            &no_layout(),
            &no_layout(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        for node in [2, 3] {
            assert!(
                !r.node_moves
                    .iter()
                    .any(|m| m.new_node_id.index() == node && m.old_node_id.index() == node),
                "node {node} lives in a container with another key: it is a new element; \
                 moves = {:?}",
                r.node_moves,
            );
        }
    }

    // ========================================================================
    // create_migration_map
    // ========================================================================

    #[test]
    fn autotest_migration_map_empty_and_large() {
        assert!(create_migration_map(&[]).is_empty());

        let moves: Vec<NodeMove> = (0..1000)
            .map(|i| NodeMove {
                old_node_id: NodeId::new(i),
                new_node_id: NodeId::new(i * 2),
            })
            .collect();
        let map = create_migration_map(&moves);
        assert_eq!(map.len(), 1000);
        assert_eq!(map.get(&NodeId::new(999)), Some(&NodeId::new(1998)));
    }

    #[test]
    fn autotest_migration_map_duplicate_old_id_keeps_the_last_write() {
        // The map is a BTreeMap, so a repeated old id overwrites. Pin it: a
        // silent "first wins" flip would strand focus on a stale node.
        let moves = vec![
            NodeMove {
                old_node_id: NodeId::new(0),
                new_node_id: NodeId::new(5),
            },
            NodeMove {
                old_node_id: NodeId::new(0),
                new_node_id: NodeId::new(9),
            },
        ];
        let map = create_migration_map(&moves);
        assert_eq!(map.len(), 1);
        assert_eq!(map.get(&NodeId::new(0)), Some(&NodeId::new(9)));
    }

    #[test]
    fn autotest_migration_map_round_trips_a_real_diff() {
        let old: Vec<NodeData> = (0..8).map(|_| NodeData::create_div()).collect();
        let new: Vec<NodeData> = (0..8).map(|_| NodeData::create_div()).collect();
        let r = diff_flat(&old, &new);

        let map = create_migration_map(&r.node_moves);
        assert_eq!(map.len(), r.node_moves.len());
        for m in &r.node_moves {
            assert_eq!(map.get(&m.old_node_id), Some(&m.new_node_id));
        }
    }

    // ========================================================================
    // transfer_states
    // ========================================================================

    #[allow(dead_code)]
    struct TestState(u32);

    // Keeps the PERSISTENT (old) allocation, discarding the fresh one — the
    // real-world case (MapWidget's tile cache is written by background threads).
    extern "C" fn merge_keep_old(_new_data: RefAny, old_data: RefAny) -> RefAny {
        old_data
    }

    /// The framework must NOTICE an image node re-initialising every frame,
    /// with no cooperation from user code.
    ///
    /// The case this exists for: a video node built without a dataset. Each
    /// rebuild hands back a placeholder, the live frame is discarded, and the
    /// node flickers. Nothing in either DOM shows it — the old build has a
    /// frame, the new one has a placeholder — so only the reconciler, which
    /// sees the pair, can detect it.
    #[test]
    fn autotest_the_reconciler_counts_an_image_node_that_reinitialises() {
        use crate::resources::{ImageRef, RawImage, RawImageData, RawImageFormat};

        let real = || {
            ImageRef::new_rawimage(RawImage {
                pixels: RawImageData::U8(vec![9, 9, 9, 9].into()),
                width: 1,
                height: 1,
                premultiplied_alpha: false,
                data_format: RawImageFormat::RGBA8,
                tag: b"frame".to_vec().into(),
            })
            .expect("raw image")
        };
        let placeholder = || ImageRef::null_image(1, 1, RawImageFormat::BGRA8, b"ph".to_vec());

        // The detector is this test's own, so no other test (nor another window) can move its
        // counts: the node index it asks about is any node.
        const NODE: usize = 4242;
        let mut churn = ImageChurn::default();
        assert_eq!(churn.count(NODE), 0, "a detector nothing was told is at nothing");

        for _ in 0..4 {
            let mut old = vec![NodeData::create_div(); NODE + 1];
            old[NODE] = NodeData::create_image(real());
            let mut new = vec![NodeData::create_div(); NODE + 1];
            new[NODE] = NodeData::create_image(placeholder());
            // NO dataset and NO merge callback — exactly the "forgot the
            // dataset on the video node" mistake.
            transfer_states_tracking(
                &mut old,
                &mut new,
                &[NodeMove {
                    old_node_id: NodeId::new(NODE),
                    new_node_id: NodeId::new(NODE),
                }],
                &mut churn,
            );
        }

        assert!(
            churn.count(NODE) > 0,
            "the reconciler did not notice an image node reverting to a placeholder while the \
             previous build held a real frame — the flicker this lint exists to name would go \
             unreported"
        );
        assert_eq!(
            ImageChurn::default().count(NODE),
            0,
            "the detector of another DOM was not told"
        );
    }

    #[test]
    fn autotest_transfer_states_out_of_range_moves_are_skipped() {
        // The bounds guard must swallow a corrupt NodeMove instead of indexing
        // out of bounds.
        let mut old = vec![NodeData::create_div()];
        let mut new = vec![NodeData::create_div()];

        let moves = vec![
            NodeMove {
                old_node_id: NodeId::new(5), // out of range
                new_node_id: NodeId::new(0),
            },
            NodeMove {
                old_node_id: NodeId::new(0),
                new_node_id: NodeId::new(7), // out of range
            },
            NodeMove {
                old_node_id: NodeId::new(usize::MAX),
                new_node_id: NodeId::new(usize::MAX),
            },
        ];

        transfer_states(&mut old, &mut new, &moves); // must not panic
        assert!(new[0].get_dataset().is_none());
    }

    /// A live capture frame must survive a DOM rebuild.
    ///
    /// Capture widgets rebuild their node with `ImageRef::null_image(...)`
    /// every time — the fresh widget struct holds no frame; frames arrive later
    /// by writeback. Without carrying the previous image across the merge, every
    /// rebuild reverted the node to the placeholder until the next frame landed
    /// ~16-33ms later. That is the flash seen when resizing a window while
    /// screensharing, which looks exactly like the capture re-initialising.
    #[test]
    fn autotest_a_live_image_survives_a_rebuild_that_merges_state() {
        use crate::resources::{image_ref_get_hash, ImageRef};

        // A DELIVERED frame is a raw image — capture_common::present_frame builds
        // it with `ImageRef::new_rawimage`. The placeholder the widget rebuilds
        // its node with is a `null_image`. That difference is exactly what the
        // carry-forward keys on, so the fixture must use both constructors; an
        // earlier version of this test used null_image for BOTH and failed,
        // correctly, because there was then nothing to distinguish.
        let real = ImageRef::new_rawimage(crate::resources::RawImage {
            pixels: crate::resources::RawImageData::U8(vec![1, 2, 3, 4].into()),
            width: 1,
            height: 1,
            premultiplied_alpha: false,
            data_format: crate::resources::RawImageFormat::RGBA8,
            tag: b"frame".to_vec().into(),
        })
        .expect("raw image");
        let mut old = vec![NodeData::create_image(real.clone())];
        old[0].set_dataset(OptionRefAny::Some(RefAny::new(TestState(1))));

        let mut new = vec![NodeData::create_image(ImageRef::null_image(
            1,
            1,
            crate::resources::RawImageFormat::BGRA8,
            b"placeholder".to_vec(),
        ))];
        new[0].set_dataset(OptionRefAny::Some(RefAny::new(TestState(2))));
        new[0].set_merge_callback(crate::dom::DatasetMergeCallback::from_ptr(merge_keep_old));

        transfer_states(
            &mut old,
            &mut new,
            &[NodeMove {
                old_node_id: NodeId::new(0),
                new_node_id: NodeId::new(0),
            }],
        );

        // Both are null images here (null_image is how the widget builds BOTH
        // its placeholder and, in this harness, its frame), so assert on the
        // payload that distinguishes them rather than on the flag.
        let carried = new[0].get_image_ref_cloned().expect("still an image node");
        assert_eq!(
            image_ref_get_hash(&carried),
            image_ref_get_hash(&real),
            "the rebuilt node did not inherit the previous frame — it will show the placeholder \
             until the next writeback, which is the flicker"
        );
    }

    /// The pre-cascade skip path: fresh callbacks were installed on the
    /// retained node, then the fresh dataset arrives. With a merge callback
    /// the retained state wins (the widget's rule), and the fresh callbacks
    /// must end up on the SAME allocation as the node's dataset — the
    /// fragmentation this guards against is a callback mutating one
    /// allocation while the next merge reads another.
    #[test]
    fn autotest_merge_fresh_dataset_unifies_fresh_callbacks_with_the_retained_state() {
        use crate::{
            callbacks::{CoreCallback, CoreCallbackData},
            dom::{EventFilter, HoverEventFilter},
        };

        // Never invoked here; `CoreCallback::cb` is a type-erased fn address.
        fn noop_cb() {}

        let mut nodes = vec![NodeData::create_div()];
        let retained = RefAny::new(TestState(7));
        let retained_ptr = retained.sharing_info.ptr as usize;
        nodes[0].set_dataset(OptionRefAny::Some(retained));
        nodes[0].set_merge_callback(merge_keep_old as DatasetMergeCallbackType);

        // The fresh build: a new dataset, and callbacks cloned from it — which
        // the skip path installs on the retained node before merging.
        let fresh = RefAny::new(TestState(0));
        let fresh_ptr = fresh.sharing_info.ptr as usize;
        nodes[0].callbacks = vec![CoreCallbackData {
            event: EventFilter::Hover(HoverEventFilter::MouseDown),
            callback: CoreCallback {
                cb: noop_cb as usize,
                ctx: OptionRefAny::None,
            },
            refany: fresh.clone(),
        }]
        .into();
        assert_ne!(retained_ptr, fresh_ptr);

        merge_fresh_dataset(&mut nodes, 0, fresh);

        let ds_ptr = nodes[0].get_dataset().unwrap().sharing_info.ptr as usize;
        assert_eq!(
            ds_ptr, retained_ptr,
            "merge_keep_old keeps the retained allocation"
        );
        let cb_ptr = nodes[0].callbacks.as_ref()[0].refany.sharing_info.ptr as usize;
        assert_eq!(
            cb_ptr, ds_ptr,
            "the fresh callback must be re-pointed at the merged dataset, or the widget mutates \
             one allocation and the next merge reads another"
        );

        // Without a merge callback the fresh dataset wins (same as transfer_states'
        // skip), and the callbacks already point at it.
        let mut plain = vec![NodeData::create_div()];
        plain[0].set_dataset(OptionRefAny::Some(RefAny::new(TestState(1))));
        let fresh2 = RefAny::new(TestState(2));
        let fresh2_ptr = fresh2.sharing_info.ptr as usize;
        merge_fresh_dataset(&mut plain, 0, fresh2);
        assert_eq!(
            plain[0].get_dataset().unwrap().sharing_info.ptr as usize,
            fresh2_ptr
        );

        // An index past the arena is a no-op, not a panic.
        merge_fresh_dataset(&mut plain, 99, RefAny::new(TestState(3)));
    }

    /// One widget, two nodes: the wrapper merges (keeps the retained state),
    /// the panel inside it carries a clone of the same dataset and no merge
    /// callback. Merged node by node the panel ended on the fresh allocation
    /// (an orphan), because the wrapper's re-point ran before the panel held
    /// it. Merged as a batch, both end on the retained state.
    #[test]
    fn autotest_merge_fresh_datasets_unifies_a_widget_spread_over_two_nodes() {
        let mut nodes = vec![NodeData::create_div(), NodeData::create_div()];
        let retained = RefAny::new(TestState(7));
        let retained_ptr = retained.sharing_info.ptr as usize;
        nodes[0].set_dataset(OptionRefAny::Some(retained.clone()));
        nodes[0].set_merge_callback(merge_keep_old as DatasetMergeCallbackType);
        nodes[1].set_dataset(OptionRefAny::Some(retained));

        let fresh = RefAny::new(TestState(0));
        merge_fresh_datasets(&mut nodes, vec![(0, fresh.clone()), (1, fresh)]);

        for (i, nd) in nodes.iter().enumerate() {
            assert_eq!(
                nd.get_dataset().unwrap().sharing_info.ptr as usize,
                retained_ptr,
                "node {i} must end on the retained (merged) allocation"
            );
        }
    }

    #[test]
    fn autotest_transfer_states_without_merge_callback_leaves_datasets_intact() {
        let mut old = vec![NodeData::create_div()];
        old[0].set_dataset(OptionRefAny::Some(RefAny::new(TestState(1))));

        let mut new = vec![NodeData::create_div()];
        new[0].set_dataset(OptionRefAny::Some(RefAny::new(TestState(2))));

        let old_ptr = old[0].get_dataset().unwrap().sharing_info.ptr as usize;
        let new_ptr = new[0].get_dataset().unwrap().sharing_info.ptr as usize;

        transfer_states(
            &mut old,
            &mut new,
            &[NodeMove {
                old_node_id: NodeId::new(0),
                new_node_id: NodeId::new(0),
            }],
        );

        // No merge callback -> early `continue`, both datasets stay where they were.
        assert_eq!(
            old[0].get_dataset().unwrap().sharing_info.ptr as usize,
            old_ptr,
        );
        assert_eq!(
            new[0].get_dataset().unwrap().sharing_info.ptr as usize,
            new_ptr,
        );
    }

    #[test]
    fn autotest_transfer_states_with_one_missing_dataset_restores_both_sides() {
        // Merge callback present, but the OLD node has no dataset -> the
        // `(new_ds, old_ds)` arm must put the taken dataset back.
        let mut old = vec![NodeData::create_div()];
        let mut new = vec![NodeData::create_div()];
        new[0].set_merge_callback(merge_keep_old as DatasetMergeCallbackType);
        new[0].set_dataset(OptionRefAny::Some(RefAny::new(TestState(2))));

        let new_ptr = new[0].get_dataset().unwrap().sharing_info.ptr as usize;

        transfer_states(
            &mut old,
            &mut new,
            &[NodeMove {
                old_node_id: NodeId::new(0),
                new_node_id: NodeId::new(0),
            }],
        );

        assert!(old[0].get_dataset().is_none());
        assert_eq!(
            new[0].get_dataset().unwrap().sharing_info.ptr as usize,
            new_ptr,
            "the fresh dataset must be restored, not dropped",
        );
    }

    #[test]
    fn autotest_transfer_states_repoints_orphaned_callback_refanys() {
        // The unification rule (diff.rs:909): a widget builds its dataset AND
        // its callback refanys from clones of ONE RefAny. When the merge keeps
        // the OLD allocation, every clone of the FRESH one is orphaned and must
        // be re-pointed at the merged result — otherwise the widget fragments
        // across two caches (the MapWidget grey-tile bug).
        let fresh = RefAny::new(TestState(1));
        let fresh_ptr = fresh.sharing_info.ptr as usize;

        let mut new0 = NodeData::create_div();
        new0.set_merge_callback(merge_keep_old as DatasetMergeCallbackType);
        new0.set_dataset(OptionRefAny::Some(fresh.clone()));
        // A callback on the SAME node, holding a clone of the fresh allocation.
        new0.add_callback(
            EventFilter::Component(ComponentEventFilter::Selected),
            fresh.clone(),
            noop_callback(),
        );

        // A *sibling* node whose callback also clones the fresh allocation —
        // the generalised sweep must reach it too, not just the merge node.
        let mut new1 = NodeData::create_div();
        new1.add_callback(
            EventFilter::Component(ComponentEventFilter::Selected),
            fresh.clone(),
            noop_callback(),
        );

        let persistent = RefAny::new(TestState(2));
        let persistent_ptr = persistent.sharing_info.ptr as usize;
        assert_ne!(
            fresh_ptr, persistent_ptr,
            "test setup: allocations must differ"
        );

        let mut old = vec![NodeData::create_div()];
        old[0].set_dataset(OptionRefAny::Some(persistent));

        let mut new = vec![new0, new1];

        transfer_states(
            &mut old,
            &mut new,
            &[NodeMove {
                old_node_id: NodeId::new(0),
                new_node_id: NodeId::new(0),
            }],
        );

        // The merged dataset is the PERSISTENT allocation.
        assert_eq!(
            new[0].get_dataset().unwrap().sharing_info.ptr as usize,
            persistent_ptr,
            "the merge must keep the persistent allocation",
        );
        // The old node's dataset was moved into the merge result.
        assert!(old[0].get_dataset().is_none());

        // Both orphaned callback refanys — on the merge node AND on the sibling
        // — must now point at the merged allocation.
        for (i, nd) in new.iter().enumerate() {
            for cb in nd.callbacks.as_ref() {
                assert_eq!(
                    cb.refany.sharing_info.ptr as usize, persistent_ptr,
                    "node {i}: an orphaned callback refany was not re-pointed",
                );
            }
        }
    }

    // ========================================================================
    // ChangeAccumulator
    // ========================================================================

    #[test]
    fn autotest_accumulator_new_is_empty_and_inert() {
        let a = ChangeAccumulator::new();
        assert!(a.is_empty());
        assert!(!a.needs_layout());
        assert!(!a.needs_paint_only());
        assert!(a.is_visually_unchanged());
        assert_eq!(a.max_scope, RelayoutScope::None);
        // `new()` and `default()` must agree.
        let d = ChangeAccumulator::default();
        assert_eq!(a.is_empty(), d.is_empty());
        assert_eq!(a.max_scope, d.max_scope);
    }

    #[test]
    fn autotest_accumulator_mount_forces_layout_unmount_does_not() {
        let mut a = ChangeAccumulator::new();
        a.add_mount(NodeId::new(0));
        assert!(!a.is_empty());
        assert!(a.needs_layout(), "a mounted node always needs layout");
        assert!(!a.needs_paint_only());
        assert!(!a.is_visually_unchanged());

        // An unmount alone is NOT layout work here (the node is gone); it only
        // breaks `is_visually_unchanged`. Pin the asymmetry.
        let mut a = ChangeAccumulator::new();
        a.add_unmount(NodeId::new(0));
        assert!(!a.is_empty());
        assert!(!a.needs_layout());
        assert!(!a.is_visually_unchanged());
    }

    #[test]
    fn autotest_accumulator_css_change_routes_paint_vs_layout_by_scope() {
        // scope == None -> paint bucket.
        let mut a = ChangeAccumulator::new();
        a.add_css_change(
            NodeId::new(0),
            CssPropertyType::TextColor,
            RelayoutScope::None,
        );
        assert!(!a.needs_layout());
        assert!(a.needs_paint_only());
        assert!(!a.is_visually_unchanged());
        assert_eq!(a.max_scope, RelayoutScope::None);
        assert!(a.per_node[&NodeId::new(0)]
            .change_set
            .contains(NodeChangeSet::INLINE_STYLE_PAINT));

        // scope > None -> layout bucket.
        let mut a = ChangeAccumulator::new();
        a.add_css_change(
            NodeId::new(0),
            CssPropertyType::Width,
            RelayoutScope::SizingOnly,
        );
        assert!(a.needs_layout());
        assert!(!a.needs_paint_only(), "layout work subsumes paint-only");
        assert_eq!(a.max_scope, RelayoutScope::SizingOnly);
        assert!(a.per_node[&NodeId::new(0)]
            .change_set
            .contains(NodeChangeSet::INLINE_STYLE_LAYOUT));
    }

    #[test]
    fn autotest_accumulator_max_scope_is_monotone() {
        // Once escalated, the scope must never be lowered by a later, weaker
        // change — otherwise a Full relayout gets silently downgraded.
        let mut a = ChangeAccumulator::new();
        a.add_css_change(
            NodeId::new(0),
            CssPropertyType::Display,
            RelayoutScope::Full,
        );
        assert_eq!(a.max_scope, RelayoutScope::Full);

        a.add_css_change(
            NodeId::new(0),
            CssPropertyType::TextColor,
            RelayoutScope::None,
        );
        assert_eq!(
            a.max_scope,
            RelayoutScope::Full,
            "max_scope must not regress"
        );
        assert_eq!(
            a.per_node[&NodeId::new(0)].relayout_scope,
            RelayoutScope::Full,
            "per-node scope must not regress either",
        );

        a.add_css_change(
            NodeId::new(1),
            CssPropertyType::Width,
            RelayoutScope::SizingOnly,
        );
        assert_eq!(a.max_scope, RelayoutScope::Full);
        assert_eq!(
            a.per_node[&NodeId::new(1)].relayout_scope,
            RelayoutScope::SizingOnly,
            "a different node keeps its own, lower scope",
        );
    }

    #[test]
    fn autotest_accumulator_text_change_is_ifc_scoped_and_unicode_safe() {
        for s in UNICODE_SAMPLES {
            let mut a = ChangeAccumulator::new();
            a.add_text_change(NodeId::new(0), String::new(), (*s).to_string());

            let report = &a.per_node[&NodeId::new(0)];
            assert!(report.change_set.contains(NodeChangeSet::TEXT_CONTENT));
            assert_eq!(report.relayout_scope, RelayoutScope::IfcOnly);
            assert_eq!(
                report.text_change,
                Some(TextChange {
                    old_text: String::new(),
                    new_text: (*s).to_string(),
                }),
            );
            assert!(a.needs_layout());
            assert_eq!(a.max_scope, RelayoutScope::IfcOnly);
        }
    }

    #[test]
    fn autotest_accumulator_add_dom_change_accumulates_and_never_clears_text() {
        let node = NodeId::new(0);
        let mut a = ChangeAccumulator::new();

        a.add_dom_change(
            node,
            NodeChangeSet {
                bits: NodeChangeSet::TEXT_CONTENT,
            },
            RelayoutScope::IfcOnly,
            Some(TextChange {
                old_text: "a".to_string(),
                new_text: "b".to_string(),
            }),
            vec![CssPropertyType::Width],
        );

        // A second call with text_change == None must NOT wipe the first one.
        a.add_dom_change(
            node,
            NodeChangeSet {
                bits: NodeChangeSet::STYLED_STATE,
            },
            RelayoutScope::None,
            None,
            vec![CssPropertyType::TextColor],
        );

        let report = &a.per_node[&node];
        assert!(report.change_set.contains(NodeChangeSet::TEXT_CONTENT));
        assert!(
            report.change_set.contains(NodeChangeSet::STYLED_STATE),
            "flags must be OR-accumulated across calls",
        );
        assert_eq!(report.relayout_scope, RelayoutScope::IfcOnly);
        assert!(
            report.text_change.is_some(),
            "a None text_change must not erase a previously recorded one",
        );
        assert_eq!(
            report.changed_css_properties,
            vec![CssPropertyType::Width, CssPropertyType::TextColor],
            "changed properties must be appended, not replaced",
        );
    }

    #[test]
    fn autotest_accumulator_image_change() {
        let mut a = ChangeAccumulator::new();
        a.add_image_change(NodeId::new(0), RelayoutScope::SizingOnly);
        assert!(a.per_node[&NodeId::new(0)]
            .change_set
            .contains(NodeChangeSet::IMAGE_CHANGED));
        assert!(a.needs_layout());
        assert_eq!(a.max_scope, RelayoutScope::SizingOnly);
    }

    #[test]
    fn autotest_accumulator_merge_empty_restyle_result_is_a_no_op() {
        let mut a = ChangeAccumulator::new();
        a.merge_restyle_result(&RestyleResult::default());
        assert!(a.is_empty());
        assert!(a.is_visually_unchanged());
    }

    #[test]
    fn autotest_accumulator_merge_restyle_result_classifies_by_property() {
        let prop = CssProperty::Width(CssPropertyValue::Exact(LayoutWidth::const_px(100)));
        let changed = ChangedCssProperty {
            previous_state: StyledNodeState::default(),
            previous_prop: prop.clone(),
            current_state: StyledNodeState::default(),
            current_prop: prop,
        };

        let mut restyle = RestyleResult::default();
        restyle.changed_nodes.insert(NodeId::new(3), vec![changed]);

        let mut a = ChangeAccumulator::new();
        a.merge_restyle_result(&restyle);

        // `width` -> SizingOnly -> layout bucket.
        assert!(!a.is_empty());
        assert!(a.needs_layout());
        assert_eq!(a.max_scope, RelayoutScope::SizingOnly);
        let report = &a.per_node[&NodeId::new(3)];
        assert!(report
            .change_set
            .contains(NodeChangeSet::INLINE_STYLE_LAYOUT));
        assert_eq!(report.changed_css_properties, vec![CssPropertyType::Width]);
    }

    #[test]
    fn autotest_accumulator_merge_extended_diff_counts_mounts_and_unmounts() {
        // No node_moves at all -> every new node mounted, every old node unmounted.
        let old_nd = vec![NodeData::create_div(), NodeData::create_div()];
        let new_nd = vec![
            NodeData::create_div(),
            NodeData::create_div(),
            NodeData::create_div(),
        ];

        let mut a = ChangeAccumulator::new();
        a.merge_extended_diff(&ExtendedDiffResult::default(), &old_nd, &new_nd);

        assert_eq!(a.mounted_nodes.len(), 3);
        assert_eq!(a.unmounted_nodes.len(), 2);
        assert!(!a.is_empty());
        assert!(a.needs_layout(), "mounted nodes always need layout");
        assert!(!a.is_visually_unchanged());
    }

    #[test]
    fn autotest_accumulator_merge_extended_diff_on_empty_doms_is_empty() {
        let mut a = ChangeAccumulator::new();
        a.merge_extended_diff(&ExtendedDiffResult::default(), &[], &[]);
        assert!(a.is_empty());
    }

    #[test]
    fn autotest_accumulator_merge_extended_diff_skips_empty_change_sets() {
        // A matched node with NO changes must not create a per_node entry.
        let old_nd = vec![NodeData::create_div()];
        let new_nd = vec![NodeData::create_div()];

        let extended = ExtendedDiffResult {
            diff: DiffResult {
                events: Vec::new(),
                node_moves: vec![NodeMove {
                    old_node_id: NodeId::new(0),
                    new_node_id: NodeId::new(0),
                }],
            },
            node_changes: vec![(NodeId::new(0), NodeId::new(0), NodeChangeSet::empty())],
        };

        let mut a = ChangeAccumulator::new();
        a.merge_extended_diff(&extended, &old_nd, &new_nd);

        assert!(a.per_node.is_empty(), "an empty change set must be skipped");
        assert!(a.mounted_nodes.is_empty());
        assert!(a.unmounted_nodes.is_empty());
        assert!(a.is_empty());
    }

    #[test]
    fn autotest_accumulator_merge_extended_diff_extracts_text_change() {
        let old_nd = vec![NodeData::create_text_do_not_use_without_block_level_wrapper("héllo")];
        let new_nd =
            vec![NodeData::create_text_do_not_use_without_block_level_wrapper("héllo wörld")];

        let extended = ExtendedDiffResult {
            diff: DiffResult {
                events: Vec::new(),
                node_moves: vec![NodeMove {
                    old_node_id: NodeId::new(0),
                    new_node_id: NodeId::new(0),
                }],
            },
            node_changes: vec![(
                NodeId::new(0),
                NodeId::new(0),
                NodeChangeSet {
                    bits: NodeChangeSet::TEXT_CONTENT,
                },
            )],
        };

        let mut a = ChangeAccumulator::new();
        a.merge_extended_diff(&extended, &old_nd, &new_nd);

        let report = &a.per_node[&NodeId::new(0)];
        assert_eq!(
            report.text_change,
            Some(TextChange {
                old_text: "héllo".to_string(),
                new_text: "héllo wörld".to_string(),
            }),
            "TEXT_CONTENT must carry the old/new text for cursor reconciliation",
        );
        assert_eq!(report.relayout_scope, RelayoutScope::IfcOnly);
    }

    // ========================================================================
    // ChangeAccumulator::classify_change_scope (private)
    // ========================================================================

    #[test]
    fn autotest_classify_scope_maps_each_flag_to_its_documented_scope() {
        let nodes = vec![NodeData::create_div()];
        let id = NodeId::new(0);

        let classify = |bits: u32| {
            ChangeAccumulator::classify_change_scope(NodeChangeSet { bits }, &nodes, id)
        };

        assert_eq!(classify(0), RelayoutScope::None, "empty -> no work");
        assert_eq!(
            classify(NodeChangeSet::NODE_TYPE_CHANGED),
            RelayoutScope::Full
        );
        assert_eq!(
            classify(NodeChangeSet::CHILDREN_CHANGED),
            RelayoutScope::Full
        );
        assert_eq!(
            classify(NodeChangeSet::IDS_AND_CLASSES),
            RelayoutScope::Full
        );
        assert_eq!(
            classify(NodeChangeSet::TEXT_CONTENT),
            RelayoutScope::IfcOnly
        );
        assert_eq!(
            classify(NodeChangeSet::IMAGE_CHANGED),
            RelayoutScope::SizingOnly
        );
        assert_eq!(
            classify(NodeChangeSet::CONTENTEDITABLE),
            RelayoutScope::SizingOnly
        );
        assert_eq!(classify(NodeChangeSet::STYLED_STATE), RelayoutScope::None);
        assert_eq!(
            classify(NodeChangeSet::INLINE_STYLE_PAINT),
            RelayoutScope::None
        );
        // Non-visual flags -> no work.
        assert_eq!(classify(NodeChangeSet::CALLBACKS), RelayoutScope::None);
        assert_eq!(classify(NodeChangeSet::DATASET), RelayoutScope::None);
        assert_eq!(classify(NodeChangeSet::TAB_INDEX), RelayoutScope::None);
    }

    #[test]
    fn autotest_classify_scope_precedence_is_widest_first() {
        let nodes = vec![NodeData::create_div()];
        let id = NodeId::new(0);

        // NODE_TYPE_CHANGED wins over everything below it.
        let bits = NodeChangeSet::NODE_TYPE_CHANGED
            | NodeChangeSet::TEXT_CONTENT
            | NodeChangeSet::IMAGE_CHANGED
            | NodeChangeSet::STYLED_STATE;
        assert_eq!(
            ChangeAccumulator::classify_change_scope(NodeChangeSet { bits }, &nodes, id),
            RelayoutScope::Full,
        );

        // TEXT_CONTENT (IfcOnly) wins over IMAGE_CHANGED (SizingOnly) — pinning
        // the documented order, even though IfcOnly < SizingOnly.
        let bits = NodeChangeSet::TEXT_CONTENT | NodeChangeSet::IMAGE_CHANGED;
        assert_eq!(
            ChangeAccumulator::classify_change_scope(NodeChangeSet { bits }, &nodes, id),
            RelayoutScope::IfcOnly,
        );
    }

    #[test]
    fn autotest_classify_scope_inline_layout_walks_the_nodes_own_css() {
        // With a sizing property on the node, the scope comes from the property.
        let nodes = vec![NodeData::create_div().with_css("width: 100px")];
        assert_eq!(
            ChangeAccumulator::classify_change_scope(
                NodeChangeSet {
                    bits: NodeChangeSet::INLINE_STYLE_LAYOUT,
                },
                &nodes,
                NodeId::new(0),
            ),
            RelayoutScope::SizingOnly,
        );

        // A `display` change is a full relayout.
        let nodes = vec![NodeData::create_div().with_css("display: flex")];
        assert_eq!(
            ChangeAccumulator::classify_change_scope(
                NodeChangeSet {
                    bits: NodeChangeSet::INLINE_STYLE_LAYOUT,
                },
                &nodes,
                NodeId::new(0),
            ),
            RelayoutScope::Full,
        );

        // No inline CSS at all (the property was REMOVED, so the new node has
        // nothing to walk): the conservative SizingOnly fallback must kick in
        // rather than silently reporting "no layout work".
        let nodes = vec![NodeData::create_div()];
        assert_eq!(
            ChangeAccumulator::classify_change_scope(
                NodeChangeSet {
                    bits: NodeChangeSet::INLINE_STYLE_LAYOUT,
                },
                &nodes,
                NodeId::new(0),
            ),
            RelayoutScope::SizingOnly,
            "an INLINE_STYLE_LAYOUT change must never classify as 'no layout'",
        );
    }

    // ========================================================================
    // reconcile_dom_with_changes
    // ========================================================================

    #[test]
    fn autotest_reconcile_with_changes_on_empty_doms() {
        let r = reconcile_dom_with_changes(
            &[],
            &[],
            &[],
            &[],
            None,
            None,
            &no_layout(),
            &no_layout(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        assert!(r.diff.events.is_empty());
        assert!(r.diff.node_moves.is_empty());
        assert!(r.node_changes.is_empty());
    }

    #[test]
    fn autotest_reconcile_with_changes_reports_one_entry_per_move() {
        let old =
            vec![NodeData::create_text_do_not_use_without_block_level_wrapper("v1").with_key(1u32)];
        let new =
            vec![NodeData::create_text_do_not_use_without_block_level_wrapper("v2").with_key(1u32)];

        let r = reconcile_dom_with_changes(
            &old,
            &new,
            &[],
            &[],
            None,
            None,
            &no_layout(),
            &no_layout(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );

        assert_eq!(r.diff.node_moves.len(), 1);
        assert_eq!(
            r.node_changes.len(),
            r.diff.node_moves.len(),
            "there must be exactly one change entry per matched pair",
        );

        let (old_id, new_id, changes) = &r.node_changes[0];
        assert_eq!(*old_id, NodeId::new(0));
        assert_eq!(*new_id, NodeId::new(0));
        assert!(changes.contains(NodeChangeSet::TEXT_CONTENT));
    }

    #[test]
    fn autotest_reconcile_with_changes_tolerates_short_styled_state_slices() {
        // `old_styled_nodes` / `new_styled_nodes` are indexed with `.get()`, so a
        // slice shorter than the DOM must degrade to `None`, not panic.
        let old = vec![NodeData::create_div(), NodeData::create_div()];
        let new = vec![NodeData::create_div(), NodeData::create_div()];
        let short = [StyledNodeState::default()]; // 1 entry for 2 nodes

        let r = reconcile_dom_with_changes(
            &old,
            &new,
            &[],
            &[],
            Some(&short[..]),
            Some(&short[..]),
            &no_layout(),
            &no_layout(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        assert_eq!(r.node_changes.len(), 2);
        // Both sides see the same (present-or-absent) state, so no STYLED_STATE.
        for (_, _, changes) in &r.node_changes {
            assert!(!changes.contains(NodeChangeSet::STYLED_STATE));
        }
    }

    #[test]
    fn autotest_reconcile_with_changes_feeds_the_accumulator() {
        // End-to-end: reconcile -> ExtendedDiffResult -> ChangeAccumulator.
        let old = vec![
            NodeData::create_text_do_not_use_without_block_level_wrapper("before").with_key(1u32),
        ];
        let new = vec![
            NodeData::create_text_do_not_use_without_block_level_wrapper("after").with_key(1u32),
        ];

        let extended = reconcile_dom_with_changes(
            &old,
            &new,
            &[],
            &[],
            None,
            None,
            &no_layout(),
            &no_layout(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );

        let mut acc = ChangeAccumulator::new();
        acc.merge_extended_diff(&extended, &old, &new);

        assert!(!acc.is_empty());
        assert!(acc.needs_layout(), "a text edit needs (IFC) layout");
        assert!(!acc.is_visually_unchanged());
        assert!(acc.mounted_nodes.is_empty());
        assert!(acc.unmounted_nodes.is_empty());

        let report = &acc.per_node[&NodeId::new(0)];
        assert_eq!(report.relayout_scope, RelayoutScope::IfcOnly);
        assert_eq!(
            report.text_change,
            Some(TextChange {
                old_text: "before".to_string(),
                new_text: "after".to_string(),
            }),
        );
    }

    // ========================================================================
    // NodeDataFingerprint
    // ========================================================================

    #[test]
    fn autotest_fingerprint_default_and_self_comparison_are_inert() {
        let d = NodeDataFingerprint::default();
        assert!(d.is_identical(&d));
        assert!(d.diff(&d).is_empty());
        assert!(!d.might_affect_layout(&d));
        assert!(!d.might_affect_visuals(&d));
        assert_eq!(d, NodeDataFingerprint::default());
    }

    #[test]
    fn autotest_fingerprint_is_a_pure_function_of_its_inputs() {
        // Round-trip / determinism: recomputing from equal inputs must give an
        // identical fingerprint (no address or allocation identity leaking in).
        let state = StyledNodeState::default();
        for s in UNICODE_SAMPLES {
            let a = NodeDataFingerprint::compute(
                &NodeData::create_text_do_not_use_without_block_level_wrapper(*s),
                Some(&state),
            );
            let b = NodeDataFingerprint::compute(
                &NodeData::create_text_do_not_use_without_block_level_wrapper(*s),
                Some(&state),
            );
            assert_eq!(a, b, "fingerprint of {s:?} is not deterministic");
            assert!(a.is_identical(&b));
            assert!(a.diff(&b).is_empty());
        }
    }

    #[test]
    fn a_fresh_dataset_allocation_is_not_a_layout_change() {
        // REPORTED (TextArea bleeding into the Slider): every `with_dataset`
        // widget allocates a fresh RefAny per build, RefAny hashes by pointer,
        // and the dataset sat in `attrs_hash` → CONTENTEDITABLE → layout
        // dirty on every RefreshDom. The dataset is state: same type, new
        // allocation, IDENTICAL fingerprint.
        let a = NodeDataFingerprint::compute(
            &NodeData::create_div()
                .with_dataset(crate::refany::OptionRefAny::Some(RefAny::new(42u32))),
            None,
        );
        let b = NodeDataFingerprint::compute(
            &NodeData::create_div()
                .with_dataset(crate::refany::OptionRefAny::Some(RefAny::new(43u32))),
            None,
        );
        assert!(
            a.is_identical(&b),
            "a new allocation of the same dataset type is not a change"
        );
        assert!(a.diff(&b).is_empty());
        assert!(!a.might_affect_layout(&b));

        // A dataset of another TYPE (or none) is a DATASET change — and
        // still not a layout one.
        let c = NodeDataFingerprint::compute(
            &NodeData::create_div().with_dataset(crate::refany::OptionRefAny::Some(RefAny::new(
                String::from("x"),
            ))),
            None,
        );
        let changes = a.diff(&c);
        assert!(changes.contains(NodeChangeSet::DATASET));
        assert!(
            !changes.needs_layout(),
            "a dataset change must never relayout: {changes:?}"
        );
        assert!(!a.might_affect_layout(&c));
        let d = NodeDataFingerprint::compute(&NodeData::create_div(), None);
        assert!(a.diff(&d).contains(NodeChangeSet::DATASET));
        assert!(!a.diff(&d).needs_layout());
    }

    #[test]
    fn a_moved_tab_stop_is_not_a_layout_change() {
        // REPORTED (RadioGroup indicators turned into tall pills, "sometimes"):
        // a roving-tabindex group rewrites its rows' tab indices on every
        // selection change - `set_tab_index` on the live DOM, and a rebuilt
        // DOM with the new stop. The tab index shares `NodeData::flags` with
        // contenteditable, the whole of `flags` sat in `attrs_hash`, and an
        // `attrs_hash` change is CONTENTEDITABLE: every row whose stop moved
        // went LAYOUT-dirty and was rebuilt as a fresh relayout root. Which
        // key Tab lands on changes neither layout nor paint.
        for (from, to) in [
            (TabIndex::Auto, TabIndex::NoKeyboardFocus),
            (TabIndex::NoKeyboardFocus, TabIndex::Auto),
            (TabIndex::Auto, TabIndex::OverrideInParent(3)),
        ] {
            let a = NodeDataFingerprint::compute(&NodeData::create_div().with_tab_index(from), None);
            let b = NodeDataFingerprint::compute(&NodeData::create_div().with_tab_index(to), None);
            assert!(
                !a.might_affect_layout(&b),
                "{from:?} -> {to:?}: a tab stop is not layout"
            );
            assert!(
                !a.diff(&b).needs_layout(),
                "{from:?} -> {to:?}: a tab stop must never relayout: {:?}",
                a.diff(&b)
            );
            assert!(!a.diff(&b).needs_paint(), "{from:?} -> {to:?}: nor repaint");
        }
        // Gaining a tab stop is no layout change either.
        let plain = NodeDataFingerprint::compute(&NodeData::create_div(), None);
        let tabbed = NodeDataFingerprint::compute(
            &NodeData::create_div().with_tab_index(TabIndex::Auto),
            None,
        );
        assert!(!plain.diff(&tabbed).needs_layout());
        // contenteditable still is.
        let editable = NodeDataFingerprint::compute(
            &NodeData::create_div()
                .with_tab_index(TabIndex::Auto)
                .with_contenteditable(true),
            None,
        );
        assert!(tabbed.diff(&editable).needs_layout());
    }

    #[test]
    fn autotest_fingerprint_diff_is_symmetric() {
        let a = NodeDataFingerprint::compute(
            &NodeData::create_text_do_not_use_without_block_level_wrapper("a"),
            None,
        );
        let b = NodeDataFingerprint::compute(&class_node("x").with_css("width: 1px"), None);

        assert_eq!(a.diff(&b), b.diff(&a), "diff must be symmetric");
        assert_eq!(
            a.might_affect_layout(&b),
            b.might_affect_layout(&a),
            "might_affect_layout must be symmetric",
        );
        assert_eq!(a.might_affect_visuals(&b), b.might_affect_visuals(&a));
    }

    #[test]
    fn autotest_fingerprint_text_change_is_layout_and_visual() {
        let a = NodeDataFingerprint::compute(
            &NodeData::create_text_do_not_use_without_block_level_wrapper("one"),
            None,
        );
        let b = NodeDataFingerprint::compute(
            &NodeData::create_text_do_not_use_without_block_level_wrapper("two"),
            None,
        );

        assert!(!a.is_identical(&b));
        let changes = a.diff(&b);
        // Conservative by design: content_hash cannot tell text from image.
        assert!(changes.contains(NodeChangeSet::TEXT_CONTENT));
        assert!(changes.contains(NodeChangeSet::IMAGE_CHANGED));
        assert!(a.might_affect_layout(&b));
        assert!(a.might_affect_visuals(&b));
    }

    #[test]
    fn autotest_fingerprint_styled_state_is_visual_but_not_layout() {
        // The sharpest invariant of the fast path: a :hover flip must never be
        // able to trigger relayout.
        let node = NodeData::create_div();
        let calm = StyledNodeState::default();
        let hovered = StyledNodeState {
            hover: true,
            ..StyledNodeState::default()
        };

        let a = NodeDataFingerprint::compute(&node, Some(&calm));
        let b = NodeDataFingerprint::compute(&node, Some(&hovered));

        assert!(!a.is_identical(&b));
        assert!(a.diff(&b).contains(NodeChangeSet::STYLED_STATE));
        assert!(
            !a.might_affect_layout(&b),
            "a styled-state change must not be able to request layout",
        );
        assert!(a.might_affect_visuals(&b));
    }

    #[test]
    fn autotest_fingerprint_callback_change_is_neither_layout_nor_visual() {
        let plain = NodeData::create_div();
        let with_handler = with_cb(NodeData::create_div(), ComponentEventFilter::AfterMount);

        let a = NodeDataFingerprint::compute(&plain, None);
        let b = NodeDataFingerprint::compute(&with_handler, None);

        assert!(
            !a.is_identical(&b),
            "the callback list must be fingerprinted"
        );
        assert!(a.diff(&b).contains(NodeChangeSet::CALLBACKS));
        assert!(
            !a.might_affect_layout(&b),
            "swapping an event handler must not trigger relayout",
        );
        assert!(
            !a.might_affect_visuals(&b),
            "swapping an event handler must not trigger a repaint",
        );
    }

    #[test]
    fn autotest_fingerprint_ids_classes_and_inline_css_are_layout_relevant() {
        let base = NodeDataFingerprint::compute(&NodeData::create_div(), None);

        let classes = NodeDataFingerprint::compute(&class_node("banner"), None);
        assert!(base.diff(&classes).contains(NodeChangeSet::IDS_AND_CLASSES));
        assert!(base.might_affect_layout(&classes));
        assert!(base.might_affect_visuals(&classes));

        let styled =
            NodeDataFingerprint::compute(&NodeData::create_div().with_css("width: 3px"), None);
        assert!(base
            .diff(&styled)
            .contains(NodeChangeSet::INLINE_STYLE_LAYOUT));
        assert!(base.might_affect_layout(&styled));
        assert!(base.might_affect_visuals(&styled));
    }

    #[test]
    fn autotest_fingerprint_attrs_change_flags_tab_index_and_contenteditable() {
        let base = NodeDataFingerprint::compute(&NodeData::create_div(), None);
        let editable =
            NodeDataFingerprint::compute(&NodeData::create_div().with_contenteditable(true), None);

        let changes = base.diff(&editable);
        assert!(changes.contains(NodeChangeSet::TAB_INDEX));
        assert!(changes.contains(NodeChangeSet::CONTENTEDITABLE));
        assert!(
            base.might_affect_layout(&editable),
            "attrs_hash feeds might_affect_layout",
        );
        assert!(
            !base.might_affect_visuals(&editable),
            "attrs_hash is deliberately NOT part of might_affect_visuals",
        );
    }

    #[test]
    fn autotest_fingerprint_agrees_with_compute_node_changes_on_unchanged_nodes() {
        // Tier 1 (fingerprint) must never claim "changed" where Tier 2
        // (compute_node_changes) says "unchanged" — that would defeat the whole
        // two-tier fast path.
        let state = StyledNodeState::default();
        let samples = vec![
            NodeData::create_div(),
            NodeData::create_text_do_not_use_without_block_level_wrapper("hello 🌍"),
            class_node("row"),
            id_node("main"),
            NodeData::create_div().with_css("color: red"),
            NodeData::create_div().with_contenteditable(true),
            with_cb(NodeData::create_div(), ComponentEventFilter::AfterMount),
        ];

        for node in &samples {
            let clone = node.clone();

            let fp_a = NodeDataFingerprint::compute(node, Some(&state));
            let fp_b = NodeDataFingerprint::compute(&clone, Some(&state));
            assert!(
                fp_a.is_identical(&fp_b),
                "a cloned node must fingerprint identically",
            );
            assert!(fp_a.diff(&fp_b).is_empty());

            let tier2 = compute_node_changes(node, &clone, Some(&state), Some(&state));
            assert!(
                tier2.is_empty(),
                "compute_node_changes must agree that a clone is unchanged, got {:#b}",
                tier2.bits,
            );
        }
    }
}

#[cfg(test)]
mod dom_fingerprint_tests {
    use super::*;
    use crate::dom::{Dom, NodeType};

    fn sample_dom() -> Dom {
        Dom::create_node(NodeType::Div)
            .with_class("page".into())
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                "hello",
            ))
            .with_child(Dom::create_node(NodeType::Div).with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper("world"),
            ))
    }

    /// A node's own style under another condition is another style: the
    /// same declaration for `:hover` and for `:focus` must not fingerprint
    /// alike, or a rebuild that moved it skips the cascade and keeps the
    /// old one. The inline hash counted the conditions and ignored them.
    #[test]
    fn an_inline_declarations_condition_is_part_of_the_style_fingerprint() {
        use azul_css::{
            dynamic_selector::{CssPropertyWithConditions, DynamicSelector, PseudoStateType},
            props::{basic::ColorU, property::CssProperty, style::StyleTextColor},
        };
        let styled = |state: PseudoStateType| {
            Dom::create_node(NodeType::Div).with_css_props(
                alloc::vec![CssPropertyWithConditions {
                    property: CssProperty::const_text_color(StyleTextColor {
                        inner: ColorU::new(255, 0, 0, 255),
                    }),
                    apply_if: alloc::vec![DynamicSelector::PseudoState(state)].into(),
                }]
                .into(),
            )
        };
        let (hover, _) = fingerprint_dom(&styled(PseudoStateType::Hover));
        let (focus, _) = fingerprint_dom(&styled(PseudoStateType::Focus));
        assert_ne!(hover.style_root, focus.style_root);
    }

    #[test]
    fn identical_independently_built_doms_fingerprint_equal_on_both_tiers() {
        let (a, _) = fingerprint_dom(&sample_dom());
        let (b, _) = fingerprint_dom(&sample_dom());
        assert_eq!(a.structure_root, b.structure_root);
        assert_eq!(a.style_root, b.style_root);
        assert_eq!(a.structure, b.structure);
        assert_eq!(a.style, b.style);
        // preorder: root, text, div, text = 4 nodes
        assert_eq!(a.structure.len(), 4);
    }

    #[test]
    fn text_change_moves_exactly_one_structure_hash_and_no_style_hash() {
        let (a, _) = fingerprint_dom(&sample_dom());
        let changed = Dom::create_node(NodeType::Div)
            .with_class("page".into())
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                "hellX",
            ))
            .with_child(Dom::create_node(NodeType::Div).with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper("world"),
            ));
        let (b, _) = fingerprint_dom(&changed);
        assert_ne!(a.structure_root, b.structure_root, "text is structure");
        assert_eq!(
            a.style_root, b.style_root,
            "text change must not touch the style tier"
        );
        let diffs: Vec<usize> = (0..a.structure.len())
            .filter(|&i| a.structure[i] != b.structure[i])
            .collect();
        // "hello" is the root's first child → preorder index 1
        assert_eq!(
            diffs,
            alloc::vec![1],
            "exactly the edited text node differs"
        );
    }

    #[test]
    fn a_changed_fluent_argument_changes_the_structure_fingerprint() {
        // The text a localizable node renders is its key's translation
        // FORMATTED WITH these arguments: "You have 1 new email" and "You have
        // 2 new emails" come from the same key. If the fingerprint cannot see
        // them, `regenerate_layout`'s pre-cascade skip keeps the retained DOM
        // and the count on screen never changes.
        use crate::dom::{FluentArg, FluentArgKV};
        let unread = |count: i32| {
            Dom::create_p_with_text(azul_css::corety::AzString::tr("unread-emails"))
                .with_fluent_args(alloc::vec![FluentArgKV {
                    key: "count".into(),
                    value: FluentArg::I32(count),
                }])
        };
        let (a, _) = fingerprint_dom(&unread(1));
        let (b, _) = fingerprint_dom(&unread(2));
        assert_ne!(
            a.structure_root, b.structure_root,
            "a Fluent argument is part of what the node renders"
        );
    }

    #[test]
    fn a_text_becoming_a_translation_key_changes_the_structure_fingerprint() {
        // `AzString` equality and hashing read the characters only, so
        // "Save" and `AzString::tr("Save")` hash alike - but one renders
        // "Save" and the other renders the key's translation.
        let plain = Dom::create_p_with_text(azul_css::corety::AzString::from("save"));
        let key = Dom::create_p_with_text(azul_css::corety::AzString::tr("save"));
        let (a, _) = fingerprint_dom(&plain);
        let (b, _) = fingerprint_dom(&key);
        assert_ne!(a.structure_root, b.structure_root);
    }

    #[test]
    fn with_css_sheet_change_is_style_tier_only() {
        let base = || sample_dom();
        let (a, _) = fingerprint_dom(&base().with_css("div { color: red; }"));
        let (b, _) = fingerprint_dom(&base().with_css("div { color: blue; }"));
        assert_eq!(
            a.structure_root, b.structure_root,
            "css is EXCLUDED from structure"
        );
        assert_ne!(
            a.style_root, b.style_root,
            "sheet content is style identity"
        );
        // The sheet hangs on the root → style diff localizes to preorder 0.
        let diffs: Vec<usize> = (0..a.style.len())
            .filter(|&i| a.style[i] != b.style[i])
            .collect();
        assert_eq!(diffs, alloc::vec![0]);
    }

    #[test]
    fn inline_css_change_is_style_tier_only() {
        let (a, _) = fingerprint_dom(&sample_dom());
        let mut changed = sample_dom();
        changed.root.set_css("background: red;");
        let (b, _) = fingerprint_dom(&changed);
        assert_eq!(a.structure_root, b.structure_root);
        assert_ne!(a.style_root, b.style_root);
    }

    #[test]
    fn class_change_is_structural() {
        let (a, _) = fingerprint_dom(&sample_dom());
        let changed = Dom::create_node(NodeType::Div)
            .with_class("pages".into())
            .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                "hello",
            ))
            .with_child(Dom::create_node(NodeType::Div).with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper("world"),
            ));
        let (b, _) = fingerprint_dom(&changed);
        assert_ne!(
            a.structure_root, b.structure_root,
            "a class changes which sheet rules match — structural identity"
        );
    }

    #[test]
    fn added_child_changes_the_parent_and_the_shape() {
        let (a, _) = fingerprint_dom(&sample_dom());
        let (b, _) = fingerprint_dom(&sample_dom().with_child(
            Dom::create_text_do_not_use_without_block_level_wrapper("extra"),
        ));
        assert_ne!(a.structure_root, b.structure_root);
        assert_ne!(a.structure.len(), b.structure.len());
        // The parent's own hash moved too (child count is folded in), so a
        // same-length reshuffle can never alias.
        assert_ne!(a.structure[0], b.structure[0]);
    }

    #[test]
    fn transfers_collect_callback_nodes_at_their_preorder_indices() {
        let (_, transfers) = fingerprint_dom(&sample_dom());
        assert!(transfers.nodes.is_empty(), "no node holds a value to carry");
        assert!(!transfers.holds_views());
    }

    extern "C" fn render_nothing(
        _data: crate::refany::RefAny,
        _info: crate::callbacks::VirtualViewCallbackInfo,
    ) -> crate::callbacks::VirtualViewReturn {
        crate::callbacks::VirtualViewReturn::default()
    }

    fn view_of(payload: &crate::refany::RefAny) -> Dom {
        Dom::create_node(NodeType::Div).with_child(Dom::create_virtual_view(
            payload.clone(),
            crate::callbacks::VirtualViewCallback::create(render_nothing),
        ))
    }

    #[test]
    fn transfers_carry_a_virtual_views_fresh_payload_the_fingerprint_does_not_read() {
        // The pre-cascade skip keeps the retained DOM when the prints are
        // equal: the fresh payload has to travel with the transfers, or the
        // retained view renders last build's refany.
        let fresh = crate::refany::RefAny::new(7_u32);
        let (print, transfers) = fingerprint_dom(&view_of(&fresh));
        assert!(transfers.holds_views());
        let views: Vec<_> = transfers
            .nodes
            .iter()
            .filter_map(|(index, values)| Some((*index, values.get_virtual_view_node_ref()?)))
            .collect();
        assert_eq!(views.len(), 1);
        let (index, view) = views[0];
        assert_eq!(index, 1, "the view's pre-order index");
        assert_eq!(
            view.refany.sharing_info.ptr, fresh.sharing_info.ptr,
            "the fresh build's refany"
        );
        let (other, _) = fingerprint_dom(&view_of(&crate::refany::RefAny::new(8_u32)));
        assert_eq!(
            (print.structure_root, print.style_root),
            (other.structure_root, other.style_root),
            "another refany, the same print - which is why the skip must carry it"
        );
    }
}

/// A widget toggled through `set_css_property` keeps its identity across the
/// rebuild that follows (ANIM8, 2026-10-03).
///
/// The engine writes an imperative patch with
/// `NodeData::upsert_inline_css_property`: the declaration is removed where it
/// stood and appended as a rule of its own. The node then declares the same
/// properties as a fresh build of the same widget, in another ORDER - and the
/// identity hash read the order. So the rebuilt switch no longer hashed like
/// its old self but exactly like an untouched twin elsewhere in the document,
/// and `reconcile_dom`'s subtree pass handed it the twin's identity:
/// AzWidgets' Switch matched the ShellSettingsDialog's switch 7400 px further
/// down, flew in from there (a FLIP slide from the twin's rect) and its tween
/// went to the other switch - "the toggle immediately transitions".
#[cfg(test)]
mod a_toggled_widget_keeps_its_identity {
    use azul_css::{
        dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
        props::{
            layout::{LayoutFlexGrow, LayoutHeight, LayoutWidth},
            property::CssProperty,
        },
    };

    use super::*;
    use crate::{dom::NodeData, styled_dom::NodeHierarchyItem};

    fn hitem(
        parent: Option<usize>,
        prev: Option<usize>,
        next: Option<usize>,
        last_child: Option<usize>,
    ) -> NodeHierarchyItem {
        NodeHierarchyItem {
            parent: parent.map_or(0, |p| p + 1),
            previous_sibling: prev.map_or(0, |p| p + 1),
            next_sibling: next.map_or(0, |p| p + 1),
            last_child: last_child.map_or(0, |p| p + 1),
        }
    }

    /// A switch track as its widget builds it: width, height, flex-grow -
    /// `height` stands for the state-dependent property (the real track's
    /// background), declared in the MIDDLE of the list.
    fn fresh_track(height: isize) -> NodeData {
        NodeData::create_div().with_css_props(CssPropertyWithConditionsVec::from_vec(vec![
            CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::const_px(36))),
            CssPropertyWithConditions::simple(CssProperty::const_height(LayoutHeight::const_px(
                height,
            ))),
            CssPropertyWithConditions::simple(CssProperty::const_flex_grow(
                LayoutFlexGrow::const_new(0),
            )),
        ]))
    }

    /// The same track after its click handler patched the state property
    /// in place (`set_css_property` -> `upsert_inline_css_property`).
    fn toggled_track(from: isize, to: isize) -> NodeData {
        let mut nd = fresh_track(from);
        nd.upsert_inline_css_property(CssProperty::const_height(LayoutHeight::const_px(to)));
        nd
    }

    fn knob() -> NodeData {
        NodeData::create_div().with_css_props(CssPropertyWithConditionsVec::from_vec(vec![
            CssPropertyWithConditions::simple(CssProperty::const_width(LayoutWidth::const_px(16))),
        ]))
    }

    /// root > [track A > knob A, track B > knob B]
    fn hierarchy() -> Vec<NodeHierarchyItem> {
        vec![
            hitem(None, None, None, Some(3)),
            hitem(Some(0), None, Some(3), Some(2)),
            hitem(Some(1), None, None, None),
            hitem(Some(0), Some(1), None, Some(4)),
            hitem(Some(3), None, None, None),
        ]
    }

    #[test]
    fn a_patched_declaration_keeps_the_nodes_identity_hash() {
        // Values are not part of the identity hash (a toggle is the same
        // node); WHICH properties are declared is. A patch of a property the
        // node already declares changes neither.
        assert_eq!(
            toggled_track(20, 21).calculate_node_data_hash(),
            fresh_track(21).calculate_node_data_hash(),
            "an imperatively patched track hashes like a fresh build of the same track"
        );
    }

    #[test]
    fn the_toggled_switch_is_not_matched_with_its_untouched_twin() {
        // OLD frame: switch A was clicked (its track patched to 21), switch B
        // never touched. NEW frame: the app rebuilt both, A in its new state.
        let old = vec![
            NodeData::create_div(),
            toggled_track(20, 21),
            knob(),
            fresh_track(20),
            knob(),
        ];
        let new = vec![
            NodeData::create_div(),
            fresh_track(21),
            knob(),
            fresh_track(20),
            knob(),
        ];
        let h = hierarchy();
        let diff = reconcile_dom(
            &old,
            &new,
            &h,
            &h,
            &OrderedMap::default(),
            &OrderedMap::default(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        let old_of = |new_idx: usize| {
            diff.node_moves
                .iter()
                .find(|m| m.new_node_id == NodeId::new(new_idx))
                .map(|m| m.old_node_id.index())
        };
        assert_eq!(
            old_of(1),
            Some(1),
            "the toggled track (A) is still A after the rebuild, not its twin B"
        );
        assert_eq!(old_of(2), Some(2), "A's knob is still A's knob");
        assert_eq!(old_of(3), Some(3), "the untouched track B is still B");
        assert_eq!(old_of(4), Some(4), "B's knob is still B's knob");
    }
}

/// Twins (equal subtrees without a key or an id) are matched by PLACE, not
/// by content in document order: a sheet's empty cells, a map's pending
/// tiles, a page's repeated words.
#[cfg(test)]
mod twins_by_place {
    use super::*;

    fn hitem(
        parent: Option<usize>,
        prev: Option<usize>,
        next: Option<usize>,
        last_child: Option<usize>,
    ) -> NodeHierarchyItem {
        NodeHierarchyItem {
            parent: parent.map_or(0, |p| p + 1),
            previous_sibling: prev.map_or(0, |p| p + 1),
            next_sibling: next.map_or(0, |p| p + 1),
            last_child: last_child.map_or(0, |p| p + 1),
        }
    }

    fn cell(classes: &[&str]) -> NodeData {
        NodeData::create_div().with_ids_and_classes(
            classes
                .iter()
                .map(|c| IdOrClass::Class((*c).into()))
                .collect::<Vec<_>>()
                .into(),
        )
    }

    /// row(0) > [cell 1, cell 2, cell 3, cell 4]
    fn row() -> Vec<NodeHierarchyItem> {
        vec![
            hitem(None, None, None, Some(4)),
            hitem(Some(0), None, Some(2), None),
            hitem(Some(0), Some(1), Some(3), None),
            hitem(Some(0), Some(2), Some(4), None),
            hitem(Some(0), Some(3), None, None),
        ]
    }

    #[test]
    fn selecting_a_cell_keeps_every_other_twin_at_its_place() {
        // Four empty cells; the second becomes selected (a class more - a
        // different subtree). The content pass used to pair the remaining
        // twins in document order: new cell 3 took old cell 2, new cell 4
        // old cell 3 - every cell after the selection "moved" one place, and
        // slid there (AzSheets' range selection animated the cells under it).
        let old = vec![
            NodeData::create_div(),
            cell(&["cell"]),
            cell(&["cell"]),
            cell(&["cell"]),
            cell(&["cell"]),
        ];
        let new = vec![
            NodeData::create_div(),
            cell(&["cell"]),
            cell(&["cell", "selected"]),
            cell(&["cell"]),
            cell(&["cell"]),
        ];
        let h = row();
        let diff = reconcile_dom(
            &old,
            &new,
            &h,
            &h,
            &OrderedMap::default(),
            &OrderedMap::default(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        let old_of = |new_idx: usize| {
            diff.node_moves
                .iter()
                .find(|m| m.new_node_id == NodeId::new(new_idx))
                .map(|m| m.old_node_id.index())
        };
        assert_eq!(old_of(1), Some(1), "the first cell is the first cell");
        assert_eq!(old_of(3), Some(3), "the third cell stays the third, not the second");
        assert_eq!(old_of(4), Some(4), "the fourth cell stays the fourth, not the third");
        // Classes are part of a keyless node's identity (dom.rs
        // `calculate_structural_hash`): the selected cell may be a new node -
        // but never one of its neighbours.
        assert!(
            !matches!(old_of(2), Some(1 | 3 | 4)),
            "the selected cell took a neighbour's node: {:?}",
            old_of(2)
        );
    }

    #[test]
    fn a_unique_subtree_still_follows_its_content_to_another_place() {
        // What the content pass is for: a DISTINCT subtree that moved (a
        // paragraph re-paginated, a row sorted) keeps its identity there.
        let old = vec![
            NodeData::create_div(),
            cell(&["a"]),
            cell(&["b"]),
            cell(&["c"]),
            cell(&["d"]),
        ];
        let new = vec![
            NodeData::create_div(),
            cell(&["d"]),
            cell(&["a"]),
            cell(&["b"]),
            cell(&["c"]),
        ];
        let h = row();
        let diff = reconcile_dom(
            &old,
            &new,
            &h,
            &h,
            &OrderedMap::default(),
            &OrderedMap::default(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
        );
        let old_of = |new_idx: usize| {
            diff.node_moves
                .iter()
                .find(|m| m.new_node_id == NodeId::new(new_idx))
                .map(|m| m.old_node_id.index())
        };
        assert_eq!(old_of(1), Some(4), "d moved to the front");
        assert_eq!(old_of(2), Some(1), "a moved one place down");
        assert_eq!(old_of(4), Some(3), "c moved one place down");
    }
}

#[cfg(test)]
mod the_content_language_is_inherited {
    use super::*;
    use crate::dom::{AttributeType, NodeData};

    /// A div stating the language `tag`.
    fn in_language(tag: &str) -> NodeData {
        let mut node = NodeData::create_div();
        node.set_attributes(vec![AttributeType::Lang(tag.into())].into());
        node
    }

    #[test]
    fn another_language_is_a_layout_change_that_reaches_the_descendants() {
        let (english, german) = (in_language("en"), in_language("de"));
        let before = NodeDataFingerprint::compute(&english, None);
        let after = NodeDataFingerprint::compute(&german, None);
        assert!(
            !before.is_identical(&after),
            "the language is part of the node's data"
        );
        let changes = before.diff(&after);
        assert!(changes.contains(NodeChangeSet::CONTENT_LANGUAGE));
        assert!(changes.needs_layout(), "lines hyphenate in the language");
        assert!(before.might_affect_layout(&after));
        assert!(
            before.may_restyle_descendants(&after),
            "every descendant that states no language inherits it"
        );
        assert!(
            compute_node_changes(&english, &german, None, None)
                .contains(NodeChangeSet::CONTENT_LANGUAGE),
            "the field-by-field comparison reports what the fingerprint does"
        );
    }

    #[test]
    fn only_what_the_descendants_inherit_restyles_them() {
        let english = NodeDataFingerprint::compute(&in_language("en"), None);
        let same = NodeDataFingerprint::compute(&in_language("en"), None);
        assert!(english.is_identical(&same));
        assert!(!english.may_restyle_descendants(&same));

        let editable =
            NodeDataFingerprint::compute(&in_language("en").with_contenteditable(true), None);
        assert!(
            !english.may_restyle_descendants(&editable),
            "contenteditable is the node's own"
        );

        let mut classed = in_language("en");
        classed.add_class("row".into());
        assert!(
            english.may_restyle_descendants(&NodeDataFingerprint::compute(&classed, None)),
            "a class selects the styles the descendants inherit"
        );
    }
}

#[cfg(test)]
mod every_input_the_layout_reads_moves_the_fingerprint {
    use super::*;
    use crate::{
        dom::{AttributeNameValue, AttributeType, Dom, NodeData, SvgNodeData},
        layout_inputs::{LayoutAttribute, LayoutReach},
    };

    /// The attribute of `row`, one of two values: `second` picks the other.
    fn attribute(row: LayoutAttribute, second: bool) -> AttributeType {
        let text = if second { "b" } else { "a" };
        let span = if second { 2 } else { 1 };
        match row {
            LayoutAttribute::Id => AttributeType::Id(text.into()),
            LayoutAttribute::Class => AttributeType::Class(text.into()),
            LayoutAttribute::Lang => AttributeType::Lang(text.into()),
            LayoutAttribute::ContentEditable => AttributeType::ContentEditable(second),
            LayoutAttribute::ColSpan => AttributeType::ColSpan(span),
            LayoutAttribute::RowSpan => AttributeType::RowSpan(span),
            LayoutAttribute::Align
            | LayoutAttribute::SvgX
            | LayoutAttribute::SvgY
            | LayoutAttribute::SvgWidth
            | LayoutAttribute::SvgHeight
            | LayoutAttribute::SvgDx
            | LayoutAttribute::SvgTransform
            | LayoutAttribute::SvgFillRule
            | LayoutAttribute::SvgStrokeLinecap
            | LayoutAttribute::SvgStrokeLinejoin
            | LayoutAttribute::SvgStrokeMiterlimit
            | LayoutAttribute::SvgStrokeDasharray
            | LayoutAttribute::SvgStrokeDashoffset => AttributeType::Custom(AttributeNameValue {
                attr_name: row.name().into(),
                value: text.into(),
            }),
        }
    }

    /// A div that holds `attribute` and nothing else.
    fn holding(attribute: AttributeType) -> NodeData {
        let mut node = NodeData::create_div();
        node.set_attributes(vec![attribute].into());
        node
    }

    /// Every row of the layout's attribute table moves the fingerprint, and
    /// the field-by-field comparison, as far as a change of it reaches: a
    /// change the layout cannot see is one it serves the old page for.
    #[test]
    fn every_row_of_the_table_moves_the_fingerprint_as_far_as_it_reaches() {
        for row in LayoutAttribute::ALL {
            assert_eq!(
                LayoutAttribute::of(&attribute(row, false)),
                Some(row),
                "{row:?} is read as its own row"
            );
            let (a, b) = (holding(attribute(row, false)), holding(attribute(row, true)));
            let (fa, fb) = (
                NodeDataFingerprint::compute(&a, None),
                NodeDataFingerprint::compute(&b, None),
            );
            let fast = fa.diff(&fb);
            let precise = compute_node_changes(&a, &b, None, None);
            let reaches_below = row.reach() == LayoutReach::Descendants;
            assert_eq!(fa.rebuilds_descendants(&fb), reaches_below, "{row:?}");
            assert_eq!(fb.reaches_descendants(), reaches_below, "{row:?}");
            let flag = match row.reach() {
                LayoutReach::Live => {
                    assert!(fa.is_identical(&fb), "{row:?} is read live: {fast:?}");
                    assert!(precise.is_empty(), "{row:?} is read live: {precise:?}");
                    continue;
                }
                LayoutReach::Selectors => NodeChangeSet::IDS_AND_CLASSES,
                LayoutReach::OwnBox => NodeChangeSet::OWN_BOX_INPUTS,
                LayoutReach::Lines => {
                    assert!(fa.may_restyle_descendants(&fb), "{row:?}");
                    NodeChangeSet::CONTENT_LANGUAGE
                }
                LayoutReach::Descendants => NodeChangeSet::DESCENDANT_INPUTS,
            };
            assert!(
                fast.contains(flag) && fast.needs_layout() && fa.might_affect_layout(&fb),
                "{row:?}: the fingerprint lays the node out again: {fast:?}"
            );
            assert!(
                precise.contains(flag) && precise.needs_layout(),
                "{row:?}: the field-by-field comparison reports what the fingerprint \
                 does: {precise:?}"
            );
        }
    }

    /// An attribute that is no row of the table is read by nothing that lays
    /// out or paints: changing it lays nothing out.
    #[test]
    fn an_attribute_the_layout_does_not_read_moves_no_layout() {
        let titled = |title: &str| holding(AttributeType::Title(title.into()));
        let (a, b) = (titled("Save"), titled("Save all"));
        let (fa, fb) = (
            NodeDataFingerprint::compute(&a, None),
            NodeDataFingerprint::compute(&b, None),
        );
        assert!(fa.is_identical(&fb));
        assert!(!compute_node_changes(&a, &b, None, None).needs_layout());
    }

    /// A handler or a tab stop that comes makes a node a hit-test target: no
    /// change of its layout or of its look, but of the hit-test area the
    /// display list paints for it, which both comparisons report. A tab stop
    /// that moves keeps the node a target.
    #[test]
    fn a_node_that_starts_listening_becomes_a_hit_test_target() {
        use crate::{
            callbacks::CoreCallback,
            dom::{EventFilter, HoverEventFilter, TabIndex},
            refany::{OptionRefAny, RefAny},
        };

        let plain = NodeData::create_div();
        let mut listening = NodeData::create_div();
        listening.add_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            RefAny::new(0u32),
            CoreCallback {
                cb: 0usize,
                ctx: OptionRefAny::None,
            },
        );
        let tabbed = NodeData::create_div().with_tab_index(TabIndex::Auto);
        let fingerprint = |node: &NodeData| NodeDataFingerprint::compute(node, None);
        for (target, what) in [(&listening, "a click handler"), (&tabbed, "a tab stop")] {
            let (fa, fb) = (fingerprint(&plain), fingerprint(target));
            assert!(!fa.hit_test_target && fb.hit_test_target, "{what}");
            let fast = fa.diff(&fb);
            assert!(fast.contains(NodeChangeSet::HIT_TEST_TARGET), "{what}: {fast:?}");
            assert!(
                !fast.needs_layout() && !fast.needs_paint(),
                "{what}: neither layout nor look: {fast:?}"
            );
            assert!(
                compute_node_changes(&plain, target, None, None)
                    .contains(NodeChangeSet::HIT_TEST_TARGET),
                "{what}: the field-by-field comparison sees it"
            );
        }
        let moved = NodeData::create_div().with_tab_index(TabIndex::NoKeyboardFocus);
        assert!(
            !fingerprint(&tabbed)
                .diff(&fingerprint(&moved))
                .contains(NodeChangeSet::HIT_TEST_TARGET),
            "a moved tab stop is still a target"
        );
    }

    /// A node holding the SVG data `data`.
    fn with_svg(data: SvgNodeData) -> NodeData {
        let mut node = NodeData::create_div();
        node.set_svg_data(data);
        node
    }

    /// The path `d` as SVG data.
    fn path(d: &str) -> SvgNodeData {
        SvgNodeData::Path(crate::path_parser::parse_svg_path_d(d).expect("the path parses"))
    }

    /// The `viewBox` `0 0 width 10` as SVG data.
    const fn view_box(width: f32) -> SvgNodeData {
        SvgNodeData::ViewBox {
            min_x: 0.0,
            min_y: 0.0,
            width,
            height: 10.0,
        }
    }

    /// A shape's geometry is its own box's; a `viewBox` maps everything in
    /// its `<svg>`. Neither is an attribute, and both are compared by the
    /// fingerprint, the field-by-field comparison and the pre-cascade tier.
    #[test]
    fn an_svg_nodes_data_moves_the_fingerprint_as_far_as_it_reaches() {
        for (first, second, flag, reaches_below) in [
            (
                path("M 0 10 L 10 0"),
                path("M 0 0 L 10 10"),
                NodeChangeSet::OWN_BOX_INPUTS,
                false,
            ),
            (
                view_box(10.0),
                view_box(20.0),
                NodeChangeSet::DESCENDANT_INPUTS,
                true,
            ),
        ] {
            let (a, b) = (with_svg(first.clone()), with_svg(second.clone()));
            let (fa, fb) = (
                NodeDataFingerprint::compute(&a, None),
                NodeDataFingerprint::compute(&b, None),
            );
            assert!(fa.diff(&fb).contains(flag), "{first:?} -> {second:?}");
            assert_eq!(fa.rebuilds_descendants(&fb), reaches_below, "{first:?}");
            assert!(
                compute_node_changes(&a, &b, None, None).contains(flag),
                "{first:?} -> {second:?}: the field-by-field comparison sees it"
            );
            let (da, _) = fingerprint_dom(&Dom::create_div().with_svg_data(first.clone()));
            let (db, _) = fingerprint_dom(&Dom::create_div().with_svg_data(second.clone()));
            assert_ne!(
                da.structure, db.structure,
                "{first:?} -> {second:?}: the pre-cascade tier sees it"
            );
        }
    }
}

#[cfg(test)]
mod every_field_of_a_node_is_a_row_of_the_field_table {
    use super::*;
    use crate::{
        dom::{Dom, NodeData},
        layout_inputs::{NodeField, Retained},
        menu::{Menu, MenuItem, StringMenuItem},
    };

    /// The source the node's fields are declared in.
    const DOM_RS: &str = include_str!("dom.rs");

    /// The names of the fields of `struct name`, read from its declaration.
    fn fields_of(name: &str) -> Vec<String> {
        let head = format!("pub struct {name} {{");
        let start = DOM_RS
            .find(&head)
            .unwrap_or_else(|| panic!("harness: `{name}` is declared in dom.rs"))
            + head.len();
        let body = &DOM_RS[start..];
        let end = body.find("\n}").expect("harness: the declaration ends");
        body[..end]
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.starts_with("//") || line.starts_with("#[") {
                    return None;
                }
                let (field, _) = line.strip_prefix("pub ").unwrap_or(line).split_once(':')?;
                let is_name = !field.is_empty()
                    && field
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
                is_name.then(|| field.to_string())
            })
            .collect()
    }

    /// Every field of a node's data is a row of the table every comparison of
    /// two builds reads, and every row is a field: a field without a row is
    /// one no comparison knows of, and its change is kept from the window.
    #[test]
    fn every_field_of_a_node_is_a_row_of_the_table() {
        let mut fields = fields_of("NodeData");
        assert!(
            fields.iter().any(|f| f == "extra"),
            "harness: a node keeps its rarely used fields in `extra`: {fields:?}"
        );
        fields.retain(|f| f != "extra");
        fields.extend(fields_of("NodeDataExt"));
        assert!(fields.len() > 10, "harness: the fields are read: {fields:?}");
        for field in &fields {
            assert!(
                NodeField::ALL.iter().any(|row| row.name() == field),
                "`{field}` of a node is no row of `NodeField`: give it one, with what a change \
                 of it moves and what a rebuild that keeps its DOM does with it"
            );
        }
        for row in NodeField::ALL {
            assert!(
                fields.iter().any(|f| f == row.name()),
                "{row:?} names no field of a node: {fields:?}"
            );
        }
    }

    /// A field that something the window keeps reads (the cascade, the
    /// layout, the paint, the hit-test targets, the accessibility tree) is
    /// compared, and every other one is carried or derived.
    #[test]
    fn what_the_window_keeps_is_compared_and_the_rest_is_carried() {
        for row in NodeField::ALL {
            let retained = row.retained();
            if row.effects().reach_what_is_kept() {
                assert!(retained.compares(), "{row:?} reaches what the window keeps");
            }
            assert!(
                retained.compares() || retained.carries() || retained == Retained::Derived,
                "{row:?} is neither compared, carried nor derived"
            );
        }
    }

    /// A box whose context menu is the one item `label`.
    fn with_menu(label: &str) -> Dom {
        Dom::create_div().with_context_menu(Menu::create(
            vec![MenuItem::String(StringMenuItem::create(label.into()))].into(),
        ))
    }

    /// The label of the first item of `node`'s context menu.
    fn menu_label(node: &NodeData) -> Option<String> {
        match node.get_context_menu()?.items.as_ref().first()? {
            MenuItem::String(item) => Some(item.label.as_str().to_string()),
            _ => None,
        }
    }

    /// A context menu that comes or goes is another tree; one that is
    /// replaced by another is the same tree, and its value is carried onto
    /// the DOM a rebuild keeps, on both of its paths.
    #[test]
    fn a_context_menu_is_compared_by_its_presence_and_carried_by_its_value() {
        let structure = |dom: &Dom| fingerprint_dom(dom).0.structure_root;
        let plain = Dom::create_div();
        assert_ne!(
            structure(&plain),
            structure(&with_menu("Copy")),
            "a menu that comes is another tree"
        );
        assert_eq!(
            structure(&with_menu("Copy")),
            structure(&with_menu("Paste")),
            "a menu replaced by another is the same tree"
        );

        let (_, transfers) = fingerprint_dom(&with_menu("Paste"));
        let mut retained = vec![with_menu("Copy").root];
        adopt_fresh_payloads(&mut retained, &transfers);
        assert_eq!(
            menu_label(&retained[0]).as_deref(),
            Some("Paste"),
            "the pre-cascade skip carries the fresh menu"
        );

        let mut kept = vec![with_menu("Copy").root];
        carry_fresh_values(&mut kept, &[with_menu("Paste").root]);
        assert_eq!(
            menu_label(&kept[0]).as_deref(),
            Some("Paste"),
            "the full path carries the fresh menu"
        );

        let styled = |mut dom: Dom| {
            crate::styled_dom::StyledDom::create(&mut dom, azul_css::css::Css::empty())
        };
        assert!(
            !crate::styled_dom::is_layout_equivalent(
                &styled(Dom::create_body().with_child(Dom::create_div())),
                &styled(Dom::create_body().with_child(with_menu("Copy"))),
            ),
            "a menu that comes is no equivalent DOM"
        );
    }

    /// A key, being part of the parent and a menu bar are compared too.
    #[test]
    fn a_key_a_part_of_the_parent_and_a_menu_bar_move_the_fingerprints() {
        let structure = |dom: &Dom| fingerprint_dom(dom).0.structure_root;
        let plain = structure(&Dom::create_div());
        for (what, other) in [
            ("a key", Dom::create_div().with_key("row-1")),
            ("part of its parent", Dom::create_div().with_part_of_parent(true)),
            (
                "a menu bar",
                Dom::create_div().with_menu_bar(Menu::create(Vec::<MenuItem>::new().into())),
            ),
        ] {
            assert_ne!(plain, structure(&other), "{what}");
        }
    }
}

/// What makes a node another node across a rebuild. The rules are React's:
/// the same type at the same place among its siblings (or the same explicit
/// key) is the same node, whatever its classes and its CSS id say. A node
/// that is the same node keeps its state, its focus and its scroll; one that
/// is not unmounts and the new one mounts.
#[cfg(test)]
mod node_identity {
    use super::*;
    use crate::{
        callbacks::CoreCallback,
        dom::{AttributeType, Dom},
        refany::{OptionRefAny, RefAny},
        styled_dom::convert_dom_into_compact_dom,
    };

    /// A node that reports its mount and its unmount, so a remount shows.
    fn watched(mut node: NodeData) -> Dom {
        for filter in [
            ComponentEventFilter::AfterMount,
            ComponentEventFilter::BeforeUnmount,
        ] {
            node.add_callback(
                EventFilter::Component(filter),
                RefAny::new(0u32),
                CoreCallback {
                    cb: 0,
                    ctx: OptionRefAny::None,
                },
            );
        }
        Dom::create_from_data(node)
    }

    fn with_classes(classes: &[&str]) -> NodeData {
        NodeData::create_div().with_ids_and_classes(
            classes
                .iter()
                .map(|c| IdOrClass::Class((*c).into()))
                .collect::<Vec<_>>()
                .into(),
        )
    }

    fn with_id(id: &str) -> NodeData {
        NodeData::create_div().with_ids_and_classes(vec![IdOrClass::Id(id.into())].into())
    }

    fn titled(node_type: NodeType, title: &str) -> NodeData {
        let mut node = NodeData::create_node(node_type);
        node.set_attributes(vec![AttributeType::Title(title.into())].into());
        node
    }

    fn flatten(dom: Dom) -> (Vec<NodeData>, Vec<NodeHierarchyItem>) {
        let compact = convert_dom_into_compact_dom(dom);
        let hierarchy = compact
            .node_hierarchy
            .internal
            .into_iter()
            .map(NodeHierarchyItem::from)
            .collect();
        (compact.node_data.internal, hierarchy)
    }

    /// The diff of two trees under the app's default rules.
    fn diff(old: Dom, new: Dom) -> DiffResult {
        diff_by(NodeIdentityConfig::default(), old, new)
    }

    fn diff_by(identity: NodeIdentityConfig, old: Dom, new: Dom) -> DiffResult {
        let (old_data, old_hierarchy) = flatten(old);
        let (new_data, new_hierarchy) = flatten(new);
        reconcile_dom(
            &old_data,
            &new_data,
            &old_hierarchy,
            &new_hierarchy,
            &OrderedMap::default(),
            &OrderedMap::default(),
            DomId::ROOT_ID,
            Instant::now(),
            identity,
        )
    }

    const CLASSES_REMOUNT: NodeIdentityConfig = NodeIdentityConfig {
        siblings_counted: SiblingsCounted::All,
        class_change_remounts: true,
        id_is_key: false,
    };

    const IDS_ARE_KEYS: NodeIdentityConfig = NodeIdentityConfig {
        siblings_counted: SiblingsCounted::All,
        class_change_remounts: false,
        id_is_key: true,
    };

    const SAME_TYPE_COUNTS: NodeIdentityConfig = NodeIdentityConfig {
        siblings_counted: SiblingsCounted::SameType,
        class_change_remounts: false,
        id_is_key: false,
    };

    /// The old node a new one is, if it is one.
    fn old_of(diff: &DiffResult, new_index: usize) -> Option<usize> {
        diff.node_moves
            .iter()
            .find(|m| m.new_node_id == NodeId::new(new_index))
            .map(|m| m.old_node_id.index())
    }

    fn count(diff: &DiffResult, event: EventType) -> usize {
        diff.events.iter().filter(|e| e.event_type == event).count()
    }

    fn body(children: Vec<Dom>) -> Dom {
        children
            .into_iter()
            .fold(Dom::create_body(), Dom::with_child)
    }

    #[test]
    fn a_node_whose_class_list_changes_keeps_its_identity() {
        let d = diff(
            body(vec![watched(with_classes(&["item"]))]),
            body(vec![watched(with_classes(&["item", "active"]))]),
        );
        assert_eq!(old_of(&d, 1), Some(1), "the toggled item is the item it was");
        assert_eq!(count(&d, EventType::Unmount), 0, "nothing unmounts");
        assert_eq!(count(&d, EventType::Mount), 0, "nothing mounts");
    }

    #[test]
    fn a_node_whose_css_id_changes_keeps_its_identity() {
        let d = diff(
            body(vec![watched(with_id("first"))]),
            body(vec![watched(with_id("second"))]),
        );
        assert_eq!(old_of(&d, 1), Some(1), "an id is an attribute, not a key");
        assert_eq!(count(&d, EventType::Unmount), 0, "nothing unmounts");
        assert_eq!(count(&d, EventType::Mount), 0, "nothing mounts");
    }

    #[test]
    fn classes_and_the_css_id_do_not_enter_the_reconciliation_key() {
        let key_of = |node: NodeData| {
            let (data, hierarchy) = flatten(body(vec![Dom::create_from_data(node)]));
            calculate_reconciliation_key(
                &data,
                &hierarchy,
                NodeId::new(1),
                NodeIdentityConfig::default(),
            )
        };
        let plain = key_of(NodeData::create_div());
        assert_eq!(key_of(with_classes(&["item", "active"])), plain, "classes");
        assert_eq!(key_of(with_id("first")), plain, "the CSS id");
    }

    /// React numbers a keyless child by its index among ALL its siblings, so
    /// a node of another type inserted in front shifts every later sibling
    /// one place: the new first row sits where the old second row sat and
    /// is that row (its state and focus go with it), the old first row's
    /// place went to the banner, which is another type, so that row
    /// unmounts, and the new second row has no old counterpart and mounts.
    /// The rows' titles change with the rebuild, so no content is left to
    /// tell them apart: their places decide.
    #[test]
    fn a_node_inserted_in_front_moves_its_siblings_one_place_as_in_react() {
        let d = diff(
            body(vec![
                watched(titled(NodeType::Div, "first")),
                watched(titled(NodeType::Div, "second")),
            ]),
            body(vec![
                watched(titled(NodeType::P, "banner")),
                watched(titled(NodeType::Div, "first, edited")),
                watched(titled(NodeType::Div, "second, edited")),
            ]),
        );
        assert_eq!(old_of(&d, 1), None, "the banner is new");
        assert_eq!(old_of(&d, 2), Some(2), "the new first row is the old second row");
        assert_eq!(old_of(&d, 3), None, "the new second row is new");
        assert_eq!(count(&d, EventType::Mount), 2, "the banner and the last row mount");
        assert_eq!(count(&d, EventType::Unmount), 1, "the old first row unmounts");
    }

    #[test]
    fn the_reconciliation_key_counts_every_sibling_before_a_node() {
        let key_of = |dom: Dom, index: usize| {
            let (data, hierarchy) = flatten(dom);
            calculate_reconciliation_key(
                &data,
                &hierarchy,
                NodeId::new(index),
                NodeIdentityConfig::default(),
            )
        };
        let second_div = key_of(body(vec![Dom::create_div(), Dom::create_div()]), 2);
        let div_after_a_p = key_of(body(vec![Dom::create_p(), Dom::create_div()]), 2);
        assert_eq!(
            div_after_a_p, second_div,
            "a div after a p stands at the place of a div after a div"
        );
    }

    #[test]
    fn the_default_rules_are_reacts() {
        assert_eq!(
            NodeIdentityConfig::default(),
            NodeIdentityConfig {
                siblings_counted: SiblingsCounted::All,
                class_change_remounts: false,
                id_is_key: false,
            }
        );
        assert_eq!(
            crate::resources::AppConfig::create().node_identity,
            NodeIdentityConfig::default(),
            "an app reconciles by the default rules unless it chooses others"
        );
    }

    #[test]
    fn a_node_of_another_type_at_the_same_place_is_a_new_node() {
        let d = diff(
            body(vec![watched(titled(NodeType::Div, "row"))]),
            body(vec![watched(titled(NodeType::P, "row"))]),
        );
        assert_eq!(old_of(&d, 1), None, "a p is not the div that stood there");
        assert_eq!(count(&d, EventType::Unmount), 1);
        assert_eq!(count(&d, EventType::Mount), 1);
    }

    #[test]
    fn an_explicit_key_wins_over_the_place() {
        let row = |key: &str, title: &str| watched(titled(NodeType::Div, title).with_key(key));
        let d = diff(
            body(vec![row("a", "first"), row("b", "second")]),
            body(vec![row("b", "second, edited"), row("a", "first, edited")]),
        );
        assert_eq!(old_of(&d, 1), Some(2), "b moved to the front");
        assert_eq!(old_of(&d, 2), Some(1), "a moved behind it");
        assert_eq!(count(&d, EventType::Mount), 0);
        assert_eq!(count(&d, EventType::Unmount), 0);
    }

    #[test]
    fn with_classes_in_the_identity_a_class_change_makes_a_new_node() {
        let d = diff_by(
            CLASSES_REMOUNT,
            body(vec![watched(with_classes(&["item"]))]),
            body(vec![watched(with_classes(&["item", "active"]))]),
        );
        assert_eq!(old_of(&d, 1), None, "the toggled item is a new node");
        assert_eq!(count(&d, EventType::Unmount), 1);
        assert_eq!(count(&d, EventType::Mount), 1);
    }

    /// A container is also known by its children, when they all came from
    /// one old node: with classes in the identity, a changed class list
    /// still makes it a new container.
    #[test]
    fn with_classes_in_the_identity_a_container_whose_class_changes_is_a_new_node() {
        let list = |classes: &[&str]| {
            body(vec![watched(with_classes(classes))
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("a"))
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("b"))])
        };
        let d = diff_by(CLASSES_REMOUNT, list(&["list"]), list(&["list", "open"]));
        assert_eq!(old_of(&d, 2), Some(2), "premise: the list's texts are matched");
        assert_eq!(old_of(&d, 3), Some(3), "premise: the list's texts are matched");
        assert_eq!(old_of(&d, 1), None, "the list whose class changed is new");

        let d = diff(list(&["list"]), list(&["list", "open"]));
        assert_eq!(old_of(&d, 1), Some(1), "by default the list is the list it was");
    }

    #[test]
    fn with_ids_as_keys_a_changed_id_makes_a_new_node() {
        let d = diff_by(
            IDS_ARE_KEYS,
            body(vec![watched(with_id("first"))]),
            body(vec![watched(with_id("second"))]),
        );
        assert_eq!(old_of(&d, 1), None, "another id is another node");
        assert_eq!(count(&d, EventType::Unmount), 1);
        assert_eq!(count(&d, EventType::Mount), 1);
    }

    #[test]
    fn with_ids_as_keys_an_id_finds_its_node_at_another_place() {
        let field = |id: &str, title: &str| {
            let mut node = NodeData::create_div();
            node.set_attributes(
                vec![AttributeType::Id(id.into()), AttributeType::Title(title.into())].into(),
            );
            watched(node)
        };
        let old = || body(vec![field("name", "Name"), field("mail", "Mail")]);
        let new = || body(vec![field("mail", "Mail:"), field("name", "Name:")]);

        let d = diff_by(IDS_ARE_KEYS, old(), new());
        assert_eq!(old_of(&d, 1), Some(2), "#mail is #mail where it stands now");
        assert_eq!(old_of(&d, 2), Some(1), "#name is #name where it stands now");

        let d = diff(old(), new());
        assert_eq!(old_of(&d, 1), Some(1), "by default the first field is the first field");
        assert_eq!(old_of(&d, 2), Some(2), "by default the second field is the second field");
    }

    #[test]
    fn counting_only_the_same_type_a_node_inserted_in_front_moves_no_other_type() {
        let d = diff_by(
            SAME_TYPE_COUNTS,
            body(vec![
                watched(titled(NodeType::Div, "first")),
                watched(titled(NodeType::Div, "second")),
            ]),
            body(vec![
                watched(titled(NodeType::P, "banner")),
                watched(titled(NodeType::Div, "first, edited")),
                watched(titled(NodeType::Div, "second, edited")),
            ]),
        );
        assert_eq!(old_of(&d, 1), None, "the banner is new");
        assert_eq!(old_of(&d, 2), Some(1), "the first div is the first div");
        assert_eq!(old_of(&d, 3), Some(2), "the second div is the second div");
        assert_eq!(count(&d, EventType::Mount), 1, "only the banner mounts");
        assert_eq!(count(&d, EventType::Unmount), 0, "nothing unmounts");
    }
}

/// Audit A3-window: the shallow tiers of `reconcile_dom` (B2: content hash, B3: structural hash).
#[cfg(test)]
mod audit_a3_window_tests {
    use super::*;
    use crate::{
        dom::{IdOrClass, NodeData},
        styled_dom::NodeHierarchyItem,
    };

    /// A tree as nested `(node, children)`.
    struct Spec(NodeData, Vec<Spec>);

    fn hitem(parent: Option<usize>, previous: Option<usize>) -> NodeHierarchyItem {
        NodeHierarchyItem {
            parent: parent.map_or(0, |p| p + 1),
            previous_sibling: previous.map_or(0, |p| p + 1),
            next_sibling: 0,
            last_child: 0,
        }
    }

    /// The tree in the arenas, pre-order.
    fn flatten(
        spec: &Spec,
        parent: Option<usize>,
        previous: Option<usize>,
        nodes: &mut Vec<NodeData>,
        items: &mut Vec<NodeHierarchyItem>,
    ) -> usize {
        let idx = nodes.len();
        nodes.push(spec.0.clone());
        items.push(hitem(parent, previous));
        let mut before: Option<usize> = None;
        for child in &spec.1 {
            let c = flatten(child, Some(idx), before, nodes, items);
            if let Some(b) = before {
                items[b].next_sibling = c + 1;
            }
            before = Some(c);
        }
        if let Some(last) = before {
            items[idx].last_child = last + 1;
        }
        idx
    }

    fn arenas(spec: &Spec) -> (Vec<NodeData>, Vec<NodeHierarchyItem>) {
        let (mut nodes, mut items) = (Vec::new(), Vec::new());
        flatten(spec, None, None, &mut nodes, &mut items);
        (nodes, items)
    }

    fn diff(old: &Spec, new: &Spec) -> DiffResult {
        diff_metered(old, new).0
    }

    /// [`diff`], and the steps its passes took.
    fn diff_metered(old: &Spec, new: &Spec) -> (DiffResult, ReconcileWork) {
        let (old_data, old_hierarchy) = arenas(old);
        let (new_data, new_hierarchy) = arenas(new);
        let mut work = ReconcileWork::default();
        let result = reconcile_dom_metered(
            &old_data,
            &new_data,
            &old_hierarchy,
            &new_hierarchy,
            &OrderedMap::default(),
            &OrderedMap::default(),
            DomId::ROOT_ID,
            Instant::now(),
            NodeIdentityConfig::default(),
            &mut work,
        );
        (result, work)
    }

    fn old_of(diff: &DiffResult, new_index: usize) -> Option<usize> {
        diff.node_moves
            .iter()
            .find(|m| m.new_node_id == NodeId::new(new_index))
            .map(|m| m.old_node_id.index())
    }

    fn div() -> NodeData {
        NodeData::create_div()
    }

    fn text(s: &str) -> NodeData {
        NodeData::create_text_do_not_use_without_block_level_wrapper(s)
    }

    /// A label as a map view builds it: a classed box around its text.
    fn label(i: usize) -> Spec {
        Spec(
            div().with_ids_and_classes(vec![IdOrClass::Class("t0".into())].into()),
            vec![Spec(text(&format!("label {i}")), Vec::new())],
        )
    }

    /// The structural tier (B3) still finds a text whose content and place both changed, under
    /// the old node its parent was matched to. Arenas: old `root(0) > text(1)`, new
    /// `root(0) > div(1), div(2), text(3)`. The new text has no positional twin (no old child at
    /// place 2), another content hash, the same structural hash: it is the old text.
    #[test]
    fn a_moved_and_edited_text_is_matched_by_its_structure_under_the_matched_parent() {
        let old = Spec(div(), vec![Spec(text("x"), Vec::new())]);
        let new = Spec(
            div(),
            vec![
                Spec(div(), Vec::new()),
                Spec(div(), Vec::new()),
                Spec(text("y"), Vec::new()),
            ],
        );
        let d = diff(&old, &new);
        assert_eq!(old_of(&d, 0), Some(0), "the roots are one node");
        assert_eq!(old_of(&d, 3), Some(1), "the text is the old text");
        assert_eq!(old_of(&d, 2), None, "a div is no text");
    }

    /// The gate: a node is not taken from under another parent. Old
    /// `root(0) > A(1, key 1) > text(2); B(3, key 2)`, new
    /// `root(0) > A(1, key 1); B(2, key 2) > div(3), text(4)`. The new text sits under B, the old
    /// one under A: no match, although their structural hashes are equal.
    #[test]
    fn the_shallow_tiers_take_no_node_from_under_another_parent() {
        let old = Spec(
            div(),
            vec![
                Spec(div().with_key(1_u64), vec![Spec(text("x"), Vec::new())]),
                Spec(div().with_key(2_u64), Vec::new()),
            ],
        );
        let new = Spec(
            div(),
            vec![
                Spec(div().with_key(1_u64), Vec::new()),
                Spec(
                    div().with_key(2_u64),
                    vec![Spec(div(), Vec::new()), Spec(text("y"), Vec::new())],
                ),
            ],
        );
        let d = diff(&old, &new);
        assert_eq!(old_of(&d, 1), Some(1), "A is A");
        assert_eq!(old_of(&d, 2), Some(3), "B is B");
        assert_eq!(old_of(&d, 4), None, "B's text is not A's");
    }

    /// Document order, and an old node is taken once: old `root(0) > text a(1), b(2), c(3)`, new
    /// `root(0) > div(1), div(2), div(3), text p(4), text q(5)`. No positional twin for p and q
    /// (places 3 and 4), so the structural tier hands them the first two old texts in order.
    #[test]
    fn the_shallow_tiers_hand_out_the_old_nodes_in_document_order_each_once() {
        let old = Spec(
            div(),
            vec![
                Spec(text("a"), Vec::new()),
                Spec(text("b"), Vec::new()),
                Spec(text("c"), Vec::new()),
            ],
        );
        let new = Spec(
            div(),
            vec![
                Spec(div(), Vec::new()),
                Spec(div(), Vec::new()),
                Spec(div(), Vec::new()),
                Spec(text("p"), Vec::new()),
                Spec(text("q"), Vec::new()),
            ],
        );
        let d = diff(&old, &new);
        assert_eq!(old_of(&d, 4), Some(1), "p is a");
        assert_eq!(old_of(&d, 5), Some(2), "q is b");
        let taken: Vec<usize> = d.node_moves.iter().map(|m| m.old_node_id.index()).collect();
        let mut once = taken.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), taken.len(), "no old node is two new nodes");
    }

    /// The animation keys of a rebuild's matched nodes (`anim_keys_for_moves`, every rebuild of
    /// the root): the keys the per-node function gives, in a number of steps linear in the
    /// children of one parent. One per-node walk per move counts every earlier sibling: k^2 / 2.
    #[test]
    fn the_animation_keys_of_a_rebuild_take_a_step_per_node() {
        let run = |k: usize| {
            let spec = Spec(div(), (0..k).map(|_| Spec(div(), Vec::new())).collect());
            let (nodes, items) = arenas(&spec);
            let moves: Vec<NodeMove> = (0..nodes.len())
                .map(|i| NodeMove {
                    old_node_id: NodeId::new(i),
                    new_node_id: NodeId::new(i),
                })
                .collect();
            let mut work = 0;
            let keys = crate::animation::anim_keys_for_moves_metered(
                &moves,
                &nodes,
                &items,
                NodeIdentityConfig::default(),
                &mut work,
            );
            (keys, nodes, items, work)
        };
        let (keys, nodes, items, small) = run(500);
        assert_eq!(keys.len(), 501);
        for (key, node) in &keys {
            let one = calculate_reconciliation_key(
                &nodes,
                &items,
                *node,
                NodeIdentityConfig::default(),
            );
            assert_eq!(key.0, one, "the key of node {node:?}");
        }
        let (_, _, _, large) = run(2_000);
        assert!(small >= 500, "harness: the steps were counted ({small})");
        assert!(
            large <= small * 5,
            "four times the children took {large} steps for {small}: more than linear"
        );
    }

    /// A label as a map view places it: `left`, `top` and a rotation of its own.
    fn placed(left: &str, top: &str, transform: &str, more: &str) -> NodeData {
        NodeData::create_div().with_css(&format!(
            "position: absolute; left: {left}; top: {top}; transform: {transform}; {more}"
        ))
    }

    fn change(old: &NodeData, new: &NodeData) -> NodeChangeSet {
        NodeDataFingerprint::compute(old, None).diff(&NodeDataFingerprint::compute(new, None))
    }

    /// Which inline declarations differ decides how far the change reaches (the table in
    /// `audit/A3-window.md`, "The inline style of a node, by reach"):
    /// another rotation alone is paint, another place alone is its own flag (a layout change
    /// that names itself), anything else - and a transform that comes or goes - is layout.
    #[test]
    fn an_inline_style_change_is_classified_by_the_declarations_that_differ() {
        let base = placed("10px", "20px", "rotate(10deg)", "");

        // Another rotation: the same boxes, another matrix.
        let turned = change(&base, &placed("10px", "20px", "rotate(25deg)", ""));
        assert!(turned.contains(NodeChangeSet::INLINE_STYLE_PAINT), "{turned:?}");
        assert!(!turned.needs_layout(), "a rotation lays nothing out: {turned:?}");
        assert!(turned.needs_paint());

        // Another place: the box is placed again, named as such.
        let moved = change(&base, &placed("30px", "20px", "rotate(10deg)", ""));
        assert!(moved.contains(NodeChangeSet::INLINE_STYLE_INSETS), "{moved:?}");
        assert!(!moved.contains(NodeChangeSet::INLINE_STYLE_LAYOUT), "{moved:?}");
        assert!(moved.needs_layout(), "an inset is still a layout change");

        // Another place and another rotation: the place decides.
        let both = change(&base, &placed("30px", "40px", "rotate(25deg)", ""));
        assert!(both.contains(NodeChangeSet::INLINE_STYLE_INSETS), "{both:?}");
        assert!(!both.contains(NodeChangeSet::INLINE_STYLE_LAYOUT), "{both:?}");

        // Anything else changes the layout as before.
        let wider = change(
            &placed("10px", "20px", "rotate(10deg)", "width: 50px;"),
            &placed("10px", "20px", "rotate(10deg)", "width: 60px;"),
        );
        assert!(wider.contains(NodeChangeSet::INLINE_STYLE_LAYOUT), "{wider:?}");

        // A transform that comes or goes makes or unmakes a containing block: layout.
        let plain = NodeData::create_div().with_css("position: absolute; left: 10px; top: 20px;");
        let appeared = change(&plain, &base);
        assert!(appeared.contains(NodeChangeSet::INLINE_STYLE_LAYOUT), "{appeared:?}");
        let gone = change(&base, &plain);
        assert!(gone.contains(NodeChangeSet::INLINE_STYLE_LAYOUT), "{gone:?}");

        // An inset that comes or goes is another set of declarations: layout.
        let unplaced = NodeData::create_div().with_css("position: absolute; top: 20px;");
        let placed_now = change(&unplaced, &plain);
        assert!(placed_now.contains(NodeChangeSet::INLINE_STYLE_LAYOUT), "{placed_now:?}");

        // The same style: nothing.
        let same = change(&base, &placed("10px", "20px", "rotate(10deg)", ""));
        assert!(same.is_empty(), "{same:?}");
    }

    /// Opacity is a value of the display list as a transform is.
    #[test]
    fn an_inline_opacity_change_alone_is_paint() {
        let faded = change(
            &NodeData::create_div().with_css("width: 10px; opacity: 0.4;"),
            &NodeData::create_div().with_css("width: 10px; opacity: 0.8;"),
        );
        assert!(faded.contains(NodeChangeSet::INLINE_STYLE_PAINT), "{faded:?}");
        assert!(!faded.needs_layout(), "{faded:?}");
    }

    /// THE CONDITION of `INLINE_STYLE_PAINT` (coordinator's ruling, 2026-11-21), first half: a
    /// change of the VALUE of an inline `transform` / `opacity` while the property stays
    /// present is paint - the display list binds both by key, no box moves.
    #[test]
    fn a_transform_or_opacity_value_that_changes_while_the_property_stays_is_paint() {
        for (old, new) in [
            ("transform: rotate(10deg);", "transform: rotate(80deg);"),
            ("transform: rotate(10deg);", "transform: translate(5px, 7px);"),
            ("opacity: 0.4;", "opacity: 0.9;"),
            ("opacity: 1;", "opacity: 0.5;"),
            ("transform: rotate(10deg); opacity: 0.4;", "transform: rotate(20deg); opacity: 0.6;"),
        ] {
            let set = change(
                &NodeData::create_div().with_css(&format!("width: 10px; {old}")),
                &NodeData::create_div().with_css(&format!("width: 10px; {new}")),
            );
            assert!(
                set.contains(NodeChangeSet::INLINE_STYLE_PAINT) && !set.needs_layout(),
                "`{old}` -> `{new}` is a value: {set:?}"
            );
        }
    }

    /// Second half: a `transform` or an `opacity` that COMES or GOES (and anything else that
    /// makes a stacking context or a reference frame) changes the structure of the display
    /// list and, for a transform, the containing block of positioned descendants
    /// (`scroll_chain.rs`): never paint alone. Here it is a layout change, which rebuilds the
    /// node's box and its part of the list.
    #[test]
    fn a_transform_or_opacity_that_comes_or_goes_is_not_paint() {
        for (old, new) in [
            ("", "transform: rotate(10deg);"),
            ("transform: rotate(10deg);", ""),
            ("transform: none;", "transform: rotate(10deg);"),
            ("transform: rotate(10deg);", "transform: none;"),
            ("", "opacity: 0.5;"),
            ("opacity: 0.5;", ""),
            ("position: relative; z-index: 1;", "position: relative; z-index: 2;"),
            ("position: static;", "position: relative;"),
        ] {
            let set = change(
                &NodeData::create_div().with_css(&format!("width: 10px; {old}")),
                &NodeData::create_div().with_css(&format!("width: 10px; {new}")),
            );
            assert!(
                set.contains(NodeChangeSet::INLINE_STYLE_LAYOUT) && set.needs_layout(),
                "`{old}` -> `{new}` is not a value alone: {set:?}"
            );
            assert!(
                !set.contains(NodeChangeSet::INLINE_STYLE_PAINT),
                "`{old}` -> `{new}` must not be classified as paint: {set:?}"
            );
        }
    }

    /// A view that grows: `k` labels under one parent become `2k`, while `k` labels under a
    /// second parent go. The `k` new labels without a positional twin (2k nodes with their texts)
    /// reach the shallow tiers; the old labels of the second parent (2k nodes) are what is left
    /// to claim, under a parent that does not agree. The tiers used to walk the whole queue of
    /// the structural hash (every old label, every old text) once per new node: (2k)(2k) steps.
    /// Indexed by (hash, parent) they take a step per old node left and per queue entry popped.
    #[test]
    fn the_shallow_tiers_take_a_step_per_node_when_a_view_grows() {
        let work = |k: usize| {
            let old = Spec(
                div(),
                vec![
                    Spec(div().with_key(1_u64), (0..k).map(label).collect()),
                    Spec(div().with_key(2_u64), (0..k).map(|i| label(k + i)).collect()),
                ],
            );
            let new = Spec(
                div(),
                vec![Spec(
                    div().with_key(1_u64),
                    (0..2 * k).map(|i| label(10 * k + i)).collect(),
                )],
            );
            let (d, work) = diff_metered(&old, &new);
            // The root, the keyed parent and the k labels (2k nodes) with a positional twin.
            assert_eq!(d.node_moves.len(), 2 + 2 * k, "harness: who is matched");
            work.shallow
        };
        let (small, large) = (work(300), work(1_200));
        assert!(small >= 600, "harness: the steps were counted ({small})");
        assert!(
            large <= small * 6,
            "four times the nodes took {large} steps for {small}: more than linear"
        );
    }

    // --- A3-window-13: the subtree pass (A2) of `reconcile_dom` -----------------------------

    fn leaf(s: &str) -> Spec {
        Spec(text(s), Vec::new())
    }

    /// The subtree pass takes a moved node from ITS container, in whatever order the
    /// containers come and whatever stands in front of it. Old arena
    /// `root(0) > x key 7 (1); A(2) > x(3), a(4); B(5) > x(6), b(7); C(8) > x(9), c(10)`, new
    /// arena `root(0) > x key 7 (1); C(2) > c2(3), x(4); B(5) > b2(6), x(7); A(8) > a2(9), x(10)`
    /// (A, B, C keyed 1, 2, 3). Four old nodes hash as the text `x`: the keyed one in front,
    /// which the key pass (A1) consumes, and one under each row. The rows come in reverse
    /// order and `x` stands at another place in its row, so nothing but its subtree and its
    /// container says which `x` it is: by its place it would be the row's other text.
    #[test]
    fn the_subtree_pass_takes_a_moved_node_from_its_own_container_in_any_order() {
        let old = Spec(
            div(),
            vec![
                Spec(text("x").with_key(7_u64), Vec::new()),
                Spec(div().with_key(1_u64), vec![leaf("x"), leaf("a")]),
                Spec(div().with_key(2_u64), vec![leaf("x"), leaf("b")]),
                Spec(div().with_key(3_u64), vec![leaf("x"), leaf("c")]),
            ],
        );
        let new = Spec(
            div(),
            vec![
                Spec(text("x").with_key(7_u64), Vec::new()),
                Spec(div().with_key(3_u64), vec![leaf("c2"), leaf("x")]),
                Spec(div().with_key(2_u64), vec![leaf("b2"), leaf("x")]),
                Spec(div().with_key(1_u64), vec![leaf("a2"), leaf("x")]),
            ],
        );
        let d = diff(&old, &new);
        assert_eq!(old_of(&d, 1), Some(1), "the keyed x is the keyed x");
        assert_eq!(old_of(&d, 2), Some(8), "C is C");
        assert_eq!(old_of(&d, 4), Some(9), "C's x is C's x, not the first x of the document");
        assert_eq!(old_of(&d, 7), Some(6), "B's x is B's x");
        assert_eq!(old_of(&d, 10), Some(3), "A's x is A's x");
        let taken: Vec<usize> = d.node_moves.iter().map(|m| m.old_node_id.index()).collect();
        let mut once = taken.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), taken.len(), "no old node is two new nodes");
    }

    /// An old node the key pass (A1) consumed is not handed out again. Old arena
    /// `root(0) > K(1, key 1) > x key 7 (2)`, new arena
    /// `root(0) > K(1, key 1) > x(2); x key 7 (3)`. The keyed `x` left K and is the old keyed
    /// `x`; the keyless `x` that stands in K now has the subtree and the container of that
    /// old node, which is the only entry of its queue, and consumed: it is a new node.
    #[test]
    fn the_subtree_pass_takes_no_node_the_key_pass_consumed() {
        let old = Spec(
            div(),
            vec![Spec(
                div().with_key(1_u64),
                vec![Spec(text("x").with_key(7_u64), Vec::new())],
            )],
        );
        let new = Spec(
            div(),
            vec![
                Spec(div().with_key(1_u64), vec![leaf("x")]),
                Spec(text("x").with_key(7_u64), Vec::new()),
            ],
        );
        let d = diff(&old, &new);
        assert_eq!(old_of(&d, 1), Some(1), "K is K");
        assert_eq!(old_of(&d, 3), Some(2), "the keyed x is the keyed x");
        assert_eq!(old_of(&d, 2), None, "the keyless x is not the node the key consumed");
    }

    /// A row under a key of its own, around the same cell in every row.
    fn keyed_row(i: usize) -> Spec {
        Spec(div().with_key(i as u64), vec![leaf("x")])
    }

    /// `k` keyed rows with the same cell each, in reverse order: the cells are `k` equal
    /// subtrees in `k` containers. One queue per subtree hash held all of them, and each new
    /// cell searched it for the one of its row - the last of those left: k^2 / 2 entries
    /// looked at. Keyed by the container too, the pass takes a step per old node indexed and
    /// per queue entry popped.
    #[test]
    fn the_subtree_pass_takes_a_step_per_node_when_the_rows_come_in_another_order() {
        let work = |k: usize| {
            let old = Spec(div(), (0..k).map(keyed_row).collect());
            let new = Spec(div(), (0..k).rev().map(keyed_row).collect());
            let (d, work) = diff_metered(&old, &new);
            assert_eq!(d.node_moves.len(), 1 + 2 * k, "harness: every node is matched");
            assert_eq!(old_of(&d, 2), Some(2 * k), "harness: the first cell is the last row's");
            work.subtree
        };
        let (small, large) = (work(300), work(1_200));
        assert!(small >= 300, "harness: the steps were counted ({small})");
        assert!(
            large < small * 6,
            "four times the rows took {large} steps for {small}: more than linear"
        );
    }

    // --- A3-window-12: the merges of `transfer_states` --------------------------------------

    #[allow(dead_code)]
    struct RowState(u32);

    /// A widget that keeps its persistent state: the old dataset wins the merge.
    extern "C" fn keep_old(_new_data: RefAny, old_data: RefAny) -> RefAny {
        old_data
    }

    /// A widget whose fresh state wins the merge.
    extern "C" fn keep_new(new_data: RefAny, _old_data: RefAny) -> RefAny {
        new_data
    }

    /// The allocation a `RefAny` shares with its clones.
    fn at(refany: &RefAny) -> usize {
        refany.sharing_info.ptr as usize
    }

    /// `node` with a clone of `dataset` as its dataset, merged by `merge`.
    fn stateful(
        mut node: NodeData,
        dataset: &RefAny,
        merge: crate::dom::DatasetMergeCallbackType,
    ) -> NodeData {
        node.set_dataset(crate::refany::OptionRefAny::Some(dataset.clone()));
        node.set_merge_callback(merge);
        node
    }

    /// `node` with one more handler, whose data is a clone of `data`.
    fn listening(mut node: NodeData, data: &RefAny) -> NodeData {
        node.add_callback(
            EventFilter::Component(ComponentEventFilter::Selected),
            data.clone(),
            crate::callbacks::CoreCallback {
                cb: 0_usize,
                ctx: crate::refany::OptionRefAny::None,
            },
        );
        node
    }

    fn dataset_at(node: &NodeData) -> Option<usize> {
        node.get_dataset().map(at)
    }

    fn handlers_at(node: &NodeData) -> Vec<usize> {
        node.get_callbacks()
            .iter()
            .map(|handler| at(&handler.refany))
            .collect()
    }

    /// Where the data of the callback that draws `node`'s image lives, if one does.
    fn image_data_at(node: &NodeData) -> Option<usize> {
        let image = node.get_image_ref_cloned()?;
        match image.get_data() {
            crate::resources::DecodedImage::Callback(callback) => Some(at(&callback.refany)),
            _ => None,
        }
    }

    /// Every node is the node that stood at its place.
    fn in_place(nodes: usize) -> Vec<NodeMove> {
        (0..nodes)
            .map(|i| NodeMove {
                old_node_id: NodeId::new(i),
                new_node_id: NodeId::new(i),
            })
            .collect()
    }

    /// `rows` nodes that share ONE fresh dataset, each merged with a persistent dataset of its
    /// own (the old one wins), and after them an observer: a node with a handler on the fresh
    /// dataset and a handler on a dataset no merge touches. Returns the new arena after the
    /// merges, the persistent datasets, the fresh one, the observer's own one, and what
    /// `transfer_states` handed back.
    fn chained_merges(
        rows: usize,
    ) -> (
        Vec<NodeData>,
        Vec<RefAny>,
        RefAny,
        RefAny,
        crate::refany::Repointing,
    ) {
        let fresh = RefAny::new(RowState(0));
        let own = RefAny::new(RowState(1));
        let persistent: Vec<RefAny> = (0..rows).map(|_| RefAny::new(RowState(2))).collect();
        let mut new: Vec<NodeData> = (0..rows)
            .map(|_| stateful(div(), &fresh, keep_old))
            .collect();
        new.push(listening(listening(div(), &fresh), &own));
        let mut old: Vec<NodeData> = persistent
            .iter()
            .map(|dataset| stateful(div(), dataset, keep_old))
            .collect();
        old.push(div());
        let repointing = transfer_states(&mut old, &mut new, &in_place(rows + 1));
        (new, persistent, fresh, own, repointing)
    }

    /// The merges of one rebuild run in order, and each sees what the ones before it left.
    /// Four rows share one fresh dataset; each merges it with a persistent dataset of its own
    /// and keeps that. The first merge points every clone of the fresh dataset at its
    /// persistent one - the datasets of the rows after it too, so the second merge drops what
    /// the first kept, the third what the second kept: every row ends on the LAST row's
    /// persistent dataset, and so does a handler on another node that held the fresh one.
    /// (The first merge walks the arena, the second builds the index, the third and the fourth
    /// read lists the merges before them moved.)
    #[test]
    fn a_merge_sees_what_the_merges_before_it_repointed() {
        let (new, persistent, fresh, own, repointing) = chained_merges(4);
        let last = at(&persistent[3]);
        for (row, node) in new.iter().take(4).enumerate() {
            assert_eq!(
                dataset_at(node),
                Some(last),
                "row {row} holds the dataset the last merge kept"
            );
        }
        assert_eq!(
            handlers_at(&new[4]),
            vec![last, at(&own)],
            "the observer's handler on the fresh dataset follows every merge, its other one none"
        );
        // What the rebuild hands back for the holders outside the arena (timers, threads)
        // leads from the fresh dataset to the same one.
        let mut outside = fresh.clone();
        repointing.repoint(&mut outside);
        assert_eq!(at(&outside), last, "a clone outside the arena follows the chain");
    }

    /// The clones of the dataset a merge kept are made in the order of the arena, as the walk
    /// over the whole arena made them: a clone's `instance_id` is the number of clones at its
    /// making, so after the last merge of the chain it rises with the node's place.
    #[test]
    fn the_clones_of_a_kept_dataset_are_made_in_the_order_of_the_arena() {
        let (new, ..) = chained_merges(4);
        let made: Vec<u64> = new
            .iter()
            .take(3)
            .map(|node| node.get_dataset().map_or(0, |dataset| dataset.instance_id))
            .collect();
        let observer = new[4]
            .get_callbacks()
            .iter()
            .next()
            .map_or(0, |handler| handler.refany.instance_id);
        assert!(
            made[0] < made[1] && made[1] < made[2] && made[2] < observer,
            "rows 0, 1, 2 and the observer were repointed in that order: {made:?}, {observer}"
        );
    }

    /// A merge carries the old node's image into a node that was rebuilt with a placeholder
    /// (`transfer_states`, 3b), and the data of that image's callback is a clone of the OLD
    /// dataset. When the merge keeps the fresh dataset, the carried data follows like every
    /// other clone of the dropped one. Here it is the third merge of the rebuild, which reads
    /// the index, and the image came into the node after the index was built: the node of a
    /// merge is entered again before the lists are read.
    #[test]
    fn an_image_a_merge_carried_over_follows_that_merge_when_the_index_is_read() {
        use crate::resources::{ImageRef, RawImageFormat};

        let fresh: Vec<RefAny> = (0..3).map(|_| RefAny::new(RowState(0))).collect();
        let persistent: Vec<RefAny> = (0..3).map(|_| RefAny::new(RowState(1))).collect();
        let placeholder =
            ImageRef::null_image(1, 1, RawImageFormat::BGRA8, b"placeholder".to_vec());
        let live = ImageRef::callback(0_usize, persistent[2].clone());
        let mut new = vec![
            listening(stateful(div(), &fresh[0], keep_old), &fresh[0]),
            listening(stateful(div(), &fresh[1], keep_old), &fresh[1]),
            stateful(NodeData::create_image(placeholder), &fresh[2], keep_new),
        ];
        let mut old = vec![
            stateful(div(), &persistent[0], keep_old),
            stateful(div(), &persistent[1], keep_old),
            stateful(NodeData::create_image(live), &persistent[2], keep_new),
        ];
        transfer_states(&mut old, &mut new, &in_place(3));

        for row in 0..2 {
            assert_eq!(
                dataset_at(&new[row]),
                Some(at(&persistent[row])),
                "harness: row {row} kept its old dataset"
            );
            assert_eq!(
                handlers_at(&new[row]),
                vec![at(&persistent[row])],
                "harness: row {row}'s handler follows its dataset"
            );
        }
        assert_eq!(
            dataset_at(&new[2]),
            Some(at(&fresh[2])),
            "the fresh dataset wins the third merge"
        );
        assert_eq!(
            image_data_at(&new[2]),
            Some(at(&fresh[2])),
            "the carried image draws from the dataset the merge kept, not from the dropped one"
        );
    }

    /// A list of stateful rows, each with a dataset of its own, a handler on it and a merge
    /// that keeps the old one. Every merge used to walk the whole new arena for the clones of
    /// the dataset it dropped: rows^2 node visits. Now the first merge walks it, the second
    /// builds the index, and every merge after that visits the nodes listed for what it
    /// dropped: about four visits a row.
    #[test]
    fn the_merges_of_a_rebuild_take_a_step_per_node() {
        let work = |rows: usize| {
            let fresh: Vec<RefAny> = (0..rows).map(|_| RefAny::new(RowState(0))).collect();
            let persistent: Vec<RefAny> = (0..rows).map(|_| RefAny::new(RowState(1))).collect();
            let mut new: Vec<NodeData> = fresh
                .iter()
                .map(|dataset| listening(stateful(div(), dataset, keep_old), dataset))
                .collect();
            let mut old: Vec<NodeData> = persistent
                .iter()
                .map(|dataset| stateful(div(), dataset, keep_old))
                .collect();
            let repointing = transfer_states(&mut old, &mut new, &in_place(rows));
            let visits = repointing.visits.get() as usize;
            for (row, node) in new.iter().enumerate() {
                assert_eq!(
                    dataset_at(node),
                    Some(at(&persistent[row])),
                    "harness: row {row} kept its old dataset"
                );
                assert_eq!(
                    handlers_at(node),
                    vec![at(&persistent[row])],
                    "harness: row {row}'s handler follows its dataset"
                );
            }
            visits
        };
        let (small, large) = (work(100), work(400));
        assert!(small > 0, "harness: the visits were counted");
        assert!(
            large < small * 6,
            "four times the rows took {large} node visits for {small}: more than linear"
        );
    }

    // -- A3-window-47: the fingerprints of two builds name the texts that changed --------------

    /// `body > div.{class} > [span > text]*`, the text `i` having the handler-free text `texts[i]`.
    fn texts_page(class: &'static str, texts: &[&'static str]) -> crate::dom::Dom {
        use crate::dom::Dom;
        let mut row = Dom::create_div().with_class(class.into());
        for text in texts {
            row = row.with_child(Dom::create_span_with_text(*text));
        }
        Dom::create_body().with_child(row)
    }

    fn changed_texts(old: &crate::dom::Dom, new: &crate::dom::Dom) -> Option<Vec<usize>> {
        texts_alone_changed(&fingerprint_dom(old).0, &fingerprint_dom(new).0)
    }

    /// Pre-order: body 0, div 1, then per text a span (2, 4, 6) and its text (3, 5, 7).
    #[test]
    fn a_rebuild_that_changed_texts_names_those_texts() {
        let old = texts_page("row", &["one", "two", "three"]);
        assert_eq!(changed_texts(&old, &texts_page("row", &["one", "two", "three"])), None, "alike");
        assert_eq!(
            changed_texts(&old, &texts_page("row", &["one", "2", "three"])),
            Some(vec![5]),
            "the second text"
        );
        assert_eq!(
            changed_texts(&old, &texts_page("row", &["1", "two", "3"])),
            Some(vec![3, 7]),
            "the first and the third, ascending"
        );
    }

    /// Anything beside a text's characters is not this function's to answer: a class, a node
    /// more, a text that became empty (a rule may ask `:empty`).
    #[test]
    fn a_rebuild_that_changed_more_than_texts_is_not_a_change_of_texts() {
        let old = texts_page("row", &["one", "two", "three"]);
        assert_eq!(changed_texts(&old, &texts_page("wide", &["one", "two", "three"])), None);
        assert_eq!(changed_texts(&old, &texts_page("wide", &["one", "2", "three"])), None);
        assert_eq!(changed_texts(&old, &texts_page("row", &["one", "two", "three", "4"])), None);
        assert_eq!(changed_texts(&old, &texts_page("row", &["one", "", "three"])), None);
        // An inline style on a node, with a text changed beside it.
        let styled = {
            use crate::dom::Dom;
            Dom::create_body().with_child(
                Dom::create_div()
                    .with_class("row".into())
                    .with_css("width: 10px;")
                    .with_child(Dom::create_span_with_text("1"))
                    .with_child(Dom::create_span_with_text("two"))
                    .with_child(Dom::create_span_with_text("three")),
            )
        };
        assert_eq!(changed_texts(&old, &styled), None, "a style moved too");
    }

    /// The texts are written onto the kept arena by the same numbering, and only where both
    /// builds hold a text without a handler.
    #[test]
    fn the_changed_texts_are_written_onto_the_kept_arena() {
        let text = |value: &'static str| {
            NodeData::create_text_do_not_use_without_block_level_wrapper(value)
        };
        let fresh = texts_page("row", &["one", "2", "3"]);
        let changed = [5usize, 7];
        assert_eq!(nodes_at(&fresh, &changed).len(), 2);
        assert_eq!(nodes_at(&fresh, &[5, 99]).len(), 1, "an index past the tree names no node");

        // The kept arena in the fingerprint's order: body, div, (span, text) x 3.
        let mut kept = vec![
            NodeData::create_body(),
            NodeData::create_div(),
            NodeData::create_div(),
            text("one"),
            NodeData::create_div(),
            text("two"),
            NodeData::create_div(),
            text("three"),
        ];
        assert!(fresh_texts_are_adoptable(&kept, &fresh, &changed));
        adopt_fresh_texts(&mut kept, &fresh, &changed);
        assert_eq!(kept[3], text("one"), "a text the rebuild did not name");
        assert_eq!(kept[5], text("2"));
        assert_eq!(kept[7], text("3"));

        // Index 4 holds no text in either build: nothing is written for it.
        assert!(!fresh_texts_are_adoptable(&kept, &fresh, &[4]));
    }
}

// -- diff first: the nodes a rebuild changed where they stand -------------------------------------
mod audit_diff_first_tests {
    use super::*;
    use crate::{
        callbacks::CoreCallback,
        dom::{DatasetMergeCallbackType, Dom, NodeData},
        refany::OptionRefAny,
    };

    /// `span.{class}` with `style` as the node's OWN style (none for an empty string):
    /// `NodeData::set_css`. Not `Dom::with_css`, which hangs a scoped SHEET on the node: the
    /// fingerprints list that under `sheets`, and a rebuild that changed one is no change of
    /// nodes where they stand (`same_tree_changes` answers `None` for it, the window then
    /// reconciles the rebuild or takes the full path). The first fixture built its "inline
    /// style" with `Dom::with_css` and so asked the wrong question in four tests.
    fn span(class: &'static str, style: &'static str) -> Dom {
        let mut node = NodeData::create_node(NodeType::Span);
        if !style.is_empty() {
            node.set_css(style);
        }
        Dom::create_from_data(node).with_class(class.into())
    }

    /// `body > div.{class} > [span.{cell} > text]*`, each span with the inline style `styles[i]`
    /// of its own ([`span`]; none for an empty string).
    fn page(class: &'static str, cells: &[(&'static str, &'static str, &'static str)]) -> Dom {
        let mut row = Dom::create_div().with_class(class.into());
        for (cell, style, text) in cells {
            row = row.with_child(span(cell, style).with_child(
                Dom::create_text_do_not_use_without_block_level_wrapper(*text),
            ));
        }
        Dom::create_body().with_child(row)
    }

    /// The nodes of `dom` in the fingerprints' order: what the window's arena holds.
    fn arena(dom: &Dom) -> Vec<NodeData> {
        fn walk(dom: &Dom, out: &mut Vec<NodeData>) {
            out.push(dom.root.clone());
            for child in dom.children.as_ref() {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(dom, &mut out);
        out
    }

    fn changes(old: &Dom, new: &Dom) -> Option<Vec<usize>> {
        same_tree_changes(&fingerprint_dom(old).0, &fingerprint_dom(new).0)
    }

    const CELLS: [(&str, &str, &str); 3] =
        [("a", "", "one"), ("b", "left: 4px;", "two"), ("c", "", "three")];

    /// Pre-order: body 0, div 1, then per cell a span (2, 4, 6) and its text (3, 5, 7).
    #[test]
    fn the_subtree_sizes_are_the_tree() {
        let fp = fingerprint_dom(&page("row", &CELLS)).0;
        assert_eq!(fp.subtree_len, vec![8, 7, 2, 1, 2, 1, 2, 1]);
        assert!(fp.sheets.is_empty(), "an inline style is no attached sheet");
    }

    /// A class, an inline style and a text changed where they stand are named, ascending; an
    /// identical rebuild names nothing.
    #[test]
    fn a_rebuild_that_kept_the_tree_names_the_nodes_it_changed() {
        let old = page("row", &CELLS);
        assert_eq!(changes(&old, &page("row", &CELLS)), None, "alike");
        assert_eq!(changes(&old, &page("wide", &CELLS)), Some(vec![1]), "the row's class");
        let moved = [("a", "", "one"), ("b", "left: 9px;", "two"), ("c", "", "three")];
        assert_eq!(changes(&old, &page("row", &moved)), Some(vec![4]), "the second span's style");
        let several = [("x", "", "one"), ("b", "left: 4px;", "2"), ("c", "top: 1px;", "three")];
        assert_eq!(
            changes(&old, &page("row", &several)),
            Some(vec![2, 5, 6]),
            "a class, a text and a style that came"
        );
    }

    /// A node more or less, a node moved to another parent and a sheet that changed are not
    /// changes of nodes where they stand.
    #[test]
    fn a_rebuild_that_changed_the_tree_or_a_sheet_is_not_named() {
        let old = page("row", &CELLS);
        assert_eq!(changes(&old, &page("row", &CELLS[..2])), None, "a cell less");
        // The same nodes in pre-order, another tree: the third span under the second.
        let nested = Dom::create_body().with_child(
            Dom::create_div()
                .with_class("row".into())
                .with_child(
                    span("a", "")
                        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("one")),
                )
                .with_child(
                    span("b", "left: 4px;")
                        .with_child(Dom::create_text_do_not_use_without_block_level_wrapper("two"))
                        .with_child(
                            span("c", "").with_child(
                                Dom::create_text_do_not_use_without_block_level_wrapper("three"),
                            ),
                        ),
                ),
        );
        // No sheet in either (the premise of this case: the TREE is what differs).
        assert!(fingerprint_dom(&nested).0.sheets.is_empty(), "premise: no sheet is attached");
        assert_eq!(changes(&old, &nested), None, "another tree of as many nodes");

        let sheet = |rule: &str| {
            page("row", &CELLS).with_component_css(azul_css::css::Css::from_string(rule.into()))
        };
        let (red, blue) = (sheet(".a { color: red; }"), sheet(".a { color: blue; }"));
        assert_eq!(fingerprint_dom(&red).0.sheets.len(), 1, "premise: the sheet is listed");
        assert_eq!(changes(&red, &blue), None, "a sheet changed");
        assert_eq!(changes(&old, &red), None, "a sheet came");
        assert_eq!(changes(&red, &sheet(".a { color: red; }")), None, "the same sheet: alike");

        // `Dom::with_css` hangs such a sheet on its node (scoped to it): it is listed, and a
        // rebuild that changed it is not named either. It is not lost: the fingerprints
        // differ (`style` and `sheets`), so the rebuild is no identical one and no change of
        // texts alone, and the window styles it with the new sheet (dll: the equality walks
        // change a row's `with_css`).
        let hung = |style: &str| Dom::create_body().with_child(Dom::create_div().with_css(style));
        let (four, nine) = (fingerprint_dom(&hung("left: 4px;")).0, fingerprint_dom(&hung("left: 9px;")).0);
        assert_eq!(four.sheets.len(), 1, "`Dom::with_css` is a sheet on the node");
        assert_ne!(four, nine, "a changed `with_css` is a changed build");
        assert_eq!(same_tree_changes(&four, &nine), None, "a `with_css` sheet changed");
        assert_eq!(texts_alone_changed(&four, &nine), None, "and it is no change of texts");
    }

    /// The changed nodes are written onto the kept arena whole; every other node stays the
    /// object it was.
    #[test]
    fn the_changed_nodes_are_written_onto_the_kept_arena() {
        let old = page("row", &CELLS);
        let fresh = page(
            "wide",
            &[("a", "", "one"), ("b", "left: 9px;", "two"), ("c", "", "3")],
        );
        let changed = changes(&old, &fresh).expect("three nodes changed");
        assert_eq!(changed, vec![1, 4, 7]);
        let mut kept = arena(&old);
        let identity = NodeIdentityConfig::default();
        assert!(changed_nodes_are_adoptable(&kept, &fresh, &changed, identity));
        let before = adopt_changed_nodes(&mut kept, &fresh, &changed);
        assert_eq!(before.iter().map(|(index, _)| *index).collect::<Vec<_>>(), vec![1, 4, 7]);
        assert!(before[0].1.has_class("row"), "the node that stood there is handed back");
        assert_eq!(kept, arena(&fresh), "the arena reads as the fresh build's");
    }

    extern "C" fn keep_old(_new: RefAny, old: RefAny) -> RefAny {
        old
    }

    /// A changed node keeps what the payload pass merged onto the node before it: its dataset
    /// (the state of the build before, through its merge callback) and the fresh handlers.
    #[test]
    fn a_changed_node_keeps_the_state_its_merge_callback_kept() {
        let widget = |class: &'static str, state: u32| {
            let mut node = NodeData::create_div()
                .with_dataset(OptionRefAny::Some(RefAny::new(state)));
            node.set_merge_callback(keep_old as DatasetMergeCallbackType);
            node.add_callback(
                EventFilter::Hover(crate::events::HoverEventFilter::MouseEnter),
                RefAny::new(0u8),
                CoreCallback {
                    cb: 0,
                    ctx: OptionRefAny::None,
                },
            );
            Dom::create_body().with_child(Dom::create_from_data(node).with_class(class.into()))
        };
        let (old, fresh) = (widget("closed", 7), widget("open", 8));
        let (fp_old, _) = fingerprint_dom(&old);
        let (fp_new, transfers) = fingerprint_dom(&fresh);
        let changed = same_tree_changes(&fp_old, &fp_new).expect("the class changed");
        assert_eq!(changed, vec![1]);

        let mut kept = arena(&old);
        assert!(changed_nodes_are_adoptable(&kept, &fresh, &changed, NodeIdentityConfig::default()));
        let _ = adopt_fresh_payloads(&mut kept, &transfers);
        let _ = adopt_changed_nodes(&mut kept, &fresh, &changed);
        assert!(kept[1].has_class("open"), "the fresh node's class");
        let mut state = kept[1].get_dataset().cloned().expect("a dataset");
        assert_eq!(
            state.downcast_ref::<u32>().map(|value| *value),
            Some(7),
            "the state of the build before, as the merge callback kept it"
        );
        assert_eq!(kept[1].get_callbacks().as_ref().len(), 1, "the handler is the fresh build's");
    }

    /// What a full rebuild does for a pair beyond styling it keeps the write off.
    #[test]
    fn a_node_that_is_another_node_or_needs_the_reconciliation_is_not_adoptable() {
        let identity = NodeIdentityConfig::default();
        let adoptable = |old: &Dom, fresh: &Dom, identity: NodeIdentityConfig| {
            let changed = changes(old, fresh).expect("premise: the same tree, a node changed");
            changed_nodes_are_adoptable(&arena(old), fresh, &changed, identity)
        };
        let leaf = |node: NodeData| Dom::create_body().with_child(Dom::create_from_data(node));
        let div = |class: &'static str| NodeData::create_div().with_ids_and_classes(
            vec![IdOrClass::Class(class.into())].into(),
        );

        assert!(adoptable(&leaf(div("a")), &leaf(div("b")), identity), "premise: a class");
        // Another type at the same place is another node.
        assert!(!adoptable(
            &leaf(div("a")),
            &leaf(NodeData::create_node(NodeType::P).with_ids_and_classes(
                vec![IdOrClass::Class("a".into())].into()
            )),
            identity
        ));
        // Another key is another node.
        assert!(!adoptable(&leaf(div("a").with_key(1u32)), &leaf(div("a").with_key(2u32)), identity));
        // A class change remounts where the app says so.
        let remounting = NodeIdentityConfig {
            class_change_remounts: true,
            ..NodeIdentityConfig::default()
        };
        assert!(!adoptable(&leaf(div("a")), &leaf(div("b")), remounting));
        // An `Updated` handler is told by the reconciliation.
        let mut listening = div("b");
        listening.add_callback(
            EventFilter::Component(ComponentEventFilter::Updated),
            RefAny::new(0u8),
            CoreCallback {
                cb: 0,
                ctx: OptionRefAny::None,
            },
        );
        let mut listened = div("a");
        listened.add_callback(
            EventFilter::Component(ComponentEventFilter::Updated),
            RefAny::new(0u8),
            CoreCallback {
                cb: 0,
                ctx: OptionRefAny::None,
            },
        );
        assert!(!adoptable(&leaf(listened), &leaf(listening), identity));
        // A presentational attribute becomes declarations where the styled DOM is made.
        let hinted = Dom::create_body().with_child(Dom::create_from_data(div("b")).with_attribute(
            AttributeType::Custom(crate::dom::AttributeNameValue {
                attr_name: "width".into(),
                value: "10".into(),
            }),
        ));
        assert!(!adoptable(&leaf(div("a")), &hinted, identity));
    }

    /// A node whose Fluent arguments changed is not adoptable where it stands: the translated
    /// text below it (a key whose arguments hang on the paragraph) was formatted with the old
    /// arguments, the text is no changed node itself (its key is what it was), and only the
    /// translation pass of a full rebuild formats it again.
    #[test]
    fn a_node_whose_fluent_arguments_changed_is_not_adoptable() {
        use crate::dom::{FluentArg, FluentArgKV};

        let identity = NodeIdentityConfig::default();
        let unread = |count: i32, class: &'static str| {
            Dom::create_body().with_child(
                Dom::create_p_with_text(azul_css::corety::AzString::tr("unread"))
                    .with_class(class.into())
                    .with_fluent_args(vec![FluentArgKV {
                        key: "count".into(),
                        value: FluentArg::I32(count),
                    }]),
            )
        };
        let adoptable = |old: &Dom, fresh: &Dom| {
            let changed = changes(old, fresh).expect("premise: the same tree, the paragraph changed");
            assert_eq!(changed, vec![1], "premise: the paragraph differs, its text does not");
            changed_nodes_are_adoptable(&arena(old), fresh, &changed, identity)
        };

        // Another count: the paragraph's text would stay "3 new emails".
        assert!(!adoptable(&unread(3, "a"), &unread(1, "a")));
        // Another count and another class: the arguments still decide.
        assert!(!adoptable(&unread(3, "a"), &unread(1, "b")));
        // The same arguments and another class: the translated text below stands, the class is
        // the node's own, so it is written where it stands.
        assert!(adoptable(&unread(3, "a"), &unread(3, "b")));
    }

    // -- E78: what a rebuild differs in, in words (the startup timeline's `layout_exit` line) ------

    /// Builds that read alike have no window; a class on the row is a window of that node alone,
    /// with every node before and after it what it was.
    #[test]
    fn a_window_holds_the_nodes_two_builds_differ_in() {
        let fingerprints = |dom: &Dom| fingerprint_dom(dom).0;
        let old = fingerprints(&page("row", &CELLS));

        assert_eq!(changed_window(&old, &fingerprints(&page("row", &CELLS))), None, "alike");

        let classed = changed_window(&old, &fingerprints(&page("wide", &CELLS)))
            .expect("the row's class differs");
        assert_eq!(
            classed,
            ChangedWindow { prefix: 1, suffix: 6, old_len: 1, new_len: 1 },
            "the row (#1) alone: the body before it, its six descendants after it"
        );

        // A text of the last cell: the window is that text.
        let texted = [("a", "", "one"), ("b", "left: 4px;", "two"), ("c", "", "THREE")];
        let text = changed_window(&old, &fingerprints(&page("row", &texted)))
            .expect("a text differs");
        assert_eq!((text.prefix, text.suffix, text.old_len, text.new_len), (7, 0, 1, 1));

        // Two nodes of the same page are the stretch between them, whatever lies in the middle.
        let two = [("x", "", "one"), ("b", "left: 4px;", "two"), ("c", "", "THREE")];
        let both = changed_window(&old, &fingerprints(&page("row", &two)))
            .expect("two nodes differ");
        assert_eq!((both.prefix, both.suffix, both.old_len, both.new_len), (2, 0, 6, 6));
    }

    /// Nodes that came or went move the nodes after them to other indices; the suffix is counted
    /// from the end of each build, so the window is the nodes in between.
    #[test]
    fn a_window_follows_nodes_that_came_or_went() {
        let fingerprints = |dom: &Dom| fingerprint_dom(dom).0;
        let two = fingerprints(&page("row", &CELLS[..2]));
        let three = fingerprints(&page("row", &CELLS));
        let window = changed_window(&two, &three).expect("a cell more");
        // The row's child count moved (its own hash), so the window starts at the row.
        assert_eq!(window.prefix, 1);
        assert_eq!(window.new_len + window.suffix + window.prefix, three.structure.len());
        assert_eq!(window.old_len + window.suffix + window.prefix, two.structure.len());
        let line = describe_difference(&two, &three);
        assert!(line.contains("6 nodes before, 8 now"), "{line}");
        assert!(line.contains("the tree changed its shape"), "{line}");
    }

    /// The line says the counts, the window, the shape and the sheets.
    #[test]
    fn the_difference_is_described_in_a_line() {
        let fingerprints = |dom: &Dom| fingerprint_dom(dom).0;
        let old = fingerprints(&page("row", &CELLS));
        let line = describe_difference(&old, &fingerprints(&page("wide", &CELLS)));
        assert!(line.starts_with("8 nodes, they differ in a window of 1 nodes at #1"), "{line}");
        assert!(line.contains("the tree keeps its shape"), "{line}");
        assert!(!line.contains("sheet"), "{line}");
        let same = describe_difference(&old, &fingerprints(&page("row", &CELLS)));
        assert!(same.contains("the builds read alike"), "{same}");

        let sheet = |rule: &str| {
            page("row", &CELLS).with_component_css(azul_css::css::Css::from_string(rule.into()))
        };
        let line = describe_difference(
            &fingerprints(&sheet(".a { color: red; }")),
            &fingerprints(&sheet(".a { color: blue; }")),
        );
        assert!(line.contains("an attached sheet changed"), "{line}");
    }

    /// The reason a changed node cannot be written where it stands is named with its index.
    #[test]
    fn a_node_that_cannot_be_adopted_says_why() {
        let identity = NodeIdentityConfig::default();
        let old = page("row", &CELLS);
        // A class on a plain node: adoptable, no reason.
        let classed = page("wide", &CELLS);
        let changed = changes(&old, &classed).expect("the row's class differs");
        assert_eq!(first_node_not_adoptable(&arena(&old), &classed, &changed, identity), None);
        assert!(changed_nodes_are_adoptable(&arena(&old), &classed, &changed, identity));

        // An icon: the passes between the callback and the cascade resolve it.
        let with_icon = |name: &str| {
            Dom::create_body().with_child(Dom::create_icon(name).with_class("i".into()))
        };
        let (before, after) = (with_icon("play_arrow"), with_icon("pause"));
        let changed = changes(&before, &after).expect("the icon differs");
        assert_eq!(
            first_node_not_adoptable(&arena(&before), &after, &changed, identity),
            Some((1, "an image, icon, view, probe or localizable text"))
        );
        assert!(!changed_nodes_are_adoptable(&arena(&before), &after, &changed, identity));
    }
}
