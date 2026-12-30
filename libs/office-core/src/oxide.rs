//! `office_oxide`, the parser of Word files and of the old Office files, behind the wall of [`crate::foreign`].
//!
//! It parses on a thread that it starts itself, and the wall knows only the threads of its own works. A damaged file that made the parser
//! panic there ended the program, although the call came from behind the wall. So a file is read twice: first by the reader of its format,
//! which works on the thread it is called on, and then by the parser as a whole. What the reader got through once, it gets through again.
//!
//! A Word file can have office files inside that are part of its text (`w:altChunk`), and the parser starts a thread for each. They are read
//! beforehand in the same way. When one of them stops its reader, the document opens without them and counts them among its unreadable
//! parts.
//!
//! What is not held: in a very large sheet of a workbook inside a Word file the parser looks for the ends of rows on one more thread.

use std::{
    io::{Cursor, Read, Seek},
    sync::{Arc, Once},
};

use office_oxide::{
    doc::DocDocument, docx::DocxDocument, options::ParseOptions, ppt::PptDocument, pptx::PptxDocument, read_options, xls::XlsDocument, xlsx::XlsxDocument,
    Document, DocumentFormat, OfficeError,
};

use crate::package::{self, Limits, Package, Refusal};

/// The memory `office_oxide` may use for one file: enough for a book, below what a phone can spare.
const MEMORY_BYTES: u64 = 512 << 20;

/// What `office_oxide` is asked for: the text as it stands, no deleted or hidden text, and a memory limit.
fn parse_options() -> ParseOptions {
    let mut options = ParseOptions::default();
    options.include_deleted_text = false;
    options.include_hidden_text = false;
    options.limits.memory_bytes = MEMORY_BYTES;
    options
}

/// About what the parser holds in memory for the file at `bytes`: eight times its size (an estimate, not measured), and never more than it
/// is allowed.
fn holds(bytes: &[u8]) -> u64 {
    (bytes.len() as u64).saturating_mul(8).min(MEMORY_BYTES)
}

/// The office files inside a Word file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Inside {
    /// Their readers get through them.
    Read,
    /// One of them stops its reader, or there are more than the parser opens.
    LeftOut,
}

/// The format of a part of a package that is an office file itself.
fn office_file(name: &str) -> Option<DocumentFormat> {
    name.rsplit_once('.').and_then(|(_, ending)| DocumentFormat::from_extension(ending))
}

/// The reader of `format` reads `source` on this thread, under the same limits as the parser. An error is no matter here: the parser says it
/// again.
fn try_reader(source: &mut (impl Read + Seek), format: DocumentFormat) -> Result<(), OfficeError> {
    static LIMITS: Once = Once::new();
    LIMITS.call_once(|| {
        let mut options = parse_options();
        // the files inside have their own turn: here they would get a thread again
        options.limits.embedded_depth = 0;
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

/// Reads the office files inside the package at `bytes`, and the ones inside those, as deep as the parser goes (`levels`). `left`: how many
/// the parser opens at most.
fn try_inside(bytes: &[u8], package: &Package, levels: usize, left: &mut usize) -> Inside {
    if levels == 0 {
        return Inside::Read;
    }
    for entry in &package.entries {
        let Some(format) = office_file(&entry.name) else { continue };
        let Some(fewer) = left.checked_sub(1) else { return Inside::LeftOut };
        *left = fewer;
        let Some(part) = package::read_part(bytes, &entry.name, Limits::default().max_part_bytes) else { return Inside::LeftOut };
        try_readers(|| Cursor::new(part.as_slice()), format);
        if format == DocumentFormat::Docx {
            let Ok(package) = package::open(&part, &Limits::default()) else { return Inside::LeftOut };
            if try_inside(&part, &package, levels - 1, left) == Inside::LeftOut {
                return Inside::LeftOut;
            }
        }
    }
    Inside::Read
}

/// Reads the file that `source` gives and hands it to `make`, all of it behind the wall.
fn read_from<R: Read + Seek + Send + 'static, T: Send + 'static>(
    source: impl Fn() -> R + Send + 'static,
    format: DocumentFormat,
    inside: Inside,
    holds: u64,
    make: impl FnOnce(Document) -> T + Send + 'static,
) -> Result<Result<T, String>, Refusal> {
    crate::foreign::read(source, holds, move |source| {
        try_readers(&source, format);
        let mut options = parse_options();
        if inside == Inside::LeftOut {
            options.limits.embedded_depth = 0;
        }
        Document::from_reader_with(source(), format, &options).map(make).map_err(|e| e.to_string())
    })
}

/// Reads the file at `bytes` and gives what `make` makes of it. `package`: the parts of a Word file; an old file has none.
///
/// # Errors
/// [`Refusal::Unreadable`] when the parser panicked over the file; inside, the parser's own words for why it cannot read it.
pub(crate) fn read<T: Send + 'static>(
    bytes: &[u8],
    format: DocumentFormat,
    package: Option<&Package>,
    make: impl FnOnce(Document) -> T + Send + 'static,
) -> Result<Result<T, String>, Refusal> {
    let holds = holds(bytes);
    let bytes: Arc<[u8]> = bytes.into();
    let inside = match package.filter(|package| package.entries.iter().any(|entry| office_file(&entry.name).is_some())) {
        None => Inside::Read,
        Some(package) => {
            let limits = parse_options().limits;
            let mut left = limits.embedded_packages;
            let work = (Arc::clone(&bytes), package.clone());
            crate::foreign::read(work, holds, move |(bytes, package)| try_inside(&bytes, &package, limits.embedded_depth, &mut left))
                .unwrap_or(Inside::LeftOut)
        }
    };
    read_from(move || Cursor::new(Arc::clone(&bytes)), format, inside, holds, make)
}

/// The text of the Word file that `source` gives. For `examples/hostile_office.rs`: no file is known that makes the parser panic, so its source
/// does.
///
/// # Errors
/// As the readers of this crate.
#[doc(hidden)]
pub fn word_text_from<R: Read + Seek + Send + 'static>(source: impl Fn() -> R + Send + 'static) -> Result<Result<String, String>, Refusal> {
    read_from(source, DocumentFormat::Docx, Inside::Read, 0, |document| document.plain_text())
}

#[cfg(test)]
#[path = "oxide_test.rs"]
mod oxide_test;
