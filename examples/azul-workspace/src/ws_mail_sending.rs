//! The Sending tab of Mail: how the mail of the company leaves the server. A card that says whether
//! outgoing port 25 is open and what to do when it is not (`ws_port25`), then one card per domain
//! about its relay: "Outgoing mail" (`ws_mail_relay`).

use azul::prelude::*;

use crate::{ws_look::frame_page, ws_mail_relay, ws_port25, Manager};

/// The page of the Sending tab.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let mut cards = ws_port25::card_of(m, app);
    cards.extend(ws_mail_relay::cards(m, app));
    frame_page("workspace-page-sending", cards)
}
