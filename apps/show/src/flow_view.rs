//! The flow view's session: the one document of the whole deck as the shared rich-text editor holds it, and
//! what keeps it, the deck and the deck's undo history in step.
//!
//! - The editor owns the document while the person types: its state (the document, the caret, its undo
//!   steps) is kept as it reports it, and every report is written into the deck
//!   ([`FlowSession::report`], through [`crate::flow::sync_between`]: the slides whose text is another one than before, no other). The document
//!   is not built again from the deck after that, so the caret stays.
//! - What the deck shows is remembered at the same time ([`FlowSession::is_stale`]): when the deck is not
//!   what the last sync left (a command of the ribbon, an undo of the deck, a slide added in the Slides
//!   view), the document is built again from it ([`FlowSession::settle`]).
//! - A sync can leave the deck with a bubble the document does not name by the same id: a bubble that was
//!   pasted twice becomes a copy with an id of its own. Then the document is built again from the deck as
//!   well (the report says so), as the ids in the text must be the deck's.
//! - The slides and bubbles a sync takes out of the deck are kept ([`crate::flow::Graveyard`]): the text of a slide that is typed or pasted
//!   again finds the slide again, with its notes.
//!
//! # One undo history
//!
//! The deck's history ([`crate::editor::Editor`]) is the one history of every view. Each step the rich-text editor records is a step of the
//! deck as well, and an undo or a redo of the editor takes the deck to the very deck it was, notes and objects included. The editor's
//! own steps are the newest ones of the deck's, as long as nothing else changed the deck: a change from anywhere else ends them
//! ([`FlowSession::settle`]), and an undo with none of them left is the deck's own (`flow_ui`).

use azul::{
    str::String as AzString,
    widgets::{RichBlock, RichBlockKind, RichEditGroup, RichTextDoc, RichTextEditorState},
};

use crate::{
    editor::{Editor, UNDO_DEPTH},
    flow::{alignments, is_of, project, sync_between, FlowBlock, Graveyard, SyncReport},
    flow_doc::{from_rich, mark_of, to_rich, Mark, unit_of},
    model::{Deck, ElementKind, ObjectKind},
    text::rich_align,
};

/// The DOM id of the editing host of the flow document.
pub const HOST_ID: &str = "__azshow_flow";

/// How many blocks the editor's undo steps may hold together (each is a copy of the document, and every key pressed copies them all): a long
/// deck keeps fewer steps in the editor. The steps before them are the deck's.
const HISTORY_BLOCKS: usize = 50_000;

/// What an edit of the document did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Edited {
    /// What the sync wrote into the deck.
    pub report: SyncReport,
    /// The document was built again from the deck (the ids of its bubbles were not the deck's), or a line of dashes was drawn as the
    /// line between two slides: the editor has to be mounted again.
    pub reloaded: bool,
    /// The slides or their titles are not what they were: the slide list has to be drawn again.
    pub titles: bool,
}

/// The flow view of one deck.
pub struct FlowSession {
    state: RichTextEditorState,
    /// What `project` gave for the deck when the document was last made or written back.
    projected: Vec<FlowBlock>,
    /// What the document said when it and the deck were last the same: an edit is what it says other than that.
    said: Vec<FlowBlock>,
    grave: Graveyard,
    /// `Editor::steps` when the deck and the document were last brought together: another number says that something else changed the deck.
    seen: u64,
    /// How many of the newest undo steps of the deck are the editor's.
    mine: usize,
    /// How many of the redo steps of the deck are.
    undone: usize,
    /// The last report was an undo or a redo of the editor (`Self::take_stepped`).
    stepped: bool,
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

/// The rules and the titles of `blocks`: what the slide list shows.
fn titles(blocks: &[FlowBlock]) -> impl Iterator<Item = &FlowBlock> {
    blocks.iter().filter(|b| matches!(b, FlowBlock::Rule | FlowBlock::Heading { level: 1, .. }))
}

fn state_of(blocks: &[FlowBlock], words: &dyn Fn(Option<ObjectKind>) -> String) -> RichTextEditorState {
    let mut state = RichTextEditorState::create(to_rich(blocks, words));
    state.host_id = AzString::from(HOST_ID);
    state.history.limit = (HISTORY_BLOCKS / blocks.len().max(1)).clamp(4, UNDO_DEPTH);
    state
}

/// How many undo and redo steps the editor has.
fn depth(state: &RichTextEditorState) -> (usize, usize) {
    (state.history.undo_stack.as_ref().len(), state.history.redo_stack.as_ref().len())
}

fn text_of(block: &RichBlock) -> String {
    block.runs.as_ref().iter().map(|r| r.text.as_str()).collect()
}

/// The blocks of slide `slide` in `blocks`, with the index each has there.
fn slide_blocks(blocks: &[FlowBlock], slide: usize) -> Vec<(usize, &FlowBlock)> {
    let mut at = 0;
    let mut out = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if *block == FlowBlock::Rule {
            at += 1;
        } else if at == slide {
            out.push((index, block));
        } else if at > slide {
            break;
        }
    }
    out
}

/// Draws the paragraphs of dashes in the document as the lines between slides they are. The one that is being typed stays text until the
/// person goes on (Enter, a paste, another paragraph): the caret is in it. The empty paragraph Enter leaves under it is the title of the
/// new slide; when the slide has a title already it is not needed. A paragraph typed or pasted as a setting becomes the unit it is
/// ([`unit_of`]) at the same moment. Whether anything was drawn.
fn draw_rules(state: &mut RichTextEditorState) -> bool {
    let typing = match state.history.group {
        RichEditGroup::Typing(block) | RichEditGroup::Deleting(block) => Some(block),
        RichEditGroup::None => None,
    };
    let is_dashes = |block: &RichBlock| block.kind == RichBlockKind::Paragraph && mark_of(block) == Mark::Rule;
    let found = state.doc.blocks.as_ref().iter().enumerate().any(|(i, b)| Some(i) != typing && (is_dashes(b) || unit_of(b).is_some()));
    if !found {
        return false;
    }
    let is_title = |block: Option<&RichBlock>| block.is_some_and(|b| b.kind == RichBlockKind::Heading(1));
    let is_empty = |block: Option<&RichBlock>| block.is_some_and(|b| b.kind == RichBlockKind::Paragraph && text_of(b).is_empty());
    let old: Vec<RichBlock> = state.doc.blocks.as_ref().to_vec();
    let mut blocks: Vec<RichBlock> = Vec::with_capacity(old.len() + 1);
    let mut i = 0;
    while i < old.len() {
        let mut block = old[i].clone();
        i += 1;
        if Some(i - 1) == typing || !is_dashes(&block) {
            let unit = unit_of(&block).filter(|_| Some(i - 1) != typing);
            blocks.push(unit.unwrap_or(block));
            continue;
        }
        block.kind = RichBlockKind::Rule;
        block.runs = Vec::new().into();
        blocks.push(block);
        if is_empty(old.get(i)) || i == old.len() {
            let mut title = old.get(i).cloned().unwrap_or_else(|| old[i - 1].clone());
            i += 1;
            if !is_title(old.get(i)) {
                title.kind = RichBlockKind::Heading(1);
                title.align = rich_align(crate::model::Align::Left);
                title.runs = Vec::new().into();
                blocks.push(title);
            }
        }
    }
    state.doc = RichTextDoc::create_from_blocks(blocks);
    true
}

impl FlowSession {
    /// The session of `deck`: the document made from it, an empty graveyard.
    #[must_use]
    pub fn open(deck: &Deck, words: &dyn Fn(Option<ObjectKind>) -> String) -> Self {
        let projected = project(deck);
        let state = state_of(&projected, words);
        Self {
            said: from_rich(&state.doc),
            state,
            projected,
            grave: Graveyard::default(),
            seen: 0,
            mine: 0,
            undone: 0,
            stepped: false,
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

    /// The document made from the deck again (a new state: the caret and the editor's steps start over; the
    /// graveyard stays).
    pub fn reload(&mut self, deck: &Deck, words: &dyn Fn(Option<ObjectKind>) -> String) {
        self.make(deck, words);
        self.mine = 0;
        self.undone = 0;
    }

    /// The document made from the deck.
    fn make(&mut self, deck: &Deck, words: &dyn Fn(Option<ObjectKind>) -> String) {
        self.projected = project(deck);
        self.state = state_of(&self.projected, words);
        self.said = from_rich(&self.state.doc);
    }

    /// Before the document is shown: when something else than the editor changed the deck, the document is made again if it does not show what
    /// the deck has now, and the editor's undo steps end either way (the step before the change is the deck's to undo).
    pub fn settle(&mut self, ed: &Editor, words: &dyn Fn(Option<ObjectKind>) -> String) {
        if self.is_stale(&ed.deck) {
            self.reload(&ed.deck, words);
        } else if self.seen != ed.steps {
            self.state.history.clear();
            self.mine = 0;
            self.undone = 0;
        }
        self.seen = ed.steps;
    }

    /// The editor reported `state` of the deck of `ed`: the step it made, took back or made again is one of the deck's history too, and its
    /// document is written into the deck.
    pub fn report(
        &mut self,
        ed: &mut Editor,
        mut state: RichTextEditorState,
        words: &dyn Fn(Option<ObjectKind>) -> String,
    ) -> Edited {
        if state.doc == self.state.doc {
            // the caret, a format for what is typed next: the deck is as it was
            self.state = state;
            return Edited::default();
        }
        if self.seen != ed.steps {
            self.seen = ed.steps;
            self.mine = 0;
            self.undone = 0;
        }
        let ((undo_before, redo_before), (undo_now, redo_now)) = (depth(&self.state), depth(&state));
        let redone = redo_now < redo_before
            && self.state.history.redo_stack.as_ref().get(redo_now).is_some_and(|doc| *doc == state.doc);
        // an undo of the Enter gives the dashes back as text: drawing them would make the undo do nothing
        let walks = redo_now > redo_before || redone;
        // the deck a step of the editor goes back to is the one its document was made for: nothing is left to write
        let mut deck_is_there = false;
        if redo_now > redo_before {
            self.stepped = true;
            let back = undo_before.saturating_sub(undo_now).max(1);
            if back <= self.mine {
                for _ in 0..back {
                    let _ = ed.flow_undo();
                }
                self.mine -= back;
                self.undone += back;
                deck_is_there = true;
            } else {
                self.new_step(ed);
            }
        } else if redone {
            self.stepped = true;
            let forward = redo_before - redo_now;
            if forward <= self.undone {
                for _ in 0..forward {
                    let _ = ed.flow_redo();
                }
                self.undone -= forward;
                self.mine += forward;
                deck_is_there = true;
            } else {
                self.new_step(ed);
            }
        } else {
            let docs = state.history.undo_stack.as_ref();
            // a full history drops its oldest step for a new one: the number stays and the newest is another
            let full = undo_now == undo_before && docs.last() != self.state.history.undo_stack.as_ref().last();
            let steps = undo_now.saturating_sub(undo_before).max(usize::from(full || self.mine == 0));
            let first = undo_now.saturating_sub(steps);
            for n in 0..steps {
                // what was typed and not reported before a command ran is a step of its own
                if let Some(doc) = docs.get(first + n).filter(|_| n > 0) {
                    let typed = from_rich(doc);
                    let _ = sync_between(&mut ed.deck, &self.said, &typed, &mut self.grave);
                    self.said = typed;
                }
                self.new_step(ed);
            }
        }
        let edited = if deck_is_there && is_of(&from_rich(&state.doc), &ed.deck) {
            self.adopted(&ed.deck, state)
        } else {
            let drawn = !walks && draw_rules(&mut state);
            let mut edited = self.write(&mut ed.deck, state, words, drawn);
            edited.reloaded |= drawn;
            edited
        };
        ed.after_flow();
        edited
    }

    /// The deck as it is now is what the next undo goes back to.
    fn new_step(&mut self, ed: &mut Editor) {
        ed.flow_step();
        self.mine = (self.mine + 1).min(UNDO_DEPTH);
        self.undone = 0;
    }

    /// Whether the last report was an undo or a redo.
    #[must_use]
    pub const fn has_stepped(&self) -> bool {
        self.stepped
    }

    /// Whether the last report was an undo or a redo; asked once. The key that made it is heard by the window's view after the editor, and
    /// must not undo a second time.
    pub fn take_stepped(&mut self) -> bool {
        core::mem::take(&mut self.stepped)
    }

    /// The editor's document `state` is the one of the deck as it is: nothing is written.
    fn adopted(&mut self, deck: &Deck, state: RichTextEditorState) -> Edited {
        let before = core::mem::replace(&mut self.projected, project(deck));
        self.said = from_rich(&state.doc);
        self.state = state;
        Edited { titles: !titles(&before).eq(titles(&self.projected)), ..Edited::default() }
    }

    /// The editor's document `state` is written into the deck and kept as it is. It is made again from the deck when it does not name the deck's
    /// objects or when a text was cut: what is shown is what is kept. A slide that got another layout shows the alignment its text has now.
    pub fn edited(&mut self, deck: &mut Deck, state: RichTextEditorState, words: &dyn Fn(Option<ObjectKind>) -> String) -> Edited {
        self.write(deck, state, words, false)
    }

    /// [`Self::edited`]; `drawn` says that a line of dashes became a new slide just now: its empty title has the alignment of the layout.
    fn write(
        &mut self,
        deck: &mut Deck,
        mut state: RichTextEditorState,
        words: &dyn Fn(Option<ObjectKind>) -> String,
        drawn: bool,
    ) -> Edited {
        let typed = from_rich(&state.doc);
        let (report, mut realigned) = sync_between(deck, &self.said, &typed, &mut self.grave);
        if drawn {
            realigned = (0..deck.slides.len()).filter(|n| realigned.contains(n) || deck.slides[*n].title().is_empty()).collect();
        }
        let before = core::mem::replace(&mut self.projected, project(deck));
        let titles = !titles(&before).eq(titles(&self.projected));
        if report.text_cut > 0 || object_ids(&typed) != object_ids(&self.projected) {
            self.make(deck, words);
            return Edited { report, reloaded: true, titles };
        }
        let mut reloaded = false;
        // the blocks of the document are the ones read from it, but for what a slide has no place for (a table of the editor)
        if typed.len() == state.doc.blocks.as_ref().len() {
            for slide in realigned {
                let (places, there): (Vec<usize>, Vec<FlowBlock>) =
                    slide_blocks(&typed, slide).into_iter().map(|(index, block)| (index, block.clone())).unzip();
                let shown: Vec<FlowBlock> = slide_blocks(&self.projected, slide).into_iter().map(|(_, block)| block.clone()).collect();
                for (n, align) in alignments(&there, &shown) {
                    if let Some(block) = places.get(n).and_then(|&index| state.doc.blocks.get_mut(index)) {
                        block.align = rich_align(align);
                        reloaded = true;
                    }
                }
            }
        }
        self.said = from_rich(&state.doc);
        self.state = state;
        Edited { report, reloaded, titles }
    }

    /// How many slides and bubbles the graveyard keeps.
    #[must_use]
    pub fn buried(&self) -> (usize, usize) {
        self.grave.len()
    }

    /// The slide that block `block` of the document belongs to.
    #[must_use]
    pub fn slide_of(&self, block: usize) -> usize {
        self.state.doc.blocks.as_ref().iter().take(block).filter(|b| mark_of(b) == Mark::Rule).count()
    }

    /// The blocks the document has when it is shown next: the ones it has now, or the ones made from the deck when the deck changed.
    #[must_use]
    pub fn blocks(&self, deck: &Deck) -> Vec<FlowBlock> {
        let now = project(deck);
        if now == self.projected {
            from_rich(&self.state.doc)
        } else {
            now
        }
    }

    /// Whether nothing but the editor changed the deck since the document was last brought together with it: the newest undo step is the
    /// editor's.
    #[must_use]
    pub const fn is_newest(&self, ed: &Editor) -> bool {
        self.seen == ed.steps
    }

    /// Puts `elements`, which were just added to the current slide of the deck, into the text after block `after` of the document. A shape, a
    /// text box and a group stand where their frames say: their bubbles are at the end of the slide.
    pub fn put_objects(&mut self, ed: &mut Editor, elements: &[u64], after: usize) {
        let mut blocks = from_rich(&self.state.doc);
        let mut at = (after + 1).min(blocks.len());
        for &id in elements {
            let Some(element) = ed.slide().element(id) else {
                continue;
            };
            let free = match element.kind {
                ElementKind::Shape { .. } | ElementKind::Group { .. } => true,
                ElementKind::Text { .. } => element.anchor.is_none(),
                _ => false,
            };
            blocks.insert(at, FlowBlock::Object { element: id, kind: None, free, detail: String::new() });
            at += 1;
        }
        let _ = sync_between(&mut ed.deck, &self.said, &blocks, &mut self.grave);
    }
}

#[cfg(test)]
#[path = "flow_view_test.rs"]
mod flow_view_test;
