//! Share on an encrypted drive: a link that anybody opens in a browser, and "My links", where the owner sees them
//! and stops them.
//!
//! The link names the page (`Settings::link_page`), where the sealed list of the files is and the key that opens it;
//! the page works in the browser of whoever opens it ([`azcloud_kit::page_links`], `libs/link-page`). Each link has a
//! key of the drive of its own, made for it by the token server: it only reads, signs the addresses here, and this
//! computer forgets it. Stop deletes the list, so that nobody opens the link any more, and takes the key back: then
//! the addresses that somebody kept end too, as soon as the storage hears of it. When the token server does not
//! answer, the link stays under "My links" until a second Stop.
//!
//! What a job came to belongs to the dialog that asked for it, by its number: a link that is made after its dialog was
//! closed is under "My links", and neither in another dialog nor in the clipboard.
//!
//! No address of the storage is signed for longer than seven days. A link that lasts longer names the token server, which
//! signs addresses of a quarter of an hour whenever the link is opened, for as long as the link's key is there
//! ([`Signs::Server`]).
//!
//! Before a link is handed out this computer looks at it as a browser would: the page answers, its policy lets it ask
//! the storage, and the storage lets the page read. Else there is no link, and the dialog says why.
//!
//! A drive that is a space on Azlin servers has the same dialog and another way behind it ([`crate::storage_links`]): no token server, no key of
//! a bucket, and Stop ends a link at once.
//!
//! On stdout, for scripts: `AZDRIVE_LINK_MADE <drive> <id> <files>`, `AZDRIVE_LINKS <drive> <count>`.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use azcloud_kit::{
    page_links::{self, open_key, LinkTicket, MyLink, Signs, Since, Wish, MAX_PRESIGNED_SECS, PASSWORD_MIN},
    HostKey, SharedKeyring, TokenServer,
};
use azul::{
    callbacks::{ButtonOnClickCallbackType, DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType},
    dom::{AttributeType, ClipboardContent, CopyAnswer},
    prelude::*,
    str::String as AzString,
    vec::StyledTextRunVec,
    widgets::{ButtonType, DropDown, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::{
    copying::trouble,
    l10n::{self, t, t_args, t_text, Arg, Phrase, Text},
};
use azul_storage::{
    cors,
    encrypted::{open_encrypted, EncryptedDrive},
    sharing::Presigner,
    transport::CallLimits,
    trust::{host_of_url, is_azlin_host, TrustClass},
    AutoEncrypted, Credentials, Drive, DriveError, HttpCall, Method, S3Config, S3Drive, Transport,
};
use azul_storage_azul::azul_transport::AzulTransport;
use zeroize::Zeroizing;

use crate::{
    accounts::SpacePlace,
    actions,
    browse::Entry,
    copying::Copied,
    ids,
    jobs::Job,
    l10n::{cloud_error_text, drive_error_text, token_error_text},
    periods, spawn,
    storage_links::{Done, Files, New, Shown, SpaceJob, SpaceOutcome, Wanted},
    ui_dialogs::{button, buttons, enter_presses, label, line, on_cancel_popup, text_line, typed_button},
    way::Way,
    with_state, DriveState, Popup, USER_AGENT,
};

/// How long a link works, as the dialog offers it: the words and the seconds. A year is what a key lasts.
const ENDS: [(&str, u64); 5] = [
    ("azdrive-weblink-hour", 3_600),
    ("azdrive-weblink-day", 86_400),
    ("azdrive-weblink-week", 7 * 86_400),
    ("azdrive-weblink-month", 30 * 86_400),
    ("azdrive-weblink-year", 365 * 86_400),
];
/// The one of a new form: seven days.
const PRESET: usize = 2;
/// How long the storage may take until it knows a new key.
const KEY_WAIT: Duration = Duration::from_secs(40);
const KEY_PAUSE: Duration = Duration::from_secs(2);
/// A second press on Stop that comes sooner belongs to the first: a double click is no answer to "Stop now?".
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

// ==== The dialog ====

/// The form for a new link.
pub(crate) struct Form {
    paths: Vec<String>,
    /// What the title calls them: the name of the one item.
    name: Option<String>,
    /// The place in [`ENDS`].
    ends: usize,
    password: Zeroizing<String>,
    /// The link, once it is made.
    made: Option<Row>,
    /// What the clipboard answered to that link; `None`: nothing yet.
    copied: Option<CopyAnswer>,
}

impl Default for Form {
    fn default() -> Form {
        Form { paths: Vec::new(), name: None, ends: PRESET, password: Zeroizing::default(), made: None, copied: None }
    }
}

pub(crate) enum View {
    New(Form),
    /// `None` until the drive answered.
    Mine(Option<Vec<Row>>),
}

/// A link as the dialog holds it.
pub(crate) enum Row {
    /// Into the bucket of a drive.
    Bucket(MyLink),
    /// Of a drive that is a space.
    Space(Shown),
}

impl Row {
    fn id(&self) -> String {
        match self {
            Row::Bucket(link) => link.id.clone(),
            Row::Space(link) => link.id.to_string(),
        }
    }

    /// What it is called.
    fn name(&self) -> String {
        match self {
            Row::Bucket(link) => name_of(link),
            Row::Space(link) => link.name(),
        }
    }

    fn facts(&self) -> Text {
        match self {
            Row::Bucket(link) => facts(link),
            Row::Space(link) => link.facts(),
        }
    }

    /// The address, when there is one to copy.
    fn address(&self, d: &Dialog) -> Option<Zeroizing<String>> {
        match self {
            Row::Bucket(link) => (!link.closing && d.leads_to_our_page(link)).then(|| link.url.clone()),
            Row::Space(link) => link.address.clone(),
        }
    }

    /// What the person has to know about it.
    fn note(&self, d: &Dialog) -> Option<&'static str> {
        match self {
            Row::Bucket(link) => match link.since {
                _ if !d.leads_to_our_page(link) => Some("azdrive-weblink-other-page"),
                _ if link.closing => Some("azdrive-weblink-closing"),
                Since::Same => None,
                Since::Changed => Some("azdrive-weblink-changed"),
                Since::Gone => Some("azdrive-weblink-gone"),
            },
            Row::Space(link) => link.note,
        }
    }

    fn may_stop(&self) -> bool {
        match self {
            Row::Bucket(_) => true,
            Row::Space(link) => link.may_stop,
        }
    }

    fn may_resume(&self) -> bool {
        match self {
            Row::Bucket(_) => false,
            Row::Space(link) => link.may_resume,
        }
    }
}

pub(crate) struct Dialog {
    /// Which one of this run of the app it is: what a job answers belongs to the dialog that asked.
    number: u64,
    pub(crate) drive_id: String,
    view: View,
    busy: bool,
    error: Text,
    /// The link whose Stop was pressed once (`""`: Stop all), and when: the second press ends it.
    asked: Option<(String, Instant)>,
    /// The page that opens the person's links ([`crate::model::Settings::link_page`]).
    page: String,
}

impl Dialog {
    fn new(number: u64, drive_id: &str, view: View) -> Dialog {
        let page = String::from(crate::model::LINK_PAGE);
        Dialog { number, drive_id: drive_id.to_string(), view, busy: false, error: Text::default(), asked: None, page }
    }

    /// Whether `link` leads to the page that opens the person's links. A record of a link does not say which member wrote it: with one that
    /// leads to `https://open-azlin.example`, "Copy link" put that address into the clipboard, and the person sent it to a customer (S0033).
    fn leads_to_our_page(&self, link: &MyLink) -> bool {
        let ours = cors::origin_of(&self.page);
        ours.is_some() && cors::origin_of(&link.url) == ours
    }
}

fn dialog(s: &mut DriveState) -> Option<&mut Dialog> {
    match s.popup.as_mut() {
        Some(Popup::Links(d)) => Some(d),
        _ => None,
    }
}

/// Whether Share makes such a link for the drive: an encrypted one, whose names the bucket does not know, or a space.
pub(crate) fn offered(slot: &crate::Slot) -> bool {
    match slot.entry.space() {
        None => crate::names_from_drive_index(slot),
        Some(_) => files_of(slot).is_some(),
    }
}

/// Where the pieces of the files of a space lie. `None`: the drive is not open.
fn files_of(_slot: &crate::Slot) -> Option<Box<dyn Files>> {
    // TODO(CONTENT-IN): from `slot.space`, one `SharedFile::of(name, &pointer, pieces)` for each file.
    None
}

/// Share, on an encrypted drive: the form for the selected items.
pub(crate) fn open_form(s: &mut DriveState) {
    let Some(drive_id) = s.current_drive_id() else { return };
    let items: Vec<&Entry> = s.selected_entries();
    let name = match items[..] {
        [one] => Some(one.name.clone()),
        _ => None,
    };
    let paths: Vec<String> = items.iter().map(|item| path_of(item)).collect();
    if paths.is_empty() {
        return;
    }
    s.popups_opened += 1;
    s.popup.open(Popup::Links(Box::new(Dialog::new(s.popups_opened, &drive_id, View::New(Form { paths, name, ..Form::default() })))));
}

/// The path of an item as a link takes it: a folder ends in `/`.
fn path_of(item: &Entry) -> String {
    if item.is_folder && !item.key.ends_with('/') {
        format!("{}/", item.key)
    } else {
        item.key.clone()
    }
}

/// "My links" of the drive.
pub(crate) fn open_mine(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    s.popups_opened += 1;
    let mut dialog = Dialog::new(s.popups_opened, drive_id, View::Mine(None));
    dialog.page.clone_from(&s.settings.link_page);
    s.popup.open(Popup::Links(Box::new(dialog)));
    start(info, app, s, Ask::List);
}

/// What was pressed.
enum Ask {
    Make { paths: Vec<String>, name: Option<String>, secs: u64, password: Option<Zeroizing<String>> },
    List,
    /// The link with this id, or every link of the drive.
    Stop(Option<String>),
    /// A paused link goes on.
    Resume(String),
}

/// Begins the work for the dialog; what stands in its way is shown there.
fn start(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, ask: Ask) {
    let Some((number, drive_id)) = dialog(s).map(|d| (d.number, d.drive_id.clone())) else { return };
    let job = job_of(s, number, &drive_id, ask);
    let Some(d) = dialog(s) else { return };
    match job {
        Ok(job) => {
            d.busy = true;
            d.error = Text::default();
            spawn(info, app, s, job);
        }
        Err(why) => d.error = why,
    }
}

fn job_of(s: &mut DriveState, dialog: u64, drive_id: &str, ask: Ask) -> Result<Job, Text> {
    let page = s.settings.link_page.clone();
    let not_open = || Text::key("azdrive-restore-open-first");
    let slot = s.slot_index(drive_id).map(|index| &s.slots[index]).ok_or_else(not_open)?;
    let Some((account, space)) = slot.entry.space() else {
        let at = at(s, dialog, drive_id)?;
        return Ok(Job::Links(match ask {
            Ask::Make { paths, name: _, secs, password } => LinkJob::Make { at, page, paths, secs, password },
            Ask::List => LinkJob::List { at },
            Ask::Stop(id) => LinkJob::Stop { at, id },
            // No link into a bucket is ever paused, so there is no such button.
            Ask::Resume(_) => return Err(not_open()),
        }));
    };
    let id = |id: &str| id.parse().map_err(|_| not_open());
    let wanted = match ask {
        Ask::Make { paths, name, secs, password } => {
            let title = name.unwrap_or_else(|| t_args("azdrive-weblink-files", &[("count", Arg::from(paths.len() as u64))]));
            Wanted::Make(New { paths, title, lasts: secs, password })
        }
        Ask::List => Wanted::List,
        Ask::Stop(link) => Wanted::Stop(link.as_deref().map(id).transpose()?),
        Ask::Resume(link) => Wanted::Resume(id(&link)?),
    };
    let place = SpacePlace { account: account.to_string(), space: space.to_string() };
    let files = files_of(slot).ok_or_else(not_open)?;
    Ok(Job::SpaceLinks(SpaceJob { dialog, drive_id: drive_id.to_string(), place, page, files, wanted }))
}

// ==== The work ====

/// The drive that a job works on.
pub(crate) struct At {
    /// The dialog that asked.
    dialog: u64,
    drive_id: String,
    auto: Arc<AutoEncrypted>,
    config: S3Config,
    azlin_id: String,
    token_url: String,
    keyring: SharedKeyring,
}

fn at(s: &mut DriveState, dialog: u64, drive_id: &str) -> Result<At, Text> {
    let auto = crate::encryption::auto_of(s, drive_id).ok_or_else(|| Text::key("azdrive-restore-open-first"))?;
    let fallback = s.token.url.clone();
    let index = s.slot_index(drive_id).ok_or_else(|| Text::key("azdrive-restore-open-first"))?;
    let entry = &s.slots[index].entry;
    let (azlin_id, token_url) =
        periods::azlin_drive(entry, fallback.as_deref()).ok_or_else(|| Text::key("azdrive-no-token-server"))?;
    let config = entry.s3_config().ok_or_else(|| Text::key("azdrive-no-token-server"))?;
    Ok(At { dialog, drive_id: drive_id.to_string(), auto, config, azlin_id, token_url, keyring: s.keyrings.user().clone() })
}

pub(crate) enum LinkJob {
    Make { at: At, page: String, paths: Vec<String>, secs: u64, password: Option<Zeroizing<String>> },
    List { at: At },
    /// The link with this id, or every link of the drive.
    Stop { at: At, id: Option<String> },
}

impl LinkJob {
    /// Whether a close that cut it off would leave something half done: a key without its link, a link without its
    /// key.
    pub(crate) const fn cuts_data(&self) -> bool {
        !matches!(self, LinkJob::List { .. })
    }
}

pub(crate) enum LinkOutcome {
    Made { dialog: u64, drive_id: String, result: Result<MyLink, Text> },
    /// The links there are now. `failed`: what could not be ended.
    Listed { dialog: u64, drive_id: String, result: Result<Vec<MyLink>, Text>, failed: Option<Text> },
}

/// What a job needs from outside: the token server, the storage, the page. The tests have one of their own.
pub(crate) trait World {
    /// A key of the drive that only reads.
    fn key(&self, days: u32) -> Result<HostKey, Text>;
    /// Ends a key. One that is gone is ended.
    fn end_key(&self, id: &str) -> Result<(), Text>;
    /// The ticket of the link with the sealed list `list` whose key is `key`, until `ends`.
    fn ticket(&self, key: &HostKey, list: &str, ends: u64) -> Result<LinkTicket, Text>;
    /// What signs addresses with a key.
    fn signer(&self, key: &HostKey) -> Result<Box<dyn Presigner>, Text>;
    /// What carries a request to `url` as a browser would send it: to the page, to the storage.
    fn outside(&self, url: &str) -> &dyn Transport;
    /// Waits a little. `false` when it has waited long enough.
    fn wait(&self, so_far: Duration) -> bool;
}

/// Whose host `url` is on: a transport of the one class refuses the hosts of the other. The page and the storage are
/// Azlin's, and the page may be one of your own.
pub(crate) fn class_of(url: &str) -> TrustClass {
    if host_of_url(url).is_some_and(|host| is_azlin_host(&host)) {
        TrustClass::Azlin
    } else {
        TrustClass::Foreign
    }
}

struct Azlin<'a> {
    at: &'a At,
    /// To the token server and the bucket of the drive: Azlin's, or those of its storage operator.
    way: Way,
    /// To the page of the links, when it is Azlin's.
    azlin: AzulTransport,
    foreign: AzulTransport,
}

impl<'a> Azlin<'a> {
    fn new(at: &'a At) -> Result<Azlin<'a>, Text> {
        let way = Way::to(&at.token_url, &at.keyring).map_err(|e| token_error_text(&e))?;
        Ok(Azlin { at, way, azlin: AzulTransport::azlin(USER_AGENT), foreign: AzulTransport::foreign(USER_AGENT) })
    }

    fn with_server<T>(&self, call: impl FnOnce(&TokenServer<'_>) -> azcloud_kit::CloudResult<T>) -> Result<T, Text> {
        let server = self.way.server().map_err(|e| token_error_text(&e))?;
        call(&server).map_err(|e| match e.token_code() {
            Some("too_many_keys") => Text::key("azdrive-weblink-err-many"),
            // A server from before such links has no route for them.
            Some("not_found") => Text::key("azdrive-weblink-err-long"),
            _ => cloud_error_text(&e),
        })
    }
}

impl World for Azlin<'_> {
    fn key(&self, days: u32) -> Result<HostKey, Text> {
        self.with_server(|server| self.at.keyring.create_link_key(server, &self.at.azlin_id, days))
    }

    fn end_key(&self, id: &str) -> Result<(), Text> {
        self.with_server(|server| match self.at.keyring.remove_key(server, &self.at.azlin_id, id) {
            Err(e) if e.token_code() == Some("no_such_key") => Ok(()),
            other => other,
        })
    }

    fn ticket(&self, key: &HostKey, list: &str, ends: u64) -> Result<LinkTicket, Text> {
        let link = (key.access_key_id.as_str(), list, ends);
        self.with_server(|server| self.at.keyring.create_link_ticket(server, &self.at.azlin_id, link))
    }

    fn signer(&self, key: &HostKey) -> Result<Box<dyn Presigner>, Text> {
        let credentials = Credentials::new(&key.access_key_id, &key.secret_access_key);
        // It signs and sends nothing.
        let drive = S3Drive::new(self.at.config.clone(), credentials, Box::new(self.way.transport().clone()));
        Ok(Box::new(drive.map_err(|e| drive_error_text(&e))?))
    }

    fn outside(&self, url: &str) -> &dyn Transport {
        match class_of(url) {
            TrustClass::Azlin => &self.azlin,
            _ => &self.foreign,
        }
    }

    fn wait(&self, so_far: Duration) -> bool {
        std::thread::sleep(KEY_PAUSE);
        so_far < KEY_WAIT
    }
}

/// The encrypted drive below the app's gate, opened with this device's key.
fn opened(auto: &AutoEncrypted) -> Result<EncryptedDrive<Arc<dyn Drive>>, Text> {
    let state = auto.decide().map_err(|e| drive_error_text(&e))?;
    let provider = auto.provider().filter(|_| state.has_drive_index());
    let provider = provider.ok_or_else(|| Text::key("azdrive-restore-open-first"))?;
    open_encrypted(Arc::clone(auto.bucket()), auto.keyring().as_ref(), auto.drive(), provider.as_ref())
        .map_err(|e| drive_error_text(&e))
}

/// Does the work, on a worker thread.
pub(crate) fn run(job: LinkJob) -> LinkOutcome {
    let world = |at: &At| -> Result<EncryptedDrive<Arc<dyn Drive>>, Text> { opened(&at.auto) };
    match job {
        LinkJob::Make { at, page, paths, secs, password } => {
            let result = world(&at)
                .and_then(|drive| make(&Azlin::new(&at)?, &drive, &page, &paths, secs, password.as_deref().map(String::as_str)));
            LinkOutcome::Made { dialog: at.dialog, drive_id: at.drive_id.clone(), result }
        }
        LinkJob::List { at } => {
            let result = world(&at).and_then(|drive| {
                sweep(&Azlin::new(&at)?, &drive);
                page_links::mine(&drive).map_err(|e| drive_error_text(&e))
            });
            LinkOutcome::Listed { dialog: at.dialog, drive_id: at.drive_id.clone(), result, failed: None }
        }
        LinkJob::Stop { at, id } => {
            let (result, failed) = match world(&at) {
                Ok(drive) => {
                    let failed = Azlin::new(&at).and_then(|azlin| stop(&azlin, &drive, id.as_deref())).err();
                    (page_links::mine(&drive).map_err(|e| drive_error_text(&e)), failed)
                }
                Err(why) => (Err(why), None),
            };
            LinkOutcome::Listed { dialog: at.dialog, drive_id: at.drive_id.clone(), result, failed }
        }
    }
}

/// Makes a link and looks at it as a browser would. When something fails there is no link and no key of it.
pub(crate) fn make<D: Drive>(
    world: &dyn World,
    drive: &EncryptedDrive<D>,
    page: &str,
    paths: &[String],
    secs: u64,
    password: Option<&str>,
) -> Result<MyLink, Text> {
    let origin = cors::origin_of(page).ok_or_else(|| page_says(page))?;
    let policies = page_answers(world.outside(page), page).map_err(|()| page_says(page))?;
    let page = Page { address: page, origin, policies };
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    if !page_links::fits(drive, &paths).map_err(|e| drive_error_text(&e))? {
        return Err(Phrase::new("azdrive-weblink-err-files").arg("count", page_links::FILES_MAX as u64).into());
    }
    // Each link has one of the few keys of the drive: those that no link needs any more make room.
    sweep(world, drive);
    // A server signs for no link that outlasts its key, by its own clock: a day more.
    let more = u64::from(secs > MAX_PRESIGNED_SECS);
    let days = u32::try_from(secs.div_ceil(86_400) + more).unwrap_or(u32::MAX).max(1);
    // Before the key is made, whose days begin then: it does not end before the link.
    let ends = actions::now_secs() + secs;
    let key = world.key(days)?;
    let id = &key.access_key_id;
    // Written down before anything else: whatever happens to this app now, the key does not stay for nothing.
    let key_ends = actions::now_secs() + u64::from(days) * 86_400;
    let note = page_links::promise(drive, id, key_ends).map_err(|e| drive_error_text(&e));
    let wish = Wish { paths: &paths, ends, password, signer: Some(id) };
    let made = note.as_ref().map_err(Clone::clone).and_then(|_| make_with(world, drive, &page, &wish, &key));
    // Nobody has the secret of a key without a link. When it cannot be taken back now, the note says so later.
    if made.is_ok() || world.end_key(id).is_ok() {
        if let Ok(note) = &note {
            let _ = page_links::stop(drive.inner(), note);
        }
    }
    made
}

/// The page that opens a link, as it answered.
struct Page<'a> {
    address: &'a str,
    origin: String,
    /// Its `Content-Security-Policy`, from the answer and from the page itself: a browser keeps both.
    policies: Vec<String>,
}

fn make_with<D: Drive>(
    world: &dyn World,
    drive: &EncryptedDrive<D>,
    page: &Page<'_>,
    wish: &Wish<'_>,
    key: &HostKey,
) -> Result<MyLink, Text> {
    let signer = world.signer(key)?;
    // What the server says is what the person hears, and not that the library got no ticket.
    let refused = std::cell::RefCell::new(None);
    let ticket = |list: &str| {
        world.ticket(key, list, wish.ends).map_err(|why| {
            *refused.borrow_mut() = Some(why);
            DriveError::Cancelled
        })
    };
    let long = wish.ends > actions::now_secs() + MAX_PRESIGNED_SECS;
    let signs = if long { Signs::Server(&ticket) } else { Signs::Storage(signer.as_ref()) };
    let made = page_links::make(drive, signs, page.address, wish);
    let made = made.map_err(|e| refused.take().unwrap_or_else(|| drive_error_text(&e)))?;
    let read = open_key(&made.url, wish.password).map_err(|e| drive_error_text(&e)).and_then(|(list, _)| {
        if !made.served {
            return reads(world, &list, page);
        }
        lets(page, &list)?;
        let list = page_links::list_of_server(world.outside(&list), &list, &page.origin).map_err(|e| drive_error_text(&e))?;
        reads(world, &list, page)
    });
    if let Err(why) = read {
        // What failed is what the person hears. A list that stays is one nobody has the link of.
        let _ = page_links::stop(drive.inner(), &made.id);
        return Err(why);
    }
    Ok(made)
}

fn page_says(page: &str) -> Text {
    Phrase::new("azdrive-weblink-err-page").arg("page", page).into()
}

/// The policies of the page, when it is there.
fn page_answers(outside: &dyn Transport, page: &str) -> Result<Vec<String>, ()> {
    let call = HttpCall {
        method: Method::Get,
        url: page.to_string(),
        headers: Vec::new(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::json(),
    };
    let reply = outside.send(&call).ok().filter(|reply| reply.is_success()).ok_or(())?;
    let body = String::from_utf8_lossy(&reply.body);
    let both = [reply.header("content-security-policy"), cors::policy_in(&body)];
    Ok(both.into_iter().flatten().map(ToString::to_string).collect())
}

/// Whether the page lets itself ask the host of `url`.
fn lets(page: &Page<'_>, url: &str) -> Result<(), Text> {
    if page.policies.iter().all(|policy| cors::policy_lets(Some(policy), url)) {
        Ok(())
    } else {
        Err(Phrase::new("azdrive-weblink-err-policy").arg("page", page.address).into())
    }
}

/// Whether the page may read what lies at `list`. The storage knows a new key after a moment.
fn reads(world: &dyn World, list: &str, page: &Page<'_>) -> Result<(), Text> {
    lets(page, list)?;
    let mut so_far = Duration::ZERO;
    loop {
        match cors::page_may_read(world.outside(list), list, &page.origin) {
            Ok(true) => return Ok(()),
            Ok(false) => return Err(Text::key("azdrive-weblink-err-read")),
            Err(e) => {
                let unknown = matches!(&e, DriveError::Service(why) if why.code == "InvalidAccessKeyId");
                if !unknown || !world.wait(so_far) {
                    return Err(drive_error_text(&e));
                }
                so_far += KEY_PAUSE;
            }
        }
    }
}

/// Ends one link, or all. First the list of each goes, so that nobody opens it any more; then its key. When the
/// token server does not answer, the link stays under "My links" to be stopped again, and the person hears why. Each
/// is ended by its id alone: what is wrong with one of them keeps no other from its end.
pub(crate) fn stop<D: Drive>(world: &dyn World, drive: &EncryptedDrive<D>, id: Option<&str>) -> Result<(), Text> {
    let bucket = drive.inner();
    let ids = match id {
        Some(id) => vec![id.to_string()],
        None => page_links::close_all(bucket).and_then(|()| page_links::ids(bucket)).map_err(|e| drive_error_text(&e))?,
    };
    let mut failed = None;
    for id in &ids {
        let ended = page_links::close(bucket, id)
            .and_then(|()| page_links::signer(drive, id))
            .map_err(|e| drive_error_text(&e))
            .and_then(|key| key.map_or(Ok(()), |key| world.end_key(&key)))
            .and_then(|()| page_links::stop(bucket, id).map_err(|e| drive_error_text(&e)));
        failed = failed.or(ended.err());
    }
    failed.map_or(Ok(()), Err)
}

/// Ends the keys that no link needs any more: a key works for whole days, and a drive has only so many. What does not
/// work now ends by itself.
fn sweep<D: Drive>(world: &dyn World, drive: &EncryptedDrive<D>) {
    for (key, id) in page_links::over(drive).unwrap_or_default() {
        if world.end_key(&key).is_ok() {
            let _ = page_links::stop(drive.inner(), &id);
        }
    }
}

/// What a job came to, into the dialog when it is still open.
pub(crate) fn finished(info: &mut CallbackInfo, s: &mut DriveState, outcome: LinkOutcome) {
    match outcome {
        LinkOutcome::Made { dialog: number, drive_id, result } => {
            if let Ok(made) = &result {
                println!("AZDRIVE_LINK_MADE {drive_id} {} {}", made.id, made.files);
            }
            if let Some(made) = made(s, number, &drive_id, result.map(Row::Bucket)) {
                copy(info, &made);
                s.copying.asked(Copied::NewLink(number));
            }
        }
        LinkOutcome::Listed { dialog: number, drive_id, result, failed } => {
            if let Ok(links) = &result {
                println!("AZDRIVE_LINKS {drive_id} {}", links.len());
            }
            listed(s, number, result.map(|links| links.into_iter().map(Row::Bucket).collect()), failed);
        }
    }
}

/// The same for a drive that is a space.
pub(crate) fn space_finished(info: &mut CallbackInfo, s: &mut DriveState, outcome: SpaceOutcome) {
    let SpaceOutcome { dialog: number, drive_id, done } = outcome;
    match done {
        Done::Made(result) => {
            if let Ok(made) = &result {
                println!("AZDRIVE_LINK_MADE {drive_id} {}", made.id);
            }
            if let Some(made) = made(s, number, &drive_id, result.map(Row::Space)) {
                copy(info, &made);
                s.copying.asked(Copied::NewLink(number));
            }
        }
        Done::Listed { links, failed } => {
            if let Ok(links) = &links {
                println!("AZDRIVE_LINKS {drive_id} {}", links.len());
            }
            listed(s, number, links.map(|links| links.into_iter().map(Row::Space).collect()), failed);
        }
    }
}

/// The links there are now, into the dialog `number`. `failed`: what could not be done.
fn listed(s: &mut DriveState, number: u64, result: Result<Vec<Row>, Text>, failed: Option<Text>) {
    let Some(d) = dialog(s).filter(|d| d.number == number) else {
        if let Some(why) = failed.or(result.err()) {
            s.error(why);
        }
        return;
    };
    (d.busy, d.asked) = (false, None);
    match result {
        Ok(links) => {
            d.view = View::Mine(Some(links));
            d.error = failed.unwrap_or_default();
        }
        Err(why) => d.error = why,
    }
}

/// The link into the dialog `number`, which asked for it. Answers what goes into the clipboard: nothing when that dialog
/// is closed, whatever is open now.
fn made(s: &mut DriveState, number: u64, drive_id: &str, result: Result<Row, Text>) -> Option<Zeroizing<String>> {
    match (result, dialog(s)) {
        (result, Some(d)) if d.number == number => {
            d.busy = false;
            let address = result.as_ref().ok().and_then(|made| made.address(d));
            match (result, &mut d.view) {
                (Ok(made), View::New(form)) => {
                    form.password = Zeroizing::default();
                    form.made = Some(made);
                    return address;
                }
                (Err(why), _) => d.error = why,
                (Ok(_), View::Mine(_)) => {}
            }
        }
        (Ok(made), open) => {
            let said = Phrase::new("azdrive-weblink-made").arg("name", made.name());
            if let Some(Dialog { view: View::Mine(Some(links)), .. }) = open.filter(|d| d.drive_id == drive_id) {
                links.insert(0, made);
            }
            s.success(said);
        }
        (Err(why), _) => s.error(why),
    }
    None
}

/// Puts a link into the clipboard. Its key is in it, so a clipboard history is asked not to keep it.
fn copy(info: &mut CallbackInfo, url: &str) {
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(url),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: true,
    });
}

/// The clipboard has answered a link of the dialog `number`: the dialog of a new link says it.
pub(crate) fn copy_answered(s: &mut DriveState, number: Option<u64>, answer: CopyAnswer) {
    if let Some(Dialog { view: View::New(form), .. }) = dialog(s).filter(|d| Some(d.number) == number) {
        form.copied = Some(answer);
    }
}

// ==== What it shows ====

const COLUMN: &str = "display: flex; flex-direction: column; min-width: 280px; max-width: 520px;";
const SMALL: &str = "font-size: 12px; opacity: 0.75;";

/// The dialog's title and content.
pub(crate) fn dialog_parts(d: &Dialog, app: &RefAny) -> (String, Dom) {
    let (title, mut rows, last) = match &d.view {
        View::New(form) => new_parts(d, form, app),
        View::Mine(links) => mine_parts(d, links.as_deref(), app),
    };
    if !d.error.is_empty() {
        rows.push(text_line(&d.error).with_css("color: system:danger;").with_id(ids::LINKS_ERROR));
    }
    rows.push(buttons(last));
    (title, Dom::create_div().with_id(ids::LINKS).with_css(COLUMN).with_children(DomVec::from(rows)))
}

type Parts = (String, Vec<Dom>, Vec<Dom>);

fn new_parts(d: &Dialog, form: &Form, app: &RefAny) -> Parts {
    let title = match &form.name {
        Some(name) => t_args("azdrive-weblink-title", &[("name", Arg::from(name.as_str()))]),
        None => t_args("azdrive-weblink-title-many", &[("count", Arg::from(form.paths.len() as u64))]),
    };
    let mut rows = Vec::new();
    let mut last = vec![button("azdrive-button-close", app, on_cancel_popup)];
    if let Some(made) = &form.made {
        let address = made.address(d);
        if let Some(address) = &address {
            if let Some(answer) = form.copied {
                rows.push(line(trouble(answer).unwrap_or("azdrive-weblink-copied")).with_id(ids::LINKS_COPIED));
            }
            rows.push(text_line(&Text::from(address.as_str())).with_css(
                "font-family: monospace; font-size: 12px; padding: 8px; max-height: 96px; overflow-y: auto; word-break: break-all; border: 1px solid system:separator; user-select: text;",
            ).with_id(ids::LINKS_URL));
        }
        rows.push(text_line(&made.facts()).with_css(SMALL));
        last.push(button("azdrive-weblink-mine", app, on_mine).with_id(ids::LINKS_MINE));
        last.extend(address.map(|address| copy_button(app, made, address, 0, ButtonType::Primary)));
        return (title, rows, last);
    }
    let ends: Vec<&str> = ENDS.iter().map(|(words, _)| *words).collect();
    rows.push(label("azdrive-weblink-ends"));
    rows.push(
        DropDown::create(l10n::labels(&ends))
            .with_selected(form.ends)
            .with_accessibility_name(l10n::label("azdrive-weblink-ends"))
            .with_on_choice_change(app.clone(), on_ends as DropDownOnChoiceChangeCallbackType)
            .dom()
            .with_id(ids::LINKS_ENDS),
    );
    let password = TextInput::create_password()
        .with_text(AzString::from(form.password.as_str()))
        .with_accessibility_name(l10n::label("azdrive-weblink-password"))
        .with_on_text_input(app.clone(), on_password as TextInputOnTextInputCallbackType);
    rows.push(label("azdrive-weblink-password"));
    rows.push(enter_presses(password, app.clone(), on_make).dom().with_id(ids::LINKS_PASSWORD));
    if d.busy {
        rows.push(line("azdrive-weblink-making"));
    } else {
        last.push(typed_button("azdrive-weblink-make", ButtonType::Primary, app, on_make).with_id(ids::LINKS_MAKE));
    }
    (title, rows, last)
}

/// How many files, until when, and whether there is a password.
fn facts(link: &MyLink) -> Text {
    let day = crate::browse::format_modified(Some(link.ends), &chrono::Local);
    let mut words = vec![
        t_args("azdrive-weblink-files", &[("count", Arg::from(link.files))]),
        t_args("azdrive-weblink-until", &[("date", Arg::from(day))]),
    ];
    if link.password {
        words.push(t("azdrive-weblink-with-password"));
    }
    Text::from(words.join(" · "))
}

/// What a link is called: the last part of its path, or of the first of them.
fn name_of(link: &MyLink) -> String {
    let first = link.paths.first().map_or("", |path| path.trim_end_matches('/'));
    let name = first.rsplit('/').next().unwrap_or(first).to_string();
    match link.paths.len() {
        0 | 1 => name,
        n => t_args("azdrive-weblink-and-more", &[("name", Arg::from(name)), ("count", Arg::from(n as u64 - 1))]),
    }
}

fn mine_parts(d: &Dialog, links: Option<&[Row]>, app: &RefAny) -> Parts {
    let mut rows = Vec::new();
    let mut last = vec![button("azdrive-button-close", app, on_cancel_popup)];
    match links {
        None if d.error.is_empty() => rows.push(line("azdrive-send-looking")),
        None => {}
        Some([]) => rows.push(line("azdrive-weblink-none").with_id(ids::LINKS_NONE)),
        Some(links) => {
            let list = links.iter().enumerate().map(|(at, link)| row(d, link, at, app)).collect::<Vec<_>>();
            rows.push(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: column; max-height: 360px; overflow-y: auto;")
                    .with_children(DomVec::from(list)),
            );
            if !d.busy && links.iter().any(Row::may_stop) {
                last.push(stop_button(d, "", "azdrive-weblink-stop-all", None, app).with_id(ids::LINKS_STOP_ALL));
            }
        }
    }
    (t("azdrive-weblink-mine"), rows, last)
}

fn row(d: &Dialog, link: &Row, at: usize, app: &RefAny) -> Dom {
    let name = link.name();
    let mut words = vec![
        Dom::create_span_with_text(AzString::from(name.as_str())).with_css("font-weight: bold;"),
        Dom::create_span_with_text(AzString::from(t_text(&link.facts()))).with_css(SMALL),
    ];
    words.extend(link.note(d).map(|key| Dom::create_span_with_text(l10n::label(key)).with_css("font-size: 12px;").with_id(AzString::from(format!("__azdrive_links_since_{at}")))));
    let mut cells = vec![Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
        .with_children(DomVec::from(words))];
    if !d.busy {
        cells.extend(link.address(d).map(|address| copy_button(app, link, address, at, ButtonType::Default)));
        if link.may_resume() {
            cells.push(resume_button(app, link).with_id(AzString::from(format!("__azdrive_links_resume_{at}"))));
        }
        if link.may_stop() {
            cells.push(stop_button(d, &link.id(), "azdrive-weblink-stop", Some(&name), app).with_id(AzString::from(format!("__azdrive_links_stop_{at}"))));
        }
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; padding: 8px 0px;")
        .with_children(DomVec::from(cells))
}

struct LinkRef {
    app: RefAny,
    /// The link, or empty for all.
    id: String,
    url: Zeroizing<String>,
}

fn resume_button(app: &RefAny, link: &Row) -> Dom {
    let data = RefAny::new(LinkRef { app: app.clone(), id: link.id(), url: Zeroizing::default() });
    Button::with_type(l10n::label("azdrive-weblink-resume"), ButtonType::Default)
        .with_on_click(data, on_resume as ButtonOnClickCallbackType)
        .dom()
        .with_css("margin-left: 6px; flex-shrink: 0;")
}

fn copy_button(app: &RefAny, link: &Row, url: Zeroizing<String>, at: usize, kind: ButtonType) -> Dom {
    let data = RefAny::new(LinkRef { app: app.clone(), id: link.id(), url });
    Button::with_type(l10n::label("azdrive-ribbon-copy-link"), kind)
        .with_on_click(data, on_copy as ButtonOnClickCallbackType)
        .dom()
        .with_css("margin-left: 6px; flex-shrink: 0;")
        .with_id(AzString::from(format!("__azdrive_links_copy_{at}")))
}

/// Stop, which asks once more. `name`: a screen reader says whose, where several rows have the same word.
fn stop_button(d: &Dialog, id: &str, words: &str, name: Option<&str>, app: &RefAny) -> Dom {
    let asked = d.asked.as_ref().is_some_and(|(asked, _)| asked == id);
    let data = RefAny::new(LinkRef { app: app.clone(), id: id.to_string(), url: Zeroizing::default() });
    let (words, kind) = if asked { ("azdrive-weblink-stop-sure", ButtonType::Danger) } else { (words, ButtonType::Default) };
    let dom = Button::with_type(l10n::label(words), kind)
        .with_on_click(data, on_stop as ButtonOnClickCallbackType)
        .dom()
        .with_css("margin-left: 6px; flex-shrink: 0;");
    match name {
        Some(name) => dom.with_attribute(AttributeType::AriaLabel(AzString::from(t_args(
            "azdrive-weblink-stop-named",
            &[("name", Arg::from(name))],
        )))),
        None => dom,
    }
}

/// The dialog of a scene: a picture, or a test of what it shows. Nothing in it is a link of anybody.
pub(crate) fn of_scene(
    share: Option<&str>,
    made: Option<&crate::scene::SceneLink>,
    mine: Option<&[crate::scene::SceneLink]>,
) -> Dialog {
    let link = |(at, one): (usize, &crate::scene::SceneLink)| MyLink {
        id: format!("{at:032x}"),
        url: Zeroizing::new(format!("{}#m=https%3A%2F%2Fs3.example.com%2F{at}&k={}", crate::model::LINK_PAGE, "0".repeat(64))),
        paths: vec![one.path.clone()],
        files: one.files,
        bytes: 0,
        made: 0,
        ends: one.ends,
        password: one.password,
        served: false,
        signer: None,
        closing: one.since == "closing",
        since: match one.since.as_str() {
            "changed" => Since::Changed,
            "gone" => Since::Gone,
            _ => Since::Same,
        },
    };
    let view = match mine {
        Some(mine) => View::Mine(Some(mine.iter().enumerate().map(link).map(Row::Bucket).collect())),
        None => {
            let path = share.unwrap_or_default();
            let name = path.trim_end_matches('/').rsplit('/').next().map(ToString::to_string);
            let made = made.map(|made| Row::Bucket(link((0, made))));
            let copied = made.as_ref().map(|_| CopyAnswer::Accepted);
            View::New(Form { paths: vec![path.to_string()], name, made, copied, ..Form::default() })
        }
    };
    Dialog::new(1, crate::HOME_ID, view)
}

// ==== What is pressed ====

extern "C" fn on_ends(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, &mut info, |_info, _app, s| {
        if let Some(Dialog { view: View::New(form), .. }) = dialog(s) {
            form.ends = index.min(ENDS.len() - 1);
        }
    })
}

extern "C" fn on_password(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        if let Some(Dialog { view: View::New(form), .. }) = dialog(&mut s) {
            form.password = Zeroizing::new(state.get_text().as_str().to_string());
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

/// "Create link".
extern "C" fn on_make(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(d) = dialog(s).filter(|d| !d.busy) else { return };
        let View::New(form) = &d.view else { return };
        let password = (!form.password.is_empty()).then(|| form.password.clone());
        if password.as_ref().is_some_and(|password| password.chars().count() < PASSWORD_MIN) {
            d.error = Phrase::new("azdrive-weblink-password-short").arg("count", PASSWORD_MIN as u64).into();
            return;
        }
        let (paths, name, secs) = (form.paths.clone(), form.name.clone(), ENDS[form.ends].1);
        start(info, app, s, Ask::Make { paths, name, secs, password });
    })
}

/// The address of the page, in the Options: the one of Azlin, or a page of your own.
pub(crate) fn page_setting(s: &DriveState, app: &RefAny) -> Dom {
    TextInput::create()
        .with_text(AzString::from(s.settings.link_page.as_str()))
        .with_accessibility_name(l10n::label("azdrive-options-link-page"))
        .with_on_text_input(app.clone(), on_page as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(ids::SETTING_LINK_PAGE)
}

extern "C" fn on_page(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let page = state.get_text().as_str().trim().to_string();
    let good = page.is_empty() || (cors::origin_of(&page).is_some() && !page.contains('#'));
    if good {
        let _ = with_state(&mut data, &mut info, |info, app, s| {
            // Empty: the page of Azlin again.
            s.settings.link_page = if page.is_empty() { crate::model::Settings::default().link_page } else { page };
            crate::save_settings(info, app, s);
        });
    }
    OnTextInputReturn { update: Update::DoNothing, valid: if good { TextInputValid::Yes } else { TextInputValid::No } }
}

/// "My links" after a link was made.
extern "C" fn on_mine(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(d) = dialog(s) else { return };
        d.view = View::Mine(None);
        start(info, app, s, Ask::List);
    })
}

/// "Resume" on a paused link.
extern "C" fn on_resume(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id)) = data.downcast_ref::<LinkRef>().map(|link| (link.app.clone(), link.id.clone())) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| {
        if dialog(s).is_some_and(|d| !d.busy) {
            start(info, app, s, Ask::Resume(id));
        }
    })
}

extern "C" fn on_copy(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, url)) = data.downcast_ref::<LinkRef>().map(|link| (link.app.clone(), link.url.clone())) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, _app, s| {
        copy(info, &url);
        let number = dialog(s).map(|d| d.number);
        s.copying.asked(Copied::Link(number));
    })
}

extern "C" fn on_stop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id)) = data.downcast_ref::<LinkRef>().map(|link| (link.app.clone(), link.id.clone())) else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| {
        let Some(d) = dialog(s).filter(|d| !d.busy) else { return };
        match &d.asked {
            Some((asked, when)) if *asked == id => {
                if when.elapsed() < DOUBLE_CLICK {
                    return;
                }
            }
            _ => {
                d.asked = Some((id, Instant::now()));
                return;
            }
        }
        let id = (!id.is_empty()).then_some(id);
        start(info, app, s, Ask::Stop(id));
    })
}

#[cfg(test)]
#[path = "links_test.rs"]
mod links_test;
