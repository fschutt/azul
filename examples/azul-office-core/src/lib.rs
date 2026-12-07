//! azul-office-core: the file formats of AzWriter, AzSheets and AzShow, without azul types.
//!
//! The three apps keep their documents in files of their own: Markdown, a workbook, a `.show` deck. Word, Excel and PowerPoint files
//! meet them at the edge. A file comes in and becomes a document of the app. A document goes out as a file other programs open.
//! This crate is that edge.
//!
//! - [`package`]: what is inside an OOXML zip, checked before anything reads it. Size, entries and zip bombs are limited.
//! - [`report`]: what a file has that the apps do not keep, counted from the package.
//! - [`xlsx`]: the repair of the style sheet that keeps IronCalc's importer from panicking on a workbook that leaves optional parts out.
//! - [`xlsx_scan`]: the pre-analysis of a workbook (cells, formulas, saved values, volatile functions, whole-column references), one cheap
//!   pass before any engine runs, and the limits it holds a workbook to.
//! - [`xlsx_peek`]: the first picture of a workbook from its saved values and styles, without an engine (the view shown while the engine loads).
//! - [`xlsx_book`] and [`xml_lite`]: the sheets of a workbook, and the tolerant tag reader the first look is built on.
//! - [`docx`]: a Word document as the small model AzWriter edits, and the writer that makes the `.docx` file.
//! - [`docx_read`]: Word files read into that model (through `office_oxide`), after the package is checked.
//! - [`docx_peek`]: the first page of a Word file, read from the first bytes of its body without inflating the rest (the view shown
//!   while the full import runs).
//! - [`pptx`]: a PowerPoint deck as the small model AzShow edits, and the writer that makes the `.pptx` file.
//! - [`pptx_read`]: PowerPoint files read into that model (through the viewer's parser), after the package is checked.
//! - [`pptx_peek`]: the first slides of a PowerPoint file, read from a package cut to them (the view shown while the full import runs).
//!
//! Every function takes bytes and returns bytes or a value. None touches a file. None is meant to panic on a hostile file; the tests flip
//! and cut files to check it.

pub mod docx;
#[cfg(feature = "docx")]
pub mod docx_peek;
#[cfg(feature = "docx")]
pub mod docx_read;
pub mod package;
#[cfg(any(feature = "docx", feature = "pptx"))]
mod peek;
pub mod pptx;
#[cfg(feature = "pptx")]
pub mod pptx_peek;
#[cfg(feature = "pptx")]
pub mod pptx_read;
pub mod report;
pub mod xlsx;
pub mod xlsx_book;
pub mod xlsx_peek;
pub mod xlsx_scan;
pub mod xml_lite;
