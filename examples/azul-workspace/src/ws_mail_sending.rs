//! The Sending tab of Mail: how the mail of the company leaves the server. A card that says whether
//! outgoing port 25 is open and what to do when it is not (`ws_port25`).

use azul::prelude::*;

use crate::{ws_look::frame_page, ws_port25, Manager};

/// The page of the Sending tab.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    frame_page("workspace-page-sending", ws_port25::card_of(m, app))
}
