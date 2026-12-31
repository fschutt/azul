//! A link that somebody has sent, for example `azlin://drive/l/7QJ2...#<key>&at=<storage>` from a mail.
//!
//! The first view names the storage and asks nobody: whoever clicks on an address in a mail has not decided yet to speak with the servers in
//! it. After "Open" this computer asks as somebody without a name, also when it has an account there. The person gives her name only with
//! "Open with my account", for a link that is for people with an account.
//!
//! The files of the link are a drive that only gives ([`LinkDrive`]). So "Save" is AzDrive's own download: it stands in the list of the
//! transfers with its progress, it goes on when this window is closed, and the system marks the files as downloaded.
//!
//! On stdout, for scripts: `AZDRIVE_LINK_FILES <count>`, `AZDRIVE_LINK_SENT <count>`.

use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    thread,
};

use azcloud_kit::{
    devices::{connect, Does, Fault, LinkDrive, LinkVisit, NotSent, StorageAddress},
    space::not_done,
};
use azlin_client::{
    first::{fingerprint, App, AzlinText},
    Client,
};
use azlin_linkkit::{
    request::SendBack,
    unpack::Unpacker,
    visit::{Shown, Stop},
    LinkUrl, UrlError,
};
use azlin_wire::{ids::DeviceToken, values::Switch, verbs::Rights};
use azul::{
    callbacks::TextInputOnTextInputCallbackType,
    dialog::{FileDialog, FileOpenMultiResult},
    option::OptionFileTypeList,
    prelude::*,
    str::String as AzString,
    widgets::{ButtonType, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::{self, t, t_args, Arg, Phrase, Text};
use azul_storage::{
    durable::{self, Mode},
    keyring::KeyringStore,
    runtime::block_on,
    scratch::Scratch,
    Drive,
};
use zeroize::Zeroizing;

use crate::{
    accounts::{Accounts, NewFolder, NotOpen},
    actions::enqueue_with,
    browse::{format_modified, format_size},
    fileops::{ConflictChoice, SourceItem, TransferKind},
    jobs::{make_preview, Job, PreviewContent},
    l10n::drive_error_text,
    preview::{preview_kind, PreviewKind},
    spawn, storage_page,
    ui_dialogs::{buttons, enter_presses, label, line, on_cancel_popup, text_line, typed_button},
    with_state, DriveState, Popup,
};

pub(crate) const WINDOW: AzString = AzString::from_const_str("__azdrive_openlink");
pub(crate) const OPEN: AzString = AzString::from_const_str("__azdrive_openlink_open");
pub(crate) const PASSWORD: AzString = AzString::from_const_str("__azdrive_openlink_password");
pub(crate) const WHY: AzString = AzString::from_const_str("__azdrive_openlink_why");
pub(crate) const FILES: AzString = AzString::from_const_str("__azdrive_openlink_files");
pub(crate) const SAVE_ALL: AzString = AzString::from_const_str("__azdrive_openlink_save_all");
pub(crate) const PROBLEM: AzString = AzString::from_const_str("__azdrive_openlink_problem");

/// So many files get a row. "Save all" takes the others too.
const ROWS_MOST: usize = 200;
/// The longest message with which somebody asks to be let in.
const MESSAGE_MOST: usize = 4_000;
/// Beside the folders of the accounts, which have numbers: the number of this computer for each link that counts devices.
const NUMBERS: &str = "links";

// ==== What arrives ====

/// The link in a text that the system has handed to AzDrive. `None`: the text is something else.
pub(crate) fn link_in(text: &str) -> Option<Result<LinkUrl, UrlError>> {
    let text = text.trim();
    match AzlinText::read(text) {
        Ok(AzlinText::App(of)) if of.app() == App::Drive && of.rest().starts_with("l/") => Some(LinkUrl::parse(text)),
        Ok(AzlinText::Storage(_) | AzlinText::Account(_) | AzlinText::Person(_) | AzlinText::Invited(_) | AzlinText::App(_)) => None,
        // The address of a page, on a system that opens such an address with the app.
        Err(_) => text.starts_with("https://").then(|| LinkUrl::parse(text)).filter(Result::is_ok),
    }
}

// ==== The window ====

/// Why AzDrive cannot begin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoWay {
    /// A part of the link is missing.
    NotWhole,
    /// The link does not say in which storage it is. The page that opens it knows.
    NoStorage,
}

/// What the window shows.
pub(crate) enum Shows {
    NoWay(NoWay),
    /// The storage, and the button. Nobody was asked yet.
    Begin(StorageAddress),
    /// Whoever sent the link sees who opens it. The button does the second thing.
    Named(Front, Does),
    /// The field. A number: the password before was wrong, and so many tries are left.
    Password {
        typed: Zeroizing<String>,
        left: Option<u64>,
    },
    Files(Box<Opened>),
    Stopped(Stopped),
}

/// What the sender wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Front {
    title: Option<String>,
    message: Option<String>,
}

/// The link does not open now.
pub(crate) struct Stopped {
    why: Stop,
    /// Whether this computer has an account at the storage.
    has_account: bool,
    asks: Asks,
}

/// Whether the visitor can ask the sender to let him in.
pub(crate) enum Asks {
    No,
    /// The message that he writes.
    Message(String),
    Sent,
}

/// Whether the visitor can send files to whoever made the link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sends {
    No,
    Files,
    /// The link takes files, and the key for them does not come from whoever made it.
    Broken,
}

/// A file as the window lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    name: String,
    size: u64,
}

/// The files.
pub(crate) struct Opened {
    front: Front,
    /// The number of the link, as the writing over a picture shows it.
    link: String,
    rights: Rights,
    watermark: Switch,
    sends: Sends,
    rows: Vec<Row>,
    drive: Arc<dyn Drive>,
    /// The file that is shown, and what of it.
    seen: Option<(String, PreviewContent)>,
}

pub(crate) struct Dialog {
    number: u64,
    link: Option<LinkUrl>,
    /// Who runs the storage, when this computer has used it before.
    operator: Option<String>,
    pub shows: Shows,
    talk: Talk,
    /// Set when the person has closed the window, and with it everything that she waited for.
    stop: Arc<AtomicBool>,
    /// A file is being saved or sent. That goes on without the window.
    goes_on: bool,
    busy: bool,
    pub error: Text,
    note: Text,
}

/// What the person does.
#[derive(Clone)]
pub(crate) enum LinkEvent {
    /// "Open", and Enter in the field.
    Open,
    Typed(String),
    Again,
    WithMyAccount,
    Show(usize),
    Save(usize),
    SaveAll,
    Pick,
    Picked(Vec<PathBuf>),
    /// Sends the message to whoever made the link.
    Ask,
    /// Opens the page of the link.
    Browser,
}

/// What a worker does.
pub(crate) enum LinkWork {
    /// Connects with the storage, and looks at what stands in front of the link.
    Begin,
    Does(Does),
    Show(Arc<dyn Drive>, Row, PreviewKind),
    Send(Vec<PathBuf>),
    Ask(String),
}

/// What an event starts.
pub(crate) enum Starts {
    Work(LinkWork),
    Save(Arc<dyn Drive>, String, Vec<SourceItem>),
    Pick,
    Browser(String),
}

/// What came of the work.
pub(crate) enum LinkDone {
    Shows(Shows),
    Seen(String, PreviewContent),
    Sent(usize),
    Asked,
    Failed(Text),
}

impl Dialog {
    pub(crate) fn new(number: u64, link: Result<LinkUrl, UrlError>, operator: impl FnOnce(&StorageAddress) -> Option<String>) -> Dialog {
        let link = link.ok();
        let storage = link.as_ref().map(|link| link.storage().copied());
        let shows = match storage {
            None => Shows::NoWay(NoWay::NotWhole),
            Some(None) => Shows::NoWay(NoWay::NoStorage),
            Some(Some(storage)) => Shows::Begin(storage),
        };
        Dialog {
            number,
            operator: storage.flatten().as_ref().and_then(operator),
            link,
            shows,
            talk: Talk::default(),
            stop: Arc::default(),
            goes_on: false,
            busy: false,
            error: Text::default(),
            note: Text::default(),
        }
    }

    /// The page that opens the link in a browser, for a link that has one.
    fn page(&self) -> Option<String> {
        let link = self.link.as_ref().filter(|link| link.base().starts_with("https://"))?;
        Some(link.to_text().to_string())
    }

    /// Takes `event`; what it starts, if anything.
    pub(crate) fn on(&mut self, event: LinkEvent) -> Option<Starts> {
        if let LinkEvent::Typed(text) = event {
            match &mut self.shows {
                Shows::Password { typed, .. } => *typed = Zeroizing::new(text),
                Shows::Stopped(Stopped { asks: Asks::Message(message), .. }) => *message = text,
                Shows::NoWay(_) | Shows::Begin(_) | Shows::Named(..) | Shows::Files(_) | Shows::Stopped(_) => {}
            }
            return None;
        }
        if self.busy {
            return None;
        }
        (self.error, self.note) = (Text::default(), Text::default());
        let starts = match event {
            LinkEvent::Typed(_) => None,
            LinkEvent::Open => match &mut self.shows {
                Shows::Begin(_) => Some(Starts::Work(LinkWork::Begin)),
                Shows::Named(_, opens) => Some(Starts::Work(LinkWork::Does(opens.clone()))),
                Shows::Password { typed, .. } if !typed.is_empty() => Some(Starts::Work(LinkWork::Does(Does::Password(std::mem::take(typed))))),
                Shows::Password { .. } | Shows::NoWay(_) | Shows::Files(_) | Shows::Stopped(_) => None,
            },
            LinkEvent::Again => Some(Starts::Work(LinkWork::Does(Does::Again))),
            LinkEvent::WithMyAccount => Some(Starts::Work(LinkWork::Does(Does::SignIn))),
            LinkEvent::Show(at) => self.files().and_then(|files| {
                let row = files.rows.get(at)?;
                let kind = shown_as(row)?;
                Some(Starts::Work(LinkWork::Show(Arc::clone(&files.drive), row.clone(), kind)))
            }),
            LinkEvent::Save(at) => self.files().and_then(|files| files.save(files.rows.get(at..=at)?)),
            LinkEvent::SaveAll => self.files().and_then(|files| files.save(&files.rows)),
            LinkEvent::Pick => self.files().filter(|files| files.sends == Sends::Files).map(|_| Starts::Pick),
            LinkEvent::Picked(paths) => (!paths.is_empty()).then_some(Starts::Work(LinkWork::Send(paths))),
            LinkEvent::Ask => match &self.shows {
                Shows::Stopped(Stopped { asks: Asks::Message(message), .. }) if !message.trim().is_empty() => {
                    Some(Starts::Work(LinkWork::Ask(message.chars().take(MESSAGE_MOST).collect())))
                }
                Shows::NoWay(_) | Shows::Begin(_) | Shows::Named(..) | Shows::Password { .. } | Shows::Files(_) | Shows::Stopped(_) => None,
            },
            LinkEvent::Browser => self.page().map(Starts::Browser),
        };
        self.busy = matches!(starts, Some(Starts::Work(_)));
        self.goes_on |= matches!(starts, Some(Starts::Save(..) | Starts::Work(LinkWork::Send(_) | LinkWork::Ask(_))));
        starts
    }

    fn files(&self) -> Option<&Opened> {
        match &self.shows {
            Shows::Files(files) => Some(files),
            Shows::NoWay(_) | Shows::Begin(_) | Shows::Named(..) | Shows::Password { .. } | Shows::Stopped(_) => None,
        }
    }

    /// Takes what came of the work.
    pub(crate) fn done(&mut self, done: LinkDone) {
        self.busy = false;
        match done {
            LinkDone::Shows(shows) => self.shows = shows,
            LinkDone::Seen(name, content) => {
                if let Shows::Files(files) = &mut self.shows {
                    files.seen = Some((name, content));
                }
            }
            LinkDone::Sent(count) => self.note = sent(count),
            LinkDone::Asked => {
                if let Shows::Stopped(stopped) = &mut self.shows {
                    stopped.asks = Asks::Sent;
                }
            }
            LinkDone::Failed(why) => self.error = why,
        }
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        if !self.goes_on {
            self.stop.store(true, Ordering::SeqCst);
        }
    }
}

impl Opened {
    /// What stands there instead of the list, for a link without a file: somebody asks for files, or a shared folder is empty.
    fn has_none(&self) -> Option<&'static str> {
        let says = match self.sends {
            Sends::No => "azdrive-openlink-empty",
            Sends::Files | Sends::Broken => "azdrive-openlink-wants-files",
        };
        self.rows.is_empty().then_some(says)
    }

    /// The download of these files. A link that only shows its files gives none.
    fn save(&self, rows: &[Row]) -> Option<Starts> {
        match self.rights {
            Rights::PreviewOnly => return None,
            Rights::Download => {}
        }
        let items = match rows {
            // One file of a folder goes into the folder for downloads itself.
            [row] => vec![SourceItem { key: row.name.clone(), is_folder: false, size: Some(row.size) }],
            rows => whole(rows),
        };
        (!items.is_empty()).then(|| Starts::Save(Arc::clone(&self.drive), format!("link:{}", self.link), items))
    }
}

/// The files and folders that lie side by side at the top, each once. The copy finds what is in a folder.
fn whole(rows: &[Row]) -> Vec<SourceItem> {
    let mut folders = BTreeSet::new();
    let mut items = Vec::new();
    for row in rows {
        match row.name.split_once('/') {
            None => items.push(SourceItem { key: row.name.clone(), is_folder: false, size: Some(row.size) }),
            Some((folder, _)) if folders.insert(folder) => items.push(SourceItem { key: format!("{folder}/"), is_folder: true, size: None }),
            Some(_) => {}
        }
    }
    items
}

/// The files that this window can show itself.
fn shown_as(row: &Row) -> Option<PreviewKind> {
    match preview_kind(&row.name) {
        kind @ (PreviewKind::Image | PreviewKind::Text | PreviewKind::Pdf) => Some(kind),
        PreviewKind::Video | PreviewKind::Audio | PreviewKind::None => None,
    }
}

// ==== What a worker does ====

/// What the workers of one window share: the way to the storage. One works at a time.
#[derive(Clone, Default)]
pub(crate) struct Talk(Arc<Mutex<Option<Arc<Way>>>>);

/// After a panic of a worker the rest is still what it was: the way is put in as a whole.
fn held<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The way to the storage of a link. The window has it, and every copy of a file that is still running.
struct Way {
    visit: Arc<Mutex<LinkVisit>>,
    has_account: bool,
    /// The client of a visitor without an account there, and its folder. Both are only for this visit.
    guest: Option<(Arc<Client>, NewFolder)>,
}

impl Drop for Way {
    /// It takes a moment, and this can be the thread of the window.
    fn drop(&mut self) {
        if let Some((client, folder)) = self.guest.take() {
            thread::spawn(move || {
                // drop: without the runtime there is no client that could be running
                drop(block_on(client.stop()));
                folder.give_back();
            });
        }
    }
}

/// The files of a link, with the way to them.
struct Through {
    files: LinkDrive,
    _way: Arc<Way>,
}

impl azul_storage::DriveDelegate for Through {
    fn below(&self) -> &dyn Drive {
        &self.files
    }
}

azul_storage::delegate_drive!(Through);

impl Way {
    fn to(
        storage: &StorageAddress,
        link: LinkUrl,
        number: Option<DeviceToken>,
        accounts: &Accounts,
        keys: &Arc<dyn KeyringStore>,
        stop: Arc<AtomicBool>,
    ) -> Result<Way, NotOpen> {
        let visit = |client| Arc::new(Mutex::new(LinkVisit::new(client, link, number, stop)));
        // An account that does not open now, for example because the keychain stays closed, does not stand in the way of a link for everybody.
        let device = accounts.here_at(storage, keys).and_then(|account| accounts.device(&account, keys).ok());
        if let Some((device, _)) = device {
            return Ok(Way { visit: visit(Arc::clone(device.client())), has_account: true, guest: None });
        }
        let folder = accounts.folder_for_new(storage, keys)?;
        match connect(&folder.folder, storage, accounts.starts().as_ref()) {
            Ok(client) => Ok(Way { visit: visit(Arc::clone(&client)), has_account: false, guest: Some((client, folder)) }),
            Err(why) => {
                folder.give_back();
                Err(NotOpen::from(why))
            }
        }
    }
}

/// Does what the person wants, and says what the window shows then.
fn go(way: &Arc<Way>, does: Does) -> Result<Shows, Fault> {
    let looks = does == Does::Look;
    let (front, link, rights, watermark, sends) = {
        let mut visit = held(&way.visit);
        let shown = visit.go(does)?;
        // She has pressed "Open" already. Only when the sender sees who opens it she reads that first.
        let opens = looks && matches!(shown, Shown::Front(front) if front.names_who_opens == Switch::Off);
        let shown = if opens { visit.go(Does::Open)? } else { shown };
        match shown {
            Shown::Front(front) => {
                let texts = Front { title: front.title.clone(), message: front.message.clone() };
                return Ok(Shows::Named(texts, Does::Open));
            }
            Shown::BeNamed => return Ok(Shows::Named(Front::default(), Does::Agree)),
            Shown::Password { wrong } => {
                return Ok(Shows::Password { typed: Zeroizing::default(), left: wrong.map(|left| left.get()) });
            }
            Shown::Stopped(why) => {
                let why = *why;
                let can_ask = why == Stop::AskFirst && matches!(visit.request(), SendBack::To(_));
                let asks = if can_ask { Asks::Message(String::new()) } else { Asks::No };
                return Ok(Shows::Stopped(Stopped { why, has_account: way.has_account, asks }));
            }
            Shown::Files(files) => {
                let sends = match &files.request {
                    SendBack::No => Sends::No,
                    SendBack::To(_) => Sends::Files,
                    SendBack::Broken => Sends::Broken,
                };
                let front = Front { title: files.title.clone(), message: files.message.clone() };
                (front, files.link.to_string(), files.rights, files.watermark, sends)
            }
        }
    };
    let drive = LinkDrive::new(Arc::clone(&way.visit), Arc::new(Unpacker::default()));
    let drive = drive.ok_or_else(|| Fault::Computer(String::from("the files of a link are not shown any more")))?;
    let rows = drive.shared().files.iter().map(|file| Row { name: file.name.clone(), size: file.size.get() }).collect();
    Ok(Shows::Files(Box::new(Opened {
        front,
        link,
        rights,
        watermark,
        sends,
        rows,
        drive: Arc::new(Through { files: drive, _way: Arc::clone(way) }),
        seen: None,
    })))
}

/// Where this computer keeps its number for a link that counts devices. Without it a second visit would count as another device.
fn number_file(accounts: &Accounts, storage: &StorageAddress, link: &LinkUrl) -> Option<PathBuf> {
    let address = link.without_key();
    let name = address.rsplit('/').next()?;
    Some(accounts.root()?.join(NUMBERS).join(format!("{}-{name}", fingerprint(&storage.root()))))
}

fn number_in(file: &Path) -> Option<DeviceToken> {
    let mut bytes = Vec::new();
    // One more than a number has, so that a longer file is none.
    File::open(file).ok()?.take(17).read_to_end(&mut bytes).ok()?;
    Some(DeviceToken::from_bytes(bytes.try_into().ok()?))
}

pub(crate) struct LinkJob {
    number: u64,
    link: LinkUrl,
    work: LinkWork,
    talk: Talk,
    stop: Arc<AtomicBool>,
}

impl LinkJob {
    /// Whether a close that cut it off would leave a change half done.
    pub(crate) const fn cuts_data(&self) -> bool {
        match self.work {
            LinkWork::Send(_) | LinkWork::Ask(_) => true,
            LinkWork::Begin | LinkWork::Does(_) | LinkWork::Show(..) => false,
        }
    }

    /// Whether it opens an account of this computer.
    pub(crate) const fn asks_keyring(&self) -> bool {
        match self.work {
            LinkWork::Begin => true,
            LinkWork::Does(_) | LinkWork::Show(..) | LinkWork::Send(_) | LinkWork::Ask(_) => false,
        }
    }

    /// Does it. Blocking: the network, the disk and the keychain.
    pub(crate) fn run(self, accounts: &Accounts, keys: &Arc<dyn KeyringStore>) -> LinkOutcome {
        let number = self.number;
        LinkOutcome { number, done: self.try_run(accounts, keys).unwrap_or_else(LinkDone::Failed) }
    }

    fn try_run(self, accounts: &Accounts, keys: &Arc<dyn KeyringStore>) -> Result<LinkDone, Text> {
        let LinkJob { link, work, talk, stop, .. } = self;
        let mut talk = held(&talk.0);
        let does = match work {
            LinkWork::Show(drive, row, kind) => {
                let copies = Scratch::open_copies_of("link");
                let content = make_preview(&*drive, &row.name, Some(row.size), kind, &copies);
                return Ok(LinkDone::Seen(row.name, content));
            }
            LinkWork::Send(paths) => return send(connected(&talk)?, &paths).map(LinkDone::Sent),
            LinkWork::Ask(message) => {
                let name = t("azdrive-openlink-ask-file");
                let sent = held(&connected(&talk)?.visit).send(&name, &mut message.as_bytes());
                return sent.map(|()| LinkDone::Asked).map_err(|why| not_sent(&why));
            }
            LinkWork::Begin => Does::Look,
            LinkWork::Does(does) => does,
        };
        let storage = link.storage().copied().ok_or_else(|| Text::key("azdrive-openlink-no-storage"))?;
        let file = number_file(accounts, &storage, &link);
        let known = file.as_deref().and_then(number_in);
        if does == Does::Look {
            // The one before goes first: a guest's folder is used by one client at a time.
            *talk = None;
            let way = Way::to(&storage, link, known, accounts, keys, stop).map_err(|why| storage_page::says(&why))?;
            *talk = Some(Arc::new(way));
        }
        let way = connected(&talk)?;
        let shows = go(way, does).map_err(|why| storage_page::says(&NotOpen::from(why)));
        let number = held(&way.visit).number();
        if let (Some(file), Some(number)) = (file, number.filter(|number| Some(*number) != known)) {
            // drop: without the file the link counts this computer once more at the next visit
            drop(durable::replace(&file, number.as_bytes(), Mode::Private));
        }
        shows.map(LinkDone::Shows)
    }
}

fn connected(way: &Option<Arc<Way>>) -> Result<&Arc<Way>, Text> {
    way.as_ref().ok_or_else(|| Text::key("azdrive-storage-silent"))
}

/// Sends the files one after the other. How many went.
fn send(way: &Way, paths: &[PathBuf]) -> Result<usize, Text> {
    let mut visit = held(&way.visit);
    for path in paths {
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let sent = File::open(path).map_err(NotSent::from).and_then(|mut file| visit.send(&name, &mut file));
        sent.map_err(|why| Text::from(Phrase::new("azdrive-openlink-not-sent").arg("name", name)).then(" ").then(not_sent(&why)))?;
    }
    Ok(paths.len())
}

fn not_sent(why: &NotSent) -> Text {
    match why {
        NotSent::TakesNone | NotSent::Over => Text::key("azdrive-openlink-takes-none"),
        NotSent::WrongKey => Text::key("azdrive-openlink-broken"),
        NotSent::Full => Text::key("azdrive-openlink-full"),
        NotSent::OtherSender => Text::key("azdrive-openlink-other-sender"),
        NotSent::Gone => Text::key("azdrive-openlink-once-more"),
        NotSent::TooLong => Text::key("azdrive-openlink-too-long"),
        NotSent::Storage(why) => drive_error_text(&not_done("link", why.clone())),
        NotSent::Cancelled => Text::key("azdrive-openlink-cancelled"),
        NotSent::NotSealed | NotSent::Disk(_) => Phrase::new("azdrive-openlink-err-other").arg("why", why.to_string()).into(),
    }
}

fn sent(count: usize) -> Text {
    Phrase::new("azdrive-openlink-sent").arg("count", count).into()
}

/// The answer for the window.
pub(crate) struct LinkOutcome {
    number: u64,
    done: LinkDone,
}

// ==== The thread of the window ====

/// Opens the window for a link that arrived. It comes after the dialog that is open now.
pub(crate) fn open(s: &mut DriveState, link: Result<LinkUrl, UrlError>) {
    s.popups_opened += 1;
    let storages = &s.settings.storages;
    let dialog = Dialog::new(s.popups_opened, link, |storage| storages.get(&fingerprint(&storage.root())).cloned());
    s.popup.open_when_free(Popup::OpenLink(Box::new(dialog)));
}

fn press(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, event: LinkEvent) {
    let Some(Popup::OpenLink(d)) = s.popup.as_mut() else {
        return;
    };
    match d.on(event) {
        None => {}
        Some(Starts::Work(work)) => {
            let Some(link) = d.link.clone() else { return };
            let job = LinkJob { number: d.number, link, work, talk: d.talk.clone(), stop: Arc::clone(&d.stop) };
            spawn(info, app, s, Job::OpenLink(Box::new(job)));
        }
        Some(Starts::Save(drive, source, items)) => save(info, app, s, (source, drive), items),
        Some(Starts::Pick) => {
            let _request = FileDialog::open_multiple_files(
                l10n::label("azdrive-openlink-send"),
                OptionString::None,
                OptionFileTypeList::None,
                app.clone(),
                on_picked,
            );
        }
        Some(Starts::Browser(page)) => {
            if azul_appkit::files::open_link(&page).is_err() {
                d.error = Text::key("azdrive-openlink-no-browser");
            }
        }
    }
}

/// Like "Download" on a drive: into the folder for downloads, and a name that is taken there gets a number.
fn save(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, source: (String, Arc<dyn Drive>), items: Vec<SourceItem>) {
    let folder = s.downloads.clone();
    let target: Arc<dyn Drive> = Arc::new(s.folder_drive(folder.clone()));
    let action = s.actions.begin();
    enqueue_with(
        info,
        app,
        s,
        action,
        TransferKind::Download,
        source,
        items,
        (String::from("os:downloads"), target),
        "",
        &folder.display().to_string(),
        Some(ConflictChoice::KeepBoth),
    );
}

pub(crate) fn done(s: &mut DriveState, outcome: LinkOutcome) {
    let LinkOutcome { number, done } = outcome;
    match &done {
        LinkDone::Shows(Shows::Files(files)) => println!("AZDRIVE_LINK_FILES {}", files.rows.len()),
        LinkDone::Sent(count) => println!("AZDRIVE_LINK_SENT {count}"),
        LinkDone::Shows(_) | LinkDone::Seen(..) | LinkDone::Asked | LinkDone::Failed(_) => {}
    }
    match (s.popup.as_mut(), done) {
        (Some(Popup::OpenLink(d)), done) if d.number == number => d.done(done),
        // The window is closed. What went to the sender without it is still said.
        (_, LinkDone::Sent(count)) => s.success(sent(count)),
        (_, LinkDone::Asked) => s.success(Text::key("azdrive-openlink-asked")),
        (_, LinkDone::Failed(why)) => s.error(why),
        (_, LinkDone::Shows(_) | LinkDone::Seen(..)) => {}
    }
}

// ==== What it shows ====

const BOLD: &str = "font-weight: bold; margin-top: 6px;";
const SMALL: &str = "font-size: 12px; opacity: 0.75;";
const PICTURE_WIDTH: f32 = 480.0;
const PICTURE_HEIGHT: f32 = 320.0;

struct Press {
    app: RefAny,
    event: LinkEvent,
}

fn press_of(app: &RefAny, event: LinkEvent) -> RefAny {
    RefAny::new(Press { app: app.clone(), event })
}

fn button(app: &RefAny, key: &str, kind: ButtonType, event: LinkEvent) -> Dom {
    typed_button(key, kind, &press_of(app, event), on_press)
}

/// Text of somebody else. It is shown as it is and never read as a key.
fn plain(text: &str, css: &str) -> Dom {
    Dom::create_span_with_text(AzString::from(text)).with_css(css)
}

/// Who runs the storage, or where it is when this computer has not used it before.
fn who(d: &Dialog, storage: &StorageAddress) -> String {
    d.operator.clone().unwrap_or_else(|| storage.server().ip().to_string())
}

/// The window's title and content.
pub(crate) fn dialog_parts(d: &Dialog, app: &RefAny) -> (String, Dom) {
    let mut last = vec![typed_button("azdrive-button-close", ButtonType::Default, app, on_cancel_popup)];
    let mut open = |event| last.push(button(app, "azdrive-openlink-open", ButtonType::Primary, event).with_id(OPEN));
    let mut rows = match &d.shows {
        Shows::NoWay(why) => {
            let (key, browser) = match (why, d.page()) {
                (NoWay::NotWhole, _) => ("azdrive-openlink-not-whole", false),
                (NoWay::NoStorage, Some(_)) => ("azdrive-openlink-in-browser", true),
                (NoWay::NoStorage, None) => ("azdrive-openlink-no-storage", false),
            };
            if browser {
                last.push(button(app, "azdrive-openlink-browser", ButtonType::Primary, LinkEvent::Browser));
            }
            vec![line(key).with_id(WHY)]
        }
        Shows::Begin(storage) => {
            if !d.busy {
                open(LinkEvent::Open);
            }
            let from = Phrase::new("azdrive-openlink-where").arg("storage", who(d, storage));
            vec![text_line(&from.into())]
        }
        Shows::Named(front, _) => {
            if !d.busy {
                open(LinkEvent::Open);
            }
            let mut rows = words_of(front);
            rows.push(line("azdrive-openlink-named"));
            rows
        }
        Shows::Password { typed, left } => {
            if !d.busy {
                open(LinkEvent::Open);
            }
            password(typed, *left, app)
        }
        Shows::Files(files) => file_rows(files, d.busy, app, &mut last),
        Shows::Stopped(stopped) => stop_rows(stopped, d.busy, app, &mut last),
    };
    if d.busy {
        rows.push(line("azdrive-openlink-wait"));
    }
    if !d.note.is_empty() {
        rows.push(text_line(&d.note));
    }
    if !d.error.is_empty() {
        rows.push(text_line(&d.error).with_css("color: system:danger;").with_id(PROBLEM));
    }
    rows.push(buttons(last));
    let body = Dom::create_div().with_id(WINDOW).with_css(crate::look::dialog_column()).with_children(DomVec::from(rows));
    (t("azdrive-openlink-title"), body)
}

fn words_of(front: &Front) -> Vec<Dom> {
    let title = front.title.as_deref().map(|title| plain(title, BOLD));
    let message = front.message.as_deref().map(|message| plain(message, "margin-top: 6px; white-space: pre-wrap; user-select: text;"));
    title.into_iter().chain(message).collect()
}

fn password(typed: &Zeroizing<String>, left: Option<u64>, app: &RefAny) -> Vec<Dom> {
    let field = TextInput::create_password()
        .with_text(AzString::from(typed.as_str()))
        .with_accessibility_name(l10n::label("azdrive-openlink-password"))
        .with_on_text_input(app.clone(), on_text as TextInputOnTextInputCallbackType);
    let field = enter_presses(field, press_of(app, LinkEvent::Open), on_press);
    let mut rows = vec![label("azdrive-openlink-password"), field.dom().with_id(PASSWORD)];
    if let Some(left) = left {
        rows.push(text_line(&Phrase::new("azdrive-openlink-left").arg("count", left).into()).with_css("color: system:danger;").with_id(WHY));
    }
    rows
}

fn file_rows(files: &Opened, busy: bool, app: &RefAny, last: &mut Vec<Dom>) -> Vec<Dom> {
    let has_none = files.has_none();
    let gives = files.rights == Rights::Download;
    let mut rows = words_of(&files.front);
    rows.extend(has_none.map(line));
    let row = |(at, file): (usize, &Row)| {
        let mut cells = vec![
            plain(&file.name, "flex-grow: 1; min-width: 0px; word-break: break-all;"),
            plain(&format_size(Some(file.size)), SMALL).with_css("margin-left: 8px;"),
        ];
        if !busy && shown_as(file).is_some() {
            cells.push(button(app, "azdrive-openlink-show", ButtonType::Default, LinkEvent::Show(at)));
        }
        if !busy && gives {
            cells.push(button(app, "azdrive-openlink-save", ButtonType::Default, LinkEvent::Save(at)));
        }
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; align-items: center; padding: 4px 0px;")
            .with_children(DomVec::from(cells))
    };
    let mut list: Vec<Dom> = files.rows.iter().enumerate().take(ROWS_MOST).map(row).collect();
    if let Some(more) = files.rows.len().checked_sub(ROWS_MOST).filter(|more| *more > 0) {
        list.push(text_line(&Phrase::new("azdrive-openlink-more").arg("count", more).into()));
    }
    let list = Dom::create_div()
        .with_css("display: flex; flex-direction: column; max-height: 260px; overflow-y: auto; margin-top: 8px;")
        .with_children(DomVec::from(list));
    rows.push(list.with_id(FILES));
    if let Some((name, content)) = &files.seen {
        rows.push(plain(name, SMALL).with_css("margin-top: 8px;"));
        rows.push(seen(files, content));
    }
    match files.sends {
        Sends::No => {}
        Sends::Files if busy => {}
        Sends::Files => {
            let kind = if has_none.is_some() { ButtonType::Primary } else { ButtonType::Default };
            last.push(button(app, "azdrive-openlink-send", kind, LinkEvent::Pick));
        }
        Sends::Broken => rows.push(line("azdrive-openlink-broken")),
    }
    if has_none.is_some() {
        return rows;
    }
    if gives && !busy {
        last.push(button(app, "azdrive-openlink-save-all", ButtonType::Primary, LinkEvent::SaveAll).with_id(SAVE_ALL));
    }
    if !gives {
        rows.push(line("azdrive-openlink-look-only"));
    }
    rows
}

/// A picture or a text of the link. Of a link that only shows its files no text can be selected.
fn seen(files: &Opened, content: &PreviewContent) -> Dom {
    let select = match files.rights {
        Rights::Download => "user-select: text;",
        Rights::PreviewOnly => "user-select: none;",
    };
    let shown = match content {
        PreviewContent::Image { image, width, height } => {
            let (width, height) = fits(*width, *height);
            Dom::create_image(image.clone()).with_css(format!("width: {width}px; height: {height}px;"))
        }
        PreviewContent::Text { text, cut } => {
            let text = if *cut { format!("{text}\n…") } else { text.clone() };
            plain(&text, &format!("white-space: pre-wrap; font-family: monospace; font-size: 12px; {select}"))
        }
        PreviewContent::Message(why) => text_line(why),
        // Neither of them is asked for here.
        PreviewContent::Video(_) | PreviewContent::Audio(_) => line("azdrive-openlink-unseen"),
    };
    let mut place = Dom::create_div()
        .with_css("position: relative; margin-top: 4px; max-height: 320px; overflow: auto;")
        .with_child(shown);
    if files.watermark == Switch::On {
        place.add_child(mark(&files.link));
    }
    place
}

/// The size of a picture in the window. A small one stays small.
fn fits(width: usize, height: usize) -> (f32, f32) {
    // A picture has some ten thousand pixels at most, and an f32 counts them exactly.
    #[allow(clippy::cast_precision_loss)]
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let by = (PICTURE_WIDTH / width).min(PICTURE_HEIGHT / height).min(1.0);
    (width * by, height * by)
}

/// Which link was opened on which day, over the picture. A photograph of the screen shows it too.
fn mark(link: &str) -> Dom {
    let day = format_modified(u64::try_from(chrono::Utc::now().timestamp()).ok(), &chrono::Local);
    let words = t_args("azdrive-openlink-mark", &[("id", Arg::from(link)), ("day", Arg::from(day))]);
    let lines = (0..8).map(|_| plain(&words, "margin: 12px; white-space: nowrap;")).collect::<Vec<_>>();
    Dom::create_div()
        .with_css("position: absolute; top: 0px; left: 0px; width: 100%; height: 100%; overflow: hidden; opacity: 0.3; user-select: none; pointer-events: none;")
        .with_children(DomVec::from(lines))
}

fn stop_rows(stopped: &Stopped, busy: bool, app: &RefAny, last: &mut Vec<Dom>) -> Vec<Dom> {
    let mut rows = vec![text_line(&says(stopped.why, stopped.has_account)).with_id(WHY)];
    match &stopped.asks {
        Asks::No => {}
        Asks::Sent => rows.push(line("azdrive-openlink-asked")),
        Asks::Message(message) => {
            let field = TextInput::create()
                .with_text(AzString::from(message.as_str()))
                .with_accessibility_name(l10n::label("azdrive-openlink-ask-message"))
                .with_on_text_input(app.clone(), on_text as TextInputOnTextInputCallbackType);
            rows.push(label("azdrive-openlink-ask-message"));
            rows.push(field.dom());
            if !busy {
                last.push(button(app, "azdrive-openlink-ask", ButtonType::Primary, LinkEvent::Ask));
            }
        }
    }
    if !busy && stopped.why == Stop::SignIn && stopped.has_account {
        last.push(button(app, "azdrive-openlink-with-account", ButtonType::Primary, LinkEvent::WithMyAccount));
    }
    if !busy && (stopped.why.again() || stopped.why == Stop::AskFirst) {
        last.push(button(app, "azdrive-openlink-again", ButtonType::Default, LinkEvent::Again));
    }
    rows
}

/// Why the link does not open.
fn says(why: Stop, has_account: bool) -> Text {
    let at = |key: &str, time: u64| Phrase::new(key).arg("when", format_modified(Some(time), &chrono::Local)).into();
    let key = match why {
        Stop::NotThere => "azdrive-openlink-stop-gone",
        Stop::Ended => "azdrive-openlink-stop-ended",
        Stop::Used => "azdrive-openlink-stop-used",
        Stop::Blocked => "azdrive-openlink-stop-blocked",
        Stop::Paused => "azdrive-openlink-stop-paused",
        Stop::NotYet { opens } => return at("azdrive-openlink-stop-early", opens.as_secs()),
        Stop::Expired { by: _ } => "azdrive-openlink-stop-expired",
        Stop::UsedUp => "azdrive-openlink-stop-used-up",
        Stop::TooManyDevices => "azdrive-openlink-stop-devices",
        Stop::EnoughForToday { wait: _ } => "azdrive-openlink-stop-today",
        Stop::SignIn if has_account => "azdrive-openlink-stop-sign-in",
        Stop::SignIn => "azdrive-openlink-stop-no-account",
        Stop::NotForYou => "azdrive-openlink-stop-others",
        Stop::AskFirst => "azdrive-openlink-stop-ask-first",
        // This is the app.
        Stop::AppOnly | Stop::Newer => "azdrive-openlink-stop-newer",
        Stop::TooManyTries { until } => return at("azdrive-openlink-stop-tries", until.as_secs()),
        Stop::TooManyTriesOfAll { until } => return at("azdrive-openlink-stop-tries-of-all", until.as_secs()),
        Stop::Closed => "azdrive-openlink-not-whole",
        Stop::NoMemory => "azdrive-openlink-stop-memory",
        Stop::NoConnection => "azdrive-openlink-stop-offline",
        Stop::Busy { wait: _ } => "azdrive-openlink-stop-busy",
        Stop::Odd => "azdrive-openlink-stop-odd",
    };
    Text::key(key)
}

extern "C" fn on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, event)) = data.downcast_ref::<Press>().map(|p| (p.app.clone(), p.event.clone())) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| press(info, app, s, event))
}

extern "C" fn on_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenMultiResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let paths: Vec<PathBuf> = picked.paths.as_slice().iter().map(|path| PathBuf::from(path.inner.as_str())).collect();
    with_state(&mut data, &mut info, |info, app, s| press(info, app, s, LinkEvent::Picked(paths)))
}

extern "C" fn on_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        if let Some(Popup::OpenLink(d)) = s.popup.as_mut() {
            // Typing starts no work.
            let _none = d.on(LinkEvent::Typed(state.get_text().as_str().to_string()));
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

#[cfg(test)]
#[path = "link_window_test.rs"]
mod link_window_test;
