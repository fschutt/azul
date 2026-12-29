//! What AzMeet is started for: its window, or a room (`--open <link>`, `--join <link>`, and the link that AzCalendar's "Join meeting" gives).
//!
//! One AzMeet at a time works on its files (`azul_appkit::one_program`): a second start hands its wish to the window that is open already, as
//! a short text, and ends. The window opens the room as it opens a link of the system ([`crate::share::open_asked`]): its waiting room, or
//! its view when this device is in it. A meeting that is on is not left for it.
//!
//! A link is known only to the meeting server that made it. A start that names another server than the one this window works with is not
//! asked there: the window says so.
//!
//! The start ([`keep`]) and the window ([`Keeper::watch`]) go through this file only. When one of them leaves the link out, what is here has
//! no user any more, and that does not compile.

#![deny(dead_code)]

use std::path::Path;

use azul_appkit::one_program::{self, Start};

use super::*;
use crate::{
    args::{Args, JOIN_VAR, OPEN_VAR, WORKER_VAR},
    share::MAX_LINK_CHARS,
};

/// The meeting server a start names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum At {
    /// None: the one the open window works with.
    OfTheWindow,
    /// This one (`--worker`).
    Server(String),
}

/// What a start is for.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Wish {
    Window,
    /// The room of this link or code.
    Room { link: String, at: At },
}

/// What the open window does for a wish.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub(crate) enum Step {
    /// It is in front already.
    Front,
    Open(String),
    NotALink,
    /// The room is at this server, and the window works with another one.
    OtherServer(String),
}

impl Wish {
    /// What a start with these switches and this environment is for; `--open` before `--join`, as [`autostart`] takes them.
    pub(crate) fn of_start(args: &Args, env: impl Fn(&str) -> Option<String>) -> Wish {
        let Some(link) = args.setting_with(OPEN_VAR, &env).or_else(|| args.setting_with(JOIN_VAR, &env)) else {
            return Wish::Window;
        };
        // The switch only: a server in the environment gives way to the one saved in the settings (`meeting_server`).
        let at = args.switch(WORKER_VAR).map_or(At::OfTheWindow, |server| At::Server(server.to_string()));
        Wish::Room { link, at }
    }

    /// The text for the window that is open already. Empty: it only comes to the front.
    #[must_use]
    pub(crate) fn text(&self) -> String {
        match self {
            Wish::Window => String::new(),
            Wish::Room { link, at: At::OfTheWindow } => format!("room\n\n{link}"),
            Wish::Room { link, at: At::Server(server) } => format!("room\n{server}\n{link}"),
        }
    }

    /// Reads such a text; `None` for one that says nothing this version knows.
    #[must_use]
    pub(crate) fn of_text(text: &str) -> Option<Wish> {
        if text.is_empty() {
            return Some(Wish::Window);
        }
        let mut lines = text.splitn(3, '\n');
        match (lines.next(), lines.next(), lines.next()) {
            (Some("room"), Some(server), Some(link)) => {
                let at = if server.is_empty() { At::OfTheWindow } else { At::Server(server.to_string()) };
                Some(Wish::Room { link: link.to_string(), at })
            }
            _ => None,
        }
    }

    /// What a window that works with the meeting server `own` (empty: none) does for it.
    pub(crate) fn step(self, own: &str) -> Step {
        let Wish::Room { link, at } = self else {
            return Step::Front;
        };
        if link.chars().count() > MAX_LINK_CHARS || rooms::parse_room_link(&link).is_none() {
            return Step::NotALink;
        }
        match at {
            At::Server(server) if !same_server(&server, own) => Step::OtherServer(server),
            At::Server(_) | At::OfTheWindow => Step::Open(link),
        }
    }
}

/// The files of AzMeet in its data folder, for [`one_program`].
const FILES: &str = "meet";

/// This AzMeet has the data folder. Its window answers the ones that are started later.
#[derive(Debug)]
pub(crate) struct Keeper(one_program::Holder);

impl Keeper {
    /// The window does from now on what a later start is for.
    pub(crate) fn watch(self, info: &mut CallbackInfo, app: RefAny) {
        one_program::watch_wishes(self.0, info, app, on_wish);
    }
}

/// What becomes of a start for `wish` on the data folder `root`: this program works on it; or the AzMeet that is open has the wish, and this
/// one ends; or that one does not answer, and this one says so and ends, as two would write over each other's files.
pub(crate) fn begin(root: &Path, wish: &Wish) -> Start {
    one_program::begin_with(root, FILES, &wish.text())
}

/// Does what [`begin`] says. This program ends here when another AzMeet has the folder.
pub(crate) fn keep(root: &Path, wish: &Wish) -> Option<Keeper> {
    one_program::go_on_or_end("AzMeet", root, || begin(root, wish)).map(Keeper)
}

/// Whether both name the same server, or neither names one (`off`).
fn same_server(one: &str, other: &str) -> bool {
    match (rooms::normalize_server(one), rooms::normalize_server(other)) {
        (Some(one), Some(other)) => one.eq_ignore_ascii_case(&other),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// AzMeet was started again: this window does what that start was for.
pub(crate) fn on_wish(data: &mut RefAny, info: &mut CallbackInfo, text: &str) -> Update {
    let Some(wish) = Wish::of_text(text) else {
        eprintln!("[azmeet] another start wants something this version does not know");
        return Update::DoNothing;
    };
    let own = match data.downcast_ref::<MeetState>() {
        Some(s) => s.room.as_ref().map(|room| room.worker.clone()).unwrap_or_default(),
        None => return Update::DoNothing,
    };
    let notice = match wish.step(&own) {
        Step::Front => return Update::DoNothing,
        Step::Open(link) => return crate::share::open_asked(data, info, link),
        Step::NotALink => Text::key("azmeet-not-a-link"),
        Step::OtherServer(server) => say("azmeet-open-other-server", &[("server", Arg::from(server.as_str()))]),
    };
    match data.downcast_mut::<MeetState>() {
        Some(mut s) => s.notice = notice,
        None => return Update::DoNothing,
    }
    Update::RefreshDom
}

#[cfg(test)]
#[path = "wish_test.rs"]
mod wish_test;
