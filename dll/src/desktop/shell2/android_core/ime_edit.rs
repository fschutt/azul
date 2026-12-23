//! What a soft keyboard does to the focused field (Android's `InputConnection`, an iPhone's `UIKeyInput`), applied to the engine's
//! text. No system in it.
//!
//! A phone's keyboard writes nearly every word as a COMPOSITION: `setComposingText("H")`, `("Ha")`, ..., and only a space, a
//! suggestion or Enter commits it. In Android the composed letters ARE text of the field, with a mark on them, and so they are
//! here: every letter is an edit, the app hears it at once (a search looks, "Send" sends the last word, a page that is saved has
//! it), and the end of a composition only takes the mark away ([`Composition::region`]). A letter that is added to a bold word
//! touches nothing but its place, so the word stays bold.
//!
//! The keyboard keeps its own copy of the field and counts in it. [`Composition::believes`] is that copy: where the field holds
//! something else (the app wrote, a filter took a letter away) the keyboard has to start anew.

use azul_core::{
    dom::{DomId, DomNodeId},
    events::ProcessEventResult,
    window::VirtualKeyCode,
};
use azul_layout::{
    form::InputPurpose,
    window::{utf16_offset_to_byte, LayoutWindow},
};

use super::ime::{surrounding_ranges, ImeMirror, DELETE_BACKWARD};
use crate::desktop::shell2::common::event::PlatformWindow;

/// One call of the keyboard. Offsets and counts are UTF-16 units of the field's text ([`ImeMirror::text`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImeEdit {
    /// `commitText`: takes the place of the composition, else of the selection.
    Commit(String),
    /// `setComposingText`. `cursor > 0` counts from the end of the text, else from its start.
    Compose { text: String, cursor: i32 },
    /// `setComposingRegion`: this part of the text is composed from now on.
    Region { start: i32, end: i32 },
    /// `finishComposingText`.
    Finish,
    /// `setSelection`.
    Select { start: i32, end: i32 },
    /// `deleteSurroundingText`, or `deleteSurroundingTextInCodePoints`.
    Delete { before: i32, after: i32, code_points: bool },
    /// The Enter key, also as the action of the field ("Done", "Search").
    Enter,
    /// The Backspace key.
    Backspace,
}

/// What the shell does after an edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    /// Nothing changed.
    Nothing,
    /// The pass that tells the app of the edit.
    Pass,
    /// That pass, if the edit changed something (`edited`), then this key as a keyboard's: the field hears it, a form is sent, a
    /// paragraph is split or joined.
    Key { edited: bool, key: VirtualKeyCode },
}

/// The keyboard's side of the focused field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Composition {
    /// The part of the field's text that is being composed, in bytes.
    region: Option<(usize, usize)>,
    /// The text of the field as the keyboard has it.
    believes: String,
    /// The keyboard has to start anew, whatever the text says.
    restart: bool,
    /// Where the caret goes once the pass has put the last edit into the text.
    caret: Option<usize>,
}

impl Composition {
    /// The part of the text that is being composed.
    #[must_use]
    pub const fn region(&self) -> Option<(usize, usize)> {
        self.region
    }

    /// The text of the field as the keyboard has it.
    #[must_use]
    pub fn believes(&self) -> &str {
        &self.believes
    }

    /// Whether the keyboard has to start anew although its text is right.
    #[must_use]
    pub const fn wants_restart(&self) -> bool {
        self.restart
    }

    /// The keyboard was told of the field as it is, with `text` in it. It started anew (`restarted`), and composes nothing then.
    pub fn told(&mut self, text: &str, restarted: bool) {
        if self.believes != text {
            self.believes = text.to_string();
            self.region = None;
        }
        if restarted {
            self.region = None;
        }
        self.restart = false;
    }

    /// Another field has the focus, or none.
    pub fn forget(&mut self) {
        *self = Self { restart: true, ..Self::default() };
    }

    /// Applies `edit` to the focused field of `lw`.
    pub fn apply(&mut self, lw: &mut LayoutWindow, edit: &ImeEdit) -> After {
        let text = lw.ime_document().0;
        if text != self.believes {
            // The app wrote since: the marks are on another text.
            (self.region, self.restart) = (None, true);
            self.believes.clone_from(&text);
        }
        match edit {
            ImeEdit::Commit(typed) if is_line_break(typed) => self.press(lw, VirtualKeyCode::Return),
            ImeEdit::Enter => self.press(lw, VirtualKeyCode::Return),
            ImeEdit::Backspace => self.press(lw, VirtualKeyCode::Back),
            ImeEdit::Commit(typed) => self.write(lw, &text, typed, None),
            ImeEdit::Compose { text: typed, cursor } => self.write(lw, &text, typed, Some(*cursor)),
            ImeEdit::Region { start, end } => {
                let (from, to) = bytes_of(&text, *start, *end);
                self.region = (from < to).then_some((from, to));
                After::Nothing
            }
            ImeEdit::Finish => {
                self.region = None;
                After::Nothing
            }
            ImeEdit::Select { start, end } => {
                let (from, to) = bytes_of(&text, *start, *end);
                if lw.set_focused_selection_from_byte_range(from, to) {
                    After::Pass
                } else {
                    After::Nothing
                }
            }
            ImeEdit::Delete { before, after, code_points } => self.delete_around(lw, &text, (*before, *after), *code_points),
        }
    }

    /// The pass has put the edit into the text: the caret goes where the keyboard has it. A field that made something else of the
    /// edit keeps its own.
    pub fn after_the_pass(&mut self, lw: &mut LayoutWindow) {
        let Some(caret) = self.caret.take() else {
            return;
        };
        if lw.ime_document().0 == self.believes && selection_of(lw, self.believes.len()) != (caret, caret) {
            let _ = lw.set_focused_selection_from_byte_range(caret, caret);
        }
    }

    /// A key instead of an edit. What it does to the text is not the keyboard's to know.
    fn press(&mut self, lw: &mut LayoutWindow, key: VirtualKeyCode) -> After {
        (self.region, self.restart) = (None, true);
        After::Key { edited: finish_preedit(lw), key }
    }

    /// `typed` takes the place of the composed part, else of the selection; it is composed itself when there is a `cursor`.
    fn write(&mut self, lw: &mut LayoutWindow, text: &str, typed: &str, cursor: Option<i32>) -> After {
        if let Some((from, to)) = lw.ime_document().1 {
            // An iPhone's marked text gives way to what it became.
            if let (Some(head), Some(tail)) = (text.get(..from), text.get(to..)) {
                self.believes = [head, typed, tail].concat();
            }
            if lw.ime_commit(typed) {
                let _ = lw.record_text_input(typed);
            }
            return After::Pass;
        }
        let (from, to) = self.region.take().unwrap_or_else(|| selection_of(lw, text.len()));
        let (Some(head), Some(old), Some(tail)) = (text.get(..from), text.get(from..to), text.get(to..)) else {
            return After::Nothing;
        };
        self.believes = [head, typed, tail].concat();
        self.region = (cursor.is_some() && !typed.is_empty()).then_some((from, from + typed.len()));
        self.caret = Some(if cursor.is_some_and(|c| c <= 0) { from } else { from + typed.len() });

        // Only what is new is written: the rest of the word keeps its format and its marks.
        let (skip, keep) = common_ends(old, typed);
        let (mut a, mut b, mut put) = (from + skip, to - keep, &typed[skip..typed.len() - keep]);
        let _ = lw.set_focused_selection_from_byte_range(a, b);
        if selection_of(lw, text.len()) != (a, b) {
            // The difference lies inside of one character (an emoji and its variant): the whole word is written.
            (a, b, put) = (from, to, typed);
            let _ = lw.set_focused_selection_from_byte_range(a, b);
        }
        if !put.is_empty() {
            let _ = lw.record_text_input(put);
        } else if a < b {
            delete_selected(lw);
        }
        After::Pass
    }

    fn delete_around(&mut self, lw: &mut LayoutWindow, text: &str, counts: (i32, i32), code_points: bool) -> After {
        let selection = selection_of(lw, text.len());
        let (before, after) = surrounding_ranges(text, selection, self.region, counts, code_points);
        // The keyboard sees one paragraph. At its beginning Backspace joins it to the one before, and a selection over several is
        // deleted as a whole.
        let at_the_beginning = before.0 == before.1 && after.0 == after.1 && selection.0 == selection.1 && self.region.is_none();
        if counts.0 > 0 && (at_the_beginning || lw.text_edit_manager.get_cross_block_selection().is_some()) {
            return self.press(lw, VirtualKeyCode::Back);
        }
        let (Some(head), Some(middle), Some(tail)) = (text.get(..before.0), text.get(before.1..after.0), text.get(after.1..)) else {
            return After::Nothing;
        };
        self.believes = [head, middle, tail].concat();
        // (A whole character goes where the keyboard counted a part of one: what is gone is measured.)
        let mut length = text.len();
        let mut take = |lw: &mut LayoutWindow, (from, to): (usize, usize)| {
            if from < to && lw.set_focused_selection_from_byte_range(from, to) {
                delete_selected(lw);
            }
            let was = core::mem::replace(&mut length, lw.ime_document().0.len());
            was.saturating_sub(length)
        };
        let gone_after = take(lw, after);
        let gone = take(lw, before);
        if gone_after + gone == 0 {
            return After::Nothing;
        }
        let moved = |at: usize| at.saturating_sub(gone);
        let _ = lw.set_focused_selection_from_byte_range(moved(selection.0), moved(selection.1));
        self.region = self.region.map(|(from, to)| (moved(from), moved(to)));
        After::Pass
    }
}

/// Applies `edit` to the field of `window` that has the focus, with the passes it asks for; `follow` is what the shell does with
/// the result of one.
pub fn apply_edit<W: PlatformWindow>(
    window: &mut W,
    composition: &mut Composition,
    edit: &ImeEdit,
    mut follow: impl FnMut(&mut W, ProcessEventResult),
) {
    window.snapshot_window_state_baseline("ime.edit");
    let Some(after) = window.get_layout_window_mut().map(|lw| composition.apply(lw, edit)) else {
        return;
    };
    if matches!(after, After::Pass | After::Key { edited: true, .. }) {
        let result = window.process_window_events(0);
        if let Some(lw) = window.get_layout_window_mut() {
            composition.after_the_pass(lw);
        }
        follow(window, result);
    }
    if let After::Key { key, .. } = after {
        let result = window.press_shortcut_keys(&[key], "ime.key");
        follow(window, result);
    }
}

/// The marked text of an iPhone stays in its field, before something else than the keyboard changes the caret or the focus.
pub fn keep_marked_text<W: PlatformWindow>(window: &mut W, mut follow: impl FnMut(&mut W, ProcessEventResult)) {
    if window.get_layout_window_mut().is_none_or(|lw| preedit(lw).is_none()) {
        return;
    }
    window.snapshot_window_state_baseline("ime.keep_marked_text");
    if window.get_layout_window_mut().is_some_and(finish_preedit) {
        let result = window.process_window_events(0);
        follow(window, result);
    }
}

/// The preedit becomes text. Answers whether there was one.
fn finish_preedit(lw: &mut LayoutWindow) -> bool {
    let Some(word) = preedit(lw) else {
        return false;
    };
    if lw.ime_commit(&word) {
        let _ = lw.record_text_input(&word);
    }
    true
}

/// The IME's view of the focused field. `field` is its number, `hints` and `selection_rect` what the shell knows of it.
#[must_use]
pub fn mirror_of(
    lw: &LayoutWindow,
    composition: &Composition,
    field: i32,
    hints: i32,
    selection_rect: Option<(i32, i32, i32, i32)>,
) -> ImeMirror {
    let (text, marked) = lw.ime_document();
    let selection = match marked {
        Some((from, to)) => {
            let caret = lw.text_edit_manager.preedit().and_then(|c| c.cursor()).map_or(usize::MAX, |(_, end)| end);
            let caret = from.saturating_add(caret).min(to);
            (caret, caret)
        }
        None => selection_of(lw, text.len()),
    };
    let composing = marked.or_else(|| composition.region().filter(|_| composition.believes() == text));
    ImeMirror { active: true, field, text, selection, composing, selection_rect, hints }
}

/// Which field has the focus, as a number that is another one for another field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FieldNumber {
    key: Option<(DomId, u64)>,
    number: i32,
}

impl FieldNumber {
    /// The number of the field that has the focus now, and its node; `None` while none has it.
    pub fn of(&mut self, lw: &LayoutWindow) -> Option<(i32, DomNodeId)> {
        let focused = lw.focus_manager.get_focused_node().copied()?;
        lw.find_contenteditable_host(focused)?;
        // The key of the field outlives a rebuild of the page, its node number does not.
        let session = lw.text_edit_manager.multi_cursor.as_ref().map(|session| session.contenteditable_key);
        let node = focused.node.into_crate_internal().map_or(0, |node| node.index() as u64);
        let key = Some((focused.dom, session.unwrap_or(node)));
        if self.key != key {
            self.key = key;
            self.number = self.number.wrapping_add(1);
        }
        Some((self.number, focused))
    }
}

/// `purpose | (multiline << 8)` of the field `node`: what the keyboard shows (`NativeTextBridge.nativeGetState`).
#[must_use]
pub fn hints_of(lw: &LayoutWindow, node: DomNodeId) -> i32 {
    let purpose = azul_layout::form::input_purpose(node, &lw.layout_results) as i32;
    purpose | (i32::from(azul_layout::form::is_multiline(node, &lw.layout_results)) << 8)
}

/// Whether the hints are those of a password: the field holds dots, and no keyboard has to believe in them.
#[must_use]
pub const fn is_password(hints: i32) -> bool {
    hints & 0xFF == InputPurpose::Password as i32
}

/// The preedit, when there is one.
#[must_use]
pub fn preedit(lw: &LayoutWindow) -> Option<String> {
    lw.text_edit_manager.preedit_text().map(String::from).filter(|text| !text.is_empty())
}

/// The selection of the field in bytes, first end first; the end of the text where there is no caret yet.
fn selection_of(lw: &LayoutWindow, len: usize) -> (usize, usize) {
    let (a, b) = lw.focused_selection_byte_range().unwrap_or((len, len));
    (a.min(b).min(len), a.max(b).min(len))
}

/// Deletes the selected text; a caret alone deletes nothing.
pub fn delete_selected(lw: &mut LayoutWindow) {
    let selected = lw.focused_selection_byte_range().is_some_and(|(a, b)| a != b);
    if let Some(focused) = lw.focus_manager.get_focused_node().copied().filter(|_| selected) {
        let _ = lw.delete_selection(focused, DELETE_BACKWARD);
    }
}

/// How many bytes `old` and `new` have in common at their beginning and, behind that, at their end.
fn common_ends(old: &str, new: &str) -> (usize, usize) {
    let start: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
    let ends = old[start..].chars().rev().zip(new[start..].chars().rev());
    (start, ends.take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum())
}

/// Two offsets of the keyboard as bytes of `text`, first end first, held inside of it.
fn bytes_of(text: &str, start: i32, end: i32) -> (usize, usize) {
    let byte = |units: i32| utf16_offset_to_byte(text, usize::try_from(units).unwrap_or(0));
    let (a, b) = (byte(start), byte(end));
    (a.min(b), a.max(b))
}

/// Enter, as the keyboards write it into a field of many lines.
#[must_use]
pub fn is_line_break(text: &str) -> bool {
    matches!(text, "\n" | "\r" | "\r\n")
}

#[cfg(test)]
#[path = "ime_edit_test.rs"]
mod tests;
