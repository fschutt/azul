//! The mailboxes of accounts on Azlin servers.
//!
//! This device is one of the devices of such an account. What it knows about the account is in `<AzMail folder>/<account id>/device/`, and that
//! folder can be open only once. So there is one place for the open mailboxes ([`Mailboxes`]), and every thread of AzMail takes them from there.
//!
//! The way in: the wizard or Account Settings shows a code and six words ([`begin`]), another computer of the account answers with a line, and
//! this one goes on with it ([`hears`]). A device that was taken out of its account gets a code again when the account has signed that.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use azcloud_kit::{
    devices::{self, Fault, Refused},
    StateDir,
};
use azmail_core::{
    mail_in::{Stays, TakenIn},
    space_account::{leave, leaves_if_out, Came, LeaderTime, Left, Mailbox, NotIn, NotOpened, Program, Stand},
};
use azul_appkit::phrase::Phrase;
use azul_storage::{keyring::KeyringStore, restore::RestoreNotice, Drive, DriveError};

use crate::{
    account,
    azlin_sync::{self, drive_error, AzlinOptions},
    migrate::{self, ForTeam},
    space_words,
    store::{DriveFolder, MailStore},
    sync::{Progress, SyncError, SyncReport, Waits},
    ui_space::{Counts, IfClosed, NotBegun, NotConnected},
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

    fn state(&self) -> Result<StateDir, NotOpened> {
        Ok(StateDir::open(&self.folder).map_err(Fault::from)?)
    }
}

/// One place for the mailbox of one account. Whoever opens it or changes whose folder it is holds the lock, and the others wait for him.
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
        opened(&mut held, place)?.ok_or(NotOpened::Fault(Fault::NoAccount))
    }

    /// The folders with the mails, for an action of the person.
    pub(crate) fn files(&self, place: &Place) -> Result<Arc<dyn Drive>, DriveError> {
        let mailbox = self.of(place)?;
        let files = Arc::clone(mailbox.files()?);
        Ok(files)
    }
}

/// The mailbox of a seat, opened when it is not open. `None`: this device is in no account.
fn opened(held: &mut Option<Arc<Mailbox>>, place: &Place) -> Result<Option<Arc<Mailbox>>, NotOpened> {
    if held.is_none() {
        *held = Mailbox::open(&place.state()?, &place.keyring, PROGRAM)?.map(Arc::new);
    }
    Ok(held.clone())
}

/// Send / Receive: the new mails go into the folders of the drive, and then the folders of this computer are brought to the same state. `address` is
/// the one of the mailbox.
pub(crate) fn sync(
    mailboxes: &Mailboxes,
    place: &Place,
    address: &str,
    store: &MailStore,
    now: i64,
    progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<SyncReport, SyncError> {
    let mailbox = mailboxes.of(place).map_err(space_words::not_open)?;
    // An open mailbox can belong to a device that was taken out in the meantime.
    mailbox.ready().map_err(|why| space_words::not_open(why.into()))?;
    let taken = mailbox.receive().map_err(drive_error)?;
    let files = mailbox.files().map_err(drive_error)?;
    let restored = || mailbox.mail().drive().restore_notice();
    let mut report = sync_over(&taken, files.as_ref(), store, now, &restored, progress)?;
    // The mail server of the team, when it has one. What the account does with it is decided at the end of Send / Receive.
    azlin_sync::note_server_file(&mut report, mailbox.server_of(address));
    report.keys = mailbox.keys_say();
    Ok(report)
}

/// The app IDs of the team, after a [`sync`]: those that the person gives to everybody go into the signed log of the team, and `folder`, the one of
/// the account here, gets a copy of what stands there.
pub(crate) fn apps_of_the_team(mailboxes: &Mailboxes, place: &Place, folder: &std::path::Path, given: &[ForTeam], report: &mut SyncReport) {
    let mailbox = mailboxes.of(place).map_err(|why| why.to_string());
    for app in given {
        let shared = migrate::share(app, |bytes, keep| {
            let mailbox = mailbox.as_ref().map_err(String::clone)?;
            let put = mailbox.leaves_team_note(&app.provider.note(), bytes, keep);
            put.map_err(|why| why.to_string())
        });
        report.apps_shared.push((app.clone(), shared));
    }
    report.apps_read = migrate::mirror_apps(folder, |provider| {
        let mailbox = mailbox.as_ref().map_err(String::clone)?;
        Ok(mailbox.team_note(&provider.note()))
    });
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
        Stays::OnItsWay | Stays::Kept => None,
        Stays::NotComplete { .. } | Stays::NoFirst => Some(Waits::Pieces),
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
    /// Another computer has let this device in already.
    In(Counts),
    /// The code and the words are ready.
    Shown(Arc<Coming>),
}

fn counts_from(until: Option<LeaderTime>) -> Counts {
    Counts::From(until.map(|until| until.as_secs()))
}

/// What happens to the account of this device when its mailbox does not open and the person has pressed "Connect again".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    /// The device was let in and waits.
    Waits(Option<LeaderTime>),
    /// It gets a new code when a signed entry shows that it is out.
    LeavesIfOut,
    /// The person takes it out of an account that is closed. It gets a new code.
    LeavesTheClosed,
    /// The person is asked first.
    AsksHer,
    /// The account stays, and the person hears why its mailbox does not open.
    Stays,
}

/// `leave` signs the end of this device as soon as one server still takes it, so it is only for a person who wants it.
///
/// Example: one server says that AzMail is too old for the account. The next one still takes AzMail, so `leave` would sign it out of an account in
/// which it only needs an update.
const fn next(why: &Fault, if_closed: IfClosed) -> Next {
    match (why, if_closed) {
        (Fault::Waits { until }, _) => Next::Waits(*until),
        (Fault::SignedOut(_), _) => Next::LeavesIfOut,
        (Fault::NoCredential(Refused::Closed(_)), IfClosed::Ask) => Next::AsksHer,
        (Fault::NoCredential(Refused::Closed(_)), IfClosed::Remove) => Next::LeavesTheClosed,
        (
            Fault::NoCredential(
                Refused::SignInAgain(_) | Refused::NotYet { .. } | Refused::Update { .. } | Refused::SignInAtTheCompany | Refused::AppEnded,
            ),
            _,
        ) => Next::Stays,
        (_another_fault, _) => Next::Stays,
    }
}

/// Draws a code for this device. When it is in an account already and the servers still take it, there is nothing to do.
///
/// A device that the servers do not take any more comes in anew. Its old keys go when the account shows the signed entry about that; until then
/// there is no code. No server can show an entry about an account that is closed, so the person decides about that one (`if_closed`).
///
/// # Errors
///
/// Why there is no code: the folder cannot be read, or nobody can say whether the device that is here still counts.
pub(crate) fn begin(mailboxes: &Mailboxes, place: &Place, if_closed: IfClosed) -> Result<Begun, NotBegun> {
    // Held until the end, so that no Send / Receive opens the folder while its account goes.
    let seat = mailboxes.seat(&place.account_id);
    let mut held = locked(&seat);
    // An open mailbox can belong to a device that was taken out in the meantime. When it is opened anew, that is said.
    if held.as_ref().is_some_and(|open| open.files().is_err()) {
        *held = None;
    }
    let why = match opened(&mut held, place) {
        Ok(None) => None,
        Ok(Some(_)) => return Ok(Begun::In(Counts::Now)),
        Err(NotOpened::Fault(why)) => Some(why),
        Err(why @ NotOpened::Drive(_)) => return Err(why.into()),
    };
    if let Some(why) = why {
        match next(&why, if_closed) {
            Next::Waits(until) => return Ok(Begun::In(counts_from(until))),
            Next::AsksHer => return Err(NotBegun::Closed),
            Next::Stays => return Err(why.into()),
            Next::LeavesIfOut => match leaves_if_out(&place.state()?, &place.keyring, PROGRAM)? {
                Stand::Out => {}
                Stand::StillIn => return Ok(Begun::In(Counts::Now)),
            },
            Next::LeavesTheClosed => match leave(&place.state()?, &place.keyring, PROGRAM, devices::IfClosed::RemoveAnyway)? {
                Left::Nothing => {}
                Left::StillSends { uploads } => return Err(NotBegun::StillSends(uploads)),
                Left::AccountClosed => return Err(NotBegun::Closed),
            },
        }
    }
    let coming = Coming::begin(&place.state()?, &place.keyring, PROGRAM)?;
    Ok(Begun::Shown(Arc::new(coming)))
}

impl From<NotOpened> for NotBegun {
    fn from(why: NotOpened) -> NotBegun {
        match why {
            NotOpened::Fault(why) => why.into(),
            NotOpened::Drive(why) => NotBegun::Other(Phrase::new("azmail-space-not-connected").arg("why", why.to_string())),
        }
    }
}

impl From<Fault> for NotBegun {
    fn from(why: Fault) -> NotBegun {
        NotBegun::Other(space_words::why_not(&why, "azmail-space-not-connected"))
    }
}

/// Goes on with the line of the other computer.
pub(crate) fn hears(mailboxes: &Mailboxes, account_id: &str, coming: &Coming, line: &str) -> Result<Counts, NotConnected> {
    // The others wait until the folder belongs to the account, or to nobody again.
    let seat = mailboxes.seat(account_id);
    let _held = locked(&seat);
    match coming.hears(line) {
        Ok(Came::In(joined)) => {
            println!("AZMAIL_AZLIN_JOINED {}", joined.account);
            Ok(Counts::Now)
        }
        Ok(Came::Waits { until }) => Ok(counts_from(until)),
        Err(NotIn::NoLine(_) | NotIn::BadLine(_) | NotIn::ForAPerson | NotIn::NoAccountInIt) => Err(NotConnected::NotTheLine),
        Err(NotIn::Fault(Fault::SignedOut(_))) => Err(NotConnected::NotLetIn),
        Err(NotIn::Fault(why)) => Err(NotConnected::Other(space_words::why_not(&why, "azmail-space-not-connected"))),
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
