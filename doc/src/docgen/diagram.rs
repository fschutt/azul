//! Diagrams for the product pages: a flat picture of boxes and arrows, drawn as inline SVG from a
//! small spec in `doc/product_pages.toml`. A page shows a diagram where other pages show code.
//!
//! A diagram has one or two columns. A column is a chain of boxes, one below the other, with an
//! arrow from each box to the next. A box has a label and a note under it. In a diagram with one
//! column the arrow may carry a word (`via`). The text of a box is wrapped to the width of the
//! box, so no word leaves it.
//!
//! The picture is 360 units wide and the page scales it to the width of its column. A phone
//! shows it at about its own size, so the smallest text is 13 units, which is 13 pixels there. The colors
//! are the variables of flora.css (`.dg-*`), so the picture follows the theme and the color of
//! the product. The picture has a text alternative (`role="img"` and `aria-label`), and its words are
//! escaped.

use serde_derive::Deserialize;

/// The width of the picture in units.
pub const WIDTH: i32 = 360;
/// The room around the picture and between two columns.
const PAD: i32 = 10;
const COLUMN_GAP: i32 = 14;
/// The room between the border of a box and its text.
const BOX_PAD_X: i32 = 10;
const BOX_PAD_Y: i32 = 10;
/// The size of the text and the height of a line, in units.
pub const LABEL_FONT: i32 = 15;
pub const NOTE_FONT: i32 = 13;
pub const TITLE_FONT: i32 = 14;
const LABEL_LINE: i32 = 19;
const NOTE_LINE: i32 = 17;
const TITLE_HEIGHT: i32 = 28;
/// The height of the arrow between two boxes, and when it carries a word.
const ARROW: i32 = 26;
const ARROW_VIA: i32 = 38;
/// The arrow of a chain whose arrows carry words stands this far from the left side of the column.
const ARROW_LEFT: i32 = 34;

/// The most columns, boxes in a column and characters of each text.
pub const COLUMNS_MAX: usize = 2;
pub const BOXES_MAX: usize = 6;
pub const LABEL_CHARS_MAX: usize = 30;
pub const NOTE_CHARS_MAX: usize = 48;
pub const TITLE_CHARS_MAX: usize = 24;
pub const VIA_CHARS_MAX: usize = 36;
pub const ALT_WORDS_MAX: usize = 60;

/// The spec of a diagram, as `doc/product_pages.toml` has it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Diagram {
    /// What the picture shows, for a reader who does not see it: one or two sentences.
    pub alt: String,
    /// The chains, side by side.
    #[serde(rename = "column")]
    pub columns: Vec<Column>,
}

/// One chain of boxes, with an optional title above it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Column {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(rename = "box")]
    pub boxes: Vec<DiagramBox>,
}

/// One box: a label, a note under it, and a word on the arrow that leads to it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DiagramBox {
    pub label: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub via: Option<String>,
}

/// The width of a column in units.
fn column_width(columns: usize) -> i32 {
    let n = columns.max(1) as i32;
    (WIDTH - 2 * PAD - (n - 1) * COLUMN_GAP) / n
}

/// How many characters of a font fit a width. A character is taken as 0.6 of the font size, wider
/// than the text of the page is, so a line never leaves its box.
fn chars_per_line(width: i32, font: i32) -> usize {
    (width * 10 / (font * 6)).max(1) as usize
}

/// The lines of `text` when it is wrapped at `max` characters. A word longer than `max` stands on a
/// line of its own.
pub fn wrap(text: &str, max: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if line.is_empty() {
            line.push_str(word);
        } else if line.chars().count() + 1 + word.chars().count() <= max {
            line.push(' ');
            line.push_str(word);
        } else {
            lines.push(std::mem::take(&mut line));
            line.push_str(word);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// What is wrong with a diagram. An empty list means it can be drawn.
pub fn validate(d: &Diagram) -> Vec<String> {
    let mut out = Vec::new();
    if d.alt.trim().is_empty() || d.alt.split_whitespace().count() > ALT_WORDS_MAX {
        out.push(format!("the alt text is one or two sentences of at most {ALT_WORDS_MAX} words"));
    }
    if d.columns.is_empty() || d.columns.len() > COLUMNS_MAX {
        out.push(format!("a diagram has one or two columns, not {}", d.columns.len()));
        return out;
    }
    let width = column_width(d.columns.len());
    let inner = width - 2 * BOX_PAD_X;
    for column in &d.columns {
        if let Some(title) = &column.title {
            if title.trim().is_empty() || title.chars().count() > TITLE_CHARS_MAX {
                out.push(format!("a title is at most {TITLE_CHARS_MAX} characters"));
            }
        }
        if column.boxes.len() < 2 || column.boxes.len() > BOXES_MAX {
            out.push(format!("a column has two to {BOXES_MAX} boxes, not {}", column.boxes.len()));
        }
        for b in &column.boxes {
            let what = &b.label;
            if b.label.trim().is_empty() || b.label.chars().count() > LABEL_CHARS_MAX {
                out.push(format!("a label is at most {LABEL_CHARS_MAX} characters: `{what}`"));
            }
            if let Some(note) = &b.note {
                if note.trim().is_empty() || note.chars().count() > NOTE_CHARS_MAX {
                    out.push(format!("a note is at most {NOTE_CHARS_MAX} characters: `{note}`"));
                }
                if too_wide(note, inner, NOTE_FONT) {
                    out.push(format!("a word of the note `{note}` is wider than its box"));
                }
            }
            if too_wide(&b.label, inner, LABEL_FONT) {
                out.push(format!("a word of the label `{what}` is wider than its box"));
            }
            if let Some(via) = &b.via {
                if d.columns.len() > 1 {
                    out.push(format!("a word on an arrow (`{via}`) is for a diagram of one column"));
                }
                if via.trim().is_empty() || via.chars().count() > VIA_CHARS_MAX {
                    out.push(format!("a word on an arrow is at most {VIA_CHARS_MAX} characters: `{via}`"));
                }
            }
        }
        if column.boxes.first().is_some_and(|b| b.via.is_some()) {
            out.push("the first box has no arrow to it, so no word on one".to_string());
        }
    }
    out
}

fn too_wide(text: &str, inner: i32, font: i32) -> bool {
    let max = chars_per_line(inner, font);
    text.split_whitespace().any(|w| w.chars().count() > max)
}

/// A box laid out: its top, its height and its wrapped text.
struct Placed<'a> {
    top: i32,
    height: i32,
    label: Vec<String>,
    note: Vec<String>,
    via: Option<&'a str>,
}

/// The boxes of a column, one below the other from `start`, and the y of the bottom of the last.
fn place<'a>(column: &'a Column, width: i32, start: i32) -> (Vec<Placed<'a>>, i32) {
    let inner = width - 2 * BOX_PAD_X;
    let mut placed = Vec::new();
    let mut y = start;
    for (index, b) in column.boxes.iter().enumerate() {
        if index > 0 {
            y += if b.via.is_some() { ARROW_VIA } else { ARROW };
        }
        let label = wrap(&b.label, chars_per_line(inner, LABEL_FONT));
        let note = b.note.as_deref().map(|n| wrap(n, chars_per_line(inner, NOTE_FONT))).unwrap_or_default();
        let height = 2 * BOX_PAD_Y + label.len() as i32 * LABEL_LINE + note.len() as i32 * NOTE_LINE;
        placed.push(Placed { top: y, height, label, note, via: b.via.as_deref() });
        y += height;
    }
    (placed, y)
}

/// The diagram as one inline `<svg>`. The caller has checked it with [`validate`].
pub fn svg_html(d: &Diagram) -> String {
    let n = d.columns.len();
    let width = column_width(n);
    let has_titles = d.columns.iter().any(|c| c.title.is_some());
    let start = PAD + if has_titles { TITLE_HEIGHT } else { 0 };
    let mut body = String::new();
    let mut bottom = start;
    for (index, column) in d.columns.iter().enumerate() {
        let x = PAD + index as i32 * (width + COLUMN_GAP);
        let middle = x + width / 2;
        if let Some(title) = &column.title {
            body.push_str(&format!(
                "<text class=\"dg-title\" x=\"{middle}\" y=\"{}\" text-anchor=\"middle\">{}</text>\n",
                PAD + TITLE_FONT,
                esc(title)
            ));
        }
        let (placed, end) = place(column, width, start);
        bottom = bottom.max(end);
        let arrow_x = if column.boxes.iter().any(|b| b.via.is_some()) { x + ARROW_LEFT } else { middle };
        let mut previous_bottom: Option<i32> = None;
        for p in &placed {
            if let Some(from) = previous_bottom {
                let (a, b) = (from + 3, p.top - 3);
                body.push_str(&format!(
                    "<path class=\"dg-arrow\" d=\"M{arrow_x} {a} L{arrow_x} {b} M{} {} L{arrow_x} {b} L{} {}\"/>\n",
                    arrow_x - 5,
                    b - 7,
                    arrow_x + 5,
                    b - 7
                ));
                if let Some(via) = p.via {
                    body.push_str(&format!(
                        "<text class=\"dg-via\" x=\"{}\" y=\"{}\">{}</text>\n",
                        arrow_x + 12,
                        (a + b) / 2 + NOTE_FONT / 2 - 1,
                        esc(via)
                    ));
                }
            }
            body.push_str(&format!(
                "<rect class=\"dg-box\" x=\"{x}\" y=\"{}\" width=\"{width}\" height=\"{}\" rx=\"8\"/>\n",
                p.top, p.height
            ));
            let mut baseline = p.top + BOX_PAD_Y;
            for line in &p.label {
                baseline += LABEL_LINE;
                body.push_str(&format!(
                    "<text class=\"dg-label\" x=\"{middle}\" y=\"{}\" text-anchor=\"middle\">{}</text>\n",
                    baseline - 5,
                    esc(line)
                ));
            }
            for line in &p.note {
                baseline += NOTE_LINE;
                body.push_str(&format!(
                    "<text class=\"dg-note\" x=\"{middle}\" y=\"{}\" text-anchor=\"middle\">{}</text>\n",
                    baseline - 4,
                    esc(line)
                ));
            }
            previous_bottom = Some(p.top + p.height);
        }
    }
    let height = bottom + PAD;
    let alt = esc(&d.alt);
    format!(
        "<svg class=\"dg-svg\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {WIDTH} {height}\" \
         width=\"{WIDTH}\" height=\"{height}\" role=\"img\" aria-label=\"{alt}\">\n<title>{alt}</title>\n{body}</svg>"
    )
}

#[cfg(test)]
#[path = "diagram_test.rs"]
mod diagram_test;
