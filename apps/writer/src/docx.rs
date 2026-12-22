//! Word (.docx) import: `azlin-office-core` checks the package (size, entries, zip bombs) and reads it into its Word model, `office.rs` maps
//! that to the editor's `RichTextDoc`. What the file has and the editor does not show (notes, comments, headers, text boxes, charts, equations)
//! is counted from the package and told to the person in a sentence. It stays in the Word file (`crate::exporting`).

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
    /// The Word package the document was made from ([`kept_package`]): what a save of the unchanged document gives back, and what changes are
    /// made in.
    pub original: Option<Vec<u8>>,
    /// The sentence that says what the file has and the document does not, `None` when nothing is lost.
    pub lost: Option<String>,
}

/// Reads the Word file `data`.
///
/// # Errors
/// The sentence the person reads: the file is no Word file, too big, a bomb, or damaged.
pub fn from_docx_bytes(data: &[u8]) -> Result<Imported, String> {
    use azoffice::{open::Family, package::Refusal};
    let opened = azoffice::open::open(data, &STANDARD, None).map_err(|refusal| azul_appkit::office::refusal(&refusal))?;
    if opened.family != Family::Word {
        return Err(azul_appkit::office::refusal(&Refusal::WrongKind { found: opened.family.kind() }));
    }
    let read = azoffice::docx_read::read(&opened.package, &STANDARD).map_err(|refusal| azul_appkit::office::refusal(&refusal))?;
    let (doc, pictures) = crate::office::from_office(&read.document);
    let old = azul_appkit::office::origin_note(opened.origin);
    let original = kept_package(opened.origin, opened.package, || data.to_vec());
    let lost = lost_of(&read, old, original.is_some());
    Ok(Imported { doc, pictures, original, lost })
}

/// The package a save of the document is made from: the file as it came (`file`), or the package that was in a protected file or in one whose
/// part names were repaired. `None` for an old binary file, which was converted, and for a file whose end is missing: a save is then written
/// from the document.
pub fn kept_package<T>(origin: azoffice::open::Origin, package: Vec<u8>, file: impl FnOnce() -> T) -> Option<T>
where
    T: From<Vec<u8>>,
{
    use azoffice::open::Origin;
    match origin {
        Origin::Package => Some(file()),
        Origin::Decrypted | Origin::Renamed => Some(T::from(package)),
        Origin::Legacy | Origin::Recovered => None,
    }
}

/// The sentence that says what a Word file has and the editor does not show, how many blocks were left out for the limit, and (`old`)
/// that the file is an old binary file read through a conversion; `None` when there is nothing to say. `kept`: the Word file is kept beside
/// the document, so nothing of it is lost.
#[must_use]
pub fn lost_of(read: &azoffice::docx_read::Read, old: Option<String>, kept: bool) -> Option<String> {
    let cut = (read.blocks_cut > 0).then(|| azul_appkit::office::cut(read.blocks_cut, azoffice::docx_read::MAX_BLOCKS));
    let hidden = if kept { kept_sentence(&read.report) } else { azul_appkit::office::lost(&read.report) };
    let lost = [cut, hidden, old].into_iter().flatten().collect::<Vec<_>>().join(" ");
    (!lost.is_empty()).then_some(lost)
}

/// "Not shown here, but still in the Word file: 1 comment, 2 fields."
fn kept_sentence(report: &azoffice::report::Report) -> Option<String> {
    use azul_appkit::l10n::{t_args, Arg};
    (!report.is_empty()).then(|| t_args("azwriter-word-kept", &[("list", Arg::from(azul_appkit::office::list_of(report).as_str()))]))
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
