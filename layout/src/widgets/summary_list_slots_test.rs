//! Where the slots of a fixed-height summary list stand: the offset of a scroll names the row at the
//! top edge exactly, at every text scale, and the window never moves the list.

use super::*;

const ROW: usize = 64;
const STRIP: usize = 24;

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// A list of `total` slots with a strip at every `every`-th slot, the first slot included (a day's
/// header over the day's mail).
fn grouped(total: usize, every: usize) -> SlotMap {
    let slots: Vec<u64> = (0..total as u64).step_by(every).collect();
    SlotMap::new(ROW, STRIP, &slots, total)
}

// ---- the heights ----

#[test]
fn a_list_without_strips_is_uniform() {
    let map = SlotMap::new(ROW, STRIP, &[], 10);
    assert!(near(map.top_of(3), 192.0));
    assert!(near(map.total_height(), 640.0));
    assert!(near(map.top_of(99), 640.0), "a slot past the end is the list's height");
    assert!(near(map.height_of(4), 64.0));
    assert!(!map.is_group(0));
}

#[test]
fn a_strip_takes_its_own_height_and_the_rows_after_it_start_below_it() {
    let map = SlotMap::new(ROW, STRIP, &[0, 5, 11], 20);
    assert!(near(map.top_of(0), 0.0));
    assert!(near(map.top_of(1), 24.0), "the row under the first strip");
    assert!(near(map.top_of(5), 24.0 + 4.0 * 64.0));
    assert!(near(map.top_of(6), 24.0 + 4.0 * 64.0 + 24.0), "the row under the second strip");
    assert!(near(map.top_of(12), 9.0 * 64.0 + 3.0 * 24.0));
    assert!(near(map.total_height(), 17.0 * 64.0 + 3.0 * 24.0));
    assert!(near(map.height_of(5), 24.0) && near(map.height_of(6), 64.0));
    assert!(map.is_group(11) && !map.is_group(12));
}

#[test]
fn the_slots_the_app_names_are_made_sane_and_a_height_of_zero_is_one() {
    let map = SlotMap::new(0, 0, &[5, 5, 2, 99, u64::MAX], 10);
    assert!(map.is_group(2) && map.is_group(5));
    assert!(!map.is_group(99), "a slot past the end is no slot of the list");
    assert_eq!(map.dropped(), 0);
    assert!(near(map.total_height(), 8.0 + 2.0), "8 rows and 2 strips, each at least 1");
}

#[test]
fn strips_past_the_limit_are_dropped_and_counted() {
    let total = MAX_GROUP_SLOTS + 15;
    let slots: Vec<u64> = (0..(MAX_GROUP_SLOTS as u64 + 10)).collect();
    let map = SlotMap::new(ROW, STRIP, &slots, total);
    assert_eq!(map.dropped(), 10);
    assert!(map.is_group(MAX_GROUP_SLOTS - 1) && !map.is_group(MAX_GROUP_SLOTS));
    assert_eq!(map.total(), total);
}

// ---- offset to slot ----

#[test]
fn every_slot_is_found_by_every_point_inside_it() {
    let map = grouped(2000, 37);
    for slot in 0..2000 {
        let top = map.top_of(slot);
        let height = map.height_of(slot);
        assert_eq!(map.index_at(top), slot, "the first pixel of slot {slot}");
        assert_eq!(map.index_at(top + height / 2.0), slot, "the middle of slot {slot}");
        assert_eq!(map.index_at(top + height - 0.5), slot, "the last pixel of slot {slot}");
    }
}

#[test]
fn a_point_outside_the_list_is_the_first_slot_or_the_empty_tail() {
    let map = grouped(100, 10);
    assert_eq!(map.index_at(-5.0), 0);
    assert_eq!(map.index_at(f64::NAN), 0);
    assert_eq!(map.index_at(f64::NEG_INFINITY), 0);
    assert_eq!(map.index_at(map.total_height()), 100);
    assert_eq!(map.index_at(f64::INFINITY), 100);
    assert_eq!(SlotMap::new(ROW, STRIP, &[], 0).index_at(10.0), 0, "an empty list has no slots");
}

#[test]
fn the_top_row_is_exact_after_a_hundred_rows_at_every_text_scale() {
    // 5000 slots, a strip every 40th: the slots 100 and 101 are a hundred rows down, where a
    // nominal height that is not the real one has long named another row
    let map = grouped(5000, 40);
    for scale in [1.0_f64, 1.3, 2.0] {
        for slot in [0_usize, 1, 39, 40, 41, 99, 100, 101, 139, 140, 1234, 4999] {
            // the top edge a quarter of the way into the slot
            let offset = (map.top_of(slot) + map.height_of(slot) * 0.25) * scale;
            let (first, end) = map.visible_range(offset, 640.0 * scale, scale);
            assert_eq!(first, slot, "slot {slot} at scale {scale}");
            assert!(end > first && end <= 5000);
        }
    }
}

#[test]
fn a_nominal_height_that_is_not_the_real_one_names_the_wrong_row() {
    // the finding in numbers: rows really 64 px tall and counted as 48 are 33 rows off after 100
    let map = SlotMap::new(ROW, STRIP, &[], 5000);
    let offset = map.top_of(100) + 1.0;
    let counted_as_48 = (offset / 48.0).floor() as usize;
    assert_eq!(counted_as_48, 133, "the nominal mapping");
    assert_eq!(map.visible_range(offset, 600.0, 1.0).0, 100, "the slot map");
}

#[test]
fn the_end_of_the_range_is_the_slot_the_bottom_edge_falls_in() {
    let map = grouped(500, 25);
    for scale in [1.0_f64, 1.3, 2.0] {
        for slot in [0_usize, 7, 100, 333] {
            // a pixel into the slot: a point exactly on its top edge is at the mercy of the
            // rounding of `x * scale / scale`
            let top = map.top_of(slot) + 1.0;
            let viewport = 700.0 * scale;
            let (first, end) = map.visible_range(top * scale, viewport, scale);
            let bottom = top + viewport / scale;
            assert_eq!(first, slot);
            assert!(map.top_of(end - 1) <= bottom, "the last slot in range starts above the bottom edge");
            assert!(end == 500 || bottom < map.top_of(end), "the slot after the range starts below it");
        }
    }
}

#[test]
fn nothing_to_show_or_numbers_that_are_none_are_the_empty_range() {
    let map = grouped(100, 10);
    assert_eq!(map.visible_range(0.0, 0.0, 1.0), (0, 0));
    assert_eq!(map.visible_range(0.0, -3.0, 1.0), (0, 0));
    assert_eq!(map.visible_range(0.0, f64::NAN, 1.0), (0, 0));
    assert_eq!(map.visible_range(0.0, f64::INFINITY, 1.0), (0, 0));
    assert_eq!(map.visible_range(f64::NAN, 600.0, 1.0), (0, 0));
    assert_eq!(map.visible_range(f64::INFINITY, 600.0, 1.0), (0, 0));
    assert_eq!(map.visible_range(0.0, 600.0, 0.0), (0, 0));
    assert_eq!(map.visible_range(0.0, 600.0, f64::NAN), (0, 0));
    assert_eq!(SlotMap::new(ROW, STRIP, &[], 0).visible_range(0.0, 600.0, 1.0), (0, 0));
    // above the top is the top; below the end is the empty tail
    assert_eq!(map.visible_range(-50.0, 600.0, 1.0).0, 0);
    let past = map.total_height() + 10.0;
    assert_eq!(map.visible_range(past, 600.0, 1.0), (100, 100));
}

// ---- the window ----

#[test]
fn the_spacers_and_the_window_add_up_to_the_list_wherever_the_window_is() {
    let map = grouped(3000, 41);
    let total = map.total_height();
    for first in [0_usize, 1, 40, 41, 42, 500, 1234, 2800, 2999] {
        let end = (first + 200).min(3000);
        let window: f64 = (first..end).map(|slot| map.height_of(slot)).sum();
        let sum = map.above(first) + window + map.below(end);
        assert!(near(sum, total), "window {first}..{end}: {sum} against {total}");
    }
}

#[test]
fn a_window_that_slides_leaves_every_row_where_it_was() {
    // the slot at a fixed point of the list is the same whichever window is drawn: the position
    // of slot S is above(first) + the heights of the window's rows before it, for every window
    // that holds S
    let map = grouped(3000, 41);
    let slot = 700;
    let at = map.top_of(slot);
    for first in [450_usize, 500, 650, 700] {
        let inside: f64 = (first..slot).map(|s| map.height_of(s)).sum();
        assert!(near(map.above(first) + inside, at), "window starting at {first}");
    }
}

#[test]
fn a_page_is_the_rows_the_box_shows_at_the_scale_they_are_drawn() {
    let map = SlotMap::new(ROW, STRIP, &[0], 100);
    assert_eq!(map.page(640.0, 1.0), 10);
    assert_eq!(map.page(640.0, 2.0), 5);
    assert_eq!(map.page(640.0, 1.3), 7, "640 / 83.2");
    assert_eq!(map.page(10.0, 1.0), 1, "never less than one");
    assert_eq!(map.page(f64::NAN, 1.0), 1);
    assert_eq!(map.page(640.0, 0.0), 1);
    assert_eq!(map.page(640.0, f64::NAN), 1);
}

// ---- the scale the rows really have ----

#[test]
fn the_scale_is_the_real_height_over_the_nominal_one() {
    assert!(near(measured_scale(Some(64.0), 64), 1.0));
    assert!(near(measured_scale(Some(128.0), 64), 2.0));
    assert!((measured_scale(Some(83.2), 64) - 1.3).abs() < 1e-4);
    assert!(near(measured_scale(Some(24.0), 24), 1.0), "a strip measures the same way");
}

#[test]
fn nothing_measured_or_a_measure_that_is_none_is_scale_one_and_the_scale_is_kept_sane() {
    assert!(near(measured_scale(None, 64), 1.0));
    assert!(near(measured_scale(Some(0.0), 64), 1.0), "a row of a box that is not laid out yet");
    assert!(near(measured_scale(Some(-4.0), 64), 1.0));
    assert!(near(measured_scale(Some(f32::NAN), 64), 1.0));
    assert!(near(measured_scale(Some(f32::INFINITY), 64), 1.0));
    assert!(near(measured_scale(Some(64.0), 0), 1.0), "no nominal height, no scale");
    assert!(near(measured_scale(Some(1.0), 64), 0.25), "held to 0.25 at the least");
    assert!(near(measured_scale(Some(1.0e9), 64), 8.0), "and to 8 at the most");
}
