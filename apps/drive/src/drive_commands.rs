//! What can be done with one thing of AzDrive's pages and dialogs: one list for each thing (`azul_appkit::commands`). The kit makes of
//! it the main button and the "..." with the rest, and on a phone the sheet from below. The ribbon and the menus of files keep their
//! own table ([`crate::actions`]).

use azul::prelude::*;
use azul_appkit::commands::{self, CommandHost, Commands, Opened, Place};

use crate::{
    actions::{self, Action},
    add_flow::{self, AddEvent},
    ui_add_drive::everywhere,
    ui_bridge::{self, BridgeAct},
    with_state, DriveState,
};
#[cfg(feature = "encryption")]
use crate::{
    recovery::{self, PaperWay, Which},
    recovery_contacts::{self, ContactAct},
};

/// What a command does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    /// What the ribbon and the menus do too.
    Window(Action),
    /// A step of "Add drive".
    Add(AddEvent),
    /// The bridge to other programs.
    Bridge(BridgeAct),
    /// A page with a recovery code: printed, or kept as a file.
    #[cfg(feature = "encryption")]
    Paper(Which, PaperWay),
    /// What a trusted contact does.
    #[cfg(feature = "encryption")]
    Contact(ContactAct),
}

impl CommandHost for DriveState {
    type Act = Act;

    fn phone(&self) -> bool {
        self.phone
    }

    fn opened(&self) -> Option<&Opened<Act>> {
        self.opened.as_ref()
    }

    fn set_opened(&mut self, opened: Option<Opened<Act>>) {
        self.opened = opened;
    }

    fn run(app: &mut RefAny, info: &mut CallbackInfo, act: Act) -> Update {
        match act {
            Act::Window(action) => with_state(app, info, |info, app, s| actions::run_action(info, app, s, action)),
            Act::Add(event) => everywhere(with_state(app, info, |info, app, s| add_flow::event(info, app, s, event))),
            Act::Bridge(act) => with_state(app, info, |info, app, s| ui_bridge::chosen(info, app, s, act)),
            #[cfg(feature = "encryption")]
            Act::Paper(which, way) => recovery::hand_out(app, info, which, way),
            #[cfg(feature = "encryption")]
            Act::Contact(act) => with_state(app, info, |info, app, s| recovery_contacts::chosen(info, app, s, act)),
        }
    }
}

/// The commands of a card or of a dialog: a quiet button and the "...".
#[must_use]
pub(crate) fn card_bar(app: &RefAny, list: &Commands<Act>) -> Dom {
    commands::bar::<DriveState>(app, list, Place::Card)
}

/// The open sheet of a phone: over the window, or over the dialog that shows.
#[must_use]
pub(crate) fn sheet(s: &DriveState, app: &RefAny) -> Option<Dom> {
    commands::sheet::<DriveState>(s, app)
}

/// `panel`, the content of a dialog's window, with the open sheet over it. The dialog is a window of its own: a sheet of the window
/// behind it would not be seen.
#[must_use]
pub(crate) fn with_sheet(panel: Dom, s: &DriveState, app: &RefAny) -> Dom {
    match sheet(s, app) {
        // room for the title, a few rows and Cancel in a dialog that is lower than that
        Some(sheet) => Dom::create_div().with_css("position: relative; min-height: 320px;").with_child(panel).with_child(sheet),
        None => panel,
    }
}

#[cfg(test)]
#[path = "drive_commands_test.rs"]
mod drive_commands_test;
