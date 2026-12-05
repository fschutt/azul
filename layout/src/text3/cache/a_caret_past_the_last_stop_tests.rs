    use azul_core::selection::{CursorAffinity, GraphemeClusterId, TextCursor};

    use super::UnifiedLayout;

    fn stop(byte: u32) -> GraphemeClusterId {
        GraphemeClusterId {
            source_run: 0,
            start_byte_in_run: byte,
        }
    }

    fn caret(byte: u32, affinity: CursorAffinity) -> TextCursor {
        TextCursor {
            cluster_id: stop(byte),
            affinity,
        }
    }

    fn step(stops: &[GraphemeClusterId], cursor: &TextCursor, clusters_below: u32, forward: bool) -> Option<usize> {
        let is_cluster = |id: &GraphemeClusterId| id.start_byte_in_run < clusters_below;
        UnifiedLayout::grapheme_caret_step(stops, cursor, &is_cluster, forward)
    }

    /// The end of "krug" written as the typed insertion leaves it - `(4, Leading)`, past the
    /// last stop - steps as `(3, Trailing)` does: one step left is "g"'s start, one step right stays.
    #[test]
    fn the_end_of_a_typed_text_steps_as_the_canonical_end() {
        let stops = [stop(0), stop(1), stop(2), stop(3)];
        let typed_end = caret(4, CursorAffinity::Leading);
        let canonical_end = caret(3, CursorAffinity::Trailing);
        for end in [typed_end, canonical_end] {
            assert_eq!(step(&stops, &end, 4, false), Some(3));
            assert_eq!(step(&stops, &end, 4, true), Some(4));
        }
        let left = UnifiedLayout::cursor_from_grapheme_offset(&stops, 3);
        assert_eq!(left.cluster_id, stop(3));
        assert_eq!(left.affinity, CursorAffinity::Leading);
    }

    /// A caret on a stop moves one stop, whatever its affinity says about the side it is on.
    #[test]
    fn a_caret_on_a_stop_moves_one_stop() {
        let stops = [stop(0), stop(1), stop(2)];
        assert_eq!(step(&stops, &caret(1, CursorAffinity::Leading), 3, false), Some(0));
        assert_eq!(step(&stops, &caret(1, CursorAffinity::Leading), 3, true), Some(2));
        assert_eq!(step(&stops, &caret(1, CursorAffinity::Trailing), 3, false), Some(1));
        assert_eq!(step(&stops, &caret(1, CursorAffinity::Trailing), 3, true), Some(3));
        assert_eq!(step(&stops, &caret(0, CursorAffinity::Leading), 3, false), Some(0), "the start of the text stays");
    }

    /// A caret on a folded mark - a cluster that is no stop - is inside the grapheme before it: left goes
    /// to the start of the grapheme, right to its end.
    #[test]
    fn a_caret_on_a_folded_mark_steps_to_the_boundaries_of_its_grapheme() {
        // Stops at bytes 0, 1 and 3: the grapheme from byte 1 holds a mark at byte 2.
        let stops = [stop(0), stop(1), stop(3)];
        for affinity in [CursorAffinity::Leading, CursorAffinity::Trailing] {
            let on_the_mark = caret(2, affinity);
            assert_eq!(step(&stops, &on_the_mark, 4, false), Some(1));
            assert_eq!(step(&stops, &on_the_mark, 4, true), Some(2));
        }
    }

    /// A caret on a byte no cluster starts at, between two stops, is inside the grapheme before it as well.
    #[test]
    fn a_caret_between_two_stops_steps_to_the_boundaries_of_its_grapheme() {
        // A joined emoji from byte 1 to byte 19 has one stop; the caret stands at byte 10.
        let stops = [stop(0), stop(1), stop(19)];
        let inside = caret(10, CursorAffinity::Leading);
        assert_eq!(step(&stops, &inside, 1, false), Some(1));
        assert_eq!(step(&stops, &inside, 1, true), Some(2));
    }

    /// A mark at the end of the text is inside the last grapheme, not the end of the text.
    #[test]
    fn a_folded_mark_at_the_end_of_the_text_is_inside_the_last_grapheme() {
        let stops = [stop(0), stop(1)];
        let on_the_mark = caret(2, CursorAffinity::Leading);
        assert_eq!(step(&stops, &on_the_mark, 3, false), Some(1));
        assert_eq!(step(&stops, &on_the_mark, 3, true), Some(2));
    }
