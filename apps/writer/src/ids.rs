//! Every DOM id and class AzWriter names, once, with the app's prefix
//! (`__azwriter_`, as the widgets' `__azul_`): user ruling 2026-10-02.
//!
//! Each is a `const AzString` (`AzString::from_const_str` borrows the static
//! bytes: no allocation, no second copy); `.with_id(X)` / `.with_class(X)`
//! take it as it is.

use azul::str::String as AzString;

/// The editing host of the document: a page's host is
/// `__azwriter_doc-page-<first block>`, a block `__azwriter_doc-<index>`.
pub const DOC_HOST: AzString = AzString::from_const_str("__azwriter_doc");
/// The scrolling canvas the A4 sheets sit on.
pub const CANVAS: AzString = AzString::from_const_str("__azwriter_canvas");
/// The virtual view that materializes the visible pages.
pub const PAGES: AzString = AzString::from_const_str("__azwriter_pages");
/// One A4 sheet (the class of every page's paper).
pub const SHEET: AzString = AzString::from_const_str("__azwriter_sheet");
/// What a blank sheet says ("Start writing...", with a caret): under the editor, gone with the first word.
pub const PLACEHOLDER: AzString = AzString::from_const_str("__azwriter_placeholder");
/// The empty state shown when no document is open.
pub const EMPTY: AzString = AzString::from_const_str("__azwriter_empty");
/// The word count pane (the `Preview` that the measure of line 1 opens).
pub const WORDS_PANE: AzString = AzString::from_const_str("__azwriter_words");
/// The drawer of all styles.
pub const STYLES_PANE: AzString = AzString::from_const_str("__azwriter_styles");
/// The drawer of the typography.
pub const TYPOGRAPHY_PANE: AzString = AzString::from_const_str("__azwriter_typography");
/// The chips of the Styles group.
pub const STYLE_CHIPS: AzString = AzString::from_const_str("__azwriter_style-chips");
/// The cross of the word count pane.
pub const WORDS_CLOSE: AzString = AzString::from_const_str("__azwriter_words_close");
/// The button of the Close page.
pub const CLOSE_DOCUMENT: AzString = AzString::from_const_str("__azwriter_close_document");
/// The button of the settings page while the settings are not open (a phone shows every page).
pub const OPEN_SETTINGS: AzString = AzString::from_const_str("__azwriter_open_settings");
/// The backstage's list of documents.
pub const DOC_LIST: AzString = AzString::from_const_str("__azwriter_doc-list");
/// A row of the document list: `__azwriter_open-<index>`.
pub const OPEN_ROW: AzString = AzString::from_const_str("__azwriter_open-");
/// The backstage's "Blank document" button.
pub const NEW_DOC: AzString = AzString::from_const_str("__azwriter_new-doc");
/// The backstage's "Import a file" button (a Markdown or Word file).
pub const IMPORT: AzString = AzString::from_const_str("__azwriter_import");
/// The backstage's "Save" button.
pub const SAVE: AzString = AzString::from_const_str("__azwriter_save");
/// The backstage's "Export as PDF" button.
pub const EXPORT_PDF: AzString = AzString::from_const_str("__azwriter_export-pdf");
/// The backstage's "Export as Word" button.
pub const EXPORT_DOCX: AzString = AzString::from_const_str("__azwriter_export-docx");
/// The backstage's "Save a Word file..." button (the system's save dialog).
pub const SAVE_COPY_DOCX: AzString = AzString::from_const_str("__azwriter_save-copy-docx");
/// The backstage's "Export as Markdown" button.
pub const EXPORT_MD: AzString = AzString::from_const_str("__azwriter_export-md");
/// The backstage's "Delete" button (the open document's file).
pub const DELETE: AzString = AzString::from_const_str("__azwriter_delete");
/// The line under the page with the last problem or notice.
pub const NOTICE: AzString = AzString::from_const_str("__azwriter_notice");
/// The settings page's own section (the page view).
pub const SETTINGS_VIEW: AzString = AzString::from_const_str("__azwriter_settings-view");
/// The About dialog's frame.
pub const ABOUT: AzString = AzString::from_const_str("__azwriter_about");

/// The band of the File tab: where the person is, the title, the buttons, the search line.
pub const BAND: AzString = AzString::from_const_str("__azwriter_band");

/// The first line of the band: where the caret is, and the field a person types a page, a heading or a line into.
pub const JUMP_FIELD: AzString = AzString::from_const_str("__azwriter_jump");
/// The second line of the band: the title of the document, which the person can change.
pub const TITLE_FIELD: AzString = AzString::from_const_str("__azwriter_title");

/// The frame of the window (azul's `AppFrame`): the sidebar, the ribbon, the text, the status bar.
pub const FRAME: AzString = AzString::from_const_str("__azwriter_frame");
/// The sidebar: the open documents, the outline, the pages, the styles; collapsed, the rail.
pub const SIDEBAR: AzString = AzString::from_const_str("__azwriter_sidebar");
/// The ribbon: the tab row and the active tab's band (File shows the location).
pub const RIBBON: AzString = AzString::from_const_str("__azwriter_ribbon");
/// A block of the document: `__azwriter_doc-<index>` (the engine's block ids).
pub const BLOCK_PREFIX: &str = "__azwriter_doc-";
