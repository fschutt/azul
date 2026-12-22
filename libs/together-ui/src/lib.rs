//! Several people in one document, for programs with a window (azlin-together does the work).
//!
//! - [`doc`]: one rich text between the editor and the merge.
//! - [`home`]: a document of this device that others join.
//! - [`live`]: azul's endpoint under it.
//! - [`rich`]: the rich text AzWriter, AzNotes and AzMail share, to and from the merge, and the places of carets.

pub mod doc;
pub mod home;
pub mod live;
pub mod rich;
