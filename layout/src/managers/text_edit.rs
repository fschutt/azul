//! Unified text editing manager
//!
//! Single source of truth for all text editing state. `MultiCursorState` is
//! the primary cursor/selection system. `BlinkState` handles the caret blink
//! animation. (Non-editable drag-select is not yet wired — the former
//! `SelectionManager` scaffolding was dead and has been removed; a future
//! implementation should build on `MultiCursorState`.)
//!
//! Every mutation that affects visual output sets `display_list_dirty = true`,
//! ensuring the display list is always regenerated.

use alloc::{collections::BTreeMap, sync::Arc};
use core::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use azul_core::{
    dom::{DomId, DomNodeId, NodeId},
    events::SyntheticEvent,
    geom::{LogicalPosition, LogicalRect},
    selection::{MultiCursorState, Selection, SelectionRange, TextBlock, TextCursor},
    task::{Duration, Instant},
};
use azul_css::props::basic::color::ColorU;

/// Default cursor blink interval in milliseconds
pub const CURSOR_BLINK_INTERVAL_MS: u64 = 530;

/// Default cursor blink interval as a variant-agnostic [`Duration`].
///
/// The interval is a `Duration`, not a bare `u64` of milliseconds, so a
/// stylesheet can express it in the clockless `t` unit (`caret-animation-duration:
/// 5t`) and have it survive all the way to the comparison. `Duration`'s
/// comparisons are unit-aware, so a tick-unit interval and a wall-clock elapsed
/// value (or vice versa) still compare truthfully.
pub static CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(CURSOR_BLINK_INTERVAL_MS);

/// Cursor blink animation state.
///
/// Extracted from the old `CursorManager` so it can live independently
/// on `TextEditManager` without coupling to cursor position.
#[derive(Debug, Clone)]
pub struct BlinkState {
    /// Whether the cursor is currently visible (toggled by blink timer)
    pub is_visible: bool,
    /// Timestamp of the last user input event (keyboard, mouse click in text).
    /// Used to determine whether to blink or stay solid while typing.
    pub last_input_time: Option<Instant>,
    /// Whether the cursor blink timer is currently active
    pub blink_timer_active: bool,
    /// How long the caret stays solid after input before blinking resumes, and
    /// the interval the blink timer is armed with.
    ///
    /// Defaults to [`CURSOR_BLINK_INTERVAL`]; `caret-animation-duration` on the
    /// focused node overrides it, in whichever unit the stylesheet used.
    pub blink_interval: Duration,
}

impl Default for BlinkState {
    fn default() -> Self {
        Self {
            is_visible: false,
            last_input_time: None,
            blink_timer_active: false,
            blink_interval: CURSOR_BLINK_INTERVAL,
        }
    }
}

impl BlinkState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Override the blink interval (from `caret-animation-duration`).
    ///
    /// Takes a [`Duration`] rather than milliseconds so a `t`-unit stylesheet
    /// value stays a frame count: a `5t` caret flips on the 5th frame exactly,
    /// on any machine, at any load.
    ///
    /// Prefer [`Self::adopt_blink_interval`] on a focus change: a RUNNING timer
    /// does not pick the new value up on its own.
    pub const fn set_blink_interval(&mut self, interval: Duration) {
        self.blink_interval = interval;
    }

    /// Adopt `interval`, reporting whether it actually CHANGED.
    ///
    /// The blink timer bakes the interval into the `Timer` once, at
    /// construction (`LayoutWindow::create_cursor_blink_timer`), so a timer
    /// that is already running keeps the PREVIOUS node's period no matter what
    /// this state says. Refocusing between two editables with different
    /// `caret-animation-duration` must therefore rebuild the timer — and only
    /// then, because rebuilding it on every focus change would restart the
    /// blink phase for nothing.
    ///
    /// This is the predicate that decides (see `HANDOFF-text-fix.md` for the
    /// `CursorBlinkTimerAction::Restart` half). A change of UNIT is a change:
    /// `5t` and `530ms` are different intervals, not one interval spelled two
    /// ways — the tick-unit caret must stay clockless.
    #[must_use]
    pub fn adopt_blink_interval(&mut self, interval: Duration) -> bool {
        let changed = self.blink_interval != interval;
        self.blink_interval = interval;
        changed
    }

    /// Reset blink on user input — cursor stays solid until blink interval elapses.
    pub fn reset_blink_on_input(&mut self, now: Instant) {
        self.is_visible = true;
        self.last_input_time = Some(now);
    }

    /// Toggle cursor visibility (called by blink timer callback).
    pub const fn toggle_visibility(&mut self) -> bool {
        self.is_visible = !self.is_visible;
        self.is_visible
    }

    pub const fn set_visibility(&mut self, visible: bool) {
        self.is_visible = visible;
    }

    pub const fn set_blink_timer_active(&mut self, active: bool) {
        self.blink_timer_active = active;
    }

    #[must_use]
    pub const fn is_blink_timer_active(&self) -> bool {
        self.blink_timer_active
    }

    /// Check if enough time has passed since last input to start blinking.
    ///
    /// The interval is [`Self::blink_interval`], compared unit-aware: a tick
    /// interval against wall-clock elapsed time (or the reverse) both answer
    /// truthfully. This used to build a `Duration::System` constant inline, which
    /// meant a tick-driven clock produced a `Duration::Tick` elapsed value that
    /// could never be "greater than" it — the caret stopped blinking, silently
    /// and permanently, on every clockless build.
    #[must_use]
    pub fn should_blink(&self, now: &Instant) -> bool {
        self.last_input_time.as_ref().is_none_or(|last_input| {
            now.duration_since(last_input)
                .greater_than(&self.blink_interval)
        })
    }

    /// Clear all blink state (when editing ends).
    ///
    /// The interval goes back to the default too: it was read off the node that
    /// just lost focus, and leaving it behind would apply that node's
    /// `caret-animation-duration` to the next element focused — including one
    /// that never set the property.
    pub fn clear(&mut self) {
        self.is_visible = false;
        self.last_input_time = None;
        self.blink_timer_active = false;
        self.blink_interval = CURSOR_BLINK_INTERVAL;
    }
}

/// One in-flight caret tween: the caret is gliding from `from` (what the
/// previous frame rendered) toward wherever the current layout puts it.
#[derive(Debug, Clone)]
pub struct CaretTweenTrack {
    /// Rect the tween starts from (the previously RENDERED rect, so a
    /// mid-flight retarget stays continuous).
    pub from: LogicalRect,
    /// Rect the tween is seeking. Retargeting happens ONLY when the layout's
    /// current rect stops matching this — comparing against the rendered
    /// rect would re-arm (and restart the clock) every animation tick.
    pub to: LogicalRect,
    /// When the tween (re)started.
    pub start: Instant,
    /// The caret moves because text was TYPED at it: the glyphs between
    /// `from` and `to` are new and are revealed by the caret as it slides
    /// over them, clipped at its centre, instead of appearing whole before it
    /// arrives. False for a plain caret move (arrow keys, a click), where the
    /// text it passes was already on screen and must stay visible.
    pub reveal: bool,
}

/// One in-flight selection tween (same contract as [`CaretTweenTrack`],
/// for the whole selection band geometry).
#[derive(Debug, Clone)]
pub struct SelectionTweenTrack {
    pub from: Vec<LogicalRect>,
    /// Geometry the tween is seeking (same retarget contract as
    /// [`CaretTweenTrack::to`]).
    pub to: Vec<LogicalRect>,
    pub start: Instant,
}

/// Caret / selection tween bookkeeping, updated by the display-list
/// post-pass (`LayoutWindow::apply_text_tweens`). `tick_flag` is shared
/// with the tween timer's `RefAny` data so the timer can terminate itself
/// the tick after both tweens finish.
#[derive(Debug, Default)]
pub struct TextTweenState {
    /// DOM the tracked geometry belongs to. A caret/selection appearing on a
    /// DIFFERENT dom resets tracking (no cross-dom tween).
    pub dom_id: Option<DomId>,
    /// Text block the tracked caret/selection geometry belongs to — the
    /// editing session's block, maintained by [`TextEditManager`].
    ///
    /// Without it the geometry is unattributable, and a DOM reconcile that
    /// moves or unmounts the edited block leaves `last_caret`/`last_selection`
    /// describing a rectangle that belongs to nothing: the next frame then
    /// glides the caret across the screen from a dead rect.
    pub node: Option<TextBlock>,
    /// Focusable the tracked caret geometry currently sits inside, as
    /// [`super::super::window::LayoutWindow::find_focusable_ancestor`] reports
    /// it. `None` is a real value — text outside any focusable — and compares
    /// equal to itself.
    ///
    /// A text field is a focusable container around a contenteditable child, so
    /// the caret's own node cannot tell two fields apart from two paragraphs of
    /// one field. This can.
    pub focus_scope: Option<DomNodeId>,
    /// In-flight caret tween, if any.
    pub caret: Option<CaretTweenTrack>,
    /// Caret rect the last display-list pass RENDERED (tween target space).
    pub last_caret: Option<LogicalRect>,
    /// In-flight selection tween, if any.
    pub selection: Option<SelectionTweenTrack>,
    /// Selection rects the last display-list pass RENDERED.
    pub last_selection: Vec<LogicalRect>,
    /// In-flight focus-ring glide (ledger #29; opt-in via
    /// `SystemAnimations.focus_ring_duration_ms`).
    pub focus_ring: Option<CaretTweenTrack>,
    /// Focus-ring rect the last display-list pass RENDERED.
    pub last_focus_ring: Option<LogicalRect>,
    /// Shared "a tween is in flight" flag: written by the post-pass, read
    /// by `caret_tween_timer_callback` (via its `RefAny`) to self-terminate.
    pub tick_flag: Arc<AtomicBool>,
    /// Text was just INSERTED at the primary caret and no caret glide has
    /// consumed that yet: the next glide the caret makes is the one the
    /// insertion causes, so it reveals the new glyphs
    /// ([`CaretTweenTrack::reveal`]). A flag set by the insertion itself,
    /// not a revision compared per pass: `apply_text_changeset` rebuilds the
    /// list once BEFORE the relayout moves the caret, and that pass would
    /// otherwise consume the edit with the caret still standing still.
    pub reveal_pending: bool,
}

/// Cloning a manager must NOT share the original's tween-timer flag: the two
/// copies would steer one timer, and dropping either would tell that timer the
/// other's tweens had finished. So the flag is the ONE field that is not
/// shared — the clone gets its own `Arc` holding the same value. Everything
/// else is copied, because a `clone()` that quietly returned
/// `Self::default()` reported "no tween in flight, no rendered geometry" for a
/// manager that had both.
impl Clone for TextTweenState {
    fn clone(&self) -> Self {
        Self {
            dom_id: self.dom_id,
            node: self.node,
            focus_scope: self.focus_scope,
            caret: self.caret.clone(),
            last_caret: self.last_caret,
            selection: self.selection.clone(),
            last_selection: self.last_selection.clone(),
            focus_ring: self.focus_ring.clone(),
            last_focus_ring: self.last_focus_ring,
            tick_flag: Arc::new(AtomicBool::new(
                self.tick_flag.load(AtomicOrdering::Acquire),
            )),
            reveal_pending: self.reveal_pending,
        }
    }
}

impl TextTweenState {
    /// True while any tween is mid-flight (drives the 16ms tween timer and
    /// forces the caret solid — blinking is suppressed during animation).
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.caret.is_some() || self.selection.is_some() || self.focus_ring.is_some()
    }

    /// Publish `is_active()` to the shared flag the tween timer polls.
    pub fn publish_active(&self) {
        self.tick_flag
            .store(self.is_active(), AtomicOrdering::Release);
    }

    /// Reset all tracking (focus lost / editing cleared / dom switched).
    pub fn reset(&mut self) {
        self.dom_id = None;
        self.reveal_pending = false;
        self.node = None;
        self.focus_scope = None;
        self.caret = None;
        self.last_caret = None;
        self.selection = None;
        self.last_selection.clear();
        self.focus_ring = None;
        self.last_focus_ring = None;
        self.publish_active();
    }

    /// Reset only the TEXT tweens (caret + selection) — the focus ring has
    /// its own lifecycle (it runs without an editing session).
    ///
    /// `node` goes with them: it anchors the caret/selection geometry, not the
    /// ring.
    pub fn reset_text_tweens(&mut self) {
        self.reveal_pending = false;
        self.node = None;
        self.focus_scope = None;
        self.caret = None;
        self.last_caret = None;
        self.selection = None;
        self.last_selection.clear();
        self.publish_active();
    }
}

/// The range selections of ONE editing session, as
/// [`TextEditManager::session_selection_ranges`] reports them.
///
/// All ranges of a session live in the same text block — `MultiCursorState` is
/// single-block by construction; a selection spanning several blocks takes the
/// `cross_block` path instead.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSelectionRanges {
    /// The text block every range is expressed against.
    pub block: TextBlock,
    /// Every range, in `MultiCursorState` order (position-sorted,
    /// non-overlapping). Never empty.
    pub ranges: Vec<SelectionRange>,
    /// The primary range: the most recently added one (Ctrl+D's newest
    /// occurrence), or the document-first range when the primary selection is
    /// a bare caret. Always an element of `ranges`.
    pub primary: SelectionRange,
}

/// Other participants' range selections on one editing session's node, as
/// [`TextEditManager::remote_selection_ranges`] reports them.
///
/// Only ever non-empty once an app has injected selections for a non-local
/// owner (`set_owner_selections`); a single-user app never sees one.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSelectionRanges {
    /// The text block every range is expressed against.
    pub block: TextBlock,
    /// Each range and whose it is. Never empty.
    pub ranges: Vec<(azul_core::selection::SelectionOwner, SelectionRange)>,
    /// The local participant's own caret, when they have one.
    ///
    /// Carried because a `TextSelection` has to name an anchor and a focus
    /// even when the only thing being painted belongs to somebody else, and
    /// the honest answer for the LOCAL pair is "wherever the local caret is".
    pub local_cursor: Option<TextCursor>,
}

/// Does `range` run FORWARD — anchor before focus in logical order?
///
/// `SelectionRange.start` is the ANCHOR and `.end` the FOCUS (the moving end:
/// `build_cursor_locations` reads the caret off `.end`), so a backward drag
/// arrives with `start > end`. This is the per-range form of the question
/// `LayoutWindow::set_cross_block_selection` answers for its node pair. A
/// degenerate range counts as forward, matching `TextSelection::new_collapsed`.
#[must_use]
pub fn range_is_forward(range: &SelectionRange) -> bool {
    range.start <= range.end
}

/// Which end of an IME composition a pending event describes.
///
/// The boundary is decided by the engine, not the shells: Win32 sends an
/// explicit `WM_IME_STARTCOMPOSITION`, but Wayland's `preedit_string` has no
/// start event at all, so no per-platform mapping could agree on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositionPhase {
    /// A composition opened — the first preedit after none was pending.
    Start,
    /// The preedit text or its caret moved.
    Update,
    /// The composition committed or was cancelled.
    End,
}

/// One painted caret: where it is, and WHOSE it is (U1).
///
/// This was a bare `(DomId, NodeId, TextCursor)` tuple. The owner has to
/// travel with it - the paint site is where a participant's colour is chosen,
/// and looking it up from a parallel list would be a desync waiting to happen.
/// A named struct rather than a fourth tuple field so the reader at the paint
/// site can tell which is which.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorLocation {
    /// The text block the caret's cluster ids index.
    pub block: TextBlock,
    pub cursor: TextCursor,
    /// [`SelectionOwner::LOCAL`] for this machine's caret.
    ///
    /// [`SelectionOwner::LOCAL`]: azul_core::selection::SelectionOwner::LOCAL
    pub owner: azul_core::selection::SelectionOwner,
    /// A seat's composing text spliced in after this caret (9b-ii-a-i-d-ii-c):
    /// its byte and char counts, for the underline. `0` = none. The primary's
    /// preedit travels in the display-list context instead.
    pub preedit_bytes: u32,
    pub preedit_chars: u32,
    /// The caret is the moving end of a selected range, not a bare caret.
    /// The painter draws no caret for it, as Chrome and native text fields
    /// hide the caret while text is selected. The location stays in the list:
    /// the scroll registration still reserves the caret's gutter in its box,
    /// and the reveal still follows it.
    pub ends_a_selection: bool,
}

/// A seat's composition phase waiting to be reported (9b-ii-a-i-d-ii-c-i).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatPendingComposition {
    pub phase: CompositionPhase,
    pub text: String,
    pub cursor_begin: i32,
    pub cursor_end: i32,
}

/// A non-primary seat's input-method composition (9b-ii-a-i-d-ii-c): the
/// text being composed and the IME's cursor span in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatPreedit {
    pub text: String,
    pub cursor_begin: i32,
    pub cursor_end: i32,
}

/// Unified text editing manager.
///
/// `multi_cursor` is the single source of truth for cursor/selection positions.
/// `blink` manages the caret blink animation.
/// `SelectionManager` (sibling module) handles non-editable text drag-select.
#[derive(Debug, Clone)]
pub struct TextEditManager {
    /// Multi-cursor state for contenteditable elements (Sublime Text style).
    /// `Some` whenever a contenteditable element has focus.
    /// Source of truth for `edit_text()` and display list painting.
    pub multi_cursor: Option<MultiCursorState>,
    /// Cross-block (multi-IFC-root) selection, render-ready. Precomputed by
    /// `LayoutWindow::set_cross_block_selection`; wins over `multi_cursor`
    /// in `build_text_selections_map` while set.
    pub cross_block: Option<azul_core::selection::TextSelection>,
    /// Cursor blink animation state.
    pub blink: BlinkState,
    /// IME preedit (composition) text currently being composed.
    /// Applies to the primary cursor only.
    pub preedit_text: Option<String>,
    /// Byte offset of cursor within preedit text (from IME), or -1 if unset.
    /// Uses -1 sentinel (rather than `Option`) to match platform IME C API conventions.
    pub preedit_cursor_begin: i32,
    /// Byte offset of cursor end within preedit text (from IME), or -1 if unset.
    /// Uses -1 sentinel (rather than `Option`) to match platform IME C API conventions.
    pub preedit_cursor_end: i32,
    /// Composition phase awaiting emission as a `Composition*` event, set by
    /// `set_preedit` / `commit_composition` and drained by
    /// `take_pending_composition`.
    pub pending_composition: Option<CompositionPhase>,
    /// Text that goes with `pending_composition`: the preedit for Start and
    /// Update, the COMMITTED string for End.
    pub composition_text: String,
    /// Pending on-screen-keyboard request: `Some(true)` = show, `Some(false)`
    /// = hide, `None` = nothing asked this pass.
    pub pending_soft_keyboard: Option<bool>,
    /// Per-participant caret/selection colours (U1). Empty for a single-user
    /// app, which is every app until one injects a remote owner.
    pub owner_colors: BTreeMap<azul_core::selection::SelectionOwner, ColorU>,
    /// Whether the ENGINE paints draggable selection handles - the teardrops
    /// under each end of a touch selection (U2-a). ON where the platform has
    /// no handles of its own to lend a custom view (Android: `TextView`'s
    /// `Editor` draws them, nothing draws them for anyone else); OFF where it
    /// does (iOS: `UITextInteraction` draws and drags them and calls the
    /// `UITextInput` seams) and on desktop, which has no handles at all.
    /// Set by the shell at window creation.
    pub selection_handles: bool,
    /// The handle the user is currently dragging, if any (U2-a).
    pub handle_drag: Option<SelectionHandleDrag>,
    /// Set to true by any mutation that changes visual output.
    pub display_list_dirty: bool,
    /// Caret / selection tween bookkeeping (see [`TextTweenState`]).
    pub tween: TextTweenState,
    /// The OTHER seats' carets (9b-ii-a-i-d-ii): a second seat typing into
    /// its own focused node inserts at ITS caret, not the primary's. Seat 0
    /// is the primary and lives in `multi_cursor`. One caret per seat, on the
    /// node that seat last edited; shifted across every edit of that node
    /// like a peer caret, cleared when the node unmounts. Not yet DRAWN
    /// (9b-ii-a-i-d-ii-a).
    pub seat_carets: BTreeMap<u64, SeatCaret>,
    /// The ranges the app marked, by editing host ([`crate::text_marks`]).
    pub text_marks: crate::text_marks::TextMarks,
    /// The other seats' compositions (9b-ii-a-i-d-ii-c); the primary's is
    /// `preedit_text` / `preedit_cursor_*`.
    pub seat_preedits: BTreeMap<u64, SeatPreedit>,
    /// The other seats' composition phases awaiting their events
    /// (9b-ii-a-i-d-ii-c-i): phase, text, IME cursor begin / end. Drained by
    /// `take_pending_seat_compositions` after the pass that emitted them.
    pub seat_pending_compositions: BTreeMap<u64, SeatPendingComposition>,
    /// The value the currently focused editable node had WHEN IT GAINED FOCUS.
    ///
    /// `Change` is not "the value was edited" - `TextInput` already reports
    /// that, per keystroke. `Change` is "the value COMMITTED and it differs
    /// from what the user found", which is what every form on the web means by
    /// it. Without a snapshot to compare against there is nothing to subtract
    /// the starting value from, so focusing a field and tabbing straight back
    /// out emitted a spurious `Change` on a field the user never touched -
    /// enough to re-run validation, mark a form dirty, or fire a save.
    ///
    /// Keyed by node so a snapshot cannot outlive its field and be compared
    /// against a DIFFERENT one: focus moving A -> B -> A must compare A's
    /// current text against A's own starting value, not against B's.
    pub value_at_focus: Option<(DomNodeId, String)>,
    /// Editing hosts whose text was mutated OUTSIDE the text-input record
    /// pipeline this pass (deletions, multi-cursor paste, the Enter line
    /// break). The host pass drains this and dispatches an `Input` event per
    /// host, so widget mirrors observe every committed edit, not only
    /// insertions. Filled by `LayoutWindow::record_text_edit_undo`.
    pub pending_edit_notifications: Vec<DomNodeId>,
    /// Text nodes whose committed content changed this pass - one entry per
    /// `LayoutWindow::update_text_cache_after_edit` (the single overlay
    /// writer), so every path that lands text here: typed characters,
    /// deletions, paste, the Enter split. The host pass drains this and
    /// dispatches a `TextChanged` event per node AFTER the commit, when
    /// `get_unsynced_text_edits` already reads the new text (`Input` fires
    /// BEFORE a typed character lands, so a model synced from `Input` is one
    /// keystroke behind).
    pub pending_text_changed: Vec<DomNodeId>,
    /// The TYPING STYLE: formats toggled at a collapsed caret (Ctrl/Cmd+B
    /// with no selection) that the next typed text takes
    /// (`LayoutWindow::toggle_text_format`). Unset when the caret moves.
    pub typing_style: Option<TypingStyle>,
    /// The column a run of plain Up / Down aims at, and the caret the last
    /// of them left: the next Up / Down from THAT caret keeps aiming at the
    /// column, so a short line in between does not pull the caret to its
    /// end for good. Any other caret starts a new run.
    pub vertical_goal: Option<VerticalGoal>,
}

/// See [`TextEditManager::vertical_goal`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VerticalGoal {
    /// The block the last Up / Down left the caret in.
    pub block: TextBlock,
    /// The caret it left there.
    pub caret: TextCursor,
    /// The column, in window coordinates.
    pub x: f32,
}

/// Formats a toggle at a collapsed caret left for the text typed next - the
/// execCommand spec's state overrides
/// (<https://w3c.github.io/editing/docs/execCommand/#overrides>): set by
/// `bold` / `italic` / ... on a collapsed selection, taken by the next
/// insertion, and unset "whenever a boundary point of the range at a given
/// index in the selection changes". Kept with the caret it was set at: a
/// keystroke at any other caret does not take it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypingStyle {
    /// The block the caret stood in.
    pub block: TextBlock,
    /// The caret the formats were toggled at.
    pub caret: TextCursor,
    /// What the typed text sets or clears over the run it goes into.
    pub formats: crate::text3::edit::FormatOverrides,
}

/// The colour a seat's caret and selection are drawn in (9b-ii-a-i-d-ii-a):
/// a small fixed palette, deterministic per seat, distinct from the local
/// caret's foreground and from each other - the peer-caret scheme, but a
/// seat is not a network peer and gets no app-assigned colour of its own.
#[must_use]
pub const fn seat_owner_color(seat_id: u64) -> ColorU {
    const PALETTE: [ColorU; 6] = [
        ColorU {
            r: 0xE0,
            g: 0x6C,
            b: 0x00,
            a: 0xFF,
        }, // orange
        ColorU {
            r: 0x2E,
            g: 0x9E,
            b: 0x44,
            a: 0xFF,
        }, // green
        ColorU {
            r: 0x8E,
            g: 0x44,
            b: 0xAD,
            a: 0xFF,
        }, // purple
        ColorU {
            r: 0x00,
            g: 0x8B,
            b: 0x9E,
            a: 0xFF,
        }, // teal
        ColorU {
            r: 0xC2,
            g: 0x18,
            b: 0x5B,
            a: 0xFF,
        }, // magenta
        ColorU {
            r: 0x7A,
            g: 0x5C,
            b: 0x00,
            a: 0xFF,
        }, // olive
    ];
    PALETTE[(seat_id % 6) as usize]
}

/// A non-primary seat's caret: the node it edits, the text block it sits in
/// and where. With an `anchor` it is a SELECTION from the anchor to the cursor
/// (a seat's Shift+arrow, 9b-ii-a-i-d-ii-b).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeatCaret {
    /// The node the seat's keys act on - its focused editing host.
    pub node: DomNodeId,
    /// The text block the cursor's cluster ids index.
    pub block: TextBlock,
    pub cursor: TextCursor,
    pub anchor: Option<TextCursor>,
}

impl SeatCaret {
    /// The caret as a selection: a range when anchored, else the cursor.
    #[must_use]
    pub fn selection(&self) -> Selection {
        match self.anchor {
            Some(anchor) if anchor != self.cursor => Selection::Range(SelectionRange {
                start: anchor,
                end: self.cursor,
            }),
            _ => Selection::Cursor(self.cursor),
        }
    }
}

impl Default for TextEditManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Which end of the selection a handle sits under (U2-a). `Start` is the
/// document-first end whatever direction the selection was made in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionHandleEnd {
    Start,
    End,
}

/// A selection handle being dragged (U2-a).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionHandleDrag {
    /// The handle under the finger.
    pub end: SelectionHandleEnd,
    /// The OTHER end of the selection, fixed for the whole drag - the anchor
    /// in the anchor/focus model the mouse drag already uses.
    pub anchor: TextCursor,
    /// The selection spanned BLOCKS when the handle was grabbed (U2-a-i).
    /// The drag then runs through the cross-block mouse-drag machinery,
    /// which resolves the pointer against every block and collapses back to
    /// a single-block range when it returns to the anchor block - the
    /// single-block path resolves within the session's own inline layout and
    /// could never leave it.
    pub cross_block: bool,
}

/// One painted / hit-testable selection handle (U2-a), in WINDOW
/// coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SelectionHandleGeometry {
    pub end: SelectionHandleEnd,
    /// The centre of the teardrop's circle.
    pub center: LogicalPosition,
    /// What a press has to land in to grab it: the circle's bounds inflated
    /// by [`SELECTION_HANDLE_SLOP`] on every side. A finger is not a pointer.
    pub hit: LogicalRect,
}

/// Radius of a selection handle's circle, in logical px (U2-a). Android's
/// `text_select_handle` assets are 22dp wide, so the same size a user of the
/// platform's own text fields is used to.
pub const SELECTION_HANDLE_RADIUS: f32 = 11.0;
/// Extra hit slop around a handle on every side, in logical px.
pub const SELECTION_HANDLE_SLOP: f32 = 8.0;

impl SelectionHandleGeometry {
    /// The handle hanging under the bottom-`x` corner of a caret rect: the
    /// circle sits entirely below the line, touching it, so it never covers
    /// the character it marks.
    #[must_use]
    pub fn under(end: SelectionHandleEnd, x: f32, line_bottom: f32) -> Self {
        let center = LogicalPosition::new(x, line_bottom + SELECTION_HANDLE_RADIUS);
        let reach = SELECTION_HANDLE_RADIUS + SELECTION_HANDLE_SLOP;
        Self {
            end,
            center,
            hit: LogicalRect::new(
                LogicalPosition::new(center.x - reach, center.y - reach),
                azul_core::geom::LogicalSize::new(2.0 * reach, 2.0 * reach),
            ),
        }
    }

    /// The circle's own bounds - what is painted.
    #[must_use]
    pub fn circle(&self) -> LogicalRect {
        let r = SELECTION_HANDLE_RADIUS;
        LogicalRect::new(
            LogicalPosition::new(self.center.x - r, self.center.y - r),
            azul_core::geom::LogicalSize::new(2.0 * r, 2.0 * r),
        )
    }

    #[must_use]
    pub fn contains(&self, p: LogicalPosition) -> bool {
        p.x >= self.hit.origin.x
            && p.y >= self.hit.origin.y
            && p.x <= self.hit.origin.x + self.hit.size.width
            && p.y <= self.hit.origin.y + self.hit.size.height
    }
}

/// Only compares `multi_cursor` — blink state, preedit, and dirty flag are
/// transient visual state that should not affect logical equality of the
/// editing session.
impl PartialEq for TextEditManager {
    fn eq(&self, other: &Self) -> bool {
        self.multi_cursor == other.multi_cursor
    }
}

impl TextEditManager {
    /// Create a new text edit manager with no active editing state
    #[must_use]
    pub fn new() -> Self {
        Self {
            multi_cursor: None,
            cross_block: None,
            blink: BlinkState::new(),
            preedit_text: None,
            preedit_cursor_begin: -1,
            preedit_cursor_end: -1,
            pending_composition: None,
            composition_text: String::new(),
            pending_soft_keyboard: None,
            owner_colors: BTreeMap::new(),
            selection_handles: false,
            handle_drag: None,
            display_list_dirty: false,
            tween: TextTweenState::default(),
            seat_carets: BTreeMap::new(),
            text_marks: BTreeMap::new(),
            seat_preedits: BTreeMap::new(),
            seat_pending_compositions: BTreeMap::new(),
            pending_edit_notifications: Vec::new(),
            pending_text_changed: Vec::new(),
            value_at_focus: None,
            typing_style: None,
            vertical_goal: None,
        }
    }

    // === Dirty flag ===

    /// Mark that the display list needs regeneration.
    pub const fn mark_dirty(&mut self) {
        self.display_list_dirty = true;
    }

    // === Editing lifecycle ===

    /// Whether a contenteditable element is currently being edited.
    #[must_use]
    pub const fn has_active_editing(&self) -> bool {
        self.multi_cursor.is_some()
    }

    /// Get the `DomId` of the node being edited.
    #[must_use]
    pub fn get_editing_dom_id(&self) -> Option<DomId> {
        self.multi_cursor.as_ref().map(|mc| mc.block.dom())
    }

    /// The element that owns the editing session's text block (what an edit
    /// of the session's text is keyed to). `None` without a session, and for a
    /// session in an anonymous block, which has no element.
    #[must_use]
    pub fn get_editing_node_id(&self) -> Option<NodeId> {
        self.multi_cursor
            .as_ref()
            .and_then(|mc| mc.block.element())
    }

    /// The text block of the editing session.
    #[must_use]
    pub fn get_editing_block(&self) -> Option<TextBlock> {
        self.multi_cursor.as_ref().map(|mc| mc.block)
    }

    /// Returns the selected text for an IME query (`getSelectedText`), or `None` if no selection exists.
    ///
    /// Preserves the distinction between an empty selection range and no selection at all.
    #[must_use]
    pub fn selected_text_for_ime(&self) -> Option<String> {
        // The preedit is the composing text, which is the closest thing to a
        // live selection the IME itself put there; a real document selection
        // needs the inline content, which lives on LayoutWindow, not here.
        self.preedit_text.clone()
    }

    /// Returns the primary cursor position (the most recently added cursor).
    pub fn get_primary_cursor(&self) -> Option<TextCursor> {
        self.multi_cursor
            .as_ref()
            .and_then(MultiCursorState::get_primary_cursor)
    }

    /// Seat `seat_id`'s caret (9b-ii-a-i-d-ii); the primary's for seat 0,
    /// on the multi-cursor's node.
    #[must_use]
    pub fn seat_caret(&self, seat_id: u64) -> Option<SeatCaret> {
        if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
            let mc = self.multi_cursor.as_ref()?;
            return mc.get_primary_cursor().map(|cursor| SeatCaret {
                node: mc.block.container_dom_node(),
                block: mc.block,
                cursor,
                anchor: None,
            });
        }
        self.seat_carets.get(&seat_id).copied()
    }

    /// Place seat `seat_id`'s caret (non-primary seats only; the primary's
    /// caret is the multi-cursor's): at `cursor` in `block`, the seat's keys
    /// acting on `node`.
    pub fn set_seat_caret(
        &mut self,
        seat_id: u64,
        node: DomNodeId,
        block: TextBlock,
        cursor: TextCursor,
    ) {
        self.set_seat_selection(seat_id, node, block, cursor, None);
    }

    /// Place seat `seat_id`'s caret with an anchor: a selection from `anchor`
    /// to `cursor` (9b-ii-a-i-d-ii-b).
    pub fn set_seat_selection(
        &mut self,
        seat_id: u64,
        node: DomNodeId,
        block: TextBlock,
        cursor: TextCursor,
        anchor: Option<TextCursor>,
    ) {
        if seat_id != azul_core::window::PRIMARY_POINTER_SEAT {
            self.seat_carets.insert(
                seat_id,
                SeatCaret {
                    node,
                    block,
                    cursor,
                    anchor: anchor.filter(|a| *a != cursor),
                },
            );
            // Drawn in the seat's colour (9b-ii-a-i-d-ii-a) - registered once
            // so the app can still override it through `set_owner_color`.
            self.owner_colors
                .entry(azul_core::selection::SelectionOwner::seat(seat_id))
                .or_insert_with(|| seat_owner_color(seat_id));
            self.mark_dirty();
        }
    }

    /// Whether the seats' carets are drawn solid on their own (9b-ii-a-i-d-ii-a):
    /// while the primary edits, they blink on ITS clock through the shared
    /// `cursor_is_visible`; with no primary session there is no clock, so a
    /// seat caret is simply shown.
    #[must_use]
    pub fn seat_carets_solid(&self) -> bool {
        !self.seat_carets.is_empty() && !self.has_active_editing()
    }

    /// Forget seat `seat_id`'s caret.
    pub fn clear_seat_caret(&mut self, seat_id: u64) {
        self.seat_carets.remove(&seat_id);
    }

    /// Shift every non-primary seat caret on `node` across an edit of that
    /// node - the peer-caret rule (U3) applied to seats. `except` is the
    /// seat whose own edit this is: its caret was already set from the edit
    /// result.
    pub fn shift_seat_carets_across(
        &mut self,
        node: DomNodeId,
        changes: &[azul_core::selection::RunTextChange],
        except: Option<u64>,
    ) {
        let diff = azul_core::selection::RunTextDiff {
            remap: None,
            changes: changes.to_vec(),
        };
        self.shift_seat_carets_across_diff(node, &diff, except);
    }

    /// `shift_seat_carets_across` for a diff that may also have changed the
    /// run count (U3-a-i).
    pub fn shift_seat_carets_across_diff(
        &mut self,
        node: DomNodeId,
        diff: &azul_core::selection::RunTextDiff,
        except: Option<u64>,
    ) {
        if diff.is_empty() {
            return;
        }
        for (seat, caret) in &mut self.seat_carets {
            if Some(*seat) == except || caret.node != node {
                continue;
            }
            caret.cursor = diff.map_cursor(caret.cursor);
            if let Some(anchor) = caret.anchor {
                let mapped = diff.map_cursor(anchor);
                caret.anchor = if mapped == caret.cursor {
                    None
                } else {
                    Some(mapped)
                };
            }
        }
    }

    /// Whether the cursor should be drawn (editing active AND blink visible).
    #[must_use]
    pub const fn should_draw_cursor(&self) -> bool {
        self.has_active_editing() && self.blink.is_visible
    }

    /// Initialize editing for a newly focused contenteditable element.
    ///
    /// Creates a `MultiCursorState` with a single cursor, starts the blink,
    /// and sets preedit to None.
    ///
    /// # The caret is SOLID for the first half-period, not just "visible"
    ///
    /// This used to set `is_visible = true` and, in the same breath,
    /// `last_input_time = None`. Those two statements contradict each other:
    /// `None` is the "no input has EVER been recorded" encoding, for which
    /// [`BlinkState::should_blink`] is true immediately — so the blink timer's
    /// FIRST tick (a `Timer` with an interval and no delay runs on the first
    /// pump) toggled the freshly-shown caret straight back OFF. Clicking or
    /// tabbing into a field made the caret disappear on the next frame and only
    /// reappear a blink-interval later, which reads as a glitch and matches no
    /// other toolkit.
    ///
    /// It also made every caller responsible for repairing the state this
    /// method had just broken. Two of the three did:
    /// `LayoutWindow::handle_focus_change_for_cursor_blink` calls
    /// `reset_blink_on_input` BEFORE the deferred `finalize_pending_focus_changes`
    /// gets here (so its timestamp was overwritten with `None`), and
    /// `process_mouse_click_for_selection` calls it immediately AFTER (so its
    /// caret survived). The third, `process_accessibility_action`, did not — an
    /// AT-driven focus got the broken phase.
    ///
    /// `reset_blink_on_input(now)` sets BOTH halves consistently: caret shown
    /// AND the blink phase anchored at this instant, so `should_blink` stays
    /// false for `CURSOR_BLINK_INTERVAL_MS` and the first toggle happens one
    /// half-period after focus. That is the behaviour every other toolkit ships,
    /// and it makes the callers' own `reset_blink_on_input` calls redundant
    /// rather than load-bearing.
    ///
    /// `Instant::now()` honours the thread-scoped E2E test clock, so this stays
    /// deterministic under `tick_ms`.
    /// Record which focusable the caret is about to sit inside, dropping the
    /// tracked caret/selection geometry when that is a DIFFERENT one.
    ///
    /// Call this immediately before [`Self::initialize_editing`], with
    /// `LayoutWindow::find_focusable_ancestor` of the node the caret is landing
    /// on. The geometry is what the tween glides FROM, so dropping it is what
    /// turns a glide into a jump.
    ///
    /// Node identity is the wrong test: a text field is a focusable container
    /// wrapping a contenteditable child, so every caret move inside one field
    /// would look like a "different node" while two separate fields' carets
    /// look no different from two paragraphs of the same editor. The caret
    /// should glide between paragraphs sitting next to each other — it really
    /// did travel that distance — but never between two text inputs, where it
    /// would animate out of one box, across whatever lies between, and into
    /// the other.
    pub fn enter_focus_scope(&mut self, scope: Option<DomNodeId>) {
        // A scope of None (text in no focusable at all) compares equal to
        // itself, so plain prose keeps gliding within itself.
        if self.tween.focus_scope != scope {
            self.tween.reset_text_tweens();
        }
        self.tween.focus_scope = scope;
    }

    pub fn initialize_editing(
        &mut self,
        cursor: TextCursor,
        block: TextBlock,
        contenteditable_key: u64,
    ) {
        self.multi_cursor = Some(MultiCursorState::new_with_cursor(
            cursor,
            block,
            contenteditable_key,
        ));
        // A new caret is a new selection: the document selection beside the
        // old session ends (it wins paint, copy and delete while it exists).
        // The selection-handle grab, which re-seats the session INSIDE it,
        // puts it back itself.
        self.cross_block = None;
        // The tween now tracks THIS node's caret. The previously rendered
        // geometry is kept on purpose — that is what makes the caret glide
        // from where it was to where it landed.
        //
        // Whether that glide is WANTED is decided by focus scope, not by node
        // identity, and only the tree knows the scopes: see
        // [`Self::enter_focus_scope`], which the caller invokes first and which
        // drops this geometry when the caret crosses into a different
        // focusable.
        self.tween.node = Some(block);
        self.blink.reset_blink_on_input(Instant::now());
        self.clear_preedit();
        self.mark_dirty();
    }

    /// End editing (focus left the contenteditable element).
    pub fn clear_editing(&mut self) {
        // Only ask for a repaint if there was something to erase.
        //
        // This used to mark dirty unconditionally, and it is reached on EVERY
        // focus change — including a Tab between two nodes that were never
        // editable. The manager then owed a repaint it had no pixels for, and
        // because `display_list_dirty` is a latch, one such focus move left the
        // window permanently "not idle": a permanent repaint request, on every
        // frame, for the rest of the window's life.
        //
        // Caught by the E2E non-interference gate, which saw `text_edit` move
        // on a focus-only step with the fingerprint otherwise identical —
        // cursor=none, preedit="" both before and after, and only `dirty`
        // flipping. Nothing changed, so nothing was owed.
        let had_cursor = self.multi_cursor.is_some();
        let had_blink = self.blink.is_visible
            || self.blink.last_input_time.is_some()
            || self.blink.blink_timer_active;
        // The document selection ends with the session.
        let had_document_selection = self.cross_block.take().is_some();

        self.multi_cursor = None;
        self.blink.clear();
        let had_preedit = self.clear_preedit_returning_changed();

        if had_cursor || had_blink || had_preedit || had_document_selection {
            self.mark_dirty();
        }
        // An editing session that ends takes the keyboard that was up for it down: a press on a node that takes no text ends the
        // session before the focus moves, and the focus move then finds no caret to stop (AzMeet on a phone: the Settings page
        // closed with the keyboard over the start page). A node that wants the keyboard asks for it again after this.
        if had_cursor || had_blink {
            self.request_soft_keyboard(false);
        }
    }

    // === IME preedit ===

    /// Set the IME preedit (composition) text.
    ///
    /// Also records the composition phase so the engine can emit
    /// `CompositionStart` / `CompositionUpdate`. The four desktop shells each
    /// run a real IME client and all of them funnelled into here, which is why
    /// the built-in text widgets composed correctly while the `Composition*`
    /// filters never fired: the state landed, the event never existed.
    ///
    /// Start vs. update is decided by whether a composition was already open,
    /// not by which platform callback ran — Win32 sends an explicit
    /// `WM_IME_STARTCOMPOSITION` but Wayland's `preedit_string` has no start
    /// event at all, so the shells cannot agree on the boundary and the engine
    /// has to own it.
    pub fn set_preedit(&mut self, text: String, cursor_begin: i32, cursor_end: i32) {
        let was_composing = self.preedit_text.is_some();
        self.pending_composition = Some(if was_composing {
            CompositionPhase::Update
        } else {
            CompositionPhase::Start
        });
        self.composition_text.clone_from(&text);
        self.preedit_text = if text.is_empty() { None } else { Some(text) };
        self.preedit_cursor_begin = cursor_begin;
        self.preedit_cursor_end = cursor_end;
        self.mark_dirty();
    }

    /// Record that a composition was committed, carrying the committed string.
    ///
    /// W3C defines `compositionend.data` as what was COMMITTED, not what was
    /// pending, which is why the text is passed in rather than read off the
    /// (already cleared) preedit.
    /// `set_preedit` for seat `seat_id` (9b-ii-a-i-d-ii-c); the primary's for
    /// seat 0. Empty text clears.
    pub fn set_preedit_for_seat(
        &mut self,
        seat_id: u64,
        text: String,
        cursor_begin: i32,
        cursor_end: i32,
    ) {
        if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
            self.set_preedit(text, cursor_begin, cursor_end);
            return;
        }
        let was_composing = self.seat_preedits.contains_key(&seat_id);
        if text.is_empty() {
            self.clear_preedit_for_seat(seat_id);
            return;
        }
        // The seat's composition event (9b-ii-a-i-d-ii-c-i): Start on the
        // first preedit, Update after - the primary's rule.
        self.seat_pending_compositions.insert(
            seat_id,
            SeatPendingComposition {
                phase: if was_composing {
                    CompositionPhase::Update
                } else {
                    CompositionPhase::Start
                },
                text: text.clone(),
                cursor_begin,
                cursor_end,
            },
        );
        self.seat_preedits.insert(
            seat_id,
            SeatPreedit {
                text,
                cursor_begin,
                cursor_end,
            },
        );
        self.mark_dirty();
    }

    /// `clear_preedit` for seat `seat_id`.
    pub fn clear_preedit_for_seat(&mut self, seat_id: u64) {
        if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
            self.clear_preedit();
        } else if self.seat_preedits.remove(&seat_id).is_some() {
            // A composition that vanished without a commit ENDS with empty
            // text - a cancel, as for the primary (9b-ii-a-i-d-ii-c-i) -
            // unless a phase is already waiting from this pass.
            self.seat_pending_compositions
                .entry(seat_id)
                .or_insert(SeatPendingComposition {
                    phase: CompositionPhase::End,
                    text: String::new(),
                    cursor_begin: 0,
                    cursor_end: 0,
                });
            self.mark_dirty();
        }
    }

    /// Drain the other seats' composition phases after the pass that
    /// emitted them (9b-ii-a-i-d-ii-c-i), as `take_pending_composition`
    /// does for the primary's.
    pub fn take_pending_seat_compositions(&mut self) -> BTreeMap<u64, SeatPendingComposition> {
        core::mem::take(&mut self.seat_pending_compositions)
    }

    /// Seat `seat_id`'s composition, if one is in progress.
    #[must_use]
    pub fn seat_preedit(&self, seat_id: u64) -> Option<&SeatPreedit> {
        self.seat_preedits.get(&seat_id)
    }

    /// `commit_composition` for seat `seat_id`: ends its preedit and queues
    /// its `CompositionEnd` with the committed text (9b-ii-a-i-d-ii-c-i).
    pub fn commit_composition_for_seat(&mut self, seat_id: u64, committed: String) {
        if seat_id == azul_core::window::PRIMARY_POINTER_SEAT {
            self.commit_composition(committed);
        } else {
            // `CompositionEnd` carries the COMMITTED text (W3C), whether or
            // not a preedit was pending.
            self.seat_pending_compositions.insert(
                seat_id,
                SeatPendingComposition {
                    phase: CompositionPhase::End,
                    text: committed,
                    cursor_begin: 0,
                    cursor_end: 0,
                },
            );
            self.seat_preedits.remove(&seat_id);
            self.mark_dirty();
        }
    }

    pub fn commit_composition(&mut self, committed: String) {
        self.pending_composition = Some(CompositionPhase::End);
        self.composition_text = committed;
        self.clear_preedit();
    }

    /// Request that the on-screen keyboard be shown or hidden.
    ///
    /// A REQUEST, not a state: only the OS knows whether a keyboard is
    /// actually up (a hardware keyboard suppresses it, the user can dismiss
    /// it), so this records intent and the shell reconciles. Desktop shells
    /// ignore it entirely.
    /// # LAST WRITER WINS, and that is the whole ordering rule (10a-iv)
    ///
    /// TWO writers share this queue: the focus-driven raise the shell issues
    /// when an editable gains focus, and the app's own
    /// `CallbackInfo::request_soft_keyboard`. They used to be separate paths -
    /// the shell called the platform directly while the app's request was
    /// drained per platform - so two writers hit one piece of OS state with no
    /// ordering between them, and an app that focused a field and then asked
    /// for the keyboard to stay down raced its own request.
    ///
    /// One queue makes the order defined: a callback runs AFTER the focus
    /// change that triggered it, so the app's call is an override of the focus
    /// default rather than a coin flip.
    /// # LAST WRITER WINS, and that is the whole ordering rule (10a-iv)
    ///
    /// TWO writers share this queue: the focus-driven raise the shell issues
    /// when an editable gains focus, and the app's own
    /// `CallbackInfo::request_soft_keyboard`. They used to be separate paths -
    /// the shell called the platform directly while the app's request was
    /// drained per platform - so two writers hit one piece of OS state with no
    /// ordering between them, and an app that focused a field and then asked
    /// for the keyboard to stay down raced its own request.
    ///
    /// One queue makes the order defined: a callback runs AFTER the focus
    /// change that triggered it, so the app's call is an override of the focus
    /// default rather than a coin flip.
    pub const fn request_soft_keyboard(&mut self, visible: bool) {
        self.pending_soft_keyboard = Some(visible);
    }

    /// Drain the on-screen keyboard request, if one was made this pass.
    pub const fn take_soft_keyboard_request(&mut self) -> Option<bool> {
        self.pending_soft_keyboard.take()
    }

    /// Record what `node` contained at the moment it gained focus.
    ///
    /// Called for every node that receives focus, editable or not: whether it
    /// was editable is not knowable here, and a snapshot of a non-editable
    /// node simply never gets compared.
    pub fn snapshot_value_at_focus(&mut self, node: DomNodeId, value: String) {
        self.value_at_focus = Some((node, value));
    }

    /// Whether `node`'s value differs from what it held when it gained focus.
    ///
    /// `None` means the question cannot be answered - no snapshot, or one
    /// belonging to a DIFFERENT node - and the caller must not emit `Change`
    /// on a guess. That case is reachable: focus can be set programmatically
    /// before any snapshot exists.
    #[must_use]
    pub fn value_changed_since_focus(&self, node: DomNodeId, current: &str) -> Option<bool> {
        match &self.value_at_focus {
            Some((snapshot_node, snapshot)) if *snapshot_node == node => {
                Some(snapshot.as_str() != current)
            }
            _ => None,
        }
    }

    /// Drop the snapshot, once the node it belongs to has lost focus.
    pub fn clear_value_at_focus(&mut self) {
        self.value_at_focus = None;
    }

    /// Take the pending composition phase, if any. Drained once per pass by
    /// the event-determination path.
    pub fn take_pending_composition(&mut self) -> Option<(CompositionPhase, String)> {
        self.pending_composition
            .take()
            .map(|phase| (phase, core::mem::take(&mut self.composition_text)))
    }

    /// Clear the IME preedit text (composition ended or cancelled).
    pub fn clear_preedit(&mut self) {
        let _ = self.clear_preedit_returning_changed();
    }

    /// Clear the preedit, reporting whether anything was actually cleared.
    ///
    /// Split out so `clear_editing` can decide whether a repaint is owed
    /// without marking dirty twice — and so clearing an ALREADY-clear preedit
    /// costs nothing, which is the common case on a focus change.
    fn clear_preedit_returning_changed(&mut self) -> bool {
        let changed = self.preedit_text.is_some()
            || self.preedit_cursor_begin != -1
            || self.preedit_cursor_end != -1;
        if !changed {
            return false;
        }
        // A cancelled composition still ENDS. Recording the phase here rather
        // than at each call site means every shell's cancel path — macOS
        // `unmarkText`, Wayland's empty preedit, Win32 `WM_IME_ENDCOMPOSITION`,
        // focus loss — fires `CompositionEnd` without four separate edits, and
        // an app that opened a composition overlay always gets told to close
        // it. `commit_composition` runs first and has already set the phase
        // plus the committed text, so it is not clobbered here; a cancel
        // carries no text, which is the difference an app reads.
        if self.preedit_text.is_some() && self.pending_composition.is_none() {
            self.pending_composition = Some(CompositionPhase::End);
            self.composition_text = String::new();
        }
        self.preedit_text = None;
        self.preedit_cursor_begin = -1;
        self.preedit_cursor_end = -1;
        self.mark_dirty();
        true
    }

    // === Convenience for building cursor_locations ===

    /// Build the Vec of cursor locations for `LayoutContext`.
    ///
    /// Returns all cursor positions from `MultiCursorState`, or empty if not editing.
    #[must_use]
    pub fn build_cursor_locations(&self) -> Vec<CursorLocation> {
        let mut out: Vec<CursorLocation> = Vec::new();
        if let Some(ref mc) = self.multi_cursor {
            // A selection across blocks is a range wherever the session's own
            // caret was left: it stood inside the highlight.
            let across_blocks = self.cross_block.is_some();
            out.extend(mc.selections.iter().map(|s| {
                let (cursor, is_range) = match &s.selection {
                    Selection::Cursor(c) => (*c, false),
                    Selection::Range(r) => (r.end, r.start != r.end),
                };
                CursorLocation {
                    block: mc.block,
                    cursor,
                    owner: s.owner,
                    preedit_bytes: 0,
                    preedit_chars: 0,
                    ends_a_selection: is_range || across_blocks,
                }
            }));
        }
        // The other seats' carets (9b-ii-a-i-d-ii-a), drawn like peer carets
        // under their seat owner - in whatever block each sits in.
        for (seat, caret) in &self.seat_carets {
            let (preedit_bytes, preedit_chars) = self.seat_preedits.get(seat).map_or((0, 0), |p| {
                (p.text.len() as u32, p.text.chars().count() as u32)
            });
            out.push(CursorLocation {
                block: caret.block,
                cursor: caret.cursor,
                owner: azul_core::selection::SelectionOwner::seat(*seat),
                preedit_bytes,
                preedit_chars,
                ends_a_selection: false,
            });
        }
        out
    }

    /// The colour a participant's caret and selection are painted in (U1).
    ///
    /// `None` for an owner the app has not named, which is the answer for the
    /// LOCAL caret too: it keeps using the node's own `caret-color`, so a
    /// single-user app is unaffected by any of this.
    #[must_use]
    pub fn owner_color(&self, owner: azul_core::selection::SelectionOwner) -> Option<ColorU> {
        self.owner_colors.get(&owner).copied()
    }

    /// Name a participant's colour, or drop it with `None`.
    ///
    /// Per OWNER rather than per node, which is why this is a registry and not
    /// a CSS property: `caret-color` answers "what colour is the caret in this
    /// field", and a shared session needs "what colour is Alice" - a different
    /// axis, and one the stylesheet cannot know.
    pub fn set_owner_color(
        &mut self,
        owner: azul_core::selection::SelectionOwner,
        color: Option<ColorU>,
    ) {
        match color {
            Some(c) => {
                self.owner_colors.insert(owner, c);
            }
            None => {
                self.owner_colors.remove(&owner);
            }
        }
        self.mark_dirty();
    }

    /// Cross-block selection (spans multiple IFC roots), precomputed by
    /// `LayoutWindow::set_cross_block_selection` — the manager stores it
    /// render-ready because computing the per-IFC ranges needs layout/text
    /// access the manager does not have. Ended by every new caret
    /// ([`Self::initialize_editing`]) and by [`Self::clear_editing`]. When
    /// set, it wins over `multi_cursor` for rendering.
    pub fn set_cross_block_selection(&mut self, sel: azul_core::selection::TextSelection) {
        self.cross_block = Some(sel);
        self.display_list_dirty = true;
    }

    /// Clear the cross-block selection (single-node interactions do this;
    /// a delete or paste over it once its edit is recorded).
    pub fn clear_cross_block_selection(&mut self) {
        if self.cross_block.take().is_some() {
            self.display_list_dirty = true;
        }
    }

    /// The active cross-block selection, if any.
    #[must_use]
    pub const fn get_cross_block_selection(&self) -> Option<&azul_core::selection::TextSelection> {
        self.cross_block.as_ref()
    }

    /// Whether any text is selected: a range of the editing session, or a selection across
    /// blocks (a drag over two paragraphs, Ctrl+A over a document of several). A caret is not a
    /// selection.
    #[must_use]
    pub fn has_selected_text(&self) -> bool {
        self.cross_block.is_some()
            || self.multi_cursor.as_ref().is_some_and(|mc| {
                mc.selections
                    .iter()
                    .any(|s| matches!(&s.selection, Selection::Range(_)))
            })
    }

    /// Every range selection of the current editing session.
    ///
    /// `None` when there is no session, the session's node is detached, or the
    /// session holds only bare carets — a collapsed caret is not a selection,
    /// so there is nothing to highlight.
    ///
    /// This is the COMPLETE selection data. `select_next_occurrence` (Ctrl+D)
    /// builds sessions with several ranges on one node, and the render-facing
    /// [`Self::build_text_selections_map`] can carry only one of them (see
    /// there); anything that needs all of them reads this.
    #[must_use]
    pub fn session_selection_ranges(&self) -> Option<SessionSelectionRanges> {
        let mc = self.multi_cursor.as_ref()?;

        let mut ranges = Vec::new();
        let mut primary = None;
        for sel in &mc.selections {
            if let Selection::Range(range) = &sel.selection {
                // LOCAL ONLY (U1-a). Before the owner existed every range in
                // this list was the local session's by definition; after U1 a
                // remote participant's range landed in the same list and every
                // reader treated it as the local user's own - painted in the
                // one `::selection` colour, and copied by Ctrl+C. Other
                // participants' ranges come from
                // [`Self::remote_selection_ranges`] instead.
                if !sel.owner.is_local() {
                    continue;
                }
                if sel.id == mc.primary_id {
                    primary = Some(*range);
                }
                ranges.push(*range);
            }
        }

        // The primary selection can be a bare caret while other selections are
        // ranges (a multi-cursor click adds one; an edit can collapse the
        // primary range). The document-first range then stands in, so the
        // endpoints always describe a range that is actually painted.
        let primary = primary.or_else(|| ranges.first().copied())?;

        Some(SessionSelectionRanges {
            block: mc.block,
            ranges,
            primary,
        })
    }

    /// OTHER PARTICIPANTS' range selections on the current session's node.
    ///
    /// A separate accessor rather than a field on
    /// [`SessionSelectionRanges`], because a remote range exists independently
    /// of whether the local user has one: the ordinary collaborative case is
    /// "I have a caret, you have a selection", and that case returns `None`
    /// from the local accessor by design - a bare caret is not a selection.
    /// Hanging the remote ranges off the local result would have made
    /// everybody else's highlight disappear the moment the local user
    /// collapsed their own.
    ///
    /// `None` when there is no session or its node is detached; empty is
    /// reported as `None` too, so a single-user app never allocates.
    #[must_use]
    pub fn remote_selection_ranges(&self) -> Option<RemoteSelectionRanges> {
        let mc = self.multi_cursor.as_ref()?;

        let mut ranges = Vec::new();
        let mut local_cursor = None;
        for sel in &mc.selections {
            if sel.owner.is_local() {
                // The local caret stands in for the anchor/focus of a
                // remote-only paint, so remember it here rather than walking
                // the list twice.
                if local_cursor.is_none() {
                    local_cursor = Some(match &sel.selection {
                        Selection::Cursor(c) => *c,
                        Selection::Range(r) => r.end,
                    });
                }
                continue;
            }
            if let Selection::Range(range) = &sel.selection {
                ranges.push((sel.owner, *range));
            }
        }

        if ranges.is_empty() {
            return None;
        }

        Some(RemoteSelectionRanges {
            block: mc.block,
            ranges,
            local_cursor,
        })
    }

    /// Build a `TextSelection` map for the display list's `paint_selections`.
    ///
    /// Extracts Range selections from `MultiCursorState` into the format that
    /// `LayoutContext.text_selections` expects: `BTreeMap<DomId, TextSelection>`.
    /// The `affected_blocks` map uses the session's text block as key.
    ///
    /// `anchor`, `focus` and `is_forward` all describe the SAME range — the
    /// session's primary, which is also one of the ranges in `affected_blocks`.
    /// They used to disagree: the endpoints came from the first range,
    /// `affected_nodes` kept the last (each insert overwrote the same key), and
    /// `is_forward` was hard-coded.
    ///
    /// `affected_blocks` carries EVERY range of the session under the one block
    /// key, so a multi-range (Ctrl+D) session paints all of its occurrences and
    /// not just the primary one.
    #[must_use]
    pub fn build_text_selections_map(
        &self,
    ) -> BTreeMap<DomId, azul_core::selection::TextSelection> {
        let mut map = self.build_primary_text_selections_map();
        self.fold_seat_selections(&mut map);
        self.fold_text_marks(&mut map);
        map
    }

    /// The other seats' SELECTIONS (an anchored seat caret, 9b-ii-a-i-d-ii-a)
    /// into the map the display list paints, as remote ranges under the
    /// seat's owner - so they take the seat's tint like a peer's. A dom
    /// with no primary selection gets a collapsed entry to hang them on.
    fn fold_seat_selections(&self, map: &mut BTreeMap<DomId, azul_core::selection::TextSelection>) {
        use azul_core::selection::{SelectionOwner, TextSelection};
        for (seat, caret) in &self.seat_carets {
            let Selection::Range(range) = caret.selection() else {
                continue;
            };
            let owner = SelectionOwner::seat(*seat);
            let entry = map
                .entry(caret.block.dom())
                .or_insert_with(|| TextSelection::new_collapsed(caret.block, caret.cursor));
            entry
                .remote_ranges
                .entry(caret.block)
                .or_default()
                .push((owner, range));
        }
    }

    fn build_primary_text_selections_map(
        &self,
    ) -> BTreeMap<DomId, azul_core::selection::TextSelection> {
        if let Some(cb) = &self.cross_block {
            let mut map = BTreeMap::new();
            map.insert(cb.dom_id, cb.clone());
            return map;
        }
        use azul_core::selection::{SelectionAnchor, SelectionFocus, TextSelection};

        let mut map = BTreeMap::new();
        let remote = self.remote_selection_ranges();
        let Some(session) = self.session_selection_ranges() else {
            // NO LOCAL RANGE, but somebody else may still have one - the usual
            // collaborative case, since the local user having a bare caret is
            // the default state. Paint a collapsed selection at the local
            // caret carrying the remote ranges: `is_collapsed` is then true,
            // so the local highlight path draws nothing while the remote one
            // still runs.
            if let Some(remote) = remote {
                // A collapsed pair still has to name a cursor. With no
                // local caret to name (defensive - a session always has one)
                // the first remote range's start stands in: anchor and focus
                // are equal either way, so nothing local is painted from it.
                let cursor = remote
                    .local_cursor
                    .unwrap_or_else(|| remote.ranges[0].1.start);
                let mut sel = TextSelection::new_collapsed(remote.block, cursor);
                sel.remote_ranges.insert(remote.block, remote.ranges);
                map.insert(remote.block.dom(), sel);
            }
            return map;
        };
        let range = session.primary;

        let mut affected_blocks = BTreeMap::new();
        affected_blocks.insert(session.block, session.ranges);
        let mut remote_ranges = BTreeMap::new();
        if let Some(remote) = remote {
            remote_ranges.insert(remote.block, remote.ranges);
        }

        map.insert(
            session.block.dom(),
            TextSelection {
                dom_id: session.block.dom(),
                anchor: SelectionAnchor {
                    block: session.block,
                    cursor: range.start,
                },
                focus: SelectionFocus {
                    block: session.block,
                    cursor: range.end,
                },
                affected_blocks,
                remote_ranges,
                marks: BTreeMap::new(),
                is_forward: range_is_forward(&range),
            },
        );

        map
    }
}

impl crate::managers::NodeIdRemap for TextEditManager {
    /// Remap every node-keyed piece of editing state onto the rebuilt DOM: the
    /// multi-cursor session, the caret/selection tween geometry, the
    /// cross-block selection, and the queued edit notifications.
    ///
    /// `MultiCursorState::remap_node_ids` clears the selections when the edited
    /// node is gone; here we additionally drop the whole editing session, since a
    /// cursor whose IFC root no longer exists is not an editing session.
    fn remap_node_ids(&mut self, dom: DomId, map: &crate::managers::NodeIdMap) {
        self.remap_text_marks(dom, map);
        // The other seats' carets (9b-ii-a-i-d-ii): follow the node and the
        // block, drop on an unmounted one - the same rule as the primary's
        // below.
        self.seat_carets.retain(|_, caret| {
            if caret.node.dom != dom {
                return true;
            }
            let (Some(node), Some(block)) = (
                map.resolve_dom_node_id(dom, caret.node),
                caret.block.remap(|old| map.resolve(old)),
            ) else {
                return false;
            };
            caret.node = node;
            caret.block = block;
            true
        });

        // The tween's caret/selection geometry belongs to the session's block.
        // Resolve that anchor BEFORE the session below can be dropped — and
        // fall back to the session for state that was installed by writing
        // `multi_cursor` directly (which cannot set the anchor), so a stale
        // `None` heals itself here instead of leaving the geometry orphaned.
        let tween_block = self
            .tween
            .node
            .or_else(|| self.multi_cursor.as_ref().map(|mc| mc.block));

        if let Some(ref mut mc) = self.multi_cursor {
            if mc.block.dom() == dom {
                let unmounted = mc.block.remap(|old| map.resolve(old)).is_none();
                if unmounted {
                    self.multi_cursor = None;
                    self.preedit_text = None;
                    self.preedit_cursor_begin = -1;
                    self.preedit_cursor_end = -1;
                    self.display_list_dirty = true;
                } else {
                    mc.remap_node_ids(dom, map.as_btree_map());
                }
            }
        }

        // A format chosen at the caret is for what is typed next, also when the page is built again in
        // between (a ribbon that shows the button pressed).
        self.typing_style = self.typing_style.and_then(|style| {
            let block = if style.block.dom() == dom { style.block.remap(|n| map.resolve(n))? } else { style.block };
            Some(TypingStyle { block, ..style })
        });

        // The tween follows its node, and dies with it: `last_caret` /
        // `last_selection` describe a rectangle that belonged to a node which
        // is now gone, and the next display-list pass would glide the caret
        // out of it across the screen.
        if let Some(old) = tween_block {
            let remapped = if old.dom() == dom {
                old.remap(|n| map.resolve(n))
            } else {
                Some(old)
            };
            match remapped {
                Some(new_block) => self.tween.node = Some(new_block),
                None => self.tween.reset_text_tweens(),
            }
        }

        // A cross-block selection is render-ready geometry keyed by text
        // blocks. Unremapped, it paints a highlight over whichever nodes
        // inherited those indices.
        if self.cross_block.as_ref().is_some_and(|cb| cb.dom_id == dom) {
            self.remap_cross_block_selection(map);
        }

        // Queued `Input` notifications name the host they belong to; a host
        // that was unmounted has no event to dispatch, and keeping the id
        // would dispatch it at the node that took its place.
        self.pending_edit_notifications.retain_mut(|node| {
            match map.resolve_dom_node_id(dom, *node) {
                Some(new_id) => {
                    *node = new_id;
                    true
                }
                None => false,
            }
        });
        // Same for the post-commit `TextChanged` queue: a text node that the
        // rebuild unmounted (the Enter split moves its text into a new leaf)
        // has nothing to report; the surviving one is renamed in place.
        self.pending_text_changed
            .retain_mut(|node| match map.resolve_dom_node_id(dom, *node) {
                Some(new_id) => {
                    *node = new_id;
                    true
                }
                None => false,
            });
    }
}

impl TextEditManager {
    /// Rewrite the cross-block selection's text blocks for the rebuilt DOM.
    ///
    /// The selection is dropped outright when either endpoint's block is gone:
    /// a band whose anchor or focus no longer exists has no endpoints to paint
    /// between. Interior blocks that were unmounted are dropped individually.
    fn remap_cross_block_selection(&mut self, map: &crate::managers::NodeIdMap) {
        let Some(ref mut cb) = self.cross_block else {
            return;
        };
        let (Some(anchor), Some(focus)) = (
            cb.anchor.block.remap(|n| map.resolve(n)),
            cb.focus.block.remap(|n| map.resolve(n)),
        ) else {
            self.cross_block = None;
            self.display_list_dirty = true;
            return;
        };
        let mut changed = anchor != cb.anchor.block || focus != cb.focus.block;
        cb.anchor.block = anchor;
        cb.focus.block = focus;

        let before: Vec<TextBlock> = cb.affected_blocks.keys().copied().collect();
        cb.affected_blocks = core::mem::take(&mut cb.affected_blocks)
            .into_iter()
            .filter_map(|(block, ranges)| block.remap(|n| map.resolve(n)).map(|new| (new, ranges)))
            .collect();
        changed |= !cb.affected_blocks.keys().copied().eq(before);

        // Only owe a repaint when the painted band actually moved:
        // `display_list_dirty` is a latch, and a rebuild that renumbered
        // nothing has no pixels to redraw (see `clear_editing`).
        if changed {
            self.display_list_dirty = true;
        }
    }
}

// ============================================================================
// AUTOTEST: adversarial tests for `BlinkState` + `TextEditManager`
// ============================================================================
#[cfg(test)]
mod autotest_generated {
    use super::*;

    /// The old `(DomId, NodeId, TextCursor)` shape, for tests written before
    /// `CursorLocation` gained its owner (U1). Keeping them comparing the
    /// three fields they were written about is better than rewriting each
    /// assertion around a field they say nothing about.
    fn locs_as_triples(m: &TextEditManager) -> Vec<(DomId, NodeId, TextCursor)> {
        m.build_cursor_locations()
            .into_iter()
            .map(|l| (l.block.dom(), l.block.first_node(), l.cursor))
            .collect()
    }

    /// THE ORDERING RULE (10a-iv). Two writers share one queue - the shell's
    /// focus-driven raise and the app's explicit request - and the app must be
    /// able to override, because a callback runs after the focus change that
    /// triggered it.
    #[test]
    fn the_last_soft_keyboard_request_in_a_pass_wins() {
        let mut m = TextEditManager::new();
        assert_eq!(m.take_soft_keyboard_request(), None, "nothing asked yet");

        // Focus raises it, then the app says no in its callback.
        m.request_soft_keyboard(true);
        m.request_soft_keyboard(false);
        assert_eq!(
            m.take_soft_keyboard_request(),
            Some(false),
            "the app's later call must override the focus default"
        );
        assert_eq!(
            m.take_soft_keyboard_request(),
            None,
            "a drained request must not fire twice - one raise per pass"
        );

        // And the other way round.
        m.request_soft_keyboard(false);
        m.request_soft_keyboard(true);
        assert_eq!(m.take_soft_keyboard_request(), Some(true));
    }

    use azul_core::{
        selection::{
            CursorAffinity, GraphemeClusterId, IdentifiedSelection, SelectionId, SelectionRange,
        },
        task::{Duration, SystemTick, SystemTimeDiff},
    };

    use super::*;
    use azul_core::{selection::TextBlockKey, styled_dom::NodeHierarchyItemId};
    use crate::managers::{NodeIdMap, NodeIdRemap};

    const DOM0: DomId = DomId { inner: 0 };
    const DOM1: DomId = DomId { inner: 1 };
    /// A `DomId` at the very top of the `usize` range — nothing indexes with it,
    /// so it must be carried through unchanged like any other id.
    const DOM_MAX: DomId = DomId { inner: usize::MAX };

    /// `NodeHierarchyItemId` stores nodes 1-based (`from_crate_internal` computes
    /// `index + 1`), so the largest node index that can survive a round-trip
    /// through a `DomNodeId` is `usize::MAX - 1`. `NodeId::new(usize::MAX)` is not
    /// representable and is deliberately never fed to `initialize_editing`.
    const MAX_ENCODABLE_NODE: usize = usize::MAX - 1;

    fn cursor(run: u32, byte: u32) -> TextCursor {
        TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: run,
                start_byte_in_run: byte,
            },
            affinity: CursorAffinity::Leading,
        }
    }

    fn range(from: TextCursor, to: TextCursor) -> SelectionRange {
        SelectionRange {
            start: from,
            end: to,
        }
    }

    fn dom_node(dom: DomId, node: Option<NodeId>) -> DomNodeId {
        DomNodeId {
            dom,
            node: NodeHierarchyItemId::from_crate_internal(node),
        }
    }

    /// The text block of element `node` in `dom`, standing in for the
    /// layout's resolver.
    fn blk(dom: DomId, node: NodeId) -> TextBlock {
        TextBlock::from_resolved(dom, TextBlockKey::Element(node))
    }

    /// Build a `MultiCursorState` with an arbitrary selection list, bypassing
    /// `add_cursor`/`add_selection` (which sort + merge) so the exact ordering
    /// under test is preserved.
    fn multi_cursor_with(
        block: TextBlock,
        selections: Vec<Selection>,
        key: u64,
    ) -> MultiCursorState {
        let identified: Vec<IdentifiedSelection> = selections
            .into_iter()
            .map(|selection| IdentifiedSelection {
                id: SelectionId::new(),
                selection,
                owner: azul_core::selection::SelectionOwner::LOCAL,
            })
            .collect();
        let primary_id = identified.last().map_or_else(SelectionId::new, |s| s.id);
        MultiCursorState {
            selections: identified,
            primary_id,
            block,
            contenteditable_key: key,
        }
    }

    /// `base + ms`, using the engine's own saturating instant arithmetic.
    fn plus_ms(base: &Instant, ms: u64) -> Instant {
        base.add_optional_duration(Some(&Duration::System(SystemTimeDiff::from_millis(ms))))
    }

    // ------------------------------------------------------------------
    // BlinkState
    // ------------------------------------------------------------------

    #[test]
    fn autotest_blink_new_invariants() {
        let b = BlinkState::new();
        assert!(!b.is_visible, "a fresh BlinkState starts hidden");
        assert!(b.last_input_time.is_none());
        assert!(!b.is_blink_timer_active());
        assert!(!b.blink_timer_active);
        // The default interval is the wall-clock one, so every existing caller
        // that never sets an interval keeps the 530ms behaviour it had.
        assert_eq!(b.blink_interval, CURSOR_BLINK_INTERVAL);
        assert_eq!(
            b.blink_interval,
            Duration::from_millis(CURSOR_BLINK_INTERVAL_MS)
        );
        // No input has ever been recorded, so blinking is allowed immediately.
        assert!(b.should_blink(&Instant::now()));
    }

    #[test]
    fn autotest_blink_toggle_visibility_alternates_and_returns_new_state() {
        let mut b = BlinkState::new();
        assert!(b.toggle_visibility(), "first toggle turns the caret on");
        assert!(b.is_visible);
        assert!(!b.toggle_visibility(), "second toggle turns it back off");
        assert!(!b.is_visible);

        // 1000 toggles: the return value must always equal the new field value,
        // and parity must be exactly preserved (no drift, no panic).
        let mut expected = false;
        for _ in 0..1000 {
            expected = !expected;
            let returned = b.toggle_visibility();
            assert_eq!(returned, expected);
            assert_eq!(b.is_visible, expected);
        }
        assert!(
            !b.is_visible,
            "an even number of toggles restores the state"
        );
    }

    #[test]
    fn autotest_blink_set_visibility_is_idempotent_and_orthogonal() {
        let mut b = BlinkState::new();
        b.set_blink_timer_active(true);

        b.set_visibility(true);
        b.set_visibility(true);
        assert!(b.is_visible);
        assert!(
            b.is_blink_timer_active(),
            "visibility must not disturb the timer flag"
        );

        b.set_visibility(false);
        b.set_visibility(false);
        assert!(!b.is_visible);
        assert!(b.is_blink_timer_active());
    }

    #[test]
    fn autotest_blink_timer_active_true_false_and_idempotent() {
        let mut b = BlinkState::new();
        assert!(!b.is_blink_timer_active(), "known-false: default state");

        b.set_blink_timer_active(true);
        assert!(b.is_blink_timer_active(), "known-true: after activation");
        b.set_blink_timer_active(true);
        assert!(b.is_blink_timer_active(), "re-activation is idempotent");

        b.set_blink_timer_active(false);
        assert!(!b.is_blink_timer_active());
        b.set_blink_timer_active(false);
        assert!(!b.is_blink_timer_active(), "re-deactivation is idempotent");

        // The timer flag never leaks into visibility.
        assert!(!b.is_visible);
    }

    #[test]
    fn autotest_blink_reset_on_input_forces_solid_caret() {
        let mut b = BlinkState::new();
        b.set_blink_timer_active(true);
        b.set_visibility(false);

        let now = Instant::now();
        b.reset_blink_on_input(now.clone());

        assert!(b.is_visible, "typing must show a solid caret");
        assert_eq!(b.last_input_time.as_ref(), Some(&now));
        assert!(
            b.is_blink_timer_active(),
            "reset_blink_on_input must not stop the timer"
        );
        // Immediately after input, the blink interval has not elapsed.
        assert!(!b.should_blink(&now));
    }

    #[test]
    fn autotest_blink_reset_on_input_repeated_keeps_latest_timestamp() {
        let mut b = BlinkState::new();
        let base = Instant::now();

        // Simulate a fast typist: 500 keystrokes, 1ms apart.
        for i in 0..500u64 {
            b.reset_blink_on_input(plus_ms(&base, i));
            assert!(b.is_visible, "the caret stays solid throughout typing");
        }

        let last = plus_ms(&base, 499);
        assert_eq!(b.last_input_time.as_ref(), Some(&last));
        // The whole burst spans 499ms < 530ms, so blinking has still not resumed.
        assert!(!b.should_blink(&last));
    }

    #[test]
    fn autotest_blink_should_blink_without_input_is_true() {
        let b = BlinkState::new();
        let now = Instant::now();
        assert!(b.should_blink(&now));
        // Also true for an instant far in the past — no input means no gate at all.
        assert!(b.should_blink(&Instant::Tick(SystemTick::new(0))));
    }

    #[test]
    fn autotest_blink_should_blink_interval_boundary_is_strict() {
        let base = Instant::now();
        let mut b = BlinkState::new();
        b.reset_blink_on_input(base.clone());

        assert!(
            !b.should_blink(&base),
            "zero elapsed time must not restart the blink"
        );
        assert!(
            !b.should_blink(&plus_ms(&base, CURSOR_BLINK_INTERVAL_MS - 1)),
            "one millisecond before the interval: still solid"
        );
        assert!(
            !b.should_blink(&plus_ms(&base, CURSOR_BLINK_INTERVAL_MS)),
            "exactly at the interval: the comparison is strictly greater-than"
        );
        assert!(
            b.should_blink(&plus_ms(&base, CURSOR_BLINK_INTERVAL_MS + 1)),
            "one millisecond past the interval: blinking resumes"
        );
        // Far past the interval (one day) — no overflow, still blinking.
        assert!(b.should_blink(&plus_ms(&base, 86_400_000)));
    }

    #[test]
    fn autotest_blink_should_blink_reversed_clock_saturates_to_false() {
        // `now` is *earlier* than the recorded input (clock skew / reordered
        // events). `Instant::duration_since` saturates to zero rather than
        // panicking, so the caret stays solid instead of the call blowing up.
        let base = Instant::now();
        let mut b = BlinkState::new();
        b.reset_blink_on_input(plus_ms(&base, 10_000));

        assert!(!b.should_blink(&base));
        assert!(b.is_visible);
    }

    #[test]
    fn autotest_blink_should_blink_mismatched_instant_kinds_are_deterministic() {
        // A Tick instant compared against a System instant has no meaningful
        // span: the two counters have no common origin, so `duration_since`
        // saturates to `Duration::Tick(0)` and nothing is ever "elapsed".
        // (This is about mismatched INSTANTS, which really are incomparable —
        // unlike mismatched DURATIONS, which are just two units of the same
        // thing and now convert.)
        let mut b = BlinkState::new();
        b.reset_blink_on_input(Instant::now());
        let tick_now = Instant::Tick(SystemTick::new(u64::MAX));
        assert_eq!(b.should_blink(&tick_now), b.should_blink(&tick_now));
        assert!(!b.should_blink(&tick_now));
    }

    /// A tick-only clock (no_std, or any clockless build) MUST resume blinking.
    ///
    /// Both endpoints are Tick, so the elapsed span is a `Duration::Tick`, which
    /// is compared against the wall-clock-typed blink interval on a canonical
    /// scale. Before that comparison was unit-aware, the answer was `false`
    /// forever and the caret on a clockless build simply never blinked again.
    #[test]
    fn autotest_blink_a_tick_only_clock_resumes_blinking_at_the_exact_frame() {
        let mut t = BlinkState::new();
        t.reset_blink_on_input(Instant::Tick(SystemTick::new(0)));

        // 530ms is 31.8 frames at 60Hz, so frame 31 is early and frame 32 blinks.
        assert!(!t.should_blink(&Instant::Tick(SystemTick::new(31))));
        assert!(t.should_blink(&Instant::Tick(SystemTick::new(32))));
        assert!(t.should_blink(&Instant::Tick(SystemTick::new(u64::MAX))));
    }

    /// The whole point of the `t` unit: a blink interval expressed in FRAMES
    /// flips on exactly the Nth frame — frame N-1 is solid, frame N blinks.
    /// There is no rounding, no clock, and nothing for a slow machine to shift.
    #[test]
    fn autotest_blink_a_tick_interval_flips_on_exactly_the_nth_frame() {
        let mut b = BlinkState::new();
        b.set_blink_interval(Duration::from_ticks(5));
        b.reset_blink_on_input(Instant::Tick(SystemTick::new(100)));

        for frame in 100..=105 {
            assert!(
                !b.should_blink(&Instant::Tick(SystemTick::new(frame))),
                "frame {frame} is within 5 frames of the input and must stay solid"
            );
        }
        assert!(
            b.should_blink(&Instant::Tick(SystemTick::new(106))),
            "frame 106 is strictly more than 5 frames past the input"
        );
    }

    /// The same tick interval, driven off a WALL-CLOCK instant: 5 frames is
    /// 83.33ms, so 83ms is solid and 84ms blinks. A `5t` stylesheet value
    /// therefore behaves identically on a desktop shell and on a clockless one.
    #[test]
    fn autotest_blink_a_tick_interval_converts_on_a_wall_clock_instant() {
        let base = Instant::now();
        let mut b = BlinkState::new();
        b.set_blink_interval(Duration::from_ticks(5));
        b.reset_blink_on_input(base.clone());

        assert!(!b.should_blink(&plus_ms(&base, 83)));
        assert!(b.should_blink(&plus_ms(&base, 84)));
    }

    /// The refocus predicate: a running blink timer holds the interval it was
    /// BUILT with, so the only safe trigger for rebuilding it is "the value
    /// actually changed". Same value ⇒ false (never restart the blink phase for
    /// nothing); different value — including a different UNIT — ⇒ true.
    #[test]
    fn autotest_blink_adopt_interval_reports_only_real_changes() {
        let mut b = BlinkState::new();

        assert!(
            !b.adopt_blink_interval(CURSOR_BLINK_INTERVAL),
            "the default adopted again is not a change"
        );

        assert!(b.adopt_blink_interval(Duration::from_millis(250)));
        assert_eq!(b.blink_interval, Duration::from_millis(250));
        assert!(
            !b.adopt_blink_interval(Duration::from_millis(250)),
            "idempotent: refocusing a node with the SAME duration must not restart the timer"
        );

        // 5 frames is 83.33ms, and 83ms is not 5 frames: the unit is part of
        // the value, so switching between them is a real change.
        assert!(b.adopt_blink_interval(Duration::from_ticks(5)));
        assert!(b.adopt_blink_interval(Duration::from_millis(83)));
        assert!(b.adopt_blink_interval(Duration::from_ticks(5)));
        assert_eq!(b.blink_interval, Duration::from_ticks(5));

        // `clear()` puts the default back, so the next focus on a node with an
        // explicit duration sees a change and rebuilds.
        b.clear();
        assert!(b.adopt_blink_interval(Duration::from_ticks(5)));
    }

    #[test]
    fn autotest_blink_clear_resets_every_field_and_is_idempotent() {
        let mut b = BlinkState::new();
        b.reset_blink_on_input(Instant::now());
        b.set_blink_timer_active(true);
        b.set_blink_interval(Duration::from_ticks(5));

        b.clear();
        assert!(!b.is_visible);
        assert!(b.last_input_time.is_none());
        assert!(!b.is_blink_timer_active());
        assert_eq!(
            b.blink_interval, CURSOR_BLINK_INTERVAL,
            "the previous node's caret-animation-duration must not leak to the next"
        );

        // Clearing an already-cleared state must not panic or resurrect anything.
        b.clear();
        assert!(!b.is_visible);
        assert!(b.last_input_time.is_none());
        assert!(!b.is_blink_timer_active());
        // With no last input, blinking is unblocked again.
        assert!(b.should_blink(&Instant::now()));
    }

    // ------------------------------------------------------------------
    // TextEditManager — construction / predicates / getters
    // ------------------------------------------------------------------

    #[test]
    fn autotest_manager_new_invariants() {
        let m = TextEditManager::new();
        assert!(m.multi_cursor.is_none());
        assert!(!m.has_active_editing());
        assert!(m.get_editing_dom_id().is_none());
        assert!(m.get_editing_node_id().is_none());
        assert!(m.get_primary_cursor().is_none());
        assert!(!m.should_draw_cursor());
        assert!(m.preedit_text.is_none());
        assert_eq!(m.preedit_cursor_begin, -1, "-1 is the 'unset' IME sentinel");
        assert_eq!(m.preedit_cursor_end, -1);
        assert!(!m.display_list_dirty, "a fresh manager owes no repaint");
        assert!(m.build_cursor_locations().is_empty());
        assert!(m.build_text_selections_map().is_empty());
        assert_eq!(m, TextEditManager::default());
    }

    #[test]
    fn autotest_manager_mark_dirty_is_sticky() {
        let mut m = TextEditManager::new();
        m.mark_dirty();
        assert!(m.display_list_dirty);
        m.mark_dirty();
        assert!(m.display_list_dirty, "marking twice must not toggle it off");
    }

    #[test]
    fn autotest_manager_partial_eq_ignores_transient_state() {
        // Documented contract: only `multi_cursor` participates in equality.
        let mut a = TextEditManager::new();
        let mut b = TextEditManager::new();
        assert_eq!(a, b);

        a.set_preedit("か".to_string(), 0, 3);
        a.blink.set_visibility(true);
        a.mark_dirty();
        assert_eq!(a, b, "preedit / blink / dirty are transient visual state");

        b.initialize_editing(cursor(0, 0), blk(DOM0, NodeId::ZERO), 1);
        assert_ne!(a, b, "a live editing session is not equal to no session");
    }

    // ------------------------------------------------------------------
    // TextEditManager — initialize_editing (numeric edges)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_initialize_editing_at_zero() {
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 0), blk(DOM0, NodeId::ZERO), 0);

        assert!(m.has_active_editing());
        assert_eq!(m.get_editing_dom_id(), Some(DOM0));
        assert_eq!(
            m.get_editing_node_id(),
            Some(NodeId::ZERO),
            "node index 0 must not be confused with the 'no node' encoding"
        );
        assert_eq!(m.get_primary_cursor(), Some(cursor(0, 0)));
        assert_eq!(
            m.multi_cursor.as_ref().map(|mc| mc.contenteditable_key),
            Some(0)
        );
        assert!(m.blink.is_visible);
        // The caret is SOLID for the first half-period after focus, so the blink
        // phase must be ANCHORED here. `None` would mean "no input ever", for
        // which `should_blink` is true immediately and the timer's first tick
        // hides the caret the user just placed. See `initialize_editing`.
        let anchored = m
            .blink
            .last_input_time
            .as_ref()
            .expect("initialize_editing must anchor the blink phase, not clear it");
        assert!(
            !m.blink.should_blink(anchored),
            "at the instant of focus, zero time has elapsed — blinking must not be allowed yet"
        );
        assert!(m.should_draw_cursor());
        assert!(m.display_list_dirty);
        {
            let locs = m.build_cursor_locations();
            assert_eq!(locs.len(), 1);
            assert_eq!(locs[0].block, blk(DOM0, NodeId::ZERO));
            assert_eq!(locs[0].cursor, cursor(0, 0));
            assert!(locs[0].owner.is_local());
        }
    }

    #[test]
    fn autotest_initialize_editing_at_integer_extremes() {
        // Max representable node index, max DomId, max contenteditable key, and a
        // cursor at the top of the u32 grapheme-coordinate space.
        let node = NodeId::new(MAX_ENCODABLE_NODE);
        let extreme_cursor = TextCursor {
            cluster_id: GraphemeClusterId {
                source_run: u32::MAX,
                start_byte_in_run: u32::MAX,
            },
            affinity: CursorAffinity::Trailing,
        };

        let mut m = TextEditManager::new();
        m.initialize_editing(extreme_cursor, blk(DOM_MAX, node), u64::MAX);

        assert_eq!(m.get_editing_dom_id(), Some(DOM_MAX));
        assert_eq!(
            m.get_editing_node_id(),
            Some(node),
            "usize::MAX - 1 is the largest 1-based-encodable node index"
        );
        assert_eq!(m.get_primary_cursor(), Some(extreme_cursor));
        assert_eq!(
            m.multi_cursor.as_ref().map(|mc| mc.contenteditable_key),
            Some(u64::MAX),
            "the contenteditable key is opaque — u64::MAX must survive verbatim"
        );
        assert_eq!(locs_as_triples(&m), vec![(DOM_MAX, node, extreme_cursor)]);
    }

    #[test]
    fn autotest_initialize_editing_overwrites_previous_session() {
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(1, 1), blk(DOM0, NodeId::new(7)), 111);
        m.initialize_editing(cursor(2, 2), blk(DOM1, NodeId::new(9)), 222);

        assert_eq!(m.get_editing_dom_id(), Some(DOM1));
        assert_eq!(m.get_editing_node_id(), Some(NodeId::new(9)));
        assert_eq!(m.get_primary_cursor(), Some(cursor(2, 2)));
        assert_eq!(
            m.build_cursor_locations().len(),
            1,
            "re-initializing replaces the cursor set, it does not accumulate"
        );
        assert_eq!(
            m.multi_cursor.as_ref().map(|mc| mc.contenteditable_key),
            Some(222)
        );
    }

    #[test]
    fn autotest_initialize_editing_clears_stale_preedit() {
        let mut m = TextEditManager::new();
        m.set_preedit("漢字".to_string(), 3, 6);
        m.initialize_editing(cursor(0, 0), blk(DOM0, NodeId::new(4)), 42);

        assert!(
            m.preedit_text.is_none(),
            "focusing a new element must drop the old composition"
        );
        assert_eq!(m.preedit_cursor_begin, -1);
        assert_eq!(m.preedit_cursor_end, -1);
    }

    // ------------------------------------------------------------------
    // TextEditManager — clear_editing
    // ------------------------------------------------------------------

    #[test]
    fn autotest_clear_editing_on_fresh_manager_is_safe() {
        let mut m = TextEditManager::new();
        m.clear_editing();
        m.clear_editing();

        assert!(!m.has_active_editing());
        assert!(!m.should_draw_cursor());
        assert!(m.build_cursor_locations().is_empty());
        // A fresh manager has no cursor, no blink and no preedit, so clearing it
        // erases NOTHING and owes no repaint. This assertion used to read
        // `assert!(m.display_list_dirty, "clear_editing marks dirty
        // unconditionally")` — it documented the behaviour as found rather than
        // as intended, and what it documented was a bug: `clear_editing` runs on
        // every focus change, `display_list_dirty` is a LATCH, and so one Tab
        // between two never-editable nodes left the window owing a repaint on
        // every frame for the rest of its life.
        assert!(
            !m.display_list_dirty,
            "clearing an already-clear manager must not request a repaint"
        );
    }

    #[test]
    fn the_end_of_an_editing_session_takes_the_keyboard_with_it() {
        let mut m = TextEditManager::new();
        m.clear_editing();
        assert_eq!(m.take_soft_keyboard_request(), None, "no session, nothing to take down");

        m.initialize_editing(cursor(0, 5), blk(DOM0, NodeId::new(3)), 77);
        m.blink.set_blink_timer_active(true);
        let _ = m.take_soft_keyboard_request();
        m.clear_editing();
        assert_eq!(m.take_soft_keyboard_request(), Some(false), "the keyboard that was up for the session goes down");
    }

    #[test]
    fn autotest_clear_editing_tears_down_everything() {
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 5), blk(DOM0, NodeId::new(3)), 77);
        m.set_preedit("ab".to_string(), 0, 2);
        m.blink.set_blink_timer_active(true);
        m.blink.reset_blink_on_input(Instant::now());

        m.clear_editing();

        assert!(m.multi_cursor.is_none());
        assert!(!m.has_active_editing());
        assert!(m.get_editing_dom_id().is_none());
        assert!(m.get_editing_node_id().is_none());
        assert!(m.get_primary_cursor().is_none());
        assert!(!m.should_draw_cursor());
        assert!(!m.blink.is_visible);
        assert!(!m.blink.is_blink_timer_active());
        assert!(m.blink.last_input_time.is_none());
        assert!(m.preedit_text.is_none());
        assert_eq!(m.preedit_cursor_begin, -1);
        assert_eq!(m.preedit_cursor_end, -1);
        assert!(m.display_list_dirty);
        assert!(m.build_cursor_locations().is_empty());
        assert!(m.build_text_selections_map().is_empty());
    }

    // ------------------------------------------------------------------
    // TextEditManager — IME preedit (numeric edges + unicode)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_set_preedit_zero_offsets_are_not_the_unset_sentinel() {
        let mut m = TextEditManager::new();
        m.set_preedit("a".to_string(), 0, 0);

        assert_eq!(m.preedit_text.as_deref(), Some("a"));
        assert_eq!(
            m.preedit_cursor_begin, 0,
            "0 is a valid offset and must not be coerced to the -1 sentinel"
        );
        assert_eq!(m.preedit_cursor_end, 0);
        assert!(m.display_list_dirty);
    }

    #[test]
    fn autotest_set_preedit_stores_i32_extremes_verbatim() {
        let mut m = TextEditManager::new();

        m.set_preedit("x".to_string(), i32::MIN, i32::MAX);
        assert_eq!(m.preedit_cursor_begin, i32::MIN);
        assert_eq!(m.preedit_cursor_end, i32::MAX);

        // Negative (non-sentinel) values and an inverted begin > end range are
        // stored as-is: the manager performs no arithmetic on them, so there is
        // nothing to overflow. Consumers must clamp.
        m.set_preedit("x".to_string(), -42, -7);
        assert_eq!(m.preedit_cursor_begin, -42);
        assert_eq!(m.preedit_cursor_end, -7);

        m.set_preedit("x".to_string(), 10, 2);
        assert_eq!(m.preedit_cursor_begin, 10);
        assert_eq!(m.preedit_cursor_end, 2);
    }

    #[test]
    fn autotest_set_preedit_offsets_beyond_text_length_are_not_validated() {
        // A hostile / buggy IME can report offsets far outside the string. The
        // setter must not panic and must not silently rewrite them — it stores
        // them verbatim, which is the contract callers have to defend against.
        let mut m = TextEditManager::new();
        m.set_preedit("ab".to_string(), i32::MAX, i32::MAX);

        assert_eq!(m.preedit_text.as_deref(), Some("ab"));
        assert_eq!(m.preedit_cursor_begin, i32::MAX);
        assert_eq!(m.preedit_cursor_end, i32::MAX);
    }

    #[test]
    fn autotest_set_preedit_empty_text_becomes_none_but_keeps_offsets() {
        // Documented behaviour of `set_preedit`: an empty composition string maps
        // to `None`, yet the offsets are still overwritten with whatever the IME
        // passed. The result is a `None` text with non-sentinel offsets — callers
        // must key off `preedit_text`, not off the offsets.
        let mut m = TextEditManager::new();
        m.set_preedit(String::new(), 5, 9);

        assert!(m.preedit_text.is_none());
        assert_eq!(m.preedit_cursor_begin, 5);
        assert_eq!(m.preedit_cursor_end, 9);
        assert!(m.display_list_dirty);
    }

    #[test]
    fn autotest_set_preedit_preserves_unicode_verbatim() {
        let mut m = TextEditManager::new();

        for text in [
            "こんにちは",        // CJK — the common IME case
            "👨‍👩‍👧‍👦",                // ZWJ emoji family (one grapheme, many bytes)
            "e\u{0301}\u{0327}", // combining acute + cedilla
            "مرحبا",             // RTL
            "a\u{0000}b",        // interior NUL
            "\u{FEFF}bom",       // byte-order mark
            "🇩🇪🇯🇵",              // regional-indicator flags
        ] {
            m.set_preedit(text.to_string(), 0, 1);
            assert_eq!(
                m.preedit_text.as_deref(),
                Some(text),
                "preedit text must round-trip byte-for-byte"
            );
        }
    }

    #[test]
    fn autotest_set_preedit_huge_text_does_not_panic() {
        let huge = "あ".repeat(100_000); // 300_000 bytes
        let mut m = TextEditManager::new();
        m.set_preedit(huge.clone(), 0, 299_999);

        assert_eq!(m.preedit_text.as_deref(), Some(huge.as_str()));
        assert_eq!(m.preedit_text.as_ref().map(String::len), Some(300_000));
    }

    #[test]
    fn autotest_clear_preedit_is_idempotent_and_marks_dirty() {
        let mut m = TextEditManager::new();
        m.set_preedit("ば".to_string(), 0, 3);

        m.clear_preedit();
        assert!(m.preedit_text.is_none());
        assert_eq!(m.preedit_cursor_begin, -1);
        assert_eq!(m.preedit_cursor_end, -1);

        m.display_list_dirty = false;
        m.clear_preedit();
        assert!(m.preedit_text.is_none());
        assert_eq!(m.preedit_cursor_begin, -1);
        assert_eq!(m.preedit_cursor_end, -1);
        // The FIRST clear (above) really did clear a preedit and correctly marked
        // dirty. This second one has nothing left to clear, so it must not.
        // Previously asserted the opposite, in as many words: "clear_preedit
        // marks dirty even when nothing changed".
        assert!(
            !m.display_list_dirty,
            "a no-op clear_preedit must not request a repaint"
        );
    }

    #[test]
    fn autotest_preedit_does_not_create_an_editing_session() {
        let mut m = TextEditManager::new();
        m.set_preedit("compose".to_string(), 0, 7);

        assert!(
            !m.has_active_editing(),
            "IME text alone must not fake an editing session"
        );
        assert!(!m.should_draw_cursor());
        assert!(m.get_primary_cursor().is_none());
    }

    // ------------------------------------------------------------------
    // TextEditManager — build_cursor_locations
    // ------------------------------------------------------------------

    #[test]
    fn autotest_build_cursor_locations_empty_without_session() {
        assert!(TextEditManager::new().build_cursor_locations().is_empty());
    }

    #[test]
    fn autotest_build_cursor_locations_uses_range_end_and_keeps_order() {
        let node = NodeId::new(12);
        let a = cursor(0, 0);
        let b = cursor(0, 4);
        let c = cursor(1, 8);

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM1, node),
            vec![
                Selection::Cursor(a),
                Selection::Range(range(b, c)),
                Selection::Cursor(c),
            ],
            5,
        ));

        assert_eq!(
            locs_as_triples(&m),
            vec![(DOM1, node, a), (DOM1, node, c), (DOM1, node, c)],
            "a Range contributes its `end` as the caret position"
        );
    }

    #[test]
    fn autotest_build_cursor_locations_with_no_selections_is_empty() {
        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM0, NodeId::ZERO),
            Vec::new(),
            0,
        ));

        assert!(m.build_cursor_locations().is_empty());
        assert!(m.get_primary_cursor().is_none());
        assert!(m.build_text_selections_map().is_empty());
    }

    #[test]
    fn autotest_build_cursor_locations_scales_to_many_cursors() {
        let node = NodeId::new(2);
        let selections: Vec<Selection> = (0..1000u32)
            .map(|i| Selection::Cursor(cursor(0, i)))
            .collect();

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(blk(DOM0, node), selections, 9));

        let locations = m.build_cursor_locations();
        assert_eq!(locations.len(), 1000);
        assert_eq!(
            (locations[0].block, locations[0].cursor),
            (blk(DOM0, node), cursor(0, 0))
        );
        assert_eq!(
            (locations[999].block, locations[999].cursor),
            (blk(DOM0, node), cursor(0, 999))
        );
    }

    // ------------------------------------------------------------------
    // TextEditManager — build_text_selections_map
    // ------------------------------------------------------------------

    #[test]
    fn autotest_build_text_selections_map_empty_without_session() {
        assert!(TextEditManager::new()
            .build_text_selections_map()
            .is_empty());
    }

    #[test]
    fn autotest_build_text_selections_map_ignores_pure_cursors() {
        // Collapsed carets are not selections — nothing to paint.
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 3), blk(DOM0, NodeId::new(1)), 8);
        assert!(m.build_text_selections_map().is_empty());
    }

    // ---------------------------------------------------------------
    // U1-a — the selection HIGHLIGHT is per owner, not per node
    // ---------------------------------------------------------------

    fn owner(n: u64) -> azul_core::selection::SelectionOwner {
        azul_core::selection::SelectionOwner { high: 0, low: n }
    }

    #[test]
    fn autotest_session_ranges_exclude_a_remote_participants_range() {
        // THE DEFECT U1 INTRODUCED. `session_selection_ranges` walked every
        // selection in the list; once an app could inject a peer's range, that
        // range came back as if the local user had made it — painted in the
        // node's one `::selection` colour and, worse, treated as the local
        // selection by everything downstream of it (copy included).
        let node = NodeId::new(6);
        let mine = range(cursor(0, 0), cursor(0, 2));
        let theirs = range(cursor(0, 5), cursor(0, 9));

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM0, node),
            vec![Selection::Range(mine)],
            3,
        ));
        assert!(m
            .multi_cursor
            .as_mut()
            .unwrap()
            .set_owner_selections(owner(7), &[Selection::Range(theirs)]));

        let session = m.session_selection_ranges().expect("the local range");
        assert_eq!(session.ranges, vec![mine], "local ranges only");
        assert_eq!(session.primary, mine);

        let remote = m.remote_selection_ranges().expect("the peer's range");
        assert_eq!(remote.ranges, vec![(owner(7), theirs)]);
        assert_eq!(remote.block, blk(DOM0, node));
        assert_eq!(
            remote.local_cursor,
            Some(mine.end),
            "the local caret rides along for the collapsed case"
        );
    }

    #[test]
    fn autotest_build_text_selections_map_separates_remote_ranges() {
        let node = NodeId::new(2);
        let mine = range(cursor(0, 0), cursor(0, 2));
        let theirs = range(cursor(0, 5), cursor(0, 9));

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM0, node),
            vec![Selection::Range(mine)],
            3,
        ));
        m.multi_cursor
            .as_mut()
            .unwrap()
            .set_owner_selections(owner(1), &[Selection::Range(theirs)]);

        let sel = m.build_text_selections_map().remove(&DOM0).expect("a map");
        assert_eq!(
            sel.ranges_for_block(&blk(DOM0, node)),
            &[mine],
            "affected_blocks is the LOCAL selection and takes ::selection"
        );
        assert_eq!(
            sel.remote_ranges
                .get(&blk(DOM0, node))
                .map(|v| v.as_slice()),
            Some(&[(owner(1), theirs)][..]),
        );
        // The endpoints still describe the local primary, not the peer's.
        assert_eq!(sel.anchor.cursor, mine.start);
        assert_eq!(sel.focus.cursor, mine.end);
    }

    #[test]
    fn autotest_remote_range_survives_a_collapsed_local_caret() {
        // THE ORDINARY COLLABORATIVE CASE: I am typing (a bare caret, which is
        // not a selection) while somebody else has text selected. Hanging the
        // remote ranges off `session_selection_ranges` would have dropped them
        // here, because that accessor reports `None` for a caret-only session
        // by design — everybody else's highlight would blink out the instant
        // the local user collapsed their own.
        let node = NodeId::new(9);
        let theirs = range(cursor(0, 3), cursor(0, 7));

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM1, node),
            vec![Selection::Cursor(cursor(0, 1))],
            4,
        ));
        m.multi_cursor
            .as_mut()
            .unwrap()
            .set_owner_selections(owner(3), &[Selection::Range(theirs)]);

        assert!(
            m.session_selection_ranges().is_none(),
            "a bare local caret is not a selection"
        );

        let map = m.build_text_selections_map();
        let sel = map.get(&DOM1).expect("the peer's range still gets a map");
        assert!(
            sel.is_collapsed(),
            "collapsed, so the LOCAL highlight path paints nothing"
        );
        assert_eq!(sel.anchor.cursor, cursor(0, 1), "at the local caret");
        assert_eq!(
            sel.remote_ranges
                .get(&blk(DOM1, node))
                .map(|v| v.as_slice()),
            Some(&[(owner(3), theirs)][..]),
        );
        // `new_collapsed` still lists the caret as a degenerate range, so the
        // suppression of the local highlight is `is_collapsed` above and NOT
        // an empty map — worth pinning, because painting that range would put
        // a zero-width `::selection` rect under the caret.
        assert_eq!(
            sel.ranges_for_block(&blk(DOM1, node)),
            &[range(cursor(0, 1), cursor(0, 1))]
        );
    }

    #[test]
    fn autotest_no_remote_map_for_a_single_user_session() {
        // The single-user path must not start allocating a second map.
        let node = NodeId::new(1);
        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM0, node),
            vec![Selection::Range(range(cursor(0, 0), cursor(0, 3)))],
            3,
        ));
        assert!(m.remote_selection_ranges().is_none());
        let sel = m.build_text_selections_map().remove(&DOM0).expect("a map");
        assert!(sel.remote_ranges.is_empty());
    }

    #[test]
    fn autotest_remote_selection_tint_keeps_text_readable() {
        use crate::solver3::display_list::{remote_selection_tint, REMOTE_SELECTION_ALPHA};
        let opaque = ColorU {
            r: 10,
            g: 200,
            b: 30,
            a: 255,
        };
        let tinted = remote_selection_tint(opaque);
        assert_eq!(
            (tinted.r, tinted.g, tinted.b),
            (10, 200, 30),
            "the hue identifies the participant and must not shift"
        );
        assert_eq!(tinted.a, REMOTE_SELECTION_ALPHA);
        assert!(tinted.a < opaque.a, "an opaque fill would hide the text");

        // An app that deliberately picked a faint colour asked for faint.
        let faint = ColorU { a: 0x10, ..opaque };
        assert_eq!(remote_selection_tint(faint).a, 0x10);
    }

    #[test]
    fn autotest_build_text_selections_map_single_range() {
        let node = NodeId::new(6);
        let start = cursor(0, 2);
        let end = cursor(0, 9);

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM1, node),
            vec![Selection::Range(range(start, end))],
            3,
        ));

        let map = m.build_text_selections_map();
        assert_eq!(map.len(), 1);
        let sel = map.get(&DOM1).expect("keyed by the editing DomId");
        assert_eq!(sel.dom_id, DOM1);
        assert_eq!(sel.anchor.block, blk(DOM1, node));
        assert_eq!(sel.anchor.cursor, start);
        assert_eq!(sel.focus.block, blk(DOM1, node));
        assert_eq!(sel.focus.cursor, end);
        assert!(sel.is_forward);
        assert_eq!(sel.affected_blocks.len(), 1);
        assert_eq!(
            sel.ranges_for_block(&blk(DOM1, node)),
            &[range(start, end)]
        );
        assert_eq!(
            sel.get_range_for_block(&blk(DOM1, node)),
            Some(&range(start, end))
        );
    }

    #[test]
    fn autotest_build_text_selections_map_backward_range_reports_is_forward_false() {
        // A backward drag anchors at 9 and puts the focus at 2, so the emitted
        // selection must say so. `is_forward` used to be hard-coded `true`.
        let node = NodeId::new(6);
        let start = cursor(0, 9);
        let end = cursor(0, 2);

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM0, node),
            vec![Selection::Range(range(start, end))],
            3,
        ));

        let map = m.build_text_selections_map();
        let sel = map.get(&DOM0).expect("keyed by the editing DomId");
        assert_eq!(sel.anchor.cursor, start);
        assert_eq!(sel.focus.cursor, end);
        assert!(!sel.is_forward, "anchor is logically AFTER the focus");
        assert!(!range_is_forward(&range(start, end)));
        assert!(
            range_is_forward(&range(end, start)),
            "the mirrored drag is forward"
        );
        assert!(
            range_is_forward(&range(start, start)),
            "a degenerate range counts as forward, like TextSelection::new_collapsed"
        );
    }

    #[test]
    fn autotest_build_text_selections_map_multi_range_endpoints_match_the_painted_range() {
        // The two halves of the emitted `TextSelection` must agree: the
        // `anchor`/`focus` endpoints describe the PRIMARY range, and that range
        // is one of the ranges `affected_blocks` paints. They used to disagree —
        // endpoints from the FIRST range, the map from the LAST (each insert
        // overwrote the same key, so a Ctrl+D session painted ONE occurrence).
        let node = NodeId::new(4);
        let first = range(cursor(0, 0), cursor(0, 1));
        let last = range(cursor(0, 5), cursor(0, 8));

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM0, node),
            vec![
                Selection::Range(first),
                Selection::Cursor(cursor(0, 3)),
                Selection::Range(last),
            ],
            2,
        ));

        let map = m.build_text_selections_map();
        assert_eq!(map.len(), 1, "one entry per DomId, not per range");
        let sel = map.get(&DOM0).expect("keyed by the editing DomId");
        assert_eq!(
            sel.anchor.cursor, last.start,
            "endpoints from the PRIMARY range"
        );
        assert_eq!(sel.focus.cursor, last.end);
        assert_eq!(sel.affected_blocks.len(), 1, "one block key, several ranges");
        assert_eq!(
            sel.ranges_for_block(&blk(DOM0, node)),
            &[first, last],
            "BOTH occurrences reach the painter, in document order"
        );
        assert!(
            sel.ranges_for_block(&blk(DOM0, node)).contains(&last),
            "the range the endpoints describe is one of the painted ones"
        );

        // …and no range is lost on the way: the session reports both.
        let session = m.session_selection_ranges().expect("a session with ranges");
        assert_eq!(session.block, blk(DOM0, node));
        assert_eq!(session.ranges, vec![first, last], "carets are not ranges");
        assert_eq!(session.primary, last);
    }

    #[test]
    fn autotest_session_selection_ranges_falls_back_to_the_first_range() {
        // The primary selection is a bare CARET here (the fixture makes the
        // last element primary), so the endpoints stand in from the first
        // range — never from a caret, which would emit a collapsed selection
        // and paint nothing.
        let node = NodeId::new(2);
        let only = range(cursor(0, 4), cursor(0, 7));

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM1, node),
            vec![Selection::Range(only), Selection::Cursor(cursor(0, 12))],
            9,
        ));

        let session = m
            .session_selection_ranges()
            .expect("one range is a session");
        assert_eq!(session.ranges, vec![only]);
        assert_eq!(session.primary, only);

        let map = m.build_text_selections_map();
        let sel = map.get(&DOM1).expect("keyed by the editing DomId");
        assert_eq!(sel.anchor.cursor, only.start);
        assert_eq!(sel.focus.cursor, only.end);
    }

    #[test]
    fn autotest_session_selection_ranges_is_none_without_ranges() {
        assert!(TextEditManager::new().session_selection_ranges().is_none());

        // Carets only — nothing to highlight.
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 3), blk(DOM0, NodeId::new(1)), 8);
        assert!(m.session_selection_ranges().is_none());
    }

    #[test]
    fn autotest_build_text_selections_map_degenerate_and_extreme_ranges() {
        let node = NodeId::new(MAX_ENCODABLE_NODE);
        // Zero-width range (start == end) at the top of the coordinate space.
        let point = cursor(u32::MAX, u32::MAX);

        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM_MAX, node),
            vec![Selection::Range(range(point, point))],
            u64::MAX,
        ));

        let map = m.build_text_selections_map();
        let sel = map.get(&DOM_MAX).expect("keyed by the editing DomId");
        assert_eq!(sel.anchor.cursor, point);
        assert_eq!(sel.focus.cursor, point);
        assert_eq!(
            sel.ranges_for_block(&blk(DOM_MAX, node)),
            &[range(point, point)]
        );
    }

    // ------------------------------------------------------------------
    // TextEditManager — NodeIdRemap (DOM rebuild)
    // ------------------------------------------------------------------

    #[test]
    fn autotest_remap_without_session_is_a_noop() {
        let mut m = TextEditManager::new();
        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([(NodeId::ZERO, NodeId::new(1))]),
        );

        assert!(!m.has_active_editing());
        assert!(
            !m.display_list_dirty,
            "nothing changed, so nothing to repaint"
        );
    }

    #[test]
    fn autotest_remap_rewrites_surviving_node() {
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 2), blk(DOM0, NodeId::new(3)), 55);
        m.set_preedit("ok".to_string(), 0, 2);

        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([(NodeId::new(3), NodeId::new(8))]),
        );

        assert!(m.has_active_editing());
        assert_eq!(m.get_editing_node_id(), Some(NodeId::new(8)));
        assert_eq!(m.get_editing_dom_id(), Some(DOM0));
        assert_eq!(m.get_primary_cursor(), Some(cursor(0, 2)));
        assert_eq!(
            m.preedit_text.as_deref(),
            Some("ok"),
            "a surviving node keeps its in-flight composition"
        );
        assert_eq!(
            m.multi_cursor.as_ref().map(|mc| mc.contenteditable_key),
            Some(55),
            "the stable key must survive the rebuild"
        );
    }

    #[test]
    fn autotest_remap_drops_session_when_node_unmounted() {
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 1), blk(DOM0, NodeId::new(3)), 55);
        m.set_preedit("gone".to_string(), 1, 4);
        m.display_list_dirty = false;

        // The rebuilt DOM matched some *other* node — 3 is unmounted.
        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([(NodeId::new(4), NodeId::new(4))]),
        );

        assert!(!m.has_active_editing());
        assert!(m.multi_cursor.is_none());
        assert!(m.preedit_text.is_none());
        assert_eq!(m.preedit_cursor_begin, -1);
        assert_eq!(m.preedit_cursor_end, -1);
        assert!(m.display_list_dirty);
        assert!(m.build_cursor_locations().is_empty());
    }

    #[test]
    fn autotest_remap_with_empty_map_drops_session() {
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 0), blk(DOM0, NodeId::ZERO), 1);
        m.remap_node_ids(DOM0, &NodeIdMap::default());

        assert!(
            !m.has_active_editing(),
            "an empty map means every node was unmounted"
        );
    }

    #[test]
    fn autotest_remap_leaves_other_doms_alone() {
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 0), blk(DOM1, NodeId::new(3)), 1);

        // A reconciliation of DOM0 says nothing about a cursor living in DOM1.
        m.remap_node_ids(DOM0, &NodeIdMap::default());

        assert!(m.has_active_editing());
        assert_eq!(m.get_editing_dom_id(), Some(DOM1));
        assert_eq!(m.get_editing_node_id(), Some(NodeId::new(3)));
    }

    // ------------------------------------------------------------------
    // TextTweenState — the tween must follow (and die with) its node
    // ------------------------------------------------------------------

    fn rect(x: f32, y: f32) -> LogicalRect {
        LogicalRect::new(
            azul_core::geom::LogicalPosition { x, y },
            azul_core::geom::LogicalSize {
                width: 2.0,
                height: 16.0,
            },
        )
    }

    fn instant() -> Instant {
        Instant::Tick(SystemTick::new(0))
    }

    /// A manager editing `node` in `DOM0` with a caret tween and a selection
    /// tween both mid-flight, and both "last rendered" geometries recorded.
    fn manager_with_live_tween(node: NodeId) -> TextEditManager {
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 0), blk(DOM0, node), 7);
        m.tween.dom_id = Some(DOM0);
        m.tween.caret = Some(CaretTweenTrack {
            from: rect(10.0, 0.0),
            to: rect(40.0, 0.0),
            start: instant(),
            reveal: false,
        });
        m.tween.last_caret = Some(rect(25.0, 0.0));
        m.tween.selection = Some(SelectionTweenTrack {
            from: vec![rect(0.0, 0.0)],
            to: vec![rect(60.0, 0.0)],
            start: instant(),
        });
        m.tween.last_selection = vec![rect(30.0, 0.0)];
        m.tween.publish_active();
        m
    }

    #[test]
    fn autotest_remap_keeps_the_tween_anchored_to_a_moved_node() {
        let mut m = manager_with_live_tween(NodeId::new(3));
        assert_eq!(m.tween.node, Some(blk(DOM0, NodeId::new(3))));

        // A sibling was inserted ahead of it: same node, new index.
        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([(NodeId::new(3), NodeId::new(4))]),
        );

        assert_eq!(
            m.tween.node,
            Some(blk(DOM0, NodeId::new(4))),
            "the tween must follow the node it belongs to"
        );
        assert_eq!(m.get_editing_node_id(), Some(NodeId::new(4)));
        // The geometry is where the caret was actually RENDERED last frame, so
        // a move keeps it: that is what makes the glide continuous.
        assert_eq!(m.tween.last_caret, Some(rect(25.0, 0.0)));
        assert_eq!(m.tween.last_selection, vec![rect(30.0, 0.0)]);
        assert!(m.tween.caret.is_some());
        assert!(m.tween.selection.is_some());
        assert!(m.tween.is_active());
    }

    #[test]
    fn autotest_remap_clears_the_tween_when_the_edited_node_is_unmounted() {
        let mut m = manager_with_live_tween(NodeId::new(3));
        assert!(m.tween.tick_flag.load(AtomicOrdering::Acquire));

        // Node 3 is absent from the map => unmounted.
        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([(NodeId::new(9), NodeId::new(9))]),
        );

        assert!(m.tween.node.is_none());
        assert!(
            m.tween.caret.is_none() && m.tween.last_caret.is_none(),
            "caret geometry belonging to a deleted node must not survive"
        );
        assert!(m.tween.selection.is_none());
        assert!(m.tween.last_selection.is_empty());
        assert!(!m.tween.is_active());
        assert!(
            !m.tween.tick_flag.load(AtomicOrdering::Acquire),
            "the timer flag must be republished, or the tween timer keeps ticking"
        );
    }

    #[test]
    fn autotest_remap_clears_the_tween_of_a_session_installed_without_the_anchor() {
        // `multi_cursor` is a public field and several call sites assign it
        // directly, which cannot set `tween.node`. The remap re-derives the
        // anchor from the session so that state is not orphaned.
        let mut m = TextEditManager::new();
        m.multi_cursor = Some(multi_cursor_with(
            blk(DOM0, NodeId::new(2)),
            vec![Selection::Cursor(cursor(0, 0))],
            1,
        ));
        m.tween.last_caret = Some(rect(11.0, 0.0));
        assert!(m.tween.node.is_none());

        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([(NodeId::new(5), NodeId::new(5))]),
        );

        assert!(m.tween.last_caret.is_none());
        assert!(m.tween.node.is_none());
    }

    #[test]
    fn autotest_remap_leaves_the_tween_of_another_dom_alone() {
        let mut m = TextEditManager::new();
        m.initialize_editing(cursor(0, 0), blk(DOM1, NodeId::new(3)), 7);
        m.tween.last_caret = Some(rect(12.0, 0.0));

        m.remap_node_ids(DOM0, &NodeIdMap::default());

        assert_eq!(m.tween.node, Some(blk(DOM1, NodeId::new(3))));
        assert_eq!(m.tween.last_caret, Some(rect(12.0, 0.0)));
    }

    #[test]
    fn autotest_text_tween_state_clone_copies_every_field() {
        let m = manager_with_live_tween(NodeId::new(3));
        let clone = m.tween.clone();

        assert_eq!(clone.dom_id, m.tween.dom_id);
        assert_eq!(clone.node, m.tween.node);
        assert_eq!(clone.last_caret, m.tween.last_caret);
        assert_eq!(clone.last_selection, m.tween.last_selection);
        let (a, b) = (
            clone
                .caret
                .as_ref()
                .expect("in-flight caret must be cloned"),
            m.tween.caret.as_ref().expect("original"),
        );
        assert_eq!(a.from, b.from);
        assert_eq!(a.to, b.to);
        let (a, b) = (
            clone
                .selection
                .as_ref()
                .expect("in-flight selection must be cloned"),
            m.tween.selection.as_ref().expect("original"),
        );
        assert_eq!(a.from, b.from);
        assert_eq!(a.to, b.to);
        assert!(clone.is_active(), "a clone of a running tween is running");
        assert!(clone.tick_flag.load(AtomicOrdering::Acquire));
    }

    #[test]
    fn autotest_text_tween_state_clone_does_not_share_the_timer_flag() {
        // Two managers sharing one flag would steer each other's tween timer.
        let m = manager_with_live_tween(NodeId::new(3));
        let mut clone = m.tween.clone();
        assert!(!Arc::ptr_eq(&clone.tick_flag, &m.tween.tick_flag));

        clone.reset();
        assert!(!clone.tick_flag.load(AtomicOrdering::Acquire));
        assert!(
            m.tween.tick_flag.load(AtomicOrdering::Acquire),
            "the original's timer must keep running"
        );
    }

    #[test]
    fn autotest_manager_clone_carries_the_tween() {
        let m = manager_with_live_tween(NodeId::new(3));
        let clone = m.clone();
        assert_eq!(clone.tween.node, m.tween.node);
        assert_eq!(clone.tween.last_caret, m.tween.last_caret);
        assert!(clone.tween.is_active());
    }

    // ------------------------------------------------------------------
    // Cross-block selection + queued edit notifications also carry NodeIds
    // ------------------------------------------------------------------

    fn cross_block_selection(anchor: NodeId, focus: NodeId) -> azul_core::selection::TextSelection {
        cross_block_selection_in(DOM0, anchor, focus)
    }

    fn cross_block_selection_in(
        dom: DomId,
        anchor: NodeId,
        focus: NodeId,
    ) -> azul_core::selection::TextSelection {
        use azul_core::selection::{SelectionAnchor, SelectionFocus, TextSelection};
        let mut affected = alloc::collections::BTreeMap::new();
        affected.insert(blk(dom, anchor), vec![range(cursor(0, 0), cursor(0, 1))]);
        affected.insert(blk(dom, focus), vec![range(cursor(0, 0), cursor(0, 2))]);
        TextSelection {
            dom_id: dom,
            remote_ranges: alloc::collections::BTreeMap::new(),
            marks: alloc::collections::BTreeMap::new(),
            anchor: SelectionAnchor {
                block: blk(dom, anchor),
                cursor: cursor(0, 0),
            },
            focus: SelectionFocus {
                block: blk(dom, focus),
                cursor: cursor(0, 2),
            },
            affected_blocks: affected,
            is_forward: true,
        }
    }

    #[test]
    fn autotest_remap_rewrites_the_cross_block_selection() {
        let mut m = TextEditManager::new();
        m.set_cross_block_selection(cross_block_selection(NodeId::new(2), NodeId::new(5)));

        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([
                (NodeId::new(2), NodeId::new(3)),
                (NodeId::new(5), NodeId::new(6)),
            ]),
        );

        let cb = m.get_cross_block_selection().expect("both roots survived");
        assert_eq!(cb.anchor.block, blk(DOM0, NodeId::new(3)));
        assert_eq!(cb.focus.block, blk(DOM0, NodeId::new(6)));
        assert_eq!(cb.ranges_for_block(&blk(DOM0, NodeId::new(3))).len(), 1);
        assert_eq!(cb.ranges_for_block(&blk(DOM0, NodeId::new(6))).len(), 1);
        assert!(
            cb.ranges_for_block(&blk(DOM0, NodeId::new(2))).is_empty(),
            "the old index must not still paint"
        );
    }

    #[test]
    fn autotest_remap_drops_the_cross_block_selection_when_an_endpoint_is_gone() {
        let mut m = TextEditManager::new();
        m.set_cross_block_selection(cross_block_selection(NodeId::new(2), NodeId::new(5)));

        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([(NodeId::new(2), NodeId::new(2))]),
        );

        assert!(
            m.get_cross_block_selection().is_none(),
            "a band with no focus root has nothing to paint between"
        );
    }

    /// Bold pressed at a caret, and the page is built again with a line more in front of it, before the next
    /// letter: the letter is still bold.
    #[test]
    fn a_format_chosen_at_the_caret_follows_its_block() {
        let chosen = |dom| TypingStyle {
            block: blk(dom, NodeId::new(3)),
            caret: TextCursor {
                cluster_id: azul_core::selection::GraphemeClusterId { source_run: 0, start_byte_in_run: 1 },
                affinity: azul_core::selection::CursorAffinity::Leading,
            },
            formats: crate::text3::edit::FormatOverrides::default(),
        };
        let mut m = TextEditManager::new();
        m.typing_style = Some(chosen(DOM0));
        m.remap_node_ids(DOM0, &NodeIdMap::from_pairs([(NodeId::new(3), NodeId::new(5))]));
        assert_eq!(m.typing_style.map(|style| style.block), Some(blk(DOM0, NodeId::new(5))));
        m.remap_node_ids(DOM0, &NodeIdMap::default());
        assert_eq!(m.typing_style, None, "its block is gone");
        m.typing_style = Some(chosen(DOM1));
        m.remap_node_ids(DOM0, &NodeIdMap::default());
        assert_eq!(m.typing_style, Some(chosen(DOM1)), "another page's");
    }

    #[test]
    fn autotest_remap_leaves_a_cross_block_selection_of_another_dom_alone() {
        let mut m = TextEditManager::new();
        let sel = cross_block_selection_in(DOM1, NodeId::new(2), NodeId::new(5));
        m.set_cross_block_selection(sel);

        m.remap_node_ids(DOM0, &NodeIdMap::default());

        let cb = m
            .get_cross_block_selection()
            .expect("other DOM is untouched");
        assert_eq!(cb.anchor.block, blk(DOM1, NodeId::new(2)));
        assert_eq!(cb.focus.block, blk(DOM1, NodeId::new(5)));
    }

    #[test]
    fn autotest_remap_of_a_stable_cross_block_selection_owes_no_repaint() {
        let mut m = TextEditManager::new();
        m.set_cross_block_selection(cross_block_selection(NodeId::new(2), NodeId::new(5)));
        m.display_list_dirty = false;

        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([
                (NodeId::new(2), NodeId::new(2)),
                (NodeId::new(5), NodeId::new(5)),
            ]),
        );

        assert!(m.get_cross_block_selection().is_some());
        assert!(
            !m.display_list_dirty,
            "a rebuild that renumbered nothing has no pixels to redraw"
        );
    }

    #[test]
    fn autotest_remap_rewrites_and_prunes_pending_edit_notifications() {
        let mut m = TextEditManager::new();
        m.pending_edit_notifications = vec![
            dom_node(DOM0, Some(NodeId::new(1))),
            dom_node(DOM0, Some(NodeId::new(4))),
            dom_node(DOM1, Some(NodeId::new(4))),
        ];

        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([(NodeId::new(1), NodeId::new(0))]),
        );

        assert_eq!(
            m.pending_edit_notifications,
            vec![
                dom_node(DOM0, Some(NodeId::new(0))),
                dom_node(DOM1, Some(NodeId::new(4))),
            ],
            "surviving hosts are rewritten, unmounted ones dropped, other DOMs untouched"
        );
    }

    #[test]
    fn autotest_remap_rewrites_and_prunes_pending_text_changed() {
        let mut m = TextEditManager::new();
        m.pending_text_changed = vec![
            dom_node(DOM0, Some(NodeId::new(2))),
            dom_node(DOM0, Some(NodeId::new(7))),
            dom_node(DOM1, Some(NodeId::new(7))),
        ];

        m.remap_node_ids(
            DOM0,
            &NodeIdMap::from_pairs([(NodeId::new(2), NodeId::new(5))]),
        );

        assert_eq!(
            m.pending_text_changed,
            vec![
                dom_node(DOM0, Some(NodeId::new(5))),
                dom_node(DOM1, Some(NodeId::new(7))),
            ],
            "the surviving text node is renamed, the unmounted one dropped, other DOMs untouched"
        );
    }
    // ==================================================================
    // Change semantics: value_at_focus (11a-i)
    // ==================================================================

    fn node(dom: DomId, n: usize) -> DomNodeId {
        DomNodeId {
            dom,
            node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(
                NodeId::new(n),
            )),
        }
    }

    /// THE bug: focusing a field and tabbing straight back out emitted a
    /// `Change` on a field nobody typed into - enough to re-run validation,
    /// mark a form dirty, or fire a save.
    #[test]
    fn an_untouched_field_reports_no_change() {
        let mut m = TextEditManager::new();
        let n = node(DOM0, 3);
        m.snapshot_value_at_focus(n, "hello".to_string());
        assert_eq!(m.value_changed_since_focus(n, "hello"), Some(false));
    }

    /// ...and the other direction, or the fix would just suppress `Change`
    /// entirely, which is a worse bug than the one being fixed.
    #[test]
    fn an_edited_field_reports_a_change() {
        let mut m = TextEditManager::new();
        let n = node(DOM0, 3);
        m.snapshot_value_at_focus(n, "hello".to_string());
        assert_eq!(m.value_changed_since_focus(n, "hello!"), Some(true));
    }

    /// Emptying a field is a change. Trivial, but it is the case a
    /// `!current.is_empty()` shortcut would get wrong.
    #[test]
    fn clearing_a_field_is_a_change() {
        let mut m = TextEditManager::new();
        let n = node(DOM0, 3);
        m.snapshot_value_at_focus(n, "hello".to_string());
        assert_eq!(m.value_changed_since_focus(n, ""), Some(true));
    }

    /// The snapshot is keyed by node so it cannot be compared against a
    /// DIFFERENT field. Focus moving A -> B -> A must measure A against A's
    /// own starting value; an unkeyed snapshot would measure A against B's.
    #[test]
    fn a_snapshot_is_never_compared_against_another_node() {
        let mut m = TextEditManager::new();
        let a = node(DOM0, 3);
        let b = node(DOM0, 4);
        m.snapshot_value_at_focus(a, "a-value".to_string());
        // B's text happens to differ from A's snapshot - an unkeyed
        // implementation would call that a change to B.
        assert_eq!(m.value_changed_since_focus(b, "b-value"), None);
    }

    /// The same node index in a DIFFERENT dom is a different node.
    #[test]
    fn the_snapshot_key_includes_the_dom() {
        let mut m = TextEditManager::new();
        m.snapshot_value_at_focus(node(DOM0, 3), "v".to_string());
        assert_eq!(m.value_changed_since_focus(node(DOM1, 3), "other"), None);
    }

    /// With no snapshot the question is UNANSWERABLE, which is distinct from
    /// "no change" - the caller has to decide, and it must not be told `false`
    /// as though a comparison had happened. Reachable whenever focus is set
    /// programmatically before any snapshot exists.
    #[test]
    fn no_snapshot_means_unanswerable_not_unchanged() {
        let m = TextEditManager::new();
        assert_eq!(m.value_changed_since_focus(node(DOM0, 3), "anything"), None);
    }

    /// A re-focus REPLACES the baseline rather than accumulating: the second
    /// visit is measured against what the field held on the second visit.
    #[test]
    fn re_focusing_resets_the_baseline() {
        let mut m = TextEditManager::new();
        let n = node(DOM0, 3);
        m.snapshot_value_at_focus(n, "first".to_string());
        m.snapshot_value_at_focus(n, "second".to_string());
        assert_eq!(m.value_changed_since_focus(n, "second"), Some(false));
        assert_eq!(m.value_changed_since_focus(n, "first"), Some(true));
    }

    #[test]
    fn clearing_the_snapshot_makes_it_unanswerable_again() {
        let mut m = TextEditManager::new();
        let n = node(DOM0, 3);
        m.snapshot_value_at_focus(n, "v".to_string());
        m.clear_value_at_focus();
        assert_eq!(m.value_changed_since_focus(n, "v"), None);
    }
}

impl azul_core::events::EventProvider for TextEditManager {
    /// Yield `CompositionStart` / `CompositionUpdate` / `CompositionEnd` for a
    /// composition phase recorded since the last drain.
    ///
    /// Target is the focused node — a composition belongs to whatever is being
    /// typed into. Planning names both the Hover and Focus variants, so a
    /// listener on either family receives it.
    ///
    /// `get_pending_events` takes `&self`, so the phase is read here and
    /// cleared by the owner during the same pass (see `take_pending_composition`);
    /// re-emitting a stale phase would fire `CompositionStart` on every frame
    /// for the life of the composition.
    fn get_pending_events(&self, timestamp: Instant) -> Vec<SyntheticEvent> {
        use azul_core::events::{
            CompositionEventData, EventData, EventSource, EventType, SyntheticEvent,
        };

        let event_type_of = |phase: CompositionPhase| match phase {
            CompositionPhase::Start => EventType::CompositionStart,
            CompositionPhase::Update => EventType::CompositionUpdate,
            CompositionPhase::End => EventType::CompositionEnd,
        };
        let mut out = Vec::new();
        if let Some(phase) = self.pending_composition {
            let begin = usize::try_from(self.preedit_cursor_begin).unwrap_or(0);
            let end = usize::try_from(self.preedit_cursor_end).unwrap_or(begin);
            out.push(SyntheticEvent::new(
                event_type_of(phase),
                EventSource::User,
                DomNodeId::ROOT,
                timestamp.clone(),
                EventData::Composition(CompositionEventData {
                    data: self.composition_text.clone(),
                    cursor_begin: begin,
                    cursor_end: end,
                    seat_id: azul_core::window::PRIMARY_POINTER_SEAT,
                }),
            ));
        }
        // The other seats' phases (9b-ii-a-i-d-ii-c-i), stamped with the seat:
        // the Focus filter routes each to that seat's focused node.
        for (seat_id, pending) in &self.seat_pending_compositions {
            let begin = usize::try_from(pending.cursor_begin).unwrap_or(0);
            let end = usize::try_from(pending.cursor_end).unwrap_or(begin);
            out.push(SyntheticEvent::new(
                event_type_of(pending.phase),
                EventSource::User,
                DomNodeId::ROOT,
                timestamp.clone(),
                EventData::Composition(CompositionEventData {
                    data: pending.text.clone(),
                    cursor_begin: begin,
                    cursor_end: end,
                    seat_id: *seat_id,
                }),
            ));
        }
        out
    }
}

/// Rebase a byte range of the IME DOCUMENT - the committed text with the
/// preedit spliced in at `marked` (see `LayoutWindow::ime_document`) - onto
/// the COMMITTED text alone (10b-i-b-i-b).
///
/// This is what makes an explicit `replacementRange` during a composition
/// applicable: the offsets the input method sends index a string that
/// contains the marked text, and the selection seam the range is applied
/// through resolves against a layout that no longer does once the preedit
/// is un-shaped. So the caller ends (un-shapes) the composition FIRST and
/// then applies the range this returns - the reading `WebKit`'s
/// `WebPage::setCompositionAsync` / `insertTextAsync` imply, where the
/// replacement selection is set on the document and the composition is
/// then confirmed before the new text lands.
///
/// - `None` (`NSNotFound`) stays `None`: an implicit range is the caret or the composition, which
///   need no rebasing.
/// - No composition: the range is only ordered.
/// - A range wholly BEFORE the preedit is unchanged.
/// - A range wholly AFTER it slides back by the preedit's length.
/// - A range OVERLAPPING the preedit (partially or wholly, or containing it) resolves to the
///   preedit's own place in the committed text: the empty span at the composition's start, which is
///   where the caret sits once the preedit is gone. The caller's replacement rule reads an empty
///   range as "act at the caret", so the committed text around the composition is never deleted on
///   the strength of offsets that named composed glyphs - a partial overlap is not a shape any IME
///   documents, and this is the conservative reading of it.
/// - A zero-length range is a point and follows the same rules.
#[must_use]
pub fn rebase_ime_range_onto_committed(
    range: Option<(usize, usize)>,
    marked: Option<(usize, usize)>,
) -> Option<(usize, usize)> {
    let (start, end) = range?;
    let (start, end) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    let Some((mark_start, mark_end)) = marked else {
        return Some((start, end));
    };
    let (mark_start, mark_end) = if mark_start <= mark_end {
        (mark_start, mark_end)
    } else {
        (mark_end, mark_start)
    };
    let preedit_len = mark_end - mark_start;
    if end <= mark_start {
        return Some((start, end));
    }
    if start >= mark_end {
        return Some((start - preedit_len, end - preedit_len));
    }
    Some((mark_start, mark_start))
}

#[cfg(test)]
mod ime_range_rebase_tests {
    use super::rebase_ime_range_onto_committed;

    // Document "ab" + preedit "にほん" (9 bytes) + "cd": marked = (2, 11).
    const MARKED: Option<(usize, usize)> = Some((2, 11));

    #[test]
    fn nsnotfound_is_untouched() {
        assert_eq!(rebase_ime_range_onto_committed(None, MARKED), None);
        assert_eq!(rebase_ime_range_onto_committed(None, None), None);
    }

    #[test]
    fn without_a_composition_the_range_is_only_ordered() {
        assert_eq!(
            rebase_ime_range_onto_committed(Some((5, 2)), None),
            Some((2, 5))
        );
    }

    #[test]
    fn a_range_before_the_preedit_is_unchanged() {
        assert_eq!(
            rebase_ime_range_onto_committed(Some((0, 2)), MARKED),
            Some((0, 2))
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((0, 1)), MARKED),
            Some((0, 1)),
            "ending short of the preedit is still before it"
        );
    }

    #[test]
    fn a_range_after_the_preedit_slides_back_by_its_length() {
        // "cd" is bytes 11..13 of the document and 2..4 of the committed text.
        assert_eq!(
            rebase_ime_range_onto_committed(Some((11, 13)), MARKED),
            Some((2, 4))
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((13, 11)), MARKED),
            Some((2, 4)),
            "a reversed range is ordered first"
        );
    }

    #[test]
    fn a_range_overlapping_the_preedit_resolves_to_its_own_place() {
        let at_composition = Some((2, 2));
        assert_eq!(
            rebase_ime_range_onto_committed(Some((2, 11)), MARKED),
            at_composition,
            "the preedit itself"
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((0, 5)), MARKED),
            at_composition,
            "straddling its start"
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((8, 13)), MARKED),
            at_composition,
            "straddling its end"
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((0, 13)), MARKED),
            at_composition,
            "containing it"
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((4, 6)), MARKED),
            at_composition,
            "inside it"
        );
    }

    #[test]
    fn a_zero_length_range_is_a_point_under_the_same_rules() {
        assert_eq!(
            rebase_ime_range_onto_committed(Some((1, 1)), MARKED),
            Some((1, 1))
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((2, 2)), MARKED),
            Some((2, 2)),
            "at the composition's start: before it"
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((11, 11)), MARKED),
            Some((2, 2)),
            "at its end: after it, and the same point once it is gone"
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((13, 13)), MARKED),
            Some((4, 4))
        );
        assert_eq!(
            rebase_ime_range_onto_committed(Some((5, 5)), MARKED),
            Some((2, 2)),
            "inside it: the composition's place"
        );
    }
}

#[cfg(test)]
mod composition_end_tests {
    use super::{CompositionPhase, TextEditManager};

    /// A COMMIT and a CANCEL both end the composition, and the difference an
    /// app reads is the TEXT.
    ///
    /// X11 was the only backend that never called `commit_composition` — it
    /// has no separate commit event, since `Xutf8LookupString` returns the
    /// committed string directly and the preedit merely goes empty. So every
    /// X11 commit arrived as `CompositionEnd` with an empty payload, which is
    /// what a cancel means, and an app had to recover the text from the
    /// ordinary text input that followed.
    #[test]
    fn a_commit_carries_its_text_and_a_cancel_does_not() {
        // COMMIT.
        let mut m = TextEditManager::default();
        m.set_preedit("にほん".to_string(), 0, 0);
        assert_eq!(
            m.take_pending_composition(),
            Some((CompositionPhase::Start, "にほん".to_string())),
        );
        m.commit_composition("日本".to_string());
        assert_eq!(
            m.take_pending_composition(),
            Some((CompositionPhase::End, "日本".to_string())),
            "a commit must report WHAT was committed",
        );

        // CANCEL: the composition ends with nothing.
        let mut m = TextEditManager::default();
        m.set_preedit("にほん".to_string(), 0, 0);
        let _ = m.take_pending_composition();
        m.clear_preedit();
        assert_eq!(
            m.take_pending_composition(),
            Some((CompositionPhase::End, String::new())),
            "a cancel ends the composition with no text",
        );
    }

    /// Clearing an already-clear preedit is not an end.
    ///
    /// Otherwise every focus change would report a `CompositionEnd` for a
    /// composition that never started.
    #[test]
    fn clearing_nothing_reports_nothing() {
        let mut m = TextEditManager::default();
        m.clear_preedit();
        assert_eq!(m.take_pending_composition(), None);
    }
}
