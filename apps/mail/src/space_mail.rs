//! The mailboxes of accounts on Azlin servers.
//!
//! This device is one of the devices of such an account. What it knows about the account is in `<AzMail folder>/<account id>/device/`, and that
//! folder can be open only once. So there is one place for the open mailboxes ([`Mailboxes`]), and every thread of AzMail takes them from there.
//!
//! The way in: the wizard or Account Settings shows a code and six words ([`begin`]), another computer of the account answers with a line, and
//! this one goes on with it ([`hears`]).

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azcloud_kit::{
    devices::{here, AccountFolder, Fault, Here},
    StateDir,
};
use azmail_core::{
    mail_in::{Stays, TakenIn},
    space_account::{Mailbox, NotIn, NotOpened, Program},
};
use azul_storage::{keyring::KeyringStore, restore::RestoreNotice, Drive, DriveError};

use crate::{
    account,
    azlin_sync::{self, drive_error, AzlinOptions},
    store::{DriveFolder, MailStore},
    sync::{Progress, SyncError, SyncReport, Waits},
};

pub(crate) use azmail_core::space_account::Coming;

/// What AzMail says about itself to a storage.
const PROGRAM: Program = Program {
    name: "AzMail",
    keys: "mail",
    version: env!("CARGO_PKG_VERSION"),
};

/// The folder of this device in the folder of the mail account.
const DEVICE_DIR: &str = "device";

/// Where a mail account has its device.
#[derive(Clone)]
pub(crate) struct Place {
    account_id: String,
    folder: PathBuf,
    keyring: Arc<dyn KeyringStore>,
}

impl Place {
    pub(crate) fn of(root: &DriveFolder, account_id: &str, keyring: Arc<dyn KeyringStore>) -> Place {
        Place {
            account_id: account_id.to_string(),
            folder: account::account_dir(root, account_id).path().join(DEVICE_DIR),
            keyring,
        }
    }

    fn folder(&self) -> Result<AccountFolder, NotOpened> {
        let state = StateDir::open(&self.folder).map_err(Fault::from)?;
        Ok(AccountFolder::of(&state).with_keys(Arc::clone(&self.keyring)))
    }

    /// The device was taken out of its account, so everything in its folder is a copy or a note about what it has seen.
    fn forget(&self) -> Result<(), NotOpened> {
        std::fs::remove_dir_all(&self.folder).map_err(|why| Fault::Computer(format!("{}: {why}", self.folder.display())))?;
        Ok(())
    }
}

/// One place for the mailbox of one account. Whoever opens it holds the lock, and the others wait for him.
type Seat = Arc<Mutex<Option<Arc<Mailbox>>>>;

/// The open mailboxes, by the id of the mail account. A clone is the same.
#[derive(Clone, Default)]
pub(crate) struct Mailboxes(Arc<Mutex<BTreeMap<String, Seat>>>);

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each of these is written in one step, so it is whole after a panic too.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Mailboxes {
    fn seat(&self, account_id: &str) -> Seat {
        Arc::clone(locked(&self.0).entry(account_id.to_string()).or_default())
    }

    /// The mailbox, opened when it is not open. Not for the thread of the window: the servers are asked.
    fn of(&self, place: &Place) -> Result<Arc<Mailbox>, NotOpened> {
        let seat = self.seat(&place.account_id);
        let mut held = locked(&seat);
        if let Some(open) = held.as_ref() {
            return Ok(Arc::clone(open));
        }
        let open = Mailbox::open(place.folder()?, PROGRAM)?.ok_or(Fault::NoAccount)?;
        let open = Arc::new(open);
        *held = Some(Arc::clone(&open));
        Ok(open)
    }

    /// Lets the mailbox go. The servers hear a goodbye when the last thread that uses it is done.
    fn close(&self, account_id: &str) {
        let seat = self.seat(account_id);
        *locked(&seat) = None;
    }

    /// The folders with the mails, for an action of the person.
    pub(crate) fn files(&self, place: &Place) -> Result<Arc<dyn Drive>, DriveError> {
        let mailbox = self.of(place)?;
        let files = Arc::clone(mailbox.files()?);
        Ok(files)
    }
}

/// Send / Receive: the new mails go into the folders of the drive, and then the folders of this computer are brought to the same state.
pub(crate) fn sync(
    mailboxes: &Mailboxes,
    place: &Place,
    store: &MailStore,
    now: i64,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<SyncReport, SyncError> {
    let mailbox = mailboxes.of(place).map_err(|why| drive_error(why.into()))?;
    let taken = mailbox.receive().map_err(drive_error)?;
    let files = mailbox.files().map_err(drive_error)?;
    let restored = || mailbox.mail().drive().restore_notice();
    sync_over(&taken, files.as_ref(), store, now, &restored, progress)
}

/// The part of [`sync`] that decides, over any drive. `restored` says whether the storage was set back to an older state.
fn sync_over(
    taken: &TakenIn,
    drive: &dyn Drive,
    store: &MailStore,
    now: i64,
    restored: &dyn Fn() -> Option<RestoreNotice>,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<SyncReport, SyncError> {
    let options = AzlinOptions {
        now,
        restore: restored(),
        ..AzlinOptions::default()
    };
    let ask = || -> Result<Option<RestoreNotice>, SyncError> { Ok(restored()) };
    let mut report = azlin_sync::sync_with(drive, store, options, &ask, progress)?;
    report.waiting = waiting(taken.stay.iter().map(|stay| stay.why));
    Ok(report)
}

/// How many mails stay in the storage, and why.
fn waiting(stay: impl Iterator<Item = Stays>) -> BTreeMap<Waits, u64> {
    let mut waiting = BTreeMap::new();
    for why in stay.filter_map(said_as) {
        *waiting.entry(why).or_default() += 1;
    }
    waiting
}

/// How the person hears of it. `None`: she does not have to.
const fn said_as(why: Stays) -> Option<Waits> {
    match why {
        // The mail server is still sending it, or the mail is in its folder.
        Stays::NotComplete { .. } | Stays::NoFirst | Stays::Kept => None,
        Stays::FalseKey => Some(Waits::FalseKey),
        Stays::ByHand(_) | Stays::NoSender => Some(Waits::Manager),
        Stays::NotOpened => Some(Waits::NoKey),
        Stays::Newer => Some(Waits::Update),
        Stays::DoesNotFit | Stays::NoMail | Stays::TooLong | Stays::Changed | Stays::NotGiven => Some(Waits::Damaged),
    }
}

/// What came of the wish to come into an account.
#[derive(Clone)]
pub(crate) enum Begun {
    /// This device is in it already.
    In,
    /// The code and the words are ready.
    Shown(Arc<Coming>),
}

/// Whether the servers do not take this device any more. Then it may come in anew.
const fn is_out(why: &NotOpened) -> bool {
    matches!(why, NotOpened::Fault(Fault::SignedOut(_)))
}

/// Draws a code for this device. When it is in an account already and the servers still take it, there is nothing to do.
///
/// # Errors
///
/// Why there is no code: the folder cannot be read, or nobody can say whether the device that is here still counts.
pub(crate) fn begin(mailboxes: &Mailboxes, place: &Place) -> Result<Begun, String> {
    let begun = || -> Result<Begun, NotOpened> {
        // The folder is asked first, for `Mailboxes::of` opens an account that is there.
        let folder = place.folder()?;
        match here(&folder)? {
            Here::Nobody => {}
            // AzMail begins no account, so no servers know these keys.
            Here::Opening(_) | Here::Coming(_) | Here::Back(_) => place.forget()?,
            Here::In(_) => match mailboxes.of(place) {
                Ok(open) => match open.files() {
                    Ok(_) => return Ok(Begun::In),
                    Err(why) => return Err(NotOpened::Drive(why)),
                },
                Err(why) if is_out(&why) => place.forget()?,
                Err(why) => return Err(why),
            },
        }
        Ok(Begun::Shown(Arc::new(Coming::begin(place.folder()?, PROGRAM)?)))
    };
    let done = begun();
    if done.is_err() {
        // An open mailbox of a device that was taken out in the meantime: the next try opens it anew and hears why.
        mailboxes.close(&place.account_id);
    }
    done.map_err(|why| why.to_string())
}

/// Why the line did not bring this device into the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NotConnected {
    /// It is not the line of the other computer.
    NotTheLine,
    /// The other computer has not let this one in.
    NotLetIn,
    Other(String),
}

/// Goes on with the line of the other computer.
pub(crate) fn hears(coming: &Coming, line: &str) -> Result<(), NotConnected> {
    match coming.hears(line) {
        Ok(joined) => {
            println!("AZMAIL_AZLIN_JOINED {}", joined.account);
            Ok(())
        }
        Err(NotIn::NoLine(_) | NotIn::BadLine(_) | NotIn::ForAPerson | NotIn::NoAccountInIt) => Err(NotConnected::NotTheLine),
        Err(NotIn::Fault(Fault::SignedOut(_))) => Err(NotConnected::NotLetIn),
        Err(NotIn::Fault(why)) => Err(NotConnected::Other(why.to_string())),
    }
}

/// What the screen shows for [`Begun::Shown`]: the lines of the code, and the six words.
pub(crate) fn shown(coming: &Coming) -> (&str, &str) {
    let shown = coming.shown();
    (&shown.code, &shown.words)
}

#[cfg(test)]
#[path = "space_mail_test.rs"]
mod space_mail_test;
