//! Android IME text bridge translating UTF-8 byte offsets to Java UTF-16 code units.
//!
//! Android's `InputConnection` (`getTextBeforeCursor`, `deleteSurroundingText`, etc.) indexes in
//! UTF-16 code units, while the engine stores UTF-8 and byte offsets. Reads from [`ImeMirror`]
//! snapshots published by the loop thread so UI-thread IME queries never race with layout rebuilds.

/// The focused editable's state, as the IME sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImeMirror {
    /// An editable has the focus (when not, the IME is shown an empty, plain text field).
    pub active: bool,
    /// Which one: a field that takes the focus from another has another number.
    pub field: i32,
    /// The editable's whole text, the text that is being composed in its place.
    pub text: String,
    /// The selection as byte offsets into `text`, on char boundaries; both ends the caret when nothing is selected.
    pub selection: (usize, usize),
    /// The part of `text` that is being composed.
    pub composing: Option<(usize, usize)>,
    /// Selection bounds in physical pixels `(left, top, width, height)` for the floating toolbar.
    pub selection_rect: Option<(i32, i32, i32, i32)>,
    /// `purpose | (multiline << 8)` of the focused control (`NativeTextBridge.nativeGetState`).
    pub hints: i32,
}

/// Where the selection and the composition are, in UTF-16 units of the field's text: the numbers of
/// `InputMethodManager.updateSelection`. -1 for no composition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImeSelection {
    pub start: i32,
    pub end: i32,
    pub composing_start: i32,
    pub composing_end: i32,
}

/// What the IME has to hear after the loop's turn. An IME keeps its own copy of the field: one that hears nothing goes on
/// composing a word that is done, in the next field too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImeNews {
    /// It knows.
    Nothing,
    /// The caret or the composition is somewhere else (`updateSelection`).
    Selection(ImeSelection),
    /// Another field, or the app changed the text by itself: what the IME remembers is wrong (`restartInput`).
    Restart,
}

/// What the IME has to hear when the field was `told` and is `now`. The IME `believes` that the field holds this text: what it was
/// told, and its own edits since. `restart`: it has to start anew for another reason (a key was pressed for it, and what that did
/// it cannot know).
#[must_use]
pub fn ime_news(told: &ImeMirror, now: &ImeMirror, believes: &str, restart: bool) -> ImeNews {
    if !now.active {
        return ImeNews::Nothing;
    }
    if restart || !told.active || told.field != now.field || told.hints != now.hints || now.text != believes {
        return ImeNews::Restart;
    }
    let (told, now) = (told.units(), now.units());
    if told == now {
        ImeNews::Nothing
    } else {
        ImeNews::Selection(now)
    }
}

/// UTF-16 code units of `s`.
#[must_use]
pub fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// The longest suffix of `s` of at most `n` UTF-16 units that starts on a char (a surrogate pair is
/// never cut in half).
#[must_use]
pub fn last_utf16_units(s: &str, n: usize) -> &str {
    let mut units = 0;
    let mut start = s.len();
    for (index, c) in s.char_indices().rev() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        start = index;
    }
    &s[start..]
}

/// The longest prefix of `s` of at most `n` UTF-16 units that ends on a char.
#[must_use]
pub fn first_utf16_units(s: &str, n: usize) -> &str {
    let mut units = 0;
    let mut end = 0;
    for (index, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            break;
        }
        end = index + c.len_utf8();
    }
    &s[..end]
}

/// Direction passed to `LayoutWindow::delete_selection(node, forward)` for Backspace
/// (`false`, matching `CallbackChange::DeleteBackward` and desktop shells to delete before the caret).
pub const DELETE_BACKWARD: bool = false;
/// See [`DELETE_BACKWARD`]: direction for the Delete key (deletes after the caret).
pub const DELETE_FORWARD: bool = true;

/// Converts `InputConnection.deleteSurroundingText(before, after)` UTF-16 counts into
/// `(backward_chars, forward_chars)` whole-character deletion counts for `delete_selection`.
#[must_use]
pub fn surrounding_delete_plan(
    text_before_caret: &str,
    text_after_caret: &str,
    before_units: i32,
    after_units: i32,
) -> (usize, usize) {
    let units = |n: i32| usize::try_from(n).unwrap_or(0);
    (
        chars_covering_units_at_end(text_before_caret, units(before_units)),
        chars_covering_units_at_start(text_after_caret, units(after_units)),
    )
}

/// The byte ranges `deleteSurroundingText(before, after)` takes out of `text`, before and after: around the selection AND the
/// composition, neither of which it touches (AOSP `BaseInputConnection`). The counts are UTF-16 units, or code points.
#[must_use]
pub fn surrounding_ranges(
    text: &str,
    selection: (usize, usize),
    composing: Option<(usize, usize)>,
    (before, after): (i32, i32),
    code_points: bool,
) -> ((usize, usize), (usize, usize)) {
    let from = composing.map_or(selection.0, |c| c.0.min(selection.0));
    let to = composing.map_or(selection.1, |c| c.1.max(selection.1));
    let (Some(head), Some(tail)) = (text.get(..from), text.get(to..)) else {
        return ((from, from), (to, to));
    };
    let count = |n: i32| usize::try_from(n).unwrap_or(0);
    let (chars_before, chars_after) = if code_points {
        (count(before), count(after))
    } else {
        surrounding_delete_plan(head, tail, before, after)
    };
    let start = head.char_indices().rev().take(chars_before).last().map_or(from, |(i, _)| i);
    let end = tail.char_indices().nth(chars_after).map_or(text.len(), |(i, _)| to + i);
    ((start, from), (to, end))
}

/// Counts whole characters covering `units` UTF-16 code units at the end of `s`
/// (splitting inside a surrogate pair expands to include the entire character).
#[must_use]
pub fn chars_covering_units_at_end(s: &str, units: usize) -> usize {
    let mut covered = 0;
    let mut chars = 0;
    for c in s.chars().rev() {
        if covered >= units {
            break;
        }
        covered += c.len_utf16();
        chars += 1;
    }
    chars
}

/// How many whole chars cover `units` UTF-16 units at the start of `s` (the delete after the caret).
#[must_use]
pub fn chars_covering_units_at_start(s: &str, units: usize) -> usize {
    let mut covered = 0;
    let mut chars = 0;
    for c in s.chars() {
        if covered >= units {
            break;
        }
        covered += c.len_utf16();
        chars += 1;
    }
    chars
}

impl ImeMirror {
    /// `getTextBeforeCursor(n)`: up to `n` UTF-16 units before the caret.
    #[must_use]
    pub fn text_before_cursor(&self, n: i32) -> String {
        let head = self.text.get(..self.selection.0.min(self.text.len())).unwrap_or_default();
        last_utf16_units(head, usize::try_from(n).unwrap_or(0)).to_string()
    }

    /// `getTextAfterCursor(n)`: up to `n` UTF-16 units after the caret.
    #[must_use]
    pub fn text_after_cursor(&self, n: i32) -> String {
        let tail = self.text.get(self.selection.1.min(self.text.len())..).unwrap_or_default();
        first_utf16_units(tail, usize::try_from(n).unwrap_or(0)).to_string()
    }

    /// Returns `None` when the selection is empty (IME treats `Some("")` as an empty active selection).
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        self.text.get(self.selection.0..self.selection.1).filter(|s| !s.is_empty()).map(str::to_string)
    }

    /// The selection and the composition in UTF-16 units.
    #[must_use]
    pub fn units(&self) -> ImeSelection {
        let units = |byte: usize| {
            let head = self.text.get(..byte).unwrap_or(&self.text);
            i32::try_from(utf16_len(head)).unwrap_or(i32::MAX)
        };
        ImeSelection {
            start: units(self.selection.0),
            end: units(self.selection.1),
            composing_start: self.composing.map_or(-1, |c| units(c.0)),
            composing_end: self.composing.map_or(-1, |c| units(c.1)),
        }
    }
}

/// Packs selection bounds into a `jlong` for `NativeTextBridge.nativeGetSelectionRect`:
/// four 16-bit fields `x | y | w | h` clamped to `0..=65535` (width/height >= 1), or `0` if none.
#[must_use]
pub fn pack_rect(rect: Option<(i32, i32, i32, i32)>) -> i64 {
    let Some((x, y, w, h)) = rect else {
        return 0;
    };
    let clamp = |v: i32| i64::from(v.clamp(0, 65_535));
    (clamp(x) << 48) | (clamp(y) << 32) | (clamp(w).max(1) << 16) | clamp(h).max(1)
}

#[cfg(test)]
#[path = "ime_test.rs"]
mod tests;
