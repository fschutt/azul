//! Azlin's own relay in the settings: it is offered when it answers. AzMeet looks once each time the settings are opened, and never before:
//! nobody who does not open them asks `connect.azlin.io` anything.

use super::*;
use crate::rooms::{AzlinRelay, AZLIN_RELAY};

/// What the settings know of it.
#[derive(Debug, Default)]
pub(crate) struct Looked {
    /// They were open at the last look at the clock.
    open: bool,
    pub(crate) found: AzlinRelay,
}

impl Looked {
    /// The settings are `open` now: whether they were opened just now.
    fn opened(&mut self, open: bool) -> bool {
        !std::mem::replace(&mut self.open, open) && open
    }
}

/// The question to the relay when the settings were opened, and offer relays. A meetings service on this computer is a local test, and a run
/// without a window a scenario: neither asks anybody outside.
pub(crate) fn look(s: &mut MeetState) -> Option<HttpJob> {
    let opened = s.azlin_relay.opened(kit::settings_open(&s.kit));
    let room = s.room.as_ref().filter(|room| opened && room.stage == Stage::Start)?;
    let local = server_address(&room.worker).is_some_and(|(host, _)| rooms::is_loopback_host(&host));
    (!local && !azul_appkit::headless::is_headless()).then(|| HttpJob::get(format!("{AZLIN_RELAY}/healthz"), on_answer, 0))
}

/// What the answer says. A page that somebody else shows at this address (a hotel's sign-in) is no relay.
fn found(answer: &Result<(u16, Option<Json>), String>) -> AzlinRelay {
    match answer {
        // drop: the word of another program (iroh-relay's /healthz), read here once into the enum
        Ok((200, Some(json))) if json_text(json, "status").is_some_and(|status| status == "ok") => AzlinRelay::Reachable,
        Ok(_) | Err(_) => AzlinRelay::NotReachable,
    }
}

extern "C" fn on_answer(data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some((mut data, _)) = reply_parts(data) else {
        return Update::DoNothing;
    };
    let found = found(&http_answer(result));
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    if std::mem::replace(&mut s.azlin_relay.found, found) == found {
        Update::DoNothing
    } else {
        Update::RefreshDom
    }
}

#[cfg(test)]
#[path = "azlin_relay_test.rs"]
mod azlin_relay_test;
