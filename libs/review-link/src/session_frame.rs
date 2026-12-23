//! What two AzReviews say to each other in a session. Both sides are equal: every frame goes in both directions, and what a frame is
//! worth is decided by the side that gets it (`session.rs`). Nothing but the greeting and the joining travels before both people have
//! said yes.

use crate::access::ScreenId;
use crate::frame::Role;

/// The first frame of a connection, in both directions. It says no more than the announcement on the local network does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Greeting {
    /// The newest protocol the sender speaks, and the oldest it still understands.
    pub protocol: u16,
    pub min_protocol: u16,
    pub app_version: String,
    /// The name of the computer.
    pub computer: String,
    /// The name of the person (empty: not said).
    pub user: String,
    /// The project hash (`advert::project_hash`).
    pub project: String,
    /// A number of this run of the program, another one after the computer has left: a yes to a person is good for one of them (0: none).
    pub run: u64,
}

/// Why a joining came to nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The person said no.
    Declined,
    /// Nobody answered in time.
    NoAnswer,
    /// Somebody else is being asked about, or the session is full.
    Busy,
    /// The two computers review different projects.
    OtherProject,
    /// The versions do not understand each other.
    Version,
    /// The number that was promised is not the one that came: somebody is between the two computers.
    Tampered,
}

/// Who drives a screen, as the one who is told sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// The person at the screen.
    Nobody,
    /// The computer this is told to.
    You,
    /// Another computer of the session.
    Another,
}

/// One screen of a computer and what it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenCard {
    pub id: ScreenId,
    pub role: Role,
    /// The file on it, relative to the project (empty: none), its page from 0 and how many it has.
    pub file: String,
    pub page: u32,
    pub pages: u32,
    pub hold: Hold,
    /// Whose move the page is ([`mark_of`]): the computer's own, or the one it follows or is driven by. Nobody goes after his own move, or those
    /// who follow each other would go round.
    pub origin: u64,
}

/// The mark of the computer `id` in a place: enough of its hash to know it again.
#[must_use]
pub fn mark_of(id: &str) -> u64 {
    u64::from_str_radix(&crate::advert::project_hash(id), 16).unwrap_or(0)
}

/// One message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Talk {
    Greeting(Greeting),
    // ---- joining (`session_join.rs`)
    /// "May I join?", with the promise of a number that is shown later.
    Ask { promise: [u8; 32] },
    /// The number of the one that was asked.
    Number { number: [u8; 32] },
    /// The number that was promised.
    Reveal { number: [u8; 32] },
    /// The person at this side said yes. `own`: this side counts the other among its own computers.
    Yes { own: bool },
    No(Refused),
    // ---- in the session
    /// The screens of this computer, all of them, whenever something of them changed.
    Screens(Vec<ScreenCard>),
    /// "May I drive this screen?"
    Claim { screen: ScreenId },
    /// The answer to a claim.
    Claimed { screen: ScreenId, granted: bool },
    /// The one that drove a screen lets go of it.
    Release { screen: ScreenId },
    /// The person at the screen took it back.
    TakenBack { screen: ScreenId },
    /// Show this page on a screen that is claimed.
    Show { screen: ScreenId, file: String, page: u32 },
    /// "I have a board for you": its number among this side's gifts, its name, its size and hash (`session_gift.rs`).
    Offer { gift: u32, name: String, size: u32, hash: [u8; 32] },
    /// "Yes, and I have it up to here": the next stretch from `from` on.
    Want { gift: u32, from: u32 },
    /// A part of it.
    Part { gift: u32, from: u32, bytes: Vec<u8> },
    /// It is here, whole.
    Got { gift: u32 },
    /// No, or no more: said by either side.
    NoGift { gift: u32 },
    Ping,
    Pong,
    /// This side leaves the session.
    Leave,
}

impl Talk {
    /// What the frame is called in a log.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Talk::Greeting(_) => "greeting",
            Talk::Ask { .. } => "ask",
            Talk::Number { .. } => "number",
            Talk::Reveal { .. } => "reveal",
            Talk::Yes { .. } => "yes",
            Talk::No(_) => "no",
            Talk::Screens(_) => "screens",
            Talk::Claim { .. } => "claim",
            Talk::Claimed { .. } => "claimed",
            Talk::Release { .. } => "release",
            Talk::TakenBack { .. } => "taken back",
            Talk::Show { .. } => "show",
            Talk::Offer { .. } => "offer",
            Talk::Want { .. } => "want",
            Talk::Part { .. } => "part",
            Talk::Got { .. } => "got",
            Talk::NoGift { .. } => "no gift",
            Talk::Ping => "ping",
            Talk::Pong => "pong",
            Talk::Leave => "leave",
        }
    }

    /// Whether the frame may come from a computer that has not joined.
    #[must_use]
    pub fn is_before_joining(&self) -> bool {
        matches!(
            self,
            Talk::Greeting(_) | Talk::Ask { .. } | Talk::Number { .. } | Talk::Reveal { .. } | Talk::Yes { .. } | Talk::No(_) | Talk::Ping | Talk::Pong | Talk::Leave
        )
    }
}
