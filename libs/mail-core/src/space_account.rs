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
//! | through which server the mailbox sends | [`Mailbox::server_of`] |
//! | what the mail programs of everybody in the team know | [`Mailbox::team_note`], [`Mailbox::leaves_team_note`] |
//! | the next keys, after somebody was taken out | by itself as long as the mailbox is open; [`Mailbox::keys_say`] |
//! | the person takes the program out of the account, and its keys go | [`leave`] |
//! | a server says that the program was taken out | [`leaves_if_out`] |
//!
//! When a colleague lets the program in, and not the person herself, it counts a day later, so that she can say no. It keeps its keys then, and
//! goes on by itself at the next [`Mailbox::open`] ([`Came::Waits`]).

use std::{cell::Cell, fmt, path::PathBuf, sync::Arc};

use azcloud_kit::{
    devices::{
        self, connect, here, sign_out, AccountAddress, AccountFolder, AddressIs, AzlinText, Fault, Here, IfClosed, IfOut, Joining, MailAddress,
        MailDoor, MailSecurity, Shown, SignedOut, StillOnTheWay, ThisDevice, Way,
    },
    StateDir,
};
use azlin_client::{ClientSettings, Limits, Platform};
use azlin_regbase::ClientVersion;
use azul_storage::{encrypted::AutoEncrypted, keyring::KeyringStore, runtime::block_on, DriveError};

use crate::{
    account_keys::{Keeper, KeysSay},
    mail_drive::SettingsPut,
    mail_in::TakenIn,
    mail_in_space::SpaceMail,
    server_settings::{self, Endpoint, MailMode, Security, ServerSettings},
};

pub use azlin_regbase::LeaderTime;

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

    /// Where the program keeps its account: in the folder `state`, and its keys in the keychain `keys`.
    #[must_use]
    pub fn folder(self, state: &StateDir, keys: &Arc<dyn KeyringStore>) -> AccountFolder {
        AccountFolder::of(state).with_keys(Arc::clone(keys)).of_program(self.keys)
    }

    /// What the program starts its client with, in the folder `folder` and on the way that the line of the storage names.
    #[must_use]
    pub fn starts(self, folder: PathBuf, way: Way) -> ClientSettings {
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
    // Both are dropped before the device, which they ask.
    mail: SpaceMail,
    keys: Keeper,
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
    /// The folder cannot be read, the program still has to wait ([`Fault::Waits`]), the servers do not take it any more ([`Fault::SignedOut`]),
    /// or none of them answers.
    pub fn open(state: &StateDir, keys: &Arc<dyn KeyringStore>, program: Program) -> Result<Option<Mailbox>, NotOpened> {
        let folder = program.folder(state, keys);
        match here(&folder)? {
            Here::Nobody => return Ok(None),
            Here::LetIn(_) | Here::In(_) => {}
            // A mail program begins no account. The keys that lie there can be the only ones of a person, so they stay.
            Here::Opening(_) | Here::Coming(_) | Here::Back(_) => return Err(Fault::HasAccount.into()),
        }
        let device = Open(ThisDevice::open(&folder, &move |folder, way| program.starts(folder, way))?);
        let space = device.0.first_space()?;
        let mail = SpaceMail::open(&device.0, space, program.name).map_err(NotOpened::Drive)?;
        let keys = Keeper::of(&device.0, space, program.name);
        Ok(Some(Mailbox { mail, keys, device }))
    }

    #[must_use]
    pub const fn mail(&self) -> &SpaceMail {
        &self.mail
    }

    /// Whether the servers still take this program. It asks one of them only when it is time for the next credential.
    ///
    /// # Errors
    ///
    /// [`Fault::SignedOut`]: the program was taken out of the account. Or the credential has run out, and none of them gives a new one.
    pub fn ready(&self) -> Result<(), Fault> {
        self.device.0.ready()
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

    /// What the person has to hear about the keys of the account. As long as the mailbox is open, this program makes the ones that are due after
    /// somebody was taken out. `None`: nothing.
    #[must_use]
    pub fn keys_say(&self) -> Option<KeysSay> {
        self.keys.says()
    }

    /// Through which server the mailbox `address` sends, when an owner or an admin of the account has written it into the log of the team
    /// (`azdrive cloud mail-server --domain`). `None`: nobody has, or only for the addresses of other domains. It goes by what
    /// [`Mailbox::receive`] has read, and asks nobody.
    ///
    /// # Errors
    ///
    /// Why the entry cannot be used, in plain words.
    pub fn server_of(&self, address: &str) -> Result<Option<ServerSettings>, String> {
        settings_from(self.device.0.mail_address_as_read(), address)
    }

    /// What an owner or an admin of the account has left under `name` for the mail programs of everybody. It goes by what [`Mailbox::receive`] has
    /// read, and asks nobody.
    #[must_use]
    pub fn team_note(&self, name: &str) -> Option<Vec<u8>> {
        self.device.0.team_note(name)
    }

    /// Leaves `bytes` there, unless `keep` says of the other bytes that they stay. The servers of the storage can read them.
    ///
    /// # Errors
    ///
    /// The person is neither an owner nor an admin, or the storage did not take it.
    pub fn leaves_team_note(&self, name: &str, bytes: &[u8], keep: &dyn Fn(&[u8]) -> bool) -> Result<SettingsPut, Fault> {
        let is = Cell::new(SettingsPut::Written);
        self.device.0.leaves_team_note(name, |there| {
            is.set(becomes(there, bytes, keep));
            Ok(match is.get() {
                SettingsPut::Written => Some(bytes.to_vec()),
                SettingsPut::Same | SettingsPut::Kept => None,
            })
        })?;
        Ok(is.get())
    }
}

/// What becomes of the bytes that are to go to a place where others may lie.
fn becomes(there: Option<&[u8]>, bytes: &[u8], keep: &dyn Fn(&[u8]) -> bool) -> SettingsPut {
    match there {
        Some(there) if there == bytes => SettingsPut::Same,
        Some(there) if keep(there) => SettingsPut::Kept,
        Some(_) | None => SettingsPut::Written,
    }
}

/// The entry as the settings of one mailbox. It names no mailboxes, for the servers of the storage read it. So the person signs in with her
/// address.
fn settings_from(is: AddressIs, address: &str) -> Result<Option<ServerSettings>, String> {
    let server = match is {
        AddressIs::Nowhere => None,
        AddressIs::At(servers) => servers.into_iter().find(|server| server.has(address)),
        AddressIs::NotReadable(why) => return Err(why.to_string()),
    };
    let Some(MailAddress { domain, send, read }) = server else {
        return Ok(None);
    };
    let address = address.trim().to_string();
    Ok(Some(ServerSettings {
        mode: MailMode::Drive,
        domain,
        mail_host: send.host.clone(),
        mailboxes: vec![server_settings::Mailbox {
            login: address.clone(),
            name: String::new(),
            address,
        }],
        submission: endpoint(send),
        imap: Some(endpoint(read)),
        cut: false,
    }))
}

fn endpoint(door: MailDoor) -> Endpoint {
    let MailDoor { host, port, security } = door;
    Endpoint {
        host,
        port,
        security: match security {
            MailSecurity::Tls => Security::Tls,
            MailSecurity::Starttls => Security::Starttls,
        },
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

/// What came of the line of the other computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Came {
    In(Joined),
    /// The program was let in, and it counts from this time on, if nobody says no before. Its keys lie in its folder, and
    /// [`Mailbox::open`] goes on by itself. `None`: the servers do not say until when.
    Waits { until: Option<LeaderTime> },
}

/// A program that waits has done its part.
fn has_come(came: Result<ThisDevice, Fault>) -> Result<Came, Fault> {
    match came {
        Ok(device) => {
            let device = Open(device);
            Ok(Came::In(Joined {
                account: device.0.account().to_string(),
                device: device.0.id().to_string(),
            }))
        }
        Err(Fault::Waits { until }) => Ok(Came::Waits { until }),
        Err(why) => Err(why),
    }
}

/// A program on its way into an account: its code is on the screen, and the line of the other computer is not here yet.
///
/// ```no_run
/// # use std::sync::Arc;
/// # use azcloud_kit::StateDir;
/// # use azmail_core::space_account::{Came, Coming, NotIn, Program};
/// # use azul_storage::keyring::KeyringStore;
/// # fn ask_person(_: &azcloud_kit::devices::Shown) -> String { String::new() }
/// fn comes(state: &StateDir, keys: &Arc<dyn KeyringStore>) -> Result<(), NotIn> {
///     let program = Program { name: "AzMail", keys: "mail", version: "1.0.0" };
///     let coming = Coming::begin(state, keys, program)?;
///     let line = ask_person(coming.shown());
///     match coming.hears(&line)? {
///         Came::In(joined) => println!("in the account {}", joined.account),
///         Came::Waits { .. } => println!("let in, and it counts tomorrow"),
///     }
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
    /// [`Fault::HasAccount`]: the folder has an account already. [`Fault::PlainSecrets`]: this computer has no place for the keys. Or the
    /// folder cannot be read.
    pub fn begin(state: &StateDir, keys: &Arc<dyn KeyringStore>, program: Program) -> Result<Coming, Fault> {
        let folder = program.folder(state, keys);
        match here(&folder)? {
            Here::Nobody => {}
            Here::Opening(_) | Here::Coming(_) | Here::LetIn(_) | Here::Back(_) | Here::In(_) => return Err(Fault::HasAccount),
        }
        // Before the other computer lets the program in: with keys that cannot be kept, a device would be in the account that nobody can use.
        let protection = keys.protection();
        if !protection.keeps_key_material() {
            return Err(Fault::PlainSecrets(protection.refusal()));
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
    pub fn hears(&self, line: &str) -> Result<Came, NotIn> {
        let address = account_in(line)?;
        let program = self.program;
        let client = connect(&self.folder, &address.storage, &move |folder, way| program.starts(folder, way))?;
        let came = self.joining.hears(&self.folder, &address, Arc::clone(&client), program.version()).inspect_err(|_| {
            // drop: without a runtime there is no client that could be running
            drop(block_on(client.stop()));
        });
        Ok(has_come(came)?)
    }
}

/// Brings this program into an account. `let_in` shows the code and the six words, and gives the line of the other computer. It may wait for the
/// person. A program that was let in and had to wait is not asked again: the same call goes on with it. One that was taken out of its account
/// comes in anew.
///
/// # Errors
///
/// See [`Coming`].
pub fn join(
    state: &StateDir,
    keys: &Arc<dyn KeyringStore>,
    program: Program,
    let_in: impl FnOnce(&Shown) -> Result<String, String>,
) -> Result<Came, NotIn> {
    let folder = program.folder(state, keys);
    let opens = || ThisDevice::open(&folder, &move |folder, way| program.starts(folder, way));
    match here(&folder)? {
        Here::LetIn(_) => return Ok(has_come(opens())?),
        Here::In(_) => match opens() {
            Err(Fault::SignedOut(_)) => match leaves_if_out(state, keys, program)? {
                Stand::Out => {}
                Stand::StillIn => return Err(Fault::HasAccount.into()),
            },
            Err(why) => return Err(why.into()),
            Ok(device) => {
                device.stop();
                return Err(Fault::HasAccount.into());
            }
        },
        // `Coming::begin` says what is wrong with the last three.
        Here::Nobody | Here::Opening(_) | Here::Coming(_) | Here::Back(_) => {}
    }
    let coming = Coming::begin(state, keys, program)?;
    let line = let_in(coming.shown()).map_err(NotIn::NoLine)?;
    coming.hears(&line)
}

/// What is left on this computer of an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    /// The program has no key of it any more, and its folder is free for the next account.
    Nothing,
    /// The servers still take the program, and so many of its files have not reached them. Everything is as before.
    StillSends { uploads: usize },
    /// A server says that the account is closed, and it has no proof to show. Everything is as before, so that the person can be asked
    /// ([`IfClosed::Ask`]).
    AccountClosed,
}

/// Whether a program is in its account that heard [`Fault::SignedOut`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stand {
    /// It is out and has no key any more, and its folder is free for the next account.
    Out,
    /// The next server takes it. Everything is as before.
    StillIn,
}

/// Deletes the keys of the program when a signed entry of the account shows that it is out, and sends nothing. This is for [`Fault::SignedOut`],
/// which is only the word of a server.
///
/// Example: somebody has broken into one server, and it says "you are out" to everybody. AzMail does not find the entry about that and keeps its
/// keys. With [`leave`] it would now sign its own end, and the next server would take it.
///
/// The [`Mailbox`] of the program has to be dropped before.
///
/// # Errors
///
/// No server shows the signed entry, the person is only suspended, or none answers. Then the keys are still here.
pub fn leaves_if_out(state: &StateDir, keys: &Arc<dyn KeyringStore>, program: Program) -> Result<Stand, Fault> {
    match devices::leaves_if_out(&program.folder(state, keys), &move |folder, way| program.starts(folder, way)) {
        Ok(IfOut::Left(_by)) => Ok(Stand::Out),
        Ok(IfOut::StillIn) => Ok(Stand::StillIn),
        // Somebody said no while the program waited. That was signed, and the folder is free since then.
        Err(Fault::NoAccount) => Ok(Stand::Out),
        Err(why) => Err(why),
    }
}

/// Takes the program out of its account because the person wants it, and deletes its keys. They go only when the signed log of the account shows that
/// the program is out. The word of a server is not enough, for one that was broken into could say it about anybody.
///
/// The [`Mailbox`] of the program has to be dropped before.
///
/// # Errors
///
/// No server shows the signed entry, or none answers. Then the keys are still here, and the same can be done again.
pub fn leave(state: &StateDir, keys: &Arc<dyn KeyringStore>, program: Program, if_closed: IfClosed) -> Result<Left, Fault> {
    let starts = move |folder: PathBuf, way: Way| program.starts(folder, way);
    match sign_out(&program.folder(state, keys), &starts, StillOnTheWay::Wait, if_closed) {
        Ok(SignedOut::Done(_) | SignedOut::StillWaited | SignedOut::LeftClosed) => Ok(Left::Nothing),
        // Somebody said no while it waited. That was signed, and the folder is free since then.
        Err(Fault::NoAccount) => Ok(Left::Nothing),
        Ok(SignedOut::StillSends { uploads }) => Ok(Left::StillSends { uploads }),
        Ok(SignedOut::AccountClosed) => Ok(Left::AccountClosed),
        Err(why) => Err(why),
    }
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
