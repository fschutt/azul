//! A4, the GPU path (WebRender integration).
//!
//! Counts, not times: what a transaction holds and what a translation emits.

use std::{collections::BTreeMap, sync::Arc};

use azul_core::{
    dom::{Dom, DomId, NodeId},
    geom::LogicalSize,
    gl::OptionGlContextPtr,
    resources::{
        DpiScaleFactor, ImageRef, OpacityKey, RawImage, RawImageData, RawImageFormat,
        RendererResources,
    },
    styled_dom::StyledDom,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    overlay::ContentChange,
    solver3::display_list::DisplayListItem,
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;
use webrender::{
    api::{units::DeviceIntSize, DisplayItem, ImageKey, PipelineId},
    render_api::FrameMsg,
};

use super::a5::{labels, Recorder};
use crate::desktop::{
    compositor2::translate_displaylist_to_wr,
    wr_translate2::{
        build_full_transaction, build_lightweight_transaction, count_transaction,
        draw_this_many_halos_a_frame_in_this_thread, publish_gpu_frame, synchronize_gpu_values,
        WrTransaction, BOUND_VALUES_WALKED,
    },
};

/// A laid-out window of one box.
fn window() -> LayoutWindow {
    let dom = Dom::create_body()
        .with_child(Dom::create_div().with_css("width: 40px; height: 20px; background: #3366cc;"));
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(200.0, 100.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the window lays out");
    lw
}

/// `node` of the root DOM gets a bound opacity of `value` (what an animation
/// tick or a `set_css_property` of a GPU-only value writes).
fn bind_opacity(lw: &mut LayoutWindow, node: usize, key: OpacityKey, value: f32) {
    let cache = lw.gpu_state_manager.get_or_create_cache(DomId::ROOT_ID);
    cache.opacity_keys.insert(NodeId::new(node), key);
    cache.current_opacity_values.insert(NodeId::new(node), value);
}

/// Counts dynamic property values left pending in WebRender after replaying `txn`
/// (`SceneProperties` semantics: reset clears, append adds).
fn pending_after(pending: &mut usize, txn: WrTransaction) -> (usize, usize) {
    let (mut resets, mut appends) = (0, 0);
    for op in txn.get_frame_ops() {
        match op {
            FrameMsg::ResetDynamicProperties => {
                resets += 1;
                *pending = 0;
            }
            FrameMsg::AppendDynamicProperties(properties) => {
                appends += 1;
                *pending +=
                    properties.transforms.len() + properties.floats.len() + properties.colors.len();
            }
            FrameMsg::AppendDynamicTransformProperties(transforms) => {
                appends += 1;
                *pending += transforms.len();
            }
            _ => {}
        }
    }
    (resets, appends)
}

/// A4-01: verifies that updated GPU values replace (rather than accumulate in) WebRender's
/// pending dynamic properties (guards `txn.reset_dynamic_properties()` in `synchronize_gpu_values`).
#[test]
fn a4_01_changed_gpu_values_replace_the_set_webrender_holds() {
    let mut lw = window();
    let key = OpacityKey::unique();
    let mut pending = 0usize;
    let mut after_first = 0usize;
    for frame in 0..16u32 {
        bind_opacity(&mut lw, 0, key, 0.25 + frame as f32 / 64.0);
        let mut txn = WrTransaction::new();
        assert!(
            synchronize_gpu_values(&mut lw, &mut txn),
            "frame {frame}: the value moved, so the set is sent"
        );
        let (resets, appends) = pending_after(&mut pending, txn);
        assert_eq!((resets, appends), (1, 1), "frame {frame}: one reset, then one append");
        if frame == 0 {
            after_first = pending;
        }
    }
    assert!(after_first >= 1, "the bound opacity is in the set");
    assert_eq!(
        pending, after_first,
        "16 changed frames leave the set once, not 16 times ({after_first} values a frame)"
    );

    // An unchanged set is not sent at all.
    let mut txn = WrTransaction::new();
    assert!(!synchronize_gpu_values(&mut lw, &mut txn));
    assert!(txn.is_empty(), "nothing in the transaction for values that stood still");
}

/// A list that changed since it was sent can name a font the renderer does not have: the first letter of another
/// script comes in another font, a letter typed behind a larger one in another size. The frame that only repaints
/// registers it before it sends the list. (It sent the list alone, and the letter stayed away until the next layout.)
#[test]
fn a_changed_list_brings_its_fonts_with_a_frame_that_only_repaints() {
    let dom = Dom::create_body().with_css("font-family: 'Azul Mock Mono'; font-size: 14px;").with_child(
        Dom::create_p().with_child(Dom::create_text_do_not_use_without_block_level_wrapper("some words")),
    );
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(200.0, 100.0);
    lw.current_window_state = ws.clone();
    lw.layout_and_generate_display_list(
        StyledDom::create_from_dom(dom),
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the window lays out");
    let new_fonts = |txn: &WrTransaction| {
        txn.resource_updates.iter().filter(|u| matches!(u, webrender::ResourceUpdate::AddFontInstance(_))).count()
    };
    let mut txn = WrTransaction::new();
    build_full_transaction(&mut txn, &mut lw, &OptionGlContextPtr::None).expect("the full transaction");
    assert!(new_fonts(&txn) > 0, "premise: the text of the page has its font");

    let result = lw.layout_results.get_mut(&DomId::ROOT_ID).expect("the root DOM is laid out");
    let mut list = (*result.display_list).clone();
    for item in &mut list.items {
        if let DisplayListItem::Text { font_size_px, .. } = item {
            *font_size_px = 31.0;
        }
    }
    result.display_list = Arc::new(list);
    let mut txn = WrTransaction::new();
    let frame = build_lightweight_transaction(&mut txn, &mut lw, &OptionGlContextPtr::None).expect("the light transaction");
    assert!(frame.changed, "premise: the list is sent");
    assert_eq!(new_fonts(&txn), 1, "with the font it names now");

    let mut txn = WrTransaction::new();
    let _ = build_lightweight_transaction(&mut txn, &mut lw, &OptionGlContextPtr::None).expect("the light transaction");
    assert_eq!(new_fonts(&txn), 0, "once");
}

/// A4-07: verifies the bound-value digest is order-independent over `(key, value)` pairs, detects
/// swapped values between keys, and compares NaN bitwise so unchanged sets are skipped.
#[test]
fn a4_07_the_digest_of_the_bound_values_sees_a_swap_and_not_the_order() {
    let mut lw = window();
    let (a, b) = (OpacityKey::unique(), OpacityKey::unique());
    let mut sync = |lw: &mut LayoutWindow| synchronize_gpu_values(lw, &mut WrTransaction::new());

    bind_opacity(&mut lw, 0, a, 0.25);
    bind_opacity(&mut lw, 1, b, 0.75);
    assert!(sync(&mut lw), "the first set is sent");
    assert!(!sync(&mut lw), "the same set is not");

    bind_opacity(&mut lw, 0, a, 0.75);
    bind_opacity(&mut lw, 1, b, 0.25);
    assert!(sync(&mut lw), "the two keys swapped their values: a change");
    assert!(!sync(&mut lw));

    bind_opacity(&mut lw, 0, a, f32::NAN);
    assert!(sync(&mut lw), "a NaN is a new value");
    assert!(!sync(&mut lw), "and equal to itself the next time");

    // A full transaction forgets what was sent: the same set goes again.
    lw.gpu_state_manager.invalidate_submitted_digests();
    assert!(sync(&mut lw));
}

/// A10-15: verifies GPU document sizing uses rounded `LogicalSize::to_physical` (matching frame
/// views/viewports, e.g. 333.7 at 1.5x -> 501 rather than truncated 500).
#[test]
fn a10_15_the_gpu_document_is_sized_by_the_rule_of_the_viewport() {
    let dimensions = LogicalSize::new(333.7, 200.0);
    let created = dimensions.to_physical(1.5);
    assert_eq!((created.width, created.height), (501, 300));

    let mut ws = FullWindowState::default();
    ws.size.dimensions = dimensions;
    ws.size.dpi = 144;
    let every_frame = ws.size.get_physical_size();
    assert_eq!(
        (created.width, created.height),
        (every_frame.width, every_frame.height),
        "the document is born at the size its first transaction gives it"
    );
}

// Frames after a zoom settles: halo pictures without display-list resend (audit A4)

/// What one pass of a shell handed the renderer.
#[derive(Debug)]
struct Pass {
    /// The images its transaction added, gave new pixels and deleted.
    added: Vec<ImageKey>,
    updated: Vec<ImageKey>,
    deleted: Vec<ImageKey>,
    /// The display lists it translated and sent, and their items.
    lists: u64,
    items: u64,
    /// Whether it asked the renderer for a frame.
    frame: bool,
}

/// The renderer takes `txn`; the pass is counted the way a shell counts it.
fn pass(view: &mut Recorder, txn: &WrTransaction, frame: bool) -> Pass {
    count_transaction(txn);
    let (added, deleted, updated) = view.take(txn);
    publish_gpu_frame(&view.window, 0, 0, 0);
    let counted = view.window.frame_clock.gpu_last();
    Pass {
        added,
        updated,
        deleted,
        lists: counted.lists_translated,
        items: counted.items_translated,
        frame,
    }
}

/// The pass of a frame whose layout was made again: the full transaction.
fn full(view: &mut Recorder) -> Pass {
    let mut txn = WrTransaction::new();
    build_full_transaction(&mut txn, &mut view.window, &OptionGlContextPtr::None)
        .expect("the full transaction");
    pass(view, &txn, true)
}

/// Runs a lightweight frame transaction (no layout pass) as the platform loop does while frames are owed.
fn follow_up(view: &mut Recorder) -> Pass {
    let mut txn = WrTransaction::new();
    let frame = build_lightweight_transaction(&mut txn, &mut view.window, &OptionGlContextPtr::None)
        .expect("the lightweight transaction");
    pass(view, &txn, frame.changed)
}

/// Returns `(image_key, bounds_bits)` pairs painted by translating the current root display list.
fn painted(view: &Recorder) -> Vec<(ImageKey, [u32; 4])> {
    let list = view
        .window
        .get_layout_result(&DomId::ROOT_ID)
        .expect("the root DOM is laid out")
        .display_list
        .clone();
    let (_, built) = translate_displaylist_to_wr(
        &list,
        PipelineId(0, 0),
        DeviceIntSize::new(2000, 2000),
        &view.window.renderer_resources,
        &view.window.text_halo_store,
        DpiScaleFactor::new(view.dpi),
        Vec::new(),
        &BTreeMap::new(),
        0,
    )
    .expect("the list translates");
    let mut pictures = Vec::new();
    let mut items = built.iter();
    while let Some(item) = items.next() {
        if let DisplayItem::Image(image) = item.item() {
            let b = image.bounds;
            pictures.push((
                image.image_key,
                [b.min.x.to_bits(), b.min.y.to_bits(), b.max.x.to_bits(), b.max.y.to_bits()],
            ));
        }
    }
    pictures
}

/// How many labels of the window's list a translation made now paints with a
/// picture that stands in for their own.
fn standing_in(view: &Recorder) -> usize {
    let list = view
        .window
        .get_layout_result(&DomId::ROOT_ID)
        .expect("the root DOM is laid out")
        .display_list
        .clone();
    view.window
        .text_halo_store
        .text_halos(&list.items, view.dpi, None)
        .iter()
        .filter(|halo| halo.stand_in)
        .count()
}

/// What a zoom that settles costs the frames after it.
struct Settled {
    /// The passes made while halos were owed after the settle frame.
    follow_ups: usize,
    /// How many of them sent a display list ...
    with_a_list: usize,
    /// ... and how many of those before the last one.
    with_a_list_before_the_last: usize,
    /// The items those translated.
    items: u64,
    /// The pictures given to images the renderer held (a label's own picture
    /// drawn into the place of the one that stood in).
    replaced: usize,
    /// The images added after the settle frame.
    added: usize,
}

/// Simulates 12 haloed labels settling at 1.5x zoom (budget: 4 halos/frame) and checks every
/// frame's invariants:
/// - Images are only updated after being registered with the renderer (`Recorder::take`).
/// - Every label remains painted with a halo in every frame.
/// - Passes that omit a display list preserve the exact keys and rects a fresh translation yields.
/// - Once all labels have their own picture, subsequent idle passes request no frame.
fn a_zoom_settles(dpi: f32, slots: bool) -> Settled {
    const LABELS: usize = 12;
    draw_this_many_halos_a_frame_in_this_thread(4);
    let mut view = Recorder::new(dpi);
    view.window.text_halo_store.text_halo_slots(slots);
    // Whatever this thread counted before is not this window's.
    publish_gpu_frame(&view.window, 0, 0, 0);

    view.lay_out(labels(LABELS, 1.0));
    let first = full(&mut view);
    assert_eq!(first.lists, 1, "the first frame sends the list");
    let mut guard = 0;
    while view.window.gpu_state_manager.halos_owed {
        guard += 1;
        assert!(guard < 30, "the first view's halos come");
        let _ = follow_up(&mut view);
    }
    assert_eq!(painted(&view).len(), LABELS, "premise: every label has its halo");

    view.lay_out(labels(LABELS, 1.5));
    let settle = full(&mut view);
    assert_eq!(settle.lists, 1, "the settle frame sends the new list");
    let mut held = painted(&view);
    assert_eq!(held.len(), LABELS, "the settle frame paints every label with a halo");

    let mut seen = Settled {
        follow_ups: 0,
        with_a_list: 0,
        with_a_list_before_the_last: 0,
        items: 0,
        replaced: 0,
        added: 0,
    };
    while view.window.gpu_state_manager.halos_owed {
        seen.follow_ups += 1;
        let n = seen.follow_ups;
        assert!(n < 30, "the halos come");
        // Track count prior to this pass to separate earlier passes from the final pass.
        seen.with_a_list_before_the_last = seen.with_a_list;
        let pass = follow_up(&mut view);
        assert!(pass.frame, "follow-up {n}: a pass that drew halos asks for a frame");
        let now = painted(&view);
        assert_eq!(now.len(), LABELS, "follow-up {n}: a label lost its halo");
        if pass.lists == 0 {
            assert_eq!(
                now, held,
                "follow-up {n} sent no list, and the list the renderer holds is not what a \
                 translation paints now"
            );
        } else {
            seen.with_a_list += 1;
            held = now;
        }
        for (key, _) in &held {
            assert!(
                view.live.contains(key),
                "follow-up {n}: the renderer's list names {key:?}, which it does not hold"
            );
        }
        seen.items += pass.items;
        seen.replaced += pass.updated.len();
        seen.added += pass.added.len();
    }
    assert!(seen.follow_ups >= 2, "premise: the budget spread the pictures over frames");
    assert_eq!(standing_in(&view), 0, "every label has its own picture at last");

    let rest = follow_up(&mut view);
    assert!(!rest.frame, "the halos are drawn: an idle window asks for no frame");
    assert_eq!(
        (rest.lists, rest.added.len(), rest.updated.len(), rest.deleted.len()),
        (0, 0, 0, 0)
    );
    assert_eq!(painted(&view), held, "and paints what the renderer holds");
    seen
}

/// Verifies that after a zoom settle with `text_halo_slots` enabled, no follow-up frame before
/// the last sends a display list and each remaining label picture is registered or updated once.
/// (Halos that do not fit their stand-in slot wait until the final follow-up list.)
fn no_frame_before_the_last_sends_a_list(dpi: f32) {
    let seen = a_zoom_settles(dpi, true);
    assert_eq!(
        seen.with_a_list_before_the_last, 0,
        "a follow-up frame before the last one sent a display list"
    );
    assert!(seen.with_a_list <= 1);
    assert_eq!(seen.replaced + seen.added, 8, "each left label's own picture reached the renderer once");
    if seen.with_a_list == 0 {
        assert_eq!((seen.items, seen.added), (0, 0));
    }
}

#[test]
fn a4_no_halo_frame_before_the_last_sends_a_list_at_1x() {
    no_frame_before_the_last_sends_a_list(1.0);
}

/// The user's display.
#[test]
fn a4_no_halo_frame_before_the_last_sends_a_list_at_2x() {
    no_frame_before_the_last_sends_a_list(2.0);
}

/// Verifies at 2x DPI that all 8 deferred halo pictures fit their stand-in slots, resulting in
/// 8 in-place image updates with zero display lists translated or scenes built.
fn every_picture_takes_the_place_of_its_stand_in(dpi: f32) {
    let seen = a_zoom_settles(dpi, true);
    assert_eq!(
        (seen.with_a_list, seen.items),
        (0, 0),
        "{} follow-up frames after the settle translated {} items",
        seen.follow_ups,
        seen.items
    );
    assert_eq!((seen.replaced, seen.added), (8, 0), "eight pictures under the keys the list names");
}

// No 1x twin for `every_picture_takes_the_place_of_its_stand_in`: at 1x one of the 8 pictures
// exceeds its stand-in slot and waits for the final 63-item list, which
// `a4_no_halo_frame_before_the_last_sends_a_list_at_1x` covers (see audit A4-39).

#[test]
fn a4_the_frames_after_a_settle_send_pictures_and_no_list_at_2x() {
    every_picture_takes_the_place_of_its_stand_in(2.0);
}

/// Verifies the `AZ_HALO_SLOTS=0` fallback: each halo gets its own image/rect and every
/// follow-up frame that draws a halo resends the display list.
#[test]
fn a4_without_slots_every_follow_up_after_a_settle_sends_the_list() {
    let seen = a_zoom_settles(2.0, false);
    assert_eq!(seen.with_a_list, seen.follow_ups, "each follow-up drew pictures and sent the list");
    assert!(seen.items > 0);
    assert_eq!((seen.replaced, seen.added), (0, 8), "eight new images, none replaced");
}

// Tile arrival: reserved image slot for a pending node picture (audit A4-09)

/// A picture of `size` x `size` px, every byte `fill`.
fn picture(size: usize, fill: u8) -> ImageRef {
    ImageRef::new_rawimage(RawImage {
        pixels: RawImageData::U8(vec![fill; size * size * 4].into()),
        width: size,
        height: size,
        premultiplied_alpha: true,
        data_format: RawImageFormat::RGBA8,
        tag: Vec::new().into(),
    })
    .expect("a picture in memory")
}

/// The nodes the window's list paints an image for, with the image, in list
/// order.
fn image_nodes(view: &Recorder) -> Vec<(NodeId, ImageRef)> {
    let list = &view.window.layout_results[&DomId::ROOT_ID].display_list;
    list.items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            DisplayListItem::Image { image, .. } => list
                .node_mapping
                .get(index)
                .copied()
                .flatten()
                .map(|node| (node, image.clone())),
            _ => None,
        })
        .collect()
}

/// Replaces `node`'s image via `apply_content_change` and returns whether it updated in place.
/// (Mirrors `apply_image_change` so `display_list_moved` keeps the renderer's list mapping current.)
fn arrives(view: &mut Recorder, node: NodeId, image: &ImageRef) -> bool {
    let shown = image_nodes(view)
        .into_iter()
        .find(|(n, _)| *n == node)
        .expect("the node paints an image")
        .1;
    let in_place = view.window.renderer_resources.node_image_is_replaced_in_place(
        DomId::ROOT_ID,
        node,
        &shown,
        image,
    );
    let before = Arc::as_ptr(&view.window.layout_results[&DomId::ROOT_ID].display_list);
    let _ = view.window.apply_content_change(ContentChange::Image {
        dom_id: DomId::ROOT_ID,
        node_id: node,
        image: image.clone(),
        dirty_rect: None,
    });
    if in_place {
        view.window.gpu_state_manager.display_list_moved(
            DomId::ROOT_ID,
            before,
            &view.window.layout_results[&DomId::ROOT_ID].display_list,
        );
    }
    in_place
}

/// A4-09: verifies that null-image tile placeholders reserve an image key upfront so incoming
/// tiles update in place (`update_image`) without re-translating display lists or rebuilding scenes,
/// whereas regular DOM images send the list on first replacement and update in place thereafter.
#[test]
fn a4_09_a_tile_that_arrives_is_new_pixels_under_the_key_its_place_has() {
    let mut view = Recorder::new(1.0);
    publish_gpu_frame(&view.window, 0, 0, 0);
    let at = |x: usize| {
        format!("position: absolute; left: {}px; top: 0px; width: 64px; height: 64px;", 64 * x)
    };
    let being_drawn = || ImageRef::null_image(64, 64, RawImageFormat::RGBA8, Vec::new());
    view.lay_out(
        Dom::create_body().with_css("margin: 0px;").with_child(
            Dom::create_div()
                .with_css("position: relative; width: 192px; height: 64px;")
                .with_child(Dom::create_image(being_drawn()).with_css(at(0).as_str()))
                .with_child(Dom::create_image(being_drawn()).with_css(at(1).as_str()))
                .with_child(Dom::create_image(picture(64, 40)).with_css(at(2).as_str())),
        ),
    );
    let first = full(&mut view);
    assert_eq!(first.lists, 1);
    assert_eq!(first.added.len(), 3, "the DOM's picture, and a place for each tile being drawn");
    let nodes = image_nodes(&view);
    assert_eq!(nodes.len(), 3);
    let held = painted(&view);
    assert_eq!(held.len(), 3, "a node that shows a null image is painted from its place");
    for (key, _) in &held {
        assert!(view.live.contains(key));
    }
    let (tile, _, plain) = (nodes[0].0, nodes[1].0, nodes[2].0);

    // The first tile arrives.
    assert!(arrives(&mut view, tile, &picture(64, 200)), "the node has its place");
    let arrival = follow_up(&mut view);
    assert!(arrival.frame, "new pixels are a frame");
    assert_eq!(
        (arrival.lists, arrival.items),
        (0, 0),
        "a tile that arrives in place translates no item"
    );
    assert_eq!(arrival.updated, vec![held[0].0], "its pixels go under the key the list names");
    assert!(arrival.added.is_empty() && arrival.deleted.is_empty());
    assert_eq!(painted(&view), held, "the list the renderer holds paints the tile");

    // The tile is drawn again (its style changed): in place like any later frame.
    assert!(arrives(&mut view, tile, &picture(64, 90)));
    let again = follow_up(&mut view);
    assert_eq!((again.lists, again.updated.len(), again.added.len()), (0, 1, 0));
    assert_eq!(painted(&view), held);

    // The DOM's own picture is replaced: no place was kept for it, so its slot
    // gets its key now and the list goes once ...
    assert!(!arrives(&mut view, plain, &picture(64, 7)), "no key of its own yet");
    let keyed = follow_up(&mut view);
    assert_eq!((keyed.lists, keyed.added.len()), (1, 1));
    let held = painted(&view);
    assert_eq!(held.len(), 3);
    for (key, _) in &held {
        assert!(view.live.contains(key));
    }
    // ... and never again.
    assert!(arrives(&mut view, plain, &picture(64, 8)));
    let later = follow_up(&mut view);
    assert_eq!((later.lists, later.updated.len(), later.added.len()), (0, 1, 0));
    assert_eq!(painted(&view), held);

    // The second tile is still being drawn: its place is kept.
    let idle = follow_up(&mut view);
    assert!(!idle.frame && idle.deleted.is_empty());
}

// Bound color updates without display-list retranslation (audit A4-23)

/// Counts rectangles in the translated display list bound to color key `id`.
fn rects_bound_to(view: &Recorder, id: webrender::api::PropertyBindingId) -> usize {
    use webrender::api::PropertyBinding;

    let list = view.window.layout_results[&DomId::ROOT_ID].display_list.clone();
    let (_, built) = translate_displaylist_to_wr(
        &list,
        PipelineId(0, 0),
        DeviceIntSize::new(2000, 2000),
        &view.window.renderer_resources,
        &view.window.text_halo_store,
        DpiScaleFactor::new(view.dpi),
        Vec::new(),
        &BTreeMap::new(),
        0,
    )
    .expect("the list translates");
    let mut bound = 0;
    let mut items = built.iter();
    while let Some(item) = items.next() {
        if let DisplayItem::Rectangle(rect) = item.item() {
            if matches!(&rect.color, PropertyBinding::Binding(key, _) if key.id == id) {
                bound += 1;
            }
        }
    }
    bound
}

/// A4-23: verifies that changing a key-bound background color (`GpuValueCache::color_keys`,
/// `DisplayList::color_bindings`) sends a dynamic color update without re-translating display lists
/// or touching images, and emits no frame when the color is unchanged.
#[test]
fn a4_23_a_bound_background_colour_changes_as_a_value_and_no_list() {
    use azul_core::resources::ColorKey;
    use azul_css::props::basic::ColorU;
    use webrender::api::{ColorF, PropertyBindingKey};

    let mut view = Recorder::new(1.0);
    publish_gpu_frame(&view.window, 0, 0, 0);
    view.lay_out(
        Dom::create_body()
            .with_css("margin: 0px;")
            .with_child(Dom::create_div().with_css("width: 40px; height: 20px; background: #3366cc;")),
    );
    // Bind a color key to the box background and register its initial color.
    let (node, key) = (NodeId::new(1), ColorKey::unique());
    let shown = ColorU::new(0x33, 0x66, 0xcc, 255);
    {
        let cache = view.window.gpu_state_manager.get_or_create_cache(DomId::ROOT_ID);
        cache.color_keys.insert(node, key);
        cache.current_color_values.insert(node, shown);
    }
    let bound = {
        let result = view
            .window
            .layout_results
            .get_mut(&DomId::ROOT_ID)
            .expect("the root DOM is laid out");
        Arc::make_mut(&mut result.display_list).bind_background_color(node, shown, key)
    };
    assert!(bound >= 1, "premise: the box paints a background rect in that colour");

    let first = full(&mut view);
    assert_eq!(first.lists, 1);
    let id = PropertyBindingKey::<ColorF>::new(key.id as u64).id;
    assert_eq!(rects_bound_to(&view, id), bound, "the list paints the rect in the key's value");

    // Update the bound color (simulating hover) as a dynamic value.
    view.window
        .gpu_state_manager
        .get_or_create_cache(DomId::ROOT_ID)
        .current_color_values
        .insert(node, ColorU::new(0xff, 0xee, 0x00, 255));
    let mut txn = WrTransaction::new();
    let frame = build_lightweight_transaction(&mut txn, &mut view.window, &OptionGlContextPtr::None)
        .expect("the lightweight transaction");
    assert!(frame.changed, "a colour that changed is a frame");
    count_transaction(&txn);
    publish_gpu_frame(&view.window, 0, 0, 0);
    let counted = view.window.frame_clock.gpu_last();
    assert_eq!(
        (counted.lists_translated, counted.items_translated),
        (0, 0),
        "and no display list"
    );
    assert!(txn.resource_updates.is_empty(), "and no image");
    let colours: Vec<_> = txn
        .get_frame_ops()
        .into_iter()
        .filter_map(|op| match op {
            FrameMsg::AppendDynamicProperties(properties) => Some(properties.colors),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(colours.len(), 1, "the one bound colour");
    assert_eq!(colours[0].key.id, id);
    assert_eq!(
        colours[0].value,
        ColorF::new(1.0, f32::from(0xee_u8) / 255.0, 0.0, 1.0)
    );

    // When the color is unchanged, no transaction or frame is emitted.
    let idle = follow_up(&mut view);
    assert!(!idle.frame);
    assert_eq!(idle.lists, 0);
}

/// A4-10g: verifies resource scans walk each display list for fonts and images only once while
/// the window retains that list, and re-scan only when a new display list is built.
#[test]
fn a4_10g_a_list_the_window_holds_is_walked_for_its_fonts_and_images_once() {
    use std::collections::HashSet;

    use azul_core::resources::Au;

    use crate::desktop::wr_translate2::{list_name_walks, list_names};

    let mut view = Recorder::new(1.0);
    publish_gpu_frame(&view.window, 0, 0, 0);
    // Text without a shadow (no halo is drawn: the passes below are the same on
    // every machine) and one picture.
    view.lay_out(
        Dom::create_body()
            .with_css("margin: 0px;")
            .with_child(
                Dom::create_p().with_css("font-size: 12px; color: #111111;").with_child(
                    Dom::create_text_do_not_use_without_block_level_wrapper("Street".to_string()),
                ),
            )
            .with_child(Dom::create_image(picture(16, 90)).with_css("width: 16px; height: 16px;")),
    );
    let list = Arc::clone(&view.window.layout_results[&DomId::ROOT_ID].display_list);

    let before = list_name_walks();
    let names = list_names(&list);
    assert_eq!(list_name_walks() - before, 1);
    let fonts: HashSet<(u64, Au)> = list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayListItem::Text {
                font_hash,
                font_size_px,
                ..
            } => Some((font_hash.font_hash, Au::from_px(*font_size_px))),
            _ => None,
        })
        .collect();
    assert!(!fonts.is_empty(), "the labels are text");
    assert_eq!(names.fonts.len(), fonts.len(), "each once");
    assert_eq!(names.fonts.iter().copied().collect::<HashSet<_>>(), fonts);
    let image_items: Vec<usize> = list
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| LayoutWindow::image_of_item(item).is_some())
        .map(|(index, _)| index)
        .collect();
    assert_eq!(image_items.len(), 1, "the one picture of the DOM");
    assert_eq!(names.image_items, image_items);

    // Two full transactions over the lists the window holds: no walk.
    let first = full(&mut view);
    assert_eq!(first.lists, 1);
    assert_eq!(first.added.len(), 1, "the picture is registered from what is kept");
    let _ = full(&mut view);
    assert_eq!(list_name_walks() - before, 1, "one walk of the list for all of it");

    // A list laid out again is another list: walked once.
    view.lay_out(labels(2, 1.0));
    let _ = full(&mut view);
    assert_eq!(list_name_walks() - before, 2);
}

/// A6-26: verifies frames with unchanged GPU values and display lists walk zero bound values
/// (`BOUND_VALUES_WALKED`), while new values, rebuilt lists, DPI changes, or invalidated digests
/// trigger a single walk and send when changed.
#[test]
fn a6_26_a_frame_with_nothing_written_walks_no_bound_value() {
    let walked = || BOUND_VALUES_WALKED.with(std::cell::Cell::get);
    let sync = |lw: &mut LayoutWindow| synchronize_gpu_values(lw, &mut WrTransaction::new());
    let mut lw = window();
    let (a, b) = (OpacityKey::unique(), OpacityKey::unique());
    bind_opacity(&mut lw, 0, a, 0.25);
    bind_opacity(&mut lw, 1, b, 0.75);

    let before = walked();
    assert!(sync(&mut lw), "the first set is sent");
    let per_walk = walked() - before;
    assert!(per_walk >= 2, "the two opacities at least: {per_walk}");

    // Unchanged state: three frames skip walking and sending.
    let before = walked();
    for _ in 0..3 {
        assert!(!sync(&mut lw));
    }
    assert_eq!(walked() - before, 0, "nothing was written: no value is walked");

    // The value it has, written again (a thumb that stays, a fade in its hold).
    bind_opacity(&mut lw, 0, a, 0.25);
    assert!(!sync(&mut lw));
    assert_eq!(walked() - before, 0, "the same value is no write");

    // Another value, straight into the public maps: one walk, and the set is sent.
    bind_opacity(&mut lw, 0, a, 0.5);
    assert!(sync(&mut lw), "a value moved");
    assert_eq!(walked() - before, per_walk);
    assert!(!sync(&mut lw));
    assert_eq!(walked() - before, per_walk, "and no walk after it");

    // The root's list built again with the same items and the same values.
    let rebuilt = Arc::new((*lw.layout_results[&DomId::ROOT_ID].display_list).clone());
    lw.layout_results.get_mut(&DomId::ROOT_ID).expect("the root").display_list = rebuilt;
    let before = walked();
    assert!(!sync(&mut lw), "the same set: nothing to send");
    assert_eq!(walked() - before, per_walk, "another list: its values are walked");
    assert!(!sync(&mut lw));
    assert_eq!(walked() - before, per_walk);

    // Another scale: other device px, walked and sent.
    lw.current_window_state.size.dpi = 192;
    let before = walked();
    assert!(sync(&mut lw), "another scale is another set");
    assert_eq!(walked() - before, per_walk);

    // A full frame forgets what was sent.
    lw.gpu_state_manager.invalidate_submitted_digests();
    let before = walked();
    assert!(sync(&mut lw));
    assert_eq!(walked() - before, per_walk);
    assert!(!sync(&mut lw));
    assert_eq!(walked() - before, per_walk);
}

// A4-31: async display list dispatch without overtaking scenes in flight

mod a_settle_sent_without_the_wait {
    //! Models WebRender's scene-builder and render-backend queues (`frame_schedule::Wires`) over
    //! two zoom settles to verify transaction ordering and image lifetime invariants.

    use std::time::{Duration, Instant};

    use webrender::render_api::ResourceUpdate;

    use super::*;
    use crate::desktop::shell2::common::frame_schedule::{
        FramePass, FrameSchedule, FrameSend, FrameShape, Wires,
    };

    /// What a pass handed the renderer: images added, given new pixels and
    /// deleted, and whether a display list went.
    type Handed = (usize, usize, usize, bool);

    struct Shell {
        view: Recorder,
        schedule: FrameSchedule,
        wires: Wires<WrTransaction>,
        handed: Vec<Handed>,
        /// How many of the applied transactions the recorder has taken.
        taken: usize,
        /// The passes that were sent without the wait.
        without_the_wait: usize,
        /// `AZ_WR_SYNC_SCENE=1`.
        in_step: bool,
        now: Instant,
    }

    impl Shell {
        fn new(in_step: bool) -> Self {
            let view = Recorder::new(1.0);
            // Whatever this thread counted before is not this window's.
            publish_gpu_frame(&view.window, 0, 0, 0);
            Self {
                view,
                schedule: FrameSchedule::new(),
                wires: Wires::new(),
                handed: Vec::new(),
                taken: 0,
                without_the_wait: 0,
                in_step,
                now: Instant::now(),
            }
        }

        /// The send of a pass, as `MacOSWindow::render_and_present_in_draw_rect`
        /// makes it: ask the schedule, route, send, wait if told to.
        fn pass(&mut self, mut txn: WrTransaction, first_frame: bool) -> FrameSend {
            let n = self.handed.len();
            let shape = FrameShape::of(&txn, false);
            let said = self.schedule.on_send(
                shape,
                FramePass {
                    forced_sync: self.in_step || first_frame,
                    frame_waiting: false,
                    now: self.now,
                },
            );
            said.route(&mut txn);

            let (mut added, mut updated, mut deleted) = (0, 0, 0);
            for update in &txn.resource_updates {
                match update {
                    ResourceUpdate::AddImage(_) => added += 1,
                    ResourceUpdate::UpdateImage(_) => updated += 1,
                    ResourceUpdate::DeleteImage(_) => deleted += 1,
                    _ => {}
                }
            }
            self.handed.push((added, updated, deleted, shape.scene.is_some()));

            let takes_queue = txn.takes_scene_builder_queue();
            assert!(
                takes_queue || !self.wires.anything_queued(),
                "pass {n} goes straight to the render backend, past what waits in the scene \
                 builder's queue"
            );
            let _ = self.wires.send(takes_queue, shape.scene.is_some(), txn);
            if said.flush {
                self.wires.drain();
            } else {
                self.without_the_wait += 1;
            }
            self.the_renderer_takes_what_arrived();
            if said.render {
                // No pass has a frame waiting here, so a pass that draws is
                // one that waited: its frame is of everything sent so far,
                // the last display list included.
                assert!(
                    !self.wires.anything_queued() && self.schedule.scene_in_flight().is_none(),
                    "pass {n} draws while a display list is still on its way"
                );
            }
            said
        }

        /// The render backend applies what reached it, in the order it
        /// arrived: the recorder fails on an update of an image it does not
        /// hold.
        fn the_renderer_takes_what_arrived(&mut self) {
            assert!(self.wires.in_order(), "applied in another order than sent");
            while self.taken < self.wires.applied.len() {
                let _ = self.view.take(&self.wires.applied[self.taken].1);
                self.taken += 1;
            }
        }

        /// The pass of a frame whose layout was made again.
        fn full(&mut self, first_frame: bool) -> FrameSend {
            let mut txn = WrTransaction::new();
            build_full_transaction(&mut txn, &mut self.view.window, &OptionGlContextPtr::None)
                .expect("the full transaction");
            self.pass(txn, first_frame)
        }

        /// Runs a lightweight frame transaction; returns `None` if no changes occurred.
        fn lightweight(&mut self) -> Option<FrameSend> {
            let mut txn = WrTransaction::new();
            let frame = build_lightweight_transaction(
                &mut txn,
                &mut self.view.window,
                &OptionGlContextPtr::None,
            )
            .expect("the lightweight transaction");
            if frame.changed {
                Some(self.pass(txn, false))
            } else {
                None
            }
        }

        /// The scene builder gets as far as the scene in flight, the
        /// renderer's wake brings a pass, and the renderer reports the
        /// scene's epoch: what the shell does then.
        fn the_scene_lands(&mut self) {
            let Some((_, epoch)) = self.schedule.scene_in_flight() else {
                return;
            };
            self.wires.drain_through_the_scene();
            self.the_renderer_takes_what_arrived();
            if self.schedule.on_published(|_| Some(epoch)) {
                self.view
                    .window
                    .gpu_state_manager
                    .invalidate_submitted_digests();
            }
        }

        /// Drives lightweight passes and scene landings until no halos remain owed and a pass is empty
        /// (also covers 1x follow-up frames that emit their own display list as a scene in flight).
        fn come_to_rest(&mut self) {
            for _ in 0..60 {
                let sent = self.lightweight();
                self.the_scene_lands();
                if sent.is_none() && !self.view.window.gpu_state_manager.halos_owed {
                    return;
                }
            }
            panic!("the window does not come to rest");
        }
    }

    /// Runs two zoom settles on a dedicated thread (isolating thread-local halo budgets and GPU
    /// counters) and returns all handed transactions plus the count of un-flushed passes.
    fn two_settles(in_step: bool) -> (Vec<Handed>, usize) {
        std::thread::spawn(move || {
            draw_this_many_halos_a_frame_in_this_thread(4);
            let mut shell = Shell::new(in_step);
            shell.view.window.text_halo_store.text_halo_slots(true);
            let key = OpacityKey::unique();

            // The window's first frame is in step, whatever it sends.
            shell.view.lay_out(labels(12, 1.0));
            let first = shell.full(true);
            assert!(first.flush && first.render, "the first frame is drawn by its pass");
            shell.come_to_rest();

            // The zoom settles at 1.5: a new list, and four halos a frame.
            shell.view.lay_out(labels(12, 1.5));
            let settle = shell.full(false);
            assert_eq!(
                (settle.flush, settle.render),
                (in_step, in_step),
                "a display list waits only when the pass must be in step"
            );
            assert_eq!(shell.schedule.scene_in_flight().is_some(), !in_step);
            assert!(
                shell.view.window.gpu_state_manager.halos_owed,
                "premise: the settle left halos for the frames that follow"
            );
            // Queue two halo follow-up frames behind the in-flight scene (`add_image` / `update_image`
            // verified by `Shell::pass` and the recorder).
            for _ in 0..2 {
                let _ = shell.lightweight();
            }
            shell.the_scene_lands();
            shell.come_to_rest();

            // Second view with no labels (no halos owed), followed by a value-only zoom step
            // while the scene is still in flight.
            shell.view.lay_out(Dom::create_body().with_child(
                Dom::create_div().with_css("width: 40px; height: 20px; background: #3366cc;"),
            ));
            let settle = shell.full(false);
            assert_eq!(settle.flush, in_step);
            assert!(
                !shell.view.window.gpu_state_manager.halos_owed,
                "premise: no halo is left, the next pass carries values only"
            );
            bind_opacity(&mut shell.view.window, 0, key, 0.5);
            let step = shell.lightweight().expect("a value that moved is a frame");
            assert_eq!(shell.handed.last(), Some(&(0, 0, 0, false)), "premise: values only");
            assert_eq!(
                (step.through_scene_builder, step.flush, step.render),
                (!in_step, in_step, in_step),
                "a zoom step behind a scene in flight queues behind it and is not drawn yet"
            );
            shell.the_scene_lands();
            // The step after the scene landed: the one before may still be
            // queued, so this one takes the queue too, and is waited for.
            bind_opacity(&mut shell.view.window, 0, key, 0.75);
            let step = shell.lightweight().expect("a value that moved is a frame");
            assert_eq!(
                (step.through_scene_builder, step.flush, step.render),
                (!in_step, true, true)
            );
            shell.come_to_rest();

            // At rest: no queued work, no frames in flight, and the schedule stays idle.
            assert!(!shell.wires.anything_queued());
            assert!(!shell.schedule.unsettled());
            assert!(!shell.schedule.valve_due(shell.now + Duration::from_secs(3600)));
            assert!(shell.lightweight().is_none(), "an idle window sends nothing");
            assert_eq!(shell.taken, shell.wires.applied.len());
            (shell.handed, shell.without_the_wait)
        })
        .join()
        .expect("the shell's thread")
    }

    /// A4-31: verifies that async display-list dispatch delivers the exact same non-empty resources
    /// and lists in the same order as `AZ_WR_SYNC_SCENE=1` without overtaking scenes in flight,
    /// updating unadded images, or drawing while a display list is pending.
    #[test]
    fn a4_31_a_settle_sent_without_the_wait_hands_over_the_same_things_in_the_same_order() {
        let (in_step, waited_for_none) = two_settles(true);
        let (without, sent_without_the_wait) = two_settles(false);
        assert_eq!(waited_for_none, 0, "AZ_WR_SYNC_SCENE=1: every pass waits");
        assert!(
            sent_without_the_wait >= 3,
            "premise: the two settles and a pass behind them went without the wait: \
             {sent_without_the_wait}"
        );

        // A pass that handed over values and offsets only is not compared:
        // after a scene landed the window sends those once more.
        let things = |passes: &[Handed]| -> Vec<Handed> {
            passes
                .iter()
                .copied()
                .filter(|pass| *pass != (0, 0, 0, false))
                .collect()
        };
        assert_eq!(things(&without), things(&in_step));
        assert!(
            things(&in_step).iter().filter(|pass| pass.3).count() >= 3,
            "premise: a list per view at the least"
        );
    }
}

// A4-29: zoom frames served from cached tiles

mod a_views_zoom_frame {
    //! Tests zoom-frame tracking for a virtual view whose root carries a scale/translate transform.

    use azul_core::{
        callbacks::{VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
        geom::{LogicalPosition, LogicalRect},
        refany::RefAny,
        transform::ComputedTransform3D,
    };
    use azul_layout::managers::gpu_state::ZoomFrameState;
    use webrender::api::PropertyBindingId;

    use super::*;
    use crate::desktop::compositor2::ZOOM_FRAMES;

    /// The picture: a root that carries a transform, and sixty boxes in it.
    extern "C" fn picture(_data: RefAny, info: VirtualViewCallbackInfo) -> VirtualViewReturn {
        let mut root = Dom::create_div()
            .with_css("transform: translate(0px, 0px); transform-origin: 0px 0px;");
        for i in 0..60 {
            root = root.with_child(Dom::create_div().with_css(if i % 2 == 0 {
                "height: 20px; background: #3366cc;"
            } else {
                "height: 20px; background: #cc6633;"
            }));
        }
        let rect = LogicalRect::new(LogicalPosition::zero(), info.bounds.logical_size);
        VirtualViewReturn::with_dom(root, rect, rect)
    }

    /// A host page: a bar, and the view over the rest.
    pub(super) fn window() -> LayoutWindow {
        let mut dom = Dom::create_body()
            .with_child(Dom::create_div().with_css("height: 30px; background: #444444;"))
            .with_child(
                Dom::create_virtual_view(RefAny::new(()), VirtualViewCallback::create(picture))
                    .with_css("width: 300px; height: 200px;"),
            );
        let styled_dom = StyledDom::create(&mut dom, azul_css::css::Css::empty());
        let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
        let mut ws = FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(400.0, 300.0);
        lw.current_window_state = ws.clone();
        lw.layout_new_generation(
            styled_dom,
            &ws,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the host lays out");
        lw
    }

    pub(super) fn view_of(lw: &LayoutWindow) -> DomId {
        *lw.layout_results
            .keys()
            .find(|dom| **dom != DomId::ROOT_ID)
            .expect("the view's own DOM is laid out")
    }

    /// The view's zoom frame as the window has it recorded.
    pub(super) fn zoom_of(lw: &LayoutWindow) -> Option<ZoomFrameState> {
        lw.gpu_state_manager.zoom_frames.get(&view_of(lw)).copied()
    }

    /// The app writes `matrix` as the transform of the view's root (what
    /// `set_css_property` of a GPU-only value does).
    pub(super) fn write_zoom(lw: &mut LayoutWindow, node: NodeId, matrix: ComputedTransform3D) {
        let view = view_of(lw);
        let cache = lw.gpu_state_manager.get_or_create_cache(view);
        cache.css_current_transform_values.insert(node, matrix);
    }

    pub(super) fn scaled(s: f32, tx: f32, ty: f32) -> ComputedTransform3D {
        let mut m = ComputedTransform3D::IDENTITY;
        m.m[0][0] = s;
        m.m[1][1] = s;
        m.m[3][0] = tx;
        m.m[3][1] = ty;
        m
    }

    pub(super) fn turned() -> ComputedTransform3D {
        let mut m = ComputedTransform3D::IDENTITY;
        m.m[0][0] = 0.0;
        m.m[0][1] = 1.0;
        m.m[1][0] = -1.0;
        m.m[1][1] = 0.0;
        m
    }

    /// What a transaction carries, read off it: the display list it sends (its
    /// pipeline's DOM), whether the value of `key` is among its bound values,
    /// and what it tells the renderer about a zoom of `key`'s frame.
    pub(super) struct Carried {
        pub(super) list_of: Option<u32>,
        pub(super) value: Option<webrender::api::units::LayoutTransform>,
        pub(super) zooming: Vec<bool>,
    }

    pub(super) fn carried(txn: WrTransaction, key: usize) -> Carried {
        let list_of = txn.first_display_list().map(|(pipeline, _)| pipeline.0);
        let (mut value, mut zooming) = (None, Vec::new());
        for op in txn.get_frame_ops() {
            match op {
                FrameMsg::AppendDynamicProperties(properties) => {
                    value = properties
                        .transforms
                        .iter()
                        .find(|v| v.key.id == PropertyBindingId::new(key as u64))
                        .map(|v| v.value)
                        .or(value);
                }
                FrameMsg::SetIsTransformAsyncZooming(is, id)
                    if id == PropertyBindingId::new(key as u64) =>
                {
                    zooming.push(is);
                }
                _ => {}
            }
        }
        Carried {
            list_of,
            value,
            zooming,
        }
    }

    /// Runs a lightweight transaction on `lw` without layout.
    pub(super) fn step(lw: &mut LayoutWindow, key: usize) -> (bool, Carried) {
        let mut txn = WrTransaction::new();
        let frame = build_lightweight_transaction(&mut txn, lw, &OptionGlContextPtr::None)
            .expect("the lightweight transaction");
        (frame.changed, carried(txn, key))
    }

    /// A4-29: verifies scale/translate zoom steps emit only dynamic transform values (no display
    /// list), whereas non-scale/translate transforms (e.g. rotation) resend the view's list in the
    /// same transaction without declaring a zoom frame (`AZ_WR_ZOOM_TILES=0` disables zoom frames).
    #[test]
    fn a4_29_a_zoom_step_is_a_value_and_a_turn_sends_the_list_with_it() {
        ZOOM_FRAMES.with(|on| on.set(Some(true)));
        let mut lw = window();
        let view = view_of(&lw);
        publish_gpu_frame(&lw, 0, 0, 0);

        let mut txn = WrTransaction::new();
        build_full_transaction(&mut txn, &mut lw, &OptionGlContextPtr::None)
            .expect("the full transaction");
        let zoom = zoom_of(&lw).expect("the view's root frame is its zoom frame");
        assert_eq!((zoom.scale, zoom.zooming), (1.0, false));
        assert!(
            !lw.gpu_state_manager.zoom_frames.contains_key(&DomId::ROOT_ID),
            "the window's own list has no zoom frame"
        );
        assert_eq!(lw.gpu_state_manager.zoom_frames.len(), 1);
        count_transaction(&txn);
        publish_gpu_frame(&lw, 0, 0, 0);
        assert_eq!(lw.frame_clock.gpu_last().lists_translated, 2, "the host's and the view's");

        // A zoom step: scale 1.25 about a point, i.e. a scale and a shift.
        write_zoom(&mut lw, zoom.node, scaled(1.25, -40.0, -25.0));
        let (changed, sent) = step(&mut lw, zoom.key);
        assert!(changed, "the value moved: a frame");
        assert_eq!(sent.list_of, None, "a zoom step sends no display list");
        let value = sent.value.expect("the frame's new value is in the transaction");
        assert_eq!((value.m11, value.m22, value.m41, value.m42), (1.25, 1.25, -40.0, -25.0));
        publish_gpu_frame(&lw, 0, 0, 0);
        let counted = lw.frame_clock.gpu_last();
        assert_eq!((counted.lists_translated, counted.items_translated), (0, 0));
        assert_eq!(zoom_of(&lw).map(|z| z.key), Some(zoom.key), "still the view's zoom frame");

        // The app turns the picture: not a scale and a translation any more.
        write_zoom(&mut lw, zoom.node, turned());
        let (changed, sent) = step(&mut lw, zoom.key);
        assert!(changed);
        assert_eq!(
            sent.list_of,
            Some(view.inner as u32),
            "the view's list goes with the value that breaks the promise"
        );
        let value = sent.value.expect("and the value is in the same transaction");
        assert_eq!((value.m11, value.m12), (0.0, 1.0));
        assert_eq!(zoom_of(&lw), None, "the list the renderer holds now declares no zoom frame");

        // Back to a plain matrix: the frame is not declared again by itself
        // (the list the renderer holds is the one without it) ...
        write_zoom(&mut lw, zoom.node, scaled(1.5, 0.0, 0.0));
        let (_, sent) = step(&mut lw, zoom.key);
        assert_eq!(sent.list_of, None);
        assert_eq!(zoom_of(&lw), None);

        // With AZ_WR_ZOOM_TILES=0, no zoom frame is declared.
        ZOOM_FRAMES.with(|on| on.set(Some(false)));
        let mut off = window();
        let mut txn = WrTransaction::new();
        build_full_transaction(&mut txn, &mut off, &OptionGlContextPtr::None)
            .expect("the full transaction");
        ZOOM_FRAMES.with(|on| on.set(None));
        assert!(off.gpu_state_manager.zoom_frames.is_empty(), "AZ_WR_ZOOM_TILES=0");
    }

    /// A4-29: verifies async-zooming flags are emitted once when scale changes (never for pans),
    /// suppressed while idle before `ZOOM_SETTLE_US`, cleared once when scale settles or when a
    /// new display list replaces the view, and cleared from `frames_owed()` afterward.
    #[test]
    fn a4_29_the_renderer_is_told_when_a_zoom_begins_and_when_it_has_come_to_rest() {
        use crate::desktop::wr_translate2::{follow_zoom_gestures, ZOOM_SETTLE_US};

        ZOOM_FRAMES.with(|on| on.set(Some(true)));
        let mut lw = window();
        let view = view_of(&lw);
        let mut txn = WrTransaction::new();
        build_full_transaction(&mut txn, &mut lw, &OptionGlContextPtr::None)
            .expect("the full transaction");
        let zoom = zoom_of(&lw).expect("premise: the view's root frame is its zoom frame");
        assert!(carried(txn, zoom.key).zooming.is_empty(), "a new list says nothing of a zoom");
        assert!(!lw.gpu_state_manager.frames_owed());

        // A shift alone (a pan carried by the transform): a value, no gesture.
        write_zoom(&mut lw, zoom.node, scaled(1.0, 30.0, 0.0));
        let (changed, sent) = step(&mut lw, zoom.key);
        assert!(changed && sent.value.is_some());
        assert!(sent.zooming.is_empty(), "a shift is the compositor's: nothing to tell");
        assert!(!lw.gpu_state_manager.frames_owed());

        // Three steps of a zoom: "zooming" on the first, no flag change after.
        let mut said = Vec::new();
        for scale in [1.1, 1.21, 1.331] {
            write_zoom(&mut lw, zoom.node, scaled(scale, 30.0, 0.0));
            let (changed, sent) = step(&mut lw, zoom.key);
            assert!(changed);
            assert_eq!(sent.list_of, None, "scale {scale}: a step sends no list");
            said.extend(sent.zooming);
            assert!(lw.gpu_state_manager.frames_owed(), "scale {scale}: the zoom runs");
        }
        assert_eq!(said, [true], "told once that the frame is being zoomed");
        let running = zoom_of(&lw).expect("the frame");
        assert!(running.zooming);
        assert_eq!(running.scale, 1.331);

        // Pass while zoom is idle before settling: no transaction to send.
        // Stamp changed_at_us in the far future so no slow machine triggers settle early.
        let stamp = |lw: &mut LayoutWindow, at: u64| {
            lw.gpu_state_manager
                .zoom_frames
                .get_mut(&view)
                .expect("the frame")
                .changed_at_us = at;
        };
        stamp(&mut lw, u64::MAX);
        let (changed, sent) = step(&mut lw, zoom.key);
        assert!(!changed, "nothing moved: the shell drops this transaction");
        assert!(sent.zooming.is_empty());
        assert!(lw.gpu_state_manager.frames_owed());

        // Clock boundary: silent 1 us before settle time, emitted once at settle time.
        let last_change = 5_000_000;
        stamp(&mut lw, last_change);
        let mut txn = WrTransaction::new();
        assert!(!follow_zoom_gestures(&mut txn, &mut lw, last_change + ZOOM_SETTLE_US - 1));
        assert!(carried(txn, zoom.key).zooming.is_empty());
        let mut txn = WrTransaction::new();
        assert!(
            follow_zoom_gestures(&mut txn, &mut lw, last_change + ZOOM_SETTLE_US),
            "the zoom came to rest: a reason for a frame"
        );
        assert_eq!(carried(txn, zoom.key).zooming, [false]);
        assert!(!lw.gpu_state_manager.frames_owed(), "nothing is owed for the zoom any more");
        let mut txn = WrTransaction::new();
        assert!(!follow_zoom_gestures(&mut txn, &mut lw, last_change + 10 * ZOOM_SETTLE_US));
        assert!(carried(txn, zoom.key).zooming.is_empty(), "told once");

        // A zoom that is running when the view's list goes again (the app's
        // own settle render): the mark is taken back with the new list.
        write_zoom(&mut lw, zoom.node, scaled(2.0, 0.0, 0.0));
        let (_, sent) = step(&mut lw, zoom.key);
        assert_eq!(sent.zooming, [true]);
        let _ = lw.gpu_state_manager.stale_display_lists.insert(view);
        let (changed, sent) = step(&mut lw, zoom.key);
        ZOOM_FRAMES.with(|on| on.set(None));
        assert!(changed);
        assert_eq!(sent.list_of, Some(view.inner as u32), "premise: the view's list went again");
        assert_eq!(sent.zooming, [false], "the frame of the list before is not being zoomed");
        let again = zoom_of(&lw).expect("the new list declares the frame again");
        assert!(!again.zooming && again.scale == 2.0);
        assert!(!lw.gpu_state_manager.frames_owed());
    }
}
