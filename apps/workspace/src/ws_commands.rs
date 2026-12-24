//! What can be done with a server, a domain, a website: one list for each thing (`azul_appkit::commands`). A page says the list; the
//! kit makes of it the main button, the "..." with the menu, the context menu of the row and a phone's sheet from below.
//!
//! What takes something away asks first: its act is a question ([`Act::Ask`]) or opens a sheet that asks.

use azul::prelude::*;
use azul_appkit::commands::{self, Choice, Command, CommandHost, Commands, Held, Opened, Place};

use crate::{ws_actions::Act, ws_look, Manager};

impl CommandHost for Manager {
    type Act = Act;

    fn phone(&self) -> bool {
        self.ws.phone
    }

    fn opened(&self) -> Option<&Opened<Act>> {
        self.ws.opened.as_ref()
    }

    fn set_opened(&mut self, opened: Option<Opened<Act>>) {
        self.ws.opened = opened;
    }

    fn refused(&self, act: &Act) -> Held {
        match crate::ws_rights::refused(&self.ws, act) {
            Some(words) => Held::Because(ws_look::say(&words)),
            None => Held::No,
        }
    }

    fn run(app: &mut RefAny, info: &mut CallbackInfo, act: Act) -> Update {
        crate::ws_actions::run(app, info, act)
    }
}

/// The commands of a page, in its head: the main one is the loud button.
#[must_use]
pub(crate) fn page_bar(app: &RefAny, list: &Commands<Act>) -> Dom {
    commands::bar::<Manager>(app, list, Place::Page)
}

/// The commands of a card, or of a row with one thing to do: a quiet button and the "...".
#[must_use]
pub(crate) fn card_bar(app: &RefAny, list: &Commands<Act>) -> Dom {
    commands::bar::<Manager>(app, list, Place::Card)
}

/// The "..." at the end of a row that a click opens.
#[must_use]
pub(crate) fn row_dots(app: &RefAny, list: &Commands<Act>) -> Dom {
    commands::bar::<Manager>(app, list, Place::Row)
}

/// `dom` with the list as its context menu (a phone: after a long press).
#[must_use]
pub(crate) fn with_menu(dom: Dom, app: &RefAny, list: &Commands<Act>) -> Dom {
    commands::on::<Manager>(dom, app, list)
}

/// One out of a few. `name` is what the choice is about.
#[must_use]
pub(crate) fn choice(app: &RefAny, id: &str, name: &str, options: &[Choice<Act>], chosen: Option<usize>) -> Dom {
    commands::choice::<Manager>(app, id, name, options, chosen)
}

/// "Check now" or "Look again" as its sign.
#[must_use]
pub(crate) fn again(id: &str, label: &str, act: Act) -> Command<Act> {
    Command::new(id, label, "refresh", act)
}

/// On or off, with its words before it.
#[must_use]
pub(crate) fn switch(app: &RefAny, id: &str, words: &str, is_on: bool, act: Act) -> Dom {
    commands::switch::<Manager>(app, id, words, is_on, act)
}

/// On or off in a row that says already what it is for.
#[must_use]
pub(crate) fn bare_switch(app: &RefAny, id: &str, name: &str, is_on: bool, act: Act) -> Dom {
    commands::bare_switch::<Manager>(app, id, name, is_on, act)
}

/// "Copy" as its sign alone, at the end of the text that it copies.
#[must_use]
pub(crate) fn copy(app: &RefAny, id: &str, act: Act) -> Dom {
    commands::icon_only::<Manager>(app, &Command::new(id, "azworkspace-copy", "content_copy", act))
}

/// The reason why nothing new is started while something runs.
pub(crate) const BUSY: &str = "azworkspace-busy";
