//! Add drive > Other storage: from the address of a storage to the first drive of an account there.
//!
//! ```text
//! address --Connect--> who runs it? --Yes--> an account?
//!                                              |-- a new one --> her name --> the paper --> the payment --> the drive is there
//!                                              `-- mine, from another computer --> code and words --> the line of the other one --> the drives are there
//! ```
//!
//! The steps up to the storage are [`Picker`]'s, the same in all apps. What comes after is [`azcloud_kit::devices`]'s: which keys are drawn,
//! what is signed and which answer is believed. Here is only what the page shows, what a button starts, and what a worker does for it.
//!
//! Example: Anna has an account on her laptop and puts AzDrive on the computer in the office. There she types the address of the storage and
//! presses "I have an account". The screen shows a code and six words. On the laptop she opens the computers of her account, puts the code in,
//! sees the same six words and lets the computer in. The laptop shows a line, she puts it into the page here, and the drive opens.
//!
//! A drive that was removed from the list comes back here too: the account stays on this computer, and "Show my drives" lists its drives again.
//!
//! On stdout, for scripts: `AZDRIVE_STORAGE_FAILED <why>`, which the page says in simpler words.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread,
};

use azcloud_kit::{
    devices::{client_folder, here, AccountAddress, AzlinText, Fault, Here, Joining, Name, Shown, SignUp, StorageAddress, ThisDevice, Voucher},
    space::drive_id,
    sync::session::device_name,
};
use azlin_client::{
    first::{Contact, Done, Event, Met, Picker, Question, Step, Work},
    new_keys::names::{BadName, EntryNames},
    Client,
};
use azlin_seams::AccountKind;
use azul_appkit::l10n::{Phrase, Text};
use azul_storage::{
    config::{DriveEntry, DriveLocation},
    keyring::KeyringStore,
    runtime::{block_on, block_on_until},
    DriveError,
};
use azcloud_kit::Zeroizing;

use crate::{
    accounts::{version, Accounts, NewFolder, NotOpen},
    camera::{For, Lens},
    pay_page::{Next, PayDone, PayEvent, PayPage, PayWork, Step as PayStep, Till},
};

/// The storages that this computer has used: the short form of the root key, and the name of the one who runs it.
pub(crate) type KnownStorages = BTreeMap<String, String>;

/// Where the page is after the storage is connected.
#[derive(Debug, Default)]
pub(crate) enum Then {
    /// It is not connected yet, and the page shows the [`Picker`].
    #[default]
    Picking,
    /// A new account, or the one that the person has on another computer?
    Ask,
    /// A new account. The people whom she lets in later read her name in its list, and no server does. It cannot be changed afterwards.
    Naming { name: String },
    /// A new account. The paper comes first: without it nobody can bring the account back when this computer is lost.
    Paper {
        text: Zeroizing<String>,
        /// The person has printed or saved it.
        kept: bool,
    },
    /// A new account. A storage that sells its room opens it when somebody has paid.
    Paying(Box<PayPage>),
    /// This computer shows its code, and another one lets it in.
    Joining {
        shown: Shown,
        /// What the other computer shows then.
        line: String,
    },
}

/// What the person does on the page.
#[derive(Clone, Debug)]
pub(crate) enum StorageEvent {
    Pick(Event),
    NewAccount,
    /// The name is typed.
    Name(String),
    /// "Continue", after the name.
    Named,
    /// "I have an account".
    Join,
    /// "Show my drives", of the account that this computer is in already.
    Again,
    /// The paper was printed or saved.
    PaperKept,
    /// "Open the account", after the paper. Without an invitation the page asks first whether the storage takes money.
    Open,
    /// Something on the page with the prices.
    Pay(PayEvent),
    Line(String),
    /// The camera for that line on, or off.
    Camera,
    /// "Continue", after the other computer has let this one in.
    Continue,
    Back,
}

/// What a worker does for the page.
pub(crate) enum StorageWork {
    /// A step of the picker. The flag ends a question that nobody waits for any more.
    Pick(Work, Arc<AtomicBool>, KnownStorages),
    /// The keys of a new account, and its paper. Without a name an account goes on that was begun here before, and it has its name.
    SignUp { kind: AccountKind, name: Option<Name> },
    /// With the secret of the invitation, when the person came with one: "azlin://…&invite=…". Its storage has a plan for her then.
    Open(Option<Voucher>),
    /// A step of the payment.
    Pay { work: PayWork, language: String },
    Join,
    Hear(AccountAddress),
    /// The drives of an account that this computer is in.
    Again(String),
}

/// What this computer has of a storage already.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Found {
    #[default]
    Nothing,
    /// A sign-up that began here and did not come to its end. The servers may have the account.
    Begun,
    /// It is in this account.
    Account(String),
}

/// An account that this computer has now, and the drives in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NewDrives {
    pub account: String,
    /// The name of the drive in the settings, and the number of its space.
    pub spaces: Vec<(String, String)>,
}

impl NewDrives {
    /// The network can have ended after the account was opened and before its first space was made. Then this goes on with that one, or there would be an
    /// account without a drive, and the person would open a second one.
    fn of(device: &ThisDevice) -> Result<NewDrives, Fault> {
        device.first_space()?;
        let spaces = match device.look_for_spaces() {
            Ok(all) => all,
            Err(why) if why.is_alarm() => return Err(why),
            // Without the network the ones that are written down here are shown.
            Err(_) => device.spaces()?,
        };
        Ok(NewDrives {
            account: device.address().account.to_string(),
            spaces: spaces.into_iter().map(|space| (drive_id(space), space.to_string())).collect(),
        })
    }

    /// The drives for the list of this window. The first one is called `name`.
    pub(crate) fn entries(&self, name: &str) -> Vec<DriveEntry> {
        let named = |at: usize| if at == 0 { name.to_string() } else { format!("{name} {}", at + 1) };
        let entry = |(at, (id, space)): (usize, &(String, String))| DriveEntry {
            id: id.clone(),
            name: named(at),
            location: DriveLocation::Space {
                account: self.account.clone(),
                space: space.clone(),
            },
        };
        self.spaces.iter().enumerate().map(entry).collect()
    }
}

/// What came of the work.
pub(crate) enum StorageDone {
    /// A step of the picker, and what this computer has of the storage.
    Picked { done: Done, found: Found },
    Paper(Zeroizing<String>),
    Shown(Shown),
    /// The code was too old, so there is a new one.
    ShownAnew(Shown),
    In(NewDrives),
    Pay(PayDone),
    Failed(Text),
}

/// The page.
#[derive(Debug, Default)]
pub(crate) struct StoragePage {
    pub picker: Picker,
    pub then: Then,
    /// The camera for the line of the other computer.
    pub lens: Lens,
    pub error: Text,
    /// What became of the paper.
    pub note: Text,
    /// A step after the picker is under way.
    pub busy: bool,
    /// The number of the work that runs, or ran last: its answer is this page's.
    pub serial: u64,
    /// What this computer has of the storage already.
    pub found: Found,
    /// Where the person lives, when she has said it before.
    pub lives_in: Option<&'static str>,
    /// The language of the window: she reads in it what she agrees to.
    pub language: String,
    /// What the page does next by itself.
    next: Option<Next>,
    /// Who runs the storage. The first drive gets this name.
    operator: String,
    /// The short form of his root key.
    fingerprint: String,
    /// Set when nobody waits for the answer of the servers any more.
    stop: Arc<AtomicBool>,
    talk: Option<Talk>,
}

impl StoragePage {
    /// Takes `event`; the work it starts, if any. While work is under way only "Back" and typing count.
    pub(crate) fn on(&mut self, event: StorageEvent, known: &KnownStorages) -> Option<StorageWork> {
        if let StorageEvent::Line(text) = event {
            if let Then::Joining { line, .. } = &mut self.then {
                *line = text;
            }
            return None;
        }
        if let StorageEvent::Name(text) = event {
            if let Then::Naming { name } = &mut self.then {
                *name = text;
            }
            return None;
        }
        if let StorageEvent::Pick(event) = event {
            return self.pick(event, known);
        }
        if let StorageEvent::Pay(event) = event {
            return self.pays(event);
        }
        if self.busy {
            return None;
        }
        self.error = Text::default();
        let work = match event {
            StorageEvent::Line(_) | StorageEvent::Name(_) | StorageEvent::Pick(_) | StorageEvent::Pay(_) => None,
            StorageEvent::NewAccount => match (&self.then, &self.found) {
                (Then::Ask, Found::Begun) => Some(StorageWork::SignUp { kind: self.kind(), name: None }),
                (Then::Ask, Found::Nothing | Found::Account(_)) => {
                    self.then = Then::Naming { name: String::new() };
                    None
                }
                (Then::Picking | Then::Naming { .. } | Then::Paper { .. } | Then::Paying(_) | Then::Joining { .. }, _) => None,
            },
            StorageEvent::Named => match &self.then {
                Then::Naming { name } => match named(name) {
                    Ok(name) => Some(StorageWork::SignUp { kind: self.kind(), name: Some(name) }),
                    Err(why) => {
                        self.error = says(&why);
                        None
                    }
                },
                Then::Picking | Then::Ask | Then::Paper { .. } | Then::Paying(_) | Then::Joining { .. } => None,
            },
            StorageEvent::Join => matches!(self.then, Then::Ask).then_some(StorageWork::Join),
            StorageEvent::Again => match (&self.then, &self.found) {
                (Then::Ask, Found::Account(account)) => Some(StorageWork::Again(account.clone())),
                _ => None,
            },
            StorageEvent::PaperKept => {
                if let Then::Paper { kept, .. } = &mut self.then {
                    *kept = true;
                }
                None
            }
            StorageEvent::Open => match (&mut self.then, self.picker.invitation()) {
                (Then::Paper { kept: true, .. }, Some(invited)) => Some(StorageWork::Open(Some(Voucher::from_bytes(*invited.secret.bytes())))),
                (Then::Paper { kept: true, .. }, None) => {
                    self.then = Then::Paying(Box::new(PayPage::new(true, self.lives_in)));
                    return self.pays(PayEvent::Look);
                }
                // It was paid, and the servers did not open it at the first try.
                (Then::Paying(page), _) => page.opens_again().then_some(StorageWork::Open(None)),
                (Then::Picking | Then::Ask | Then::Naming { .. } | Then::Paper { .. } | Then::Joining { .. }, _) => None,
            },
            StorageEvent::Camera => {
                if let Then::Joining { .. } = self.then {
                    self.lens.turn(For::Line);
                }
                None
            }
            StorageEvent::Continue => self.hears(),
            StorageEvent::Back => {
                // A paper that was drawn stays good: the next "New account" at this storage shows the same one.
                if matches!(self.then, Then::Naming { .. } | Then::Paper { .. } | Then::Joining { .. }) {
                    self.then = Then::Ask;
                }
                None
            }
        };
        match self.then {
            Then::Joining { .. } => {}
            Then::Picking | Then::Ask | Then::Naming { .. } | Then::Paper { .. } | Then::Paying(_) => self.lens.close(),
        }
        self.busy = work.is_some();
        work
    }

    /// Something on the page with the prices. It knows by itself what counts while it is busy.
    fn pays(&mut self, event: PayEvent) -> Option<StorageWork> {
        let Then::Paying(page) = &mut self.then else {
            return None;
        };
        // An order that is open stays, and "New account" shows it again.
        if matches!(event, PayEvent::Back) && !page.busy && !matches!(page.step, PayStep::Ways(_)) {
            self.then = Then::Ask;
            return None;
        }
        let work = page.on(event)?;
        Some(StorageWork::Pay { work, language: self.language.clone() })
    }

    /// What the page does next by itself, after an answer. Example: the order is paid, so the account is opened.
    pub(crate) fn next(&mut self) -> Option<StorageWork> {
        if let Then::Paying(page) = &mut self.then {
            page.opens_browser();
        }
        self.next.take().map(|next| match next {
            Next::Work(work) => StorageWork::Pay { work, language: self.language.clone() },
            Next::OpenAccount => StorageWork::Open(None),
        })
    }

    /// The rules with which her account begins. Whoever was invited for a company opens the account of a company.
    fn kind(&self) -> AccountKind {
        self.picker.invitation().map_or(AccountKind::Personal, |invited| invited.kind)
    }

    fn pick(&mut self, event: Event, known: &KnownStorages) -> Option<StorageWork> {
        let work = self.picker.on(event)?;
        match &work {
            Work::Meet(_) => {
                self.error = Text::default();
                self.stop = Arc::default();
            }
            Work::Leave => self.stop.store(true, Ordering::SeqCst),
            Work::Keep(_, met) => (self.operator, self.fingerprint) = (met.operator().to_string(), met.fingerprint()),
        }
        Some(StorageWork::Pick(work, Arc::clone(&self.stop), known.clone()))
    }

    /// The account of the text in the picker, or the one of the line that the other computer shows.
    fn hears(&mut self) -> Option<StorageWork> {
        let Then::Joining { line, .. } = &self.then else {
            return None;
        };
        let Step::Connected(storage) = *self.picker.step() else {
            return None;
        };
        let address = match (self.picker.account(), AzlinText::read(line.trim())) {
            (_, Ok(AzlinText::Account(address))) => address,
            // The text with which she came here named the account already.
            (Some(account), _) if line.trim().is_empty() => AccountAddress { storage, account },
            (
                _,
                Ok(AzlinText::Storage(_) | AzlinText::Person(_) | AzlinText::Invited(_) | AzlinText::App(_)) | Err(_),
            ) => {
                self.error = Text::key("azdrive-storage-no-line");
                return None;
            }
        };
        if address.storage.root() != storage.root() {
            self.error = Text::key("azdrive-storage-other-line");
            return None;
        }
        Some(StorageWork::Hear(address))
    }

    /// What the workers of this page share.
    pub(crate) fn talk(&mut self) -> Talk {
        self.talk.get_or_insert_with(Talk::default).clone()
    }

    /// The name that the first drive gets.
    pub(crate) fn drive_name(&self) -> &str {
        if self.operator.is_empty() {
            crate::add_drive::DEFAULT_CLOUD_NAME
        } else {
            &self.operator
        }
    }

    /// The storage that was accepted on this page, for [`KnownStorages`].
    pub(crate) fn accepted(&self) -> Option<(String, String)> {
        let connected = matches!(self.picker.step(), Step::Connected(_));
        (connected && !self.fingerprint.is_empty()).then(|| (self.fingerprint.clone(), self.operator.clone()))
    }

    /// Takes what came of the work. The answer: the drives that this computer has now.
    pub(crate) fn done(&mut self, done: StorageDone) -> Option<NewDrives> {
        match done {
            StorageDone::Picked { done, found } => {
                self.picker.done(done);
                if let Some(why) = self.picker.fault() {
                    println!("AZDRIVE_STORAGE_FAILED {why}");
                }
                if matches!(self.picker.step(), Step::Connected(_)) && matches!(self.then, Then::Picking) {
                    self.then = Then::Ask;
                    self.note = match &found {
                        Found::Nothing => Text::default(),
                        // The servers may have that account, so the person is told what to do with it.
                        Found::Begun => Text::key("azdrive-storage-begun"),
                        Found::Account(_) => Text::key("azdrive-storage-in-already"),
                    };
                    self.found = found;
                }
                return None;
            }
            StorageDone::Paper(text) => {
                self.then = Then::Paper { text, kept: false };
                // Whoever goes back from the paper has begun an account.
                self.found = Found::Begun;
            }
            StorageDone::Shown(shown) => self.then = Then::Joining { shown, line: String::new() },
            StorageDone::ShownAnew(shown) => {
                self.then = Then::Joining { shown, line: String::new() };
                self.error = Text::key("azdrive-storage-code-anew");
            }
            StorageDone::Pay(done) => {
                if let Then::Paying(page) = &mut self.then {
                    self.next = page.done(done);
                }
            }
            StorageDone::Failed(why) if matches!(self.then, Then::Paying(_)) => {
                if let Then::Paying(page) = &mut self.then {
                    page.not_opened(why);
                }
            }
            StorageDone::Failed(why) => {
                if self.picker.waits() {
                    // There was no folder for the storage, so nobody was asked.
                    let _nobody = self.picker.on(Event::Back);
                }
                self.error = why;
            }
            StorageDone::In(drives) => {
                self.busy = false;
                return Some(drives);
            }
        }
        self.busy = false;
        None
    }
}

impl Drop for StoragePage {
    /// The dialog closes. What was begun with a storage ends, on another thread: the servers are told.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(talk) = self.talk.take() {
            thread::spawn(move || talk.held().end());
        }
    }
}

/// What the workers of one page share: the storage, and what was drawn on this computer. One works at a time.
#[derive(Clone, Default)]
pub(crate) struct Talk(Arc<Mutex<Held>>);

#[derive(Default)]
struct Held {
    with: Option<With>,
    sign_up: Option<SignUp>,
    joining: Option<Joining>,
    /// The payments of the new account. `None` as well when its storage takes no money.
    till: Option<Till>,
}

/// A storage that is asked or connected.
struct With {
    address: StorageAddress,
    contact: Contact,
    folder: NewFolder,
}

impl std::fmt::Debug for Talk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Talk")
    }
}

impl Talk {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        // After a panic of a worker the rest is still what it was: each part is put in as a whole.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Held {
    /// The person went back, or closed the dialog, or has the account: nothing of this page is needed any more.
    fn end(&mut self) {
        self.sign_up = None;
        self.joining = None;
        self.till = None;
        let Some(mut with) = self.with.take() else {
            return;
        };
        let client = with.contact.client();
        let ending = async {
            let _left = with.contact.run(Work::Leave).await;
            if let Some(client) = client {
                client.stop().await;
            }
        };
        // drop: without the runtime there is no client that could be running
        drop(block_on(ending));
        with.folder.give_back();
    }

    fn connected(&self) -> Result<(&With, Arc<Client>), NotOpen> {
        let gone = || NotOpen::Stays(Text::key("azdrive-storage-silent"));
        let with = self.with.as_ref().ok_or_else(gone)?;
        Ok((with, with.contact.client().ok_or_else(gone)?))
    }
}

impl From<DriveError> for NotOpen {
    fn from(why: DriveError) -> NotOpen {
        NotOpen::from(Fault::from(why))
    }
}

/// What the person reads.
pub(crate) fn says(why: &NotOpen) -> Text {
    match why {
        NotOpen::NeedsUser | NotOpen::Refused => Text::key("azdrive-keyring-denied"),
        NotOpen::Later(text) | NotOpen::Stays(text) => text.clone(),
    }
}

impl StorageWork {
    /// Whether a close that cut it off would leave a change half done.
    pub(crate) const fn cuts_data(&self) -> bool {
        match self {
            StorageWork::Open(_) | StorageWork::Hear(_) => true,
            StorageWork::Pay { work, .. } => work.cuts_data(),
            // "Show my drives" can make the first space, and the next try goes on with the same one.
            StorageWork::Pick(..) | StorageWork::SignUp { .. } | StorageWork::Join | StorageWork::Again(_) => false,
        }
    }

    /// Whether it writes or reads the keys of this computer.
    pub(crate) const fn asks_keyring(&self) -> bool {
        match self {
            StorageWork::SignUp { .. }
            | StorageWork::Open(_)
            | StorageWork::Pay { .. }
            | StorageWork::Hear(_)
            | StorageWork::Again(_) => true,
            // The question who runs a storage and the code of this computer need no key that is kept.
            StorageWork::Pick(..) | StorageWork::Join => false,
        }
    }

    /// Does it. Blocking: the network, the disk and the keychain.
    pub(crate) fn run(self, talk: &Talk, accounts: &Accounts, keys: &Arc<dyn KeyringStore>) -> StorageDone {
        let pays = match &self {
            StorageWork::Pay { work, .. } => {
                work.pauses();
                true
            }
            StorageWork::Pick(..)
            | StorageWork::SignUp { .. }
            | StorageWork::Open(_)
            | StorageWork::Join
            | StorageWork::Hear(_)
            | StorageWork::Again(_) => false,
        };
        let mut held = talk.held();
        let done = self.try_run(&mut held, accounts, keys);
        done.unwrap_or_else(|why| if pays { StorageDone::Pay(PayDone::Failed(says(&why))) } else { StorageDone::Failed(says(&why)) })
    }

    fn try_run(self, held: &mut Held, accounts: &Accounts, keys: &Arc<dyn KeyringStore>) -> Result<StorageDone, NotOpen> {
        match self {
            StorageWork::Pick(work, stop, known) => {
                if let Work::Meet(question) = &work {
                    held.end();
                    held.with = Some(With::new(*question, accounts, keys, known)?);
                }
                let Some(with) = held.with.as_mut() else {
                    return Ok(StorageDone::Picked { done: Done::Left, found: Found::Nothing });
                };
                let leaves = matches!(work, Work::Leave);
                let done = if leaves { None } else { block_on_until(with.contact.run(work), &stop)? };
                let Some(done) = done else {
                    held.end();
                    return Ok(StorageDone::Picked { done: Done::Left, found: Found::Nothing });
                };
                let found = match (here(&with.folder.folder), accounts.here_at(&with.address, keys)) {
                    (Ok(Here::Opening(_)), _) => Found::Begun,
                    (_, Some(account)) => Found::Account(account),
                    (Ok(Here::In(_) | Here::Coming(_) | Here::LetIn(_) | Here::Back(_) | Here::Nobody) | Err(_), None) => Found::Nothing,
                };
                Ok(StorageDone::Picked { done, found })
            }
            StorageWork::SignUp { kind, name } => {
                let (with, _) = held.connected()?;
                let name = match (name, here(&with.folder.folder)?) {
                    (Some(name), _) => name,
                    // It keeps the names that it has, so this one is never read.
                    (None, Here::Opening(_)) => named("-")?,
                    (None, Here::Nobody | Here::In(_) | Here::Coming(_) | Here::LetIn(_) | Here::Back(_)) => {
                        return Err(NotOpen::Stays(Text::key("azdrive-account-gone")));
                    }
                };
                let who = EntryNames::Person { name, mail: None, device: this_computer() };
                let sign_up = SignUp::begin(&with.folder.folder, &with.address, kind, &who)?;
                let paper = sign_up.paper();
                held.sign_up = Some(sign_up);
                Ok(StorageDone::Paper(paper))
            }
            StorageWork::Open(voucher) => {
                let (_, client) = held.connected()?;
                let gone = || NotOpen::Stays(Text::key("azdrive-account-gone"));
                let sign_up = held.sign_up.as_ref().ok_or_else(gone)?;
                let device = sign_up.send(client, version(), voucher)?;
                came_in(held, &device, accounts)
            }
            StorageWork::Pay { work, language } => {
                if held.till.is_none() {
                    let (with, client) = held.connected()?;
                    let till = Till::of_new(&with.folder.folder, client, &language)?;
                    held.till = till;
                }
                Ok(StorageDone::Pay(work.run(held.till.as_ref())))
            }
            StorageWork::Join => {
                let joining = Joining::begin()?;
                let shown = joining.shown()?;
                held.joining = Some(joining);
                Ok(StorageDone::Shown(shown))
            }
            StorageWork::Again(account) => {
                // The client of the account is another one than that of this page.
                held.end();
                let (device, _) = accounts.device(&account, keys)?;
                Ok(StorageDone::In(NewDrives::of(&device)?))
            }
            StorageWork::Hear(address) => {
                let (with, client) = held.connected()?;
                let gone = || NotOpen::Stays(Text::key("azdrive-account-gone"));
                let joining = held.joining.as_ref().ok_or_else(gone)?;
                match joining.hears(&with.folder.folder, &address, client, version()) {
                    Ok(device) => came_in(held, &device, accounts),
                    Err(Fault::CodeTooOld) => {
                        let joining = Joining::begin()?;
                        let shown = joining.shown()?;
                        held.joining = Some(joining);
                        Ok(StorageDone::ShownAnew(shown))
                    }
                    // Nobody has let it in yet, and that is no sign-out.
                    Err(Fault::SignedOut(_)) => Err(NotOpen::Stays(Text::key("azdrive-storage-not-let-in"))),
                    Err(why) => Err(NotOpen::from(why)),
                }
            }
        }
    }
}

fn named(text: &str) -> Result<Name, NotOpen> {
    Name::new(text).map_err(|why| {
        NotOpen::Stays(Text::key(match why {
            BadName::Empty => "azdrive-storage-name-empty",
            BadName::TooLong => "azdrive-storage-name-long",
            BadName::Hidden => "azdrive-storage-name-hidden",
        }))
    })
}

/// The name of this computer for the list of the account. `None` when the system does not say it: "this device" would be wrong on every other one.
fn this_computer() -> Option<Name> {
    Name::new(&device_name()).ok().filter(|name| name.as_str() != azcloud_kit::sync::session::NO_NAME)
}

/// This computer is in the account: the window's accounts take it, and the page lets go of it.
fn came_in(held: &mut Held, device: &ThisDevice, accounts: &Accounts) -> Result<StorageDone, NotOpen> {
    // Not `end`: the client goes on, and the folder is the account's now.
    *held = Held::default();
    accounts.take(device)?;
    Ok(StorageDone::In(NewDrives::of(device)?))
}

impl With {
    fn new(question: Question, accounts: &Accounts, keys: &Arc<dyn KeyringStore>, known: KnownStorages) -> Result<With, NotOpen> {
        let address = question.address();
        let folder = accounts.folder_for_new(&address, keys)?;
        let (starts, client): (_, PathBuf) = (Arc::clone(accounts.starts()), client_folder(&folder.folder));
        let settings = Box::new(move |_: &StorageAddress, way| starts(client.clone(), way));
        let may_use = Box::new(move |met: &Met| {
            let others: Vec<&str> = others_than(&met.fingerprint(), &known);
            crate::ui_storage_pick::may_use(met.operator(), &others)
        });
        Ok(With {
            address,
            contact: Contact::new(settings, may_use),
            folder,
        })
    }
}

/// The names of the storages here that have another root key.
fn others_than<'a>(fingerprint: &str, known: &'a KnownStorages) -> Vec<&'a str> {
    known.iter().filter(|(root, _)| *root != fingerprint).map(|(_, name)| name.as_str()).collect()
}

/// The words in the paper's file name.
pub(crate) const PAPER_FILE: &str = "azlin-account.pdf";

/// The page of paper for `text`.
pub(crate) fn paper(text: &Zeroizing<String>, operator: &str) -> crate::paper::Paper {
    use azul_appkit::l10n::{t, t_phrase};
    crate::paper::Paper {
        title: t("azdrive-storage-paper-title"),
        subtitle: operator.to_string(),
        address: Vec::new(),
        text: vec![t_phrase(&Phrase::new("azdrive-storage-paper-what"))],
        label: "azdrive-storage-paper-label",
        secret: text.clone(),
        qr_label: "azdrive-storage-paper-qr",
        file_name: PAPER_FILE.to_string(),
    }
}

#[cfg(test)]
#[path = "storage_page_test.rs"]
mod storage_page_test;
