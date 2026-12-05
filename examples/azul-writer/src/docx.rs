//! Word (.docx) import: `azul-office-core` checks the package (size, entries, zip bombs) and reads it into its Word model, `office.rs` maps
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
    /// The sentence that says what the file has and the document does not, `None` when nothing is lost.
    pub lost: Option<String>,
}

/// Reads the Word file `data`.
///
/// # Errors
/// The sentence the person reads: the file is no Word file, too big, a bomb, or damaged.
pub fn from_docx_bytes(data: &[u8]) -> Result<Imported, String> {
    let read = azoffice::docx_read::read(data, &STANDARD).map_err(|refusal| azul_appkit::office::refusal(&refusal))?;
    let (doc, pictures) = crate::office::from_office(&read.document);
    let cut = (read.blocks_cut > 0).then(|| azul_appkit::office::cut(read.blocks_cut, azoffice::docx_read::MAX_BLOCKS));
    let lost = match (azul_appkit::office::lost(&read.report), cut) {
        (Some(lost), Some(cut)) => Some(format!("{cut} {lost}")),
        (lost, cut) => lost.or(cut),
    };
    Ok(Imported { doc, pictures, lost })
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
        crate::l10n::in_english();
        let error = from_docx_bytes(b"not a zip at all").expect_err("no document");
        assert_eq!(error, "This is not an Office file.");
        assert!(from_docx_bytes(b"").is_err());
    }
}
