//! Pure scroll state management — the single source of truth for scroll offsets.
//!
//! # Architecture
//!
//! `ScrollManager` is the exclusive owner of all scroll state. Other modules
//! interact with scrolling only through its public API:
//!
//! - **Platform shell** (macos/events.rs, etc.): Calls `record_scroll_from_hit_test()` to queue
//!   trackpad/mouse wheel input for the physics timer.
//! - **Scroll physics timer** (`scroll_timer.rs)`: Consumes inputs via `ScrollInputQueue`, applies
//!   physics, and pushes `CallbackChange::ScrollTo` for each updated node.
//! - **Event processing** (`event_v2.rs)`: Processes `ScrollTo` changes, sets scroll positions, and
//!   checks `VirtualView` re-invocation transparently.
//! - **Drag autoscroll** (`shell2/common/event.rs`): while a text-selection drag is held past a
//!   container's edge, a 60Hz timer pushes `CallbackChange::ScrollTo`. It does NOT go through the
//!   gesture manager — an earlier `AutoScrollDirection` design did, and was documented here long
//!   after it stopped being constructed anywhere.
//! - **Render loop**: Calls `tick()` every frame to advance easing animations.
//! - **`WebRender` sync** (`wr_translate2.rs)`: Reads offsets via `get_scroll_states_for_dom()` to
//!   synchronize scroll frames.
//! - **Layout** (cache.rs): Registers scroll nodes via `register_or_update_scroll_node()` after
//!   layout completes.
//!
//! # Scroll Flow
//!
//! ```text
//! Platform Event Handler
//!   → record_scroll_from_hit_test() → ScrollInputQueue
//!   → starts SCROLL_MOMENTUM_TIMER_ID if not running
//!
//! Timer fires (every ~16ms):
//!   → queue.take_all() → physics integration
//!   → push_change(CallbackChange::ScrollTo)
//!
//! ScrollTo processing (event_v2.rs):
//!   → scroll_manager.set_scroll_position()
//!   → virtual_view_manager.check_reinvoke() (transparent VirtualView support)
//!   → repaint
//! ```
//!
//! This module provides:
//! - Smooth scroll animations with easing
//! - Event source classification for scroll events
//! - Scrollbar geometry and hit-testing
//! - Virtual scroll bounds for `VirtualView` nodes

use alloc::collections::BTreeMap;
#[cfg(feature = "std")]
use alloc::vec::Vec;
#[cfg(feature = "std")]
use std::sync::{Arc, Mutex};

use azul_core::{
    dom::{DomId, DomNodeId, NodeId, ScrollbarOrientation},
    events::{EasingFunction, EventData, EventType, ScrollPhase, SyntheticEvent},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    hit_test::ScrollPosition,
    styled_dom::NodeHierarchyItemId,
    task::{Duration, Instant},
};
use azul_css::impl_option;

use crate::{
    managers::{
        fling::{fling_speed, FlingCurve},
        gesture::GestureConfig,
        hover::InputPointId,
    },
    solver3::{
        layout_tree::{LayoutNodeId, LayoutTree},
        scrollbar::{
            compute_scrollbar_geometry_with_button_size, ScrollbarPresence, ScrollbarRequirements,
        },
    },
};

/// How long a burst of wheel clicks stays latched to its box after the last
/// click: Chrome's wheel scroll-latching transaction. A wheel has no phases,
/// so silence is the only end of its gesture.
const WHEEL_LATCH_TIMEOUT_MS: u64 = 500;

/// How far the pointer may move during a wheel burst before the next click
/// starts a new gesture under it (Chrome's wheel latching slop region).
const WHEEL_LATCH_SLOP_PX: f32 = 10.0;

/// How long a trackpad gesture may go silent before its latch is dropped.
/// The backends end a gesture with `TrackpadEnd`, and the OS momentum starts
/// within a frame or two of the lift; this only bounds a lost end.
const TRACKPAD_LATCH_TIMEOUT_MS: u64 = 1000;

// ============================================================================
// Scroll Input Types (for timer-based physics architecture)
// ============================================================================

/// Classifies the source of a scroll input event.
///
/// This determines how the scroll physics timer processes the input:
/// - `TrackpadContinuous`: The OS already applies momentum — set position directly
/// - `WheelDiscrete`: Mouse wheel clicks — apply as impulse with momentum decay
/// - `Programmatic`: API-driven scroll — apply with optional easing animation
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollInputSource {
    /// Continuous trackpad gesture (macOS precise scrolling).
    /// Position is set directly — the OS handles momentum/physics.
    TrackpadContinuous,
    /// The OS momentum tail after the fingers lifted (macOS
    /// `momentumPhase == Began | Changed`).
    ///
    /// Moves the content like
    /// `TrackpadContinuous` while the node is in range; the first delta that
    /// pushes past an edge hands the axis to the rubber-band spring (with the
    /// delta's velocity as the bump) and every later momentum delta on that
    /// node is dropped — the OS momentum knows nothing about our edge, and a
    /// spring it kept interrupting was never seen by the user.
    TrackpadMomentum,
    /// Trackpad gesture ended (fingers lifted off trackpad).
    /// Triggers spring-back if the scroll position is past the bounds
    /// (rubber-banding overshoot). The OS sends this when
    /// `NSEventPhaseEnded` or momentumPhaseEnded is detected.
    TrackpadEnd,
    /// The last finger left a touch screen while it moved (`delta` carries its SPEED in px per second, not a
    /// distance): the box rolls on by itself on the system's curve. A screen has no driver that sends the tail as
    /// [`Self::TrackpadMomentum`], so the physics makes it. Sent by [`ScrollManager::record_touch_lift`].
    TouchFling(FlingCurve),
    /// A finger came down while something rolled: it stops where it is.
    /// Sent by [`ScrollManager::catch_fling`].
    TouchCatch,
    /// Discrete mouse wheel steps (Windows/Linux mouse wheel).
    /// Applied as velocity impulse with momentum decay.
    WheelDiscrete,
    /// Programmatic scroll (scrollTo API, keyboard Page Up/Down).
    /// Applied with optional easing animation.
    Programmatic,
    /// Animated scroll toward an ABSOLUTE target offset (`delta` carries
    /// the target, not a delta): the physics timer seeks it with a
    /// critically-damped spring, so scroll-to-caret / scroll-to-page /
    /// find-result navigation glide instead of jumping, and a retarget
    /// mid-flight keeps the current velocity (no restart). Produced by
    /// `LayoutWindow::scroll_to_animated`.
    AnimateTo,
}

impl ScrollInputSource {
    /// The (fingers, momentum) phases this source implies, for
    /// [`ScrollManager::pending_wheel_phase`]: a finger delta is `Changed`, a
    /// momentum delta a momentum `Changed`, the end of a touch `Ended`, and
    /// anything else no gesture. A backend that has the OS's own phases
    /// (`Began`, and which of the two ended) replaces these.
    #[must_use]
    pub const fn scroll_phases(self) -> (ScrollPhase, ScrollPhase) {
        match self {
            Self::TrackpadContinuous => (ScrollPhase::Changed, ScrollPhase::None),
            Self::TrackpadMomentum => (ScrollPhase::None, ScrollPhase::Changed),
            Self::TrackpadEnd | Self::TouchFling(_) => (ScrollPhase::Ended, ScrollPhase::None),
            Self::WheelDiscrete | Self::Programmatic | Self::AnimateTo | Self::TouchCatch => {
                (ScrollPhase::None, ScrollPhase::None)
            }
        }
    }

    /// Whether this input is the USER moving the view with their own hand.
    ///
    /// The gesture sources are; the two engine ones are not. A caret
    /// glide (`AnimateTo`) and an app's `scroll_to` (`Programmatic`) are the
    /// engine moving the view on somebody's behalf, and a reveal that ends up
    /// in this queue must not be read back as the user having scrolled away
    /// from it.
    #[must_use]
    pub const fn is_user_scroll(self) -> bool {
        matches!(
            self,
            Self::TrackpadContinuous
                | Self::TrackpadMomentum
                | Self::TrackpadEnd
                | Self::TouchFling(_)
                | Self::TouchCatch
                | Self::WheelDiscrete
        )
    }
}

/// WHERE a scroll input physically came from - distinct from
/// [`ScrollInputSource`], which is the PROCESSING model. Different devices
/// deserve different curves (a wheel step animated with the trackpad's
/// long spring feels jarring), and accessibility drivers / test harnesses
/// need to identify themselves for correct treatment and diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollInputDevice {
    /// Discrete physical mouse wheel clicks.
    MouseWheel,
    /// Trackpad / precision touchpad gestures.
    Touchpad,
    /// Direct touchscreen panning.
    Touchscreen,
    /// Keyboard navigation (PageUp/PageDown/arrows/Home/End).
    Keyboard,
    /// Assistive technology (screen readers, switch access).
    Accessibility,
    /// An automated test driver (e2e harness, CI scenarios).
    TestDriver,
    /// API-driven (`scroll_to` / `scroll_to_animated` from app code).
    Programmatic,
    /// Origin unknown (legacy producers). Treated like `MouseWheel` for
    /// curve selection on discrete inputs.
    #[default]
    Unknown,
}

/// A single scroll input event to be processed by the physics timer.
///
/// Scroll inputs are recorded by the platform event handler and consumed
/// by the scroll physics timer callback. This decouples input recording
/// from physics simulation.
#[derive(Debug, Clone)]
pub struct ScrollInput {
    /// DOM containing the scrollable node
    pub dom_id: DomId,
    /// Target scroll node
    pub node_id: NodeId,
    /// Scroll delta (positive = scroll down/right)
    pub delta: LogicalPosition,
    /// When this input was recorded
    pub timestamp: Instant,
    /// How this input should be processed
    pub source: ScrollInputSource,
    /// Where this input physically came from (curve selection,
    /// accessibility, diagnostics).
    pub device: ScrollInputDevice,
}

/// Thread-safe queue for scroll inputs, shared between event handlers and timer callbacks.
///
/// Event handlers push inputs, the physics timer pops them. Protected by a Mutex
/// so that the timer callback (which only has `&CallbackInfo` / `*const LayoutWindow`)
/// can still consume pending inputs without needing `&mut`.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Default)]
pub struct ScrollInputQueue {
    inner: Arc<Mutex<Vec<ScrollInput>>>,
    /// The boxes a page that was built again has numbered anew since the physics last looked, by the number the physics
    /// knows; `None` for one that is gone ([`Self::take_renumbered`]).
    renumbered: Arc<Mutex<RenumberedBoxes>>,
}

/// A box's number before a page was built again, and after.
pub type RenumberedBoxes = BTreeMap<(DomId, NodeId), Option<NodeId>>;

#[cfg(feature = "std")]
impl ScrollInputQueue {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Vec::new())),
            renumbered: Arc::new(Mutex::new(BTreeMap::new())),
        }
    }

    /// The nodes of `dom` have new numbers: what is queued follows its box, and the physics will hear of `boxes` (their old
    /// numbers). Answers whether a flick was queued for a box that is gone.
    fn renumber(&self, dom: DomId, map: &crate::managers::NodeIdMap, boxes: &[NodeId]) -> bool {
        let mut lost_a_flick = false;
        if let Ok(mut queue) = self.inner.lock() {
            queue.retain_mut(|input| {
                if input.dom_id != dom || input.source == ScrollInputSource::TouchCatch {
                    return true;
                }
                let Some(now) = map.resolve(input.node_id) else {
                    lost_a_flick |= matches!(input.source, ScrollInputSource::TouchFling(_));
                    return false;
                };
                input.node_id = now;
                true
            });
        }
        if let Ok(mut renumbered) = self.renumbered.lock() {
            let mut known: Vec<NodeId> = Vec::new();
            for (_, now) in renumbered.iter_mut().filter(|((d, _), _)| *d == dom) {
                known.extend(*now);
                *now = now.and_then(|n| map.resolve(n));
            }
            for &old in boxes.iter().filter(|old| !known.contains(old)) {
                let now = map.resolve(old);
                if now != Some(old) {
                    // A number the physics knows from before belongs to another box there.
                    renumbered.entry((dom, old)).or_insert(now);
                }
            }
        }
        lost_a_flick
    }

    /// What [`Self::renumber`] collected since the last call.
    #[must_use]
    pub fn take_renumbered(&self) -> RenumberedBoxes {
        self.renumbered
            .lock()
            .map_or_else(|_| BTreeMap::new(), |mut renumbered| core::mem::take(&mut *renumbered))
    }

    /// Push a new scroll input (called from platform event handler)
    pub fn push(&self, input: ScrollInput) {
        if let Ok(mut queue) = self.inner.lock() {
            queue.push(input);
        }
    }

    /// Take all pending inputs (called from timer callback)
    #[must_use]
    pub fn take_all(&self) -> Vec<ScrollInput> {
        self.inner
            .lock()
            .map_or_else(|_| Vec::new(), |mut queue| core::mem::take(&mut *queue))
    }

    /// Take at most `max_events` recent inputs, sorted by timestamp (newest last).
    /// Any older events beyond `max_events` are discarded.
    /// This prevents the physics timer from processing an unbounded backlog.
    #[must_use]
    pub fn take_recent(&self, max_events: usize) -> Vec<ScrollInput> {
        self.inner.lock().map_or_else(
            |_| Vec::new(),
            |mut queue| {
                let mut events = core::mem::take(&mut *queue);
                if events.len() > max_events {
                    // Sort by timestamp ascending (oldest first), keep last N
                    events.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
                    events.drain(..events.len() - max_events);
                }
                events
            },
        )
    }

    /// Remove the most recently pushed input matching `input` (same target,
    /// same delta, same timestamp), if it is still pending.
    ///
    /// The one caller is [`ScrollManager::cancel_queued_scroll_input`], i.e.
    /// a `Scroll` callback that vetoed the default scroll in the very pass
    /// that queued it. The physics timer drains the queue wholesale and never
    /// runs inside a dispatch, so "still pending" is the normal case; a
    /// `false` return means the timer already spent the delta.
    #[must_use]
    pub fn cancel(&self, input: &ScrollInput) -> bool {
        let Ok(mut queue) = self.inner.lock() else {
            return false;
        };
        let found = queue.iter().rposition(|q| {
            q.dom_id == input.dom_id
                && q.node_id == input.node_id
                && q.timestamp == input.timestamp
                // Bit equality, not `==`: a NaN delta (platforms do forward
                // them) must still match itself so the veto can remove it.
                && q.delta.x.to_bits() == input.delta.x.to_bits()
                && q.delta.y.to_bits() == input.delta.y.to_bits()
        });
        match found {
            Some(idx) => {
                queue.remove(idx);
                true
            }
            None => false,
        }
    }

    /// Check if there are pending inputs without consuming them
    #[must_use]
    pub fn has_pending(&self) -> bool {
        self.inner.lock().is_ok_and(|q| !q.is_empty())
    }
}

// Scrollbar Component Types

/// Which component of a scrollbar was hit during hit-testing
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScrollbarComponent {
    /// The track (background) of the scrollbar
    Track,
    /// The draggable thumb (indicator of current scroll position)
    Thumb,
    /// Top/left button (scrolls by one page up/left)
    TopButton,
    /// Bottom/right button (scrolls by one page down/right)
    BottomButton,
}

/// Scrollbar geometry state (calculated per frame, used for hit-testing and rendering)
#[derive(Copy, Debug, Clone)]
pub struct ScrollbarState {
    /// Can this bar be pressed? Every bar `calculate_scrollbar_states` builds
    /// exists (its axis's [`ScrollbarPresence`] says so) and starts out
    /// `true` - a faded-out overlay bar included: the fade is paint-only, and
    /// a press where the bar lives still grabs it, as it always has.
    pub visible: bool,
    /// Orientation
    pub orientation: ScrollbarOrientation,
    /// Base size (1:1 square, width = height). This is the unscaled size.
    pub base_size: f32,
    /// Scale transform to apply (calculated from container size)
    pub scale: LogicalPosition, // x = width scale, y = height scale
    /// Thumb position ratio (0.0 = top/left, 1.0 = bottom/right)
    pub thumb_position_ratio: f32,
    /// Thumb size ratio (0.0 = invisible, 1.0 = entire track)
    pub thumb_size_ratio: f32,
    /// Position of the scrollbar in the container (for hit-testing)
    pub track_rect: LogicalRect,
    /// Button size (square: `button_size` × `button_size`)
    pub button_size: f32,
    /// Usable track length after subtracting buttons
    pub usable_track_length: f32,
    /// Thumb length in pixels
    pub thumb_length: f32,
    /// Thumb offset from start of usable track region
    pub thumb_offset: f32,
}

impl ScrollbarState {
    /// Determine which component was hit at the given local position (relative to `track_rect`
    /// origin). Uses the shared geometry values (`button_size`, `usable_track_length`,
    /// `thumb_length`, `thumb_offset`) for consistent hit-testing.
    #[must_use]
    pub fn hit_test_component(&self, local_pos: LogicalPosition) -> ScrollbarComponent {
        match self.orientation {
            ScrollbarOrientation::Vertical => {
                // Top button
                if local_pos.y < self.button_size {
                    return ScrollbarComponent::TopButton;
                }

                // Bottom button
                let track_height = self.track_rect.size.height;
                if local_pos.y > track_height - self.button_size {
                    return ScrollbarComponent::BottomButton;
                }

                // Thumb region starts after top button
                let thumb_y_start = self.button_size + self.thumb_offset;
                let thumb_y_end = thumb_y_start + self.thumb_length;

                if local_pos.y >= thumb_y_start && local_pos.y <= thumb_y_end {
                    ScrollbarComponent::Thumb
                } else {
                    ScrollbarComponent::Track
                }
            }
            ScrollbarOrientation::Horizontal => {
                // Left button
                if local_pos.x < self.button_size {
                    return ScrollbarComponent::TopButton;
                }

                // Right button
                let track_width = self.track_rect.size.width;
                if local_pos.x > track_width - self.button_size {
                    return ScrollbarComponent::BottomButton;
                }

                // Thumb region starts after left button
                let thumb_x_start = self.button_size + self.thumb_offset;
                let thumb_x_end = thumb_x_start + self.thumb_length;

                if local_pos.x >= thumb_x_start && local_pos.x <= thumb_x_end {
                    ScrollbarComponent::Thumb
                } else {
                    ScrollbarComponent::Track
                }
            }
        }
    }
}

/// Result of a scrollbar hit-test
///
/// Contains information about which scrollbar component was hit
/// and the position relative to both the track and the window.
#[derive(Debug, Clone, Copy)]
pub struct ScrollbarHit {
    /// DOM containing the scrollable node
    pub dom_id: DomId,
    /// Node with the scrollbar
    pub node_id: NodeId,
    /// Whether this is a vertical or horizontal scrollbar
    pub orientation: ScrollbarOrientation,
    /// Which component was hit (track, thumb, buttons)
    pub component: ScrollbarComponent,
    /// Position relative to `track_rect` origin
    pub local_position: LogicalPosition,
    /// Original global window position
    pub global_position: LogicalPosition,
}

/// One end of a scroll gesture, recorded by [`ScrollManager::note_scroll_phase`]
/// and drained as a `ScrollStart` / `ScrollEnd` event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollPhaseTransition {
    /// A gesture began: the first input after a quiet period.
    Started,
    /// A gesture ended: the finger lifted and any momentum tail finished.
    Ended,
}

/// The boxes a scroll gesture drives, fixed when the gesture starts.
///
/// The pointer stays where it is while the content moves under it, so the
/// box under the pointer changes in the middle of a flick. Like Chrome,
/// Safari and Firefox, a gesture keeps scrolling the box it started over,
/// and hands over to that box's scrollable ancestors only at an edge. The
/// OS momentum after the lift and the lift itself go to the box the fingers
/// moved last, never to whatever slid under the pointer.
#[derive(Debug, Clone)]
struct ScrollGestureLatch {
    /// The scrollable boxes under the pointer when the gesture started,
    /// innermost first: the box it started in, then the ancestors it can hand
    /// over to. Remapped on a DOM rebuild; the latch is dropped when one of
    /// them unmounts.
    chain: Vec<(DomId, NodeId)>,
    /// The box the gesture moved last: where momentum and the lift go.
    target: Option<(DomId, NodeId)>,
    /// Started by a wheel click (a phase-less gesture that ends on silence or
    /// a pointer move) rather than by a trackpad or a touch.
    wheel: bool,
    /// A finger is still down: no `TrackpadEnd` since the gesture started.
    /// Fingers that come down again after a lift start a new gesture.
    fingers_down: bool,
    /// Where the pointer was when a wheel gesture started (window space), for
    /// the slop region. `None` when the hit test did not say.
    pointer: Option<LogicalPosition>,
    /// When the gesture's last input arrived.
    last_input: Instant,
}

#[cfg(feature = "std")]
impl ScrollGestureLatch {
    /// Whether an input of `source` at `now`, with the pointer at `pointer`,
    /// continues this gesture rather than starting a new one.
    fn continues(
        &self,
        source: ScrollInputSource,
        now: &Instant,
        pointer: Option<LogicalPosition>,
    ) -> bool {
        let quiet = now.duration_since(&self.last_input);
        let fresh = |ms: u64| !quiet.greater_than(&Duration::from_millis(ms));
        match source {
            ScrollInputSource::WheelDiscrete => {
                let still = match (self.pointer, pointer) {
                    (Some(a), Some(b)) => {
                        let (dx, dy) = (a.x - b.x, a.y - b.y);
                        dx * dx + dy * dy <= WHEEL_LATCH_SLOP_PX * WHEEL_LATCH_SLOP_PX
                    }
                    _ => false,
                };
                self.wheel && still && fresh(WHEEL_LATCH_TIMEOUT_MS)
            }
            ScrollInputSource::TrackpadContinuous => {
                !self.wheel && self.fingers_down && fresh(TRACKPAD_LATCH_TIMEOUT_MS)
            }
            ScrollInputSource::TrackpadMomentum
            | ScrollInputSource::TrackpadEnd
            | ScrollInputSource::TouchFling(_) => !self.wheel && fresh(TRACKPAD_LATCH_TIMEOUT_MS),
            ScrollInputSource::Programmatic | ScrollInputSource::AnimateTo | ScrollInputSource::TouchCatch => false,
        }
    }
}

/// A ONE-SHOT request to bring the editing session's caret - or its
/// selection - into view: THE view-intent arbiter of a window
/// ([`ScrollManager::request_reveal`]).
///
/// Two mechanisms move a scroll container the user did not name: the
/// user's own scrolling (wheel, trackpad, touch pan, a scrollbar thumb, a
/// drag selection's autoscroll) and the engine's caret REVEAL. Both are
/// correct and neither may be deleted - without the reveal, typing into a
/// field the user has scrolled past shows nothing; without the user's
/// scroll, the view is nailed to the caret. WHICH CAME LAST decides, and a
/// request is how "last" is carried:
///
/// - only an INPUT issues one - an edit that landed, a caret or selection
///   op, a click that placed the caret, a focus that seeded one, an app or
///   assistive-technology request; nothing re-derives one from state;
/// - the user moving the view drops it ([`ScrollManager::note_user_scroll`]);
/// - it is consumed ONCE - by the reveal the input's own pass performs, or
///   after the next layout against fresh geometry - and then gone.
///
/// It replaced a per-window "last view action" bit that every reveal
/// re-armed, including the one the shells ran on every pass whether or not
/// anything was typed: after each wheel event the bit read "reveal" again
/// and the view was dragged back to the caret. And a post-layout caret
/// latch keyed on the caret's content, which a peer's edit tripped too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevealRequest {
    /// The primary caret - for a range, its FOCUS end.
    Caret,
    /// The primary selection: whole while it fits the scrollport, else its
    /// focus end.
    Selection,
}

/// Where a nested (`VirtualView`-mounted) dom is composited, kept in a form
/// the scroll manager resolves against its own LIVE offsets: a nested dom is
/// laid out 0-relative, and its boxes - and their scrollbars - are painted
/// where its host puts it.
///
/// Published by `register_scroll_nodes` from the host display lists (the
/// placement `headless::nested_dom_window_origin` resolves for the raster
/// and the hit tester), so [`ScrollManager::calculate_scrollbar_states`]
/// can keep every bar's track in WINDOW space - on every scroll, not only
/// after a layout. The host's transforms are carried as resolved at
/// publication (a transform animating between two layouts is followed at
/// the next one); a bar inside a transformed box of its OWN dom is still
/// placed as if untransformed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NestedDomPlacement {
    /// The position, before [`Self::host_transform`], of the dom's
    /// 0-relative origin with every frame in [`Self::host_frames`] at rest.
    pub origin: LogicalPosition,
    /// The scroll containers whose CURRENT offsets move the dom up and left
    /// of [`Self::origin`]: the host scroll frames its `VirtualView` item
    /// is painted in, and the `VirtualView` itself (its offset moves the
    /// content through its box).
    pub host_frames: Vec<(DomId, NodeId)>,
    /// The viewports the dom shows through - each enclosing `VirtualView`'s
    /// box, with its frames at rest - each with the scroll frames that move
    /// it and the host transform around it
    /// (`headless::NestedDomViewport`). Nothing of the dom is visible, or
    /// pressable, outside them.
    pub viewports: Vec<crate::headless::NestedDomViewport>,
    /// The FORWARD transform of the host reference frames the dom's content
    /// is composited under (`None`: untransformed), applied after the
    /// scroll: the raster's `T_total(pos - scroll_total)`.
    pub host_transform: Option<crate::headless::ScreenMapAffine>,
}

/// The scrollbars the registration raised for ONE layout tree after its pass
/// (A6-13): a `VirtualView`'s published extent overflows its box, which no
/// layout pass can see (`cache::apply_virtual_scroll_necessity`), or a box's
/// content grew after the pass.
///
/// They used to be written into the tree, and the tree is the one the solver's
/// cache starts its next pass from: the write copied every node of it
/// (`Arc::make_mut`) after every layout pass of a DOM whose view raises a bar.
/// They stand BESIDE the tree now, for as long as it is the tree of its DOM's
/// layout result:
/// - `tree` names it. A `Weak` keeps the allocation, so no later tree stands
///   at its address, and a tree that is written to in place moves away from
///   it (`Arc::make_mut` with a `Weak` outstanding): a set never answers for
///   a tree it was not made for ([`ScrollManager::scrollbar_info`]);
/// - a layout pass of the DOM drops the set
///   ([`ScrollManager::forget_raised_bars`]), also when it hands the same
///   tree on; a second registration of the same result keeps it
///   ([`ScrollManager::keep_raised_bars_of`]);
/// - whoever needs the flags IN the tree - a text edit's reshape, a
///   display-list build from the result's tree - folds them into the
///   result's own tree first ([`ScrollManager::settle_raised_bars`]).
#[derive(Debug, Clone)]
struct RaisedBars {
    /// The tree the entries amend.
    tree: alloc::sync::Weak<LayoutTree>,
    /// Layout index of a box -> its requirements as amended.
    bars: BTreeMap<usize, ScrollbarRequirements>,
}

// Core Scroll Manager

/// Manages all scroll state and animations for a window
#[derive(Debug, Clone, Default)]
// The bools are INDEPENDENT latches (per-axis / per-phase arming state), not the
// states of one machine; folding them into enums would make legal combinations
// unrepresentable.
#[allow(clippy::struct_excessive_bools)]
pub struct ScrollManager {
    /// Maps (`DomId`, `NodeId`) to their scroll state
    states: BTreeMap<(DomId, NodeId), AnimatedScrollState>,
    /// Scrollbar geometry states (calculated per frame)
    scrollbar_states: BTreeMap<(DomId, NodeId, ScrollbarOrientation), ScrollbarState>,
    /// Per registered scroll node: the scroll containers ABOVE it in its own
    /// dom, published by `register_scroll_nodes`. A box - and its scrollbar -
    /// is painted inside their scroll frames, so it appears on screen moved
    /// by their summed offset ([`Self::ancestor_scroll_offset`]); the page's
    /// own frame (the viewport's) puts the root above every box on a page
    /// taller than its window.
    scroll_ancestors: BTreeMap<(DomId, NodeId), Vec<NodeId>>,
    /// Per nested dom: where it is composited ([`NestedDomPlacement`]),
    /// published by `register_scroll_nodes`. Empty with no `VirtualView`.
    nested_doms: BTreeMap<DomId, NestedDomPlacement>,
    /// The window-space y of the on-screen keyboard's top edge (logical px); the screen below it is covered.
    ///
    /// `None` while no keyboard is up and on every desktop. A reveal (`scroll_into_view`) aims at the
    /// part of a scroll container's visible rect that lies ABOVE it: the keyboard overlays the window
    /// and is no part of any container, so without this a field under it counts as visible and nothing
    /// scrolls it into sight.
    covered_below: Option<f32>,
    /// Per DOM: the scrollbars `register_scroll_nodes` raised after the
    /// layout pass, kept beside the layout tree they amend ([`RaisedBars`]).
    /// No entry for a DOM whose registration raised nothing.
    raised_bars: BTreeMap<DomId, RaisedBars>,
    /// Thread-safe queue for scroll inputs (shared with timer callbacks)
    #[cfg(feature = "std")]
    pub scroll_input_queue: ScrollInputQueue,
    /// Raw wheel/trackpad delta recorded *this input pass*, regardless of whether
    /// a scrollable node was under the cursor. The scroll input queue only carries
    /// deltas destined for scrollable containers (consumed by the physics timer);
    /// this field additionally lets `determine_all_events` synthesize a `Scroll`
    /// event aimed at the hovered node so non-scroll-container widgets (e.g. the
    /// map, which treats wheel = zoom) can react via a `HoverEventFilter::Scroll`
    /// callback + `CallbackInfo::get_scroll_delta`. Set in
    /// [`Self::record_scroll_from_hit_test`]; read during event determination and
    /// callback dispatch, then cleared at the end of the pass.
    pub pending_wheel_event: Option<LogicalPosition>,
    /// Which pointer seat the pending wheel delta came from (9b-ii-b); the
    /// `Scroll` event is aimed at THAT seat's hovered node. `Default` (0) is
    /// the primary.
    pub pending_wheel_seat: u64,
    /// Where the pending wheel delta lies in the fingers' gesture, and in the
    /// OS momentum after it (`CallbackInfo::get_scroll_phase` /
    /// `get_scroll_momentum_phase`). Meaningful only while
    /// [`Self::pending_wheel_event`] is set: they are written with it, and a
    /// pass that clears the delta leaves them stale but unread.
    pub pending_wheel_phase: ScrollPhase,
    /// See [`Self::pending_wheel_phase`].
    pub pending_wheel_momentum_phase: ScrollPhase,
    /// The container input the CURRENT input pass queued, if any.
    ///
    /// The wheel is queued against a scroll container at INGRESS — before any
    /// callback has seen the delta — because that ordering is what lets a
    /// wheel-as-zoom widget read the raw delta at all. A `Scroll` callback
    /// that claims the gesture must therefore be able to take that scroll
    /// back; see [`Self::cancel_queued_scroll_input`]. Dropped at the end of
    /// every pass, next to `pending_wheel_event`, so a later `preventDefault`
    /// cannot reach back into a gesture that is already spent.
    #[cfg(feature = "std")]
    queued_this_pass: Option<ScrollInput>,
    /// The scrollbar thumb the user is currently holding, if any: set at the
    /// press that starts a thumb drag, cleared at the release that ends it.
    ///
    /// The shell keeps the drag's geometry (`ScrollbarDragState`); this is
    /// the manager's own view of it, so that everything the manager drives —
    /// the fade in particular — can ask "is this bar being held?" without
    /// reaching into the shell. A held bar never fades: `last_activity` is
    /// only refreshed by scroll-position changes, and a thumb held still
    /// produces none.
    thumb_drag: Option<(DomId, NodeId, ScrollbarOrientation)>,
    /// Scroll-direction preference, applied ONCE in [`Self::record_scroll_input`]
    /// (the single chokepoint every platform's wheel/axis event flows through).
    ///
    /// `false` (default) = traditional desktop wheel: a raw "scroll down" event
    /// increases the offset (content moves up). `true` = natural: inverted.
    /// Replaces the per-platform hardcoded `-delta` negations so the sign lives
    /// in one configurable place ([`Self::set_natural_scroll`]).
    ///
    /// CAVEAT: on macOS and on Linux touchpads via libinput the OS/driver ALREADY
    /// applies the user's natural-scroll preference before azul sees the delta, so
    /// this flag must stay at its default there (we preserve current behavior) and
    /// primarily controls mouse-wheel direction on platforms that don't pre-apply.
    natural_scroll: bool,
    /// The direction was pinned by the window's settings (`AZ_NATURAL_SCROLL`,
    /// [`Self::pin_natural_scroll`]): the app's `AppConfig::natural_scroll` does not change it.
    natural_scroll_pinned: bool,
    /// The PLATFORM's natural-scrolling preference, where a backend reported one
    /// (`AppConfig::natural_scroll = System` reads it): `None` = the platform said
    /// nothing (X11, mobile, or no reader yet). The shell that builds the window reads
    /// what its platform has (macOS, Windows) and keeps it current where the
    /// compositor reports changes (Wayland's `axis_relative_direction`).
    system_natural_scroll: Option<bool>,
    /// Whether the pointing device's scroll motion is inverted relative to
    /// the surface — "natural scrolling". Set by the backends that report it
    /// (macOS `isDirectionInvertedFromDevice`, Wayland
    /// `axis_relative_direction`); false where the platform does not say.
    ///
    /// The deltas have ALREADY had the preference applied by the OS, so this
    /// is not used to transform them. It is for a client that needs motion in
    /// device terms rather than page terms.
    pub scroll_direction_inverted: bool,
    /// Scroll-gesture phase latch, for `ScrollStart` / `ScrollEnd`.
    ///
    /// `true` between the first input of a gesture and the input that ends
    /// it. The engine has always known the phase — `ScrollInputSource`
    /// distinguishes `TrackpadContinuous`, `TrackpadMomentum`, `TrackpadEnd`
    /// and `WheelDiscrete`, and macOS derives all four from `NSEvent.phase` /
    /// `momentumPhase` — but it never became an app-visible event, so the
    /// `ScrollStart` / `ScrollEnd` filters could not fire. Latching here
    /// rather than in the shells keeps the four backends agreeing on one
    /// definition of "a gesture".
    pub scroll_gesture_active: bool,
    /// Phase transitions observed since the last drain, oldest first. Drained
    /// by `EventProvider::get_pending_events`.
    pub pending_scroll_phase: Vec<ScrollPhaseTransition>,
    /// A flick rolls on ([`Self::record_touch_lift`]): the next finger that comes down stops it and taps nothing
    /// ([`Self::catch_fling`]). Over when the physics says that everything rests ([`Self::settle_scroll_gesture`]).
    flinging: bool,
    /// The last step of the finger was taken back by a `Scroll` callback ([`Self::cancel_queued_scroll_input`]: a map
    /// that pans itself), so the box behind it does not roll on either when the finger lifts.
    touch_step_vetoed: bool,
    /// The boxes the scroll gesture in flight drives
    /// ([`ScrollGestureLatch`]), set and read by
    /// [`Self::record_scroll_from_hit_test`]. Without it every event re-picked
    /// its box from the hit test, and a nested box sliding under the pointer
    /// took over the rest of a flick and killed its momentum.
    gesture_latch: Option<ScrollGestureLatch>,
    /// THE LAST ACTION WINS: the reveal an input asked for and nothing has
    /// performed yet. See [`RevealRequest`]; issued by
    /// [`ScrollManager::request_reveal`], dropped by
    /// [`ScrollManager::note_user_scroll`], consumed by
    /// [`ScrollManager::take_pending_reveal`].
    pending_reveal: Option<RevealRequest>,
}

/// The complete scroll state for a single node (with animation support)
#[derive(Debug, Clone)]
pub struct AnimatedScrollState {
    /// Current scroll offset (live, may be animating)
    pub current_offset: LogicalPosition,
    /// Ongoing smooth scroll animation, if any
    pub animation: Option<ScrollAnimation>,
    /// Last time scroll activity occurred (for fading scrollbars)
    pub last_activity: Instant,
    /// Bounds of the scrollable container
    pub container_rect: LogicalRect,
    /// Bounds of the total content (for calculating scroll limits)
    pub content_rect: LogicalRect,
    /// Virtual scroll size from `VirtualView` callback (if this node hosts a `VirtualView`).
    /// When set, clamp logic uses this instead of `content_rect` for max scroll bounds.
    pub virtual_scroll_size: Option<LogicalSize>,
    /// Virtual scroll offset from `VirtualView` callback
    pub virtual_scroll_offset: Option<LogicalPosition>,
    /// Per-node overscroll behavior for X axis (from CSS `overscroll-behavior-x`)
    pub overscroll_behavior_x: azul_css::props::style::scrollbar::OverscrollBehavior,
    /// Per-node overscroll behavior for Y axis (from CSS `overscroll-behavior-y`)
    pub overscroll_behavior_y: azul_css::props::style::scrollbar::OverscrollBehavior,
    /// Per-node overflow scrolling mode (from CSS `-azul-overflow-scrolling`)
    pub overflow_scrolling: azul_css::props::style::scrollbar::OverflowScrolling,
    /// The bar on the horizontal axis, as layout resolved it from the axis's
    /// overflow and the node's style (`ScrollbarRequirements::presence`).
    /// `None` for a node registration has never described - a state created
    /// by a programmatic scroll or a `VirtualView` callback has no bar until
    /// layout says it has one.
    pub horizontal_bar: ScrollbarPresence,
    /// The bar on the vertical axis; see [`Self::horizontal_bar`].
    pub vertical_bar: ScrollbarPresence,
}

/// Details of an in-progress smooth scroll animation.
///
/// `pub` because `ScrollState::animation` is already a `pub` field holding it —
/// a private type behind a public field is only an error at the point somebody
/// outside this module reads it, which is why this compiled until the E2E
/// manager fingerprints needed to ask "is a scroll animation in flight?".
#[derive(Debug, Clone)]
pub struct ScrollAnimation {
    /// When the animation started
    start_time: Instant,
    /// Total duration of the animation
    duration: Duration,
    /// Scroll offset at animation start
    start_offset: LogicalPosition,
    /// Target scroll offset at animation end
    target_offset: LogicalPosition,
    /// Easing function for interpolation
    easing: EasingFunction,
}

/// Read-only `#[repr(C)]` snapshot of a scroll node's state returned across the C API by `CallbackInfo::get_scroll_node_info` for physics timer callbacks without mutably borrowing `ScrollManager`.
#[derive(Copy, Debug, Clone, PartialEq)]
#[repr(C)]
pub struct ScrollNodeInfo {
    /// Current scroll offset
    pub current_offset: LogicalPosition,
    /// Container (viewport) bounds
    pub container_rect: LogicalRect,
    /// Content bounds (total scrollable area)
    pub content_rect: LogicalRect,
    /// Maximum scroll in X direction
    pub max_scroll_x: f32,
    /// Maximum scroll in Y direction
    pub max_scroll_y: f32,
    /// Per-node overscroll behavior for X axis
    pub overscroll_behavior_x: azul_css::props::style::scrollbar::OverscrollBehavior,
    /// Per-node overscroll behavior for Y axis
    pub overscroll_behavior_y: azul_css::props::style::scrollbar::OverscrollBehavior,
    /// Per-node overflow scrolling mode (auto vs touch)
    pub overflow_scrolling: azul_css::props::style::scrollbar::OverflowScrolling,
}

azul_css::impl_option!(
    ScrollNodeInfo,
    OptionScrollNodeInfo,
    copy = false,
    [Debug, Copy, Clone, PartialEq]
);

/// Result of a scroll tick, indicating what actions are needed
#[derive(Debug, Default)]
pub struct ScrollTickResult {
    /// If true, a repaint is needed (scroll offset changed)
    pub needs_repaint: bool,
    /// Nodes whose scroll position was updated this tick
    pub updated_nodes: Vec<(DomId, NodeId)>,
}

// ScrollManager Implementation

impl ScrollManager {
    /// Creates a new empty `ScrollManager`
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Tell the manager where the on-screen keyboard's top edge is (window space, logical px),
    /// or `None` when no keyboard is up. Written by `LayoutWindow::set_safe_area_insets`.
    pub const fn set_covered_below(&mut self, y: Option<f32>) {
        self.covered_below = y;
    }

    /// The window-space y below which the keyboard covers the window (see [`Self::set_covered_below`]).
    #[must_use]
    pub const fn covered_below(&self) -> Option<f32> {
        self.covered_below
    }

    /// Pins the scroll direction the window's settings ask for
    /// (`WindowSettings::natural_scroll`, from `AZ_NATURAL_SCROLL`): the power-user and test
    /// override that flips the direction without a rebuild. A pin wins over every other source
    /// of the direction that goes through [`Self::adopt_app_natural_scroll`]; `None` leaves the
    /// direction to the app and the platform.
    pub const fn pin_natural_scroll(&mut self, pin: Option<bool>) {
        self.natural_scroll_pinned = pin.is_some();
        if let Some(natural) = pin {
            self.natural_scroll = natural;
        }
    }

    /// Take `AppConfig::natural_scroll` (9b-ii-b-i-a): `Enabled` flips in the
    /// engine; `System` and `Disabled` do not - the platform already applied
    /// the user's preference to the deltas it hands over, and `System` only
    /// makes that preference readable. The shell hands every window it builds
    /// the app's mode. A pin of the settings (`AZ_NATURAL_SCROLL`,
    /// [`Self::pin_natural_scroll`]) wins over it, as over every other source of the
    /// direction.
    pub const fn adopt_app_natural_scroll(&mut self, mode: azul_core::resources::NaturalScroll) {
        if self.natural_scroll_pinned {
            return;
        }
        self.natural_scroll = matches!(mode, azul_core::resources::NaturalScroll::Enabled);
    }

    /// The platform's natural-scrolling preference, where a backend reported
    /// one (9b-ii-b-i-a): what `AppConfig::natural_scroll = System` reads.
    /// `None` = the platform said nothing (X11, mobile, or no reader yet).
    #[must_use]
    pub const fn system_natural_scroll(&self) -> Option<bool> {
        self.system_natural_scroll
    }

    /// A backend reports the platform's natural-scrolling preference
    /// ([`Self::system_natural_scroll`]).
    pub const fn set_system_natural_scroll(&mut self, natural: Option<bool>) {
        self.system_natural_scroll = natural;
    }

    /// Set the scroll-direction preference. `true` = natural (content follows the
    /// gesture / inverted from the traditional wheel). Platform shells call this
    /// from the detected OS preference. See the `natural_scroll` field docs for the
    /// macOS/libinput pre-application caveat.
    pub const fn set_natural_scroll(&mut self, natural: bool) {
        self.natural_scroll = natural;
    }

    /// Current scroll-direction preference (`true` = natural/inverted).
    #[must_use]
    pub const fn is_natural_scroll(&self) -> bool {
        self.natural_scroll
    }

    /// The sign applied to a raw input delta to get the offset delta:
    /// `-1.0` traditional (default), `+1.0` natural. Centralises what used to be a
    /// hardcoded `-delta` at every platform call site.
    #[inline]
    pub(crate) const fn scroll_sign(&self) -> f32 {
        if self.natural_scroll {
            1.0
        } else {
            -1.0
        }
    }

    /// The sign for an input of `device`. The preference is for wheels and touchpads: under a finger on the screen the content
    /// always goes with the finger.
    const fn sign_of(&self, device: ScrollInputDevice) -> f32 {
        match device {
            ScrollInputDevice::Touchscreen => -1.0,
            ScrollInputDevice::MouseWheel
            | ScrollInputDevice::Touchpad
            | ScrollInputDevice::Keyboard
            | ScrollInputDevice::Accessibility
            | ScrollInputDevice::TestDriver
            | ScrollInputDevice::Programmatic
            | ScrollInputDevice::Unknown => self.scroll_sign(),
        }
    }

    /// Sizes of the internal maps — used by `AZ_E2E_TEST` to watch for
    /// unbounded growth across resize/tick iterations.
    #[must_use]
    pub fn debug_counts(&self) -> (usize, usize) {
        (self.states.len(), self.scrollbar_states.len())
    }

    /// A hash of every scroll node's current offset. Two equal fingerprints
    /// mean nothing scrolled in between, however the offsets were written: a
    /// wheel, an animation's [`Self::tick`], a reveal or a direct
    /// [`Self::set_scroll_position`]. The accessibility tree compares it per
    /// tick to know its bounds went stale (`LayoutWindow::a11y_rebuild_after_scroll_due`).
    #[must_use]
    pub fn offsets_fingerprint(&self) -> u64 {
        use core::hash::{Hash, Hasher};
        let mut h = azul_core::hash::DefaultHasher::new();
        for ((dom_id, node_id), state) in &self.states {
            dom_id.inner.hash(&mut h);
            node_id.index().hash(&mut h);
            state.current_offset.x.to_bits().hash(&mut h);
            state.current_offset.y.to_bits().hash(&mut h);
        }
        h.finish()
    }

    /// Every `(DomId, NodeId)` this manager currently keys scroll state on.
    ///
    /// The E2E `assert_manager_invariants` op needs the KEY SET, not just the
    /// count `debug_counts()` reports: a key naming a node that no longer exists
    /// in `layout_results` is a dangling index (invariant X10), and a key set is
    /// the only way to see it from outside.
    #[must_use]
    pub fn state_keys(&self) -> Vec<(DomId, NodeId)> {
        self.states.keys().copied().collect()
    }

    /// Every `(DomId, NodeId)` whose `AnimatedScrollState` currently carries an
    /// easing animation. `has_active_animations()` is exactly
    /// `!animating_keys().is_empty()`; E2E invariant X2 asserts that identity.
    #[must_use]
    pub fn animating_keys(&self) -> Vec<(DomId, NodeId)> {
        self.states
            .iter()
            .filter(|(_, s)| s.animation.is_some())
            .map(|(k, _)| *k)
            .collect()
    }

    /// Build a map from `scroll_id` (`LocalScrollId`) to current scroll offset.
    ///
    /// Used by the CPU renderer to look up scroll positions at render time
    /// without embedding them in the display list.
    ///
    /// Takes `DomLayoutResult::scroll_id_to_node_id` — the SAME table the
    /// `WebRender` path resolves through (`wr_translate2::scroll_all_nodes`) —
    /// because it is keyed the way this manager is keyed: by DOM `NodeId`.
    ///
    /// It used to take the sibling table `scroll_ids` (layout-tree index →
    /// `scroll_id`) and index it with `node_id.index()`, i.e. it assumed the
    /// layout tree and the DOM share an index space. They do not: anonymous
    /// boxes and box splits are inserted during layout-tree construction, so
    /// any scroll container with a text sibling ahead of it sits at a
    /// different index. The lookup then missed, the container never appeared
    /// in this map, the compositor resolved its layer offset as `(0.0, 0.0)`
    /// and the content stayed frozen — while the scrollbar thumb, driven by
    /// the `(DomId, NodeId)`-keyed GPU value cache, kept tracking the wheel.
    #[must_use]
    pub fn build_scroll_offset_map(
        &self,
        dom_id: DomId,
        scroll_id_to_node_id: &std::collections::HashMap<u64, NodeId>,
    ) -> std::collections::HashMap<u64, (f32, f32)> {
        let mut map = std::collections::HashMap::new();
        for (&scroll_id, &node_id) in scroll_id_to_node_id {
            if let Some(state) = self.states.get(&(dom_id, node_id)) {
                map.insert(scroll_id, (state.current_offset.x, state.current_offset.y));
            }
        }
        map
    }

    /// A number that changes when a box of `dom_id` is scrolled, comes or goes. Only equality means
    /// something: it is what a caller compares to know that no offset moved.
    #[must_use]
    pub fn offsets_stamp(&self, dom_id: DomId) -> u64 {
        const STEP: u64 = 0x9E37_79B9_7F4A_7C15;
        self.states
            .iter()
            .filter(|((dom, _), _)| *dom == dom_id)
            .fold(0u64, |acc, ((_, node), state)| {
                let offset = (u64::from(state.current_offset.x.to_bits()) << 32)
                    | u64::from(state.current_offset.y.to_bits());
                ((acc ^ node.index() as u64).wrapping_mul(STEP) ^ offset)
                    .wrapping_mul(STEP)
                    .rotate_left(29)
            })
    }

    // ========================================================================
    // THE LAST ACTION WINS - who owns the view right now
    // ========================================================================

    /// The user just moved the view themselves: a wheel step, a trackpad or
    /// touch pan, a scrollbar thumb, a drag selection's autoscroll. Any
    /// reveal requested BEFORE this is dropped.
    pub const fn note_user_scroll(&mut self) {
        self.pending_reveal = None;
    }

    /// An INPUT asks for the caret or the selection to be shown: an edit
    /// landed, a caret or selection op ran, a click placed the caret, a focus
    /// seeded one, the app or an assistive technology asked. Nothing else may
    /// call this - a reveal re-derived from state ("there is a caret", "this
    /// pass had events") is what fought the wheel. The newest request wins.
    pub const fn request_reveal(&mut self, request: RevealRequest) {
        self.pending_reveal = Some(request);
    }

    /// The reveal an input asked for that nothing has performed yet.
    #[must_use]
    pub const fn pending_reveal(&self) -> Option<RevealRequest> {
        self.pending_reveal
    }

    /// Consume the pending reveal: whoever performs it takes it, so it runs
    /// exactly once.
    pub const fn take_pending_reveal(&mut self) -> Option<RevealRequest> {
        self.pending_reveal.take()
    }

    /// Whether a reveal may still move the view: an input asked for one, and
    /// neither a reveal has performed it nor has the user scrolled since.
    #[must_use]
    pub const fn reveal_may_move_view(&self) -> bool {
        self.pending_reveal.is_some()
    }

    // ========================================================================
    // Input Recording API (timer-based architecture)
    // ========================================================================

    /// Records a scroll input event into the shared queue.
    ///
    /// This is the primary entry point for platform event handlers. Instead of
    /// directly modifying scroll positions, the input is queued for the scroll
    /// physics timer to process. This decouples input from physics simulation.
    ///
    /// The scroll-direction sign ([`Self::scroll_sign`]) is applied HERE — the
    /// single chokepoint every wheel/axis event flows through — so platform shells
    /// pass the RAW delta and no longer hardcode `-delta` at each call site.
    ///
    /// Returns `true` if the physics timer should be started (i.e., there are
    /// now pending inputs and no timer is running yet).
    #[cfg(feature = "std")]
    pub fn record_scroll_input(&mut self, mut input: ScrollInput) -> bool {
        // THE USER MOVED THE VIEW. Recorded at the same chokepoint the
        // direction sign is applied at, so no backend can forget it. The
        // engine's own motion rides this queue too - a caret glide as
        // `AnimateTo`, an app's `scroll_to` as `Programmatic` - and must not
        // be read back as the user having scrolled away from the reveal that
        // produced it.
        if input.source.is_user_scroll() {
            self.note_user_scroll();
        }
        let sign = self.sign_of(input.device);
        input.delta.x *= sign;
        input.delta.y *= sign;
        let was_empty = !self.scroll_input_queue.has_pending();
        self.queued_this_pass = Some(input.clone());
        self.scroll_input_queue.push(input);
        was_empty // caller should start timer if this returns true
    }

    /// THE WHEEL HAS ONE CONSUMER: take back the container scroll this pass
    /// queued, because a `Scroll` callback claimed the gesture for itself.
    ///
    /// Called by the input pass when a `Scroll` callback returned
    /// `preventDefault` — the same veto the text input and the keyboard
    /// default actions already honour. `stopPropagation` cannot do this job:
    /// it silences other CALLBACKS, while the container scroll is queued
    /// before dispatch and is not a callback at all. Without the veto a
    /// wheel-driven widget could only ADD to the page scroll (the map zoomed
    /// AND the page moved under it), never replace it.
    ///
    /// Returns whether a queued input was actually removed.
    #[cfg(feature = "std")]
    pub fn cancel_queued_scroll_input(&mut self) -> bool {
        let Some(input) = self.queued_this_pass.take() else {
            return false;
        };
        self.pending_wheel_event = None;
        match input.source {
            ScrollInputSource::TrackpadContinuous => self.touch_step_vetoed = true,
            // Nothing will roll, so nothing else would close the gesture.
            ScrollInputSource::TouchFling(_) => self.settle_scroll_gesture(),
            _ => {}
        }
        self.scroll_input_queue.cancel(&input)
    }

    /// The OS's own phases of the pending wheel delta - where in the fingers'
    /// gesture it lies, and in the momentum after it - replacing what its
    /// [`ScrollInputSource`] implied. Call after
    /// [`Self::record_scroll_from_hit_test`], which records the delta.
    pub const fn set_pending_wheel_phases(&mut self, phase: ScrollPhase, momentum: ScrollPhase) {
        self.pending_wheel_phase = phase;
        self.pending_wheel_momentum_phase = momentum;
    }

    /// Forget which input this pass queued, WITHOUT cancelling it: the pass
    /// is over, so the next one's `preventDefault` must not reach back into
    /// a scroll the user already got.
    #[cfg(feature = "std")]
    pub fn forget_queued_scroll_input(&mut self) {
        self.queued_this_pass = None;
    }

    /// High-level entry point for platform event handlers: performs hit-test lookup
    /// and queues the input for the physics timer, instead of directly modifying offsets.
    ///
    /// Returns `Some((dom_id, node_id, should_start_timer))` if a scrollable node was found.
    /// The caller should start `SCROLL_MOMENTUM_TIMER_ID` when `should_start_timer` is true.
    #[cfg(feature = "std")]
    pub fn record_scroll_from_hit_test(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        source: ScrollInputSource,
        device: ScrollInputDevice,
        hover_manager: &crate::managers::hover::HoverManager,
        input_point_id: &InputPointId,
        now: Instant,
    ) -> Option<(DomId, NodeId, bool)> {
        // Fold the source into the gesture latch. Every backend funnels its
        // scroll here with an already-classified `source`, so one call covers
        // macOS, Wayland, X11 and Win32 — and they cannot drift apart on what
        // counts as the start or end of a gesture, which is the whole reason
        // the latch lives on the manager rather than in the shells.
        self.note_scroll_phase(source);

        // ...and so is the claim on the view, for the same reason and one
        // more: a wheel step that lands on nothing scrollable - or one a
        // `Scroll` callback takes back with `cancel_queued_scroll_input` to
        // zoom a map with - never reaches `record_scroll_input`, and it is
        // still the user's hand. A stale reveal hauling the page around
        // underneath a map the user is zooming is the same bug.
        if source.is_user_scroll() {
            self.note_user_scroll();
        }

        if source == ScrollInputSource::TrackpadContinuous {
            self.touch_step_vetoed = false;
        }

        // Record the raw wheel delta for this pass unconditionally — even when the
        // cursor isn't over a scroll container — so a `Scroll` event can be aimed
        // at the hovered node (wheel-as-zoom widgets like the map rely on this).
        // The speed of a flick is no distance: its pass says what the end of a touch says, no movement.
        self.pending_wheel_event = Some(if matches!(source, ScrollInputSource::TouchFling(_)) {
            LogicalPosition::zero()
        } else {
            LogicalPosition {
                x: delta_x,
                y: delta_y,
            }
        });
        // The phases as far as the source tells them; a backend that knows
        // them exactly (macOS) overwrites them with `set_pending_wheel_phases`.
        (self.pending_wheel_phase, self.pending_wheel_momentum_phase) = source.scroll_phases();
        self.pending_wheel_seat = match input_point_id {
            InputPointId::Seat(id) => *id,
            _ => azul_core::window::PRIMARY_POINTER_SEAT,
        };

        let hit_test = hover_manager.get_current(input_point_id);

        // Nested scroll containers: the boxes under the pointer, innermost
        // first (BTreeMap keys ascend and an ancestor has the lower arena
        // NodeId, hence the `rev`). The gesture goes to the first one that can
        // still move in the delta's direction, the web's default overscroll
        // handoff. Read once, when the gesture starts ([`ScrollGestureLatch`]).
        let under_pointer = || {
            hit_test
                .map_or_default(|ht| {
                    ht.hovered_nodes
                        .iter()
                        .flat_map(|(dom_id, hit_node)| {
                            hit_node
                                .scroll_hit_test_nodes
                                .keys()
                                .rev()
                                .map(move |node_id| (*dom_id, *node_id))
                        })
                        .collect::<Vec<_>>()
                })
        };
        let pointer = hit_test.and_then(|ht| {
            ht.hovered_nodes.values().find_map(|h| {
                h.scroll_hit_test_nodes
                    .values()
                    .map(|i| i.point_in_viewport)
                    .chain(
                        h.regular_hit_test_nodes
                            .values()
                            .map(|i| i.point_in_viewport),
                    )
                    .next()
            })
        });
        let sign = self.sign_of(device);
        let (eff_x, eff_y) = (delta_x * sign, delta_y * sign);
        let (dom_id, node_id) =
            self.latched_scroll_target(source, under_pointer, pointer, eff_x, eff_y, &now)?;
        // Not the speed of a flick: its smaller axis was taken away (`fling_speed`), so it would look like the wheel of a
        // mouse, and a strip the finger pulled a little to the left would fly to the right with the speed of the way down.
        let (delta_x, delta_y) = if matches!(source, ScrollInputSource::TouchFling(_)) {
            (delta_x, delta_y)
        } else {
            self.map_wheel_onto_the_only_scrollable_axis(dom_id, node_id, delta_x, delta_y)
        };
        let input = ScrollInput {
            dom_id,
            node_id,
            // Raw delta — record_scroll_input applies scroll_sign() itself.
            delta: LogicalPosition {
                x: delta_x,
                y: delta_y,
            },
            timestamp: now,
            source,
            device,
        };
        let should_start_timer = self.record_scroll_input(input);
        Some((dom_id, node_id, should_start_timer))
    }

    /// The last finger of a pan left a touch screen, at `speed` (px per second, as the finger moved): what every shell
    /// with a touch screen calls at the lift, in place of a `TrackpadEnd` of its own.
    ///
    /// Fast enough for the system ([`GestureConfig::min_fling_velocity`]), the box the finger moved rolls on along
    /// `curve`, and `ScrollEnd` comes when it rests. Else the gesture ends here, as a `TrackpadEnd`.
    #[cfg(feature = "std")]
    #[allow(clippy::too_many_arguments)] // the lift, and what `record_scroll_from_hit_test` asks for
    pub fn record_touch_lift(
        &mut self,
        speed: LogicalPosition,
        curve: FlingCurve,
        config: &GestureConfig,
        hover_manager: &crate::managers::hover::HoverManager,
        input_point_id: &InputPointId,
        now: Instant,
    ) -> Option<(DomId, NodeId, bool)> {
        let speed = if self.scroll_gesture_active && !self.touch_step_vetoed {
            fling_speed(speed, config.min_fling_velocity, config.max_fling_velocity)
        } else {
            None
        };
        let (speed, source) = speed.map_or((LogicalPosition::zero(), ScrollInputSource::TrackpadEnd), |speed| {
            (speed, ScrollInputSource::TouchFling(curve))
        });
        let recorded = self.record_scroll_from_hit_test(
            speed.x,
            speed.y,
            source,
            ScrollInputDevice::Touchscreen,
            hover_manager,
            input_point_id,
            now,
        );
        if source != ScrollInputSource::TrackpadEnd {
            if recorded.is_some() {
                self.flinging = true;
            } else {
                // No box to roll: nothing would ever say that the gesture is over.
                self.settle_scroll_gesture();
            }
        }
        recorded
    }

    /// A finger came down on a touch screen. When a flick still rolls, it stops where it is, `ScrollEnd` is told, and
    /// the answer is `true`: this finger only stopped the list, it taps nothing, and it pans from its first step.
    #[cfg(feature = "std")]
    pub fn catch_fling(&mut self, now: Instant) -> bool {
        if !self.flinging {
            return false;
        }
        // Every box that rolls stops, the one the finger moved and one that took over from it, so the ids say nothing.
        // Not `record_scroll_input`: this is no step a `Scroll` callback could take back.
        self.scroll_input_queue.push(ScrollInput {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::ZERO,
            delta: LogicalPosition::zero(),
            timestamp: now,
            source: ScrollInputSource::TouchCatch,
            device: ScrollInputDevice::Touchscreen,
        });
        self.note_user_scroll();
        self.settle_scroll_gesture();
        true
    }

    /// The box an input of `source` drives, within the gesture it belongs to.
    ///
    /// An input that does not continue the latched gesture
    /// ([`ScrollGestureLatch::continues`]) starts a new one over
    /// `under_pointer` (the scrollable boxes under the pointer, innermost
    /// first; read only then). A finger or a wheel click goes to the first
    /// box of the gesture's chain that can still move in its direction, so
    /// a box at its edge hands over to its ancestors. Momentum and the lift
    /// go to the box the gesture moved last and never hand over: the OS
    /// replays the flick's velocity, the physics bounces it at that box's
    /// edge, and the lift springs back the box the fingers stretched.
    #[cfg(feature = "std")]
    fn latched_scroll_target(
        &mut self,
        source: ScrollInputSource,
        under_pointer: impl FnOnce() -> Vec<(DomId, NodeId)>,
        pointer: Option<LogicalPosition>,
        eff_x: f32,
        eff_y: f32,
        now: &Instant,
    ) -> Option<(DomId, NodeId)> {
        if matches!(
            source,
            ScrollInputSource::Programmatic | ScrollInputSource::AnimateTo
        ) {
            return self.select_scroll_target(under_pointer().into_iter(), eff_x, eff_y);
        }
        let continues = self
            .gesture_latch
            .as_ref()
            .is_some_and(|latch| latch.continues(source, now, pointer));
        if !continues {
            self.gesture_latch = Some(ScrollGestureLatch {
                chain: under_pointer(),
                target: None,
                wheel: source == ScrollInputSource::WheelDiscrete,
                fingers_down: source == ScrollInputSource::TrackpadContinuous,
                pointer,
                last_input: now.clone(),
            });
        }
        let latch = self.gesture_latch.as_ref()?;
        let handed_over = || self.select_scroll_target(latch.chain.iter().copied(), eff_x, eff_y);
        let target = match source {
            ScrollInputSource::TrackpadMomentum | ScrollInputSource::TrackpadEnd => latch
                .target
                .filter(|&(dom_id, node_id)| self.is_node_scrollable(dom_id, node_id))
                .or_else(handed_over),
            // The way the finger went at the end decides: a strip that took the first sideways steps of a flick down the page
            // leaves the roll to the page.
            ScrollInputSource::TouchFling(_) => latch
                .target
                .filter(|&(dom_id, node_id)| self.can_consume_delta(dom_id, node_id, eff_x, eff_y))
                .or_else(handed_over),
            _ => handed_over(),
        };
        if let Some(latch) = self.gesture_latch.as_mut() {
            if target.is_some() {
                latch.target = target;
            }
            latch.last_input = now.clone();
            if matches!(source, ScrollInputSource::TrackpadEnd | ScrollInputSource::TouchFling(_)) {
                latch.fingers_down = false;
            }
        }
        target
    }

    /// MWA-B2: choose the scroll node a wheel/trackpad event should drive.
    ///
    /// `candidates` must be ordered innermost-first; `eff_x`/`eff_y` are the
    /// direction-normalized deltas (post `scroll_sign()`: positive = offset
    /// grows = view moves toward content's down/right). The first candidate
    /// with remaining travel in a moved direction wins; if every candidate
    /// is pinned, the innermost scrollable is returned so the gesture still
    /// anchors under the pointer (matches CSS default overscroll behavior).
    fn select_scroll_target<I>(
        &self,
        candidates: I,
        eff_x: f32,
        eff_y: f32,
    ) -> Option<(DomId, NodeId)>
    where
        I: Iterator<Item = (DomId, NodeId)>,
    {
        let mut fallback = None;
        for (dom_id, node_id) in candidates {
            if !self.is_node_scrollable(dom_id, node_id) {
                continue;
            }
            if fallback.is_none() {
                fallback = Some((dom_id, node_id));
            }
            if self.can_consume_delta(dom_id, node_id, eff_x, eff_y) {
                return Some((dom_id, node_id));
            }
        }
        fallback
    }

    /// A vertical wheel over a box that can ONLY scroll horizontally moves it
    /// horizontally.
    ///
    /// Every browser does this, and without it a horizontal strip — a page
    /// rail, a tab bar, a filmstrip — is simply dead to the normal gesture. A
    /// mouse wheel has no horizontal axis at all, and on a Mac trackpad a
    /// genuine horizontal swipe is frequently claimed by the system for
    /// back/forward navigation, so the vertical delta is in practice the only
    /// input such a box can ever receive.
    ///
    /// Only applies when the delta is purely vertical and the target has no
    /// vertical travel whatsoever: a box that scrolls both ways keeps both
    /// axes, and a real horizontal delta is passed through untouched.
    ///
    /// The RAW device delta was already stored in `pending_wheel_event` above,
    /// so wheel-as-zoom widgets still see what the hardware actually reported.
    fn map_wheel_onto_the_only_scrollable_axis(
        &self,
        dom_id: DomId,
        node_id: NodeId,
        delta_x: f32,
        delta_y: f32,
    ) -> (f32, f32) {
        const EPS: f32 = 0.5;
        if delta_x.abs() > EPS || delta_y.abs() <= EPS {
            return (delta_x, delta_y);
        }
        let Some(state) = self.states.get(&(dom_id, node_id)) else {
            return (delta_x, delta_y);
        };
        let (max_x, max_y) = state.max_scroll_offsets();
        if max_y <= EPS && max_x > EPS {
            (delta_y, 0.0)
        } else {
            (delta_x, delta_y)
        }
    }

    /// MWA-B10: the a11y tree's scroll surface for a node — current offset
    /// plus max travel per axis, or `None` when the node isn't scrollable.
    /// Screen readers use this (with the ScrollUp/Down/... actions) to
    /// drive the same inbound handler mouse users exercise.
    #[must_use]
    pub fn a11y_scroll_info(
        &self,
        dom_id: DomId,
        node_id: NodeId,
    ) -> Option<(LogicalPosition, f32, f32)> {
        let state = self.states.get(&(dom_id, node_id))?;
        let (max_x, max_y) = state.max_scroll_offsets();
        if max_x <= 0.0 && max_y <= 0.0 {
            return None;
        }
        Some((state.current_offset, max_x, max_y))
    }

    /// `true` when the node still has travel in the direction of the
    /// normalized delta on at least one moved axis — the boundary-handoff
    /// test for [`select_scroll_target`](Self::select_scroll_target).
    fn can_consume_delta(&self, dom_id: DomId, node_id: NodeId, eff_x: f32, eff_y: f32) -> bool {
        const EPS: f32 = 0.5;
        let Some(state) = self.states.get(&(dom_id, node_id)) else {
            return false;
        };
        let (max_x, max_y) = state.max_scroll_offsets();
        let off = state.current_offset;

        let x_ok = if eff_x > EPS {
            off.x < max_x - EPS
        } else if eff_x < -EPS {
            off.x > EPS
        } else {
            false
        };
        let y_ok = if eff_y > EPS {
            off.y < max_y - EPS
        } else if eff_y < -EPS {
            off.y > EPS
        } else {
            false
        };
        x_ok || y_ok
    }

    /// Get a clone of the scroll input queue (for sharing with timer callbacks).
    ///
    /// The timer callback stores this in its `RefAny` data and calls `take_all()`
    /// each tick to consume pending inputs.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn get_input_queue(&self) -> ScrollInputQueue {
        self.scroll_input_queue.clone()
    }

    /// Advances scroll animations by one tick, returns repaint info
    #[allow(clippy::suboptimal_flops)]
    // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
    // Instant is a ref-counted FFI clock handle; called by every dll backend's event loop by value.
    #[allow(clippy::needless_pass_by_value)]
    pub fn tick(&mut self, now: Instant) -> ScrollTickResult {
        let mut result = ScrollTickResult::default();
        for ((dom_id, node_id), state) in &mut self.states {
            if let Some(anim) = &state.animation {
                let elapsed = now.duration_since(&anim.start_time);
                let t = elapsed.div(&anim.duration).min(1.0);
                let eased_t = apply_easing(t, anim.easing);

                state.current_offset = LogicalPosition {
                    x: anim.start_offset.x + (anim.target_offset.x - anim.start_offset.x) * eased_t,
                    y: anim.start_offset.y + (anim.target_offset.y - anim.start_offset.y) * eased_t,
                };
                result.needs_repaint = true;
                result.updated_nodes.push((*dom_id, *node_id));

                if t >= 1.0 {
                    state.animation = None;
                }
            }
        }
        result
    }

    /// One frame of the scroll easings: the step every frame driver takes before it paints.
    ///
    /// Moves each easing to where the clock puts it ([`Self::tick`]) and, when one moved, builds the scrollbar
    /// geometry again, so a press finds the thumb where it is painted. Returns whether a repaint is owed.
    ///
    /// `now` is asked for only when an easing is running: the clock hands out a heap-allocated instant, and an
    /// idle window must not pay for one every frame. Pass the engine's own clock (`Instant::now`, which follows
    /// the scripted clock of a scenario), not the system's: an easing starts on the engine's clock, so a frame
    /// that read the system's would never see it move while a scenario waits.
    pub fn advance_easings(&mut self, now: impl FnOnce() -> Instant) -> bool {
        if !self.has_active_animations() {
            return false;
        }
        let repaint = self.tick(now()).needs_repaint;
        if repaint {
            self.calculate_scrollbar_states();
        }
        repaint
    }

    /// Returns `true` if any scroll node has an active easing animation.
    ///
    /// Used by GPU render paths to skip rendering when the UI is completely
    /// static (no scroll animations, no layout changes).
    #[must_use]
    pub fn has_active_animations(&self) -> bool {
        self.states.values().any(|s| s.animation.is_some())
    }

    // "Which scroll container does this node live in / chain to" is not the
    // manager's to answer: it follows CONTAINING BLOCKS, which only the
    // layout tree knows (`LayoutWindow::scroll_box_of_node`). The DOM walk
    // that stood here answered the page for a fixed box.

    /// Check if a node is scrollable (has overflow:scroll/auto and overflowing content)
    ///
    /// Uses `virtual_scroll_size` (when set) instead of `content_rect` for the
    /// overflow check, so `VirtualView` nodes with large virtual content are correctly
    /// identified as scrollable even when only a small subset is rendered.
    fn is_node_scrollable(&self, dom_id: DomId, node_id: NodeId) -> bool {
        let result = self.states.get(&(dom_id, node_id)).is_some_and(|state| {
            let effective = state.effective_content_size();
            let has_horizontal = effective.width > state.container_rect.size.width;
            let has_vertical = effective.height > state.container_rect.size.height;
            has_horizontal || has_vertical
        });
        result
    }

    // +spec:overflow:4000a6 - scroll position as offset from scroll origin within scrollport
    /// Sets scroll position immediately (no animation), clamped to valid bounds.
    pub fn set_scroll_position(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        position: LogicalPosition,
        now: Instant,
    ) {
        let state = self
            .states
            .entry((dom_id, node_id))
            .or_insert_with(|| AnimatedScrollState::new(now.clone()));
        let clamped = state.clamp(position);
        state.current_offset = clamped;
        state.animation = None;
        state.last_activity = now;
    }

    /// Sets scroll position immediately without clamping.
    ///
    /// Used by the scroll physics timer which does its own rubber-band clamping.
    /// Allows the offset to go outside [0, `max_scroll`] for overscroll/rubber-banding.
    pub fn set_scroll_position_unclamped(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        position: LogicalPosition,
        now: Instant,
    ) {
        let state = self
            .states
            .entry((dom_id, node_id))
            .or_insert_with(|| AnimatedScrollState::new(now.clone()));
        state.current_offset = position;
        state.animation = None;
        state.last_activity = now;
    }

    /// Scrolls by a delta amount with animation
    pub fn scroll_by(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        delta: LogicalPosition,
        duration: Duration,
        easing: EasingFunction,
        now: Instant,
    ) {
        let current = self.get_current_offset(dom_id, node_id).unwrap_or_default();
        let target = LogicalPosition {
            x: current.x + delta.x,
            y: current.y + delta.y,
        };
        self.scroll_to(dom_id, node_id, target, duration, easing, now);
    }

    /// Scrolls to an absolute position with animation
    ///
    /// If duration is zero, the position is set immediately without animation.
    pub fn scroll_to(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        target: LogicalPosition,
        duration: Duration,
        easing: EasingFunction,
        now: Instant,
    ) {
        // For zero duration, set position immediately
        let is_zero = match &duration {
            Duration::System(s) => s.secs == 0 && s.nanos == 0,
            Duration::Tick(t) => t.tick_diff == 0,
        };

        if is_zero {
            self.set_scroll_position(dom_id, node_id, target, now);
            return;
        }

        let state = self
            .states
            .entry((dom_id, node_id))
            .or_insert_with(|| AnimatedScrollState::new(now.clone()));
        let clamped_target = state.clamp(target);
        state.animation = Some(ScrollAnimation {
            start_time: now.clone(),
            duration,
            start_offset: state.current_offset,
            target_offset: clamped_target,
            easing,
        });
        state.last_activity = now;
    }

    /// Updates the container and content bounds for a scrollable node
    pub fn update_node_bounds(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        container_rect: LogicalRect,
        content_rect: LogicalRect,
        now: Instant,
    ) {
        let state = self
            .states
            .entry((dom_id, node_id))
            .or_insert_with(|| AnimatedScrollState::new(now));
        state.container_rect = container_rect;
        state.content_rect = content_rect;
        state.current_offset = state.clamp(state.current_offset);
    }

    /// Updates virtual scroll bounds for a `VirtualView` node.
    ///
    /// Called after `VirtualView` callback returns to propagate the virtual content size
    /// to the `ScrollManager`. Clamp logic then uses `virtual_scroll_size` (when set)
    /// instead of `content_rect` for max scroll bounds.
    ///
    /// If no scroll state exists yet for this node (because `register_or_update_scroll_node`
    /// hasn't been called yet), this creates a default state so the virtual size is preserved.
    pub fn update_virtual_scroll_bounds(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        virtual_scroll_size: LogicalSize,
        virtual_scroll_offset: Option<LogicalPosition>,
    ) {
        let key = (dom_id, node_id);
        let state = self.states.entry(key).or_insert_with(|| {
            // AzInstant (System on std, safe Tick on no-clock targets) — not the
            // WASM-panicking std::time::Instant::now(). (A refinement would thread
            // the window's get_system_time_fn callback through for hookability.)
            AnimatedScrollState::new(Instant::now())
        });
        // How far the view's window moved in its virtual space, when it was
        // somewhere before (`virtual_scroll_offset` is the origin of what is
        // materialized: the callers hand it over together with the virtual
        // view manager's).
        let moved = match (state.virtual_scroll_offset, virtual_scroll_offset) {
            (Some(was), Some(now)) => LogicalPosition::new(now.x - was.x, now.y - was.y),
            _ => LogicalPosition::zero(),
        };
        state.virtual_scroll_size = Some(virtual_scroll_size);
        state.virtual_scroll_offset = virtual_scroll_offset;
        // Re-clamp with new virtual bounds
        state.current_offset = state.clamp(state.current_offset);

        // THE CONTENT MOVED WITH IT. A nested dom is placed at `view box +
        // origin of what is materialized` (`NestedDomPlacement::origin`), and
        // the placements are published after a layout only. A view that
        // re-materializes in place (a pan inside its overscan, a scroll of a
        // virtualized list: no layout) moved its child dom's pixels, and
        // every dom nested deeper, by `moved` - and the bars of the scroll
        // boxes in them were still pressed where they had been. The
        // placements, and the viewports that lie inside this view, follow
        // here: at the next publication they are replaced by the same values.
        if moved.x != 0.0 || moved.y != 0.0 {
            for placement in self.nested_doms.values_mut() {
                if placement.host_frames.contains(&key) {
                    placement.origin.x += moved.x;
                    placement.origin.y += moved.y;
                }
                for (viewport, frames, _) in &mut placement.viewports {
                    if frames.contains(&key) {
                        viewport.origin.x += moved.x;
                        viewport.origin.y += moved.y;
                    }
                }
            }
        }
    }

    /// Returns the current scroll offset for a node
    #[must_use]
    pub fn get_current_offset(&self, dom_id: DomId, node_id: NodeId) -> Option<LogicalPosition> {
        self.states
            .get(&(dom_id, node_id))
            .map(|s| s.current_offset)
    }

    /// Returns the timestamp of last scroll activity for a node
    #[must_use]
    pub fn get_last_activity_time(&self, dom_id: DomId, node_id: NodeId) -> Option<Instant> {
        self.states
            .get(&(dom_id, node_id))
            .map(|s| s.last_activity.clone())
    }

    /// The user pressed the thumb of `orientation`'s scrollbar on `node_id`
    /// and is dragging it. The bar counts as active for as long as the drag
    /// lasts (see [`Self::thumb_drag`]).
    pub fn begin_thumb_drag(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        orientation: ScrollbarOrientation,
        now: Instant,
    ) {
        self.thumb_drag = Some((dom_id, node_id, orientation));
        // Holding the bar is the user moving the view as much as the wheel
        // is, and it does not go through the input queue at all.
        self.note_user_scroll();
        self.touch_activity(dom_id, node_id, now);
    }

    /// The thumb drag ended (release, or the pointer/window went away). The
    /// bar's activity stamp restarts from `now`, so the fade delay is counted
    /// from the release and not from the last scroll the drag produced.
    pub fn end_thumb_drag(&mut self, now: Instant) {
        if let Some((dom_id, node_id, _)) = self.thumb_drag.take() {
            self.touch_activity(dom_id, node_id, now);
        }
    }

    /// The scrollbar thumb being held right now, if any.
    #[must_use]
    pub const fn thumb_drag(&self) -> Option<(DomId, NodeId, ScrollbarOrientation)> {
        self.thumb_drag
    }

    /// Whether `orientation`'s scrollbar on `node_id` is being held.
    #[must_use]
    pub fn is_thumb_dragged(
        &self,
        dom_id: DomId,
        node_id: NodeId,
        orientation: ScrollbarOrientation,
    ) -> bool {
        self.thumb_drag == Some((dom_id, node_id, orientation))
    }

    /// Record activity on a node without moving it: the fade delay restarts
    /// from `now`. A node the manager has never scrolled has no state and
    /// therefore no visible bar to keep alive; nothing is created for it.
    fn touch_activity(&mut self, dom_id: DomId, node_id: NodeId, now: Instant) {
        if let Some(state) = self.states.get_mut(&(dom_id, node_id)) {
            state.last_activity = now;
        }
    }

    /// Returns the internal scroll state for a node
    #[must_use]
    pub fn get_scroll_state(&self, dom_id: DomId, node_id: NodeId) -> Option<&AnimatedScrollState> {
        self.states.get(&(dom_id, node_id))
    }

    /// Returns a read-only snapshot of a scroll node's state.
    ///
    /// This is the preferred way for timer callbacks to query scroll state,
    /// since they only have `&CallbackInfo` (read-only access).
    ///
    /// When `virtual_scroll_size` is set (for `VirtualView` nodes), the max scroll
    /// bounds are computed from the virtual size instead of `content_rect`.
    #[must_use]
    pub fn get_scroll_node_info(&self, dom_id: DomId, node_id: NodeId) -> Option<ScrollNodeInfo> {
        let state = self.states.get(&(dom_id, node_id))?;
        let (max_x, max_y) = state.max_scroll_offsets();
        Some(ScrollNodeInfo {
            current_offset: state.current_offset,
            container_rect: state.container_rect,
            content_rect: state.content_rect,
            max_scroll_x: max_x,
            max_scroll_y: max_y,
            overscroll_behavior_x: state.overscroll_behavior_x,
            overscroll_behavior_y: state.overscroll_behavior_y,
            overflow_scrolling: state.overflow_scrolling,
        })
    }

    /// Whether ANY node in any dom currently has a non-zero scroll offset -
    /// the cheap guard for consumers whose rects are content-space and only
    /// valid at zero scroll (patch damage replay, mover blits).
    #[must_use]
    pub fn any_nonzero_offset(&self) -> bool {
        if self.states.is_empty() {
            return false;
        }
        self.states
            .values()
            .any(|s| s.current_offset.x != 0.0 || s.current_offset.y != 0.0)
    }

    /// The nodes of `dom_id` that registration gave a scrollbar on either
    /// axis ([`AnimatedScrollState::bar`]), in node order, without a copy of
    /// the states. `GpuStateManager::refresh_scroll_driven_transforms` holds
    /// its list of scroll-driven boxes against it once per frame: a bar
    /// raised after the layout pass (a text edit, a `VirtualView`'s extent)
    /// is registered here, so a node named here and not there says the list
    /// is out of date.
    pub fn nodes_with_a_bar(&self, dom_id: DomId) -> impl Iterator<Item = NodeId> + '_ {
        self.states
            .range((dom_id, NodeId::ZERO)..)
            .take_while(move |((dom, _), _)| *dom == dom_id)
            .filter(|(_, state)| {
                state.horizontal_bar.is_present() || state.vertical_bar.is_present()
            })
            .map(|((_, node), _)| *node)
    }

    /// Returns all scroll positions for nodes in a specific DOM
    ///
    /// # `ScrollPosition` coordinate convention (MIXED — read before consuming)
    ///
    /// The two rects of the emitted [`ScrollPosition`] do NOT live in the same
    /// space, and a consumer that subtracts one origin from the other gets
    /// garbage:
    ///
    /// - `parent_rect` — the container's border box in **absolute window coordinates**
    ///   (`calculated_positions[node]`, see `shell2::common::layout::register_scroll_nodes`). Only
    ///   `size` is meaningful to most consumers; the origin exists for `scroll_into_view`.
    /// - `children_rect.origin` — the **scroll offset itself**, i.e. `current_offset`: the distance
    ///   already scrolled, measured from the scroll origin, clamped to `[0, content − container]`.
    ///   It is NOT the absolute position of the scrolled content, and it is NOT relative to
    ///   `parent_rect.origin`. Content is painted at `position − offset` (`cpurender::raster`), so
    ///   a positive value means "scrolled down/right".
    /// - `children_rect.size` — the scrollable content size (the `VirtualView` virtual size when
    ///   one was reported, else the laid-out content size).
    ///
    /// `content_rect.origin` is never carried out of here because it is always
    /// zero in the state (`register_or_update_scroll_node` builds it that way,
    /// and `clamp` reads only its size) — the absolute-content-rect reading of
    /// `children_rect` is not even representable.
    ///
    /// The round trip is the identity: `LayoutWindow::set_scroll_position`
    /// feeds `children_rect.origin` straight back into `set_scroll_position`.
    #[must_use]
    pub fn get_scroll_states_for_dom(&self, dom_id: DomId) -> BTreeMap<NodeId, ScrollPosition> {
        // M12.7: iterating an EMPTY hashbrown map (RawIterRange) mis-lifts to
        // wasm and loops forever (same class as the font-id / GPU-cache loops).
        // For the headless web path `states` is empty; guard it (len-based, no
        // iteration). Desktop unchanged.
        if self.states.is_empty() {
            return BTreeMap::new();
        }
        self.states
            .iter()
            .filter(|((d, _), _)| *d == dom_id)
            .map(|((_, node_id), state)| {
                // Use virtual_scroll_size (from VirtualView callback) when available,
                // otherwise fall back to content_rect.size from layout.
                let effective_content_size = state.effective_content_size();
                (
                    *node_id,
                    ScrollPosition {
                        parent_rect: state.container_rect,
                        children_rect: LogicalRect::new(
                            state.current_offset,
                            effective_content_size,
                        ),
                    },
                )
            })
            .collect()
    }

    /// Apply the node's resolved `overscroll-behavior-x` / `-y`.
    ///
    /// Called by `register_scroll_nodes` right before registration, so the
    /// value is in place for the very first physics tick that can see this
    /// node. Kept separate from `register_or_update_scroll_node` on purpose:
    /// that function is also called from tests and other hosts that have no
    /// `StyledDom` to resolve CSS against, and threading two more parameters
    /// through every one of them to pass `Auto` would be noise.
    ///
    /// A node with no state yet is ignored — registration happens immediately
    /// after and seeds `Auto`, which this then overwrites on the next pass.
    pub fn set_overscroll_behavior(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        x: azul_css::props::style::scrollbar::OverscrollBehavior,
        y: azul_css::props::style::scrollbar::OverscrollBehavior,
    ) {
        if let Some(state) = self.states.get_mut(&(dom_id, node_id)) {
            state.overscroll_behavior_x = x;
            state.overscroll_behavior_y = y;
        }
    }

    /// Registers or updates a scrollable node with its container and content
    /// sizes and the bar each of its axes carries. This should be called after
    /// layout for each node that has overflow:scroll or overflow:auto with
    /// overflowing content - and for each node that HAD, so a box whose
    /// content fits again loses its bars and its offset instead of keeping the
    /// ones it overflowed with (`register_scroll_nodes`).
    ///
    /// `horizontal_bar` / `vertical_bar` are layout's per-axis answer
    /// (`ScrollbarRequirements::presence`) - the bars [`Self::calculate_scrollbar_states`]
    /// builds and [`Self::hit_test_scrollbars`] finds, and nothing else.
    ///
    /// If the node already exists, updates container/content rects without changing scroll offset.
    /// If the node is new, initializes with zero scroll offset.
    pub fn register_or_update_scroll_node(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        container_rect: LogicalRect,
        content_size: LogicalSize,
        now: Instant,
        horizontal_bar: ScrollbarPresence,
        vertical_bar: ScrollbarPresence,
    ) {
        let key = (dom_id, node_id);

        let content_rect = LogicalRect {
            origin: LogicalPosition::zero(),
            size: content_size,
        };

        if let Some(existing) = self.states.get_mut(&key) {
            // Was the current offset an OUT-of-bounds overscroll under the OLD
            // bounds? Capture that BEFORE the rects are overwritten. An
            // out-of-bounds value here is a LIVE rubber-band the physics timer
            // owns: snapping it back on a DOM regen makes the next physics tick
            // compute a discontinuous delta that tears the content and drags the
            // overlay scrollbar (the "only on DOM re-generation" artifact) — so
            // preserve it. But an offset that was IN bounds and only exceeds the
            // new max because the CONTENT SHRANK MUST re-clamp, or a shrunk
            // scroller keeps a bogus offset until the next set_scroll_position.
            // (The earlier `if clamped == current_offset { current = clamped }`
            // guard was a no-op that re-clamped NOTHING, so a shrink was never
            // honored.)
            // A real rubber-band is a FINITE out-of-bounds value. Non-finite
            // garbage (a NaN/inf written through set_scroll_position_unclamped)
            // is NOT an overscroll to protect — it must be re-clamped to a sane
            // finite value (clamp maps NaN/inf → 0 / max_travel).
            let off = existing.current_offset;
            let was_overscrolling =
                off.x.is_finite() && off.y.is_finite() && existing.clamp(off) != off;

            // Update rects, keep scroll offset
            existing.container_rect = container_rect;
            existing.content_rect = content_rect;
            existing.horizontal_bar = horizontal_bar;
            existing.vertical_bar = vertical_bar;

            if !was_overscrolling {
                // A range that shrank under the offset MOVES the view - a
                // field whose text fits again goes back to its start. The
                // frame paints the offsets the manager holds (the CPU path
                // compares them with the last frame's), so the move needs no
                // mark of its own.
                existing.current_offset = existing.clamp(off);
            }
        } else {
            // +spec:overflow:8c7aa1 - initial scroll position is zero (scroll origin for LTR/TTB)
            self.states.insert(
                key,
                AnimatedScrollState {
                    current_offset: LogicalPosition::zero(),
                    animation: None,
                    last_activity: now,
                    container_rect,
                    content_rect,
                    virtual_scroll_size: None,
                    virtual_scroll_offset: None,
                    overscroll_behavior_x:
                        azul_css::props::style::scrollbar::OverscrollBehavior::Auto,
                    overscroll_behavior_y:
                        azul_css::props::style::scrollbar::OverscrollBehavior::Auto,
                    overflow_scrolling: azul_css::props::style::scrollbar::OverflowScrolling::Auto,
                    horizontal_bar,
                    vertical_bar,
                },
            );
        }
    }

    /// Refresh the CONTENT size of a registered scroll node in place. The
    /// container, the bars and the offset stay; the offset is clamped into the
    /// new range the way a registration clamps it (a live rubber-band is left
    /// alone).
    ///
    /// The text-edit fast path's half of registration
    /// (`LayoutWindow::reshape_text_node`): a keystroke grows the text
    /// without a relayout, and the caret reveal that follows it in the SAME
    /// pass is clamped against this size. Refreshed only when the box's
    /// scrollbar necessity flipped, a box that already overflowed kept the
    /// extent of the previous keystroke, and the reveal stopped one
    /// character short.
    ///
    /// Returns `false`, changing nothing, when the node has no state.
    pub fn update_content_size(
        &mut self,
        dom_id: DomId,
        node_id: NodeId,
        content_size: LogicalSize,
    ) -> bool {
        let Some(state) = self.states.get_mut(&(dom_id, node_id)) else {
            return false;
        };
        let off = state.current_offset;
        let was_overscrolling =
            off.x.is_finite() && off.y.is_finite() && state.clamp(off) != off;
        state.content_rect.size = content_size;
        if !was_overscrolling {
            state.current_offset = state.clamp(off);
        }
        true
    }

    /// Forget `node_id`'s scroll state - offset, bounds, bars - for a node that
    /// is no longer a scroll container at all (`register_scroll_nodes`). A
    /// node that merely stopped overflowing keeps its state, refreshed. A
    /// thumb held on it is let go: there is no bar left to hold.
    pub fn remove_scroll_node(&mut self, dom_id: DomId, node_id: NodeId) {
        // Its frames go with it: a node that is registered again later gets
        // them republished by `register_scroll_nodes`.
        self.scroll_ancestors.remove(&(dom_id, node_id));
        if self.states.remove(&(dom_id, node_id)).is_none() {
            return;
        }
        self.scrollbar_states
            .retain(|(d, n, _), _| (*d, *n) != (dom_id, node_id));
        if self
            .thumb_drag
            .is_some_and(|(d, n, _)| d == dom_id && n == node_id)
        {
            self.thumb_drag = None;
        }
    }

    /// The scrollbar requirements of box `layout_index` of `tree`, the tree
    /// of `dom_id`'s layout result: what the registration raised beside the
    /// tree ([`RaisedBars`]), else the layout pass's own answer in it.
    ///
    /// THE read for whoever runs after `register_scroll_nodes` and asks
    /// whether a box has a bar - the fade, the thumbs' transforms, the
    /// registration's own next run on the same result. A set made for another
    /// tree answers nothing: the tree's own value is returned.
    #[must_use]
    pub fn scrollbar_info(
        &self,
        dom_id: DomId,
        layout_index: usize,
        tree: &LayoutTree,
    ) -> Option<ScrollbarRequirements> {
        if let Some(raised) = self.raised_bars.get(&dom_id) {
            if core::ptr::eq(raised.tree.as_ptr(), tree) {
                if let Some(reqs) = raised.bars.get(&layout_index) {
                    return Some(*reqs);
                }
            }
        }
        tree.warm(LayoutNodeId::new(layout_index))
            .and_then(|warm| warm.scrollbar_info)
    }

    /// Records `reqs` as the amended requirements of box `layout_index` of
    /// `tree`, the tree of `dom_id`'s layout result (`register_scroll_nodes`,
    /// where a flag was raised).
    ///
    /// Beside the tree while anything else holds it - the solver's cache
    /// does after a layout pass, and a write into it would copy every node of
    /// it. Into the tree when the result holds it alone (a text edit made it
    /// the result's own, a hand-built result): as always, and no copy.
    pub fn raise_bars(
        &mut self,
        dom_id: DomId,
        tree: &mut Arc<LayoutTree>,
        layout_index: usize,
        reqs: ScrollbarRequirements,
    ) {
        if let Some(own) = Arc::get_mut(tree) {
            if let Some(warm) = own.warm_mut(LayoutNodeId::new(layout_index)) {
                warm.scrollbar_info = Some(reqs);
            }
            return;
        }
        let stands_for_tree = self.raised_bars.get(&dom_id).is_some_and(|raised| {
            core::ptr::eq(raised.tree.as_ptr(), Arc::as_ptr(tree))
        });
        if !stands_for_tree {
            self.raised_bars.insert(
                dom_id,
                RaisedBars {
                    tree: Arc::downgrade(tree),
                    bars: BTreeMap::new(),
                },
            );
        }
        if let Some(raised) = self.raised_bars.get_mut(&dom_id) {
            raised.bars.insert(layout_index, reqs);
        }
    }

    /// Drops what was raised beside ANOTHER tree than `tree` for `dom_id`:
    /// the top of a DOM's registration. What was raised beside `tree` itself
    /// stays - `register_scroll_nodes` runs more than once on one layout
    /// result (the layout funnel, then the shell), the display list built in
    /// between paints the bar, and a flag is only ever raised.
    pub fn keep_raised_bars_of(&mut self, dom_id: DomId, tree: &LayoutTree) {
        let of_another_tree = self
            .raised_bars
            .get(&dom_id)
            .is_some_and(|raised| !core::ptr::eq(raised.tree.as_ptr(), tree));
        if of_another_tree {
            self.raised_bars.remove(&dom_id);
        }
    }

    /// Drops what was raised beside the tree of `dom_id`'s layout result: a
    /// layout pass makes the result anew, and the registration that follows
    /// it derives the bars again - also when the pass handed the same tree on
    /// (nothing changed), which the set's own check by tree cannot see.
    pub fn forget_raised_bars(&mut self, dom_id: DomId) {
        self.raised_bars.remove(&dom_id);
    }

    /// Writes what was raised beside `tree` (the tree of `dom_id`'s layout
    /// result) INTO it and forgets the set: for whoever reads or writes the
    /// tree's own flags after the registration - a text edit's reshape, which
    /// makes the tree the result's own anyway, and a display-list build from
    /// the result's tree, whose `paint_scrollbars` reads `warm.scrollbar_info`.
    ///
    /// One copy of the tree while the solver's cache shares it
    /// (`cache::own_mut`): the copy the registration made after every pass,
    /// made now only when such a reader follows the pass. Nothing to do, and
    /// no copy, for a DOM without raised bars. Answers whether it wrote any: a
    /// list from before does not have them.
    pub fn settle_raised_bars(&mut self, dom_id: DomId, tree: &mut Arc<LayoutTree>) -> bool {
        let Some(raised) = self.raised_bars.remove(&dom_id) else {
            return false;
        };
        let RaisedBars {
            tree: stood_for,
            bars,
        } = raised;
        let same_tree = core::ptr::eq(stood_for.as_ptr(), Arc::as_ptr(tree));
        // The `Weak` goes before the write: a tree the result holds alone is
        // then written in place.
        drop(stood_for);
        if !same_tree || bars.is_empty() {
            return false;
        }
        let own = crate::solver3::cache::own_mut(tree);
        for (layout_index, reqs) in bars {
            if let Some(warm) = own.warm_mut(LayoutNodeId::new(layout_index)) {
                warm.scrollbar_info = Some(reqs);
            }
        }
        true
    }

    /// How many boxes of `dom_id` have requirements raised beside their tree:
    /// what a test reads.
    #[cfg(test)]
    pub(crate) fn raised_bar_count(&self, dom_id: DomId) -> usize {
        self.raised_bars
            .get(&dom_id)
            .map_or(0, |raised| raised.bars.len())
    }

    /// Record the scroll containers above `node_id` in its own dom - the
    /// scroll frames it is painted in. Replaces what was recorded before; an
    /// empty list forgets the node. Published by `register_scroll_nodes`.
    pub fn set_scroll_ancestors(&mut self, dom_id: DomId, node_id: NodeId, ancestors: Vec<NodeId>) {
        if ancestors.is_empty() {
            self.scroll_ancestors.remove(&(dom_id, node_id));
        } else {
            self.scroll_ancestors.insert((dom_id, node_id), ancestors);
        }
    }

    /// How far the scroll containers above `node_id` (see
    /// [`Self::set_scroll_ancestors`]) have moved it: its box - and its
    /// scrollbar - is painted this much up and to the left of where it was
    /// laid out.
    #[must_use]
    pub fn ancestor_scroll_offset(&self, dom_id: DomId, node_id: NodeId) -> LogicalPosition {
        self.scroll_ancestors
            .get(&(dom_id, node_id))
            .map_or_else(LogicalPosition::zero, |ancestors| {
                ancestors
                    .iter()
                    .filter_map(|ancestor| self.get_current_offset(dom_id, *ancestor))
                    .fold(LogicalPosition::zero(), |sum, offset| {
                        LogicalPosition::new(sum.x + offset.x, sum.y + offset.y)
                    })
            })
    }

    /// Record where every nested dom is composited ([`NestedDomPlacement`]),
    /// replacing what was recorded before. Published by
    /// `register_scroll_nodes`.
    pub fn set_nested_dom_placements(&mut self, placements: BTreeMap<DomId, NestedDomPlacement>) {
        self.nested_doms = placements;
    }

    /// The summed CURRENT offsets of `frames`.
    fn offset_of_frames(&self, frames: &[(DomId, NodeId)]) -> LogicalPosition {
        frames
            .iter()
            .filter_map(|(dom_id, node_id)| self.get_current_offset(*dom_id, *node_id))
            .fold(LogicalPosition::zero(), |sum, offset| {
                LogicalPosition::new(sum.x + offset.x, sum.y + offset.y)
            })
    }

    /// Where `dom_id`'s 0-relative coordinates start in the window NOW: its
    /// [`NestedDomPlacement`] resolved against the current offsets, the host
    /// transform applied. Zero for the window's own dom and for a dom no
    /// host mounts.
    #[must_use]
    pub fn dom_window_origin(&self, dom_id: DomId) -> LogicalPosition {
        self.dom_rect_to_window(dom_id, LogicalRect::zero()).origin
    }

    /// `rect`, in `dom_id`'s 0-relative space, where the window shows it
    /// NOW: moved to the dom's placement, up and left by its host frames'
    /// current offsets, then through the host transform (the bounds of the
    /// mapped rect). Unchanged for the window's own dom and for a dom no host
    /// mounts.
    fn dom_rect_to_window(&self, dom_id: DomId, rect: LogicalRect) -> LogicalRect {
        let Some(placement) = self.nested_doms.get(&dom_id) else {
            return rect;
        };
        let scroll = self.offset_of_frames(&placement.host_frames);
        Self::placed(
            LogicalRect::new(
                LogicalPosition::new(
                    rect.origin.x + placement.origin.x - scroll.x,
                    rect.origin.y + placement.origin.y - scroll.y,
                ),
                rect.size,
            ),
            placement.host_transform.as_ref(),
        )
    }

    /// `rect` through a host transform, if there is one.
    fn placed(
        rect: LogicalRect,
        transform: Option<&crate::headless::ScreenMapAffine>,
    ) -> LogicalRect {
        transform.map_or(rect, |t| t.map_rect(rect))
    }

    /// Does `dom_id` show at window point `point` - inside every viewport
    /// it is composited through? The window's own dom shows everywhere.
    fn dom_shows_at(&self, dom_id: DomId, point: LogicalPosition) -> bool {
        self.nested_doms.get(&dom_id).is_none_or(|placement| {
            placement
                .viewports
                .iter()
                .all(|(viewport, frames, transform)| {
                    let scroll = self.offset_of_frames(frames);
                    Self::placed(
                        LogicalRect::new(
                            LogicalPosition::new(
                                viewport.origin.x - scroll.x,
                                viewport.origin.y - scroll.y,
                            ),
                            viewport.size,
                        ),
                        transform.as_ref(),
                    )
                    .contains(point)
                })
        })
    }

    // Scrollbar State Management

    /// Calculate scrollbar states for all visible scrollbars.
    /// This should be called once per frame after layout is complete.
    /// Uses the shared `compute_scrollbar_geometry()` for consistent geometry.
    ///
    /// The tracks are in WINDOW space - where the bars are painted, which is
    /// what the pointer is hit-tested with: a bar is painted inside every
    /// scroll frame above its box, so its layout-space track is moved by
    /// [`Self::ancestor_scroll_offset`]. Built from the layout-space
    /// scrollport alone, a box on a scrolled page had its bar found where it
    /// had been laid out, the page's scroll away from where it was drawn.
    /// A box of a nested (`VirtualView`) dom is laid out 0-relative, so its
    /// track is lifted to where the host composites that dom
    /// ([`Self::dom_window_origin`]); without it a child dom's bar was
    /// pressed near the window's top-left corner, over the page.
    pub fn calculate_scrollbar_states(&mut self) {
        self.scrollbar_states.clear();

        // One bar per axis that HAS one (`AnimatedScrollState::bar`, layout's
        // answer from the axis's overflow and the node's style) - not per
        // axis whose content happens to be larger than its box. The size
        // comparison built a 16px bar for a `scrollbar-width: none` box (a
        // TextInput's value line, which it then covered, taking every press
        // on the text), a bar down an `overflow-y: hidden` axis whose content
        // ran past the bottom, and no bar for an `overflow: scroll` box whose
        // painted bar had nothing to scroll.
        //
        // The thumb ratio uses virtual_scroll_size (when set), so VirtualView
        // nodes with large virtual content show correct scrollbar geometry.
        for orientation in [
            ScrollbarOrientation::Vertical,
            ScrollbarOrientation::Horizontal,
        ] {
            let states: Vec<_> = self
                .states
                .iter()
                .filter_map(|((dom_id, node_id), scroll_state)| {
                    let mut state =
                        Self::calculate_scrollbar_state_from_geometry(scroll_state, orientation)?;
                    // Moved by the frames above the box in its own dom, and
                    // lifted out of a nested dom's 0-relative space to where
                    // its host composites it (host frames and transform).
                    let shift = self.ancestor_scroll_offset(*dom_id, *node_id);
                    let in_dom = LogicalRect::new(
                        LogicalPosition::new(
                            state.track_rect.origin.x - shift.x,
                            state.track_rect.origin.y - shift.y,
                        ),
                        state.track_rect.size,
                    );
                    state.track_rect = self.dom_rect_to_window(*dom_id, in_dom);
                    Some(((*dom_id, *node_id, orientation), state))
                })
                .collect();

            self.scrollbar_states.extend(states);
        }
    }

    /// The bar `scroll_state` carries on `orientation`'s axis, measured with
    /// the shared `compute_scrollbar_geometry_with_button_size()` from the
    /// same thickness and buttons `paint_scrollbars` draws it with. `None`
    /// when the axis has no bar - nothing to build, draw or press - and for a
    /// bar no geometry could be built for (its thickness is the divisor of
    /// `scale`).
    fn calculate_scrollbar_state_from_geometry(
        scroll_state: &AnimatedScrollState,
        orientation: ScrollbarOrientation,
    ) -> Option<ScrollbarState> {
        let bar = scroll_state.bar(orientation);
        let scrollbar_thickness = bar.thickness();
        if !bar.is_present() || !scrollbar_thickness.is_finite() || scrollbar_thickness <= 0.0 {
            return None;
        }

        let content_size = scroll_state.effective_content_size();

        let scroll_offset = match orientation {
            ScrollbarOrientation::Vertical => scroll_state.current_offset.y,
            ScrollbarOrientation::Horizontal => scroll_state.current_offset.x,
        };

        let other_axis = match orientation {
            ScrollbarOrientation::Vertical => ScrollbarOrientation::Horizontal,
            ScrollbarOrientation::Horizontal => ScrollbarOrientation::Vertical,
        };
        let has_other_scrollbar = scroll_state.bar(other_axis).is_present();

        let geom = compute_scrollbar_geometry_with_button_size(
            orientation,
            scroll_state.container_rect,
            content_size,
            scroll_offset,
            scrollbar_thickness,
            has_other_scrollbar,
            bar.button_size(),
        );

        // Build ScrollbarState from the shared geometry
        let scale = match orientation {
            ScrollbarOrientation::Vertical => {
                LogicalPosition::new(1.0, geom.track_rect.size.height / scrollbar_thickness)
            }
            ScrollbarOrientation::Horizontal => {
                LogicalPosition::new(geom.track_rect.size.width / scrollbar_thickness, 1.0)
            }
        };

        Some(ScrollbarState {
            visible: true,
            orientation,
            base_size: scrollbar_thickness,
            scale,
            thumb_position_ratio: geom.scroll_ratio,
            thumb_size_ratio: geom.thumb_size_ratio,
            track_rect: geom.track_rect,
            button_size: geom.button_size,
            usable_track_length: geom.usable_track_length,
            thumb_length: geom.thumb_length,
            thumb_offset: geom.thumb_offset,
        })
    }

    /// Get scrollbar state for hit-testing
    #[must_use]
    pub fn get_scrollbar_state(
        &self,
        dom_id: DomId,
        node_id: NodeId,
        orientation: ScrollbarOrientation,
    ) -> Option<&ScrollbarState> {
        self.scrollbar_states.get(&(dom_id, node_id, orientation))
    }

    /// Iterate over all visible scrollbar states
    pub(crate) fn iter_scrollbar_states(
        &self,
    ) -> impl Iterator<Item = ((DomId, NodeId, ScrollbarOrientation), &ScrollbarState)> + '_ {
        self.scrollbar_states.iter().map(|(k, v)| (*k, v))
    }

    // Scrollbar Hit-Testing

    /// Hit-test scrollbars for a specific node at the given position.
    /// Returns Some if the position is inside a scrollbar for this node.
    pub(crate) fn hit_test_scrollbar(
        &self,
        dom_id: DomId,
        node_id: NodeId,
        global_pos: LogicalPosition,
    ) -> Option<ScrollbarHit> {
        // Check both vertical and horizontal scrollbars for this node
        [
            ScrollbarOrientation::Vertical,
            ScrollbarOrientation::Horizontal,
        ]
        .into_iter()
        .find_map(|orientation| {
            self.hit_test_scrollbar_axis(dom_id, node_id, orientation, global_pos)
        })
    }

    /// Hit-test ONE bar - `node_id`'s on `orientation`'s axis - at the given
    /// window position: which part of it lies there, by the bar's live
    /// geometry. `None` when the bar does not exist, cannot be pressed, or
    /// does not cover the point.
    ///
    /// Geometry only: whether the bar is PAINTED on top there is the press
    /// arbiter's question (`LayoutWindow::scrollbar_at`).
    #[must_use]
    pub fn hit_test_scrollbar_axis(
        &self,
        dom_id: DomId,
        node_id: NodeId,
        orientation: ScrollbarOrientation,
        global_pos: LogicalPosition,
    ) -> Option<ScrollbarHit> {
        let scrollbar_state = self.scrollbar_states.get(&(dom_id, node_id, orientation))?;
        if !scrollbar_state.visible {
            return None;
        }

        // Check if position is inside scrollbar track - and inside the
        // viewports its dom shows through: a child dom's bar scrolled out
        // of its `VirtualView` is not there to press.
        if !scrollbar_state.track_rect.contains(global_pos) || !self.dom_shows_at(dom_id, global_pos)
        {
            return None;
        }

        // Calculate local position relative to track origin
        let local_pos = LogicalPosition::new(
            global_pos.x - scrollbar_state.track_rect.origin.x,
            global_pos.y - scrollbar_state.track_rect.origin.y,
        );

        // Determine which component was hit
        let component = scrollbar_state.hit_test_component(local_pos);

        Some(ScrollbarHit {
            dom_id,
            node_id,
            orientation,
            component,
            local_position: local_pos,
            global_position: global_pos,
        })
    }

    /// Perform hit-testing for all scrollbars at the given global position.
    ///
    /// This iterates through all visible scrollbars in reverse z-order (top to bottom)
    /// and returns the first hit. Use this when you don't know which node to check.
    ///
    /// GEOMETRY ONLY: the tracks, not what is painted over them or which
    /// ancestor clips them away. The press arbiter
    /// (`LayoutWindow::scrollbar_at`, behind `route_press`) asks this first,
    /// as the cheap filter, and then the paint order. Only bars that exist are
    /// candidates: [`Self::calculate_scrollbar_states`] builds one per axis
    /// whose [`ScrollbarPresence`] has one, and a box whose style draws no bar
    /// leaves its whole area to its content. A faded-out overlay bar still
    /// counts: the fade is paint-only, and a press where the bar lives grabs
    /// it, as it always has.
    ///
    /// For better performance, use `hit_test_scrollbar()` when you already have
    /// a hit-tested node from `WebRender`.
    #[must_use]
    pub fn hit_test_scrollbars(&self, global_pos: LogicalPosition) -> Option<ScrollbarHit> {
        use crate::solver3::scrollbar::is_viewport_scroller;

        // The VIEWPORT's bar first: it is painted over the whole page, after
        // everything the root's stacking context holds, so wherever it lies
        // over another bar - a scroll box flush with the window's edge - it is
        // the bar the user sees and presses. Reverse key order alone tried it
        // LAST (the root element is node 0) and handed the press to the bar
        // underneath.
        let viewport = self
            .scrollbar_states
            .iter()
            .filter(|((dom, node, _), _)| is_viewport_scroller(*dom, *node));
        // Then the rest in reverse order, to hit top-most scrollbars first
        let rest = self
            .scrollbar_states
            .iter()
            .rev()
            .filter(|((dom, node, _), _)| !is_viewport_scroller(*dom, *node));
        viewport.chain(rest).find_map(|((dom_id, node_id, orientation), _)| {
            self.hit_test_scrollbar_axis(*dom_id, *node_id, *orientation, global_pos)
        })
    }
}

// AnimatedScrollState Implementation

impl AnimatedScrollState {
    /// The size scroll bounds are computed against: the VirtualView-published
    /// virtual size when this node hosts one, else the laid-out content size.
    /// THE single owner of that rule — every consumer (clamping, wheel
    /// redirection, scrollability, thumb geometry, the per-dom snapshot) goes
    /// through this instead of re-deriving the `map_or` by hand.
    #[must_use]
    pub fn effective_content_size(&self) -> LogicalSize {
        self.virtual_scroll_size.unwrap_or(self.content_rect.size)
    }

    /// Max positive scroll offset per axis, from `effective_content_size`
    /// against the container. Zero on non-overflowing axes.
    #[must_use]
    pub fn max_scroll_offsets(&self) -> (f32, f32) {
        let effective = self.effective_content_size();
        (
            (effective.width - self.container_rect.size.width).max(0.0),
            (effective.height - self.container_rect.size.height).max(0.0),
        )
    }

    // +spec:overflow:60f6a1 - scroll origin defaults to block-start inline-start corner (0,0)
    /// Create a new scroll state initialized at offset (0, 0).
    pub(crate) const fn new(now: Instant) -> Self {
        Self {
            current_offset: LogicalPosition::zero(),
            animation: None,
            last_activity: now,
            container_rect: LogicalRect::zero(),
            content_rect: LogicalRect::zero(),
            virtual_scroll_size: None,
            virtual_scroll_offset: None,
            overscroll_behavior_x: azul_css::props::style::scrollbar::OverscrollBehavior::Auto,
            overscroll_behavior_y: azul_css::props::style::scrollbar::OverscrollBehavior::Auto,
            overflow_scrolling: azul_css::props::style::scrollbar::OverflowScrolling::Auto,
            horizontal_bar: ScrollbarPresence::None,
            vertical_bar: ScrollbarPresence::None,
        }
    }

    /// The bar on `orientation`'s axis, as registration last described it.
    #[must_use]
    pub const fn bar(&self, orientation: ScrollbarOrientation) -> ScrollbarPresence {
        match orientation {
            ScrollbarOrientation::Vertical => self.vertical_bar,
            ScrollbarOrientation::Horizontal => self.horizontal_bar,
        }
    }

    /// Clamp a scroll position to valid bounds (0 to `max_scroll`).
    ///
    /// When `virtual_scroll_size` is set (for `VirtualView` nodes), the max bounds
    /// are computed from the virtual size instead of `content_rect`.
    pub(crate) fn clamp(&self, position: LogicalPosition) -> LogicalPosition {
        let (max_x, max_y) = self.max_scroll_offsets();
        LogicalPosition {
            x: position.x.max(0.0).min(max_x),
            y: position.y.max(0.0).min(max_y),
        }
    }
}

// Easing Functions

/// Apply an easing function to a normalized time value (0.0 to 1.0).
/// Used by `ScrollAnimation::tick()` for smooth scroll animations.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma;
                                   // keep explicit a*b+c
pub(crate) fn apply_easing(t: f32, easing: EasingFunction) -> f32 {
    match easing {
        EasingFunction::Linear => t,
        EasingFunction::EaseOut => 1.0 - (1.0 - t).powi(3),
        EasingFunction::EaseInOut => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
            }
        }
        // Critically-damped spring released at the target (x(t) settles as
        // (1+ωt)·e^(−ωt)): position = 1 − (1+ωt)e^(−ωt), ω chosen so the
        // curve is within ~0.6% of the target at t = 1 (ω = 7). The exact
        // landing is guaranteed by the clamp below — no asymptotic crawl.
        // Same curve family the scroll physics integrates numerically
        // (spring_constant_from_bounce_duration), evaluated analytically.
        EasingFunction::Spring => {
            const OMEGA: f32 = 7.0;
            let settle = 1.0 - (1.0 + OMEGA * t) * (-OMEGA * t).exp();
            // Normalize so t = 1 maps EXACTLY to 1.0: `end` goes through
            // the SAME arithmetic as settle(1), so the division is 1.0 in
            // f32 bit-for-bit (a hand-typed constant differed in the last
            // ulp and t=1 landed at 0.99999994).
            let end = 1.0 - (1.0 + OMEGA) * (-OMEGA).exp();
            (settle / end).clamp(0.0, 1.0)
        }
    }
}

#[cfg(test)]
mod last_action_wins {
    use super::{RevealRequest, ScrollInputSource, ScrollManager};

    /// THE LAW, as the user stated it (2026-09-21):
    ///
    /// > the LAST action should always win, so that scrolling is not
    /// > interrupted (and vice versa: if I do key input to a component that is
    /// > off-screen then it should be scrolled into view - because now the key
    /// > input is the "last" thing)
    ///
    /// Reported as: click a checkbox, then turn the wheel, and the reveal
    /// keeps hauling the view back to the thing that was clicked - the user
    /// cannot scroll away from whatever they last touched.
    ///
    /// BOTH directions are pinned here on purpose. A "fix" that simply stops
    /// revealing would satisfy the first half and break the second, which is
    /// the half the user called out by name.
    #[test]
    fn a_reveal_moves_the_view_only_while_it_is_the_last_thing_that_happened() {
        let mut sm = ScrollManager::new();

        // Nothing has happened yet, so nothing is to be revealed: a reveal is
        // CAUSED by an input (a focus that seeds a caret requests one).
        assert!(
            !sm.reveal_may_move_view(),
            "no input has asked for a reveal: none is pending",
        );

        // A focus change asks for a reveal - and THEN the user turns the
        // wheel. The wheel is the last action, so the reveal asked for before
        // it is dropped.
        sm.request_reveal(RevealRequest::Caret);
        sm.note_user_scroll();
        assert!(
            !sm.reveal_may_move_view(),
            "the user scrolled AFTER the reveal was asked for: the stale reveal must not haul \
             the view back, or scrolling away from a focused node is impossible",
        );

        // The wheel does not disable the reveal for good. Key input to a
        // component the user has just scrolled off-screen is now the last
        // thing that happened, so it reveals.
        sm.request_reveal(RevealRequest::Caret);
        assert!(
            sm.reveal_may_move_view(),
            "key input AFTER a user scroll is the last action: the off-screen component it \
             reaches must be scrolled into view",
        );

        // ...and the next wheel step takes the view back again.
        sm.note_user_scroll();
        assert!(
            !sm.reveal_may_move_view(),
            "a reveal still pending when the wheel turns must not move the view",
        );
    }

    /// Contract 1: a request is consumed exactly once - whoever performs it
    /// takes it, and the next layout finds nothing left to reveal.
    #[test]
    fn a_reveal_request_is_consumed_exactly_once() {
        let mut sm = ScrollManager::new();
        sm.request_reveal(RevealRequest::Selection);
        assert_eq!(sm.pending_reveal(), Some(RevealRequest::Selection));
        assert_eq!(sm.take_pending_reveal(), Some(RevealRequest::Selection));
        assert_eq!(
            sm.take_pending_reveal(),
            None,
            "a performed reveal is gone: re-performing it every layout is what fought the wheel"
        );
    }

    /// Contracts 2 and 3: a user scroll after a request drops it; a request
    /// issued after a user scroll wins. And the newest request replaces an
    /// older one - a caret move after a selection op reveals the caret.
    #[test]
    fn the_newest_of_a_request_and_a_user_scroll_wins() {
        let mut sm = ScrollManager::new();
        sm.request_reveal(RevealRequest::Selection);
        sm.note_user_scroll();
        assert_eq!(sm.pending_reveal(), None, "the wheel came last");

        sm.note_user_scroll();
        sm.request_reveal(RevealRequest::Caret);
        assert_eq!(sm.pending_reveal(), Some(RevealRequest::Caret), "the key came last");

        sm.request_reveal(RevealRequest::Selection);
        assert_eq!(
            sm.pending_reveal(),
            Some(RevealRequest::Selection),
            "the newest request replaces the older one"
        );
    }

    /// A thumb drag is the user's hand too: it drops a pending reveal.
    #[test]
    fn a_scrollbar_thumb_drag_drops_a_pending_reveal() {
        use azul_core::{
            dom::{DomId, NodeId, ScrollbarOrientation},
            task::Instant,
        };
        let mut sm = ScrollManager::new();
        sm.request_reveal(RevealRequest::Caret);
        sm.begin_thumb_drag(
            DomId::ROOT_ID,
            NodeId::new(1),
            ScrollbarOrientation::Vertical,
            Instant::now(),
        );
        assert_eq!(sm.pending_reveal(), None);
    }

    /// Only the user's own hand counts as a user scroll. The engine puts its
    /// own motion through the same queue - a caret glide rides `AnimateTo`,
    /// an app's `scroll_to` rides `Programmatic` - and a reveal must not be
    /// read back as the user having scrolled away from it.
    #[test]
    fn the_engines_own_scrolling_is_not_the_user_scrolling() {
        for user in [
            ScrollInputSource::WheelDiscrete,
            ScrollInputSource::TrackpadContinuous,
            ScrollInputSource::TrackpadMomentum,
            ScrollInputSource::TrackpadEnd,
            ScrollInputSource::TouchFling(crate::managers::fling::FlingCurve::Android),
            ScrollInputSource::TouchCatch,
        ] {
            assert!(user.is_user_scroll(), "{user:?} is the user's own hand");
        }
        for engine in [
            ScrollInputSource::Programmatic,
            ScrollInputSource::AnimateTo,
        ] {
            assert!(
                !engine.is_user_scroll(),
                "{engine:?} is the engine moving the view, not the user",
            );
        }
    }
}

#[cfg(test)]
mod spring_easing_laws {
    use azul_core::events::EasingFunction;

    use super::*;

    #[test]
    fn spring_hits_both_endpoints_exactly_and_is_monotone() {
        assert_eq!(apply_easing(0.0, EasingFunction::Spring), 0.0);
        assert_eq!(apply_easing(1.0, EasingFunction::Spring), 1.0);
        let mut prev = 0.0f32;
        for i in 1..=100 {
            let v = apply_easing(i as f32 / 100.0, EasingFunction::Spring);
            assert!(v >= prev, "monotone: {prev} -> {v} at step {i}");
            assert!((0.0..=1.0).contains(&v));
            prev = v;
        }
    }

    #[test]
    fn spring_front_loads_motion_like_a_released_spring() {
        // More than 60% of the distance covered by half time (fast pull,
        // gentle landing) — distinguishes it from Linear and EaseInOut.
        let half = apply_easing(0.5, EasingFunction::Spring);
        assert!(half > 0.6, "front-loaded: {half}");
        assert!(half > apply_easing(0.5, EasingFunction::Linear));
    }
}

impl crate::managers::NodeIdRemap for ScrollManager {
    /// Rewrite every `(DomId, NodeId)` key for `dom` and DROP the scroll state of
    /// nodes that were unmounted.
    ///
    /// The previous implementation only rewrote keys whose id actually changed and
    /// *kept* everything else "conservatively" — which silently re-attached the
    /// scroll offset of a deleted node to whatever node inherited its index.
    /// `node_moves` contains an entry for every matched node, so "absent from the
    /// map" unambiguously means "unmounted".
    fn remap_node_ids(&mut self, dom: DomId, map: &crate::managers::NodeIdMap) {
        #[cfg(feature = "std")]
        {
            let boxes: Vec<NodeId> = self.states.keys().filter(|(d, _)| *d == dom).map(|(_, n)| *n).collect();
            if self.scroll_input_queue.renumber(dom, map, &boxes) {
                self.settle_scroll_gesture();
            }
            // So that a `Scroll` callback of this pass still finds the step it takes back.
            if let Some(queued) = self.queued_this_pass.as_mut().filter(|queued| queued.dom_id == dom) {
                queued.node_id = map.resolve(queued.node_id).unwrap_or(queued.node_id);
            }
        }
        crate::managers::remap_dom_keys(&mut self.states, dom, map);
        // The gesture in flight keeps its boxes under their new ids. When one
        // of them unmounted the page under the pointer changed, and the next
        // input starts a new gesture over what is there now.
        let remap = |(d, n): (DomId, NodeId)| {
            if d == dom {
                map.resolve(n).map(|n| (d, n))
            } else {
                Some((d, n))
            }
        };
        if let Some(mut latch) = self.gesture_latch.take() {
            let chain: Option<Vec<_>> = latch.chain.iter().map(|&b| remap(b)).collect();
            let target = latch.target.map(remap);
            if let (Some(chain), None | Some(Some(_))) = (chain, target) {
                latch.chain = chain;
                latch.target = target.flatten();
                self.gesture_latch = Some(latch);
            }
        }
        // Ancestor lists hold node ids of the OLD tree in their values too;
        // `register_scroll_nodes` publishes them afresh after the layout the
        // new tree gets, so the stale ones are simply dropped.
        self.scroll_ancestors.retain(|(d, _), _| *d != dom);
        // The same for the placements that name the dom's nodes (as a host)
        // or the dom itself.
        self.nested_doms.retain(|nested, placement| {
            *nested != dom
                && placement
                    .host_frames
                    .iter()
                    .chain(placement.viewports.iter().flat_map(|(_, frames, _)| frames.iter()))
                    .all(|(d, _)| *d != dom)
        });

        let old = core::mem::take(&mut self.scrollbar_states);
        for ((d, old_node_id, orientation), state) in old {
            if d != dom {
                self.scrollbar_states
                    .insert((d, old_node_id, orientation), state);
            } else if let Some(new_node_id) = map.resolve(old_node_id) {
                self.scrollbar_states
                    .insert((d, new_node_id, orientation), state);
            }
        }
    }
}

// ============================================================================
// Natural-scroll direction — unit tests (#17)
// ============================================================================
#[cfg(all(test, feature = "std"))]
mod natural_scroll_tests {
    use azul_core::{
        dom::{DomId, NodeId},
        geom::LogicalPosition,
        task::Instant,
    };

    use super::*;

    fn raw_input(dx: f32, dy: f32) -> ScrollInput {
        ScrollInput {
            dom_id: DomId::ROOT_ID,
            node_id: NodeId::new(0),
            delta: LogicalPosition::new(dx, dy),
            timestamp: Instant::now(),
            source: ScrollInputSource::WheelDiscrete,
            device: ScrollInputDevice::TestDriver,
        }
    }

    #[test]
    #[allow(clippy::float_cmp)] // test asserts exact float equality on deterministic values
    fn default_is_traditional_and_inverts_raw_delta() {
        // With AZ_NATURAL_SCROLL unset, the default is traditional: the offset
        // delta is the NEGATION of the raw input — exactly what the per-platform
        // `-delta` hardcodes used to do, now centralised.
        let mut m = ScrollManager::new();
        assert!(!m.is_natural_scroll(), "default must be traditional");
        m.record_scroll_input(raw_input(3.0, 10.0));
        let q = m.get_input_queue().take_all();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].delta.x, -3.0, "x must be inverted by the default sign");
        assert_eq!(
            q[0].delta.y, -10.0,
            "y must be inverted by the default sign"
        );
    }

    #[test]
    #[allow(clippy::float_cmp)] // test asserts exact float equality on deterministic values
    fn natural_passes_raw_delta_through() {
        let mut m = ScrollManager::new();
        m.set_natural_scroll(true);
        assert!(m.is_natural_scroll());
        m.record_scroll_input(raw_input(3.0, 10.0));
        let q = m.get_input_queue().take_all();
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].delta.x, 3.0, "natural mode must NOT invert x");
        assert_eq!(q[0].delta.y, 10.0, "natural mode must NOT invert y");
    }

    #[test]
    #[allow(clippy::float_cmp)] // test asserts exact float equality on deterministic values
    fn toggling_flips_sign_for_subsequent_input() {
        // Same raw input, opposite directions before/after the toggle — proves the
        // single flag is the only thing controlling direction.
        let mut m = ScrollManager::new();
        m.record_scroll_input(raw_input(0.0, 5.0));
        m.set_natural_scroll(true);
        m.record_scroll_input(raw_input(0.0, 5.0));
        let q = m.get_input_queue().take_all();
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].delta.y, -5.0, "traditional first");
        assert_eq!(q[1].delta.y, 5.0, "natural after toggle");
    }

    /// A finger on a touch screen pulls the content, whatever is set for wheels: with "natural" scrolling on, a list ran away
    /// from the finger.
    #[test]
    #[allow(clippy::float_cmp)] // test asserts exact float equality on deterministic values
    fn a_finger_takes_the_content_with_it_in_both_directions_of_the_wheel() {
        for natural in [false, true] {
            let mut m = ScrollManager::new();
            m.set_natural_scroll(natural);
            m.record_scroll_input(ScrollInput {
                source: ScrollInputSource::TrackpadContinuous,
                device: ScrollInputDevice::Touchscreen,
                ..raw_input(3.0, 10.0)
            });
            let q = m.get_input_queue().take_all();
            assert_eq!(
                (q[0].delta.x, q[0].delta.y),
                (-3.0, -10.0),
                "natural: {natural}"
            );
        }
    }

    // MWA-B2: nested-scroll target selection (innermost-first + handoff).

    fn nested_setup() -> (ScrollManager, DomId, NodeId, NodeId) {
        use azul_core::geom::{LogicalRect, LogicalSize};

        let now = Instant::now();
        let mut m = ScrollManager::new();
        let dom = DomId::ROOT_ID;
        // Ancestors have LOWER arena ids than descendants.
        let outer = NodeId::from_usize(1).unwrap();
        let inner = NodeId::from_usize(9).unwrap();
        // Outer: 200x200 viewport over 200x1000 content → max_y = 800.
        m.register_or_update_scroll_node(
            dom,
            outer,
            LogicalRect {
                origin: LogicalPosition::zero(),
                size: LogicalSize {
                    width: 200.0,
                    height: 200.0,
                },
            },
            LogicalSize {
                width: 200.0,
                height: 1000.0,
            },
            now.clone(),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 8.0 },
        );
        // Inner: 100x100 viewport over 100x300 content → max_y = 200.
        m.register_or_update_scroll_node(
            dom,
            inner,
            LogicalRect {
                origin: LogicalPosition::zero(),
                size: LogicalSize {
                    width: 100.0,
                    height: 100.0,
                },
            },
            LogicalSize {
                width: 100.0,
                height: 300.0,
            },
            now,
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 8.0 },
        );
        (m, dom, outer, inner)
    }

    #[test]
    fn nested_scroll_prefers_innermost_with_room() {
        let (m, dom, outer, inner) = nested_setup();
        // Innermost-first candidate order, scrolling "down" (eff +y).
        let picked = m.select_scroll_target([(dom, inner), (dom, outer)].into_iter(), 0.0, 1.0);
        assert_eq!(picked, Some((dom, inner)), "inner has room → inner wins");
    }

    #[test]
    fn nested_scroll_hands_off_to_ancestor_at_boundary() {
        let (mut m, dom, outer, inner) = nested_setup();
        // Pin the inner container at its bottom edge (max_y = 200).
        m.states.get_mut(&(dom, inner)).unwrap().current_offset =
            LogicalPosition { x: 0.0, y: 200.0 };

        let down = m.select_scroll_target([(dom, inner), (dom, outer)].into_iter(), 0.0, 1.0);
        assert_eq!(down, Some((dom, outer)), "inner pinned at bottom → handoff");

        let up = m.select_scroll_target([(dom, inner), (dom, outer)].into_iter(), 0.0, -1.0);
        assert_eq!(
            up,
            Some((dom, inner)),
            "inner has room upward → inner again"
        );
    }

    #[test]
    fn nested_scroll_falls_back_to_innermost_when_all_pinned() {
        let (mut m, dom, outer, inner) = nested_setup();
        m.states.get_mut(&(dom, inner)).unwrap().current_offset =
            LogicalPosition { x: 0.0, y: 200.0 };
        m.states.get_mut(&(dom, outer)).unwrap().current_offset =
            LogicalPosition { x: 0.0, y: 800.0 };

        let picked = m.select_scroll_target([(dom, inner), (dom, outer)].into_iter(), 0.0, 1.0);
        assert_eq!(
            picked,
            Some((dom, inner)),
            "everything pinned → innermost fallback (gesture stays under pointer)"
        );
    }
}

// ============================================================================
// Adversarial unit tests (autotest fleet)
//
// Hostile inputs for every category in the task file: numeric (NaN / ±inf /
// MIN / MAX / zero / saturation), predicates (invariants at the boundary),
// getters (defined value on a default/empty instance) and constructors.
// Every assertion below documents the *actual* behavior — nothing is weakened
// to make it pass.
// ============================================================================
#[cfg(all(test, feature = "std"))]
mod autotest_generated {
    #![allow(clippy::float_cmp)] // tests assert exact float results on deterministic inputs

    use std::collections::HashMap;

    use azul_core::{
        dom::{DomId, NodeId, ScrollbarOrientation},
        events::EasingFunction,
        geom::{LogicalPosition, LogicalRect, LogicalSize},
        hit_test::{FullHitTest, HitTest, OverflowingScrollNode, ScrollHitTestItem},
        task::{Duration, Instant, SystemTick, SystemTickDiff, SystemTimeDiff},
    };

    use super::*;
    use crate::managers::hover::HoverManager;

    // ---------------------------------------------------------------- helpers

    const DOM: DomId = DomId::ROOT_ID;
    const DOM1: DomId = DomId { inner: 1 };

    fn node(i: usize) -> NodeId {
        NodeId::new(i)
    }

    /// Deterministic tick-clock instant — no wall clock, no flakiness.
    fn at(t: u64) -> Instant {
        Instant::Tick(SystemTick::new(t))
    }

    fn tick_dur(d: u64) -> Duration {
        Duration::Tick(SystemTickDiff { tick_diff: d })
    }

    fn sys_dur(secs: u64, nanos: u32) -> Duration {
        Duration::System(SystemTimeDiff { secs, nanos })
    }

    fn pos(x: f32, y: f32) -> LogicalPosition {
        LogicalPosition::new(x, y)
    }

    fn size(w: f32, h: f32) -> LogicalSize {
        LogicalSize::new(w, h)
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect::new(pos(x, y), size(w, h))
    }

    /// A manager with node 0 registered: `container` viewport over `content`.
    fn mgr(container: LogicalSize, content: LogicalSize) -> ScrollManager {
        let mut m = ScrollManager::new();
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            LogicalRect::new(LogicalPosition::zero(), container),
            content,
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        m
    }

    /// A bare `AnimatedScrollState` with the given container/content geometry.
    fn state(container: LogicalSize, content: LogicalSize) -> AnimatedScrollState {
        let mut s = AnimatedScrollState::new(at(0));
        s.container_rect = LogicalRect::new(LogicalPosition::zero(), container);
        s.content_rect = LogicalRect::new(LogicalPosition::zero(), content);
        s
    }

    fn input(dx: f32, dy: f32, ts: u64) -> ScrollInput {
        ScrollInput {
            dom_id: DOM,
            node_id: node(0),
            delta: pos(dx, dy),
            timestamp: at(ts),
            source: ScrollInputSource::WheelDiscrete,
            device: ScrollInputDevice::TestDriver,
        }
    }

    fn scrollbar(
        orientation: ScrollbarOrientation,
        track: LogicalRect,
        button_size: f32,
        thumb_offset: f32,
        thumb_length: f32,
    ) -> ScrollbarState {
        ScrollbarState {
            visible: true,
            orientation,
            base_size: 16.0,
            scale: LogicalPosition::new(1.0, 1.0),
            thumb_position_ratio: 0.0,
            thumb_size_ratio: 0.5,
            track_rect: track,
            button_size,
            usable_track_length: 0.0,
            thumb_length,
            thumb_offset,
        }
    }

    /// A `HoverManager` whose current mouse hit-test reports `nodes` as scroll
    /// hit-test nodes in `DOM` (BTreeMap key order; `record_scroll_from_hit_test`
    /// walks them in reverse = innermost-first).
    fn hover_over(nodes: &[usize]) -> HoverManager {
        let mut ht = HitTest::empty();
        for n in nodes {
            ht.scroll_hit_test_nodes.insert(
                node(*n),
                ScrollHitTestItem {
                    point_in_viewport: LogicalPosition::zero(),
                    point_relative_to_item: Default::default(),
                    scroll_node: OverflowingScrollNode::default(),
                },
            );
        }
        let mut full = FullHitTest::empty(None);
        full.hovered_nodes.insert(DOM, ht);
        let mut hm = HoverManager::new();
        hm.push_hit_test(InputPointId::Mouse, full);
        hm
    }

    // ============================================================ apply_easing
    // (numeric: zero / min_max / negative / overflow / nan_inf)

    #[test]
    fn apply_easing_endpoints_are_exact_for_every_curve() {
        // The one invariant every easing curve must satisfy: f(0) == 0, f(1) == 1.
        // A violation here would make animations jump at their first/last tick.
        for e in [
            EasingFunction::Linear,
            EasingFunction::EaseOut,
            EasingFunction::EaseInOut,
        ] {
            assert_eq!(apply_easing(0.0, e), 0.0, "f(0) must be 0 for {e:?}");
            assert_eq!(apply_easing(1.0, e), 1.0, "f(1) must be 1 for {e:?}");
        }
    }

    #[test]
    fn apply_easing_is_monotonic_and_bounded_on_the_unit_interval() {
        for e in [
            EasingFunction::Linear,
            EasingFunction::EaseOut,
            EasingFunction::EaseInOut,
        ] {
            let mut prev = f32::NEG_INFINITY;
            for i in 0..=100 {
                let t = i as f32 / 100.0;
                let v = apply_easing(t, e);
                assert!(v.is_finite(), "{e:?}({t}) must be finite, got {v}");
                assert!(
                    (-1e-6..=1.0 + 1e-6).contains(&v),
                    "{e:?}({t}) = {v} escaped [0, 1]"
                );
                assert!(v >= prev - 1e-6, "{e:?} must not go backwards at t={t}");
                prev = v;
            }
        }
    }

    #[test]
    fn apply_easing_nan_propagates_without_panicking() {
        // NaN in => NaN out for every curve (no comparison panic, no unwrap).
        for e in [
            EasingFunction::Linear,
            EasingFunction::EaseOut,
            EasingFunction::EaseInOut,
        ] {
            assert!(
                apply_easing(f32::NAN, e).is_nan(),
                "{e:?}(NaN) must be NaN, not a silently-wrong number"
            );
        }
    }

    #[test]
    fn apply_easing_infinities_saturate_to_infinity_not_panic() {
        assert_eq!(
            apply_easing(f32::INFINITY, EasingFunction::Linear),
            f32::INFINITY
        );
        assert_eq!(
            apply_easing(f32::NEG_INFINITY, EasingFunction::Linear),
            f32::NEG_INFINITY
        );
        // EaseOut: 1 - (1 - inf)^3 = 1 + inf
        assert_eq!(
            apply_easing(f32::INFINITY, EasingFunction::EaseOut),
            f32::INFINITY
        );
        assert_eq!(
            apply_easing(f32::NEG_INFINITY, EasingFunction::EaseOut),
            f32::NEG_INFINITY
        );
        // EaseInOut: t >= 0.5 branch for +inf, t < 0.5 branch for -inf
        assert_eq!(
            apply_easing(f32::INFINITY, EasingFunction::EaseInOut),
            f32::INFINITY
        );
        assert_eq!(
            apply_easing(f32::NEG_INFINITY, EasingFunction::EaseInOut),
            f32::NEG_INFINITY
        );
    }

    #[test]
    fn apply_easing_f32_extremes_do_not_panic() {
        // powi(3) overflows f32 for MIN/MAX inputs — must saturate to +-inf,
        // never trap. (Callers clamp t to [0, 1]; this is the defense in depth.)
        for e in [
            EasingFunction::Linear,
            EasingFunction::EaseOut,
            EasingFunction::EaseInOut,
        ] {
            let hi = apply_easing(f32::MAX, e);
            let lo = apply_easing(f32::MIN, e);
            assert!(!hi.is_nan(), "{e:?}(f32::MAX) must not be NaN");
            assert!(!lo.is_nan(), "{e:?}(f32::MIN) must not be NaN");
        }
        // Subnormal / smallest positive: stays ~0, no denormal blowup.
        assert!(apply_easing(f32::MIN_POSITIVE, EasingFunction::EaseInOut).abs() < 1e-30);
    }

    #[test]
    fn apply_easing_negative_t_is_deterministic_extrapolation() {
        // Out-of-range t is not clamped by apply_easing (the caller does that);
        // pin the exact extrapolated values so a silent change is caught.
        assert_eq!(apply_easing(-1.0, EasingFunction::Linear), -1.0);
        assert_eq!(apply_easing(-1.0, EasingFunction::EaseOut), -7.0);
        assert_eq!(apply_easing(-1.0, EasingFunction::EaseInOut), -4.0);
    }

    #[test]
    fn apply_easing_ease_in_out_is_continuous_at_the_branch_boundary() {
        // t == 0.5 takes the `else` branch; both halves must meet at 0.5.
        assert_eq!(apply_easing(0.5, EasingFunction::EaseInOut), 0.5);
        let just_below = apply_easing(0.499_999, EasingFunction::EaseInOut);
        assert!(
            (just_below - 0.5).abs() < 1e-4,
            "discontinuity at the 0.5 branch: {just_below}"
        );
        assert_eq!(apply_easing(0.5, EasingFunction::EaseOut), 0.875);
    }

    // ================================================ AnimatedScrollState::new
    // (constructor: no_panic / invariants_hold)

    #[test]
    fn animated_scroll_state_new_starts_at_scroll_origin() {
        let s = AnimatedScrollState::new(at(0));
        assert_eq!(s.current_offset, LogicalPosition::zero());
        assert!(s.animation.is_none());
        assert_eq!(s.container_rect, LogicalRect::zero());
        assert_eq!(s.content_rect, LogicalRect::zero());
        assert!(s.virtual_scroll_size.is_none());
        assert!(s.virtual_scroll_offset.is_none());
        // No bar until registration says there is one: a state a programmatic
        // scroll or a VirtualView callback created has nothing to press.
        assert_eq!(s.bar(ScrollbarOrientation::Horizontal), ScrollbarPresence::None);
        assert_eq!(s.bar(ScrollbarOrientation::Vertical), ScrollbarPresence::None);
        // A zero-sized state has no travel: clamp must pin everything to origin.
        assert_eq!(s.clamp(pos(1e9, 1e9)), LogicalPosition::zero());
    }

    // ============================================== AnimatedScrollState::clamp
    // (numeric: zero / min_max / negative / overflow)

    #[test]
    fn clamp_pins_to_zero_and_max_travel() {
        let s = state(size(100.0, 100.0), size(100.0, 500.0));
        // max_x = 0 (no horizontal overflow), max_y = 400.
        assert_eq!(s.clamp(pos(0.0, 0.0)), pos(0.0, 0.0));
        assert_eq!(s.clamp(pos(50.0, 250.0)), pos(0.0, 250.0));
        assert_eq!(s.clamp(pos(-1.0, -1.0)), pos(0.0, 0.0));
        assert_eq!(s.clamp(pos(9999.0, 9999.0)), pos(0.0, 400.0));
    }

    /// A wheel gesture must OPEN and CLOSE, and a second one must open again.
    ///
    /// The bug this pins: `settle_scroll_gesture` had no caller, so a
    /// `WheelDiscrete` gesture never closed. That loses more than `ScrollEnd` —
    /// `note_scroll_phase` only opens a gesture when one is not already open,
    /// so every wheel scroll AFTER the first also fired nothing, for the life
    /// of the window.
    #[test]
    fn a_wheel_gesture_opens_closes_and_can_open_again() {
        let mut s = ScrollManager::default();

        s.note_scroll_phase(ScrollInputSource::WheelDiscrete);
        assert_eq!(
            s.pending_scroll_phase,
            vec![ScrollPhaseTransition::Started],
            "first wheel delta must open a gesture",
        );

        // More deltas in the same gesture do not re-open it.
        s.note_scroll_phase(ScrollInputSource::WheelDiscrete);
        assert_eq!(
            s.pending_scroll_phase,
            vec![ScrollPhaseTransition::Started],
            "a gesture already open must not emit a second Start",
        );

        // The physics timer running dry is the only end a wheel has.
        s.settle_scroll_gesture();
        assert_eq!(
            s.pending_scroll_phase,
            vec![ScrollPhaseTransition::Started, ScrollPhaseTransition::Ended],
            "the timer running dry must close the gesture",
        );

        // The drain clears the queue (event.rs does this each pass).
        s.pending_scroll_phase.clear();

        // THE REGRESSION: without the settle above, this emitted nothing.
        s.note_scroll_phase(ScrollInputSource::WheelDiscrete);
        assert_eq!(
            s.pending_scroll_phase,
            vec![ScrollPhaseTransition::Started],
            "a later wheel gesture must open again after the previous closed",
        );
    }

    /// Settling with no gesture open is a no-op, which is what makes the
    /// unconditional call in the timer's terminate branch safe: that timer also
    /// runs for trackpad flicks (already closed by TrackpadEnd) and for
    /// programmatic scrolls, neither of which should emit anything.
    #[test]
    fn settling_without_a_gesture_emits_nothing() {
        let mut s = ScrollManager::default();
        s.settle_scroll_gesture();
        assert!(s.pending_scroll_phase.is_empty());

        s.note_scroll_phase(ScrollInputSource::Programmatic);
        s.note_scroll_phase(ScrollInputSource::AnimateTo);
        s.settle_scroll_gesture();
        assert!(
            s.pending_scroll_phase.is_empty(),
            "programmatic scrolls are not gestures and must not open one",
        );
    }

    #[test]
    fn clamp_never_produces_negative_max_when_content_is_smaller_than_container() {
        // Content smaller than the viewport => max travel is 0, not negative.
        let s = state(size(500.0, 500.0), size(10.0, 10.0));
        assert_eq!(s.clamp(pos(100.0, 100.0)), LogicalPosition::zero());
        assert_eq!(s.clamp(pos(-100.0, -100.0)), LogicalPosition::zero());
    }

    #[test]
    fn clamp_nan_position_collapses_to_origin_never_stores_nan() {
        // f32::max(NaN, 0.0) == 0.0, so a NaN offset is sanitized to the origin.
        // This is the property the whole scroll pipeline relies on to stay finite.
        let s = state(size(100.0, 100.0), size(100.0, 500.0));
        let c = s.clamp(pos(f32::NAN, f32::NAN));
        assert!(!c.x.is_nan() && !c.y.is_nan(), "clamp must not leak NaN");
        assert_eq!(c, LogicalPosition::zero());
    }

    #[test]
    fn clamp_infinite_position_saturates_to_max_travel() {
        let s = state(size(100.0, 100.0), size(100.0, 500.0));
        assert_eq!(s.clamp(pos(f32::INFINITY, f32::INFINITY)), pos(0.0, 400.0));
        assert_eq!(
            s.clamp(pos(f32::NEG_INFINITY, f32::NEG_INFINITY)),
            LogicalPosition::zero()
        );
        assert_eq!(s.clamp(pos(f32::MAX, f32::MAX)), pos(0.0, 400.0));
        assert_eq!(s.clamp(pos(f32::MIN, f32::MIN)), LogicalPosition::zero());
    }

    #[test]
    fn clamp_nan_geometry_degrades_to_zero_travel() {
        // A NaN content size must not poison the offset: (NaN - w).max(0.0) == 0.0.
        let s = state(size(100.0, 100.0), size(f32::NAN, f32::NAN));
        let c = s.clamp(pos(50.0, 50.0));
        assert!(!c.x.is_nan() && !c.y.is_nan());
        assert_eq!(c, LogicalPosition::zero());
    }

    #[test]
    fn clamp_infinite_content_minus_infinite_container_is_zero_travel_not_nan() {
        // inf - inf = NaN; `.max(0.0)` rescues it to 0.
        let s = state(
            size(f32::INFINITY, f32::INFINITY),
            size(f32::INFINITY, f32::INFINITY),
        );
        let c = s.clamp(pos(10.0, 10.0));
        assert!(!c.x.is_nan() && !c.y.is_nan());
        assert_eq!(c, LogicalPosition::zero());
    }

    #[test]
    fn clamp_prefers_virtual_scroll_size_over_content_rect() {
        let mut s = state(size(100.0, 100.0), size(100.0, 120.0));
        assert_eq!(s.clamp(pos(0.0, 1e9)), pos(0.0, 20.0), "content_rect bound");
        s.virtual_scroll_size = Some(size(100.0, 10_000.0));
        assert_eq!(
            s.clamp(pos(0.0, 1e9)),
            pos(0.0, 9900.0),
            "virtual size must override content_rect"
        );
    }

    // ============================================== ScrollInputQueue (std only)
    // (constructor / getter / predicate / numeric)

    #[test]
    fn input_queue_new_is_empty_and_default_matches() {
        let q = ScrollInputQueue::new();
        assert!(!q.has_pending());
        assert!(q.take_all().is_empty());
        assert!(q.take_recent(10).is_empty());
        assert!(!ScrollInputQueue::default().has_pending());
    }

    #[test]
    fn input_queue_take_all_drains_and_preserves_push_order() {
        let q = ScrollInputQueue::new();
        q.push(input(1.0, 1.0, 1));
        q.push(input(2.0, 2.0, 2));
        assert!(q.has_pending());
        let taken = q.take_all();
        assert_eq!(taken.len(), 2);
        assert_eq!(taken[0].delta.x, 1.0);
        assert_eq!(taken[1].delta.x, 2.0);
        assert!(!q.has_pending(), "take_all must drain the queue");
        assert!(
            q.take_all().is_empty(),
            "second take_all is empty, not stale"
        );
    }

    #[test]
    fn input_queue_take_recent_zero_discards_everything() {
        // max_events = 0: `drain(..len - 0)` removes every event. Documented as
        // "older events beyond max_events are discarded" — with 0 that is all of
        // them, and the queue is left empty (the backlog is dropped, not kept).
        let q = ScrollInputQueue::new();
        q.push(input(1.0, 1.0, 1));
        q.push(input(2.0, 2.0, 2));
        let taken = q.take_recent(0);
        assert!(taken.is_empty(), "take_recent(0) must return nothing");
        assert!(
            !q.has_pending(),
            "take_recent(0) must still drain the queue"
        );
    }

    #[test]
    fn input_queue_take_recent_keeps_the_newest_events_sorted_oldest_first() {
        let q = ScrollInputQueue::new();
        // Pushed out of timestamp order on purpose.
        q.push(input(0.0, 0.0, 5));
        q.push(input(0.0, 0.0, 1));
        q.push(input(0.0, 0.0, 3));
        q.push(input(0.0, 0.0, 9));
        let taken = q.take_recent(2);
        assert_eq!(taken.len(), 2, "backlog must be truncated to max_events");
        assert_eq!(taken[0].timestamp, at(5));
        assert_eq!(taken[1].timestamp, at(9), "newest event must be last");
        assert!(!q.has_pending());
    }

    #[test]
    fn input_queue_take_recent_below_limit_returns_push_order_not_sorted() {
        // NOTE: the doc says "sorted by timestamp (newest last)", but the sort
        // only runs on the overflow path (len > max_events). Below the limit the
        // events come back in PUSH order. Pinning the real behavior here.
        let q = ScrollInputQueue::new();
        q.push(input(0.0, 0.0, 5));
        q.push(input(0.0, 0.0, 1));
        q.push(input(0.0, 0.0, 3));
        let taken = q.take_recent(3);
        assert_eq!(taken.len(), 3);
        let stamps: Vec<_> = taken.iter().map(|e| e.timestamp.clone()).collect();
        assert_eq!(stamps, vec![at(5), at(1), at(3)]);
    }

    #[test]
    fn input_queue_take_recent_usize_max_does_not_overflow() {
        // `events.len() - max_events` would underflow if the length guard were
        // wrong; usize::MAX must simply mean "take everything".
        let q = ScrollInputQueue::new();
        q.push(input(1.0, 0.0, 1));
        q.push(input(2.0, 0.0, 2));
        let taken = q.take_recent(usize::MAX);
        assert_eq!(taken.len(), 2);
        assert!(!q.has_pending());
        // Empty queue + usize::MAX: still no underflow, no panic.
        assert!(q.take_recent(usize::MAX).is_empty());
        assert!(q.take_recent(0).is_empty());
    }

    #[test]
    fn input_queue_clone_shares_one_backing_store() {
        // The timer callback holds a clone; a push through either handle must be
        // visible to the other, otherwise inputs would silently vanish.
        let q = ScrollInputQueue::new();
        let c = q.clone();
        c.push(input(1.0, 2.0, 1));
        assert!(q.has_pending(), "clone must not deep-copy the queue");
        assert_eq!(q.take_all().len(), 1);
        assert!(!c.has_pending(), "draining one handle drains both");
    }

    #[test]
    fn input_queue_accepts_non_finite_deltas_without_panicking() {
        let q = ScrollInputQueue::new();
        q.push(input(f32::NAN, f32::INFINITY, 1));
        q.push(input(f32::MAX, f32::MIN, 2));
        let taken = q.take_recent(usize::MAX);
        assert_eq!(taken.len(), 2);
        assert!(taken[0].delta.x.is_nan());
        assert_eq!(taken[0].delta.y, f32::INFINITY);
    }

    // ======================================= ScrollbarState::hit_test_component
    // (numeric: zero / negative / nan_inf / boundary)

    #[test]
    fn hit_test_component_vertical_maps_each_region() {
        let sb = scrollbar(
            ScrollbarOrientation::Vertical,
            rect(0.0, 0.0, 16.0, 100.0),
            16.0, // button_size
            10.0, // thumb_offset (from end of top button)
            30.0, // thumb_length
        );
        assert_eq!(
            sb.hit_test_component(pos(8.0, 0.0)),
            ScrollbarComponent::TopButton
        );
        assert_eq!(
            sb.hit_test_component(pos(8.0, 15.9)),
            ScrollbarComponent::TopButton
        );
        assert_eq!(
            sb.hit_test_component(pos(8.0, 99.0)),
            ScrollbarComponent::BottomButton
        );
        // Thumb spans [16 + 10, 16 + 10 + 30] = [26, 56].
        assert_eq!(
            sb.hit_test_component(pos(8.0, 26.0)),
            ScrollbarComponent::Thumb
        );
        assert_eq!(
            sb.hit_test_component(pos(8.0, 56.0)),
            ScrollbarComponent::Thumb
        );
        assert_eq!(
            sb.hit_test_component(pos(8.0, 20.0)),
            ScrollbarComponent::Track
        );
        assert_eq!(
            sb.hit_test_component(pos(8.0, 60.0)),
            ScrollbarComponent::Track
        );
    }

    #[test]
    fn hit_test_component_boundaries_are_exact() {
        let sb = scrollbar(
            ScrollbarOrientation::Vertical,
            rect(0.0, 0.0, 16.0, 100.0),
            16.0,
            0.0,
            30.0,
        );
        // y == button_size is NOT the top button (strict <) — it is the thumb start.
        assert_eq!(
            sb.hit_test_component(pos(0.0, 16.0)),
            ScrollbarComponent::Thumb
        );
        // y == track_height - button_size is NOT the bottom button (strict >).
        assert_eq!(
            sb.hit_test_component(pos(0.0, 84.0)),
            ScrollbarComponent::Track
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, 84.001)),
            ScrollbarComponent::BottomButton
        );
    }

    #[test]
    fn hit_test_component_overlay_zero_button_size_has_no_buttons() {
        // Overlay scrollbars get button_size == 0: y == 0 must NOT be a TopButton
        // (strict `<` means the button region is empty).
        let sb = scrollbar(
            ScrollbarOrientation::Vertical,
            rect(0.0, 0.0, 8.0, 100.0),
            0.0,
            0.0,
            50.0,
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, 0.0)),
            ScrollbarComponent::Thumb
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, 50.0)),
            ScrollbarComponent::Thumb
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, 60.0)),
            ScrollbarComponent::Track
        );
        // y == track_height is still not "> track_height - 0" ... it IS equal, so Track.
        assert_eq!(
            sb.hit_test_component(pos(0.0, 100.0)),
            ScrollbarComponent::Track
        );
    }

    #[test]
    fn hit_test_component_nan_position_falls_through_to_track() {
        // Every float comparison against NaN is false, so NaN lands in the
        // final `else` — Track. Deterministic, no panic, no phantom button click.
        let sb = scrollbar(
            ScrollbarOrientation::Vertical,
            rect(0.0, 0.0, 16.0, 100.0),
            16.0,
            10.0,
            30.0,
        );
        assert_eq!(
            sb.hit_test_component(pos(f32::NAN, f32::NAN)),
            ScrollbarComponent::Track
        );
        let hb = scrollbar(
            ScrollbarOrientation::Horizontal,
            rect(0.0, 0.0, 100.0, 16.0),
            16.0,
            10.0,
            30.0,
        );
        assert_eq!(
            hb.hit_test_component(pos(f32::NAN, f32::NAN)),
            ScrollbarComponent::Track
        );
    }

    #[test]
    fn hit_test_component_infinite_position_picks_an_end_button() {
        let sb = scrollbar(
            ScrollbarOrientation::Vertical,
            rect(0.0, 0.0, 16.0, 100.0),
            16.0,
            10.0,
            30.0,
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, f32::NEG_INFINITY)),
            ScrollbarComponent::TopButton
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, f32::INFINITY)),
            ScrollbarComponent::BottomButton
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, f32::MIN)),
            ScrollbarComponent::TopButton
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, f32::MAX)),
            ScrollbarComponent::BottomButton
        );
    }

    #[test]
    fn hit_test_component_ignores_the_cross_axis() {
        // A vertical scrollbar must not care about x (and vice versa) — otherwise
        // a drag that leaves the bar sideways would change component mid-gesture.
        let v = scrollbar(
            ScrollbarOrientation::Vertical,
            rect(0.0, 0.0, 16.0, 100.0),
            16.0,
            10.0,
            30.0,
        );
        for x in [-1e9, -1.0, 0.0, 8.0, 1e9, f32::NAN] {
            assert_eq!(
                v.hit_test_component(pos(x, 30.0)),
                ScrollbarComponent::Thumb
            );
        }
        let h = scrollbar(
            ScrollbarOrientation::Horizontal,
            rect(0.0, 0.0, 100.0, 16.0),
            16.0,
            10.0,
            30.0,
        );
        for y in [-1e9, -1.0, 0.0, 8.0, 1e9, f32::NAN] {
            assert_eq!(
                h.hit_test_component(pos(30.0, y)),
                ScrollbarComponent::Thumb
            );
        }
    }

    #[test]
    fn hit_test_component_degenerate_track_shorter_than_buttons_prefers_top() {
        // button_size > track length: the top/bottom regions overlap. First match
        // wins (TopButton) — no panic, no ambiguity.
        let sb = scrollbar(
            ScrollbarOrientation::Vertical,
            rect(0.0, 0.0, 16.0, 4.0),
            16.0,
            0.0,
            0.0,
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, 0.0)),
            ScrollbarComponent::TopButton
        );
        assert_eq!(
            sb.hit_test_component(pos(0.0, 3.0)),
            ScrollbarComponent::TopButton
        );
    }

    // ========================================================= ScrollManager::new
    // (constructor / getters / predicates on an empty instance)

    #[test]
    fn manager_new_is_empty_and_traditional_by_default() {
        let m = ScrollManager::new();
        assert_eq!(m.debug_counts(), (0, 0));
        assert!(!m.has_active_animations());
        assert!(!m.is_natural_scroll());
        assert_eq!(m.scroll_sign(), -1.0);
        assert!(m.pending_wheel_event.is_none());
        assert!(!m.get_input_queue().has_pending());
        // Getters on an empty manager return None / empty, never panic.
        assert!(m.get_current_offset(DOM, node(0)).is_none());
        assert!(m.get_last_activity_time(DOM, node(0)).is_none());
        assert!(m.get_scroll_state(DOM, node(0)).is_none());
        assert!(m.get_scroll_node_info(DOM, node(0)).is_none());
        assert!(m.a11y_scroll_info(DOM, node(0)).is_none());
        assert!(m.get_scroll_states_for_dom(DOM).is_empty());
        assert!(m
            .get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Vertical)
            .is_none());
        assert!(m.hit_test_scrollbars(pos(0.0, 0.0)).is_none());
        assert_eq!(m.iter_scrollbar_states().count(), 0);
        assert!(!m.is_node_scrollable(DOM, node(0)));
        assert!(!m.can_consume_delta(DOM, node(0), 10.0, 10.0));
    }

    #[test]
    fn scroll_sign_flips_with_the_preference() {
        let mut m = ScrollManager::new();
        assert_eq!(m.scroll_sign(), -1.0);
        m.set_natural_scroll(true);
        assert!(m.is_natural_scroll());
        assert_eq!(m.scroll_sign(), 1.0);
        m.set_natural_scroll(false);
        assert_eq!(m.scroll_sign(), -1.0);
        // Idempotent: setting the same value twice must not toggle.
        m.set_natural_scroll(false);
        assert_eq!(m.scroll_sign(), -1.0);
    }

    // ======================================= set_scroll_position (+unclamped)
    // (numeric: zero / min_max / negative / overflow / nan)

    #[test]
    fn set_scroll_position_clamps_extremes_into_bounds() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(f32::MAX, f32::MAX), at(1));
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 400.0)));

        m.set_scroll_position(DOM, node(0), pos(f32::MIN, f32::MIN), at(2));
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 0.0)));

        m.set_scroll_position(DOM, node(0), pos(f32::INFINITY, f32::INFINITY), at(3));
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 400.0)));

        m.set_scroll_position(DOM, node(0), pos(f32::NAN, f32::NAN), at(4));
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(
            !off.x.is_nan() && !off.y.is_nan(),
            "clamped path must kill NaN"
        );
        assert_eq!(off, LogicalPosition::zero());
    }

    #[test]
    fn set_scroll_position_cancels_a_running_animation() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.scroll_to(
            DOM,
            node(0),
            pos(0.0, 300.0),
            tick_dur(100),
            EasingFunction::Linear,
            at(0),
        );
        assert!(m.has_active_animations());
        m.set_scroll_position(DOM, node(0), pos(0.0, 10.0), at(1));
        assert!(
            !m.has_active_animations(),
            "an explicit set must win over easing"
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 10.0)));
    }

    #[test]
    fn set_scroll_position_on_an_unknown_node_creates_a_pinned_zero_state() {
        // The entry API inserts a zero-sized state, so the offset can only be 0 —
        // and the map grows by exactly one (no unbounded growth per call).
        let mut m = ScrollManager::new();
        m.set_scroll_position(DOM, node(42), pos(500.0, 500.0), at(1));
        assert_eq!(
            m.get_current_offset(DOM, node(42)),
            Some(LogicalPosition::zero())
        );
        assert_eq!(m.debug_counts(), (1, 0));
        m.set_scroll_position(DOM, node(42), pos(600.0, 600.0), at(2));
        assert_eq!(m.debug_counts(), (1, 0), "repeat set must not grow the map");
    }

    #[test]
    fn set_scroll_position_unclamped_keeps_overscroll_values_verbatim() {
        // The physics timer relies on being able to push the offset OUTSIDE
        // [0, max] for rubber-banding — clamping here would kill the bounce.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position_unclamped(DOM, node(0), pos(-50.0, -80.0), at(1));
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(-50.0, -80.0)));
        m.set_scroll_position_unclamped(DOM, node(0), pos(0.0, 9999.0), at(2));
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 9999.0)));
    }

    #[test]
    fn set_scroll_position_unclamped_stores_non_finite_values_unfiltered() {
        // Documents a real hazard: the unclamped path performs NO sanitization,
        // so a NaN delta from a driver would be stored verbatim.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position_unclamped(DOM, node(0), pos(f32::NAN, f32::NAN), at(1));
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(
            off.x.is_nan() && off.y.is_nan(),
            "unclamped stores NaN as-is"
        );
        // But a later re-registration re-clamps it back to a finite value.
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 500.0),
            at(2),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(
            !off.x.is_nan() && !off.y.is_nan(),
            "re-clamp must sanitize NaN"
        );
    }

    // ================================================== scroll_to / scroll_by
    // (numeric + animation lifecycle)

    #[test]
    fn scroll_to_zero_duration_is_immediate_for_both_clock_kinds() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.scroll_to(
            DOM,
            node(0),
            pos(0.0, 100.0),
            tick_dur(0),
            EasingFunction::Linear,
            at(1),
        );
        assert!(
            !m.has_active_animations(),
            "zero Tick duration must not animate"
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 100.0)));

        m.scroll_to(
            DOM,
            node(0),
            pos(0.0, 200.0),
            sys_dur(0, 0),
            EasingFunction::EaseOut,
            at(2),
        );
        assert!(
            !m.has_active_animations(),
            "zero System duration must not animate"
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 200.0)));
    }

    #[test]
    fn scroll_to_clamps_the_animation_target_not_just_the_final_offset() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.scroll_to(
            DOM,
            node(0),
            pos(0.0, 1e9),
            tick_dur(100),
            EasingFunction::Linear,
            at(0),
        );
        let anim_target = m
            .get_scroll_state(DOM, node(0))
            .and_then(|s| s.animation.as_ref())
            .map(|a| a.target_offset)
            .unwrap();
        assert_eq!(anim_target, pos(0.0, 400.0), "target must be pre-clamped");
        // Drive it to completion: the offset lands exactly on the clamped target.
        let r = m.tick(at(100));
        assert!(r.needs_repaint);
        assert_eq!(r.updated_nodes, vec![(DOM, node(0))]);
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 400.0)));
        assert!(!m.has_active_animations(), "animation must clear at t >= 1");
    }

    #[test]
    fn scroll_to_nan_target_animates_to_the_origin_never_to_nan() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 200.0), at(0));
        m.scroll_to(
            DOM,
            node(0),
            pos(f32::NAN, f32::NAN),
            tick_dur(10),
            EasingFunction::Linear,
            at(0),
        );
        m.tick(at(10));
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(
            !off.x.is_nan() && !off.y.is_nan(),
            "NaN target must be clamped away"
        );
        assert_eq!(off, LogicalPosition::zero());
    }

    #[test]
    fn scroll_by_accumulates_from_the_current_offset_and_saturates() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.scroll_by(
            DOM,
            node(0),
            pos(0.0, 100.0),
            tick_dur(0),
            EasingFunction::Linear,
            at(1),
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 100.0)));
        m.scroll_by(
            DOM,
            node(0),
            pos(0.0, 100.0),
            tick_dur(0),
            EasingFunction::Linear,
            at(2),
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 200.0)));
        // A delta big enough to overflow f32 arithmetic: saturates at max travel.
        m.scroll_by(
            DOM,
            node(0),
            pos(f32::MAX, f32::MAX),
            tick_dur(0),
            EasingFunction::Linear,
            at(3),
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 400.0)));
        // ...and back down past the origin.
        m.scroll_by(
            DOM,
            node(0),
            pos(f32::MIN, f32::MIN),
            tick_dur(0),
            EasingFunction::Linear,
            at(4),
        );
        assert_eq!(
            m.get_current_offset(DOM, node(0)),
            Some(LogicalPosition::zero())
        );
    }

    #[test]
    fn scroll_by_on_an_unknown_node_defaults_to_origin_and_stays_pinned() {
        let mut m = ScrollManager::new();
        m.scroll_by(
            DOM,
            node(7),
            pos(1e9, 1e9),
            tick_dur(0),
            EasingFunction::Linear,
            at(1),
        );
        // No bounds registered => max travel 0 => still at the origin, no panic.
        assert_eq!(
            m.get_current_offset(DOM, node(7)),
            Some(LogicalPosition::zero())
        );
    }

    #[test]
    fn scroll_by_nan_delta_does_not_poison_the_offset() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 100.0), at(0));
        m.scroll_by(
            DOM,
            node(0),
            pos(f32::NAN, f32::NAN),
            tick_dur(0),
            EasingFunction::Linear,
            at(1),
        );
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(!off.x.is_nan() && !off.y.is_nan());
        assert_eq!(off, LogicalPosition::zero(), "NaN target clamps to origin");
    }

    // =============================================================== tick()
    // (other: no_panic_smoke + animation invariants)

    #[test]
    fn tick_on_an_empty_manager_reports_no_work() {
        let mut m = ScrollManager::new();
        let r = m.tick(at(1));
        assert!(!r.needs_repaint);
        assert!(r.updated_nodes.is_empty());
    }

    #[test]
    fn tick_interpolates_linearly_and_completes_exactly_once() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.scroll_to(
            DOM,
            node(0),
            pos(0.0, 400.0),
            tick_dur(100),
            EasingFunction::Linear,
            at(0),
        );

        let r = m.tick(at(50));
        assert!(r.needs_repaint);
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 200.0)));
        assert!(m.has_active_animations(), "still mid-flight at t = 0.5");

        let r = m.tick(at(100));
        assert!(r.needs_repaint);
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 400.0)));
        assert!(!m.has_active_animations());

        // Ticking past the end must be a no-op, not a re-run.
        let r = m.tick(at(500));
        assert!(!r.needs_repaint);
        assert!(r.updated_nodes.is_empty());
    }

    #[test]
    fn tick_before_the_animation_start_time_saturates_to_zero_progress() {
        // `now` earlier than `start_time` => duration_since saturates to 0 =>
        // t = 0 => offset stays at start. No negative-progress overshoot.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 50.0), at(0));
        m.scroll_to(
            DOM,
            node(0),
            pos(0.0, 400.0),
            tick_dur(100),
            EasingFunction::Linear,
            at(100),
        );
        m.tick(at(0)); // clock went backwards
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 50.0)));
        assert!(m.has_active_animations(), "no progress => still animating");
    }

    #[test]
    fn tick_with_a_zero_duration_animation_completes_instead_of_producing_nan() {
        // 0/0 = NaN, but `NaN.min(1.0)` == 1.0 in Rust, so the animation snaps to
        // its target and is cleared — the offset never becomes NaN. (scroll_to
        // short-circuits zero durations; this covers a hand-built animation, e.g.
        // one whose duration was computed to zero.)
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.states.get_mut(&(DOM, node(0))).unwrap().animation = Some(ScrollAnimation {
            start_time: at(0),
            duration: tick_dur(0),
            start_offset: pos(0.0, 0.0),
            target_offset: pos(0.0, 300.0),
            easing: EasingFunction::Linear,
        });
        let r = m.tick(at(0));
        assert!(r.needs_repaint);
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(!off.y.is_nan(), "0/0 must not leak NaN into the offset");
        assert_eq!(off, pos(0.0, 300.0));
        assert!(!m.has_active_animations());
    }

    #[test]
    fn tick_with_a_mismatched_clock_kind_stalls_at_zero_instead_of_panicking() {
        // Tick-clock animation ticked by a System INSTANT. A System instant and a
        // Tick instant have no common origin, so `duration_since` has no
        // meaningful span to report and saturates to zero => t = 0 forever. The
        // animation never advances and never completes — but it does not panic or
        // corrupt the offset.
        //
        // Note this is specifically an INSTANT mismatch. A mismatch between the
        // elapsed DURATION's unit and the animation duration's unit is a
        // different thing entirely and does convert: `Duration::div` puts both on
        // a canonical nanosecond scale.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 25.0), at(0));
        m.scroll_to(
            DOM,
            node(0),
            pos(0.0, 400.0),
            tick_dur(10),
            EasingFunction::Linear,
            at(0),
        );
        let r = m.tick(Instant::now()); // System clock vs Tick animation
        assert!(r.needs_repaint);
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 25.0)));
        assert!(
            m.has_active_animations(),
            "mismatched clocks stall the animation (t stays 0) — it never completes"
        );
    }

    #[test]
    fn tick_advances_every_animating_node_in_one_pass() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.register_or_update_scroll_node(
            DOM,
            node(1),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 300.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        m.scroll_to(
            DOM,
            node(0),
            pos(0.0, 400.0),
            tick_dur(10),
            EasingFunction::Linear,
            at(0),
        );
        m.scroll_to(
            DOM,
            node(1),
            pos(0.0, 200.0),
            tick_dur(10),
            EasingFunction::Linear,
            at(0),
        );
        let r = m.tick(at(10));
        assert_eq!(r.updated_nodes.len(), 2);
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 400.0)));
        assert_eq!(m.get_current_offset(DOM, node(1)), Some(pos(0.0, 200.0)));
    }

    // ============================================== register_or_update_scroll_node
    // (numeric: nan_inf / zero / min_max + no unbounded growth)

    #[test]
    fn register_twice_updates_in_place_and_keeps_the_offset() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 300.0), at(1));
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 500.0),
            at(2),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        assert_eq!(
            m.debug_counts(),
            (1, 0),
            "re-register must not grow the map"
        );
        assert_eq!(
            m.get_current_offset(DOM, node(0)),
            Some(pos(0.0, 300.0)),
            "an existing node keeps its scroll offset across relayout"
        );
    }

    #[test]
    fn re_registering_with_shrunken_content_re_clamps_the_offset() {
        // The classic resize bug: content shrinks under a scrolled-to-bottom node.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 400.0), at(1));
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 150.0), // content shrank: max_y is now 50
            at(2),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 50.0)));
    }

    /// A box whose content FITS again (`register_scroll_nodes` refreshes it
    /// with no bars) goes back to its start.
    #[test]
    fn re_registering_content_that_fits_moves_the_view_home() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 300.0), at(1));
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 80.0),
            at(2),
            ScrollbarPresence::None,
            ScrollbarPresence::None,
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 0.0)));
        m.calculate_scrollbar_states();
        assert_eq!(m.debug_counts().1, 0, "and it has no bar left");

        // Refreshing it again with nothing changed moves nothing.
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 80.0),
            at(3),
            ScrollbarPresence::None,
            ScrollbarPresence::None,
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 0.0)));
    }

    #[test]
    fn remove_scroll_node_forgets_the_offset_and_the_bars_and_lets_go_of_the_thumb() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 50.0), at(1));
        m.calculate_scrollbar_states();
        m.begin_thumb_drag(DOM, node(0), ScrollbarOrientation::Vertical, at(2));

        m.remove_scroll_node(DOM, node(0));
        assert!(m.get_current_offset(DOM, node(0)).is_none());
        assert!(m
            .get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Vertical)
            .is_none());
        assert!(m.hit_test_scrollbars(pos(90.0, 50.0)).is_none());
        assert!(m.thumb_drag().is_none(), "no bar left to hold");

        // An unknown node (or the same one twice) is a no-op.
        m.remove_scroll_node(DOM, node(0));
        m.remove_scroll_node(DOM1, node(7));
        assert_eq!(m.debug_counts(), (0, 0));
    }

    #[test]
    fn register_with_non_finite_geometry_does_not_panic_or_leak_nan() {
        let mut m = ScrollManager::new();
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(f32::NAN, f32::NAN, f32::NAN, f32::NAN),
            size(f32::NAN, f32::NAN),
            at(0),
            ScrollbarPresence::Classic { thickness: 16.0 },
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(
            !off.x.is_nan() && !off.y.is_nan(),
            "NaN geometry must clamp to 0"
        );
        assert_eq!(off, LogicalPosition::zero());
        assert!(
            !m.is_node_scrollable(DOM, node(0)),
            "NaN overflow check is false"
        );

        m.register_or_update_scroll_node(
            DOM,
            node(1),
            rect(0.0, 0.0, f32::INFINITY, f32::INFINITY),
            size(f32::INFINITY, f32::INFINITY),
            at(0),
            ScrollbarPresence::Classic { thickness: 16.0 },
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        let off = m.get_current_offset(DOM, node(1)).unwrap();
        assert!(!off.x.is_nan() && !off.y.is_nan());
        assert_eq!(m.debug_counts(), (2, 0));
    }

    #[test]
    fn register_with_zero_sized_geometry_yields_a_non_scrollable_pinned_node() {
        let mut m = ScrollManager::new();
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            LogicalRect::zero(),
            LogicalSize::zero(),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::None,
        );
        assert!(!m.is_node_scrollable(DOM, node(0)));
        assert!(m.a11y_scroll_info(DOM, node(0)).is_none());
        let info = m.get_scroll_node_info(DOM, node(0)).unwrap();
        assert_eq!(info.max_scroll_x, 0.0);
        assert_eq!(info.max_scroll_y, 0.0);
    }

    // ===================================================== is_node_scrollable
    // (predicate: basic_true_false / edge_inputs)

    #[test]
    fn is_node_scrollable_is_strict_overflow_not_equality() {
        let mut m = ScrollManager::new();
        // Content exactly equal to the container: NOT scrollable (strict `>`).
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 100.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::None,
        );
        assert!(!m.is_node_scrollable(DOM, node(0)));
        // One extra pixel of height => scrollable.
        m.register_or_update_scroll_node(
            DOM,
            node(1),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 100.1),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        assert!(m.is_node_scrollable(DOM, node(1)));
        // Unknown node / unknown DOM => false, never a panic.
        assert!(!m.is_node_scrollable(DOM, node(999)));
        assert!(!m.is_node_scrollable(DOM1, node(1)));
    }

    #[test]
    fn is_node_scrollable_uses_the_virtual_size_when_present() {
        let mut m = ScrollManager::new();
        // Rendered content is tiny (only the visible slice), virtual content is huge.
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 50.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        assert!(!m.is_node_scrollable(DOM, node(0)));
        m.update_virtual_scroll_bounds(DOM, node(0), size(100.0, 100_000.0), None);
        assert!(
            m.is_node_scrollable(DOM, node(0)),
            "a VirtualView with a large virtual size must be scrollable"
        );
    }

    // ======================================================= can_consume_delta
    // (predicate: boundary / nan)

    #[test]
    fn can_consume_delta_respects_the_half_pixel_deadzone() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0)); // max_y = 400
        m.set_scroll_position(DOM, node(0), pos(0.0, 200.0), at(1));
        // |eff| <= EPS (0.5) is "not moved" on that axis.
        assert!(!m.can_consume_delta(DOM, node(0), 0.0, 0.0));
        assert!(
            !m.can_consume_delta(DOM, node(0), 0.5, 0.5),
            "exactly EPS is a no-move"
        );
        assert!(!m.can_consume_delta(DOM, node(0), -0.5, -0.5));
        assert!(m.can_consume_delta(DOM, node(0), 0.0, 0.51));
        assert!(m.can_consume_delta(DOM, node(0), 0.0, -0.51));
        // X has no travel at all (content width == container width).
        assert!(!m.can_consume_delta(DOM, node(0), 100.0, 0.0));
    }

    #[test]
    fn can_consume_delta_is_false_at_the_pinned_edges() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        // Pinned at the top: cannot go further up, can go down.
        m.set_scroll_position(DOM, node(0), pos(0.0, 0.0), at(1));
        assert!(!m.can_consume_delta(DOM, node(0), 0.0, -10.0));
        assert!(m.can_consume_delta(DOM, node(0), 0.0, 10.0));
        // Pinned at the bottom: the mirror image.
        m.set_scroll_position(DOM, node(0), pos(0.0, 400.0), at(2));
        assert!(!m.can_consume_delta(DOM, node(0), 0.0, 10.0));
        assert!(m.can_consume_delta(DOM, node(0), 0.0, -10.0));
    }

    #[test]
    fn can_consume_delta_rejects_nan_and_accepts_infinite_deltas() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 200.0), at(1));
        assert!(
            !m.can_consume_delta(DOM, node(0), f32::NAN, f32::NAN),
            "a NaN delta consumes nothing (every comparison is false)"
        );
        assert!(m.can_consume_delta(DOM, node(0), 0.0, f32::INFINITY));
        assert!(m.can_consume_delta(DOM, node(0), 0.0, f32::NEG_INFINITY));
        assert!(m.can_consume_delta(DOM, node(0), 0.0, f32::MAX));
        assert!(
            !m.can_consume_delta(DOM, node(999), 0.0, f32::MAX),
            "unknown node"
        );
    }

    // ======================================== map_wheel_onto_the_only_scrollable_axis

    #[test]
    fn a_vertical_wheel_scrolls_a_strip_that_can_only_move_horizontally() {
        // A page rail / tab bar / filmstrip. A mouse wheel has no horizontal
        // axis, so without this the strip cannot be scrolled by wheel at all.
        let m = mgr(size(100.0, 40.0), size(900.0, 40.0));
        assert_eq!(
            m.map_wheel_onto_the_only_scrollable_axis(DOM, node(0), 0.0, 30.0),
            (30.0, 0.0),
        );
    }

    #[test]
    fn a_box_that_scrolls_both_ways_keeps_the_axes_the_device_reported() {
        // Transposing here would make a vertical gesture pan sideways on any
        // ordinary two-way scroller — far worse than the dead strip it fixes.
        let m = mgr(size(100.0, 100.0), size(900.0, 900.0));
        assert_eq!(
            m.map_wheel_onto_the_only_scrollable_axis(DOM, node(0), 0.0, 30.0),
            (0.0, 30.0),
        );
    }

    #[test]
    fn a_real_horizontal_delta_is_never_rewritten() {
        // A trackpad swipe that already carries x must pass through untouched,
        // or a diagonal gesture would lose its vertical component.
        let m = mgr(size(100.0, 40.0), size(900.0, 40.0));
        assert_eq!(
            m.map_wheel_onto_the_only_scrollable_axis(DOM, node(0), -12.0, 30.0),
            (-12.0, 30.0),
        );
    }

    #[test]
    fn a_strip_with_nothing_to_scroll_is_left_alone() {
        // No travel on either axis: rewriting would hand the physics a delta
        // for an axis that cannot move, which reads as an overscroll bounce.
        let m = mgr(size(100.0, 40.0), size(100.0, 40.0));
        assert_eq!(
            m.map_wheel_onto_the_only_scrollable_axis(DOM, node(0), 0.0, 30.0),
            (0.0, 30.0),
        );
    }

    // ==================================================== select_scroll_target
    // (numeric: nan_inf / zero + fallback invariants)

    #[test]
    fn select_scroll_target_on_no_candidates_is_none() {
        let m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        assert!(m
            .select_scroll_target(core::iter::empty(), 0.0, 10.0)
            .is_none());
        // Candidates that are not scrollable are skipped entirely (no fallback).
        assert!(m
            .select_scroll_target([(DOM, node(50)), (DOM1, node(0))].into_iter(), 0.0, 10.0)
            .is_none());
    }

    #[test]
    fn select_scroll_target_with_zero_or_nan_delta_falls_back_to_the_innermost() {
        // Nothing "can consume" a zero/NaN delta, so the gesture still anchors on
        // the innermost scrollable node rather than being dropped.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.register_or_update_scroll_node(
            DOM,
            node(9),
            rect(0.0, 0.0, 50.0, 50.0),
            size(50.0, 200.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        let inner_first = [(DOM, node(9)), (DOM, node(0))];
        assert_eq!(
            m.select_scroll_target(inner_first.into_iter(), 0.0, 0.0),
            Some((DOM, node(9)))
        );
        assert_eq!(
            m.select_scroll_target(inner_first.into_iter(), f32::NAN, f32::NAN),
            Some((DOM, node(9)))
        );
        // An infinite delta IS consumable => also the innermost (it has room).
        assert_eq!(
            m.select_scroll_target(inner_first.into_iter(), 0.0, f32::INFINITY),
            Some((DOM, node(9)))
        );
    }

    // ======================================================= a11y_scroll_info
    // (other: no_panic_smoke)

    #[test]
    fn a11y_scroll_info_reports_travel_only_for_scrollable_nodes() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 120.0), at(1));
        let (off, max_x, max_y) = m.a11y_scroll_info(DOM, node(0)).unwrap();
        assert_eq!(off, pos(0.0, 120.0));
        assert_eq!(max_x, 0.0);
        assert_eq!(max_y, 400.0);

        // Non-scrollable node => None (screen readers must not offer scroll actions).
        m.register_or_update_scroll_node(
            DOM,
            node(1),
            rect(0.0, 0.0, 100.0, 100.0),
            size(10.0, 10.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::None,
        );
        assert!(m.a11y_scroll_info(DOM, node(1)).is_none());
        assert!(m.a11y_scroll_info(DOM, node(404)).is_none());
        assert!(m.a11y_scroll_info(DOM1, node(0)).is_none());
    }

    #[test]
    fn a11y_scroll_info_uses_the_virtual_size() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 100.0));
        assert!(m.a11y_scroll_info(DOM, node(0)).is_none());
        m.update_virtual_scroll_bounds(DOM, node(0), size(100.0, 1000.0), None);
        let (_, max_x, max_y) = m.a11y_scroll_info(DOM, node(0)).unwrap();
        assert_eq!(max_x, 0.0);
        assert_eq!(max_y, 900.0);
    }

    // ================================================== get_scroll_node_info
    // (other: no_panic_smoke — max_scroll is never negative)

    #[test]
    fn get_scroll_node_info_max_scroll_is_never_negative() {
        let m = mgr(size(500.0, 500.0), size(10.0, 10.0));
        let info = m.get_scroll_node_info(DOM, node(0)).unwrap();
        assert_eq!(
            info.max_scroll_x, 0.0,
            "underflow must clamp to 0, not go negative"
        );
        assert_eq!(info.max_scroll_y, 0.0);
        assert_eq!(info.current_offset, LogicalPosition::zero());
        assert!(m.get_scroll_node_info(DOM, node(1)).is_none());
    }

    #[test]
    fn get_scroll_node_info_prefers_the_virtual_size_for_max_travel() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 200.0));
        assert_eq!(
            m.get_scroll_node_info(DOM, node(0)).unwrap().max_scroll_y,
            100.0
        );
        m.update_virtual_scroll_bounds(DOM, node(0), size(600.0, 5000.0), Some(pos(1.0, 2.0)));
        let info = m.get_scroll_node_info(DOM, node(0)).unwrap();
        assert_eq!(info.max_scroll_x, 500.0);
        assert_eq!(info.max_scroll_y, 4900.0);
        // content_rect is still the *rendered* rect — the virtual size only moves
        // the bounds, it does not rewrite the layout geometry.
        assert_eq!(info.content_rect.size, size(100.0, 200.0));
    }

    // ============================================ update_virtual_scroll_bounds
    // (numeric: nan_inf / zero + implicit state creation)

    #[test]
    fn update_virtual_scroll_bounds_creates_a_state_for_an_unknown_node() {
        let mut m = ScrollManager::new();
        m.update_virtual_scroll_bounds(DOM, node(3), size(100.0, 9000.0), Some(pos(0.0, 4.0)));
        assert_eq!(m.debug_counts(), (1, 0));
        let s = m.get_scroll_state(DOM, node(3)).unwrap();
        assert_eq!(s.virtual_scroll_size, Some(size(100.0, 9000.0)));
        assert_eq!(s.virtual_scroll_offset, Some(pos(0.0, 4.0)));
        assert_eq!(s.current_offset, LogicalPosition::zero());
        // Container is still zero-sized, so all 9000px are reachable.
        assert!(m.is_node_scrollable(DOM, node(3)));
    }

    #[test]
    fn update_virtual_scroll_bounds_re_clamps_a_shrinking_virtual_size() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 100.0));
        m.update_virtual_scroll_bounds(DOM, node(0), size(100.0, 5000.0), None);
        m.set_scroll_position(DOM, node(0), pos(0.0, 4900.0), at(1));
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 4900.0)));
        // The VirtualView shrinks (rows removed): the offset must follow it down.
        m.update_virtual_scroll_bounds(DOM, node(0), size(100.0, 300.0), None);
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 200.0)));
    }

    #[test]
    fn update_virtual_scroll_bounds_with_non_finite_size_does_not_panic() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 400.0), at(1));
        m.update_virtual_scroll_bounds(DOM, node(0), size(f32::NAN, f32::NAN), None);
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(!off.x.is_nan() && !off.y.is_nan());
        assert_eq!(
            off,
            LogicalPosition::zero(),
            "NaN virtual size => zero travel"
        );
        assert!(!m.is_node_scrollable(DOM, node(0)));

        m.update_virtual_scroll_bounds(DOM, node(0), size(0.0, f32::INFINITY), None);
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(
            !off.y.is_nan(),
            "infinite virtual height must not produce NaN"
        );
    }

    // ====================================================== update_node_bounds
    // (numeric: zero / negative / overflow / nan)

    #[test]
    fn update_node_bounds_creates_the_state_and_re_clamps_a_shrinking_content() {
        let mut m = ScrollManager::new();
        // Unknown node: the entry API materializes it at the scroll origin.
        m.update_node_bounds(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            rect(0.0, 0.0, 100.0, 500.0),
            at(0),
        );
        assert_eq!(m.debug_counts(), (1, 0));
        assert_eq!(
            m.get_current_offset(DOM, node(0)),
            Some(LogicalPosition::zero())
        );

        m.set_scroll_position(DOM, node(0), pos(0.0, 400.0), at(1));

        // Content shrinks under a bottomed-out scroll: the offset must follow.
        m.update_node_bounds(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            rect(0.0, 0.0, 100.0, 150.0),
            at(2),
        );
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 50.0)));
    }

    #[test]
    fn update_node_bounds_ignores_the_content_rect_origin() {
        // clamp() only reads `size`, so a content rect translated far away must
        // not shift the reachable travel.
        let mut m = ScrollManager::new();
        m.update_node_bounds(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            rect(999.0, 999.0, 100.0, 500.0),
            at(0),
        );
        m.set_scroll_position(DOM, node(0), pos(1e9, 1e9), at(1));
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 400.0)));
    }

    #[test]
    fn update_node_bounds_with_non_finite_rects_does_not_leak_nan() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 400.0), at(1));
        m.update_node_bounds(
            DOM,
            node(0),
            rect(f32::NAN, f32::NAN, f32::NAN, f32::NAN),
            rect(f32::NAN, f32::NAN, f32::NAN, f32::NAN),
            at(2),
        );
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(
            !off.x.is_nan() && !off.y.is_nan(),
            "NaN bounds must clamp to 0"
        );
        assert_eq!(off, LogicalPosition::zero());

        // Infinite content: the offset stays finite (clamped to the old value).
        m.update_node_bounds(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            rect(0.0, 0.0, f32::INFINITY, f32::INFINITY),
            at(3),
        );
        let off = m.get_current_offset(DOM, node(0)).unwrap();
        assert!(off.x.is_finite() && off.y.is_finite());
    }

    // ============================================ get_scroll_states_for_dom /
    //                                              build_scroll_offset_map
    // (other: no_panic_smoke + DOM isolation)

    #[test]
    fn get_scroll_states_for_dom_filters_by_dom_and_reports_the_live_offset() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 42.0), at(1));
        m.register_or_update_scroll_node(
            DOM1,
            node(0),
            rect(0.0, 0.0, 10.0, 10.0),
            size(10.0, 100.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );

        let states = m.get_scroll_states_for_dom(DOM);
        assert_eq!(states.len(), 1, "other DOMs must not leak in");
        let sp = states.get(&node(0)).unwrap();
        assert_eq!(sp.parent_rect, rect(0.0, 0.0, 100.0, 100.0));
        assert_eq!(sp.children_rect.origin, pos(0.0, 42.0));
        assert_eq!(sp.children_rect.size, size(100.0, 500.0));

        // A DOM with no registered nodes returns an empty map, not a panic.
        assert!(m.get_scroll_states_for_dom(DomId { inner: 99 }).is_empty());
    }

    #[test]
    fn get_scroll_states_for_dom_uses_the_virtual_size_as_children_rect() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 120.0));
        m.update_virtual_scroll_bounds(DOM, node(0), size(100.0, 8000.0), None);
        let states = m.get_scroll_states_for_dom(DOM);
        assert_eq!(
            states.get(&node(0)).unwrap().children_rect.size,
            size(100.0, 8000.0)
        );
    }

    /// CONVENTION PIN, end to end: `children_rect.origin` is the raw scroll
    /// offset in a space of its own, and `parent_rect.origin` is an absolute
    /// window coordinate. Every fixture above registers its container at
    /// (0, 0), where the two candidate conventions are indistinguishable —
    /// this one puts the container where the AzWriter document view actually
    /// sits (below the ribbon, indented from the left) and drives the reported
    /// offset through the SAME geometry function the scrollbar painter and the
    /// GPU-only scroll path use.
    ///
    /// The consumers used to compute `children_rect.origin - parent_rect.origin`.
    /// For the vertical leg below that made an UNSCROLLED container report
    /// -120, which `compute_thumb_geometry` then took by absolute value (an
    /// `.abs()` since removed — see
    /// `a_negative_overscroll_offset_pins_the_thumb_to_the_start_of_the_track`)
    /// — +120 is 15% of the 800px scroll range, so the thumb opened 38.4px
    /// down its own track instead of at the top.
    #[test]
    fn scroll_states_of_a_container_below_the_window_origin_drive_the_thumb_from_zero() {
        use crate::solver3::scrollbar::{
            compute_scrollbar_geometry_with_button_size, ScrollbarGeometry,
        };

        const THICKNESS: f32 = 16.0;

        // A 300x400 viewport at absolute (250, 120) over 900x1200 of content:
        // max scroll is (600, 800) on the two axes.
        let mut m = ScrollManager::new();
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(250.0, 120.0, 300.0, 400.0),
            size(900.0, 1200.0),
            at(0),
            ScrollbarPresence::Classic { thickness: THICKNESS },
            ScrollbarPresence::Classic { thickness: THICKNESS },
        );

        // Exactly what `paint_scrollbars` does: read the state, take the offset
        // straight out of `children_rect.origin`, feed it to the shared geometry.
        fn geom(
            m: &ScrollManager,
            expected_offset: LogicalPosition,
            orientation: ScrollbarOrientation,
        ) -> ScrollbarGeometry {
            let sp = *m.get_scroll_states_for_dom(DOM).get(&node(0)).unwrap();
            assert_eq!(
                sp.parent_rect.origin,
                pos(250.0, 120.0),
                "parent_rect keeps the ABSOLUTE container position"
            );
            assert_eq!(
                sp.children_rect.origin, expected_offset,
                "children_rect.origin is the raw offset, never container-relative"
            );
            compute_scrollbar_geometry_with_button_size(
                orientation,
                sp.parent_rect,
                sp.children_rect.size,
                match orientation {
                    ScrollbarOrientation::Vertical => sp.children_rect.origin.y,
                    ScrollbarOrientation::Horizontal => sp.children_rect.origin.x,
                },
                THICKNESS,
                true,
                0.0,
            )
        }

        // --- unscrolled: the thumb sits at the very top / far left ----------
        let v = geom(&m, pos(0.0, 0.0), ScrollbarOrientation::Vertical);
        assert_eq!(
            v.thumb_offset, 0.0,
            "was 38.4 with the mixed-origin subtraction"
        );
        let h = geom(&m, pos(0.0, 0.0), ScrollbarOrientation::Horizontal);
        assert_eq!(
            h.thumb_offset, 0.0,
            "was ~78.9 with the mixed-origin subtraction"
        );

        // --- half way: half of the thumb's travel ---------------------------
        m.set_scroll_position(DOM, node(0), pos(300.0, 400.0), at(1));
        let v = geom(&m, pos(300.0, 400.0), ScrollbarOrientation::Vertical);
        let expected = (v.usable_track_length - v.thumb_length) * 0.5;
        assert!((v.thumb_offset - expected).abs() < 1e-3, "{v:?}");
        let h = geom(&m, pos(300.0, 400.0), ScrollbarOrientation::Horizontal);
        let expected = (h.usable_track_length - h.thumb_length) * 0.5;
        assert!((h.thumb_offset - expected).abs() < 1e-3, "{h:?}");

        // --- bottomed out: the thumb ends flush with the track --------------
        m.set_scroll_position(DOM, node(0), pos(9_999.0, 9_999.0), at(2));
        let v = geom(&m, pos(600.0, 800.0), ScrollbarOrientation::Vertical);
        assert!(
            (v.thumb_offset - (v.usable_track_length - v.thumb_length)).abs() < 1e-3,
            "{v:?}"
        );
        let h = geom(&m, pos(600.0, 800.0), ScrollbarOrientation::Horizontal);
        assert!(
            (h.thumb_offset - (h.usable_track_length - h.thumb_length)).abs() < 1e-3,
            "{h:?}"
        );
    }

    #[test]
    fn build_scroll_offset_map_only_emits_nodes_present_in_scroll_ids() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 25.0), at(1));
        m.register_or_update_scroll_node(
            DOM,
            node(4),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 500.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        m.register_or_update_scroll_node(
            DOM1,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 500.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );

        // Empty id map => empty offset map (and no panic).
        assert!(m.build_scroll_offset_map(DOM, &HashMap::new()).is_empty());

        let mut ids: HashMap<u64, NodeId> = HashMap::new();
        ids.insert(100, node(0)); // scroll id 100 -> DOM node 0
        ids.insert(700, node(7)); // an id for a node that has no scroll state
        let map = m.build_scroll_offset_map(DOM, &ids);
        assert_eq!(
            map.len(),
            1,
            "node 4 has no scroll_id; DOM1 is a different dom"
        );
        assert_eq!(map.get(&100), Some(&(0.0, 25.0)));
        assert!(!map.contains_key(&700));
    }

    #[test]
    fn build_scroll_offset_map_resolves_a_scroller_whose_layout_index_diverges() {
        // REGRESSION, CPU present path: "the wheel moves the thumb but the
        // content stays frozen".
        //
        // The offset map used to be built by indexing the layout-index-keyed
        // `scroll_ids` table with `node_id.index()`. That holds only for DOMs
        // whose layout tree happens to be index-identical to the DOM — which
        // is exactly what the minimal fixtures above are, and why nothing
        // caught it. A text run ahead of the scroll container makes layout
        // insert anonymous boxes, the indices diverge, the lookup misses, the
        // compositor resolves the layer offset as (0,0) and the scroll-shift
        // machinery sees no delta. The thumb keeps moving because it rides the
        // (DomId, NodeId)-keyed GPU value cache, which never had the bug.
        //
        // The tables below are shaped exactly as `LayoutWindow::compute_scroll_ids`
        // emits them for such a tree: the root scroller is DOM node 0 at layout
        // index 0, the content scroller is DOM node 2 sitting at layout index 5.
        let mut m = mgr(size(200.0, 200.0), size(200.0, 400.0));
        m.register_or_update_scroll_node(
            DOM,
            node(2),
            rect(0.0, 0.0, 200.0, 200.0),
            size(200.0, 2000.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        m.set_scroll_position(DOM, node(2), pos(0.0, 300.0), at(1));

        let mut scroll_ids: HashMap<LayoutNodeId, u64> = HashMap::new();
        scroll_ids.insert(LayoutNodeId::new(0), 100);
        scroll_ids.insert(LayoutNodeId::new(5), 500);
        let mut scroll_id_to_node_id: HashMap<u64, NodeId> = HashMap::new();
        scroll_id_to_node_id.insert(100, node(0));
        scroll_id_to_node_id.insert(500, node(2));

        // The premise, asserted rather than assumed: for this tree the DOM
        // NodeId is NOT a valid key into the layout-index table. Note the
        // deliberate cross-space cast: since `LayoutNodeId` landed, this
        // probe is the ONLY way to even ask the question — the conflation
        // this test guards against no longer type-checks in production code.
        assert!(
            !scroll_ids.contains_key(&LayoutNodeId::new(node(2).index())),
            "fixture must actually diverge, otherwise it re-tests the coinciding case"
        );

        let map = m.build_scroll_offset_map(DOM, &scroll_id_to_node_id);
        assert_eq!(
            map.get(&500),
            Some(&(0.0, 300.0)),
            "the scrolled container must reach the renderer, or its content freezes"
        );
        assert_eq!(
            map.get(&100),
            Some(&(0.0, 0.0)),
            "the unscrolled root still reports (0,0)"
        );
    }

    // ============================================== calculate_scrollbar_states
    // (other: no_panic_smoke + no unbounded growth)

    #[test]
    fn calculate_scrollbar_states_is_idempotent_and_only_for_overflowing_axes() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.calculate_scrollbar_states();
        assert_eq!(m.debug_counts(), (1, 1), "only the vertical axis overflows");
        assert!(m
            .get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Vertical)
            .is_some());
        assert!(m
            .get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Horizontal)
            .is_none());

        // Re-running each frame must clear first — otherwise the map grows forever.
        for _ in 0..10 {
            m.calculate_scrollbar_states();
        }
        assert_eq!(
            m.debug_counts(),
            (1, 1),
            "per-frame recompute must not accumulate"
        );
        assert_eq!(m.iter_scrollbar_states().count(), 1);
    }

    #[test]
    fn calculate_scrollbar_states_drops_bars_once_the_content_fits() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.calculate_scrollbar_states();
        assert_eq!(m.debug_counts().1, 1);
        // Relayout: content now fits => the scrollbar must disappear.
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 50.0),
            at(1),
            ScrollbarPresence::None,
            ScrollbarPresence::None,
        );
        m.calculate_scrollbar_states();
        assert_eq!(m.debug_counts().1, 0);
        assert!(m.hit_test_scrollbars(pos(90.0, 50.0)).is_none());
    }

    #[test]
    fn calculate_scrollbar_states_produces_finite_geometry_for_both_axes() {
        let mut m = ScrollManager::new();
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(1000.0, 1000.0),
            at(0),
            ScrollbarPresence::Classic { thickness: 16.0 },
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        m.calculate_scrollbar_states();
        assert_eq!(m.debug_counts(), (1, 2), "both axes overflow");
        for (_, sb) in m.iter_scrollbar_states() {
            assert!(sb.visible);
            assert!(sb.base_size.is_finite() && sb.base_size > 0.0);
            assert!(sb.scale.x.is_finite() && sb.scale.y.is_finite());
            assert!(sb.thumb_length.is_finite());
            assert!(sb.thumb_offset.is_finite());
            assert!(sb.usable_track_length.is_finite());
            assert!(sb.track_rect.size.width.is_finite());
            assert!(sb.track_rect.size.height.is_finite());
        }
    }

    /// `scrollbar-width: none` scrolls WITHOUT a bar. What registration hands
    /// the manager for such a box - the TextInput's value `<p>`, 200x14 over
    /// 400px of text - reserves nothing and draws nothing, and the manager
    /// must not invent a bar of its own: every shell hit-tests the bars before
    /// the content, so an invented one takes every press on the text.
    #[test]
    fn a_box_whose_style_draws_no_bar_has_no_bar_to_press() {
        let mut m = ScrollManager::new();
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 200.0, 14.0),
            size(400.0, 14.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::None,
        );
        m.calculate_scrollbar_states();
        assert!(
            m.get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Horizontal)
                .is_none(),
            "a box whose style draws no bar has no horizontal bar state"
        );
        let press = m.hit_test_scrollbars(pos(100.0, 7.0));
        assert!(
            press.is_none(),
            "a press on the text of a bar-less box is the text's, got {press:?}"
        );
    }

    /// An `overflow-y: hidden` axis never has a bar, however far its content
    /// reaches: CSS gives bars to `scroll` and `auto` only, and layout never
    /// asks for one on the hidden axis. The size comparison alone put a
    /// vertical bar down the right edge of every such box whose content was
    /// taller than it.
    #[test]
    fn a_hidden_axis_gets_no_bar_even_when_its_content_overflows() {
        let mut m = ScrollManager::new();
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 200.0, 100.0),
            size(400.0, 120.0),
            at(0),
            ScrollbarPresence::Classic { thickness: 16.0 },
            ScrollbarPresence::None,
        );
        m.calculate_scrollbar_states();
        assert!(
            m.get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Vertical)
                .is_none(),
            "the hidden vertical axis has no bar"
        );
        let press = m.hit_test_scrollbars(pos(195.0, 40.0));
        assert!(
            press.is_none(),
            "a press where a vertical bar would run is the content's, got {press:?}"
        );
        assert!(
            m.get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Horizontal)
                .is_some(),
            "the auto axis keeps the bar it asked for"
        );
    }

    /// The bar is exactly the one layout described - its thickness, and arrow
    /// buttons only for a classic one - with no width of the manager's own.
    /// (This used to pin the opposite: a zero thickness from layout fell back
    /// to a 16px bar, and the only production case that reached the fallback
    /// was `scrollbar-width: none`, which draws no bar at all.)
    #[test]
    fn calculate_scrollbar_states_builds_the_bar_layout_described() {
        let mut m = ScrollManager::new();
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 400.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Overlay { thickness: 8.0 },
        );
        m.calculate_scrollbar_states();
        let sb = m
            .get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Vertical)
            .expect("the vertical axis has an overlay bar");
        assert_eq!(sb.base_size, 8.0, "the overlay's own thickness, not 16px");
        assert_eq!(
            sb.button_size, 0.0,
            "overlay scrollbars have no arrow buttons"
        );
        assert_eq!(
            sb.track_rect,
            rect(92.0, 0.0, 8.0, 100.0),
            "an 8px track down the right edge"
        );
        assert!(
            sb.scale.x.is_finite() && sb.scale.y.is_finite(),
            "no div-by-zero"
        );

        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 400.0),
            at(1),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 12.0 },
        );
        m.calculate_scrollbar_states();
        let sb = m
            .get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Vertical)
            .expect("the vertical axis has a classic bar");
        assert_eq!(
            (sb.base_size, sb.button_size),
            (12.0, 12.0),
            "a classic bar has square arrow buttons of its own thickness"
        );
    }

    /// An `overflow: scroll` axis keeps its (classic) bar when there is
    /// nothing to scroll - `paint_scrollbars` draws it, so the press must find
    /// it; the thumb fills the track.
    #[test]
    fn a_bar_layout_asked_for_exists_with_nothing_to_scroll() {
        let mut m = ScrollManager::new();
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 50.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        m.calculate_scrollbar_states();
        let sb = m
            .get_scrollbar_state(DOM, node(0), ScrollbarOrientation::Vertical)
            .expect("the painted bar is hit-testable");
        assert_eq!(sb.thumb_size_ratio, 1.0, "nothing to scroll: a full thumb");
    }

    #[test]
    fn calculate_scrollbar_state_from_geometry_survives_nan_input() {
        let mut s = state(size(f32::NAN, f32::NAN), size(f32::NAN, f32::NAN));
        s.vertical_bar = ScrollbarPresence::Classic { thickness: 16.0 };
        let sb = ScrollManager::calculate_scrollbar_state_from_geometry(
            &s,
            ScrollbarOrientation::Vertical,
        )
        .expect("a 16px bar over NaN geometry is still a bar");
        assert!(sb.visible);
        assert_eq!(sb.base_size, 16.0);
        // `.max(0.0)` rescues every length: NaN geometry degrades to a zero-length
        // thumb on a zero-length track rather than propagating NaN.
        assert_eq!(sb.usable_track_length, 0.0);
        assert_eq!(sb.thumb_length, 0.0);
        assert_eq!(sb.thumb_offset, 0.0);
        assert_eq!(sb.thumb_position_ratio, 0.0);
        // The lengths are safe, but `scale` divides the (NaN) track height by the
        // thickness with no rescue — a NaN scale reaches the render transform.
        assert!(
            sb.scale.y.is_nan(),
            "NaN container height still leaks into ScrollbarState::scale"
        );
        // Hit-testing such a bar is still total: y < button_size wins first.
        assert_eq!(
            sb.hit_test_component(pos(0.0, 5.0)),
            ScrollbarComponent::TopButton
        );
    }

    #[test]
    fn a_bar_without_a_usable_thickness_is_no_bar() {
        // `scale` divides by the thickness; a bar nothing could be drawn with
        // is not built at all rather than given a width of the manager's own.
        let mut s = state(size(100.0, 100.0), size(100.0, 400.0));
        for t in [0.0, -4.0, f32::NAN, f32::INFINITY] {
            s.vertical_bar = ScrollbarPresence::Classic { thickness: t };
            assert!(
                ScrollManager::calculate_scrollbar_state_from_geometry(
                    &s,
                    ScrollbarOrientation::Vertical
                )
                .is_none(),
                "thickness {t}"
            );
        }
    }

    // ================================== hit_test_scrollbar / hit_test_scrollbars
    // (numeric: zero / negative / nan_inf)

    #[test]
    fn hit_test_scrollbars_finds_the_vertical_bar_and_reports_local_coords() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.calculate_scrollbar_states();
        // Track is the right-hand 16px strip: origin.x = 100 - 16 = 84.
        let hit = m
            .hit_test_scrollbars(pos(90.0, 50.0))
            .expect("inside the track");
        assert_eq!(hit.dom_id, DOM);
        assert_eq!(hit.node_id, node(0));
        assert_eq!(hit.orientation, ScrollbarOrientation::Vertical);
        assert_eq!(hit.global_position, pos(90.0, 50.0));
        assert_eq!(
            hit.local_position,
            pos(6.0, 50.0),
            "local = global - track origin"
        );

        // Just outside the track (content area) => no hit.
        assert!(m.hit_test_scrollbars(pos(10.0, 50.0)).is_none());
        // Same answer through the node-targeted entry point.
        let hit2 = m.hit_test_scrollbar(DOM, node(0), pos(90.0, 50.0)).unwrap();
        assert_eq!(hit2.local_position, hit.local_position);
        assert_eq!(hit2.component, hit.component);
        assert!(m
            .hit_test_scrollbar(DOM, node(1), pos(90.0, 50.0))
            .is_none());
    }

    #[test]
    fn hit_test_scrollbars_rejects_non_finite_and_out_of_range_positions() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.calculate_scrollbar_states();
        for p in [
            pos(f32::NAN, f32::NAN),
            pos(f32::INFINITY, f32::INFINITY),
            pos(f32::NEG_INFINITY, f32::NEG_INFINITY),
            pos(f32::MAX, f32::MAX),
            pos(f32::MIN, f32::MIN),
            pos(-1.0, -1.0),
            pos(0.0, 0.0),
        ] {
            assert!(
                m.hit_test_scrollbars(p).is_none(),
                "position {p:?} must not hit the 84..100 x 0..100 track"
            );
            assert!(m.hit_test_scrollbar(DOM, node(0), p).is_none());
        }
    }

    #[test]
    fn hit_test_scrollbars_before_calculate_returns_none() {
        // The states map is only filled by calculate_scrollbar_states(); querying
        // first must be a clean miss, not a stale hit.
        let m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        assert!(m.hit_test_scrollbars(pos(90.0, 50.0)).is_none());
        assert!(m
            .hit_test_scrollbar(DOM, node(0), pos(90.0, 50.0))
            .is_none());
    }

    #[test]
    fn hit_test_scrollbars_skips_invisible_bars() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.calculate_scrollbar_states();
        m.scrollbar_states
            .get_mut(&(DOM, node(0), ScrollbarOrientation::Vertical))
            .unwrap()
            .visible = false;
        assert!(m.hit_test_scrollbars(pos(90.0, 50.0)).is_none());
        assert!(m
            .hit_test_scrollbar(DOM, node(0), pos(90.0, 50.0))
            .is_none());
    }

    // ========================================================= input recording
    // (record_scroll_input / record_scroll_from_hit_test)

    #[test]
    fn record_scroll_input_reports_start_timer_only_on_the_first_pending_event() {
        let mut m = ScrollManager::new();
        assert!(
            m.record_scroll_input(input(0.0, 1.0, 1)),
            "queue was empty => start"
        );
        assert!(
            !m.record_scroll_input(input(0.0, 1.0, 2)),
            "timer already running"
        );
        let _ = m.get_input_queue().take_all();
        assert!(
            m.record_scroll_input(input(0.0, 1.0, 3)),
            "drained => start again"
        );
    }

    #[test]
    fn record_scroll_input_applies_the_sign_to_extreme_deltas_without_overflow() {
        let mut m = ScrollManager::new();
        m.record_scroll_input(input(f32::MAX, f32::INFINITY, 1));
        m.record_scroll_input(input(f32::NAN, f32::MIN, 2));
        let q = m.get_input_queue().take_all();
        assert_eq!(q[0].delta.x, -f32::MAX, "sign flip must not overflow");
        assert_eq!(q[0].delta.y, f32::NEG_INFINITY);
        assert!(q[1].delta.x.is_nan(), "NaN * -1 stays NaN, no panic");
        assert_eq!(q[1].delta.y, f32::MAX);
    }

    #[test]
    fn record_scroll_from_hit_test_records_the_wheel_delta_even_with_no_hover() {
        // The wheel-as-zoom widgets (e.g. the map) depend on pending_wheel_event
        // being set unconditionally — before the hit-test lookup can bail out.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        let hover = HoverManager::new(); // no hit-test recorded at all
        let out = m.record_scroll_from_hit_test_test_shim(
            3.0,
            -7.0,
            ScrollInputSource::WheelDiscrete,
            &hover,
            &InputPointId::Mouse,
            at(1),
        );
        assert!(out.is_none(), "no hover => no scroll target");
        assert_eq!(
            m.pending_wheel_event,
            Some(pos(3.0, -7.0)),
            "raw delta is recorded"
        );
        assert!(
            !m.get_input_queue().has_pending(),
            "nothing queued for physics"
        );
    }

    /// The pending wheel delta carries its gesture phases: what its source
    /// implies, until the backend sets the OS's own (macOS `phase` /
    /// `momentumPhase`, which alone know `Began`).
    #[test]
    fn the_pending_wheel_delta_carries_its_gesture_phases() {
        use azul_core::events::ScrollPhase;
        let hover = HoverManager::new();
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        for (source, phases) in [
            (ScrollInputSource::WheelDiscrete, (ScrollPhase::None, ScrollPhase::None)),
            (ScrollInputSource::TrackpadContinuous, (ScrollPhase::Changed, ScrollPhase::None)),
            (ScrollInputSource::TrackpadMomentum, (ScrollPhase::None, ScrollPhase::Changed)),
            (ScrollInputSource::TrackpadEnd, (ScrollPhase::Ended, ScrollPhase::None)),
        ] {
            let _ = m.record_scroll_from_hit_test_test_shim(
                0.0,
                -4.0,
                source,
                &hover,
                &InputPointId::Mouse,
                at(1),
            );
            assert_eq!(
                (m.pending_wheel_phase, m.pending_wheel_momentum_phase),
                phases,
                "{source:?}"
            );
        }
        m.set_pending_wheel_phases(ScrollPhase::Began, ScrollPhase::None);
        assert_eq!(m.pending_wheel_phase, ScrollPhase::Began);
        // The next delta starts from its own source again.
        let _ = m.record_scroll_from_hit_test_test_shim(
            0.0,
            -4.0,
            ScrollInputSource::WheelDiscrete,
            &hover,
            &InputPointId::Mouse,
            at(2),
        );
        assert_eq!(m.pending_wheel_phase, ScrollPhase::None);
    }

    #[test]
    fn record_scroll_from_hit_test_queues_the_raw_delta_and_signals_the_timer() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        let hover = hover_over(&[0]);
        let (dom_id, node_id, start_timer) = m
            .record_scroll_from_hit_test_test_shim(
                0.0,
                -10.0, // raw "wheel down" under the traditional sign
                ScrollInputSource::WheelDiscrete,
                &hover,
                &InputPointId::Mouse,
                at(1),
            )
            .expect("node 0 is scrollable and under the cursor");
        assert_eq!((dom_id, node_id), (DOM, node(0)));
        assert!(
            start_timer,
            "first queued input must start the physics timer"
        );
        assert_eq!(m.pending_wheel_event, Some(pos(0.0, -10.0)));

        // A second event while the queue is still pending must NOT re-start it.
        let (_, _, start_again) = m
            .record_scroll_from_hit_test_test_shim(
                0.0,
                -10.0,
                ScrollInputSource::WheelDiscrete,
                &hover,
                &InputPointId::Mouse,
                at(2),
            )
            .unwrap();
        assert!(!start_again);

        let q = m.get_input_queue().take_all();
        assert_eq!(q.len(), 2);
        // scroll_sign() is applied exactly once, in record_scroll_input.
        assert_eq!(q[0].delta.y, 10.0, "raw -10 * traditional sign (-1) = +10");
        assert_eq!(q[0].source, ScrollInputSource::WheelDiscrete);
        assert_eq!(q[0].timestamp, at(1));
    }

    #[test]
    fn a_vetoed_wheel_takes_its_queued_container_scroll_back() {
        // THE WHEEL HAS ONE CONSUMER: a `Scroll` callback that claimed the
        // gesture (the map zooms, a spinner column spins) leaves nothing for
        // the physics timer, so the page under the widget does not move too.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        let hover = hover_over(&[0]);
        m.record_scroll_from_hit_test_test_shim(
            0.0,
            -10.0,
            ScrollInputSource::WheelDiscrete,
            &hover,
            &InputPointId::Mouse,
            at(1),
        )
        .expect("node 0 is scrollable and under the cursor");
        assert!(m.get_input_queue().has_pending());

        assert!(
            m.cancel_queued_scroll_input(),
            "the veto found nothing to take back"
        );
        assert!(
            !m.get_input_queue().has_pending(),
            "a vetoed wheel still moves the container"
        );
        assert_eq!(m.pending_wheel_event, None, "the delta outlived its veto");

        // The veto applies to ONE pass: a second call has nothing to cancel,
        // so a later `preventDefault` cannot eat a scroll the user got.
        assert!(!m.cancel_queued_scroll_input());
    }

    #[test]
    fn forgetting_the_pass_leaves_the_queued_scroll_alone() {
        // End of pass with no veto: the input stays queued for the physics
        // timer, and the NEXT pass's veto can no longer reach it.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        let hover = hover_over(&[0]);
        m.record_scroll_from_hit_test_test_shim(
            0.0,
            -10.0,
            ScrollInputSource::WheelDiscrete,
            &hover,
            &InputPointId::Mouse,
            at(1),
        )
        .expect("node 0 is scrollable and under the cursor");

        m.forget_queued_scroll_input();

        assert!(
            !m.cancel_queued_scroll_input(),
            "the veto reached back a pass"
        );
        assert!(
            m.get_input_queue().has_pending(),
            "forgetting the pass threw the scroll away"
        );
    }

    #[test]
    fn record_scroll_from_hit_test_ignores_hovered_nodes_that_cannot_scroll() {
        let mut m = ScrollManager::new();
        // Registered, but the content fits => not scrollable.
        m.register_or_update_scroll_node(
            DOM,
            node(0),
            rect(0.0, 0.0, 100.0, 100.0),
            size(100.0, 100.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::None,
        );
        let hover = hover_over(&[0]);
        let out = m.record_scroll_from_hit_test_test_shim(
            0.0,
            -10.0,
            ScrollInputSource::WheelDiscrete,
            &hover,
            &InputPointId::Mouse,
            at(1),
        );
        assert!(
            out.is_none(),
            "a non-overflowing node must not swallow the wheel"
        );
        assert_eq!(m.pending_wheel_event, Some(pos(0.0, -10.0)));
        assert!(!m.get_input_queue().has_pending());
    }

    #[test]
    fn record_scroll_from_hit_test_with_non_finite_deltas_does_not_panic() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        let hover = hover_over(&[0]);
        // NaN: nothing can consume it, so the innermost scrollable is the fallback.
        let out = m.record_scroll_from_hit_test_test_shim(
            f32::NAN,
            f32::NAN,
            ScrollInputSource::TrackpadContinuous,
            &hover,
            &InputPointId::Mouse,
            at(1),
        );
        assert_eq!(out.map(|(d, n, _)| (d, n)), Some((DOM, node(0))));
        assert!(m.pending_wheel_event.unwrap().x.is_nan());
        let q = m.get_input_queue().take_all();
        assert_eq!(q.len(), 1);
        assert!(q[0].delta.x.is_nan(), "NaN is queued verbatim, no panic");

        // Infinity: consumable (there is room), still queued safely.
        let out = m.record_scroll_from_hit_test_test_shim(
            0.0,
            f32::NEG_INFINITY,
            ScrollInputSource::WheelDiscrete,
            &hover,
            &InputPointId::Mouse,
            at(2),
        );
        assert!(out.is_some());
        let q = m.get_input_queue().take_all();
        assert_eq!(q[0].delta.y, f32::INFINITY, "-inf * -1 = +inf");
    }

    #[test]
    fn record_scroll_from_hit_test_picks_the_innermost_scrollable_under_the_cursor() {
        // Both nodes are hovered; scroll_hit_test_nodes is walked in reverse key
        // order, so the higher (deeper) NodeId wins when it can consume the delta.
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.register_or_update_scroll_node(
            DOM,
            node(5),
            rect(0.0, 0.0, 50.0, 50.0),
            size(50.0, 200.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        let hover = hover_over(&[0, 5]);
        let (_, node_id, _) = m
            .record_scroll_from_hit_test_test_shim(
                0.0,
                -10.0,
                ScrollInputSource::WheelDiscrete,
                &hover,
                &InputPointId::Mouse,
                at(1),
            )
            .unwrap();
        assert_eq!(node_id, node(5), "innermost (deepest) scrollable wins");
    }

    // ============================================================ getters
    // (get_current_offset / get_last_activity_time / get_scroll_state)

    #[test]
    fn getters_agree_with_the_recorded_state() {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 500.0));
        m.set_scroll_position(DOM, node(0), pos(0.0, 33.0), at(7));
        assert_eq!(m.get_current_offset(DOM, node(0)), Some(pos(0.0, 33.0)));
        assert_eq!(m.get_last_activity_time(DOM, node(0)), Some(at(7)));
        let s = m.get_scroll_state(DOM, node(0)).unwrap();
        assert_eq!(s.current_offset, pos(0.0, 33.0));
        assert!(s.animation.is_none());
        // Unknown keys are a clean miss on every getter.
        assert!(m.get_current_offset(DOM1, node(0)).is_none());
        assert!(m.get_last_activity_time(DOM, node(1)).is_none());
        assert!(m.get_scroll_state(DOM1, node(1)).is_none());
    }

    #[test]
    fn get_input_queue_hands_out_a_shared_handle() {
        let mut m = ScrollManager::new();
        let q = m.get_input_queue();
        assert!(!q.has_pending());
        m.record_scroll_input(input(0.0, 1.0, 1));
        assert!(
            q.has_pending(),
            "the handle must observe pushes made by the manager"
        );
        assert_eq!(q.take_all().len(), 1);
        assert!(
            !m.get_input_queue().has_pending(),
            "draining the handle drains the manager's queue"
        );
    }

    // ============================================================ the gesture latch
    // A scroll gesture is latched to the box it started over: the content
    // moves under a pointer that stays put, so a nested box can slide under
    // it in the middle of a flick.

    /// Node 0 (100x100 over 1000 px) with node 5 nested in it (50x50 over
    /// 400 px), both at their tops.
    fn nested() -> ScrollManager {
        let mut m = mgr(size(100.0, 100.0), size(100.0, 1000.0));
        m.register_or_update_scroll_node(
            DOM,
            node(5),
            rect(0.0, 0.0, 50.0, 50.0),
            size(50.0, 400.0),
            at(0),
            ScrollbarPresence::None,
            ScrollbarPresence::Classic { thickness: 16.0 },
        );
        m
    }

    /// One downward input (a raw -10 px, the traditional wheel sign) with
    /// the pointer over `under`; the box it was queued for.
    fn scroll_down(
        m: &mut ScrollManager,
        source: ScrollInputSource,
        under: &[usize],
        t: u64,
    ) -> Option<NodeId> {
        let dy = if source == ScrollInputSource::TrackpadEnd {
            0.0
        } else {
            -10.0
        };
        m.record_scroll_from_hit_test_test_shim(
            0.0,
            dy,
            source,
            &hover_over(under),
            &InputPointId::Mouse,
            at(t),
        )
        .map(|(_, n, _)| n)
    }

    #[test]
    fn a_finger_gesture_stays_on_its_box_when_a_nested_box_slides_under_the_pointer() {
        let mut m = nested();
        let finger = ScrollInputSource::TrackpadContinuous;
        assert_eq!(scroll_down(&mut m, finger, &[0], 1), Some(node(0)));
        assert_eq!(
            scroll_down(&mut m, finger, &[0, 5], 2),
            Some(node(0)),
            "the gesture started over node 0 only: the box that scrolled under the pointer \
             does not take it over"
        );
    }

    #[test]
    fn the_momentum_of_a_flick_stays_on_the_box_the_fingers_moved() {
        let mut m = nested();
        scroll_down(&mut m, ScrollInputSource::TrackpadContinuous, &[0], 1);
        scroll_down(&mut m, ScrollInputSource::TrackpadEnd, &[0], 2);
        for t in 3..8 {
            assert_eq!(
                scroll_down(&mut m, ScrollInputSource::TrackpadMomentum, &[0, 5], t),
                Some(node(0)),
                "momentum tick {t}: the flick moved node 0, so its momentum moves node 0 \
                 whatever is under the pointer now"
            );
        }
    }

    #[test]
    fn the_end_of_a_gesture_reaches_the_box_it_moved() {
        let mut m = nested();
        scroll_down(&mut m, ScrollInputSource::TrackpadContinuous, &[0], 1);
        assert_eq!(
            scroll_down(&mut m, ScrollInputSource::TrackpadEnd, &[0, 5], 2),
            Some(node(0)),
            "the lift must reach the box the fingers stretched, or it never springs back"
        );
    }

    #[test]
    fn a_latched_box_at_its_edge_hands_the_gesture_to_its_scrollable_ancestor() {
        let mut m = nested();
        let finger = ScrollInputSource::TrackpadContinuous;
        assert_eq!(scroll_down(&mut m, finger, &[0, 5], 1), Some(node(5)));
        m.set_scroll_position(DOM, node(5), pos(0.0, 350.0), at(1));
        assert_eq!(
            scroll_down(&mut m, finger, &[0], 2),
            Some(node(0)),
            "node 5 is at its bottom: the ancestor it started in takes the gesture over"
        );
    }

    #[test]
    fn a_new_finger_gesture_picks_the_box_under_the_pointer_again() {
        let mut m = nested();
        scroll_down(&mut m, ScrollInputSource::TrackpadContinuous, &[0], 1);
        scroll_down(&mut m, ScrollInputSource::TrackpadEnd, &[0], 2);
        assert_eq!(
            scroll_down(&mut m, ScrollInputSource::TrackpadContinuous, &[0, 5], 3),
            Some(node(5)),
            "the fingers came down again: a new gesture, over node 5"
        );
    }

    #[test]
    fn wheel_clicks_in_one_burst_stay_on_one_box() {
        let mut m = nested();
        let wheel = ScrollInputSource::WheelDiscrete;
        assert_eq!(scroll_down(&mut m, wheel, &[0], 1), Some(node(0)));
        assert_eq!(
            scroll_down(&mut m, wheel, &[0, 5], 6),
            Some(node(0)),
            "a click 83 ms after the last one is the same burst: it stays on node 0"
        );
    }

    #[test]
    fn a_wheel_click_after_a_pause_picks_the_box_under_the_pointer() {
        let mut m = nested();
        let wheel = ScrollInputSource::WheelDiscrete;
        assert_eq!(scroll_down(&mut m, wheel, &[0], 1), Some(node(0)));
        assert_eq!(
            scroll_down(&mut m, wheel, &[0, 5], 120),
            Some(node(5)),
            "two seconds later the wheel starts a new burst, over node 5"
        );
    }

    #[test]
    fn a_rebuilt_dom_keeps_the_gesture_on_the_box_it_moved() {
        use crate::managers::{NodeIdMap, NodeIdRemap};
        let mut m = nested();
        assert_eq!(
            scroll_down(&mut m, ScrollInputSource::TrackpadContinuous, &[0, 5], 1),
            Some(node(5))
        );
        // A rebuild in the middle of the gesture moves node 5 to index 6.
        m.remap_node_ids(
            DOM,
            &NodeIdMap::from_pairs([(node(0), node(0)), (node(5), node(6))]),
        );
        scroll_down(&mut m, ScrollInputSource::TrackpadEnd, &[0], 2);
        assert_eq!(
            scroll_down(&mut m, ScrollInputSource::TrackpadMomentum, &[0], 3),
            Some(node(6)),
            "the momentum follows the box the fingers moved to its new id"
        );
    }
}

#[cfg(all(test, feature = "std"))]
impl ScrollManager {
    /// Test shim: the old 6-arg call shape with `device = TestDriver`.
    pub(crate) fn record_scroll_from_hit_test_test_shim(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        source: ScrollInputSource,
        hover_manager: &crate::managers::hover::HoverManager,
        input_point_id: &InputPointId,
        now: Instant,
    ) -> Option<(DomId, NodeId, bool)> {
        self.record_scroll_from_hit_test(
            delta_x,
            delta_y,
            source,
            ScrollInputDevice::TestDriver,
            hover_manager,
            input_point_id,
            now,
        )
    }
}

impl ScrollManager {
    /// Fold one scroll input's source into the gesture latch, recording a
    /// `Started` / `Ended` transition when the gesture actually turns over.
    ///
    /// Called from the platform scroll paths and the physics timer. The source
    /// classification already exists on every backend; this only decides when
    /// it crosses a boundary:
    ///
    /// - `TrackpadEnd` is the explicit end-of-gesture signal. macOS derives it from
    ///   `NSEvent.phase`/`momentumPhase` being `Ended`/`Cancelled`, and Wayland synthesizes it from
    ///   `wl_pointer.axis_stop`. It carries a ZERO delta, which is exactly why it must not be gated
    ///   behind a delta threshold.
    /// - `TrackpadMomentum` is still the same gesture: the fingers are up, but the OS is playing
    ///   out a canned tail. Ending on the finger lift would fire `ScrollEnd` while the content is
    ///   visibly still moving.
    /// - `TouchFling` neither: the finger is up and the box rolls on. The physics closes the gesture
    ///   when it rests ([`Self::settle_scroll_gesture`]), the next finger when it stops the box.
    /// - `Programmatic` and `AnimateTo` are not user gestures and never open or close one.
    pub fn note_scroll_phase(&mut self, source: ScrollInputSource) {
        match source {
            ScrollInputSource::Programmatic
            | ScrollInputSource::AnimateTo
            | ScrollInputSource::TouchFling(_)
            | ScrollInputSource::TouchCatch => {}
            ScrollInputSource::TrackpadEnd => {
                if self.scroll_gesture_active {
                    self.scroll_gesture_active = false;
                    self.pending_scroll_phase.push(ScrollPhaseTransition::Ended);
                }
            }
            ScrollInputSource::TrackpadContinuous
            | ScrollInputSource::TrackpadMomentum
            | ScrollInputSource::WheelDiscrete => {
                if !self.scroll_gesture_active {
                    self.scroll_gesture_active = true;
                    self.pending_scroll_phase
                        .push(ScrollPhaseTransition::Started);
                }
            }
        }
    }

    /// Close an open gesture that no input will close for us.
    ///
    /// A discrete wheel has no end-of-gesture signal at all — there is no
    /// "finger lift" for a ratcheting wheel — so a `WheelDiscrete` gesture
    /// would otherwise stay open forever and never fire `ScrollEnd`. The
    /// physics timer calls this when the scroll velocity settles.
    /// The end of a flick on a touch screen comes the same way.
    pub fn settle_scroll_gesture(&mut self) {
        self.flinging = false;
        if self.scroll_gesture_active {
            self.scroll_gesture_active = false;
            self.pending_scroll_phase.push(ScrollPhaseTransition::Ended);
        }
    }
}

impl azul_core::events::EventProvider for ScrollManager {
    /// Yield `ScrollStart` / `ScrollEnd` for each phase transition observed
    /// since the last drain.
    ///
    /// Window-level (aimed at the window itself, which is no node): a gesture
    /// belongs to the window, not to whichever node happened to be under the
    /// cursor when it started — the pointer can leave that node mid-flick.
    /// Who hears one: a `Window` listener anywhere in the page, a `Focus`
    /// listener on the focused node, and a `Hover` listener on the node under
    /// the pointer or on any ancestor of it (`LayoutWindow::event_pointer_target`
    /// names that node). Nothing propagates from the window down to a node, so
    /// a `Hover` listener on a box the pointer has left hears nothing.
    fn get_pending_events(&self, timestamp: Instant) -> Vec<SyntheticEvent> {
        self.pending_scroll_phase
            .iter()
            .map(|t| {
                let event_type = match t {
                    ScrollPhaseTransition::Started => EventType::ScrollStart,
                    ScrollPhaseTransition::Ended => EventType::ScrollEnd,
                };
                SyntheticEvent::new(
                    event_type,
                    azul_core::events::EventSource::User,
                    DomNodeId::ROOT,
                    timestamp.clone(),
                    EventData::None,
                )
            })
            .collect()
    }
}

/// Audit A6-03 (rest): a nested dom's placement follows its view's window.
#[cfg(test)]
mod audit_a6_tests {
    use super::*;

    const HOST: DomId = DomId { inner: 0 };
    const CHILD: DomId = DomId { inner: 1 };
    const GRANDCHILD: DomId = DomId { inner: 2 };

    fn at(x: f32, y: f32) -> LogicalPosition {
        LogicalPosition::new(x, y)
    }

    /// A view box at (40, 30) whose materialized window is at (-256, -156): its child dom's
    /// origin is at (40 - 256, 30 - 156) = (-216, -126). The view pans in place and
    /// materializes at (-200, -100): the child's origin is (40 - 200, 30 - 100) =
    /// (-160, -70). Before, it stayed at (-216, -126) until the next layout. A dom nested in
    /// the child (its view box at child (300, 200), nothing of its own moved) follows by the
    /// same (56, 56), and so does the viewport it shows through.
    /// Mutation: the shift taken out of `update_virtual_scroll_bounds` leaves all three
    /// where they were; shifting a dom's own viewport (its view's box, which did not move)
    /// fails the last comparison.
    #[test]
    fn a_nested_doms_placement_follows_the_window_its_view_materializes() {
        let view = NodeId::new(3);
        let inner_view = NodeId::new(7);
        let extent = LogicalSize::new(4000.0, 3000.0);
        let mut m = ScrollManager::new();
        m.update_virtual_scroll_bounds(HOST, view, extent, Some(at(-256.0, -156.0)));

        let view_box = LogicalRect::new(at(40.0, 30.0), LogicalSize::new(900.0, 600.0));
        // The inner view's box, in the window with every frame at rest:
        // child origin (-216, -126) + (300, 200).
        let inner_box = LogicalRect::new(at(84.0, 74.0), LogicalSize::new(200.0, 100.0));
        let mut placements = BTreeMap::new();
        placements.insert(
            CHILD,
            NestedDomPlacement {
                origin: at(-216.0, -126.0),
                host_frames: vec![(HOST, view)],
                viewports: vec![(view_box, Vec::new(), None)],
                host_transform: None,
            },
        );
        placements.insert(
            GRANDCHILD,
            NestedDomPlacement {
                origin: at(84.0, 74.0),
                host_frames: vec![(HOST, view), (CHILD, inner_view)],
                viewports: vec![
                    (view_box, Vec::new(), None),
                    (inner_box, vec![(HOST, view)], None),
                ],
                host_transform: None,
            },
        );
        m.set_nested_dom_placements(placements);
        assert_eq!(m.dom_window_origin(CHILD), at(-216.0, -126.0), "harness");
        assert_eq!(m.dom_window_origin(GRANDCHILD), at(84.0, 74.0), "harness");

        // The same window again: nothing moves.
        m.update_virtual_scroll_bounds(HOST, view, extent, Some(at(-256.0, -156.0)));
        assert_eq!(m.dom_window_origin(CHILD), at(-216.0, -126.0));

        m.update_virtual_scroll_bounds(HOST, view, extent, Some(at(-200.0, -100.0)));
        assert_eq!(m.dom_window_origin(CHILD), at(-160.0, -70.0));
        assert_eq!(m.dom_window_origin(GRANDCHILD), at(140.0, 130.0));
        let grandchild = &m.nested_doms[&GRANDCHILD];
        assert_eq!(grandchild.viewports[0].0, view_box, "the view's own box did not move");
        assert_eq!(grandchild.viewports[1].0.origin, at(140.0, 130.0));
        assert_eq!(m.nested_doms[&CHILD].viewports[0].0, view_box);
    }
}

/// One frame of the scroll easings (`ScrollManager::advance_easings`).
#[cfg(test)]
#[path = "scroll_state_easings_test.rs"]
mod scroll_state_easings_test;

/// The lift of a finger, and the finger that stops what rolls (`ScrollManager::record_touch_lift`).
#[cfg(all(test, feature = "std"))]
#[path = "scroll_state_touch_lift_test.rs"]
mod scroll_state_touch_lift_test;
