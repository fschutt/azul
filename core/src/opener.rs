//! Hands a link or a file to the program that the person uses for it: the browser, the mail program, a picture viewer.
//!
//! There are three doors, because the texts come from different hands.
//!
//! - [`open_link`] is for an address that stood in a text, which somebody else may have written. It opens web, mail and phone
//!   addresses, and `azlin:` links, which any web page can open too. `file://server/share/x.exe` in a shared note is refused:
//!   Windows would sign in to that server and start the program.
//! - [`open_file`] is for a file or folder on this computer.
//! - [`open_settings`] is for a settings page of the system. Its address is written in our source, so it is `&'static str`.
//!
//! This crate checks. The function that asks the system is in the dll (`desktop/extra/opener`), which installs it here at the start
//! of the app ([`install`]): Launch Services on a Mac, `ShellExecuteW` on Windows, `xdg-open` on Linux, the shell of a phone. The
//! target is one value for all of them and passes through no command line of a shell.

use alloc::string::{String, ToString};
use core::fmt;

/// What an address opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkKind {
    /// `https:` and `http:`: the browser.
    Web,
    /// `mailto:`: the mail program.
    Mail,
    /// `tel:`: the phone.
    Phone,
    /// `azlin:`: one of our own apps, such as `azlin://meet/...` for a call.
    OwnApp,
}

/// Why something did not open. [`fmt::Display`] is the sentence for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOpened {
    /// The address is of another kind than those of [`LinkKind`].
    OtherKind(String),
    /// The path is not absolute, or it names another computer or a device.
    NotOnThisComputer(String),
    /// There is no such file or folder.
    Missing(String),
    /// The system has no program for it, or the program did not start.
    NoProgram(String),
}

impl fmt::Display for NotOpened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OtherKind(what) => {
                write!(
                    f,
                    "\u{201c}{what}\u{201d} was not opened: only web, mail and phone links are."
                )
            }
            Self::NotOnThisComputer(what) => {
                write!(
                    f,
                    "\u{201c}{what}\u{201d} was not opened: it is not a file on this computer."
                )
            }
            Self::Missing(what) => write!(f, "\u{201c}{what}\u{201d} is not there any more."),
            Self::NoProgram(what) => write!(
                f,
                "This computer has no program that opens \u{201c}{what}\u{201d}."
            ),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for NotOpened {}

/// The kind of `address`, or `None` for one that [`open_link`] refuses. It is judged by the text that the system gets, so a parsed
/// address whose fields say something else cannot slip through.
///
/// A mail address with an `attach` field is refused. Some mail programs put that file into the mail: `mailto:a@b?attach=/etc/passwd`.
#[must_use]
pub fn link_kind(address: &str) -> Option<LinkKind> {
    if address.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let (scheme, rest) = address.split_once(':')?;
    if rest.is_empty() {
        return None;
    }
    let is = |name: &str| scheme.eq_ignore_ascii_case(name);
    if is("https") || is("http") {
        rest.starts_with("//").then_some(LinkKind::Web)
    } else if is("mailto") {
        let attaches = rest.split_once('?').is_some_and(|(_, fields)| {
            fields.split('&').any(|field| {
                field.to_ascii_lowercase().starts_with("attach")
                    || field.contains('%') && !plain_name(field)
            })
        });
        (!attaches).then_some(LinkKind::Mail)
    } else if is("tel") {
        Some(LinkKind::Phone)
    } else if is("azlin") {
        Some(LinkKind::OwnApp)
    } else {
        None
    }
}

/// Whether the name of a mail field is written without escapes: `%61ttach=` is `attach=`.
fn plain_name(field: &str) -> bool {
    !field.split('=').next().unwrap_or_default().contains('%')
}

/// Whether the text of `path` names a place on this computer, before the disk is asked. On Windows even the question whether
/// `\\server\share\x` exists signs in to that server.
///
/// Elsewhere that is an absolute path. On Windows it is a drive and a folder (`C:\a`, `C:/a`) without another colon, which would
/// name a hidden stream of the file.
#[must_use]
pub fn is_local_path(path: &str, windows: bool) -> bool {
    if path.contains('\0') {
        return false;
    }
    if !windows {
        return path.starts_with('/');
    }
    match path.as_bytes() {
        [letter, b':', b'\\' | b'/', ..] => {
            letter.is_ascii_alphabetic() && !path.get(2..).unwrap_or_default().contains(':')
        }
        _ => false,
    }
}

/// What the system is asked to open. It has passed the check of its door.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target<'a> {
    Address(&'a str),
    /// An absolute path on this computer.
    Path(&'a str),
}

/// Asks the system to open a target. It returns as soon as the system has it; `false` when no program takes it.
#[cfg(feature = "std")]
pub type SystemOpener = fn(Target<'_>) -> bool;

#[cfg(feature = "std")]
static SYSTEM: std::sync::OnceLock<SystemOpener> = std::sync::OnceLock::new();

/// Installs the opener of the system, once per process. The first call wins; `false` says that there was one before.
#[cfg(feature = "std")]
pub fn install(opener: SystemOpener) -> bool {
    SYSTEM.set(opener).is_ok()
}

/// Opens an address that stood in a text. The answer comes as soon as the system has it; the page itself may still fail.
///
/// # Errors
/// The address is not one of [`LinkKind`], or no program takes it.
#[cfg(feature = "std")]
pub fn open_link(address: &str) -> Result<LinkKind, NotOpened> {
    let kind = link_kind(address).ok_or_else(|| NotOpened::OtherKind(shown(address)))?;
    hand_over(Target::Address(address))?;
    Ok(kind)
}

/// Opens a file in its program, or a folder in the file manager.
///
/// # Errors
/// The path is not on this computer or not there, or no program takes it.
#[cfg(feature = "std")]
pub fn open_file(path: &str) -> Result<(), NotOpened> {
    if !is_local_path(path, cfg!(windows)) {
        return Err(NotOpened::NotOnThisComputer(shown(path)));
    }
    if !crate::run_mode::test_hooks().open_nothing && !std::path::Path::new(path).exists() {
        return Err(NotOpened::Missing(shown(path)));
    }
    hand_over(Target::Path(path))
}

/// Opens a settings page of the system, such as `ms-settings:privacy-webcam`.
///
/// # Errors
/// The system has no such page.
#[cfg(feature = "std")]
pub fn open_settings(page: &'static str) -> Result<(), NotOpened> {
    hand_over(Target::Address(page))
}

#[cfg(feature = "std")]
fn hand_over(target: Target<'_>) -> Result<(), NotOpened> {
    let Some(system) = SYSTEM.get() else {
        return start(crate::run_mode::test_hooks(), target, &mut |_| {
            eprintln!("[azul][opener] this program was built without the opener of the system");
            false
        });
    };
    start(crate::run_mode::test_hooks(), target, &mut |target| {
        system(target)
    })
}

/// Hands `target` to `system`. A run of tests opens none and counts as opened.
#[cfg(feature = "std")]
fn start(
    hooks: &crate::run_mode::TestHooks,
    target: Target<'_>,
    system: &mut dyn FnMut(Target<'_>) -> bool,
) -> Result<(), NotOpened> {
    if hooks.open_nothing || system(target) {
        return Ok(());
    }
    let (Target::Address(text) | Target::Path(text)) = target;
    Err(NotOpened::NoProgram(shown(text)))
}

/// An address or a path as a sentence can hold it.
fn shown(text: &str) -> String {
    const MOST: usize = 120;
    let mut short: String = text
        .chars()
        .filter(|c| !c.is_control())
        .take(MOST)
        .collect();
    if text.chars().nth(MOST).is_some() {
        short.push('\u{2026}');
    }
    short
}

#[cfg(test)]
#[path = "opener_test.rs"]
mod opener_test;
