//! The editor's link: opening it in the browser, or saying in a window why that did not happen.
//!
//! The editor is the debug server's page. AzBuilder asks the engine for a server on a free port with a
//! key made for this run (`RemoteControlConfig`), and the engine makes a new link to it at each call
//! (`RemoteControlConfig::running_address`). A link works once, and for a minute: the opener's arguments
//! stand in the list of programs, and a terminal keeps what was printed. What can happen at the start, and
//! what the user is told:
//!
//! * the browser was asked for the link: nothing to say, the editor appears in it;
//! * the system has no browser to ask (a server without a desktop, a missing opener): a window with a
//!   button that copies a new link;
//! * the library this AzBuilder links has no debug server, or it did not start (the port a developer named
//!   is taken): a window says so. The downloaded AzBuilder is linked with one, so this is a build that was put
//!   together by hand.

use azul::dom::{CopyAnswer, CopyRefusal};

/// What the engine answers when it is asked for a link to the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// A new link: it works once, and for a minute.
    To(String),
    /// No debug server runs.
    NoServer,
}

/// What the start found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The browser was asked for the editor.
    Opened,
    /// The server runs and no browser could be asked: the user copies a link.
    NoBrowser,
    /// The library has no debug server, or it did not start.
    NoServer,
}

/// The link and the clipboard, as the button that copies it says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LinkCopy {
    /// Not copied, or the clipboard has not answered yet.
    #[default]
    NotYet,
    /// The clipboard has the link.
    Done,
    /// The clipboard did not take the link.
    Refused,
}

impl LinkCopy {
    /// What the answer of the clipboard makes of it.
    pub const fn of(answer: CopyAnswer) -> Self {
        match answer {
            CopyAnswer::Accepted => Self::Done,
            // The link is not copied as a secret (it works once, on this computer), so no mark can be missing.
            CopyAnswer::AcceptedUnmarked => Self::Done,
            CopyAnswer::Refused(CopyRefusal::Content | CopyRefusal::System) => Self::Refused,
            // The person can press the button again.
            CopyAnswer::NotKnown => Self::NotYet,
        }
    }

    /// The words of the button that copies the link: what it does, then what became of it.
    pub const fn label(self) -> &'static str {
        match self {
            Self::NotYet => "Copy link",
            Self::Done => "Link copied",
            Self::Refused => "Link not copied. Try again",
        }
    }
}

/// The words of a window that tells the user something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The window's first line.
    pub title: &'static str,
    /// What happened and what to do about it.
    pub text: &'static str,
    /// What the window offers besides closing it.
    pub offer: Offer,
}

/// The button of the window, besides the one that closes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// Copies a new link to the editor.
    CopyLink,
    /// There is no editor to open.
    Nothing,
}

/// The start: `link` is what the engine answered, `open` asks the system's browser to show an address
/// and says whether it could.
pub fn start(link: Link, open: &dyn Fn(&str) -> bool) -> Outcome {
    match link {
        Link::NoServer => Outcome::NoServer,
        Link::To(address) if open(&address) => Outcome::Opened,
        Link::To(_) => Outcome::NoBrowser,
    }
}

/// The line a terminal shows, when there is an editor.
pub fn line(link: &Link) -> Option<String> {
    match link {
        Link::To(address) => Some(format!("AzBuilder editor: {address}")),
        Link::NoServer => None,
    }
}

/// The words for an AzBuilder without an editor.
pub fn no_editor() -> Notice {
    Notice {
        title: "Editor not available",
        text: "The editor could not start, or this copy of AzBuilder was built without it. Download AzBuilder again from \
               the releases page on azul.rs. A terminal shows why it could not start.",
        offer: Offer::Nothing,
    }
}

impl Outcome {
    /// The window to show, when the user has to be told something.
    pub fn notice(self) -> Option<Notice> {
        match self {
            Outcome::Opened => None,
            Outcome::NoBrowser => Some(Notice {
                title: "Open editor in your browser",
                text: "AzBuilder could not open your browser. Copy the link into its address bar. A link works once, and for one minute.",
                offer: Offer::CopyLink,
            }),
            Outcome::NoServer => Some(no_editor()),
        }
    }
}

#[cfg(test)]
#[path = "editor_test.rs"]
mod tests;
