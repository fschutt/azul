//! Where the reader is: the block at the top of the text, and the scroll that puts it there again once
//! the layout of a switch between the flow and the page layout stands.
//!
//! The two views are two different DOMs over the one document (one editing host against one per page),
//! so the scroll offset of the one does not mean anything in the other. A block does: its id is the same
//! in both (`__azwriter_doc-<index>`). The switch takes the block at the top of the text before the
//! layout changes and scrolls that block to the top after.

use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn},
    dom::{DomId, DomNodeId, ScrollIntoViewOptions},
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};

use crate::{app::AppState, ids};

/// How long the scroll waits after the command that switched the view: the layout of the new view is
/// built when the command has returned, and a scroll before it would move the old one.
pub const REVEAL_DELAY_MS: u64 = 80;

/// The most blocks looked at to find the one at the top: a document with more says nothing about its
/// top (the caret's block is used) instead of making every switch walk thousands of nodes.
pub const SCAN_LIMIT: usize = 2000;

/// The node of block `block` of the shown text, once it is laid out.
pub fn block_node(info: &CallbackInfo, block: usize) -> Option<DomNodeId> {
    let dom = DomId { inner: 0 };
    let id = format!("{}{block}", ids::BLOCK_PREFIX);
    let node = info.get_node_id_by_id_attribute(dom, AzString::from(id.as_str()));
    (node.into_raw() != 0).then_some(DomNodeId { dom, node })
}

/// Scrolls the text so that block `block` stands at the top of the window's view of it (an outline row, a page of the sidebar).
pub fn scroll_to_block(info: &mut CallbackInfo, block: usize) {
    if let Some(node) = block_node(info, block) {
        info.scroll_node_into_view(node, ScrollIntoViewOptions::start());
    }
}

/// The first block (of the `blocks` there are) that shows in the window now: the one at the top of the
/// scrolled text. `None` when no block is laid out or none shows.
#[must_use]
pub fn top_block(info: &CallbackInfo, blocks: usize) -> Option<usize> {
    (0..blocks.min(SCAN_LIMIT)).find(|&block| block_node(info, block).is_some_and(|node| info.is_node_visible(node)))
}

/// The block that stands under a tap at `y` (px below the top of a page's box), of the blocks
/// `first..=last` of that page: `tops` gives each one's top edge and its height as the page's box
/// sees them. A tap between two blocks (the paragraph spacing) belongs to the block above; one above
/// the first or below the last belongs to the first or the last.
#[must_use]
pub fn block_at(y: f32, first: usize, blocks: &[(f32, f32)]) -> usize {
    let mut hit = first;
    for (index, (top, height)) in blocks.iter().enumerate() {
        if y >= *top {
            hit = first + index;
        }
        if y < top + height {
            break;
        }
    }
    hit
}

/// Scrolls block `block` to the top of the text when the next layout stands: it is recorded, and a
/// short timer does the scroll.
pub fn reveal_later(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, block: usize) {
    st.reveal_block = Some(block);
    let wait = || Duration::System(SystemTimeDiff::from_millis(REVEAL_DELAY_MS));
    let timer = Timer::create(app.clone(), reveal_tick, info.get_system_time_fn())
        .with_delay(wait())
        .with_interval(wait());
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn reveal_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let block = data.downcast_mut::<AppState>().and_then(|mut st| st.reveal_block.take());
    if let Some(block) = block {
        scroll_to_block(&mut info.callback_info, block);
    }
    TimerCallbackReturn::terminate_unchanged()
}

#[cfg(test)]
#[path = "place_test.rs"]
mod place_test;
