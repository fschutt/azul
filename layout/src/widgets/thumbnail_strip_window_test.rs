//! A strip that shows a window of a long list: the items it was handed and two spacers, whatever the length of
//! the list, with the place of each item in the whole list told to a screen reader, and the keys that aim at
//! an item outside the window.

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    events::{EventFilter, HoverEventFilter},
    styled_dom::{NodeHierarchyItemId, StyledDom},
    window::VirtualKeyCode as K,
};

use super::*;
use crate::{callbacks::CallbackChange, widgets::roving::test_support as rv};

type Log = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

extern "C" fn record(mut data: RefAny, _: CallbackInfo, e: ThumbnailStripEvent) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(format!("{:?} {} {}", e.kind, e.index, e.target));
    }
    Update::RefreshDom
}

fn heard(log: &Log) -> Vec<String> {
    log.lock().expect("log").clone()
}

fn item(n: usize) -> ThumbnailItem {
    ThumbnailItem::create(
        Dom::create_div(),
        AzString::from(format!("{}", n + 1)),
        AzString::from(format!("Slide {}", n + 1)),
    )
}

/// The window `first..first + count` of a list of `total` items.
fn window(first: usize, count: usize, total: usize, log: &Log) -> ThumbnailStrip {
    ThumbnailStrip::create(ThumbnailItemVec::from_vec((first..first + count).map(item).collect::<Vec<_>>()))
        .with_window(first, total, 1)
        .with_on_event(RefAny::new(log.clone()), record as ThumbnailStripOnEventCallbackType)
}

fn log() -> Log {
    std::sync::Arc::new(std::sync::Mutex::new(Vec::new()))
}

fn node(idx: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
    }
}

/// The ids of the strip's direct children, in order.
fn children(styled: &StyledDom) -> Vec<usize> {
    let hierarchy = styled.node_hierarchy.as_ref();
    let mut out = Vec::new();
    let mut next = hierarchy[0].first_child_id(NodeId::new(0));
    while let Some(n) = next {
        out.push(n.index());
        next = hierarchy[n.index()].next_sibling_id();
    }
    out
}

#[test]
fn a_window_of_a_long_list_is_as_many_nodes_as_the_items_it_was_handed_whatever_the_length() {
    for layout in [ThumbnailStripLayout::Column, ThumbnailStripLayout::Grid] {
        let mut counts = Vec::new();
        for total in [1_000_usize, 10_000, 100_000] {
            let started = std::time::Instant::now();
            let strip = window(total / 2, 40, total, &log()).with_layout(layout).with_window(total / 2, total, 4);
            let n = StyledDom::create_from_dom(strip.dom()).node_count();
            let elapsed = started.elapsed();
            println!(
                "PROBE thumbnail_strip windowed {layout:?} total={total} nodes={n} ms={:.2}",
                elapsed.as_secs_f64() * 1000.0
            );
            assert!(elapsed.as_millis() < 250, "{total} items: {elapsed:?} for a window of 40");
            counts.push(n);
        }
        assert_eq!(counts[0], counts[1], "{layout:?}: the node count does not grow with the list");
        assert_eq!(counts[1], counts[2], "{layout:?}: the node count does not grow with the list");
    }
}

#[test]
fn the_spacers_stand_for_the_rows_above_and_below_the_window() {
    // a column: items 600..640 of 1000, each 102 px (90 + the frame)
    let pitch = ThumbnailStrip::default().item_height_px();
    assert!((pitch - 102.0).abs() < 0.01, "a 90 px preview in a 12 px frame");
    assert_eq!(window_spacers(600, 40, 1_000, 1, pitch, 0, 0), (600.0 * 102.0, 360.0 * 102.0));
    // a grid of 4 columns: rows of 4, items 600..640 are rows 150..160 of 250
    assert_eq!(window_spacers(600, 40, 1_000, 4, 150.0, 0, 0), (150.0 * 150.0, 90.0 * 150.0));
    // a last row that is not full still takes a row
    assert_eq!(window_spacers(0, 4, 10, 4, 100.0, 0, 0), (0.0, 200.0));
    // the headers outside the window add their height
    assert_eq!(
        window_spacers(10, 5, 20, 1, 100.0, 2, 1),
        (1_000.0 + 2.0 * SECTION_PX, 500.0 + SECTION_PX)
    );
    // and the DOM has them: a spacer, the 40 items, a spacer
    let dom = window(600, 40, 1_000, &log()).dom();
    assert_eq!(dom.children.as_ref().len(), 42);
}

#[test]
fn a_grid_item_is_one_fixed_box_and_the_numbers_of_the_app_say_how_many_fit_a_row() {
    let strip = ThumbnailStrip::default().with_layout(ThumbnailStripLayout::Grid).with_thumb_size(160.0, 90.0);
    assert!((strip.item_width_px() - 172.0).abs() < 0.01);
    assert!((strip.item_height_px() - 122.0).abs() < 0.01, "the preview, its frame and the line of the number");
    let zero = ThumbnailStrip::default().with_window(0, 10, 0);
    assert_eq!(zero.columns, 1, "no column means one column");
}

#[test]
fn a_strip_that_is_handed_all_of_its_items_is_not_windowed() {
    let all = ThumbnailStrip::create(ThumbnailItemVec::from_vec((0..30).map(item).collect::<Vec<_>>()));
    assert!(!all.is_windowed());
    let dom = all.dom();
    assert_eq!(dom.children.as_ref().len(), 30, "the items and nothing else: no spacer");
    // a total that equals what it holds, from the start, is the whole list as well
    let same = ThumbnailStrip::create(ThumbnailItemVec::from_vec((0..30).map(item).collect::<Vec<_>>()))
        .with_window(0, 30, 1);
    assert!(!same.is_windowed());
    let item = &dom.children.as_ref()[0];
    assert!(item.root.get_accessibility_info().expect("an item").position_in_set.is_none());
}

#[test]
fn a_screen_reader_hears_the_place_of_an_item_in_the_whole_list_and_the_size_of_the_list() {
    let dom = window(600, 40, 1_000, &log()).dom();
    let list = dom.root.get_accessibility_info().expect("the strip declares the list");
    assert_eq!(list.size_of_set.into_option(), Some(1_000));
    let kids = dom.children.as_ref();
    for (i, kid) in kids[1..41].iter().enumerate() {
        let info = kid.root.get_accessibility_info().expect("an item declares itself");
        assert_eq!(info.position_in_set.into_option(), Some(600 + i + 1), "item {}", 600 + i);
    }
}

#[test]
fn an_item_keeps_its_key_whichever_window_it_is_built_in() {
    let key_of = |first: usize, global: usize| {
        let dom = window(first, 20, 1_000, &log()).dom();
        dom.children.as_ref()[1 + global - first].root.get_key().expect("an item of a window has a key")
    };
    assert_eq!(key_of(100, 110), key_of(105, 110), "the same item in two windows");
    assert_ne!(key_of(100, 110), key_of(100, 111), "two items");
}

/// A page with the strip as node 0: the spacer 1, item `i` of the window at the `i`-th of its children.
fn page(strip: ThumbnailStrip) -> (StyledDom, Vec<usize>) {
    let styled = StyledDom::create_from_dom(strip.dom());
    let kids = children(&styled);
    (styled, kids)
}

#[test]
fn a_key_that_stays_in_the_window_moves_the_focus_and_selects_by_the_place_in_the_whole_list() {
    let log = log();
    let (styled, kids) = page(window(100, 20, 1_000, &log));
    let (_, changes) = rv::press(&styled, node(kids[1 + 5]), K::Down, &[]).expect("an item carries a key handler");
    assert_eq!(heard(&log), vec!["Select 106 0"], "the index in the whole list");
    assert_eq!(rv::focus_request(&changes), Some(node(kids[1 + 6])));
    assert!(rv::prevented(&changes));
}

#[test]
fn a_key_that_aims_outside_the_window_selects_the_item_and_scrolls_the_strip_to_it() {
    let scrolled_to = |changes: &[CallbackChange]| {
        changes.iter().find_map(|c| match c {
            CallbackChange::ScrollTo { position, .. } => Some(position.y),
            _ => None,
        })
    };
    let pitch = ThumbnailStrip::default().item_height_px();
    // (the item the key is pressed on, the key, the item the app hears)
    for (local, key, target) in [(19, K::Down, 120_usize), (0, K::Up, 99), (3, K::Home, 0), (3, K::End, 999)] {
        let log = log();
        let (styled, kids) = page(window(100, 20, 1_000, &log));
        let (_, changes) = rv::press(&styled, node(kids[1 + local]), key, &[]).expect("a key handler");
        assert_eq!(heard(&log), vec![format!("Select {target} 0")], "{key:?} on item {}", 100 + local);
        assert!(rv::prevented(&changes), "{key:?}: the key is the strip's");
        assert_eq!(rv::focus_request(&changes), None, "the item is not built, the focus stays");
        let y = scrolled_to(&changes).expect("the strip is scrolled to the item");
        #[allow(clippy::cast_precision_loss)]
        let expected = target as f32 * pitch;
        assert!((y - expected).abs() < 0.01, "{key:?}: scrolled to {y}, the item stands at {expected}");
    }
}

#[test]
fn a_grid_scrolls_to_the_row_of_the_item() {
    let log = log();
    let strip = window(100, 20, 1_000, &log).with_layout(ThumbnailStripLayout::Grid).with_window(100, 1_000, 4);
    let pitch = strip.item_height_px();
    let (styled, kids) = page(strip);
    let (_, changes) = rv::press(&styled, node(kids[1 + 19]), K::Right, &[]).expect("a key handler");
    assert_eq!(heard(&log), vec!["Select 120 0"]);
    let y = changes
        .iter()
        .find_map(|c| match c {
            CallbackChange::ScrollTo { position, .. } => Some(position.y),
            _ => None,
        })
        .expect("scrolled");
    assert!((y - 30.0 * pitch).abs() < 0.01, "item 120 is in row 30 of rows of 4");
}

#[test]
fn the_ends_of_the_whole_list_hold() {
    for (first, local, key) in [(0, 0, K::Up), (980, 19, K::Down)] {
        let log = log();
        let (styled, kids) = page(window(first, 20, 1_000, &log));
        let (_, changes) = rv::press(&styled, node(kids[1 + local]), key, &[]).expect("a key handler");
        assert!(heard(&log).is_empty(), "{key:?} at the end of the list moved");
        assert!(rv::prevented(&changes), "{key:?}: the key is the strip's even where it holds");
    }
}

#[test]
fn ctrl_and_an_arrow_move_the_item_by_its_place_in_the_whole_list() {
    let (primary, _) = rv::command_keys();
    let log = log();
    let (styled, kids) = page(window(100, 20, 1_000, &log));
    rv::press(&styled, node(kids[1 + 19]), K::Down, &[primary]).expect("a key handler");
    rv::press(&styled, node(kids[1 + 5]), K::Up, &[primary]).expect("a key handler");
    assert_eq!(heard(&log), vec!["Move 119 121", "Move 105 104"]);
    // the first item of the whole list has nothing above it, the last nothing below
    let log_top = self::log();
    let (styled, kids) = page(window(0, 20, 1_000, &log_top));
    rv::press(&styled, node(kids[1]), K::Up, &[primary]);
    assert!(heard(&log_top).is_empty());
    let log_end = self::log();
    let (styled, kids) = page(window(980, 20, 1_000, &log_end));
    rv::press(&styled, node(kids[1 + 19]), K::Down, &[primary]);
    assert!(heard(&log_end).is_empty());
}

#[test]
fn a_settled_scroll_tells_the_app_the_first_item_in_view() {
    let log = log();
    let (styled, _) = page(window(100, 20, 1_000, &log));
    rv::fire(&styled, node(0), EventFilter::Hover(HoverEventFilter::ScrollEnd)).expect("the strip hears a settled scroll");
    let seen = heard(&log);
    assert_eq!(seen.len(), 1);
    assert!(seen[0].starts_with("Scroll "), "{seen:?}");
}

#[test]
fn a_strip_that_is_not_a_window_does_not_listen_for_scrolls() {
    let all = ThumbnailStrip::create(ThumbnailItemVec::from_vec((0..30).map(item).collect::<Vec<_>>()));
    let (styled, _) = page(all);
    assert!(rv::fire(&styled, node(0), EventFilter::Hover(HoverEventFilter::ScrollEnd)).is_none());
}
