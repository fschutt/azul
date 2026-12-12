//! The popup over the editor: the list of completions and the card of a hover, both set at the caret. This is what
//! they hold and where they stand; the boxes they are drawn in are [`crate::popup_view`], what keys and clicks do
//! to them is [`crate::popup_ops`]. Plain Rust over the index's answers; no window in it.

use azul_codeindex::query::{Completion, CompletionKind, Hover};

use crate::nav;

/// The most items a list keeps (the rest is cut, and what is typed narrows the list again).
pub const MAX_ITEMS: usize = 100;
/// The rows of a list seen at once (the others are scrolled to).
pub const MAX_ROWS: usize = 8;
/// The lines of documentation a card shows.
pub const CARD_DOC_LINES: usize = 10;
/// The longest line (characters) of a card.
pub const CARD_LINE_CHARS: usize = 300;
/// The longest detail (characters) of a row after its name.
pub const DETAIL_CHARS: usize = 80;

/// The space between the gutter's digits and its edge, px: the code view's own (it keeps it private).
pub const GUTTER_PAD: f32 = 10.0;
/// The space between the gutter and the text, px: the code view's own.
pub const TEXT_PAD: f32 = 6.0;
/// The digits the gutter always has room for.
const GUTTER_MIN_DIGITS: u32 = 3;

/// Where the caret's line stands in the box the popup is set in (the window's root: on a phone it starts under the
/// system's top bar), in px: the corner of the cell the popup is set against, the height of a line, and the size of
/// the box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub x: f32,
    pub y: f32,
    pub line: f32,
    pub area_width: f32,
    pub area_height: f32,
}

/// A box in the window, in px.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EditorBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// What the code view shows of the file: the metrics that put a line and a column on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// The px a column is wide (0: not measured yet, the font size gives the estimate).
    pub char_width: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub top_line: u32,
    pub left_column: u32,
    pub line_count: u32,
}

fn digits(mut n: u32) -> u32 {
    let mut d = 1;
    while n >= 10 {
        n /= 10;
        d += 1;
    }
    d
}

impl Metrics {
    fn cell(&self) -> f32 {
        if self.char_width > 0.0 {
            self.char_width
        } else {
            (self.font_size * 0.6).max(1.0)
        }
    }

    /// The px from the left edge of the view to the first column of the text.
    #[must_use]
    pub fn text_left(&self) -> f32 {
        digits(self.line_count.max(1)).max(GUTTER_MIN_DIGITS) as f32 * self.cell() + 2.0 * GUTTER_PAD + TEXT_PAD
    }
}

/// The column (counted in cells) the byte `column` of `line` is at: a tab goes to the next tab stop.
#[must_use]
pub fn visual_column(line: &str, column: usize, tab_width: usize) -> usize {
    let tab = tab_width.max(1);
    let mut at = 0;
    for (i, c) in line.char_indices() {
        if i >= column {
            break;
        }
        at = if c == '\t' { (at / tab + 1) * tab } else { at + 1 };
    }
    at
}

/// Where the cell of `line` and the cell `column` (counted from 0) of the code view `editor` stand in the box `root`
/// the popup is set in: `None` when it lies out of the view.
#[must_use]
pub fn anchor_at(editor: &EditorBox, root: &EditorBox, m: &Metrics, line: usize, column: usize) -> Option<Anchor> {
    let top = usize::try_from(m.top_line).ok()?;
    let left = usize::try_from(m.left_column).ok()?;
    if line < top || column < left {
        return None;
    }
    let lh = m.line_height.max(1.0);
    let y = (line - top) as f32 * lh;
    if y + lh > editor.height + 0.5 {
        return None;
    }
    let x = m.text_left() + (column - left) as f32 * m.cell();
    if x > editor.width {
        return None;
    }
    Some(Anchor { x: editor.x - root.x + x, y: editor.y - root.y + y, line: lh, area_width: root.width, area_height: root.height })
}

/// Which side of the line a box of `height` goes on, and how far it is from the edge of the area: `(top, true)` for
/// the px from the top when it goes under the line, `(bottom, false)` for the px from the bottom when it goes over.
/// `reserve` is the room kept free at the foot of the area.
#[must_use]
pub fn vertical_place(anchor: &Anchor, height: f32, reserve: f32) -> (f32, bool) {
    let below = anchor.y + anchor.line + 2.0;
    if below + height <= anchor.area_height - reserve || anchor.y < height + 2.0 {
        (below.max(0.0), true)
    } else {
        ((anchor.area_height - anchor.y + 2.0).max(0.0), false)
    }
}

/// The px from the left edge for a box of `width` at `anchor`, kept inside the area.
#[must_use]
pub fn horizontal_place(anchor: &Anchor, width: f32) -> f32 {
    anchor.x.min(anchor.area_width - width - 4.0).max(4.0)
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// What is put in (and what the row says first).
    pub label: String,
    /// The Material icon of its kind.
    pub icon: &'static str,
    /// The item it comes from (`Shape` for a method).
    pub container: String,
    /// The signature or the type, when known.
    pub detail: String,
}

fn icon_of(kind: CompletionKind) -> &'static str {
    match kind {
        CompletionKind::Item(k) => nav::kind_icon(k),
        CompletionKind::Local => "label",
        CompletionKind::Module | CompletionKind::Crate => "view_module",
    }
}

/// The row of one completion of the index.
#[must_use]
pub fn item_of(c: &Completion) -> Item {
    Item {
        label: c.label.clone(),
        icon: icon_of(c.kind),
        container: c.container.clone(),
        detail: c.detail.chars().take(DETAIL_CHARS).collect(),
    }
}

/// The row of a word of an open file.
#[must_use]
pub fn item_of_word(word: &str) -> Item {
    Item { label: word.to_string(), icon: "text_fields", container: String::new(), detail: String::new() }
}

/// The rows of a list: the index's first (in its order), then the words; each name once; at most [`MAX_ITEMS`].
#[must_use]
pub fn items_of(from_index: &[Completion], words: &[String]) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for item in from_index.iter().map(item_of).chain(words.iter().map(|w| item_of_word(w))) {
        if items.len() >= MAX_ITEMS {
            break;
        }
        if !items.iter().any(|i| i.label == item.label) {
            items.push(item);
        }
    }
    items
}

/// The list of completions: where the word starts, what it offers, and the row the keys are on.
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    /// The file it is for.
    pub ident: String,
    /// The line, and the byte column where the word being completed starts.
    pub line: usize,
    pub start: usize,
    pub items: Vec<Item>,
    pub selected: usize,
    /// Where the word starts on the screen.
    pub anchor: Anchor,
}

impl List {
    /// The row `delta` rows from the selected one (the list is a ring).
    pub fn step(&mut self, delta: isize) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        let from = self.selected.min(n - 1) as isize;
        let to = (from + delta).rem_euclid(n as isize);
        self.selected = usize::try_from(to).unwrap_or(0);
    }

    /// The row a page of keys further on (the list does not wrap on a page).
    pub fn page(&mut self, down: bool) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        let last = n - 1;
        self.selected = if down { (self.selected + MAX_ROWS).min(last) } else { self.selected.saturating_sub(MAX_ROWS) };
    }

    /// The row selected.
    #[must_use]
    pub fn current(&self) -> Option<&Item> {
        self.items.get(self.selected)
    }

    /// How many rows are seen at once.
    #[must_use]
    pub fn visible(&self) -> usize {
        self.items.len().min(MAX_ROWS)
    }
}

/// The card of a hover: what the name is and what its comment says.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The file it is for.
    pub ident: String,
    pub icon: &'static str,
    pub name: String,
    pub container: String,
    pub signature: String,
    /// The comment's lines; an empty line is a gap.
    pub doc: Vec<String>,
    /// Where the name is defined (`src/lib.rs:12`).
    pub place: String,
    pub anchor: Anchor,
}

fn cut(line: &str) -> String {
    let squeezed: String = line.split_whitespace().collect::<Vec<_>>().join(" ");
    match squeezed.char_indices().nth(CARD_LINE_CHARS) {
        Some((at, _)) => format!("{}\u{2026}", &squeezed[..at]),
        None => squeezed,
    }
}

/// The lines of a comment a card shows: at most [`CARD_DOC_LINES`], a run of empty lines one gap, none at either end.
#[must_use]
pub fn doc_lines(doc: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in doc.lines() {
        let line = cut(line);
        if line.is_empty() && out.last().is_none_or(String::is_empty) {
            continue;
        }
        out.push(line);
        if out.len() >= CARD_DOC_LINES {
            break;
        }
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out
}

/// The card of `hover` in the file `ident`, its place shown as `shown`.
#[must_use]
pub fn card_of(hover: &Hover, ident: &str, shown: &str, anchor: Anchor) -> Card {
    Card {
        ident: ident.to_string(),
        icon: nav::loc_icon(hover.kind),
        name: hover.name.clone(),
        container: hover.container.clone(),
        signature: cut(&hover.signature),
        doc: doc_lines(&hover.doc),
        place: format!("{shown}:{}", hover.line + 1),
        anchor,
    }
}

impl Card {
    /// How many lines of text the card is about (a line that is long wraps): for choosing the side of the caret it
    /// goes on, before it is laid out.
    #[must_use]
    pub fn lines_estimate(&self, columns: usize) -> usize {
        let columns = columns.max(10);
        let wrapped = |text: &str| text.chars().count().div_ceil(columns).max(1);
        1 + wrapped(&self.signature) + self.doc.iter().map(|l| wrapped(l)).sum::<usize>() + 1
    }
}

/// What is shown over the editor.
#[derive(Debug, Clone, PartialEq)]
pub enum Popup {
    List(List),
    Card(Card),
}

impl Popup {
    /// The file it is for.
    #[must_use]
    pub fn ident(&self) -> &str {
        match self {
            Popup::List(list) => &list.ident,
            Popup::Card(card) => &card.ident,
        }
    }
}

/// The popup of the window: one at a time, none most of the time.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub shown: Option<Popup>,
}

impl State {
    /// Whether a list of completions is open (it takes the arrow keys and Tab).
    #[must_use]
    pub fn list_open(&self) -> bool {
        matches!(self.shown, Some(Popup::List(_)))
    }

    /// Whether anything is shown.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.shown.is_some()
    }

    /// The popup put away.
    pub fn dismiss(&mut self) {
        self.shown = None;
    }

    /// The keys the code view leaves to the window while a list is open (the view's own `app_keys` text).
    #[must_use]
    pub fn keys(&self) -> &'static str {
        if self.list_open() {
            "Up Down PageUp PageDown Tab Return"
        } else {
            ""
        }
    }

    /// How many rows the list has (0 for a card or none).
    #[must_use]
    pub fn rows(&self) -> usize {
        match &self.shown {
            Some(Popup::List(list)) => list.items.len(),
            _ => 0,
        }
    }

    /// The row the keys are on.
    #[must_use]
    pub fn selected(&self) -> usize {
        match &self.shown {
            Some(Popup::List(list)) => list.selected,
            _ => 0,
        }
    }

    /// The words of the selected row, or the card's signature, for the state a scenario reads.
    #[must_use]
    pub fn text(&self) -> String {
        match &self.shown {
            Some(Popup::List(list)) => list.current().map(|i| i.label.clone()).unwrap_or_default(),
            Some(Popup::Card(card)) => card.signature.clone(),
            None => String::new(),
        }
    }

    /// Which popup is shown, for the state a scenario reads.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self.shown {
            None => "none",
            Some(Popup::List(_)) => "completion",
            Some(Popup::Card(_)) => "hover",
        }
    }
}

/// What a key does while a list is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKey {
    Next,
    Previous,
    PageDown,
    PageUp,
    Accept,
    Close,
}

/// The key `name` (a `VirtualKeyCode`'s own name) of a list: what it does, or `None` when it is not the list's.
#[must_use]
pub fn list_key(name: &str, any_modifier: bool) -> Option<ListKey> {
    if any_modifier {
        return None;
    }
    match name {
        "Down" => Some(ListKey::Next),
        "Up" => Some(ListKey::Previous),
        "PageDown" => Some(ListKey::PageDown),
        "PageUp" => Some(ListKey::PageUp),
        "Tab" | "Return" => Some(ListKey::Accept),
        "Escape" => Some(ListKey::Close),
        _ => None,
    }
}

/// The word typed so far, when the text from `start` to `column` of `line` is a word (letters, digits, `_`); `None`
/// when something else was typed: the list is over.
#[must_use]
pub fn typed_since(line: &str, start: usize, column: usize) -> Option<&str> {
    let part = line.get(start..column)?;
    part.chars().all(|c| c.is_alphanumeric() || c == '_').then_some(part)
}

#[cfg(test)]
#[path = "popup_test.rs"]
mod tests;
