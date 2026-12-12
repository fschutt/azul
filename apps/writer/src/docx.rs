//! Word (.docx) import: `azlin-office-core` checks the package (size, entries, zip bombs) and reads it into its Word model, `office.rs` maps
//! that to the editor's `RichTextDoc`. What the file has and the editor does not keep (notes, comments, headers, text boxes, charts, equations)
//! is counted from the package and told to the person in a sentence.

use azoffice::package::STANDARD;
use azul::widgets::RichTextDoc;

use crate::office::Picture;

/// A Word file as a document of the editor.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    /// The editor's document.
    pub doc: RichTextDoc,
    /// The pictures of the file, named by the `src` of the image blocks that show them (the report counts them as not kept until the
    /// editor holds picture files).
    pub pictures: Vec<Picture>,
    /// The file itself when it is a Word package (not an old binary file, not decrypted): what a save of the unchanged document gives back.
    pub original: Option<Vec<u8>>,
    /// The sentence that says what the file has and the document does not, `None` when nothing is lost.
    pub lost: Option<String>,
}

/// Reads the Word file `data`.
///
/// # Errors
/// The sentence the person reads: the file is no Word file, too big, a bomb, or damaged.
pub fn from_docx_bytes(data: &[u8]) -> Result<Imported, String> {
    use azoffice::{open::{Family, Origin}, package::Refusal};
    let opened = azoffice::open::open(data, &STANDARD, None).map_err(|refusal| azul_appkit::office::refusal(&refusal))?;
    if opened.family != Family::Word {
        return Err(azul_appkit::office::refusal(&Refusal::WrongKind { found: opened.family.kind() }));
    }
    let read = azoffice::docx_read::read(&opened.package, &STANDARD).map_err(|refusal| azul_appkit::office::refusal(&refusal))?;
    let (doc, pictures) = crate::office::from_office(&read.document);
    let old = azul_appkit::office::origin_note(opened.origin);
    let original = (opened.origin == Origin::Package).then(|| data.to_vec());
    Ok(Imported { doc, pictures, original, lost: lost_of(&read, old) })
}

/// The sentence that says what a Word file has and the document does not keep, how many blocks were left out for the limit, and (`old`)
/// that the file is an old binary file read through a conversion; `None` when nothing is lost.
#[must_use]
pub fn lost_of(read: &azoffice::docx_read::Read, old: Option<String>) -> Option<String> {
    let cut = (read.blocks_cut > 0).then(|| azul_appkit::office::cut(read.blocks_cut, azoffice::docx_read::MAX_BLOCKS));
    let lost = [cut, azul_appkit::office::lost(&read.report), old].into_iter().flatten().collect::<Vec<_>>().join(" ");
    (!lost.is_empty()).then_some(lost)
}

/// The changes of text that turn the document `before` (as it was made from a Word file) into `after`, when that is all that changed: the same
/// blocks of the same kinds, and in a changed block the same runs with other text. `None` for anything else (a block added, a format changed,
/// a table or a picture touched): the file is then written from the document.
#[must_use]
pub fn text_edits(before: &RichTextDoc, after: &RichTextDoc) -> Option<Vec<azoffice::text_patch::TextEdit>> {
    use azul::widgets::RichBlockKind;
    use std::collections::HashMap;
    let (old, new) = (before.blocks.as_slice(), after.blocks.as_slice());
    if old.len() != new.len() {
        return None;
    }
    let text_block = |kind: &RichBlockKind| matches!(kind, RichBlockKind::Paragraph | RichBlockKind::Heading(_) | RichBlockKind::Bullet(_) | RichBlockKind::Numbered(_) | RichBlockKind::Check(_));
    // how many blocks have each text, and which of them a block is: equal paragraphs are told apart by their place
    let mut of: HashMap<String, usize> = HashMap::new();
    for block in old.iter().filter(|b| text_block(&b.kind)) {
        *of.entry(block.get_text().as_str().to_string()).or_default() += 1;
    }
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut edits = Vec::new();
    for (x, y) in old.iter().zip(new) {
        let paragraph = x.get_text().as_str().to_string();
        let nth = if text_block(&x.kind) {
            let n = seen.entry(paragraph.clone()).or_default();
            *n += 1;
            *n - 1
        } else {
            0
        };
        if x == y {
            continue;
        }
        if x.kind != y.kind || x.align != y.align || x.quote_depth != y.quote_depth || !text_block(&x.kind) {
            return None;
        }
        let (runs_x, runs_y) = (x.runs.as_slice(), y.runs.as_slice());
        if runs_x.len() != runs_y.len() {
            return None;
        }
        let mut run_start = 0usize;
        for (a, b) in runs_x.iter().zip(runs_y) {
            if !a.same_format(b) {
                return None;
            }
            let (text_a, text_b) = (a.text.as_str(), b.text.as_str());
            if text_a != text_b {
                edits.push(azoffice::text_patch::TextEdit {
                    paragraph: paragraph.clone(),
                    nth,
                    of: of.get(&paragraph).copied().unwrap_or(1),
                    run_start,
                    old: text_a.to_string(),
                    new: text_b.to_string(),
                });
            }
            run_start += text_a.chars().count();
        }
    }
    Some(edits)
}

/// The blocks of `doc` as `azoffice::para_patch` sees them. A paragraph, a heading and a list item are text blocks: what makes two of them the
/// same kind is the kind, the alignment and the depth of the quote. Any other block (a table, a picture, a rule, a page break, code, a to-do
/// item) stands for all that it is.
fn patch_blocks(doc: &RichTextDoc) -> Vec<azoffice::para_patch::Block> {
    use azul::widgets::RichBlockKind;
    doc.blocks
        .as_slice()
        .iter()
        .map(|block| {
            let text_block = matches!(block.kind, RichBlockKind::Paragraph | RichBlockKind::Heading(_) | RichBlockKind::Bullet(_) | RichBlockKind::Numbered(_));
            if text_block {
                let key = format!("{:?}|{:?}|{}", block.kind, block.align, block.quote_depth);
                azoffice::para_patch::Block { key, text_block, runs: block.runs.as_slice().iter().map(crate::office::run_out).collect() }
            } else {
                azoffice::para_patch::Block { key: format!("{block:?}"), text_block, runs: Vec::new() }
            }
        })
        .collect()
}

/// The changes of paragraphs that turn the document `before` (as it was made from a Word file) into `after`: paragraphs added or removed (Enter,
/// Backspace, delete, paste) and runs that were formatted or have other text. `None` when something else changed (a table, a picture, the kind
/// of a paragraph that no other paragraph of the file has): the file is then written from the document.
#[must_use]
pub fn paragraph_changes(before: &RichTextDoc, after: &RichTextDoc) -> Option<Vec<azoffice::para_patch::Change>> {
    azoffice::para_patch::plan(&patch_blocks(before), &patch_blocks(after))
}

#[cfg(test)]
mod tests {
    use super::*;
    use azul::widgets::RichBlockKind;

    fn texts(doc: &RichTextDoc) -> Vec<String> {
        doc.blocks.as_slice().iter().map(|b| b.get_text().as_str().to_string()).collect()
    }

    #[test]
    fn a_real_docx_lands_in_the_document() {
        let bytes = include_bytes!("../testdata/sample.docx");
        let imported = from_docx_bytes(bytes).expect("the docx loads");
        let blocks = imported.doc.blocks.as_slice();
        assert_eq!(blocks[0].kind, RichBlockKind::Heading(1), "{:?}", blocks.first());
        assert_eq!(blocks[0].get_text().as_str(), "A Real Heading");
        assert_eq!(blocks[1].get_text().as_str(), "Plain then bold italic");
        let runs = blocks[1].runs.as_slice();
        assert!(runs.iter().any(|r| r.formats.bold), "a bold run survives");
        assert!(runs.iter().any(|r| r.formats.italic), "an italic run survives");
        assert!(blocks.iter().any(|b| b.kind == RichBlockKind::PageBreak), "the page break survives");
        assert_eq!(texts(&imported.doc).last().map(String::as_str), Some("After the break"));
        assert_eq!(crate::model::title_of(&imported.doc), "A Real Heading");
        assert!(imported.lost.is_none(), "nothing in this file is lost");
    }

    #[test]
    fn a_file_that_is_no_word_file_is_a_sentence_not_a_document() {
        let _words = crate::l10n::in_english();
        let error = from_docx_bytes(b"not a zip at all").expect_err("no document");
        assert_eq!(error, "This is not an Office file.");
        assert!(from_docx_bytes(b"").is_err());
    }
}
