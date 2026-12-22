//! azlin-importer: export files of other services into the Azlin apps.
//!
//! The steps, each a module and each without a window:
//!
//! 1. [`archive`]: the picked files (a `.zip`, several parts of one, a folder, a single file) as ONE list of entries. Names that leave
//!    the archive, links, archives that unpack to far more than they weigh and entries over a limit are refused and named.
//! 2. [`sources`]: which service wrote the entries, and what is in them: notes, tasks, contacts, events, pictures, files ([`model`]).
//! 3. [`plan`]: what each item is to the data that is there: new, there already, changed since the last import, or probably a
//!    duplicate. This is the preview; nothing is written.
//! 4. [`run`]: writes the plan. Only names that are free are written, never over a file. A journal names every file before it is
//!    written, so a stopped import can be undone too. [`run::undo`] takes back one whole import: it removes the files that are still
//!    as they were imported and keeps every file that was changed since.
//! 5. [`work`]: these steps as the jobs a window starts.
//! 6. [`report`]: what was taken over and, line by line, what was not.
//!
//! Nothing is ever changed or deleted in the export file itself or at the service.
//!
//! The feature `ui` adds `ui`: the import window every app opens with one call.

pub mod archive;
pub mod clean;
pub mod hash;
pub mod html;
pub mod limits;
pub mod model;
pub mod plan;
pub mod report;
pub mod run;
pub mod sources;
pub mod words;
pub mod work;

#[cfg(feature = "ui")]
pub mod ids;
#[cfg(feature = "ui")]
pub mod ui;

#[cfg(test)]
mod testing;
#[cfg(test)]
mod loss_test;
#[cfg(test)]
mod second_look_test;
