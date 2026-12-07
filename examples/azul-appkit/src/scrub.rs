//! A strip of labels a finger scrubs along (feature `azul`): the index of letters beside a long alphabetical list, as a phone's address
//! book has it - a finger put on the strip jumps to the letter under it, drags along it and the list follows, and a bubble beside the
//! strip says which letter that is. The strip is as wide as a finger needs ([`TOUCH_WIDTH`], 48 dp) while the letters stay narrow, its
//! letters keep their size at every system text size (the strip caps the text scale at 1.0: 26 letters in a window's height do not
//! grow), and a letter that leads nowhere (no contact starts with it) is dimmed and skipped by the scrub, as a tap on it would be.
//!
//! The strip is Dom and nothing else: it keeps no state of its own (a state a rebuild would lose). The app holds a [`Scrub`], builds the
//! strip with [`strip`] and hands every pointer event the strip reports to [`pointer`], which says which stop the finger is over now:
//!
//! ```ignore
//! fn on_scrub(mut app: RefAny, mut info: CallbackInfo, kind: scrub::Pointer) -> Update {
//!     with_app(&mut app, &mut info, |s, info, _| {
//!         let before = (s.scrub.down, s.scrub.at, s.scrub.height);
//!         if let scrub::Picked::Stop(i) = scrub::pointer(&mut s.scrub, kind, info, &s.enabled) {
//!             jump_to(info, i);
//!         }
//!         // the window is rebuilt where the strip's own state changed
//!         (s.scrub.down, s.scrub.at, s.scrub.height) != before
//!     })
//! }
//! // the layout: scrub::strip("jump", "Jump to letter", &stops, touch, &s.scrub, &app, on_scrub)
//! ```
//!
//! The strip reports its own height when it is laid out and when it changes (`Pointer::Size`): a strip too short for all its letters writes
//! every other one (or every third) from the next layout on.
//!
//! A screen reader finds one slider with the current letter as its value and the Up and Down keys step it (the strip is a tab stop); the
//! letters themselves are not announced one by one. The geometry (which slot a point is over, which stop a slot leads to, where the
//! bubble stands) is plain functions, tested without a window.

use azul::{
    dom::{AccessibilityInfo, AccessibilityRole, DomId, DomNodeId, TabIndex, VirtualKeyCode},
    prelude::*,
    str::String as AzString,
};

/// The width of the strip, dp: what a finger needs (48 dp is the floor of a touch target); the letters inside are about 20 dp wide.
pub const TOUCH_WIDTH: f32 = 48.0;
/// The width of the strip for a pointer (a desktop window), dp.
pub const POINTER_WIDTH: f32 = 24.0;
/// The least height of one letter's slot, dp: a strip that would give its letters less shows every other letter, then every third ...
/// (the slots keep their number, so the finger's place and the stop do not change: only the writing is thinned).
pub const MIN_SLOT: f32 = 14.0;
/// The size of the bubble, dp.
const BUBBLE: f32 = 56.0;
/// What the strip is taken to measure before it has been laid out once, dp.
const ASSUMED_HEIGHT: f32 = 420.0;
/// The space above the first slot and under the last, dp.
const PADDING: f32 = 4.0;

/// What the strip keeps between two events; the app holds it (the strip is rebuilt with it at every layout).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scrub {
    /// A finger (or the mouse button) is down on the strip.
    pub down: bool,
    /// The stop the finger is over while it is down.
    pub at: Option<usize>,
    /// The strip's height as it was last laid out, dp (0 before: the strip assumes [`ASSUMED_HEIGHT`] until its first layout is reported).
    pub height: f32,
}

/// What an event of the strip is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    /// The finger touched down or the button went down on the strip.
    Down,
    /// The finger or the pointer moved over the strip (it counts while the finger is down).
    Move,
    /// The finger lifted or the button went up.
    Up,
    /// The pointer left a node of the strip (every event bubbles: a letter's leave reaches the strip too): it ends the touch only where the
    /// pointer is outside the strip then, not where it only went from one letter to the next.
    Leave,
    /// A key stepped the strip: -1 to the stop above, +1 to the one below.
    Step(i32),
    /// The strip was laid out (or its size changed): its height in whole dp.
    Size(u32),
}

/// What the strip made of an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picked {
    /// The finger is over this stop now (it was over another before): the app jumps there.
    Stop(usize),
    /// The finger lifted: the bubble goes.
    Released,
    /// Nothing the app has to do.
    Nothing,
}

/// One stop of the strip: the letter it writes, whether it leads anywhere, and the id of its node (a scenario or a test finds a letter by it).
#[derive(Debug, Clone)]
pub struct Stop {
    pub label: String,
    pub enabled: bool,
    pub id: Option<AzString>,
}

// ---- the geometry (plain) -------------------------------------------------------------------------------------------------------------------

/// The slot a point `y` dp under the strip's top is over, among `count` slots of a strip `height` dp tall: above the strip is the first, below
/// it the last; `None` for no slots or a strip with no height.
#[must_use]
pub fn slot_at(y: f32, height: f32, count: usize) -> Option<usize> {
    if count == 0 || !height.is_finite() || height <= 0.0 || !y.is_finite() {
        return None;
    }
    let fraction = (y / height).clamp(0.0, 1.0);
    // a fraction of exactly 1.0 is the last slot, not one past it
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
    let slot = (fraction * count as f32) as usize;
    Some(slot.min(count - 1))
}

/// The stop a finger over `slot` leads to: the slot itself where it leads anywhere, else the next stop that does (a jump to a letter with no
/// section goes to the next letter that has one), else the nearest one before it; `None` where no stop leads anywhere.
#[must_use]
pub fn nearest_enabled(enabled: &[bool], slot: usize) -> Option<usize> {
    let from = slot.min(enabled.len().saturating_sub(1));
    (from..enabled.len())
        .find(|&i| enabled[i])
        .or_else(|| (0..from).rev().find(|&i| enabled[i]))
}

/// The stop a key steps to from `from` (none yet: from the ends): the next stop that leads anywhere in the direction of `delta` (negative:
/// up), `None` past the last in that direction.
#[must_use]
pub fn step(enabled: &[bool], from: Option<usize>, delta: i32) -> Option<usize> {
    if delta == 0 || enabled.is_empty() {
        return from.filter(|&i| enabled.get(i).copied().unwrap_or(false));
    }
    let down = delta > 0;
    match from {
        None if down => (0..enabled.len()).find(|&i| enabled[i]),
        None => (0..enabled.len()).rev().find(|&i| enabled[i]),
        Some(i) if down => (i.saturating_add(1)..enabled.len()).find(|&j| enabled[j]),
        Some(i) => (0..i.min(enabled.len())).rev().find(|&j| enabled[j]),
    }
}

/// Where the bubble's top stands for the stop `slot`: centred on the slot, kept inside the strip.
#[must_use]
pub fn bubble_top(slot: usize, count: usize, height: f32, bubble: f32) -> f32 {
    if count == 0 || !height.is_finite() || height <= bubble {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    let centre = (slot.min(count - 1) as f32 + 0.5) * height / count as f32;
    (centre - bubble / 2.0).clamp(0.0, height - bubble)
}

/// How many slots lie between two written letters: 1 where every slot has room for its letter, 2 where only every other letter fits ...
#[must_use]
pub fn written_every(count: usize, height: f32, min_slot: f32) -> usize {
    if count == 0 || !height.is_finite() || height <= 0.0 || min_slot <= 0.0 {
        return 1;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, clippy::cast_precision_loss)]
    let fits = (height / min_slot).floor() as usize;
    if fits >= count {
        1
    } else {
        count.div_ceil(fits.max(1))
    }
}

/// Whether the letter of slot `i` is written when every `every`-th is: the first, the last and every `every`-th between.
#[must_use]
pub fn is_written(i: usize, count: usize, every: usize) -> bool {
    every <= 1 || i.is_multiple_of(every) || i + 1 == count
}

// ---- the events -----------------------------------------------------------------------------------------------------------------------------

/// The strip was laid out `height` dp tall: it is kept for the next layout. Whether that is a new height (0, a strip with no room yet, is
/// not kept).
pub fn measured(scrub: &mut Scrub, height: u32) -> bool {
    #[allow(clippy::cast_precision_loss)]
    let height = height as f32;
    if height <= 0.0 || (scrub.height - height).abs() < 0.5 {
        return false;
    }
    scrub.height = height;
    true
}

/// The finger is off the strip: the bubble goes (`Released` where it was down).
fn lift(scrub: &mut Scrub) -> Picked {
    let was_down = scrub.down;
    scrub.down = false;
    scrub.at = None;
    if was_down {
        Picked::Released
    } else {
        Picked::Nothing
    }
}

/// Reads an event of the strip: where the finger is over the strip, which stop that leads to (`enabled`: the stops that lead anywhere), and
/// whether that is a new one. Down and Move put the finger on the strip (Move counts only while it is down), Up lifts it.
pub fn pointer(scrub: &mut Scrub, kind: Pointer, info: &CallbackInfo, enabled: &[bool]) -> Picked {
    match kind {
        Pointer::Up => lift(scrub),
        Pointer::Size(height) => {
            measured(scrub, height);
            Picked::Nothing
        }
        Pointer::Leave => {
            let inside = match (info.get_cursor_relative_to_node().into_option(), info.get_hit_node_rect().into_option()) {
                (Some(at), Some(rect)) => at.x >= 0.0 && at.y >= 0.0 && at.x < rect.size.width && at.y < rect.size.height,
                _ => false,
            };
            if inside {
                Picked::Nothing
            } else {
                lift(scrub)
            }
        }
        Pointer::Step(delta) => match step(enabled, scrub.at, delta) {
            Some(stop) if scrub.at != Some(stop) => {
                scrub.at = Some(stop);
                Picked::Stop(stop)
            }
            _ => Picked::Nothing,
        },
        Pointer::Down | Pointer::Move => {
            if kind == Pointer::Move && !scrub.down {
                return Picked::Nothing;
            }
            let Some(at) = info.get_cursor_relative_to_node().into_option() else {
                return Picked::Nothing;
            };
            let height = info
                .get_hit_node_rect()
                .into_option()
                .map(|r| r.size.height)
                .filter(|h| *h > 0.0)
                .unwrap_or(if scrub.height > 0.0 { scrub.height } else { ASSUMED_HEIGHT });
            scrub.down = true;
            scrub.height = height;
            let Some(stop) = slot_at(at.y, height, enabled.len()).and_then(|slot| nearest_enabled(enabled, slot)) else {
                return Picked::Nothing;
            };
            if scrub.at == Some(stop) {
                Picked::Nothing
            } else {
                scrub.at = Some(stop);
                Picked::Stop(stop)
            }
        }
    }
}

// ---- the strip ------------------------------------------------------------------------------------------------------------------------------

/// What the app hears of the strip: the app's own state, the event, and the kind of it (see [`pointer`]).
pub type Handler = fn(RefAny, CallbackInfo, Pointer) -> Update;

/// What an event's callback carries.
struct EventRef {
    app: RefAny,
    handler: Handler,
    kind: Pointer,
    /// The strip's DOM id (the size event finds its node by it).
    id: String,
}

fn event_ref(app: &RefAny, handler: Handler, kind: Pointer, id: &str) -> RefAny {
    RefAny::new(EventRef { app: app.clone(), handler, kind, id: id.to_string() })
}

/// An event of the strip is the app's handler's.
extern "C" fn on_event(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((app, handler, kind)) = data.downcast_ref::<EventRef>().map(|e| (e.app.clone(), e.handler, e.kind)) else {
        return Update::DoNothing;
    };
    handler(app, info, kind)
}

/// The strip was laid out or resized: its height goes to the app's handler.
extern "C" fn on_size(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((app, handler, id)) = data.downcast_ref::<EventRef>().map(|e| (e.app.clone(), e.handler, e.id.clone())) else {
        return Update::DoNothing;
    };
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, AzString::from(id));
    if node.into_raw() == 0 {
        return Update::DoNothing;
    }
    let Some(rect) = info.get_node_rect(DomNodeId { dom, node }).into_option() else {
        return Update::DoNothing;
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let height = rect.size.height.round().max(0.0) as u32;
    handler(app, info, Pointer::Size(height))
}

/// A key on the focused strip: Up and Down step it, the rest is nobody's.
extern "C" fn on_key(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((app, handler)) = data.downcast_ref::<EventRef>().map(|e| (e.app.clone(), e.handler)) else {
        return Update::DoNothing;
    };
    let Some(key) = info.get_current_keyboard_state().current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    match key {
        VirtualKeyCode::Up => handler(app, info, Pointer::Step(-1)),
        VirtualKeyCode::Down => handler(app, info, Pointer::Step(1)),
        _ => Update::DoNothing,
    }
}

/// The strip: one letter per stop, as wide as a finger ([`TOUCH_WIDTH`]; `touch` false: [`POINTER_WIDTH`]), `name` as its accessible name,
/// the stop the finger is over lit with a bubble beside it. `handler` hears every event (see [`pointer`]).
#[must_use]
pub fn strip(id: &str, name: &str, stops: &[Stop], touch: bool, scrub: &Scrub, app: &RefAny, handler: Handler) -> Dom {
    let width = if touch { TOUCH_WIDTH } else { POINTER_WIDTH };
    let count = stops.len();
    let height = if scrub.height > 0.0 { scrub.height } else { ASSUMED_HEIGHT };
    let every = written_every(count, (height - 2.0 * PADDING).max(0.0), MIN_SLOT);
    let lit = scrub.at.filter(|_| scrub.down);
    let mut column = Dom::create_div()
        .with_id(id)
        .with_css(format!(
            "display: flex; flex-direction: column; flex-shrink: 0; position: relative; width: {width}px; padding: {PADDING}px 0px; \
             box-sizing: border-box; align-items: center; font-size: 11px; --azul-text-scale-max: 1;"
        ))
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_info({
            let mut info = AccessibilityInfo::named(name, AccessibilityRole::Slider);
            if let Some(stop) = scrub.at.or(Some(0)).and_then(|i| stops.get(i)) {
                info = info.with_value(stop.label.as_str());
            }
            info
        });
    for (i, stop) in stops.iter().enumerate() {
        let is_lit = lit == Some(i);
        let weight = if stop.enabled { "font-weight: 700;" } else { "opacity: 0.35;" };
        let ground = if is_lit { "background: system:accent; color: system:accent-text; border-radius: 8px;" } else { "" };
        let text = if is_written(i, count, every) { stop.label.clone() } else { String::new() };
        let mut cell = Dom::create_div()
            .with_css(format!(
                "display: flex; align-items: center; justify-content: center; flex-grow: 1; flex-basis: 0px; min-height: 0px; \
                 width: 28px; cursor: pointer; {weight} {ground}"
            ))
            .with_child(Dom::create_span_with_text(text));
        if let Some(cell_id) = &stop.id {
            cell = cell.with_id(cell_id.clone());
        }
        column.add_child(cell);
    }
    if let Some(i) = lit {
        if let Some(stop) = stops.get(i) {
            let top = bubble_top(i, count, height, BUBBLE);
            column.add_child(
                Dom::create_div()
                    .with_css(format!(
                        "position: absolute; right: {right}px; top: {top}px; width: {BUBBLE}px; height: {BUBBLE}px; \
                         border-radius: {radius}px; background: system:accent; color: system:accent-text; display: flex; \
                         align-items: center; justify-content: center; font-size: 28px; font-weight: 700; \
                         --azul-text-scale-max: 1.3;",
                        right = width + 8.0,
                        radius = BUBBLE / 2.0,
                    ))
                    .with_child(Dom::create_span_with_text(stop.label.as_str())),
            );
        }
    }
    for (filter, kind) in [
        (HoverEventFilter::MouseDown, Pointer::Down),
        (HoverEventFilter::TouchStart, Pointer::Down),
        (HoverEventFilter::MouseMove, Pointer::Move),
        (HoverEventFilter::TouchMove, Pointer::Move),
        (HoverEventFilter::MouseUp, Pointer::Up),
        (HoverEventFilter::TouchEnd, Pointer::Up),
        (HoverEventFilter::MouseLeave, Pointer::Leave),
    ] {
        column.add_callback(EventFilter::Hover(filter), event_ref(app, handler, kind, id), on_event);
    }
    column.add_callback(
        EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
        event_ref(app, handler, Pointer::Step(0), id),
        on_key,
    );
    // The strip does not know its height while the window is laid out: it hears it afterwards and is rebuilt with fewer letters if they crowd.
    for filter in [ComponentEventFilter::AfterMount, ComponentEventFilter::NodeResized] {
        column.add_callback(EventFilter::Component(filter), event_ref(app, handler, Pointer::Size(0), id), on_size);
    }
    column
}

#[cfg(test)]
#[path = "scrub_test.rs"]
mod scrub_test;
