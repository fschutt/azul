//! `office_oxide`, the parser of Word files and of the old Office files, behind the wall of [`crate::foreign`].
//!
//! It parses on a thread that it starts itself, and the wall knows only the threads of its own works. A damaged file that made the parser
//! panic there ended the program, although the call came from behind the wall. So a file is read twice: first by the reader of its format,
//! which works on the thread it is called on, and then by the parser as a whole. What the reader got through once, it gets through again.
//!
//! A Word file can have other office files inside (`o:OLEObject`, a table from Excel). The parser would open each on one more thread, and the
//! editor has no place for their text. So they stay closed ([`parse_options`]), and [`crate::report`] tells the person that they are there. The
//! text of a Word document inside an old `.doc` is not read either, and the sentence about the conversion says so.

use std::{
    io::{Cursor, Read, Seek},
    sync::{Arc, Once},
};

use office_oxide::{
    doc::DocDocument, docx::DocxDocument, options::ParseOptions, ppt::PptDocument, pptx::PptxDocument, read_options, xls::XlsDocument, xlsx::XlsxDocument,
    Document, DocumentFormat, OfficeError,
};

use crate::package::Refusal;

/// The memory `office_oxide` may use for one file: enough for a book, below what a phone can spare.
const MEMORY_BYTES: u64 = 512 << 20;

/// What `office_oxide` is asked for: the text as it stands, no deleted or hidden text, no office file inside the file, and a memory limit.
fn parse_options() -> ParseOptions {
    let mut options = ParseOptions::default();
    options.include_deleted_text = false;
    options.include_hidden_text = false;
    options.limits.memory_bytes = MEMORY_BYTES;
    options.limits.embedded_depth = 0;
    options
}

/// About what the parser holds in memory for the file at `bytes`: eight times its size (an estimate, not measured), and never more than it
/// is allowed.
fn holds(bytes: &[u8]) -> u64 {
    (bytes.len() as u64).saturating_mul(8).min(MEMORY_BYTES)
}

/// The reader of `format` reads `source` on this thread, under the same limits as the parser. An error is no matter here: the parser says it
/// again.
fn try_reader(source: &mut (impl Read + Seek), format: DocumentFormat) -> Result<(), OfficeError> {
    static LIMITS: Once = Once::new();
    LIMITS.call_once(|| {
        let options = parse_options();
        options.limits.apply();
        read_options::set_include_hidden_text(options.include_hidden_text);
        read_options::set_include_deleted_text(options.include_deleted_text);
    });
    match format {
        DocumentFormat::Docx => DocxDocument::from_reader(source).map(drop).map_err(OfficeError::from),
        DocumentFormat::Xlsx => XlsxDocument::from_reader(source).map(drop).map_err(OfficeError::from),
        DocumentFormat::Pptx => PptxDocument::from_reader(source).map(drop).map_err(OfficeError::from),
        DocumentFormat::Doc => DocDocument::from_reader(source).map(drop).map_err(OfficeError::from),
        DocumentFormat::Xls => XlsDocument::from_reader(source).map(drop).map_err(OfficeError::from),
        DocumentFormat::Ppt => PptDocument::from_reader(source).map(drop).map_err(OfficeError::from),
    }
}

/// Every reader the parser would use for `source`: an old file that is no `format` is tried as the other old kinds.
fn try_readers<R: Read + Seek>(source: impl Fn() -> R, format: DocumentFormat) {
    let old = [DocumentFormat::Doc, DocumentFormat::Xls, DocumentFormat::Ppt];
    if try_reader(&mut source(), format).is_err() && old.contains(&format) {
        for other in old.into_iter().filter(|other| *other != format) {
            // drop: the parser says it again
            let _ = try_reader(&mut source(), other);
        }
    }
}

/// Reads the file that `source` gives and hands it to `make`, all of it behind the wall.
fn read_from<R: Read + Seek + Send + 'static, T: Send + 'static>(
    source: impl Fn() -> R + Send + 'static,
    format: DocumentFormat,
    holds: u64,
    make: impl FnOnce(Document) -> T + Send + 'static,
) -> Result<Result<T, String>, Refusal> {
    crate::foreign::read(source, holds, move |source| {
        try_readers(&source, format);
        Document::from_reader_with(source(), format, &parse_options()).map(make).map_err(|e| e.to_string())
    })
}

/// Reads the file at `bytes` and gives what `make` makes of it.
///
/// # Errors
/// [`Refusal::Unreadable`] when the parser panicked over the file; inside, the parser's own words for why it cannot read it.
pub(crate) fn read<T: Send + 'static>(
    bytes: &[u8],
    format: DocumentFormat,
    make: impl FnOnce(Document) -> T + Send + 'static,
) -> Result<Result<T, String>, Refusal> {
    let holds = holds(bytes);
    let bytes: Arc<[u8]> = bytes.into();
    read_from(move || Cursor::new(Arc::clone(&bytes)), format, holds, make)
}

/// The text of the Word file that `source` gives. For `examples/hostile_office.rs`: no file is known that makes the parser panic, so its source
/// does.
///
/// # Errors
/// As the readers of this crate.
#[doc(hidden)]
pub fn word_text_from<R: Read + Seek + Send + 'static>(source: impl Fn() -> R + Send + 'static) -> Result<Result<String, String>, Refusal> {
    read_from(source, DocumentFormat::Docx, 0, |document| document.plain_text())
}

#[cfg(test)]
#[path = "oxide_test.rs"]
mod oxide_test;
