//! The editor's address: opening it in the browser, or saying in a window why that did not happen.
//!
//! The editor is the debug server's page. AzBuilder asks the engine for a server on a free port with a
//! key made for this run (`RemoteControlConfig`), and the engine says where it listens
//! (`RemoteControlConfig::running_address`). What can happen at the start, and what the user is told:
//!
//! * the browser was asked for the address: nothing to say, the editor appears in it;
//! * the system has no browser to ask (a server without a desktop, a missing opener): a window shows
//!   the address with a button that copies it;
//! * the library this AzBuilder links has no debug server, or it did not start (the port a developer named
//!   is taken): a window says so. The downloaded AzBuilder is linked with one, so this is a build that was put
//!   together by hand.

/// What the start found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The browser was asked for the editor at this address.
    Opened(String),
    /// The server runs and no browser could be asked: the address is for the user to copy.
    NoBrowser(String),
    /// The library has no debug server, or it did not start.
    NoServer,
}

/// The words of the button that copies the link: what it does, then that it did.
pub const fn copy_label(copied: bool) -> &'static str {
    if copied {
        "Link copied"
    } else {
        "Copy link"
    }
}

/// The words of a window that tells the user something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// The window's first line.
    pub title: &'static str,
    /// What happened and what to do about it.
    pub text: &'static str,
    /// The address to copy; `None` when there is none to give.
    pub address: Option<String>,
}

/// The start: `address` is what the engine says its debug server answers at (`None`: no server),
/// `open` asks the system's browser to show an address and says whether it could.
pub fn start(address: Option<String>, open: &dyn Fn(&str) -> bool) -> Outcome {
    match address {
        None => Outcome::NoServer,
        Some(address) if open(&address) => Outcome::Opened(address),
        Some(address) => Outcome::NoBrowser(address),
    }
}

impl Outcome {
    /// The window to show, when the user has to be told something.
    pub fn notice(&self) -> Option<Notice> {
        match self {
            Outcome::Opened(_) => None,
            Outcome::NoBrowser(address) => Some(Notice {
                title: "Open the editor in your browser",
                text: "AzBuilder could not open your browser. Copy this link and paste it into the address bar of one. \
                       The link works for as long as AzBuilder runs.",
                address: Some(address.clone()),
            }),
            Outcome::NoServer => Some(Notice {
                title: "This AzBuilder has no editor",
                text: "The editor is a page that AzBuilder serves to your browser, and the server for it is not running: \
                       this copy of AzBuilder was built without it, or it could not start. Download AzBuilder again from \
                       the releases page on azul.rs. A terminal shows the reason when it could not start.",
                address: None,
            }),
        }
    }

    /// The line a terminal shows, when there is an address to show.
    pub fn line(&self) -> Option<String> {
        match self {
            Outcome::Opened(address) | Outcome::NoBrowser(address) => Some(format!("AzBuilder editor: {address}")),
            Outcome::NoServer => None,
        }
    }
}

#[cfg(test)]
#[path = "editor_test.rs"]
mod tests;
