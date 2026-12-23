//! Several people in one document, for programs with a window (azlin-together does the work).
//!
//! - [`doc`]: one rich text between the editor and the merge.
//! - [`editor`]: the same for azul's editor, with the carets.
//! - [`home`]: a document of this device that others join.
//! - [`live`]: azul's endpoint under it.
//! - [`share`]: the Share sheet.
//! - [`program`]: a program's documents that are open with others: the timer, the links, the sheet's buttons.
//! - [`rich`]: the rich text AzWriter, AzNotes and AzMail share, to and from the merge, and the places of carets.

pub mod doc;
pub mod editor;
pub mod home;
mod kept;
pub mod live;
pub mod program;
pub mod rich;
pub mod share;
pub mod start;

pub use kept::TextMark;
