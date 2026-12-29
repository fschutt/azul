//! The places for the alerts of one server, shared out by what an alert is about. No kind of alert can take the places of another one.
//!
//! Example: somebody breaks out of an app and starts 600 programs with 600 names on purpose, then signs in with a stolen key. The first alerts about the
//! programs fill [`Room::Child`], and the others are counted. The sign-in has a room of its own, so it is kept and rings.

use serde::{Deserialize, Serialize};

use crate::{
    alert::{Group, List, What},
    item::{Kind, Mark},
    numbers::MOST_ALERTS,
    share::Whose,
};

/// Who can cause an alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// Any program on the server, also one without rights, for example an app in its box.
    AnyProgram,
    /// Only somebody who can do more: who signs in, who has the account of the watch, or root. Also what comes from outside, for example a new advisory.
    Rights,
}

/// Makes the rooms out of one line for each: its name, its places and who can fill it.
macro_rules! rooms {
    ($($(#[$attribute:meta])* $room:ident $places:literal $by:ident,)*) => {
        /// What an alert is about, as far as its place goes.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum Room {
            $($(#[$attribute])* $room,)*
        }

        impl Room {
            /// How many alerts of this room are kept of one server.
            #[must_use]
            pub const fn places(self) -> usize {
                match self {
                    $(Room::$room => $places,)*
                }
            }

            #[must_use]
            pub const fn by(self) -> By {
                match self {
                    $(Room::$room => By::$by,)*
                }
            }
        }

        const OF_ANY_PROGRAM: usize = 0 $(+ match By::$by { By::AnyProgram => $places, By::Rights => 0 })*;
        const OF_RIGHTS: usize = 0 $(+ match By::$by { By::AnyProgram => 0, By::Rights => $places })*;
    };
}

rooms! {
    Child 36 AnyProgram,
    Refused 20 AnyProgram,
    Connected 29 AnyProgram,
    PortOfAccount 35 AnyProgram,
    SetuidOfAccount 25 AnyProgram,
    // a flood of the ones above brings these three. An alert about programs or connections that found no place is in the first one
    NotAllOfAccount 8 AnyProgram,
    LeftOut 2 AnyProgram,
    AlertsMissing 6 AnyProgram,

    SignIn 35 Rights,
    Program 16 Rights,
    Service 25 Rights,
    Timer 10 Rights,
    PortOfRoot 10 Rights,
    User 10 Rights,
    Group 5 Rights,
    Key 20 Rights,
    Sshd 5 Rights,
    Sudo 5 Rights,
    Cron 10 Rights,
    Login 10 Rights,
    SetuidOfRoot 5 Rights,
    OtherItem 5 Rights,
    Touched 8 Rights,
    BeganAgain 8 Rights,
    Ends 4 Rights,
    // also the one about sign-ins that found no place
    NotAllOfRoot 4 Rights,
    // the most that the first two rounds of the lookout find
    Hole 85 Rights,
    NotLooked 4 Rights,
    Weak 4 Rights,
    Left 4 Rights,
    LeftNoMore 2 Rights,
    LeftNotRead 2 Rights,
    Silent 20 Rights,
    HeardAgain 10 Rights,
    HearsNobody 2 Rights,
    OtherBaseline 6 Rights,
    UnknownStart 3 Rights,
    // also a room of a newer version
    #[serde(other)]
    NotKnown 2 Rights,
}

const _: () = assert!(OF_ANY_PROGRAM + OF_RIGHTS == MOST_ALERTS, "the rooms together have the places of one server");
const _: () = assert!(OF_ANY_PROGRAM * 2 <= MOST_ALERTS, "a program without rights fills at most half of the places");

impl Room {
    #[must_use]
    pub fn of(what: &What) -> Room {
        match what {
            What::Added { item, is, .. } => Room::of_item(item.kind, is_of_root(is)),
            What::Changed { item, was, is, .. } => Room::of_item(item.kind, is_of_root(was) || is_of_root(is)),
            What::Removed { item, was, .. } => Room::of_item(item.kind, is_of_root(was)),
            What::Back { item } => Room::of_item(item.kind, false),
            What::PortsOfJob { .. } => Room::PortOfAccount,
            What::Child { .. } => Room::Child,
            What::Refused { .. } => Room::Refused,
            What::Touched { .. } => Room::Touched,
            What::Connected { .. } => Room::Connected,
            What::Hole { .. } => Room::Hole,
            What::NotLooked { .. } => Room::NotLooked,
            What::Weak { .. } => Room::Weak,
            What::Left { .. } => Room::Left,
            What::LeftNoMore { .. } => Room::LeftNoMore,
            What::LeftNotRead { .. } => Room::LeftNotRead,
            What::SignIn { .. } | What::SignInNotRead { .. } => Room::SignIn,
            What::BeganAgain { .. } => Room::BeganAgain,
            What::Ends => Room::Ends,
            What::NotAll { left } => match (&left.list, left.whose) {
                (List::Names { of: Group::SignIn { .. } | Group::Touched, .. }, _) | (_, Whose::Root) => Room::NotAllOfRoot,
                (_, Whose::Account { .. } | Whose::HighNumbers | Whose::NotKnown) => Room::NotAllOfAccount,
            },
            What::LeftOut { .. } => Room::LeftOut,
            What::Silent { .. } => Room::Silent,
            What::HeardAgain { .. } => Room::HeardAgain,
            What::HearsNobody { .. } => Room::HearsNobody,
            What::OtherBaseline { .. } => Room::OtherBaseline,
            What::AlertsMissing { .. } => Room::AlertsMissing,
            What::UnknownStart { .. } => Room::UnknownStart,
            What::NotKnown => Room::NotKnown,
        }
    }

    /// Every account can open a port, and can let others run a program of its own with its rights. Both have a second room for the ones of root.
    const fn of_item(kind: Kind, is_of_root: bool) -> Room {
        match kind {
            Kind::Program => Room::Program,
            Kind::Service => Room::Service,
            Kind::Timer => Room::Timer,
            Kind::Port if is_of_root => Room::PortOfRoot,
            Kind::Port => Room::PortOfAccount,
            Kind::User => Room::User,
            Kind::Group => Room::Group,
            Kind::Key => Room::Key,
            Kind::Sshd => Room::Sshd,
            Kind::Sudo => Room::Sudo,
            Kind::Cron => Room::Cron,
            Kind::Login => Room::Login,
            Kind::Setuid if is_of_root => Room::SetuidOfRoot,
            Kind::Setuid => Room::SetuidOfAccount,
            Kind::NotKnown => Room::OtherItem,
        }
    }
}

const fn is_of_root(mark: &Mark) -> bool {
    match mark {
        Mark::Open { by } => *by == 0,
        Mark::File { owner, .. } | Mark::Closed { owner, .. } => *owner == 0,
        Mark::Link { .. } | Mark::Account { .. } | Mark::Members { .. } | Mark::Line { .. } | Mark::NotKnown => false,
    }
}

#[cfg(test)]
#[path = "room_test.rs"]
mod tests;
