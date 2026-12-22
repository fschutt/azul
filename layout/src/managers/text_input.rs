//! Text Input Manager
//!
//! Centralizes all text editing logic for contenteditable nodes.
//!
//! This manager handles text input from multiple sources:
//!
//! - Keyboard input (character insertion, backspace, etc.)
//! - IME composition (multi-character input for Asian languages)
//! - Accessibility actions (screen readers, voice control)
//! - Programmatic edits (from callbacks)
//!
//! ## Architecture
//!
//! The text input system uses a two-phase approach:
//!
//! 1. **Record Phase**: When text input occurs, record what changed (`old_text` + `inserted_text`)
//!
//!    - Append to `pending_changesets`, a FIFO queue — several edits can be recorded before the
//!      pass that applies them runs, and they may target different nodes and come from different
//!      sources
//!    - Do NOT modify any caches yet
//!    - Return affected nodes so callbacks can be invoked
//!
//! 2. **Apply Phase**: After callbacks, if preventDefault was not set:
//!
//!    - Compute new text using `text3::edit`
//!    - Update cursor position
//!    - Update text cache
//!    - Mark nodes dirty for re-layout
//!
//! This separation allows:
//!
//! - User callbacks to inspect the changeset before it's applied
//! - preventDefault to cancel the edit
//! - Consistent behavior across keyboard/IME/A11y sources

use alloc::collections::VecDeque;

use azul_core::{
    dom::DomNodeId,
    events::{
        EventData, EventProvider, EventSource as CoreEventSource, EventType, SyntheticEvent,
        TextInputEventData,
    },
    task::Instant,
};
use azul_css::corety::AzString;

/// Information about a pending text edit that hasn't been applied yet
#[derive(Debug, Clone)]
#[repr(C)]
pub struct PendingTextEdit {
    /// The node that was edited
    pub node: DomNodeId,
    /// The text that was inserted
    pub inserted_text: AzString,
    /// The old text before the edit (plain text extracted from `InlineContent`)
    pub old_text: AzString,
}

impl PendingTextEdit {
    /// Preview the resulting text by appending `inserted_text` to `old_text`.
    ///
    /// NOTE: Actual cursor-based insertion is handled by `apply_text_changeset()`
    /// in window.rs via `text3::edit::insert_text()`.
    #[must_use]
    pub fn resulting_text(&self) -> AzString {
        let mut result = self.old_text.as_str().to_string();
        result.push_str(self.inserted_text.as_str());
        result.into()
    }
}
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// C-compatible Option type for `PendingTextEdit`
#[derive(Debug, Clone)]
#[repr(C, u8)]
pub enum OptionPendingTextEdit {
    None,
    Some(PendingTextEdit),
}

impl OptionPendingTextEdit {
    #[must_use]
    pub fn into_option(self) -> Option<PendingTextEdit> {
        match self {
            Self::None => None,
            Self::Some(t) => Some(t),
        }
    }
}

impl From<Option<PendingTextEdit>> for OptionPendingTextEdit {
    fn from(o: Option<PendingTextEdit>) -> Self {
        o.map_or_else(|| Self::None, Self::Some)
    }
}

impl<'a> From<Option<&'a PendingTextEdit>> for OptionPendingTextEdit {
    fn from(o: Option<&'a PendingTextEdit>) -> Self {
        o.map_or_else(|| Self::None, |v| Self::Some(v.clone()))
    }
}

/// Source of a text input event
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextInputSource {
    /// Regular keyboard input
    Keyboard,
    /// IME composition (multi-character input)
    Ime,
    /// Accessibility action from assistive technology
    Accessibility,
    /// Programmatic edit from user callback
    Programmatic,
}

/// One recorded-but-not-yet-applied edit, together with where it came from.
///
/// The source is stored PER ENTRY: a queue can hold a keyboard edit and an
/// accessibility edit at the same time, so one manager-wide "current source"
/// cannot describe it (it would relabel the older entries' `EventSource` with
/// whatever arrived last).
#[derive(Debug, Clone)]
pub struct QueuedTextEdit {
    /// What was recorded.
    pub edit: PendingTextEdit,
    /// Where this particular edit came from.
    pub source: TextInputSource,
    /// Which SEAT typed it (9b-ii-a-i-d-ii): the edit is applied at that
    /// seat's caret. Seat 0 is the primary.
    pub seat_id: u64,
}

/// Text Input Manager
///
/// Centralizes all text editing logic. This is the single source of truth
/// for text input state.
#[derive(Debug)]
pub struct TextInputManager {
    /// Text changesets that have been recorded but not applied yet, oldest
    /// first.
    ///
    /// This is a QUEUE, not a slot: the record phase runs per OS text event
    /// while the apply phase runs per event pass, so two keystrokes arriving
    /// inside one pass both have to survive. A single slot silently dropped
    /// the older one.
    pub pending_changesets: VecDeque<QueuedTextEdit>,
}

impl TextInputManager {
    /// Create a new `TextInputManager`
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pending_changesets: VecDeque::new(),
        }
    }

    /// Record a text input event (Phase 1)
    ///
    /// This ONLY records what text was inserted. It does NOT apply the changes yet.
    /// The changes are applied later in `apply_changeset()` if preventDefault is not set.
    ///
    /// Appends to the queue — recording twice before one apply keeps BOTH
    /// edits, in the order they arrived, each with its own source.
    ///
    /// # Arguments
    ///
    /// - `node` - The DOM node being edited
    /// - `inserted_text` - The text being inserted
    /// - `old_text` - The current text before the edit
    /// - `source` - Where the input came from (keyboard, IME, A11y, etc.)
    ///
    /// Returns the affected node for event generation.
    pub fn record_input(
        &mut self,
        node: DomNodeId,
        inserted_text: String,
        old_text: String,
        source: TextInputSource,
    ) -> DomNodeId {
        self.record_input_for_seat(
            azul_core::window::PRIMARY_POINTER_SEAT,
            node,
            inserted_text,
            old_text,
            source,
        )
    }

    /// `record_input` for the text seat `seat_id` typed (9b-ii-a-i-d-ii).
    pub fn record_input_for_seat(
        &mut self,
        seat_id: u64,
        node: DomNodeId,
        inserted_text: String,
        old_text: String,
        source: TextInputSource,
    ) -> DomNodeId {
        self.pending_changesets.push_back(QueuedTextEdit {
            seat_id,
            edit: PendingTextEdit {
                node,
                inserted_text: inserted_text.into(),
                old_text: old_text.into(),
            },
            source,
        });

        node
    }

    /// The edit the next apply pass consumes: the OLDEST one, so that edits land in the order they were typed.
    #[must_use]
    pub fn get_pending_changeset(&self) -> Option<&PendingTextEdit> {
        self.pending_changesets.front().map(|queued| &queued.edit)
    }

    /// Replace the changeset currently at the front of the queue (the one about
    /// to be applied), keeping its source. With an empty queue this records a
    /// new `Programmatic` entry.
    ///
    /// This is what `CallbackInfo::set_text_changeset` rewrites: a callback
    /// overriding "the text that is about to be inserted" means the in-flight
    /// edit, not the whole queue.
    pub fn set_changeset(&mut self, changeset: PendingTextEdit) {
        if let Some(front) = self.pending_changesets.front_mut() {
            front.edit = changeset;
        } else {
            self.pending_changesets.push_back(QueuedTextEdit {
                seat_id: azul_core::window::PRIMARY_POINTER_SEAT,
                edit: changeset,
                source: TextInputSource::Programmatic,
            });
        }
    }

    /// Drop EVERY pending changeset.
    ///
    /// This is called when preventDefault vetoes the input, when focus moves
    /// away, and after the apply phase has drained the queue. A veto kills the
    /// whole batch — leaving later entries queued would land them a pass later,
    /// which is exactly what the veto forbade.
    pub fn clear_changeset(&mut self) {
        self.pending_changesets.clear();
    }
}

impl Default for TextInputManager {
    fn default() -> Self {
        Self::new()
    }
}

/// The `EventSource` an edit recorded from `source` is dispatched with.
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
const fn event_source_of(source: TextInputSource) -> CoreEventSource {
    match source {
        TextInputSource::Keyboard | TextInputSource::Ime => CoreEventSource::User,
        // A11y is still user input
        TextInputSource::Accessibility => CoreEventSource::User,
        TextInputSource::Programmatic => CoreEventSource::Programmatic,
    }
}

impl EventProvider for TextInputManager {
    /// Get pending text input events: one Input event per QUEUED changeset, in
    /// the order they were recorded.
    ///
    /// The event data includes the old text and inserted text so callbacks can
    /// query the changeset. Each event is labelled with the source of ITS OWN
    /// edit, so a keyboard edit and an accessibility edit queued in the same
    /// pass keep their own `EventSource`.
    fn get_pending_events(&self, timestamp: Instant) -> Vec<SyntheticEvent> {
        self.pending_changesets
            .iter()
            .map(|queued| {
                // Generate Input event (fires on every keystroke).
                // Carry the edit details on the event itself (inserted/old text) so
                // callbacks read them straight off the event — like other event
                // types — without having to query `get_pending_changeset()`. The
                // edited node is available via `SyntheticEvent.target`.
                //
                // Note: We don't generate Change events here - those are generated
                // when focus is lost or Enter is pressed (handled elsewhere)
                SyntheticEvent::new(
                    EventType::Input,
                    event_source_of(queued.source),
                    queued.edit.node,
                    timestamp.clone(),
                    EventData::TextInput(TextInputEventData {
                        inserted_text: queued.edit.inserted_text.as_str().to_string(),
                        old_text: queued.edit.old_text.as_str().to_string(),
                    }),
                )
            })
            .collect()
    }
}

impl crate::managers::NodeIdRemap for TextInputManager {
    /// Remap every pending (recorded, not-yet-applied) text edit.
    ///
    /// An entry whose target node was unmounted between "record" and "apply" is
    /// dropped — applying it would insert the text into whichever node inherited
    /// the index — while the entries around it keep their place in the queue.
    fn remap_node_ids(&mut self, dom: azul_core::dom::DomId, map: &crate::managers::NodeIdMap) {
        self.pending_changesets.retain_mut(|queued| {
            match map.resolve_dom_node_id(dom, queued.edit.node) {
                Some(new_id) => {
                    queued.edit.node = new_id;
                    true
                }
                None => false,
            }
        });
    }
}

#[cfg(test)]
#[path = "text_input_test.rs"]
mod text_input_test;
