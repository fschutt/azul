//! Updates: the table of the installed apps with Update, Revert, Uninstall and Check for updates
//! (the manager's own screen, kept as it was) and the channel and the update source (the manager's
//! settings screen). Both are the old screens, shown inside the new frame as two tabs.

use azul::prelude::*;

use crate::{apps, settings, ws_nav::View, Manager};

/// The page of the open view.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    if m.ws.view() == View::Channel {
        settings::screen(m, app)
    } else {
        apps::screen(m, app)
    }
}
