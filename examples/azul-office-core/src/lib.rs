//! azul-office-core: the file formats of AzWriter, AzSheets and AzShow without azul types.
//!
//! The three apps keep documents in files of their own (Markdown, a workbook, a `.show` deck) and meet Word,
//! Excel and PowerPoint files at the edge: a file comes in and becomes a document of the app, a document goes out
//! as a file the other programs open. This crate is that edge.
//!
//! - [`package`]: what is inside an OOXML zip, checked before anything reads it (size, entries, zip bombs) and
//!   the plain-words list of the features the apps do not keep ([`report`]).
//! - [`docx`]: a Word document as the small model AzWriter edits, and the writer that makes the `.docx` file.
//! - [`docx_read`]: Word files read into that model (through `office_oxide`), after the package is checked.
//! - [`pptx`]: a PowerPoint deck as the small model AzShow edits, and the writer that makes the `.pptx` file.
//!
//! Every function takes bytes and returns bytes or a value; none touches a file, none panics on a hostile file.

pub mod docx;
#[cfg(feature = "docx")]
pub mod docx_read;
pub mod package;
pub mod pptx;
pub mod report;
