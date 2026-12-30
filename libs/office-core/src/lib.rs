//! azlin-office-core: the file formats of AzWriter, AzSheets and AzShow, without azul types.
//!
//! The three apps keep their documents in files of their own: Markdown, a workbook, a `.show` deck. Word, Excel and PowerPoint files
//! meet them at the edge. A file comes in and becomes a document of the app. A document goes out as a file other programs open.
//! This crate is that edge.
//!
//! - [`open`]: what a file is. Packages, old binary files, files with a password and files of other families are told apart by their bytes.
//! - [`odf`] (feature `odf`): OpenDocument text files and presentations, read into the models and written as the package of the family.
//! - [`recover`]: a zip whose end is missing or whose list of parts is damaged, read from its start: the whole parts make the package.
//! - [`names`]: part names written the standard way (backslashes, other case, a main part in another place), so such a file opens.
//! - [`patch`]: a lossless save. The package is kept, only the parts that changed are written again, the others are copied byte for byte.
//! - [`package`]: what is inside an OOXML zip, checked before anything reads it. Size, entries and zip bombs are limited.
//! - [`sheets_import`] (feature `calamine`): old `.xls`, `.xlsb` and `.ods` spreadsheets, read by calamine and written as a small `.xlsx`.
//! - [`report`]: what a file has that the apps do not keep, counted from the package.
//! - [`xlsx_patch`]: changes cells in the sheet parts of an Excel file and copies the rest.
//! - [`xlsx_layout`]: writes the widths and heights, the hidden rows, the merged cells, the frozen panes, the grid lines and the tab colour of a sheet into its part.
//! - [`sheet_track`]: which sheet of the file each sheet of the open workbook is, after sheets were added, deleted, renamed or moved.
//! - [`xlsx_structure`]: writes the sheets (new, deleted, renamed, moved) and the defined names of a workbook into `xl/workbook.xml`.
//! - [`xlsx_style`]: adds cell formats to the style sheet of an Excel file, for cells that look another way.
//! - [`xlsx`]: the repair of the style sheet that keeps IronCalc's importer from panicking on a workbook that leaves optional parts out.
//! - [`xlsx_scan`]: the pre-analysis of a workbook (cells, formulas, saved values, volatile functions, whole-column references), one cheap
//!   pass before any engine runs, and the limits it holds a workbook to.
//! - [`xlsx_peek`]: the first picture of a workbook from its saved values and styles, without an engine (the view shown while the engine loads).
//! - [`xlsx_book`] and [`xml_lite`]: the sheets of a workbook, and the tolerant tag reader the first look is built on.
//! - [`text_patch`]: changes the text of runs in a Word file or on the slides of a PowerPoint file and copies the rest.
//! - [`docx_keep`]: a changed document written into the Word file it came from. What the editor does not show stays where it is.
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
pub mod text_patch;
#[cfg(feature = "docx")]
pub mod docx_keep;
#[cfg(feature = "docx")]
mod keep_diff;
#[cfg(feature = "docx")]
mod keep_parts;
#[cfg(feature = "docx")]
mod keep_table;
#[cfg(feature = "docx")]
mod wml;
#[cfg(feature = "docx")]
pub mod docx_peek;
#[cfg(feature = "docx")]
pub mod docx_read;
#[cfg(feature = "odf")]
pub mod odf;
#[cfg(feature = "calamine")]
mod biff_dims;
#[cfg(feature = "calamine")]
mod ods_room;
#[cfg(feature = "calamine")]
mod sheet_room;
#[cfg(any(feature = "docx", feature = "pptx", feature = "calamine"))]
mod foreign;
#[cfg(feature = "docx")]
mod oxide;
#[cfg(feature = "docx")]
#[doc(hidden)]
pub use oxide::word_text_from;
#[cfg(any(feature = "crypto", feature = "calamine"))]
mod cfb_map;
pub mod names;
pub mod open;
pub mod package;
pub mod patch;
#[cfg(any(feature = "docx", feature = "pptx"))]
mod peek;
pub mod pptx;
#[cfg(feature = "pptx")]
pub mod pptx_peek;
#[cfg(feature = "pptx")]
pub mod pptx_read;
pub mod recover;
pub mod report;
pub mod sheet_track;
#[cfg(feature = "calamine")]
mod ods_formula;
#[cfg(feature = "calamine")]
pub mod sheets_import;
pub mod xlsx;
pub mod xlsx_book;
pub mod xlsx_layout;
pub mod xlsx_patch;
pub mod xlsx_peek;
pub mod xlsx_scan;
pub mod xlsx_structure;
pub mod xlsx_style;
#[cfg(feature = "crypto")]
mod xls_crypt;
pub mod xml_lite;
