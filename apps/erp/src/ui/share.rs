//! Files going out of the app and coming in, each through ONE function that calls the kit's
//! (`azul_appkit::share`, the one place the document apps decide what happens to a file).
//!
//! * [`share_out`]: every export (the register, one asset's schedule, a depreciation run) ends
//!   here. An export is a file in the data tree (`erp/exports/<name>.csv`, the user's ruling); the
//!   kit says what the person is told of it - where the file is - and hands it to the platform's
//!   share sheet where the kit has one (a phone), so nothing here changes then.
//! * [`open_in`]: every CSV that comes in starts the import preview here: the file the dialog
//!   read, the file the command line named (`--import`) and, once the platform hands files to the
//!   app ("Open with AzERP" in a files app or a mail), the file it handed over. A file bigger than
//!   the kit's cap is refused with the kit's sentence, never imported.
//! * [`on_open`]: what the system hands to the app (`CallbackInfo::set_open_handler`, registered
//!   when the window is up): the first CSV of the request starts the import preview through
//!   [`open_arrived`], a file that did not arrive says why.

use azul::prelude::{CallbackInfo, RefAny, Update};
use azul_appkit::{docs, share};

use super::Erp;

/// An export was written into the data tree under `key`: the kit's sentence is the notice (the
/// file as the person can find it), and the marker the scenarios and the driver read is
/// `AZERP_EXPORTED <key>`.
pub(crate) fn share_out(s: &mut Erp, info: &mut CallbackInfo, key: &str) {
    let path = s.data_root().join(key);
    s.state.notice = share::share_out(info, &path.display().to_string(), key);
    println!("AZERP_EXPORTED {key}");
}

/// A CSV file named `name` arrived with `bytes` (text that is not UTF-8 reads with replacement
/// characters, the import page then shows the rows it could not map): the import page shows its
/// preview. Nothing of a file over the kit's cap is read.
pub(crate) fn open_in(s: &mut Erp, name: &str, bytes: &[u8]) {
    let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if let Some(refusal) = share::open_refusal(len, docs::MAX_OPEN_BYTES) {
        s.state.notice = format!("{name}: {refusal}");
        return;
    }
    let text = String::from_utf8_lossy(bytes);
    s.state.start_import(name, &text);
    println!("AZERP_IMPORT_PREVIEW {name}");
}

/// The files the system handed to the app ([`share::arrived_files`]: the working copies, or the
/// reason one did not arrive): the first file that can be opened starts the import preview
/// ([`open_in`]; the import page holds one file at a time), a file over the kit's cap is refused
/// with its sentence before it is read, one that did not arrive says why.
pub(crate) fn open_arrived(s: &mut Erp, files: Vec<share::Arrived>) {
    let mut opened = false;
    for file in files {
        match file {
            share::Arrived::File { name, path } => {
                if opened {
                    continue;
                }
                if let Some(refusal) = share::open_refusal_at(&path, docs::MAX_OPEN_BYTES) {
                    s.state.notice = format!("{name}: {refusal}");
                    continue;
                }
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        open_in(s, &name, &bytes);
                        opened = true;
                    }
                    Err(e) => s.state.notice = format!("{name}: {e}"),
                }
            }
            share::Arrived::Failed { sentence } => s.state.notice = sentence,
        }
    }
}

/// What the system hands to the app ("Open with AzERP" in a files app, a CSV shared from a mail).
pub extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request().into_option() else {
        return Update::DoNothing;
    };
    let arrived = share::arrived_files(&request);
    if arrived.is_empty() {
        return Update::DoNothing;
    }
    super::with_erp(&mut data, &mut info, move |s, _| open_arrived(s, arrived))
}

#[cfg(test)]
#[path = "share_test.rs"]
mod share_test;
