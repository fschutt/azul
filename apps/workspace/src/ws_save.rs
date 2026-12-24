//! "Save as a file": the save dialog of the system asks for the place, and the text is written there.

use std::path::{Path, PathBuf};

use azul::{dialog::SaveTargetResult, prelude::*, str::String as AzString};
use azworkspace_core::words::Words;

use crate::Manager;

/// The text, and the window that is told how it went.
struct Request {
    app: RefAny,
    text: String,
}

/// What the dialog answered.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place {
    File(PathBuf),
    /// The person closed the dialog.
    Cancelled,
    /// The dialog did not open; why.
    NoDialog(String),
    /// A place that is no file of this computer.
    Elsewhere,
}

/// Opens the dialog for `text`, with `name` as the name of the file.
pub(crate) fn ask(app: &RefAny, name: &str, text: String) {
    let title = azul_appkit::l10n::label("azworkspace-adv-save");
    let request = RefAny::new(Request { app: app.clone(), text });
    let _request = azul::dialog::FileDialog::save_file(title, AzString::from(name), request, on_place);
}

fn place(result: SaveTargetResult) -> Place {
    match (result.target.into_option(), result.error.into_option()) {
        (Some(target), _) => target.as_path().into_option().map_or(Place::Elsewhere, |path| Place::File(PathBuf::from(path.inner.as_str()))),
        (None, Some(why)) => Place::NoDialog(why.as_str().to_string()),
        (None, None) => Place::Cancelled,
    }
}

/// Writes `text` to `path`; the words that say how it went.
pub(crate) fn write(path: &Path, text: &str) -> Words {
    match azul_appkit::update::write_bytes(path, text.as_bytes()) {
        Ok(()) => Words::new("azworkspace-adv-saved").arg("path", path.display()),
        Err(_) => Words::new("azworkspace-save-failed").arg("path", path.display()),
    }
}

/// What the window says after the answer; `None` after a cancel.
fn answer(place: Place, text: &str) -> Option<Words> {
    match place {
        Place::File(path) => Some(write(&path, text)),
        Place::Cancelled => None,
        Place::NoDialog(why) => Some(Words::new("azworkspace-save-no-dialog").arg("why", why)),
        Place::Elsewhere => Some(Words::new("azworkspace-save-elsewhere")),
    }
}

extern "C" fn on_place(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some(result) = SaveTargetResult::downcast(result).into_option() else { return Update::DoNothing };
    let Some((mut app, text)) = data.downcast_ref::<Request>().map(|request| (request.app.clone(), request.text.clone())) else { return Update::DoNothing };
    let place = place(result);
    let is_locked = app.downcast_ref::<Manager>().is_none_or(|m| m.ws.login.shown());
    let words = match place {
        // The window locked behind the dialog: whoever answers it now is not the person who asked for the file.
        Place::File(path) if is_locked => Some(Words::new("azworkspace-save-failed").arg("path", path.display())),
        place => answer(place, &text),
    };
    let Some(words) = words else { return Update::DoNothing };
    let Some(mut m) = app.downcast_mut::<Manager>() else { return Update::DoNothing };
    m.ws.notice = Some(words);
    if m.ws.login.locked.is_some() {
        m.ws.put_aside();
    }
    Update::RefreshDom
}

#[cfg(test)]
#[path = "ws_save_test.rs"]
mod ws_save_test;
