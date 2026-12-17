//! The flow view's session: the one document of the whole deck as the shared rich-text editor holds it, and
//! what keeps it and the deck in step.
//!
//! - The editor owns the document while the person types: its state (the document, the caret, the one
//!   undo history) is kept as it reports it, and every report is written into the deck
//!   ([`FlowSession::edited`], through [`crate::flow::sync_with`]). The document is not built again from the
//!   deck after that, so an empty paragraph the person just made, the caret and the history stay.
//! - What the deck shows is remembered at the same time ([`FlowSession::is_stale`]): when the deck is not
//!   what the last sync left (a command of the ribbon, an undo of the deck, a slide added in the Slides
//!   view), the document is built again from it ([`FlowSession::reload`]).
//! - A sync can leave the deck with a bubble the document does not name by the same id: a bubble that was
//!   pasted twice becomes a copy with an id of its own. Then the document is built again from the deck as
//!   well (the report says so), as the ids in the text must be the deck's.
//! - The slides and bubbles a sync takes out of the deck are kept ([`crate::flow::Graveyard`]): the editor's
//!   undo hands the old text back and the slide comes back with its notes.

use azul::{str::String as AzString, widgets::RichTextEditorState};

use crate::{
    flow::{project, sync_with, FlowBlock, Graveyard, SyncReport},
    flow_doc::{from_rich, to_rich},
    model::{Deck, ObjectKind},
};

/// The DOM id of the editing host of the flow document.
pub const HOST_ID: &str = "__azshow_flow";

/// What an edit of the document did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edited {
    /// What the sync wrote into the deck.
    pub report: SyncReport,
    /// The document was built again from the deck (the ids of its bubbles were not the deck's).
    pub reloaded: bool,
}

/// The flow view of one deck.
pub struct FlowSession {
    state: RichTextEditorState,
    /// What `project` gave for the deck when the document was last made or written back.
    projected: Vec<FlowBlock>,
    grave: Graveyard,
}

/// The ids of the bubbles of `blocks`, sorted: what a free bubble moved to the end of its slide does not change.
fn object_ids(blocks: &[FlowBlock]) -> Vec<u64> {
    let mut ids: Vec<u64> = blocks
        .iter()
        .filter_map(|b| match b {
            FlowBlock::Object { element, .. } => Some(*element),
            _ => None,
        })
        .collect();
    ids.sort_unstable();
    ids
}

fn state_of(blocks: &[FlowBlock], words: &dyn Fn(Option<ObjectKind>) -> String) -> RichTextEditorState {
    let mut state = RichTextEditorState::create(to_rich(blocks, words));
    state.host_id = AzString::from(HOST_ID);
    state
}

impl FlowSession {
    /// The session of `deck`: the document made from it, an empty graveyard.
    #[must_use]
    pub fn open(deck: &Deck, words: &dyn Fn(Option<ObjectKind>) -> String) -> Self {
        let projected = project(deck);
        Self {
            state: state_of(&projected, words),
            projected,
            grave: Graveyard::default(),
        }
    }

    /// The editor's state: what the view mounts.
    #[must_use]
    pub fn state(&self) -> &RichTextEditorState {
        &self.state
    }

    /// Whether the deck is not what the document was made from or written into it last.
    #[must_use]
    pub fn is_stale(&self, deck: &Deck) -> bool {
        project(deck) != self.projected
    }

    /// The document made from the deck again (a new state: the caret and the history start over; the
    /// graveyard stays).
    pub fn reload(&mut self, deck: &Deck, words: &dyn Fn(Option<ObjectKind>) -> String) {
        self.projected = project(deck);
        self.state = state_of(&self.projected, words);
    }

    /// The editor reported `state`: its document is written into the deck and kept as it is.
    pub fn edited(
        &mut self,
        deck: &mut Deck,
        state: RichTextEditorState,
        words: &dyn Fn(Option<ObjectKind>) -> String,
    ) -> Edited {
        let typed = from_rich(&state.doc);
        let report = sync_with(deck, &typed, &mut self.grave);
        self.projected = project(deck);
        if object_ids(&typed) == object_ids(&self.projected) {
            self.state = state;
            return Edited { report, reloaded: false };
        }
        self.state = state_of(&self.projected, words);
        Edited { report, reloaded: true }
    }

    /// How many slides and bubbles the graveyard keeps.
    #[must_use]
    pub fn buried(&self) -> (usize, usize) {
        self.grave.len()
    }
}

#[cfg(test)]
#[path = "flow_view_test.rs"]
mod flow_view_test;
