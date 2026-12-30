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
//! | the program comes into the account | [`join`], or [`Coming`] in a window that shows the code and gets the line later |
//! | the mailbox at each start | [`Mailbox::open`] |

use std::{fmt, path::PathBuf, sync::Arc};

use azcloud_kit::devices::{connect, here, AccountAddress, AccountFolder, AzlinText, Fault, Here, Joining, Shown, ThisDevice, Way};
use azlin_client::{ClientSettings, Limits, Platform};
use azlin_regbase::ClientVersion;
use azul_storage::{encrypted::AutoEncrypted, runtime::block_on, DriveError};

use crate::{mail_in::TakenIn, mail_in_space::SpaceMail};

/// What a mail program says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Program {
    /// It stands in the names of conflict copies, for example `letter (conflict, Azlin Bridge).txt`.
    pub name: &'static str,
    /// The word in the names of its keys in the keychain, for example `bridge`. AzDrive, AzMail and the Bridge share one keychain, and each of
    /// them has keys of its own.
    pub keys: &'static str,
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
    pub fn open(folder: AccountFolder, program: Program) -> Result<Option<Mailbox>, NotOpened> {
        let folder = folder.of_program(program.keys);
        match here(&folder)? {
            Here::Nobody => return Ok(None),
            // A mail program begins no account. When one was begun here all the same, the device says so.
            Here::Opening(_) | Here::Coming(_) | Here::Back(_) | Here::In(_) => {}
        }
        let device = Open(ThisDevice::open(&folder, &move |folder, way| program.starts(folder, way))?);
        let space = device.0.first_space()?;
        let mail = SpaceMail::open(&device.0, space, program.name).map_err(NotOpened::Drive)?;
        Ok(Some(Mailbox { mail, device }))
    }

    #[must_use]
    pub const fn mail(&self) -> &SpaceMail {
        &self.mail
    }

    /// Takes in the new mails ([`SpaceMail::receive`]). A program that runs all day calls this before each round of its work: it also asks for
    /// the next credential of this device in time.
    ///
    /// # Errors
    ///
    /// The servers do not take this program any more, or the storage did not answer.
    pub fn receive(&self) -> Result<TakenIn, DriveError> {
        self.device.0.ready()?;
        self.mail.receive()
    }

    /// The folders with the mails, for one round of work.
    ///
    /// # Errors
    ///
    /// The servers do not take this program any more, or none of them gives the next credential.
    pub fn files(&self) -> Result<&Arc<AutoEncrypted>, DriveError> {
        self.device.0.ready()?;
        Ok(self.mail.files())
    }
}

/// Why the mailbox did not open.
#[derive(Debug)]
pub enum NotOpened {
    /// The account. With [`Fault::SignedOut`] this program was taken out of it, and it has to come in anew.
    Fault(Fault),
    /// The lists or the keys of the space.
    Drive(DriveError),
}

impl fmt::Display for NotOpened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotOpened::Fault(why) => write!(f, "{why}"),
            NotOpened::Drive(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for NotOpened {}

impl From<Fault> for NotOpened {
    fn from(why: Fault) -> NotOpened {
        NotOpened::Fault(why)
    }
}

impl From<NotOpened> for DriveError {
    fn from(why: NotOpened) -> DriveError {
        match why {
            NotOpened::Fault(why) => why.into(),
            NotOpened::Drive(why) => why,
        }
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

/// A program on its way into an account: its code is on the screen, and the line of the other computer is not here yet.
///
/// ```no_run
/// # use azcloud_kit::devices::AccountFolder;
/// # use azmail_core::space_account::{Coming, NotIn, Program};
/// # fn ask_person(_: &azcloud_kit::devices::Shown) -> String { String::new() }
/// fn comes(folder: AccountFolder) -> Result<(), NotIn> {
///     let program = Program { name: "AzMail", keys: "mail", version: "1.0.0" };
///     let coming = Coming::begin(folder, program)?;
///     let line = ask_person(coming.shown());
///     println!("in the account {}", coming.hears(&line)?.account);
///     Ok(())
/// }
/// ```
#[derive(Debug)]
pub struct Coming {
    folder: AccountFolder,
    program: Program,
    joining: Joining,
    shown: Shown,
}

impl Coming {
    /// Draws the keys of this program. They are on no disk before the servers know them.
    ///
    /// # Errors
    ///
    /// [`Fault::HasAccount`]: the folder has an account already. Or the folder cannot be read.
    pub fn begin(folder: AccountFolder, program: Program) -> Result<Coming, Fault> {
        let folder = folder.of_program(program.keys);
        match here(&folder)? {
            Here::Nobody => {}
            Here::Opening(_) | Here::Coming(_) | Here::Back(_) | Here::In(_) => return Err(Fault::HasAccount),
        }
        let joining = Joining::begin()?;
        let shown = joining.shown()?;
        Ok(Coming {
            folder,
            program,
            joining,
            shown,
        })
    }

    /// What the screen shows. All of it is public. It counts for a quarter of an hour.
    #[must_use]
    pub const fn shown(&self) -> &Shown {
        &self.shown
    }

    /// Goes on with the line that the other computer shows after a person has compared the words. When the network fails in the middle, the same
    /// call can be made again.
    ///
    /// # Errors
    ///
    /// [`NotIn`]. The folder has no account then.
    pub fn hears(&self, line: &str) -> Result<Joined, NotIn> {
        let address = account_in(line)?;
        let program = self.program;
        let client = connect(&self.folder, &address.storage, &move |folder, way| program.starts(folder, way))?;
        let device = self.joining.hears(&self.folder, &address, Arc::clone(&client), program.version()).map_err(|why| {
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
}

/// Brings this program into an account. `let_in` shows the code and the six words, and gives the line of the other computer. It may wait for the
/// person.
///
/// # Errors
///
/// See [`Coming`].
pub fn join(folder: AccountFolder, program: Program, let_in: impl FnOnce(&Shown) -> Result<String, String>) -> Result<Joined, NotIn> {
    let coming = Coming::begin(folder, program)?;
    let line = let_in(coming.shown()).map_err(NotIn::NoLine)?;
    coming.hears(&line)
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
