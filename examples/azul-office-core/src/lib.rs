//! azul-office-core: the file formats of AzWriter, AzSheets and AzShow, without azul types.
//!
//! The three apps keep their documents in files of their own: Markdown, a workbook, a `.show` deck. Word, Excel and PowerPoint files
//! meet them at the edge. A file comes in and becomes a document of the app. A document goes out as a file other programs open.
//! This crate is that edge.
//!
//! - [`package`]: what is inside an OOXML zip, checked before anything reads it. Size, entries and zip bombs are limited.
//! - [`report`]: what a file has that the apps do not keep, counted from the package.
//! - [`xlsx`]: the repair of the style sheet that keeps IronCalc's importer from panicking on a workbook that leaves optional parts out.
//! - [`docx`]: a Word document as the small model AzWriter edits, and the writer that makes the `.docx` file.
//! - [`docx_read`]: Word files read into that model (through `office_oxide`), after the package is checked.
//! - [`pptx`]: a PowerPoint deck as the small model AzShow edits, and the writer that makes the `.pptx` file.
//! - [`pptx_read`]: PowerPoint files read into that model (through the viewer's parser), after the package is checked.
//!
//! Every function takes bytes and returns bytes or a value. None touches a file. None is meant to panic on a hostile file; the tests flip
//! and cut files to check it.

pub mod docx;
#[cfg(feature = "docx")]
pub mod docx_read;
pub mod package;
pub mod pptx;
#[cfg(feature = "pptx")]
pub mod pptx_read;
pub mod report;
pub mod xlsx;
