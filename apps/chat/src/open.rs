//! A link of a conversation that is clicked outside the app (`azlin://chat/<room>#<secret>` in a mail, a message or on a page): the system
//! hands it over, also the one that starts the app. The other hosts of the scheme belong to the other Azlin apps; Android and the desktops
//! do not send them here, an iPhone does.

use azul::prelude::*;
use azul_chat_core::space::read_chat_link;

use crate::{
    actions::{self, Action},
    ui,
};

/// The longest link that is looked at, characters: one of a conversation has about a hundred.
const MAX_LINK_CHARS: usize = 2048;

/// The conversation link among `links`: the last one, when several come at once.
pub(crate) fn chat_link_of(links: &[String]) -> Option<String> {
    let mut found = links.iter().rev().map(|link| link.trim());
    found.find(|link| link.chars().count() <= MAX_LINK_CHARS && read_chat_link(link).is_some()).map(str::to_string)
}

/// The app's open handler.
pub(crate) extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let opened = azul_appkit::arrive::opened(&info);
    let Some(link) = chat_link_of(&opened.links) else {
        eprintln!("[azchat] not opened: no link of a conversation");
        return Update::DoNothing;
    };
    ui::with_app(&mut data, &mut info, |s, info, app| actions::run_on(s, info, app, Action::OpenLink(link)))
}

#[cfg(test)]
#[path = "open_test.rs"]
mod open_test;
