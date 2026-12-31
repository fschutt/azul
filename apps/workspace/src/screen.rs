//! What a screen is handed by whatever shows it, and what a screen asks of it back.
//!
//! A screen of the Pages and the Runners sections is a module with its own state, its own messages and
//! two functions: `update(state, model, facts, sheet, message) -> Vec<Cmd>` and a view that takes
//! `(state, model, facts)`. It reaches nothing else: the model is the workspace of the core crate, the machines are
//! the backend traits of the core crate (handed in by [`Facts::backends`]), and everything that would
//! change something outside the screen (the sheet that lies over the page, the notice, a save, the clipboard, a
//! job on a worker) is a [`Cmd`] that the host carries out. The window of AzWorkspace is one host
//! (`ws_host`); a window of a program with the pages alone can be another, with the same screens.
//!
//! This file and the screens name no type of the window. The direction is: screens, then this file and the
//! core crate; the window, then the screens.

use azworkspace_core::{
    admin_model::{Action, Role, Workspace},
    limits::Limits,
    words::{Outcome, Words},
};

use crate::{ws_backends::Backends, ws_notify::Outgoing};

/// Whether the person who started some work still sits there when its answer comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seat {
    Taken,
    /// He signed out meanwhile: what was found is written down, and nothing that follows it runs.
    Left,
}

/// What the host tells a screen about the world around it, read only. It is cheap to copy: it holds borrows.
#[derive(Clone, Copy)]
pub(crate) struct Facts<'a> {
    /// The seams to the machines.
    pub(crate) backends: &'a Backends,
    pub(crate) limits: &'a Limits,
    /// The address of the person who acts (empty while there is nobody).
    pub(crate) actor: &'a str,
    pub(crate) seat: Seat,
    /// Now, in seconds since 1970. The screens never read a clock themselves.
    pub(crate) now: u64,
    /// Today, as the day number the model counts in.
    pub(crate) today: u32,
    /// A phone: sheets lead on to each other, and a list shows the open one as a sheet.
    pub(crate) phone: bool,
    /// The tab of this screen is the one on show.
    pub(crate) shown: bool,
    /// What was said last, for the sheet to show (the screens only read it; they say new words with [`Cmd::Notice`]).
    pub(crate) notice: Option<&'a Words>,
    /// How many pieces of work run now.
    pub(crate) running: usize,
    /// Nothing else is going on that the person waits for: no first setup, no key that waits to be opened, no sample run.
    /// The look that runs by itself only runs when this is so.
    pub(crate) calm: bool,
}

impl Facts<'_> {
    /// The role of the person who acts.
    pub(crate) fn role(&self, model: &Workspace) -> Option<Role> {
        model.acting_role(self.actor)
    }

    /// Whether the person who acts may look after the servers and what runs on them (the pages, the networks, the runners).
    pub(crate) fn may_manage_servers(&self, model: &Workspace) -> bool {
        self.role(model).is_some_and(|role| role.allows(Action::ManageServers))
    }
}

/// What a screen asks of its host. `S` is the sheet type of the screen, `X` what only this screen asks for (its jobs, a
/// way to another screen).
pub(crate) enum Cmd<S, X> {
    /// Opens this sheet, in place of the one that was open.
    Open(S),
    /// Closes the sheet that is open, and lets the screens forget what only it held.
    Close,
    /// Says these words in the sheet or on the page (`None`: nothing is said).
    Notice(Option<Words>),
    /// The workspace changed: write it.
    Save,
    /// Puts this text on the clipboard.
    Copy(String),
    /// Puts this text on the clipboard, and says these words when it is there.
    CopySays(String, Words),
    /// Puts this secret on the clipboard, for a minute.
    CopySecret(azworkspace_core::secret_stores::Zeroizing<String>),
    /// Adds a line to the activity list.
    Log(u64, Words),
    /// A notification for the system (the host decides whether it can post one).
    Notify(Outgoing),
    /// No field has the cursor.
    Unfocus,
    /// What only this screen asks for.
    Out(X),
}

/// Whether a model command worked: its first note is said, its refusal too, and a save is asked for after it. The
/// commands a screen made are put after `cmds`.
pub(crate) fn done<S, X, T>(result: Outcome<T>, notes: impl FnOnce(T) -> Vec<Words>, cmds: &mut Vec<Cmd<S, X>>) -> bool {
    match result {
        Ok(value) => {
            cmds.push(Cmd::Notice(notes(value).into_iter().next()));
            cmds.push(Cmd::Save);
            true
        }
        Err(words) => {
            cmds.push(Cmd::Notice(Some(words)));
            false
        }
    }
}

/// A world for the test of a screen with no window around it: the stand-in machines, the default limits, a person who acts.
#[cfg(test)]
pub(crate) struct Stage {
    pub(crate) backends: Backends,
    pub(crate) limits: Limits,
    pub(crate) actor: String,
    pub(crate) seat: Seat,
    pub(crate) phone: bool,
    pub(crate) notice: Option<Words>,
}

#[cfg(test)]
impl Stage {
    /// The seconds of the stand-in world: the same as the sample of the core crate.
    pub(crate) const NOW: u64 = azworkspace_core::networks_sample::SAMPLE_SECONDS;

    pub(crate) fn new(actor: &str) -> Stage {
        Stage { backends: Backends::sample(Stage::NOW), limits: Limits::default(), actor: actor.to_string(), seat: Seat::Taken, phone: false, notice: None }
    }

    pub(crate) fn facts(&self) -> Facts<'_> {
        Facts {
            backends: &self.backends,
            limits: &self.limits,
            actor: &self.actor,
            seat: self.seat,
            now: Stage::NOW,
            today: azworkspace_core::groups::day_of(Stage::NOW),
            phone: self.phone,
            shown: true,
            notice: self.notice.as_ref(),
            running: 0,
            calm: true,
        }
    }
}

#[cfg(test)]
#[path = "screen_test.rs"]
mod screen_test;
