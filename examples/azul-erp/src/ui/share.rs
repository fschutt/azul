//! Files going out of the app and coming in, each through ONE function.
//!
//! * [`share_out`]: every export (the register, one asset's schedule, a depreciation run) ends
//!   here. An export is a file in the data tree (`erp/exports/<name>.csv`, the user's ruling; the
//!   notice that says where it is comes with it). Where the platform can share a file (a phone's
//!   share sheet) this is the one function that hands it over: the Share button and nothing else
//!   changes.
//! * [`open_in`]: every CSV that comes in starts the import preview here: the file the dialog
//!   read, the file the command line named (`--import`) and, once the platform hands files to the
//!   app ("Open with AzERP" in a files app or a mail), the file it handed over.

use super::Erp;

/// An export was written into the data tree under `key`: the marker the scenarios and the driver
/// read (`AZERP_EXPORTED <key>`).
pub(crate) fn share_out(key: &str) {
    println!("AZERP_EXPORTED {key}");
}

/// A CSV file named `name` arrived with `bytes` (text that is not UTF-8 reads with replacement
/// characters, the import page then shows the rows it could not map): the import page shows its
/// preview.
pub(crate) fn open_in(s: &mut Erp, name: &str, bytes: &[u8]) {
    let text = String::from_utf8_lossy(bytes);
    s.state.start_import(name, &text);
    println!("AZERP_IMPORT_PREVIEW {name}");
}

#[cfg(test)]
#[path = "share_test.rs"]
mod share_test;
