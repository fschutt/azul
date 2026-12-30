//! A mail program as a device of an account on Azlin servers: how it comes into the account, and its mailbox once it is in.
//!
//! AzMail and the Bridge have a folder of their own each, so each of them is a device of its own. (While one program has a folder open no other
//! one can open it, and a person who loses a computer can take out one program after the other.) A person lets it in from a computer that is
//! in the account already, in the same way as a new laptop:
//!
//! ```text
//! bridge$ azul-bridge join --out ./shown.json            (a code and six words)
//! laptop$ azdrive cloud invite --code-file ./code.txt --words "tamo ruda ..." --out ./line.txt
//! bridge$ (gets the line on its standard input, and is in)
//! ```
//!
//! | step | function |
//! |---|---|
//! | the program comes into the account | [`join`] |
//! | the mailbox at each start | [`Mailbox::open`] |

use std::{fmt, path::PathBuf, sync::Arc};

use azcloud_kit::devices::{connect, here, AccountAddress, AccountFolder, AzlinText, Fault, Here, Joining, Shown, ThisDevice, Way};
use azlin_client::{ClientSettings, Limits, Platform};
use azlin_regbase::ClientVersion;
use azul_storage::{runtime::block_on, DriveError};

use crate::mail_in_space::SpaceMail;

/// What a mail program says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Program {
    /// It stands in the names of conflict copies, for example `letter (conflict, Azlin Bridge).txt`.
    pub name: &'static str,
    /// `env!("CARGO_PKG_VERSION")` of the program. A storage can refuse one that is too old.
    pub version: &'static str,
}

impl Program {
    /// The version as the servers hear it. A text that is no version counts as the oldest one, so a storage that asks for a newer one refuses it
    /// and the person is told to update.
    #[must_use]
    pub fn version(self) -> ClientVersion {
        ClientVersion::parse(self.version).unwrap_or(ClientVersion::new(0, 0, 0))
    }

    fn starts(self, folder: PathBuf, way: Way) -> ClientSettings {
        ClientSettings {
            folder,
            anchors: way.anchors,
            nodes: way.nodes,
            version: self.version(),
            platform: platform(),
            uploads: None,
            limits: Limits::STANDARD,
            provider: Arc::new(azlin_tls::quic::quic_provider()),
        }
    }
}

const fn platform() -> Platform {
    if cfg!(windows) {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::Mac
    } else if cfg!(target_os = "ios") {
        Platform::Ios
    } else if cfg!(target_os = "android") {
        Platform::Android
    } else {
        Platform::Linux
    }
}

/// The mailbox of a person, opened by a program that is a device of the account. When it is dropped the program says goodbye to the servers, and
/// the folder is free for the next start.
pub struct Mailbox {
    // Dropped before the device, which it asks.
    mail: SpaceMail,
    device: Open,
}

struct Open(ThisDevice);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl Mailbox {
    /// Opens the mailbox of the account that this program is in. `None`: it is in none.
    ///
    /// The mails are in the first space of the account, where `azdrive cloud mail-server` lets the mail server in.
    ///
    /// # Errors
    ///
    /// The folder cannot be read, the servers do not take this program any more, or none of them answers.
    pub fn open(folder: &AccountFolder, program: Program) -> Result<Option<Mailbox>, DriveError> {
        match here(folder)? {
            Here::Nobody => return Ok(None),
            // A mail program begins no account. When one was begun here all the same, the device says so.
            Here::Opening(_) | Here::Coming(_) | Here::Back(_) | Here::In(_) => {}
        }
        let device = Open(ThisDevice::open(folder, &move |folder, way| program.starts(folder, way))?);
        let space = device.0.first_space()?;
        let mail = SpaceMail::open(&device.0, space, program.name)?;
        Ok(Some(Mailbox { mail, device }))
    }

    #[must_use]
    pub const fn mail(&self) -> &SpaceMail {
        &self.mail
    }

    /// This program in its account, for the time of the servers and for what only a device can ask.
    #[must_use]
    pub const fn device(&self) -> &ThisDevice {
        &self.device.0
    }
}

/// Why a program did not come into an account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotIn {
    /// There is no line: what the screen or the command line says about it.
    NoLine(String),
    /// The line cannot be read.
    BadLine(String),
    /// The line invites a person. A program of somebody who is in the account needs the one for a device.
    ForAPerson,
    /// The line names no account.
    NoAccountInIt,
    Fault(Fault),
}

impl fmt::Display for NotIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotIn::NoLine(why) => f.write_str(why),
            NotIn::BadLine(why) => write!(f, "the line of the other computer: {why}"),
            NotIn::ForAPerson => f.write_str("this line invites a person, and not one more device of somebody who is in the account"),
            NotIn::NoAccountInIt => f.write_str("this line names no account: take the one that `azdrive cloud invite` gives"),
            NotIn::Fault(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for NotIn {}

impl From<Fault> for NotIn {
    fn from(why: Fault) -> NotIn {
        NotIn::Fault(why)
    }
}

/// Who came into which account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    pub account: String,
    pub device: String,
}

/// Brings this program into an account.
///
/// `let_in` shows the code and the six words, and gives the line that the other computer shows after a person has compared the words. It may
/// wait for that person: the code counts for a quarter of an hour.
///
/// # Errors
///
/// [`NotIn`]. The folder has no account then, and the next try begins with a new code.
pub fn join(folder: &AccountFolder, program: Program, let_in: impl FnOnce(&Shown) -> Result<String, String>) -> Result<Joined, NotIn> {
    match here(folder)? {
        Here::Nobody => {}
        Here::Opening(_) | Here::Coming(_) | Here::Back(_) | Here::In(_) => return Err(Fault::HasAccount.into()),
    }
    let joining = Joining::begin()?;
    let line = let_in(&joining.shown()?).map_err(NotIn::NoLine)?;
    let address = account_in(&line)?;
    let client = connect(folder, &address.storage, &move |folder, way| program.starts(folder, way))?;
    let device = joining.hears(folder, &address, Arc::clone(&client), program.version()).map_err(|why| {
        // drop: without a runtime there is no client that could be running
        drop(block_on(client.stop()));
        why
    })?;
    let device = Open(device);
    Ok(Joined {
        account: device.0.account().to_string(),
        device: device.0.id().to_string(),
    })
}

fn account_in(line: &str) -> Result<AccountAddress, NotIn> {
    match AzlinText::read(line).map_err(|why| NotIn::BadLine(why.to_string()))? {
        AzlinText::Account(address) => Ok(address),
        AzlinText::Person(_) => Err(NotIn::ForAPerson),
        AzlinText::Storage(_) | AzlinText::Invited(_) | AzlinText::App(_) => Err(NotIn::NoAccountInIt),
    }
}

#[cfg(test)]
#[path = "space_account_test.rs"]
mod space_account_test;
