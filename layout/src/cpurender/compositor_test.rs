//! Tests of the compositor's damage helpers: the cut of damage to the frame, and the order the
//! blits of a layout move run in.

use super::*;

fn rect(x: f32, y: f32, width: f32, height: f32) -> LogicalRect {
    LogicalRect {
        origin: LogicalPosition { x, y },
        size: LogicalSize { width, height },
    }
}

// ============================== clip_damage_to_frame ====================

#[test]
fn damage_inside_the_frame_is_kept_as_it_is() {
    let mut damage = vec![rect(8.0, 8.0, 100.0, 30.0), rect(0.0, 0.0, 500.0, 600.0)];
    let before = damage.clone();
    clip_damage_to_frame(&mut damage, 500.0, 600.0);
    assert_eq!(damage, before);
}

#[test]
fn damage_past_the_edge_is_cut_at_it() {
    // A bar 784 px wide in a window of 800 that shrinks to 500: the strip it lost lies from
    // 492 to 792, and of it the frame holds the 8 px up to its edge.
    let mut damage = vec![rect(492.0, 8.0, 300.0, 30.0)];
    clip_damage_to_frame(&mut damage, 500.0, 600.0);
    assert_eq!(damage, vec![rect(492.0, 8.0, 8.0, 30.0)]);
    // The same past the bottom edge, and past both.
    let mut damage = vec![rect(10.0, 590.0, 40.0, 40.0), rect(490.0, 590.0, 40.0, 40.0)];
    clip_damage_to_frame(&mut damage, 500.0, 600.0);
    assert_eq!(
        damage,
        vec![rect(10.0, 590.0, 40.0, 10.0), rect(490.0, 590.0, 10.0, 10.0)]
    );
}

#[test]
fn damage_with_no_pixel_in_the_frame_is_dropped() {
    let mut damage = vec![
        rect(600.0, 8.0, 200.0, 30.0), // wholly past the right edge
        rect(8.0, 700.0, 50.0, 50.0),  // wholly past the bottom edge
        rect(500.0, 0.0, 10.0, 10.0),  // touches the edge, holds no pixel
        rect(20.0, 20.0, 0.0, 10.0),   // no width
        rect(10.0, 10.0, 5.0, 5.0),    // inside: the one that stays
    ];
    clip_damage_to_frame(&mut damage, 500.0, 600.0);
    assert_eq!(damage, vec![rect(10.0, 10.0, 5.0, 5.0)]);
}

#[test]
fn damage_that_starts_before_the_frame_is_cut_at_its_origin() {
    // The strip a blit leaves is inflated by a pixel: at the frame's top left it starts at -1.
    let mut damage = vec![rect(-1.0, -1.0, 242.0, 42.0)];
    clip_damage_to_frame(&mut damage, 320.0, 120.0);
    assert_eq!(damage, vec![rect(0.0, 0.0, 241.0, 41.0)]);
}

// ============================== blit_order ==============================

#[test]
fn movers_sliding_over_the_next_one_are_blitted_far_end_first() {
    // `justify-content: center` slides two items at 0..60 and 60..120 by 90: the first one's
    // destination (90..150) covers the second one's source, so the second goes first.
    let movers = [rect(0.0, 0.0, 60.0, 40.0), rect(60.0, 0.0, 60.0, 40.0)];
    assert_eq!(blit_order(&movers, (90.0, 0.0), 1.0), vec![1, 0]);
    // The other way along the row, the first goes first.
    assert_eq!(blit_order(&movers, (-90.0, 0.0), 1.0), vec![0, 1]);
    // Down a column: the same rule on the other axis.
    let column = [rect(0.0, 0.0, 40.0, 60.0), rect(0.0, 60.0, 40.0, 60.0)];
    assert_eq!(blit_order(&column, (0.0, 90.0), 1.0), vec![1, 0]);
    assert_eq!(blit_order(&column, (0.0, -90.0), 1.0), vec![0, 1]);
    // Along a diagonal.
    assert_eq!(blit_order(&movers, (90.0, 10.0), 1.0), vec![1, 0]);
}

#[test]
fn movers_that_do_not_reach_one_another_keep_their_list_order() {
    // By 180 the first item (0..60) lands at 180..240, clear of the second (60..120)'s source.
    let row = [rect(0.0, 0.0, 60.0, 40.0), rect(60.0, 0.0, 60.0, 40.0)];
    assert_eq!(blit_order(&row, (180.0, 0.0), 1.0), vec![0, 1]);
    // Far apart, or on different rows: nothing constrains the order.
    let apart = [
        rect(0.0, 0.0, 10.0, 10.0),
        rect(500.0, 0.0, 10.0, 10.0),
        rect(0.0, 300.0, 10.0, 10.0),
    ];
    assert_eq!(blit_order(&apart, (5.0, 0.0), 1.0), vec![0, 1, 2]);
    assert_eq!(blit_order(&[], (5.0, 0.0), 1.0), Vec::<usize>::new());
}

#[test]
fn a_chain_of_movers_is_blitted_from_its_far_end() {
    // Three items in a row moved by 70: each one's destination reaches the next one's source.
    let movers = [
        rect(0.0, 0.0, 60.0, 40.0),
        rect(60.0, 0.0, 60.0, 40.0),
        rect(120.0, 0.0, 60.0, 40.0),
    ];
    assert_eq!(blit_order(&movers, (70.0, 0.0), 1.0), vec![2, 1, 0]);
    // List order does not matter: the one at the far end goes first.
    let shuffled = [movers[1], movers[0], movers[2]];
    assert_eq!(blit_order(&shuffled, (70.0, 0.0), 1.0), vec![2, 0, 1]);
}

// ============================== execute_translate_blit ==================

const RED: [u8; 4] = [0xcc, 0x22, 0x22, 0xff];
const BLUE: [u8; 4] = [0x22, 0x55, 0xcc, 0xff];

fn pixel(pixmap: &AzulPixmap, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * pixmap.width() + x) * 4) as usize;
    let data = pixmap.data();
    [data[at], data[at + 1], data[at + 2], data[at + 3]]
}

/// A 320 x 120 white frame with a red item at 0..60 and a blue one at 60..120, 40 px tall.
fn two_items() -> AzulPixmap {
    let mut frame = AzulPixmap::new(320, 120).expect("a pixmap");
    frame.fill(255, 255, 255, 255);
    frame.fill_rect(0, 0, 60, 40, RED[0], RED[1], RED[2], RED[3]);
    frame.fill_rect(60, 0, 60, 40, BLUE[0], BLUE[1], BLUE[2], BLUE[3]);
    frame
}

fn blit(frame: &mut AzulPixmap, movers: &[LogicalRect], delta: (f32, f32)) {
    let hint = TranslateHint {
        delta,
        region_old: movers[0],
    };
    let _ = execute_translate_blit(frame, &hint, &[], movers, &[], &DisplayList::default(), 1.0);
}

#[test]
fn a_blit_does_not_carry_the_pixels_of_a_mover_over_the_one_after_it() {
    // The frame `justify-content: center` leaves: both items 90 px further along. The first
    // item's destination (90..150) covers the second one's source (60..120) from 90 on; blitted in
    // list order, the second arrived at 150..210 holding the first one's red from 180 on.
    let mut frame = two_items();
    let movers = [rect(0.0, 0.0, 60.0, 40.0), rect(60.0, 0.0, 60.0, 40.0)];
    blit(&mut frame, &movers, (90.0, 0.0));
    for x in [95, 120, 149] {
        assert_eq!(pixel(&frame, x, 10), RED, "the red item at {x}");
    }
    for x in [150, 165, 179, 180, 195, 209] {
        assert_eq!(pixel(&frame, x, 10), BLUE, "the blue item at {x}");
    }
}

#[test]
fn a_blit_carries_each_mover_whatever_order_the_list_names_them_in() {
    let mut frame = two_items();
    let movers = [rect(60.0, 0.0, 60.0, 40.0), rect(0.0, 0.0, 60.0, 40.0)];
    blit(&mut frame, &movers, (90.0, 0.0));
    assert_eq!(pixel(&frame, 100, 10), RED);
    assert_eq!(pixel(&frame, 200, 10), BLUE);
    // And in the other direction: both items 40 px to the left. The blue one's destination
    // (20..80) covers the red one's source (0..60), so the red one is carried first: what is
    // left of it on screen (0..20) is its own right part, 40..60.
    let mut frame = two_items();
    blit(&mut frame, &movers, (-40.0, 0.0));
    assert_eq!(pixel(&frame, 10, 10), RED, "the red item, what is left of it");
    assert_eq!(pixel(&frame, 25, 10), BLUE, "the blue item, 20..80");
    assert_eq!(pixel(&frame, 70, 10), BLUE);
}

// ============================== scroll_shift_region with a hostile offset ====================

/// A scroll offset an app wrote as `1e30` saturates the whole-pixel shift at the ends of the
/// `i32` range: `abs` of `i32::MIN` and the difference of the two ends overflowed (a dev build
/// panicked). A shift that large is larger than any clip: the clip is repainted whole and
/// nothing is moved.
#[test]
fn a_hostile_scroll_offset_repaints_the_clip_and_moves_nothing() {
    let clip = rect(0.0, 0.0, 40.0, 30.0);
    // (delta, new offset): the shift is new minus (new minus delta), each end on its own.
    let cases: [((f32, f32), (f32, f32)); 7] = [
        ((0.0, -1e30), (0.0, -1e30)),
        ((-1e30, 0.0), (-1e30, 0.0)),
        ((0.0, 2e30), (0.0, 1e30)),
        ((0.0, -2e30), (0.0, -1e30)),
        ((2e30, 2e30), (1e30, 1e30)),
        ((f32::MAX, f32::MIN), (f32::MAX, f32::MIN)),
        ((f32::INFINITY, f32::NEG_INFINITY), (0.0, 0.0)),
    ];
    for (delta, new_offset) in cases {
        let mut pixmap = AzulPixmap::new(40, 30).expect("a pixmap");
        let (strips, moved) = scroll_shift_region_moved(&mut pixmap, &clip, delta, new_offset, 2.0);
        assert_eq!(strips, vec![clip], "delta {delta:?} to {new_offset:?}: the clip is repainted");
        assert_eq!(moved, None, "delta {delta:?} to {new_offset:?}: no pixel is moved");
    }
}

// ============================== snap_scroll_offset ====================

/// A frame is painted at a whole device pixel. At a dpi of 1 that is a whole logical pixel, at
/// 2 a half one.
#[test]
fn a_scroll_offset_is_rounded_to_a_whole_device_pixel() {
    assert_eq!(snap_scroll_offset((59.6, 0.4), 1.0), (60.0, 0.0));
    assert_eq!(snap_scroll_offset((59.4, 0.6), 1.0), (59.0, 1.0));
    assert_eq!(snap_scroll_offset((59.6, 0.2), 2.0), (59.5, 0.0));
    assert_eq!(snap_scroll_offset((59.8, 0.3), 2.0), (60.0, 0.5));
    assert_eq!(snap_scroll_offset((-59.6, -0.4), 1.0), (-60.0, 0.0));
}

/// Two offsets inside one device pixel snap to the same value, at any dpi, and snapping again
/// changes nothing. That is what makes the paint of a held frame the paint of a fresh one.
#[test]
fn offsets_inside_one_device_pixel_snap_alike() {
    for dpi in [1.0_f32, 1.25, 1.5, 2.0, 3.0] {
        let before = snap_scroll_offset((0.0, 119.7 / dpi), dpi);
        let after = snap_scroll_offset((0.0, 120.3 / dpi), dpi);
        assert_eq!(before, after, "dpi {dpi}: 119.7 and 120.3 device px are one pixel");
        assert_eq!(snap_scroll_offset(before, dpi), before, "dpi {dpi}: a second snap");
    }
}

/// A dpi that is zero, negative or not a number leaves the offset as it is.
#[test]
fn a_dpi_that_is_not_a_positive_number_leaves_the_offset_alone() {
    for dpi in [0.0_f32, -1.0, f32::NAN, f32::INFINITY] {
        assert_eq!(snap_scroll_offset((59.6, 0.4), dpi), (59.6, 0.4), "dpi {dpi}");
    }
}

/// Every frame of a map snaps, and the keys stay.
#[test]
fn a_map_of_offsets_snaps_every_frame() {
    let mut offsets = ScrollOffsetMap::new();
    offsets.insert(3, (0.0, 59.6));
    offsets.insert(9, (10.4, 0.0));
    let snapped = snap_scroll_offsets(&offsets, 1.0);
    assert_eq!(snapped.len(), 2);
    assert_eq!(snapped.get(&3), Some(&(0.0, 60.0)));
    assert_eq!(snapped.get(&9), Some(&(10.0, 0.0)));
}

// ============================== a layout move and the reference frames ====================

mod a_layout_move_and_reference_frames {
    use azul_core::{resources::TransformKey, transform::ComputedTransform3D};
    use azul_css::props::basic::color::ColorU;

    use super::*;
    use crate::solver3::display_list::{BorderRadius, DisplayList, DisplayListItem, WindowLogicalRect};

    fn fill(r: LogicalRect, [red, green, blue]: [u8; 3]) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: WindowLogicalRect(r),
            color: ColorU { r: red, g: green, b: blue, a: 255 },
            border_radius: BorderRadius::default(),
        }
    }

    const WHITE: [u8; 3] = [255, 255, 255];
    const YELLOW: [u8; 3] = [255, 255, 0];
    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];

    /// A frame at `bounds` with `m` (the rows of a column-vector matrix, as the engine keeps them).
    fn frame(bounds: LogicalRect, m: [[f32; 4]; 4]) -> DisplayListItem {
        DisplayListItem::PushReferenceFrame {
            transform_key: TransformKey { id: 1 },
            initial_transform: ComputedTransform3D { m },
            bounds: WindowLogicalRect(bounds),
        }
    }

    fn turned_by(degrees: f32, tx: f32, ty: f32) -> [[f32; 4]; 4] {
        let (s, c) = degrees.to_radians().sin_cos();
        [[c, s, 0.0, 0.0], [-s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [tx, ty, 0.0, 1.0]]
    }

    fn list(items: Vec<DisplayListItem>) -> DisplayList {
        DisplayList { items, ..Default::default() }
    }

    /// A page with a row (20, 20) 300 x 60 painted in a frame with `m`: the row's fill, the item
    /// `a` (0..50) and the item `b` at `b_x`.
    fn page_with_a_framed_row(m: [[f32; 4]; 4], b_x: f32) -> DisplayList {
        list(vec![
            fill(rect(0.0, 0.0, 400.0, 700.0), WHITE),
            frame(rect(20.0, 20.0, 300.0, 60.0), m),
            fill(rect(20.0, 20.0, 300.0, 60.0), YELLOW),
            fill(rect(20.0, 20.0, 50.0, 40.0), RED),
            fill(rect(b_x, 20.0, 50.0, 40.0), BLUE),
            DisplayListItem::PopReferenceFrame,
        ])
    }

    /// Where the frame with `m` about (20, 20) paints the point (x, y) of its own space.
    fn painted_at(m: [[f32; 4]; 4], x: f32, y: f32) -> (f32, f32) {
        let (px, py) = (x - 20.0, y - 20.0);
        (
            px * m[0][0] + py * m[1][0] + m[3][0] + 20.0,
            px * m[0][1] + py * m[1][1] + m[3][1] + 20.0,
        )
    }

    fn covered(damage: &[LogicalRect], (x, y): (f32, f32)) -> bool {
        damage.iter().any(|r| {
            x >= r.origin.x - 0.5
                && y >= r.origin.y - 0.5
                && x <= r.origin.x + r.size.width + 0.5
                && y <= r.origin.y + r.size.height + 0.5
        })
    }

    /// The row turned by 5 degrees, its second item slid 200 px along it (`justify-content:
    /// space-between`). The layout says "moved by (200, 0)", and the hint with that delta has the
    /// old box of the item as its region. The window's pixels there are the row's, turned: a
    /// blit by (200, 0) would write them 200 px to the right of where the old item was, which is
    /// not where the turned item is now. No blit: the diff damages where the item was and where
    /// it is, by the frame's matrix.
    #[test]
    fn an_item_that_slid_in_a_turned_row_is_damaged_where_it_is_painted_not_blitted() {
        let m = turned_by(5.0, 0.0, 0.0);
        let old = page_with_a_framed_row(m, 70.0);
        let new = page_with_a_framed_row(m, 270.0);
        let hint = TranslateHint { delta: (200.0, 0.0), region_old: rect(70.0, 20.0, 50.0, 40.0) };
        let at_rest = ScrollOffsetMap::new();
        let (damage, moved) =
            compute_display_list_damage_translated(&old, &new, &at_rest, &at_rest, Some(&hint))
                .expect("a bounded patch");
        assert_eq!(moved, None, "nothing was moved by the blit");
        for (x, y) in [(270.0, 20.0), (320.0, 20.0), (270.0, 60.0), (320.0, 60.0)] {
            let at = painted_at(m, x, y);
            assert!(covered(&damage, at), "the new corner ({x}, {y}) is painted at {at:?}: {damage:?}");
        }
        for (x, y) in [(70.0, 20.0), (120.0, 60.0)] {
            let at = painted_at(m, x, y);
            assert!(covered(&damage, at), "the old corner ({x}, {y}) was painted at {at:?}: {damage:?}");
        }
    }

    /// A frame that paints far from the blit takes no part in it, but what it holds is never moved
    /// by the hint: an item of the frame whose laid-out bounds lie in the hint's region and that
    /// slid by the hint's delta is damaged where the frame paints it. The frame here is moved
    /// 500 px down by its matrix, so the region of the blit is the page's own.
    #[test]
    fn an_item_in_a_frame_far_from_the_blit_is_never_taken_as_moved() {
        let m = turned_by(0.0, 0.0, 500.0);
        let old = page_with_a_framed_row(m, 70.0);
        let new = page_with_a_framed_row(m, 270.0);
        let hint = TranslateHint { delta: (200.0, 0.0), region_old: rect(70.0, 20.0, 50.0, 40.0) };
        let at_rest = ScrollOffsetMap::new();
        let (damage, moved) =
            compute_display_list_damage_translated(&old, &new, &at_rest, &at_rest, Some(&hint))
                .expect("a bounded patch");
        assert_eq!(moved, None, "the item of the frame is not a mover of the page");
        assert!(covered(&damage, (295.0, 540.0)), "the new place of the item: {damage:?}");
        assert!(covered(&damage, (95.0, 540.0)), "the old place of the item: {damage:?}");
    }

    /// The same two lists without a frame: the item is taken as moved by the hint, no damage.
    #[test]
    fn the_same_slide_without_a_frame_is_still_a_blit() {
        let plain = |b_x: f32| {
            list(vec![
                fill(rect(0.0, 0.0, 400.0, 700.0), WHITE),
                fill(rect(20.0, 20.0, 300.0, 60.0), YELLOW),
                fill(rect(20.0, 20.0, 50.0, 40.0), RED),
                fill(rect(b_x, 20.0, 50.0, 40.0), BLUE),
            ])
        };
        let hint = TranslateHint { delta: (200.0, 0.0), region_old: rect(70.0, 20.0, 50.0, 40.0) };
        let at_rest = ScrollOffsetMap::new();
        let (damage, moved) = compute_display_list_damage_translated(
            &plain(70.0),
            &plain(270.0),
            &at_rest,
            &at_rest,
            Some(&hint),
        )
        .expect("a bounded patch");
        assert!(moved.is_some(), "the item was moved by the blit");
        assert!(damage.is_empty(), "{damage:?}");
    }

    /// A header that sticks (a frame that moves by a translation) grows with its window: the box
    /// of the frame is wider and the key, the origin and the matrix are the old ones. The frame
    /// paints what it held where it did, and the items inside it say what changed: the grown
    /// part of the bar. The whole frame is not repainted.
    #[test]
    fn a_frame_that_only_grew_its_box_is_not_damaged_whole() {
        let sticky = |width: f32| {
            list(vec![
                fill(rect(0.0, 0.0, 1200.0, 300.0), WHITE),
                frame(rect(0.0, 0.0, width, 40.0), turned_by(0.0, 0.0, 12.0)),
                fill(rect(0.0, 0.0, width, 40.0), YELLOW),
                DisplayListItem::PopReferenceFrame,
            ])
        };
        let at_rest = ScrollOffsetMap::new();
        let (damage, _) = compute_display_list_damage_translated(
            &sticky(400.0),
            &sticky(1200.0),
            &at_rest,
            &at_rest,
            None,
        )
        .expect("a bounded patch");
        // What the bar gained: 400 .. 1200, 12 px down by the matrix.
        assert!(covered(&damage, (800.0, 20.0 + 12.0)), "{damage:?}");
        assert!(!covered(&damage, (100.0, 20.0 + 12.0)), "{damage:?}");
    }

    /// A frame whose matrix is another is damaged whole, however its box changed.
    #[test]
    fn a_frame_that_moved_is_damaged_where_it_was_and_where_it_is() {
        let page = |ty: f32, width: f32| {
            list(vec![
                fill(rect(0.0, 0.0, 1200.0, 300.0), WHITE),
                frame(rect(0.0, 0.0, width, 40.0), turned_by(0.0, 0.0, ty)),
                fill(rect(0.0, 0.0, width, 40.0), YELLOW),
                DisplayListItem::PopReferenceFrame,
            ])
        };
        let at_rest = ScrollOffsetMap::new();
        let (damage, _) = compute_display_list_damage_translated(
            &page(0.0, 400.0),
            &page(50.0, 1200.0),
            &at_rest,
            &at_rest,
            None,
        )
        .expect("a bounded patch");
        assert!(covered(&damage, (100.0, 20.0)), "{damage:?}");
        assert!(covered(&damage, (100.0, 70.0)), "{damage:?}");
    }
}

// ============================== the damage of a window that resized ====================

mod a_window_that_resized {
    use azul_css::props::basic::color::ColorU;

    use super::*;
    use crate::solver3::display_list::{BorderRadius, DisplayList, DisplayListItem, WindowLogicalRect};

    fn fill(r: LogicalRect) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: WindowLogicalRect(r),
            color: ColorU { r: 255, g: 0, b: 0, a: 255 },
            border_radius: BorderRadius::default(),
        }
    }

    fn page(width: f32, height: f32) -> DisplayList {
        DisplayList { items: vec![fill(rect(0.0, 0.0, width, height))], ..Default::default() }
    }

    fn area(rects: &[LogicalRect]) -> f32 {
        rects.iter().map(|r| r.size.width * r.size.height).sum()
    }

    /// A page of one red fill that grows from 640 x 480 to 1920 x 1080. What is new is the L the
    /// old rect leaves in the new one, 1,766,400 px². Its two pieces are a band 1920 x 600 and a
    /// block 1280 x 480; the notch between them, the old window, is exactly half the smaller one.
    /// The pieces stay two rects: the whole window is not damage.
    #[test]
    fn the_l_of_a_grown_fill_is_not_merged_into_the_window() {
        let at_rest = ScrollOffsetMap::new();
        let damage = compute_display_list_damage(&page(640.0, 480.0), &page(1920.0, 1080.0), &at_rest, &at_rest)
            .expect("a bounded patch");
        assert_eq!(area(&damage), 1920.0 * 1080.0 - 640.0 * 480.0, "{damage:?}");
    }

    /// The same page shrinks to 60 x 40 and the diff is told the frame: what was damaged lies past
    /// the new edge, and the pieces cut to the frame hold nothing. Merged before the cut, the L
    /// of the old window less the new one was the old window, and the cut left the new one whole.
    #[test]
    fn a_page_that_shrank_has_no_damage_past_its_edge() {
        let at_rest = ScrollOffsetMap::new();
        let values = FrameValues { frame: Some(LogicalSize::new(60.0, 40.0)), ..FrameValues::default() };
        let (damage, moved) = compute_display_list_damage_live(
            &page(300.0, 200.0),
            &page(60.0, 40.0),
            &at_rest,
            &at_rest,
            None,
            values,
        )
        .expect("a bounded patch");
        assert_eq!(moved, None);
        assert!(damage.is_empty(), "{damage:?}");
    }

    /// Two rects whose bounding box adds more than 16,384 px² stay two, whatever share of the
    /// smaller one that is; two that overlap and add nothing still merge.
    #[test]
    fn a_merge_never_adds_more_than_the_cap() {
        let mut big = vec![rect(0.0, 480.0, 1920.0, 600.0), rect(640.0, 0.0, 1280.0, 480.0)];
        coalesce_damage_rects(&mut big);
        assert_eq!(big.len(), 2, "{big:?}");
        let mut small = vec![rect(0.0, 0.0, 100.0, 40.0), rect(60.0, 0.0, 100.0, 40.0)];
        coalesce_damage_rects(&mut small);
        assert_eq!(small.len(), 1, "{small:?}");
    }
}

// ============================== the changed window, matched item by item ==============

mod a_changed_window_matched_item_by_item {
    use azul_css::props::basic::color::ColorU;

    use super::*;
    use crate::solver3::display_list::{BorderRadius, DisplayList, DisplayListItem, WindowLogicalRect};

    const RED: ColorU = ColorU { r: 255, g: 0, b: 0, a: 255 };
    const GREEN: ColorU = ColorU { r: 0, g: 160, b: 0, a: 255 };
    const BLUE: ColorU = ColorU { r: 0, g: 0, b: 255, a: 255 };
    const WHITE: ColorU = ColorU { r: 255, g: 255, b: 255, a: 255 };
    const GREY: ColorU = ColorU { r: 128, g: 128, b: 128, a: 255 };

    fn fill(r: LogicalRect, color: ColorU) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: WindowLogicalRect(r),
            color,
            border_radius: BorderRadius::default(),
        }
    }

    fn list(items: Vec<DisplayListItem>) -> DisplayList {
        DisplayList { items, ..Default::default() }
    }

    fn damage_of(old: &DisplayList, new: &DisplayList, frame: Option<LogicalSize>) -> Vec<LogicalRect> {
        let at_rest = ScrollOffsetMap::new();
        let values = FrameValues { frame, ..FrameValues::default() };
        compute_display_list_damage_live(old, new, &at_rest, &at_rest, None, values)
            .expect("a bounded patch")
            .0
    }

    fn touches(damage: &[LogicalRect], r: LogicalRect) -> bool {
        damage.iter().any(|d| {
            d.origin.x < r.origin.x + r.size.width
                && r.origin.x < d.origin.x + d.size.width
                && d.origin.y < r.origin.y + r.size.height
                && r.origin.y < d.origin.y + d.size.height
        })
    }

    /// Five rows in a column; the first and the fourth change colour and a fifth appears. The count
    /// differs, so the whole list is the changed window, and two rows in the middle of it are the
    /// same in both lists. They are not damaged. Before, every item of the window was.
    #[test]
    fn two_rows_the_same_in_both_lists_are_not_damaged() {
        let row = |i: usize| rect(0.0, 100.0 * i as f32, 100.0, 20.0);
        let old = list(vec![
            fill(row(0), RED),
            fill(row(1), GREEN),
            fill(row(2), BLUE),
            fill(row(3), RED),
        ]);
        let new = list(vec![
            fill(row(0), GREEN),
            fill(row(1), GREEN),
            fill(row(2), BLUE),
            fill(row(3), GREEN),
            fill(row(4), RED),
        ]);
        let damage = damage_of(&old, &new, None);
        assert!(!touches(&damage, row(1)), "{damage:?}");
        assert!(!touches(&damage, row(2)), "{damage:?}");
        for changed in [row(0), row(3), row(4)] {
            assert!(touches(&damage, changed), "{changed:?} in {damage:?}");
        }
    }

    /// The page behind a window that shrank is a fill of the same colour, 300 x 200 and then 60 x
    /// 40. Inside both it paints what it painted, so what it damages is the part of the old one
    /// the new one does not cover, which lies past the edge of the frame. A scroll bar that
    /// appeared is damaged, and the box that did not change is not.
    #[test]
    fn a_page_fill_that_shrank_is_damaged_by_what_the_two_sizes_do_not_share() {
        let bar = rect(48.0, 0.0, 12.0, 40.0);
        let field = rect(0.0, 0.0, 40.0, 30.0);
        let old = list(vec![fill(rect(0.0, 0.0, 300.0, 200.0), WHITE), fill(field, GREEN)]);
        let new = list(vec![
            fill(rect(0.0, 0.0, 60.0, 40.0), WHITE),
            fill(field, GREEN),
            fill(bar, GREY),
        ]);
        let damage = damage_of(&old, &new, Some(LogicalSize::new(60.0, 40.0)));
        assert_eq!(damage, vec![bar], "the bar only");
    }

    /// Two fills of one colour whose sizes differ, and nothing else matched: the page that grew.
    /// The damage is the L, as the paired path gives it.
    #[test]
    fn a_page_fill_that_grew_is_damaged_by_the_l() {
        let old = list(vec![fill(rect(0.0, 0.0, 100.0, 100.0), WHITE)]);
        let new = list(vec![fill(rect(0.0, 0.0, 200.0, 150.0), WHITE), fill(rect(10.0, 10.0, 5.0, 5.0), RED)]);
        let damage = damage_of(&old, &new, None);
        assert!(!touches(&damage, rect(20.0, 20.0, 50.0, 50.0)), "{damage:?}");
        assert!(touches(&damage, rect(150.0, 20.0, 10.0, 10.0)), "{damage:?}");
        assert!(touches(&damage, rect(10.0, 10.0, 5.0, 5.0)), "{damage:?}");
    }

    /// The same box in another clip is not the same: it is drawn where the clip lets it. Only the
    /// clip differs, the box and its colour are equal in both lists, and the box is damaged.
    #[test]
    fn a_box_under_another_clip_is_not_matched() {
        let boxed = fill(rect(10.0, 10.0, 50.0, 50.0), RED);
        let clip = |r: LogicalRect| DisplayListItem::PushClip {
            bounds: WindowLogicalRect(r),
            border_radius: BorderRadius::default(),
        };
        let old = list(vec![clip(rect(0.0, 0.0, 100.0, 100.0)), boxed.clone(), DisplayListItem::PopClip]);
        let new = list(vec![
            clip(rect(0.0, 0.0, 30.0, 30.0)),
            boxed,
            DisplayListItem::PopClip,
            fill(rect(200.0, 0.0, 10.0, 10.0), BLUE),
        ]);
        let damage = damage_of(&old, &new, None);
        assert!(touches(&damage, rect(10.0, 10.0, 50.0, 50.0)), "{damage:?}");
    }

    /// The same box under the same clip is matched whatever else changed around it.
    #[test]
    fn a_box_under_the_same_clip_is_matched() {
        let boxed = fill(rect(10.0, 10.0, 50.0, 50.0), RED);
        let clip = DisplayListItem::PushClip {
            bounds: WindowLogicalRect(rect(0.0, 0.0, 100.0, 100.0)),
            border_radius: BorderRadius::default(),
        };
        let old = list(vec![
            fill(rect(300.0, 0.0, 10.0, 10.0), GREEN),
            clip.clone(),
            boxed.clone(),
            DisplayListItem::PopClip,
        ]);
        let new = list(vec![
            fill(rect(300.0, 0.0, 10.0, 10.0), BLUE),
            clip,
            boxed,
            DisplayListItem::PopClip,
            fill(rect(500.0, 0.0, 10.0, 10.0), RED),
        ]);
        let damage = damage_of(&old, &new, None);
        assert!(!touches(&damage, rect(10.0, 10.0, 50.0, 50.0)), "{damage:?}");
        assert!(touches(&damage, rect(300.0, 0.0, 10.0, 10.0)), "{damage:?}");
        assert!(touches(&damage, rect(500.0, 0.0, 10.0, 10.0)), "{damage:?}");
    }

    /// A window that shrank grows a scroll bar, which comes with a clip and a scroll frame around
    /// the page. The clip is the window and the frame is not scrolled, so the box inside them is
    /// where it was, whole: only the bar is damaged. The clip and the frame are no context of the
    /// box, only what shows of it and where.
    #[test]
    fn a_page_clip_and_a_scroll_frame_that_came_do_not_change_what_is_inside() {
        let field = rect(0.0, 0.0, 40.0, 30.0);
        let bar = rect(48.0, 0.0, 12.0, 40.0);
        let old = list(vec![fill(rect(0.0, 0.0, 300.0, 200.0), WHITE), fill(field, GREEN)]);
        let new = list(vec![
            DisplayListItem::PushClip {
                bounds: WindowLogicalRect(rect(0.0, 0.0, 60.0, 40.0)),
                border_radius: BorderRadius::default(),
            },
            DisplayListItem::PushScrollFrame {
                clip_bounds: WindowLogicalRect(rect(0.0, 0.0, 60.0, 40.0)),
                content_size: LogicalSize::new(300.0, 200.0),
                scroll_id: 7,
            },
            fill(rect(0.0, 0.0, 60.0, 40.0), WHITE),
            fill(field, GREEN),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopClip,
            fill(bar, GREY),
        ]);
        let damage = damage_of(&old, &new, Some(LogicalSize::new(60.0, 40.0)));
        assert!(touches(&damage, bar), "{damage:?}");
        assert!(!touches(&damage, field), "{damage:?}");
    }

    /// A box in a scroll frame that is scrolled in the new list only is painted somewhere else,
    /// and the equal prefix of the two lists would say it is where it was. A frame at rest is in
    /// no map, so the frame is in one map only: it is a frame both lists have moved. The box is
    /// damaged where it was and where it is, not left where it was, and the frame is no part of
    /// the equal prefix.
    #[test]
    fn a_scroll_frame_that_left_its_rest_while_the_list_changed_damages_its_items() {
        let frame = |scroll_id| DisplayListItem::PushScrollFrame {
            clip_bounds: WindowLogicalRect(rect(0.0, 0.0, 200.0, 200.0)),
            content_size: LogicalSize::new(200.0, 400.0),
            scroll_id,
        };
        let boxed = fill(rect(10.0, 100.0, 50.0, 50.0), RED);
        let old = list(vec![frame(3), boxed.clone(), DisplayListItem::PopScrollFrame]);
        let new = list(vec![
            frame(3),
            boxed,
            DisplayListItem::PopScrollFrame,
            fill(rect(500.0, 0.0, 10.0, 10.0), BLUE),
        ]);
        let at_rest = ScrollOffsetMap::new();
        let mut scrolled = ScrollOffsetMap::new();
        scrolled.insert(3, (0.0, 40.0));
        let values = FrameValues::default();
        let damage = compute_display_list_damage_live(&old, &new, &at_rest, &scrolled, None, values)
            .expect("a bounded patch")
            .0;
        assert!(touches(&damage, rect(10.0, 100.0, 50.0, 50.0)), "{damage:?}");
        assert!(touches(&damage, rect(10.0, 60.0, 50.0, 50.0)), "{damage:?}");
        // Scrolled back to its rest: the same two places.
        let damage = compute_display_list_damage_live(&old, &new, &scrolled, &at_rest, None, values)
            .expect("a bounded patch")
            .0;
        assert!(touches(&damage, rect(10.0, 100.0, 50.0, 50.0)), "{damage:?}");
        assert!(touches(&damage, rect(10.0, 60.0, 50.0, 50.0)), "{damage:?}");
        // A frame that stays where it is, at rest or not, leaves its box alone.
        let damage = compute_display_list_damage_live(&old, &new, &scrolled, &scrolled, None, values)
            .expect("a bounded patch")
            .0;
        assert!(!touches(&damage, rect(10.0, 60.0, 50.0, 50.0)), "{damage:?}");
        assert!(touches(&damage, rect(500.0, 0.0, 10.0, 10.0)), "{damage:?}");
    }

    /// A box that a clip hides at rest and scrolling brings into view is damaged where it shows,
    /// and not where it was, which the clip cut away.
    #[test]
    fn a_box_scrolled_into_its_clip_is_damaged_by_what_shows() {
        let clip = DisplayListItem::PushClip {
            bounds: WindowLogicalRect(rect(0.0, 0.0, 200.0, 100.0)),
            border_radius: BorderRadius::default(),
        };
        let frame = DisplayListItem::PushScrollFrame {
            clip_bounds: WindowLogicalRect(rect(0.0, 0.0, 200.0, 100.0)),
            content_size: LogicalSize::new(200.0, 400.0),
            scroll_id: 3,
        };
        let boxed = fill(rect(10.0, 150.0, 50.0, 50.0), RED);
        let items = |extra: bool| {
            let mut items = vec![
                clip.clone(),
                frame.clone(),
                boxed.clone(),
                DisplayListItem::PopScrollFrame,
                DisplayListItem::PopClip,
            ];
            if extra {
                items.push(fill(rect(500.0, 0.0, 10.0, 10.0), BLUE));
            }
            items
        };
        let (old, new) = (list(items(false)), list(items(true)));
        let at_rest = ScrollOffsetMap::new();
        let mut scrolled = ScrollOffsetMap::new();
        scrolled.insert(3, (0.0, 100.0));
        let damage = compute_display_list_damage_live(
            &old,
            &new,
            &at_rest,
            &scrolled,
            None,
            FrameValues::default(),
        )
        .expect("a bounded patch")
        .0;
        assert!(touches(&damage, rect(10.0, 50.0, 50.0, 50.0)), "{damage:?}");
        assert!(!touches(&damage, rect(10.0, 150.0, 50.0, 50.0)), "{damage:?}");
    }

    /// Two rows that are the same in both lists but swapped are not matched in the order they
    /// stand: a pair is one to one and in order, and a swapped pair damages both. The two boxes
    /// overlap, so a pixel in both is painted by the one drawn last, which is not the same one.
    #[test]
    fn two_overlapping_boxes_that_swapped_places_are_damaged() {
        let a = fill(rect(0.0, 0.0, 60.0, 60.0), RED);
        let b = fill(rect(30.0, 30.0, 60.0, 60.0), BLUE);
        let old = list(vec![a.clone(), b.clone()]);
        let new = list(vec![b, a, fill(rect(500.0, 0.0, 10.0, 10.0), GREEN)]);
        let damage = damage_of(&old, &new, None);
        assert!(touches(&damage, rect(40.0, 40.0, 10.0, 10.0)), "{damage:?}");
    }
}

/// A box whose corners alone changed. The border and the clip of a box did not compare their
/// corners, so a changed `border-radius` was damaged by the fill of the box alone. A box with no
/// fill kept its old corners, and so did the content under a clip whose corners reach past those
/// of the fill.
mod a_box_whose_corners_changed {
    use azul_css::{
        css::CssPropertyValue,
        props::{
            basic::{color::ColorU, pixel::PixelValue},
            style as s,
        },
    };

    use super::*;
    use crate::solver3::display_list::{
        BorderRadius, DisplayList, DisplayListItem, StyleBorderColors, StyleBorderStyles,
        StyleBorderWidths, WindowLogicalRect,
    };

    fn list(items: Vec<DisplayListItem>) -> DisplayList {
        DisplayList { items, ..Default::default() }
    }

    fn round(radius: f32) -> BorderRadius {
        BorderRadius { top_left: radius, top_right: radius, bottom_left: radius, bottom_right: radius }
    }

    fn clip(r: LogicalRect, radius: f32) -> DisplayListItem {
        DisplayListItem::PushClip { bounds: WindowLogicalRect(r), border_radius: round(radius) }
    }

    /// A solid black border of 4 px around `r`, `radius` px at every corner.
    fn ring(r: LogicalRect, radius: f32) -> DisplayListItem {
        let (inner, black, solid) =
            (PixelValue::px(4.0), ColorU { r: 0, g: 0, b: 0, a: 255 }, s::BorderStyle::Solid);
        let radius = PixelValue::px(radius);
        DisplayListItem::Border {
            bounds: WindowLogicalRect(r),
            widths: StyleBorderWidths {
                top: Some(CssPropertyValue::Exact(s::LayoutBorderTopWidth { inner })),
                right: Some(CssPropertyValue::Exact(s::LayoutBorderRightWidth { inner })),
                bottom: Some(CssPropertyValue::Exact(s::LayoutBorderBottomWidth { inner })),
                left: Some(CssPropertyValue::Exact(s::LayoutBorderLeftWidth { inner })),
            },
            colors: StyleBorderColors {
                top: Some(CssPropertyValue::Exact(s::StyleBorderTopColor { inner: black })),
                right: Some(CssPropertyValue::Exact(s::StyleBorderRightColor { inner: black })),
                bottom: Some(CssPropertyValue::Exact(s::StyleBorderBottomColor { inner: black })),
                left: Some(CssPropertyValue::Exact(s::StyleBorderLeftColor { inner: black })),
            },
            styles: StyleBorderStyles {
                top: Some(CssPropertyValue::Exact(s::StyleBorderTopStyle { inner: solid })),
                right: Some(CssPropertyValue::Exact(s::StyleBorderRightStyle { inner: solid })),
                bottom: Some(CssPropertyValue::Exact(s::StyleBorderBottomStyle { inner: solid })),
                left: Some(CssPropertyValue::Exact(s::StyleBorderLeftStyle { inner: solid })),
            },
            border_radius: s::StyleBorderRadius {
                top_left: radius,
                top_right: radius,
                bottom_left: radius,
                bottom_right: radius,
            },
        }
    }

    fn damage_of(old: &DisplayList, new: &DisplayList) -> Vec<LogicalRect> {
        let at_rest = ScrollOffsetMap::new();
        compute_display_list_damage_live(old, new, &at_rest, &at_rest, None, FrameValues::default())
            .expect("a bounded patch")
            .0
    }

    fn touches(damage: &[LogicalRect], r: LogicalRect) -> bool {
        damage.iter().any(|d| {
            d.origin.x < r.origin.x + r.size.width
                && r.origin.x < d.origin.x + d.size.width
                && d.origin.y < r.origin.y + r.size.height
                && r.origin.y < d.origin.y + d.size.height
        })
    }

    /// The four squares of side `side` in the corners of `r`.
    fn corners(r: LogicalRect, side: f32) -> [LogicalRect; 4] {
        let (x1, y1) = (r.origin.x + r.size.width - side, r.origin.y + r.size.height - side);
        [
            rect(r.origin.x, r.origin.y, side, side),
            rect(x1, r.origin.y, side, side),
            rect(r.origin.x, y1, side, side),
            rect(x1, y1, side, side),
        ]
    }

    /// The same visible clip with its corners rounded to 12 px is not the same item.
    #[test]
    fn a_clip_and_a_border_are_not_equal_when_their_corners_are_not() {
        let b = rect(24.0, 24.0, 200.0, 40.0);
        assert!(clip(b, 0.0).is_visually_equal(&clip(b, 0.0)));
        assert!(!clip(b, 0.0).is_visually_equal(&clip(b, 12.0)));
        assert!(ring(b, 0.0).is_visually_equal(&ring(b, 0.0)));
        assert!(!ring(b, 0.0).is_visually_equal(&ring(b, 12.0)));
    }

    /// A box of 200 px in a clip of 100 px moves up by 50 px: the clip stays, so the blit must
    /// not move the page above it. The blit is not made, and the diff damages the old and the new
    /// place of what changed.
    #[test]
    fn a_clip_that_stays_where_it_is_stops_the_blit_of_what_moves_under_it() {
        let boxed = |y: f32| DisplayListItem::Rect {
            bounds: WindowLogicalRect(rect(8.0, y, 50.0, 200.0)),
            color: ColorU { r: 0, g: 0, b: 255, a: 255 },
            border_radius: BorderRadius::default(),
        };
        let clip = clip(rect(8.0, 8.0, 200.0, 100.0), 0.0);
        let old = list(vec![clip.clone(), boxed(8.0), DisplayListItem::PopClip]);
        let new = list(vec![clip, boxed(-42.0), DisplayListItem::PopClip]);
        let hint = TranslateHint { delta: (0.0, -50.0), region_old: rect(8.0, 8.0, 50.0, 200.0) };
        let at_rest = ScrollOffsetMap::new();
        let (damage, blit) = compute_display_list_damage_live(
            &old,
            &new,
            &at_rest,
            &at_rest,
            Some(&hint),
            FrameValues::default(),
        )
        .expect("a bounded patch");
        assert_eq!(blit, None, "no blit under a clip that stays: {damage:?}");
        assert!(!damage.is_empty());
    }

    /// The same move with a clip that moves with its content: the blit is made.
    #[test]
    fn a_clip_that_moves_with_the_content_does_not_stop_the_blit() {
        let boxed = |y: f32| DisplayListItem::Rect {
            bounds: WindowLogicalRect(rect(8.0, y, 50.0, 200.0)),
            color: ColorU { r: 0, g: 0, b: 255, a: 255 },
            border_radius: BorderRadius::default(),
        };
        let old = list(vec![clip(rect(8.0, 58.0, 200.0, 100.0), 0.0), boxed(58.0), DisplayListItem::PopClip]);
        let new = list(vec![clip(rect(8.0, 8.0, 200.0, 100.0), 0.0), boxed(8.0), DisplayListItem::PopClip]);
        let hint = TranslateHint { delta: (0.0, -50.0), region_old: rect(8.0, 58.0, 200.0, 200.0) };
        let at_rest = ScrollOffsetMap::new();
        let (_, blit) = compute_display_list_damage_live(
            &old,
            &new,
            &at_rest,
            &at_rest,
            Some(&hint),
            FrameValues::default(),
        )
        .expect("a bounded patch");
        assert!(blit.is_some(), "the clip is a mover, the blit stands");
    }

    /// A clip that got 12 px corners: the content at its four corners is clipped in another
    /// shape, and the rest of the content is where it was and as it was.
    #[test]
    fn a_clip_that_got_rounded_corners_damages_its_four_corners() {
        let b = rect(24.0, 24.0, 200.0, 40.0);
        let inside = DisplayListItem::Rect {
            bounds: WindowLogicalRect(rect(24.0, 24.0, 200.0, 40.0)),
            color: ColorU { r: 0, g: 0, b: 255, a: 255 },
            border_radius: BorderRadius::default(),
        };
        let old = list(vec![clip(b, 0.0), inside.clone(), DisplayListItem::PopClip]);
        let new = list(vec![clip(b, 12.0), inside, DisplayListItem::PopClip]);
        let damage = damage_of(&old, &new);
        for corner in corners(b, 12.0) {
            assert!(
                damage.iter().any(|d| {
                    d.origin.x <= corner.origin.x
                        && d.origin.y <= corner.origin.y
                        && d.origin.x + d.size.width >= corner.origin.x + corner.size.width
                        && d.origin.y + d.size.height >= corner.origin.y + corner.size.height
                }),
                "corner {corner:?} not covered by {damage:?}"
            );
        }
        // Not the middle of the box.
        assert!(!touches(&damage, rect(60.0, 30.0, 120.0, 28.0)), "{damage:?}");
    }

    /// A border that got 12 px corners: the ring differs in the four corners only.
    #[test]
    fn a_border_that_got_rounded_corners_damages_its_four_corners() {
        let b = rect(20.0, 20.0, 208.0, 48.0);
        let old = list(vec![ring(b, 0.0)]);
        let new = list(vec![ring(b, 12.0)]);
        let damage = damage_of(&old, &new);
        for corner in corners(b, 12.0) {
            assert!(touches(&damage, corner), "corner {corner:?} not touched by {damage:?}");
        }
        assert!(!touches(&damage, rect(60.0, 20.0, 120.0, 4.0)), "{damage:?}");
        assert!(!touches(&damage, rect(60.0, 64.0, 120.0, 4.0)), "{damage:?}");
    }

    /// The same border and the same clip are not damaged.
    #[test]
    fn the_same_corners_are_not_damaged() {
        let b = rect(20.0, 20.0, 208.0, 48.0);
        let old = list(vec![clip(b, 12.0), ring(b, 12.0), DisplayListItem::PopClip]);
        let new = list(vec![clip(b, 12.0), ring(b, 12.0), DisplayListItem::PopClip]);
        assert!(damage_of(&old, &new).is_empty());
    }
}

/// A run of text of which some glyphs changed. The damage is the changed glyphs, from the first of
/// them to the glyph that is the same again, or to the end of the run, and room on each side.
mod a_run_of_text_with_some_glyphs_changed {
    use azul_core::ui_solver::GlyphInstance;
    use azul_css::props::basic::color::ColorU;

    use super::*;
    use crate::{
        solver3::display_list::{DisplayList, DisplayListItem},
        text3::cache::FontHash,
    };

    /// Glyphs 16 px apart from `x`, as a run of 16 px text lays them out (the pen position of a
    /// glyph is all the item says of it; its advance is the distance to the next).
    fn run(x: f32, ids: &[u32]) -> DisplayListItem {
        let line = rect(0.0, 0.0, 400.0, 100.0);
        DisplayListItem::Text {
            glyphs: ids
                .iter()
                .enumerate()
                .map(|(i, id)| GlyphInstance {
                    index: *id,
                    point: LogicalPosition { x: x + 16.0 * i as f32, y: 40.0 },
                    size: LogicalSize::zero(),
                })
                .collect(),
            font_hash: FontHash::from_hash(1),
            font_size_px: 16.0,
            color: ColorU { r: 0, g: 0, b: 0, a: 255 },
            clip_rect: line.into(),
            line_box: line.into(),
            source_node_index: None,
        }
    }

    fn damage_of(old: DisplayListItem, new: DisplayListItem) -> Vec<LogicalRect> {
        let list = |item| DisplayList { items: vec![item], ..Default::default() };
        let at_rest = ScrollOffsetMap::new();
        compute_display_list_damage_live(
            &list(old),
            &list(new),
            &at_rest,
            &at_rest,
            None,
            FrameValues::default(),
        )
        .expect("a bounded patch")
        .0
    }

    fn touches(damage: &[LogicalRect], r: LogicalRect) -> bool {
        damage.iter().any(|d| {
            d.origin.x < r.origin.x + r.size.width
                && r.origin.x < d.origin.x + d.size.width
                && d.origin.y < r.origin.y + r.size.height
                && r.origin.y < d.origin.y + d.size.height
        })
    }

    fn covers(damage: &[LogicalRect], r: LogicalRect) -> bool {
        damage.iter().any(|d| {
            d.origin.x <= r.origin.x
                && d.origin.y <= r.origin.y
                && d.origin.x + d.size.width >= r.origin.x + r.size.width
                && d.origin.y + d.size.height >= r.origin.y + r.size.height
        })
    }

    /// The last glyph of "Hello" is replaced. Its ink is the 16 px after its pen position: the
    /// damage reaches the end of the run, not only the pen position and the room beside it.
    #[test]
    fn the_last_glyph_changed_is_damaged_to_the_end_of_its_advance() {
        let old = run(20.0, &[1, 2, 3, 3, 4]);
        let new = run(20.0, &[1, 2, 3, 3, 5]);
        let damage = damage_of(old, new);
        // The glyph stands at 84 .. 100, from the baseline at 40 up by the size of the font.
        assert!(covers(&damage, rect(84.0, 28.0, 16.0, 12.0)), "{damage:?}");
        assert!(!touches(&damage, rect(20.0, 28.0, 32.0, 12.0)), "{damage:?}");
    }

    /// A glyph in the middle is replaced by one of the same width. The glyphs before and after it
    /// are the same pixels, so they are not damaged, and the glyph itself is, to its advance.
    #[test]
    fn a_glyph_in_the_middle_is_damaged_between_its_neighbours() {
        let old = run(20.0, &[1, 2, 3, 4, 5]);
        let new = run(20.0, &[1, 2, 9, 4, 5]);
        let damage = damage_of(old, new);
        assert!(covers(&damage, rect(52.0, 28.0, 16.0, 12.0)), "{damage:?}");
        assert!(!touches(&damage, rect(20.0, 28.0, 16.0, 12.0)), "{damage:?}");
        assert!(!touches(&damage, rect(84.0, 28.0, 16.0, 12.0)), "{damage:?}");
    }

    /// The whole run moved, as a `text-align` does: it is damaged where it was and where it is,
    /// each to the end of its last glyph.
    #[test]
    fn a_run_that_moved_is_damaged_where_it_was_and_where_it_is() {
        let old = run(20.0, &[1, 2, 3, 3, 4]);
        let new = run(220.0, &[1, 2, 3, 3, 4]);
        let damage = damage_of(old, new);
        assert!(covers(&damage, rect(84.0, 28.0, 16.0, 12.0)), "{damage:?}");
        assert!(covers(&damage, rect(284.0, 28.0, 16.0, 12.0)), "{damage:?}");
        assert!(covers(&damage, rect(20.0, 28.0, 16.0, 12.0)), "{damage:?}");
        assert!(covers(&damage, rect(220.0, 28.0, 16.0, 12.0)), "{damage:?}");
    }

    /// A glyph typed at the end: nothing of the old run is damaged but the end of it.
    #[test]
    fn a_glyph_added_at_the_end_damages_the_place_it_takes() {
        let old = run(20.0, &[1, 2, 3]);
        let new = run(20.0, &[1, 2, 3, 4]);
        let damage = damage_of(old, new);
        assert!(covers(&damage, rect(68.0, 28.0, 16.0, 12.0)), "{damage:?}");
        assert!(!touches(&damage, rect(20.0, 28.0, 16.0, 12.0)), "{damage:?}");
    }

    /// The same run under another clip.
    fn run_under(clip: LogicalRect, x: f32, ids: &[u32]) -> DisplayListItem {
        let DisplayListItem::Text { glyphs, font_hash, font_size_px, color, line_box, source_node_index, .. } =
            run(x, ids)
        else {
            unreachable!("run is a text run");
        };
        DisplayListItem::Text {
            glyphs,
            font_hash,
            font_size_px,
            color,
            clip_rect: clip.into(),
            line_box,
            source_node_index,
        }
    }

    /// A box that grew with its window changes the clip of its runs and leaves their ink where it
    /// was: no pixel of a run that the old and the new clip both let through is another.
    #[test]
    fn a_run_whose_clip_grew_past_its_ink_is_not_damaged() {
        let old = run_under(rect(0.0, 0.0, 200.0, 100.0), 20.0, &[1, 2, 3]);
        let new = run_under(rect(0.0, 0.0, 600.0, 100.0), 20.0, &[1, 2, 3]);
        let damage = damage_of(old, new);
        assert!(damage.is_empty(), "{damage:?}");
    }

    /// A clip that now cuts the ink of a run damages what the two clips do not share, and no
    /// more: the part of the run that both show is not repainted.
    #[test]
    fn a_run_whose_clip_now_cuts_its_ink_is_damaged_where_it_is_cut() {
        let old = run_under(rect(0.0, 0.0, 400.0, 100.0), 20.0, &[1, 2, 3, 4, 5]);
        let new = run_under(rect(0.0, 0.0, 60.0, 100.0), 20.0, &[1, 2, 3, 4, 5]);
        let damage = damage_of(old, new);
        assert!(touches(&damage, rect(70.0, 28.0, 20.0, 12.0)), "{damage:?}");
        assert!(!touches(&damage, rect(20.0, 28.0, 20.0, 12.0)), "{damage:?}");
    }

    /// The clip of the run and its glyphs changed together: that is no clip-only change, and the
    /// run is damaged as a run whose glyphs changed.
    #[test]
    fn a_run_whose_glyphs_changed_with_its_clip_is_still_damaged() {
        let old = run_under(rect(0.0, 0.0, 200.0, 100.0), 20.0, &[1, 2, 3]);
        let new = run_under(rect(0.0, 0.0, 600.0, 100.0), 20.0, &[1, 2, 9]);
        let damage = damage_of(old, new);
        assert!(touches(&damage, rect(52.0, 28.0, 16.0, 12.0)), "{damage:?}");
    }

    /// A run pushed out of its clip (a `text-indent` of 1e10 px) paints nothing: only the place
    /// it left is damaged, not the box that clips it. The same holds for the way back.
    #[test]
    fn a_run_pushed_out_of_its_clip_damages_the_place_it_left_and_no_more() {
        let there = run(20.0, &[1, 2, 3, 4, 5]);
        let gone = run(1.0e10, &[1, 2, 3, 4, 5]);
        for (old, new) in [(there.clone(), gone.clone()), (gone, there)] {
            let damage = damage_of(old, new);
            assert!(covers(&damage, rect(20.0, 28.0, 80.0, 12.0)), "{damage:?}");
            assert!(damage.iter().all(|d| d.size.height < 40.0 && d.size.width < 200.0), "{damage:?}");
        }
    }
}

mod a_scrollbar_whose_thumb_changed {
    use azul_core::{
        dom::{DomId, NodeId, ScrollbarOrientation},
        hit_test::ScrollbarHitId,
        resources::TransformKey,
        transform::ComputedTransform3D,
    };
    use azul_css::props::{basic::color::ColorU, style::scrollbar::ScrollbarVisibilityMode};

    use super::*;
    use crate::solver3::display_list::{
        BorderRadius, DisplayList, DisplayListItem, ScrollbarDrawInfo, WindowLogicalRect,
    };

    fn rgb(r: u8, g: u8, b: u8) -> ColorU {
        ColorU { r, g, b, a: 255 }
    }

    fn round(radius: f32) -> BorderRadius {
        BorderRadius { top_left: radius, top_right: radius, bottom_left: radius, bottom_right: radius }
    }

    /// A vertical bar down the right edge of a 200 px box, its thumb `thumb` and `radius` round.
    fn bar(thumb: LogicalRect, radius: f32) -> DisplayListItem {
        let track = rect(180.0, 0.0, 12.0, 200.0);
        DisplayListItem::ScrollBarStyled {
            info: Box::new(ScrollbarDrawInfo {
                bounds: WindowLogicalRect(track),
                orientation: ScrollbarOrientation::Vertical,
                track_bounds: WindowLogicalRect(track),
                track_color: rgb(235, 235, 235),
                thumb_bounds: WindowLogicalRect(thumb),
                thumb_color: rgb(60, 60, 60),
                thumb_border_radius: round(radius),
                button_decrement_bounds: None,
                button_increment_bounds: None,
                button_color: rgb(200, 200, 200),
                opacity_key: None,
                thumb_transform_key: None,
                thumb_initial_transform: ComputedTransform3D::IDENTITY,
                hit_id: Some(ScrollbarHitId::VerticalThumb(DomId::ROOT_ID, NodeId::new(1))),
                clip_to_container_border: false,
                container_border_radius: BorderRadius::default(),
                visibility: ScrollbarVisibilityMode::Always,
            }),
        }
    }

    fn list_with(thumb: LogicalRect, radius: f32) -> DisplayList {
        let page = DisplayListItem::Rect {
            bounds: WindowLogicalRect(rect(0.0, 0.0, 200.0, 200.0)),
            color: rgb(255, 255, 255),
            border_radius: BorderRadius::default(),
        };
        DisplayList { items: vec![page, bar(thumb, radius)], ..Default::default() }
    }

    fn damage_of(old: &DisplayList, new: &DisplayList) -> Vec<LogicalRect> {
        let at_rest = ScrollOffsetMap::new();
        compute_display_list_damage_live(old, new, &at_rest, &at_rest, None, FrameValues::default())
            .expect("a bounded patch")
            .0
    }

    fn touches(damage: &[LogicalRect], r: LogicalRect) -> bool {
        damage.iter().any(|d| {
            d.origin.x < r.origin.x + r.size.width
                && r.origin.x < d.origin.x + d.size.width
                && d.origin.y < r.origin.y + r.size.height
                && r.origin.y < d.origin.y + d.size.height
        })
    }

    /// A thumb that grew at its lower end changes the pixels of that end, not the 30 px it shared
    /// with the old thumb and not the track around it.
    #[test]
    fn a_thumb_that_grew_is_damaged_at_the_end_it_grew() {
        let old = list_with(rect(180.0, 30.0, 12.0, 30.0), 0.0);
        let new = list_with(rect(180.0, 30.0, 12.0, 50.0), 0.0);
        let damage = damage_of(&old, &new);
        assert!(touches(&damage, rect(180.0, 60.0, 12.0, 20.0)), "{damage:?}");
        assert!(!touches(&damage, rect(180.0, 30.0, 12.0, 10.0)), "{damage:?}");
        assert!(!touches(&damage, rect(180.0, 100.0, 12.0, 60.0)), "{damage:?}");
    }

    /// The corners of a round thumb reach past the end that moved by their radius.
    #[test]
    fn the_corners_of_a_round_thumb_are_damaged_with_the_end_that_moved() {
        let old = list_with(rect(180.0, 30.0, 12.0, 30.0), 6.0);
        let new = list_with(rect(180.0, 30.0, 12.0, 50.0), 6.0);
        let damage = damage_of(&old, &new);
        assert!(touches(&damage, rect(180.0, 52.0, 12.0, 8.0)), "{damage:?}");
        assert!(!touches(&damage, rect(180.0, 30.0, 12.0, 10.0)), "{damage:?}");
    }

    /// A thumb that moved down is damaged where it was and where it is: the strip it left and the
    /// strip it covers now, not the track between them that both thumbs share.
    #[test]
    fn a_thumb_that_moved_is_damaged_where_it_was_and_where_it_is() {
        let old = list_with(rect(180.0, 20.0, 12.0, 60.0), 0.0);
        let new = list_with(rect(180.0, 40.0, 12.0, 60.0), 0.0);
        let damage = damage_of(&old, &new);
        assert!(touches(&damage, rect(180.0, 20.0, 12.0, 10.0)), "{damage:?}");
        assert!(touches(&damage, rect(180.0, 90.0, 12.0, 10.0)), "{damage:?}");
        assert!(!touches(&damage, rect(180.0, 50.0, 12.0, 20.0)), "{damage:?}");
    }

    fn info_of(item: DisplayListItem) -> ScrollbarDrawInfo {
        match item {
            DisplayListItem::ScrollBarStyled { info } => *info,
            other => panic!("a bar: {other:?}"),
        }
    }

    /// A thumb that a GPU transform value moved (a wheel scroll, a drag of the thumb) is damaged
    /// where it was and where it is: not the whole bar, whose track is the pixels it was.
    #[test]
    fn a_thumb_moved_by_its_value_is_damaged_where_it_was_and_where_it_is() {
        let mut item = bar(rect(180.0, 20.0, 12.0, 60.0), 0.0);
        if let DisplayListItem::ScrollBarStyled { info } = &mut item {
            info.thumb_transform_key = Some(TransformKey { id: 7 });
        }
        let list = DisplayList { items: vec![item], ..Default::default() };
        let down = |dy: f32| {
            let mut matrix = ComputedTransform3D::IDENTITY;
            matrix.m[3][1] = dy;
            matrix
        };
        let old: HashMap<usize, ComputedTransform3D> = HashMap::from([(7, down(0.0))]);
        let new: HashMap<usize, ComputedTransform3D> = HashMap::from([(7, down(20.0))]);
        let none = HashMap::new();
        let damage = gpu_value_damage(&list, &old, &none, &new, &none, &ScrollOffsetMap::new());
        assert!(!damage.needs_full);
        // The thumb stood at 20..80 and stands at 40..100.
        assert!(touches(&damage.rects, rect(180.0, 20.0, 12.0, 10.0)), "{:?}", damage.rects);
        assert!(touches(&damage.rects, rect(180.0, 90.0, 12.0, 10.0)), "{:?}", damage.rects);
        assert!(!touches(&damage.rects, rect(180.0, 60.0, 12.0, 10.0)), "both thumbs: {:?}", damage.rects);
        assert!(!touches(&damage.rects, rect(180.0, 150.0, 12.0, 40.0)), "track: {:?}", damage.rects);
    }

    /// A fade that moves the opacity by less than a step of the 8-bit alpha paints the pixels it
    /// painted; one that crosses a step, or the opacity at which the bar is not drawn, does not.
    #[test]
    fn a_fade_by_less_than_a_step_of_alpha_is_the_same_picture() {
        let info = info_of(bar(rect(180.0, 30.0, 12.0, 30.0), 0.0));
        assert!(!bar_paints_another_alpha(&info, Some(0.5), Some(0.5019)));
        assert!(!bar_paints_another_alpha(&info, Some(0.0), Some(0.0005)));
        assert!(!bar_paints_another_alpha(&info, None, Some(1.0)));
        assert!(bar_paints_another_alpha(&info, Some(0.5), Some(0.51)));
        assert!(bar_paints_another_alpha(&info, Some(0.0), Some(0.01)));
        assert!(bar_paints_another_alpha(&info, None, Some(0.9)));
    }

    /// A thumb of another colour is no thumb-only change of its place: the whole bar is damaged.
    #[test]
    fn a_thumb_of_another_colour_is_damaged_with_the_whole_bar() {
        let old = list_with(rect(180.0, 30.0, 12.0, 30.0), 0.0);
        let mut new = list_with(rect(180.0, 30.0, 12.0, 30.0), 0.0);
        if let DisplayListItem::ScrollBarStyled { info } = &mut new.items[1] {
            info.thumb_color = rgb(200, 0, 0);
        }
        let damage = damage_of(&old, &new);
        assert!(touches(&damage, rect(180.0, 30.0, 12.0, 30.0)), "{damage:?}");
    }
}

mod a_z_index_that_swapped_fills {
    use azul_css::props::basic::color::ColorU;

    use super::*;
    use crate::solver3::display_list::{BorderRadius, DisplayList, DisplayListItem, WindowLogicalRect};

    const BLUE: ColorU = ColorU { r: 0, g: 0, b: 255, a: 255 };
    const RED: ColorU = ColorU { r: 255, g: 0, b: 0, a: 128 };
    const GREEN: ColorU = ColorU { r: 0, g: 255, b: 0, a: 255 };

    fn fill(r: LogicalRect, color: ColorU) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: WindowLogicalRect(r),
            color,
            border_radius: BorderRadius::default(),
        }
    }

    /// The boxes in stacking order, each in a stacking context of its own.
    fn stack(boxes: &[(LogicalRect, ColorU)]) -> DisplayList {
        let page = fill(rect(0.0, 0.0, 400.0, 300.0), ColorU { r: 255, g: 255, b: 255, a: 255 });
        let mut items = vec![page];
        for (z, (r, color)) in boxes.iter().enumerate() {
            items.push(DisplayListItem::PushStackingContext {
                z_index: i32::try_from(z).unwrap_or(0),
                bounds: WindowLogicalRect(*r),
            });
            items.push(fill(*r, *color));
            items.push(DisplayListItem::PopStackingContext);
        }
        DisplayList { items, ..Default::default() }
    }

    fn damage_of(old: &DisplayList, new: &DisplayList) -> Vec<LogicalRect> {
        let at_rest = ScrollOffsetMap::new();
        compute_display_list_damage_live(old, new, &at_rest, &at_rest, None, FrameValues::default())
            .expect("a bounded patch")
            .0
    }

    fn touches(damage: &[LogicalRect], r: LogicalRect) -> bool {
        damage.iter().any(|d| {
            d.origin.x < r.origin.x + r.size.width
                && r.origin.x < d.origin.x + d.size.width
                && d.origin.y < r.origin.y + r.size.height
                && r.origin.y < d.origin.y + d.size.height
        })
    }

    /// Two boxes that overlap and swap their stacking order change the pixels where they overlap:
    /// the part of each box that the other does not cover is the pixels it had.
    #[test]
    fn two_boxes_that_swapped_are_damaged_where_they_overlap() {
        let (a, b) = (rect(20.0, 20.0, 150.0, 100.0), rect(80.0, 60.0, 150.0, 100.0));
        let old = stack(&[(b, RED), (a, BLUE)]);
        let new = stack(&[(a, BLUE), (b, RED)]);
        let damage = damage_of(&old, &new);
        assert!(touches(&damage, rect(100.0, 80.0, 40.0, 20.0)), "{damage:?}");
        assert!(!touches(&damage, rect(20.0, 20.0, 40.0, 30.0)), "a alone: {damage:?}");
        assert!(!touches(&damage, rect(190.0, 130.0, 40.0, 30.0)), "b alone: {damage:?}");
        let area: f32 = damage.iter().map(|d| d.size.width * d.size.height).sum();
        assert!(area < 6000.0, "the overlap is 90 x 60, its fringe 2 px: {area}");
    }

    /// The same two boxes in the order they were: nothing changed.
    #[test]
    fn boxes_that_kept_their_order_are_not_damaged() {
        let (a, b) = (rect(20.0, 20.0, 150.0, 100.0), rect(80.0, 60.0, 150.0, 100.0));
        let list = stack(&[(b, RED), (a, BLUE)]);
        assert!(damage_of(&list, &list.clone()).is_empty());
    }

    /// Two boxes that do not overlap look the same in either order.
    #[test]
    fn two_boxes_that_swapped_without_touching_paint_the_same_pixels() {
        let (a, b) = (rect(20.0, 20.0, 50.0, 50.0), rect(200.0, 200.0, 50.0, 50.0));
        let damage = damage_of(&stack(&[(b, RED), (a, BLUE)]), &stack(&[(a, BLUE), (b, RED)]));
        assert!(damage.is_empty(), "{damage:?}");
    }

    /// A box between two that swap is under one of them before and over it after: it is damaged
    /// where it overlaps either.
    #[test]
    fn a_box_between_two_that_swapped_is_damaged_where_it_meets_them() {
        let a = rect(20.0, 20.0, 100.0, 100.0);
        let c = rect(100.0, 20.0, 100.0, 40.0);
        let b = rect(180.0, 20.0, 100.0, 100.0);
        let damage = damage_of(
            &stack(&[(a, BLUE), (c, GREEN), (b, RED)]),
            &stack(&[(b, RED), (c, GREEN), (a, BLUE)]),
        );
        // a over c's left end, c over b's right end, a and b do not meet.
        assert!(touches(&damage, rect(100.0, 30.0, 20.0, 20.0)), "{damage:?}");
        assert!(touches(&damage, rect(180.0, 30.0, 20.0, 20.0)), "{damage:?}");
        assert!(!touches(&damage, rect(20.0, 80.0, 60.0, 30.0)), "a alone: {damage:?}");
        assert!(!touches(&damage, rect(230.0, 80.0, 40.0, 30.0)), "b alone: {damage:?}");
    }

    /// A fill that is no one of the old ones is no reorder: the changed fill is damaged whole.
    #[test]
    fn a_fill_of_another_colour_is_no_reorder() {
        let (a, b) = (rect(20.0, 20.0, 150.0, 100.0), rect(80.0, 60.0, 150.0, 100.0));
        let damage = damage_of(&stack(&[(a, BLUE), (b, RED)]), &stack(&[(a, GREEN), (b, RED)]));
        assert!(touches(&damage, rect(20.0, 20.0, 40.0, 30.0)), "{damage:?}");
    }
}

mod a_changed_window_told_apart_by_what_is_painted {
    use azul_core::{resources::TransformKey, transform::ComputedTransform3D};
    use azul_css::props::basic::color::ColorU;

    use super::*;
    use crate::solver3::display_list::{BorderRadius, DisplayList, DisplayListItem, WindowLogicalRect};

    const WHITE: ColorU = ColorU { r: 255, g: 255, b: 255, a: 255 };
    const RED: ColorU = ColorU { r: 255, g: 0, b: 0, a: 255 };
    const BLUE: ColorU = ColorU { r: 221, g: 238, b: 255, a: 255 };
    const DARK: ColorU = ColorU { r: 60, g: 60, b: 60, a: 255 };

    fn fill(r: LogicalRect, color: ColorU) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: WindowLogicalRect(r),
            color,
            border_radius: BorderRadius::default(),
        }
    }

    fn list(items: Vec<DisplayListItem>) -> DisplayList {
        DisplayList { items, ..Default::default() }
    }

    fn damage_of(old: &DisplayList, new: &DisplayList, frame: Option<LogicalSize>) -> Vec<LogicalRect> {
        let at_rest = ScrollOffsetMap::new();
        compute_display_list_damage_live(
            old,
            new,
            &at_rest,
            &at_rest,
            None,
            FrameValues { frame, ..FrameValues::default() },
        )
        .expect("a bounded patch")
        .0
    }

    fn touches(damage: &[LogicalRect], r: LogicalRect) -> bool {
        damage.iter().any(|d| {
            d.origin.x < r.origin.x + r.size.width
                && r.origin.x < d.origin.x + d.size.width
                && d.origin.y < r.origin.y + r.size.height
                && r.origin.y < d.origin.y + d.size.height
        })
    }

    fn rows() -> Vec<DisplayListItem> {
        (0..3).map(|i| fill(rect(0.0, 32.0 * i as f32, 282.0, 32.0), BLUE)).collect()
    }

    /// A window of 300 x 200 that shrinks to 60 x 40 shows the top left of what it showed, behind a
    /// scroll frame of its own and with a bar down its right edge. The page paints its white again,
    /// in another size and another frame, over the same white and under the same rows: only the bar
    /// is another picture.
    #[test]
    fn a_page_repainted_in_its_new_frame_is_the_same_picture_but_for_the_bar() {
        let mut old = vec![fill(rect(0.0, 0.0, 300.0, 200.0), WHITE)];
        old.extend(rows());
        let mut new = vec![
            fill(rect(0.0, 0.0, 60.0, 40.0), WHITE),
            DisplayListItem::PushScrollFrame {
                clip_bounds: WindowLogicalRect(rect(0.0, 0.0, 60.0, 40.0)),
                content_size: LogicalSize { width: 60.0, height: 200.0 },
                scroll_id: 1,
            },
            fill(rect(0.0, 0.0, 60.0, 200.0), WHITE),
        ];
        new.extend(rows());
        new.push(DisplayListItem::PopScrollFrame);
        new.push(fill(rect(48.0, 0.0, 12.0, 40.0), DARK));
        let damage = damage_of(&list(old), &list(new), Some(LogicalSize { width: 60.0, height: 40.0 }));
        assert!(touches(&damage, rect(50.0, 10.0, 5.0, 5.0)), "the bar: {damage:?}");
        assert!(!touches(&damage, rect(0.0, 0.0, 40.0, 40.0)), "the page: {damage:?}");
    }

    /// A fill moved by a frame that only translates: where the frame took it from and where it put
    /// it are the pixels that changed, not the part of the fill that stayed under itself.
    #[test]
    fn a_fill_moved_by_a_translation_is_damaged_at_its_two_ends() {
        let page = fill(rect(0.0, 0.0, 400.0, 300.0), WHITE);
        let red = fill(rect(0.0, 0.0, 400.0, 300.0), RED);
        let mut matrix = ComputedTransform3D::IDENTITY;
        matrix.m[3][0] = 20.0;
        let new = list(vec![
            page.clone(),
            DisplayListItem::PushReferenceFrame {
                transform_key: TransformKey { id: 3 },
                initial_transform: matrix,
                bounds: WindowLogicalRect(rect(0.0, 0.0, 400.0, 300.0)),
            },
            red.clone(),
            DisplayListItem::PopReferenceFrame,
        ]);
        let damage = damage_of(
            &list(vec![page, red]),
            &new,
            Some(LogicalSize { width: 400.0, height: 300.0 }),
        );
        assert!(touches(&damage, rect(0.0, 100.0, 20.0, 10.0)), "{damage:?}");
        assert!(!touches(&damage, rect(30.0, 100.0, 300.0, 100.0)), "{damage:?}");
    }

    /// A fill of the colour the page is, put under items that stay the same, changes nothing.
    #[test]
    fn a_fill_under_the_same_items_in_the_colour_of_what_was_there_changes_nothing() {
        let page = fill(rect(0.0, 0.0, 400.0, 300.0), WHITE);
        let red = fill(rect(10.0, 10.0, 100.0, 100.0), RED);
        let old = list(vec![page.clone(), red.clone()]);
        let new = list(vec![page.clone(), fill(rect(0.0, 0.0, 400.0, 300.0), WHITE), red]);
        assert!(damage_of(&old, &new, None).is_empty());
    }

    /// A run of five glyphs 16 px apart from `x`, on a line 100 px high.
    fn run(x: f32) -> DisplayListItem {
        use azul_core::ui_solver::GlyphInstance;
        let line = rect(0.0, 0.0, 400.0, 100.0);
        DisplayListItem::Text {
            glyphs: (0..5)
                .map(|i| GlyphInstance {
                    index: 1 + i,
                    point: LogicalPosition { x: x + 16.0 * i as f32, y: 40.0 },
                    size: LogicalSize::zero(),
                })
                .collect(),
            font_hash: crate::text3::cache::FontHash::from_hash(1),
            font_size_px: 16.0,
            color: ColorU { r: 0, g: 0, b: 0, a: 255 },
            clip_rect: line.into(),
            line_box: line.into(),
            source_node_index: None,
        }
    }

    /// A run that a hostile value pushed 1e10 px to the left leaves the place it was at, and a
    /// window that changed with it (its hit area is gone) must damage that place. The box around
    /// the two places is as wide as the push, and the edges of it that are told apart by a sum of
    /// single-precision numbers are not edges any more.
    #[test]
    fn a_run_pushed_out_of_the_window_with_the_item_beside_it_damages_the_place_it_left() {
        let page = fill(rect(0.0, 0.0, 400.0, 300.0), WHITE);
        let hit_area = DisplayListItem::HitTestArea {
            bounds: WindowLogicalRect(rect(20.0, 28.0, 80.0, 16.0)),
            tag: (4, 1026),
        };
        let old = list(vec![page.clone(), run(20.0), hit_area]);
        let new = list(vec![page.clone(), run(-1.0e10)]);
        let damage = damage_of(&old, &new, Some(LogicalSize { width: 400.0, height: 300.0 }));
        assert!(touches(&damage, rect(20.0, 28.0, 80.0, 12.0)), "{damage:?}");
        // And the other way round: the run comes back.
        let damage = damage_of(&new, &old, Some(LogicalSize { width: 400.0, height: 300.0 }));
        assert!(touches(&damage, rect(20.0, 28.0, 80.0, 12.0)), "{damage:?}");
    }

    /// A box that ends at the left edge of the page and is as wide as the page is far to the left
    /// has a union with the place beside it whose width is the width of the box: a sum of
    /// single-precision numbers puts the right edge of the union at the origin, left of the place
    /// that is asked about.
    #[test]
    fn a_box_far_to_the_left_does_not_cut_off_the_place_beside_it() {
        let page = fill(rect(0.0, 0.0, 400.0, 300.0), WHITE);
        let hit_area = DisplayListItem::HitTestArea {
            bounds: WindowLogicalRect(rect(20.0, 28.0, 80.0, 16.0)),
            tag: (4, 1026),
        };
        let far = fill(rect(-9.223_372e15, 28.0, 9.223_372e15, 12.0), RED);
        let old = list(vec![page.clone(), run(20.0), hit_area]);
        let new = list(vec![page, far]);
        let frame = Some(LogicalSize { width: 400.0, height: 300.0 });
        let damage = damage_of(&old, &new, frame);
        assert!(touches(&damage, rect(20.0, 28.0, 80.0, 12.0)), "{damage:?}");
        let damage = damage_of(&new, &old, frame);
        assert!(touches(&damage, rect(20.0, 28.0, 80.0, 12.0)), "{damage:?}");
    }

    /// A fill that lets what is under it show does: the page is another colour there.
    #[test]
    fn a_translucent_fill_put_under_an_item_is_damaged_where_it_lies() {
        let page = fill(rect(0.0, 0.0, 400.0, 300.0), WHITE);
        let red = fill(rect(10.0, 10.0, 100.0, 100.0), RED);
        let veil = fill(rect(200.0, 0.0, 100.0, 100.0), ColorU { r: 0, g: 0, b: 255, a: 80 });
        let old = list(vec![page.clone(), red.clone()]);
        let new = list(vec![page, veil, red]);
        let damage = damage_of(&old, &new, None);
        assert!(touches(&damage, rect(220.0, 20.0, 10.0, 10.0)), "{damage:?}");
        assert!(!touches(&damage, rect(20.0, 20.0, 50.0, 50.0)), "{damage:?}");
    }
}

/// A reference frame whose key is new in the live values: a transform put on a box that had none.
/// The list is rebuilt with the frame in it and with the matrix of the rule, so the live value is
/// that matrix and the frame moved from nowhere. What it paints is the item diff's.
mod a_frame_whose_value_is_the_matrix_it_was_built_with {
    use std::collections::HashMap;

    use azul_core::{resources::TransformKey, transform::ComputedTransform3D};

    use super::*;
    use crate::solver3::display_list::{DisplayList, DisplayListItem, WindowLogicalRect};

    fn translate(tx: f32, ty: f32) -> ComputedTransform3D {
        let mut m = ComputedTransform3D::IDENTITY;
        m.m[3][0] = tx;
        m.m[3][1] = ty;
        m
    }

    fn frame_built_with(built: ComputedTransform3D) -> DisplayList {
        DisplayList {
            items: vec![
                DisplayListItem::PushReferenceFrame {
                    transform_key: TransformKey { id: 3 },
                    initial_transform: built,
                    bounds: WindowLogicalRect(rect(0.0, 0.0, 50.0, 50.0)),
                },
                DisplayListItem::PopReferenceFrame,
            ],
            ..Default::default()
        }
    }

    fn damage(
        list: &DisplayList,
        old: HashMap<usize, ComputedTransform3D>,
        new: HashMap<usize, ComputedTransform3D>,
    ) -> GpuValueDamage {
        let opacities = HashMap::new();
        gpu_value_damage(list, &old, &opacities, &new, &opacities, &ScrollOffsetMap::new())
    }

    #[test]
    fn a_value_equal_to_the_built_matrix_moved_nothing() {
        let list = frame_built_with(translate(20.0, 0.0));
        let new = HashMap::from([(3, translate(20.0, 0.0))]);
        let d = damage(&list, HashMap::new(), new);
        assert!(d.rects.is_empty(), "{:?}", d.rects);
        assert!(!d.needs_full);
    }

    #[test]
    fn a_value_other_than_the_built_matrix_damages_both_places() {
        let list = frame_built_with(ComputedTransform3D::IDENTITY);
        let new = HashMap::from([(3, translate(20.0, 0.0))]);
        let d = damage(&list, HashMap::new(), new);
        assert_eq!(d.rects.len(), 2, "{:?}", d.rects);
        assert!(!d.needs_full);
    }
}
