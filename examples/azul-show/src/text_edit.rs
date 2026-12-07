//! A deck whose text has changed, saved as the PowerPoint file it came from with the text changed in place.
//!
//! A deck made from a file keeps the file (`show/<id>/original.pptx`) and the deck as it was made (`imported.json`). When the only difference
//! between that deck and the deck now is the text of runs, the file is written again with those texts changed on their slides
//! (`azoffice::text_patch`): masters, layouts, animations, charts, notes pages and themes stay as they were, byte for byte. Any other
//! change (a moved shape, another color, a new slide) is not made into the file here: the caller writes the file from the deck, and
//! says that it leaves out what the app does not show.

use azoffice::text_patch::{patch_part, slide_parts, TextEdit};

use crate::model::{Deck, Element, ElementKind, Paragraph};

/// The deck with the text of every run emptied, and without what a saved file does not hold of the deck (its name, the next id): what is
/// left is what a text patch cannot change.
fn skeleton(deck: &Deck) -> Deck {
    fn blank(element: &mut Element) {
        match &mut element.kind {
            ElementKind::Text { body } | ElementKind::Shape { body, .. } => {
                for paragraph in &mut body.paragraphs {
                    for run in &mut paragraph.runs {
                        run.text.clear();
                    }
                }
            }
            ElementKind::Group { children } => {
                for child in children {
                    blank(child);
                }
            }
            _ => {}
        }
    }
    let mut copy = deck.clone();
    copy.title.clear();
    copy.next_id = 0;
    for slide in &mut copy.slides {
        for element in &mut slide.elements {
            blank(element);
        }
    }
    copy
}

/// Every paragraph of the elements, in the order of the elements (a group's children in place).
fn paragraphs<'a>(elements: &'a [Element], out: &mut Vec<&'a Paragraph>) {
    for element in elements {
        if let Some(body) = element.body() {
            out.extend(body.paragraphs.iter());
        }
        if let ElementKind::Group { children } = &element.kind {
            paragraphs(children, out);
        }
    }
}

/// The edits that turn the runs of `before` into the runs of `after` (the same runs, other text); `false` when one cannot be made: a text
/// with a line break, a tab or another control character stands for something else in the file than a character.
fn edits_of(before: &Paragraph, after: &Paragraph, out: &mut Vec<TextEdit>) -> bool {
    let paragraph = before.text();
    let mut start = 0usize;
    for (old, new) in before.runs.iter().zip(&after.runs) {
        if old.text != new.text {
            if new.text.chars().any(char::is_control) {
                return false;
            }
            out.push(TextEdit { paragraph: paragraph.clone(), nth: 0, of: 1, run_start: start, old: old.text.clone(), new: new.text.clone() });
        }
        start += old.text.chars().count();
    }
    true
}

/// The file `original` with the text changes of `after` made on its slides, when the text is all that differs from `before` (the deck as the
/// file made it). `None` when something else differs, a slide cannot be matched with its part, or a paragraph cannot be found by its text
/// (a text that two paragraphs share is never patched: the app could not tell which one changed).
#[must_use]
pub fn patched(original: &[u8], before: &Deck, after: &Deck) -> Option<Vec<u8>> {
    if before.slides.len() != after.slides.len() || skeleton(before) != skeleton(after) {
        return None;
    }
    let parts = slide_parts(original);
    if parts.len() != after.slides.len() {
        return None;
    }
    let mut file = original.to_vec();
    for ((old, new), part) in before.slides.iter().zip(&after.slides).zip(&parts) {
        let (mut were, mut are) = (Vec::new(), Vec::new());
        paragraphs(&old.elements, &mut were);
        paragraphs(&new.elements, &mut are);
        if were.len() != are.len() {
            return None;
        }
        let mut edits = Vec::new();
        for (was, is) in were.into_iter().zip(are) {
            if !edits_of(was, is, &mut edits) {
                return None;
            }
        }
        if !edits.is_empty() {
            file = patch_part(&file, part, &edits).ok()?;
        }
    }
    Some(file)
}

#[cfg(test)]
#[path = "text_edit_test.rs"]
mod text_edit_test;
