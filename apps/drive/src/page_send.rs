//! "Send to admin": a page goes to the admin who lets it on the servers, and the person sees what became of it.
//!
//! The page is a folder of this computer (it is packaged first, as "Package as website" does) or a `.sdt` file that was packaged here. The
//! admins are the ones whose signed card lies on a drive that is open (`azlin-page-approval`): the drive is what both people share. The
//! request is signed with the owner key, the key that signs the page, so the keyring is asked when the person presses Send and at no other
//! time. What was sent is kept in one small file beside the settings, with the admin's key: only that key's answer counts.
//!
//! On stdout, for scripts: `AZDRIVE_PAGE_SENT <number> <host> <version>`, `AZDRIVE_PAGE_STATE <number> <state>`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azlin_page_approval::{
    admin::Card,
    code_of,
    place,
    request::{self, MAX_NAME, MAX_NOTE},
    sent::{self, Sent, SentList, State},
    Refused,
};
use azlin_sdt::{filelock, pack::AZPROXY_VERSION, rng::OsRng};
use azul::{
    callbacks::{ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, DropDownOnChoiceChangeCallbackType, TextInputOnTextInputCallbackType},
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::{ButtonType, CheckBox, CheckBoxState, DropDown, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::{self, t, t_args, Arg, Phrase, Text};
use azul_storage::{ctl::Quiet, keyring::KeyringStore, Drive};

use crate::{
    actions,
    jobs::Job,
    page_deploy::{self, PageJob, PageOf},
    spawn,
    ui_dialogs::{button, buttons, label, line, on_cancel_popup, text_line, typed_button},
    with_state, DriveState, Popup,
};

/// The file of what was sent, beside the settings.
const SENT_KEY: &str = "drive/sent-pages.json";
/// The texts of the statements: beside the file of the site, or where `azproxy package` puts them for a repository. They are never in the page.
const STATEMENTS_FILE: &str = "statements.text.toml";

/// What goes to the admin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// A folder with an `azproxy.json`: packaged first.
    Folder(PathBuf),
    /// A page that is packaged.
    File(PathBuf),
}

impl Source {
    fn path(&self) -> &Path {
        match self {
            Source::Folder(path) | Source::File(path) => path,
        }
    }

    fn name(&self) -> String {
        self.path().file_name().map_or_else(String::new, |name| name.to_string_lossy().to_string())
    }

    /// The texts of the statements, when there are some.
    fn statements(&self) -> Option<PathBuf> {
        let path = self.path();
        let inside = matches!(self, Source::Folder(_)).then(|| path.join(STATEMENTS_FILE));
        let beside = path.parent().map(|parent| [parent.join(STATEMENTS_FILE), parent.join("relay").join(STATEMENTS_FILE)]);
        inside.into_iter().chain(beside.into_iter().flatten()).find(|file| file.is_file())
    }
}

/// Whether this person has sent a page to the key of an admin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Met {
    Before,
    /// Everyone who may write to a drive can put a card there that says "Anna (admin)". The person compares the code with the admin first.
    Never,
}

/// An admin who takes pages, and the drive where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AdminAt {
    drive: String,
    drive_name: String,
    card: Card,
    met: Met,
}

/// The form.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Form {
    source: Option<Source>,
    /// `None` while the drives are looked at.
    admins: Option<Vec<AdminAt>>,
    chosen: usize,
    /// The code of the chosen admin is the one that the admin said.
    compared: bool,
    name: String,
    note: String,
    /// The place in [`request::DAYS`].
    days: usize,
    error: Text,
    busy: bool,
}

impl Form {
    /// What is missing before the page can go to `admin`: the key of the words.
    fn lacks(&self, admin: &AdminAt) -> Option<&'static str> {
        if azlin_page_approval::plain(&self.name, MAX_NAME).is_empty() {
            Some("azdrive-send-err-name")
        } else if admin.met == Met::Never && !self.compared {
            Some("azdrive-send-err-code")
        } else {
            None
        }
    }
}

/// What was sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Outbox {
    list: Vec<Sent>,
    code: String,
    busy: bool,
    error: Text,
}

/// The dialog.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Dialog {
    Form(Form),
    Sent(Outbox),
}

/// Whether a file is a page by its name.
pub(crate) fn is_page(name: &str) -> bool {
    name.len() > 4 && name.to_ascii_lowercase().ends_with(".sdt")
}

/// What "Send to admin" sends now: the selected `.sdt` file, else the folder that "Package as website" takes.
///
/// # Errors
///
/// The key of the words that say why not.
pub(crate) fn source(s: &DriveState) -> Result<Source, &'static str> {
    let selected = s.single_selected().filter(|entry| s.selection.len() == 1 && !entry.is_folder);
    match selected {
        Some(entry) if is_page(&entry.name) => {
            let index = s.current_drive().ok_or("azdrive-why-open-folder")?;
            s.local_dir(index, &entry.key).map(Source::File).ok_or("azdrive-why-page-local")
        }
        Some(_) => Err("azdrive-why-send-page"),
        None => actions::page_source(s).map(|(folder, _)| Source::Folder(folder)),
    }
}

/// The item of a menu, or [`source`].
fn source_of(s: &DriveState, of: &PageOf) -> Result<Source, &'static str> {
    match of {
        PageOf::Shown => source(s),
        PageOf::Item { path, .. } if path.is_file() => Ok(Source::File(path.clone())),
        PageOf::Item { .. } => actions::page_folder(s, of).map(|(folder, _)| Source::Folder(folder)),
    }
}

// ---- the work ----

/// A drive that is looked at.
#[derive(Clone)]
pub(crate) struct Shared {
    id: String,
    name: String,
    drive: Arc<dyn Drive>,
}

/// What is sent, from the form.
pub(crate) struct Letter {
    to: Shared,
    card: Card,
    source: Source,
    home: PathBuf,
    name: String,
    note: String,
    days: u64,
}

/// One step on a worker thread. `file` is the list of what was sent.
pub(crate) enum Work {
    Admins { drives: Vec<Shared>, file: PathBuf, now: u64 },
    Send { letter: Box<Letter>, file: PathBuf, now: u64 },
    Look { drives: Vec<Shared>, file: PathBuf, now: u64 },
    Withdraw { id: String, drives: Vec<Shared>, home: PathBuf, file: PathBuf },
}

impl Work {
    /// Whether the step signs with the owner key.
    pub(crate) const fn signs(&self) -> bool {
        matches!(self, Work::Send { .. } | Work::Withdraw { .. })
    }
}

/// What a step found.
#[derive(Debug)]
pub(crate) enum Done {
    Admins { admins: Vec<AdminAt>, name: String },
    Sent(Result<(Sent, SentList), Text>),
    Looked(Result<SentList, Text>),
    Withdrawn(Result<SentList, Text>),
}

/// The words for a refusal.
fn words(refused: &Refused) -> Text {
    let key = match refused.code {
        "drive" => "azdrive-send-err-drive",
        "other-key" => "azdrive-send-err-other-key",
        "name" => "azdrive-send-err-name",
        "statements" => "azdrive-send-err-statements",
        "answered" => "azdrive-send-err-answered",
        "package" => "azdrive-send-err-package",
        _ => "azdrive-send-err-other",
    };
    Phrase::new(key).arg("detail", refused.detail.as_str()).into()
}

/// Reads the list, changes it and writes it back, one program at a time.
fn change<T>(file: &Path, edit: impl FnOnce(&mut SentList) -> Result<T, Text>) -> Result<(T, SentList), Text> {
    let failed = |detail: String| words(&Refused::new("disk", detail));
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|error| failed(format!("{}: {error}", folder.display())))?;
    }
    let _held = filelock::hold(&filelock::beside(file)).map_err(|error| failed(error.detail))?;
    let mut list = SentList::load(file).map_err(|refused| words(&refused))?;
    let before = list.clone();
    let value = edit(&mut list)?;
    if list != before {
        list.save(file).map_err(|refused| words(&refused))?;
    }
    Ok((value, list))
}

/// Does one step. `owner` is the keyring of the owner key.
pub(crate) fn run(work: Work, owner: &dyn KeyringStore) -> Done {
    match work {
        Work::Admins { drives, file, now } => {
            // drop: a list that cannot be read is said when the page is sent; until then every admin is a new one
            let sent = SentList::load(&file).unwrap_or_default();
            let met = |card: &Card| if sent.list.iter().any(|sent| sent.admin == card.id) { Met::Before } else { Met::Never };
            let mut admins = Vec::new();
            for shared in &drives {
                // a drive that does not answer has no admins to offer; the others have
                let cards = place::admins(shared.drive.as_ref(), now).unwrap_or_default();
                admins.extend(cards.into_iter().map(|card| AdminAt { drive: shared.id.clone(), drive_name: shared.name.clone(), met: met(&card), card }));
            }
            // the first one is chosen when the form opens
            admins.sort_by_key(|at| match at.met {
                Met::Before => 0,
                Met::Never => 1,
            });
            Done::Admins { admins, name: sent.name }
        }
        Work::Send { letter, file, now } => Done::Sent(send(&letter, &file, owner, now)),
        Work::Look { drives, file, now } => Done::Looked(look(&drives, &file, now)),
        Work::Withdraw { id, drives, home, file } => Done::Withdrawn(withdraw(&id, &drives, &home, &file, owner)),
    }
}

fn send(letter: &Letter, file: &Path, owner: &dyn KeyringStore, now: u64) -> Result<(Sent, SentList), Text> {
    let page = match &letter.source {
        Source::File(path) => path.clone(),
        Source::Folder(folder) => {
            let out = folder.with_file_name(format!("{}.sdt", letter.source.name()));
            page_deploy::package_folder(&letter.home, folder, &out, owner, now, &mut OsRng)?;
            out
        }
    };
    let keys = page_deploy::owner_keys(&letter.home, owner, &mut OsRng)?;
    let statements = letter.source.statements();
    let ask = sent::Ask { page: &page, statements: statements.as_deref(), admin: &letter.card, name: &letter.name, note: &letter.note, days: letter.days, now };
    let sent = sent::send(letter.to.drive.as_ref(), &letter.to.id, &keys, &ask, AZPROXY_VERSION, &mut OsRng, &Quiet).map_err(|refused| words(&refused))?;
    let (sent, list) = change(file, |list| {
        list.name = azlin_page_approval::plain(&letter.name, MAX_NAME);
        list.code = code_of(&keys.publisher());
        list.add(sent.clone());
        Ok(sent)
    })?;
    Ok((sent, list))
}

fn look(drives: &[Shared], file: &Path, now: u64) -> Result<SentList, Text> {
    change(file, |list| {
        for sent in &mut list.list {
            if let Some(shared) = drives.iter().find(|shared| shared.id == sent.drive) {
                // a drive that does not answer leaves the state as it was
                let _ = sent.refresh(shared.drive.as_ref(), now);
            }
        }
        Ok(())
    })
    .map(|((), list)| list)
}

fn withdraw(id: &str, drives: &[Shared], home: &Path, file: &Path, owner: &dyn KeyringStore) -> Result<SentList, Text> {
    let keys = page_deploy::owner_keys(home, owner, &mut OsRng)?;
    change(file, |list| {
        let Some(sent) = list.get_mut(id) else { return Ok(()) };
        let shared = drives.iter().find(|shared| shared.id == sent.drive).ok_or_else(|| Text::key("azdrive-send-err-drive-closed"))?;
        sent.withdraw(shared.drive.as_ref(), &keys, &mut OsRng).map_err(|refused| words(&refused))
    })
    .map(|((), list)| list)
}

// ---- the window ----

/// The drives both people can share: the folders of this computer, and the cloud drives that are open. No drive is unlocked for it.
fn shared(s: &mut DriveState) -> Vec<Shared> {
    let mut drives = Vec::new();
    for index in 0..s.slots.len().min(page_deploy::DRIVES_MAX) {
        if s.slots[index].read_only() {
            continue;
        }
        let drive = if s.slots[index].drive.is_none() && s.local_root(index).is_some() { crate::open_slot(s, index) } else { s.slots[index].drive.clone() };
        if let Some(drive) = drive {
            drives.push(Shared { id: s.slots[index].entry.id.clone(), name: s.slots[index].entry.name.clone(), drive });
        }
    }
    drives
}

fn list_file(s: &DriveState) -> Option<PathBuf> {
    s.settings_drive.as_ref().map(|drive| drive.root().join(SENT_KEY))
}

fn start(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, work: Work) {
    spawn(info, app, s, Job::Page(PageJob::Send(Box::new(work))));
}

/// "Send to admin": the form, and the look for the admins.
pub(crate) fn open_form(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, of: &PageOf) {
    let source = match source_of(s, of) {
        Ok(source) => source,
        Err(why) => {
            s.warn(Text::key(why));
            return;
        }
    };
    let Some(file) = list_file(s) else { return };
    s.popups_opened += 1;
    s.popup.open(Popup::PageSend(Box::new(Dialog::Form(Form { source: Some(source), days: 1, ..Form::default() }))));
    let work = Work::Admins { drives: shared(s), file, now: actions::now_secs() };
    start(info, app, s, work);
}

/// "Sent websites": what became of them.
pub(crate) fn open_sent(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    s.popups_opened += 1;
    s.popup.open(Popup::PageSend(Box::new(Dialog::Sent(Outbox { busy: true, ..Outbox::default() }))));
    look_again(info, app, s);
}

fn look_again(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(file) = list_file(s) else { return };
    let work = Work::Look { drives: shared(s), file, now: actions::now_secs() };
    start(info, app, s, work);
}

const fn state_word(state: &State) -> &'static str {
    match state {
        State::Waiting => "waiting",
        State::Approved { .. } => "approved",
        State::Refused { .. } => "refused",
        State::Withdrawn => "withdrawn",
        State::Expired => "expired",
    }
}

/// Puts what a step found into the dialog. Whether files of the open folder may have changed.
pub(crate) fn done(s: &mut DriveState, done: Done) -> bool {
    let Some(Popup::PageSend(dialog)) = s.popup.as_mut() else {
        // the dialog was closed while the page went out: the person is told all the same
        if let Done::Sent(result) = done {
            match result {
                Ok((sent, _)) => {
                    println!("AZDRIVE_PAGE_SENT {} {} {}", sent.id, sent.host, sent.version);
                    s.success(Phrase::new("azdrive-send-done").arg("name", sent.admin_name));
                }
                Err(why) => s.error(why),
            }
            return true;
        }
        return false;
    };
    let (result, sent) = match done {
        Done::Admins { admins, name } => {
            if let Dialog::Form(form) = dialog.as_mut() {
                form.admins = Some(admins);
                if form.name.is_empty() {
                    form.name = name;
                }
            }
            return false;
        }
        Done::Sent(Ok((sent, list))) => {
            println!("AZDRIVE_PAGE_SENT {} {} {}", sent.id, sent.host, sent.version);
            (Ok(list), true)
        }
        Done::Sent(Err(why)) => {
            if let Dialog::Form(form) = dialog.as_mut() {
                form.busy = false;
                form.error = why;
            }
            // the folder may have been packaged before the send failed
            return true;
        }
        Done::Looked(result) | Done::Withdrawn(result) => (result, false),
    };
    match result {
        Ok(list) => {
            for sent in &list.list {
                println!("AZDRIVE_PAGE_STATE {} {}", sent.id, state_word(&sent.state));
            }
            **dialog = Dialog::Sent(Outbox { list: list.list, code: list.code, busy: false, error: Text::default() });
        }
        Err(why) => {
            if let Dialog::Sent(outbox) = dialog.as_mut() {
                outbox.busy = false;
                outbox.error = why;
            }
        }
    }
    sent
}

fn form_mut(s: &mut DriveState) -> Option<&mut Form> {
    match s.popup.as_mut() {
        Some(Popup::PageSend(dialog)) => match dialog.as_mut() {
            Dialog::Form(form) => Some(form),
            Dialog::Sent(_) => None,
        },
        _ => None,
    }
}

/// Send was pressed.
extern "C" fn on_send(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let (Some(home), Some(file)) = (page_deploy::azproxy_home(), list_file(s)) else { return };
        let drives = shared(s);
        let Some(form) = form_mut(s).filter(|form| !form.busy) else { return };
        let Some(source) = form.source.clone() else { return };
        let Some(admin) = form.admins.as_ref().and_then(|admins| admins.get(form.chosen)).cloned() else { return };
        if let Some(why) = form.lacks(&admin) {
            form.error = Text::key(why);
            return;
        }
        let Some(to) = drives.into_iter().find(|shared| shared.id == admin.drive) else {
            form.error = Text::key("azdrive-send-err-drive-closed");
            return;
        };
        form.busy = true;
        form.error = Text::default();
        let letter = Letter { to, card: admin.card, source, home, name: form.name.clone(), note: form.note.clone(), days: request::DAYS[form.days.min(request::DAYS.len() - 1)] };
        start(info, app, s, Work::Send { letter: Box::new(letter), file, now: actions::now_secs() });
    })
}

/// "Check now" in the list.
extern "C" fn on_look(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        if let Some(Popup::PageSend(dialog)) = s.popup.as_mut() {
            if let Dialog::Sent(outbox) = dialog.as_mut() {
                outbox.busy = true;
            }
        }
        look_again(info, app, s);
    })
}

/// What Withdraw of one row is about.
struct RowRef {
    app: RefAny,
    id: String,
}

extern "C" fn on_withdraw(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, id)) = data.downcast_ref::<RowRef>().map(|row| (row.app.clone(), row.id.clone())) else { return Update::DoNothing };
    with_state(&mut app, &mut info, |info, app, s| {
        let (Some(home), Some(file)) = (page_deploy::azproxy_home(), list_file(s)) else { return };
        if let Some(Popup::PageSend(dialog)) = s.popup.as_mut() {
            if let Dialog::Sent(outbox) = dialog.as_mut() {
                outbox.busy = true;
            }
        }
        let work = Work::Withdraw { id, drives: shared(s), home, file };
        start(info, app, s, work);
    })
}

/// Which text a field of the form is.
#[derive(Clone, Copy)]
enum Field {
    Name,
    Note,
}

struct FieldRef {
    app: RefAny,
    field: Field,
}

extern "C" fn on_text(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let keep = OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes };
    let Some((mut app, field)) = data.downcast_ref::<FieldRef>().map(|field| (field.app.clone(), field.field)) else { return keep };
    if let Some(mut s) = app.downcast_mut::<DriveState>() {
        if let Some(form) = form_mut(&mut s) {
            let (slot, max) = match field {
                Field::Name => (&mut form.name, MAX_NAME),
                Field::Note => (&mut form.note, MAX_NOTE),
            };
            *slot = state.get_text().as_str().chars().take(max).collect();
        }
    }
    keep
}

extern "C" fn on_admin(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, &mut info, |_, _, s| {
        if let Some(form) = form_mut(s) {
            (form.chosen, form.compared) = (index, false);
        }
    })
}

extern "C" fn on_compared(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    with_state(&mut data, &mut info, |_, _, s| {
        if let Some(form) = form_mut(s) {
            form.compared = state.checked;
        }
    })
}

extern "C" fn on_days(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, &mut info, |_, _, s| {
        if let Some(form) = form_mut(s) {
            form.days = index;
        }
    })
}

// ---- what it shows ----

const COLUMN: &str = "display: flex; flex-direction: column; min-width: 300px; max-width: 460px;";

fn field(app: &RefAny, which: Field, name: &str, value: &str, id: &'static str) -> Vec<Dom> {
    let input = TextInput::create()
        .with_text(AzString::from(value))
        .with_accessibility_name(l10n::label(name))
        .with_on_text_input(RefAny::new(FieldRef { app: app.clone(), field: which }), on_text as TextInputOnTextInputCallbackType)
        .dom()
        .with_id(AzString::from(id));
    vec![label(name), input]
}

fn choice(app: &RefAny, name: &str, choices: Vec<AzString>, selected: usize, id: &'static str, chosen: DropDownOnChoiceChangeCallbackType) -> Vec<Dom> {
    let choice = DropDown::create(StringVec::from(choices)).with_selected(selected).with_accessibility_name(l10n::label(name)).with_on_choice_change(app.clone(), chosen).dom().with_id(AzString::from(id));
    vec![label(name), choice]
}

/// "The admin told me this code", for a key that this person has sent nothing to yet.
fn compared_row(app: &RefAny, on: bool) -> Dom {
    let check = CheckBox::create(on)
        .with_accessibility_name(l10n::label("azdrive-send-code-compared"))
        .with_on_toggle(app.clone(), on_compared as CheckBoxOnToggleCallbackType)
        .dom()
        .with_id(AzString::from("__azdrive_send_compared"));
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; padding: 4px 0px;")
        .with_child(check)
        .with_child(line("azdrive-send-code-compared").with_css("margin-left: 8px;"))
}

/// The title and the content of the dialog.
pub(crate) fn dialog_parts(dialog: &Dialog, app: &RefAny) -> (String, Dom) {
    match dialog {
        Dialog::Form(form) => (t("azdrive-send-title"), form_parts(form, app)),
        Dialog::Sent(outbox) => (t("azdrive-sent-title"), sent_parts(outbox, app)),
    }
}

fn form_parts(form: &Form, app: &RefAny) -> Dom {
    let mut rows = vec![text_line(&Text::from(form.source.as_ref().map(Source::name).unwrap_or_default())).with_css("font-weight: bold;")];
    if let Some(texts) = form.source.as_ref().and_then(Source::statements) {
        rows.push(text_line(&Phrase::new("azdrive-send-statements").arg("file", texts.display().to_string()).into()).with_css("font-size: 12px; opacity: 0.75;").with_id(AzString::from("__azdrive_send_statements")));
    }
    let admins = form.admins.as_deref().unwrap_or_default();
    match &form.admins {
        None => rows.push(line("azdrive-send-looking")),
        Some(admins) if admins.is_empty() => rows.push(line("azdrive-send-no-admin").with_id(AzString::from("__azdrive_send_no_admin"))),
        Some(admins) => {
            let names = admins.iter().map(|at| AzString::from(format!("{} ({})", at.card.name, at.drive_name))).collect();
            rows.extend(choice(app, "azdrive-send-admin", names, form.chosen.min(admins.len() - 1), "__azdrive_send_admin", on_admin as DropDownOnChoiceChangeCallbackType));
            if let Some(at) = admins.get(form.chosen) {
                rows.push(text_line(&Phrase::new("azdrive-send-admin-code").arg("code", at.card.code()).into()).with_css("font-size: 12px; opacity: 0.75;"));
                if at.met == Met::Never {
                    rows.push(compared_row(app, form.compared));
                }
            }
            rows.extend(field(app, Field::Name, "azdrive-send-name", &form.name, "__azdrive_send_name"));
            rows.extend(field(app, Field::Note, "azdrive-send-message", &form.note, "__azdrive_send_note"));
            let days = request::DAYS.iter().map(|days| AzString::from(t_args("azdrive-send-days", &[("count", Arg::from(*days))]))).collect();
            rows.extend(choice(app, "azdrive-send-expires", days, form.days, "__azdrive_send_days", on_days as DropDownOnChoiceChangeCallbackType));
        }
    }
    if form.busy {
        rows.push(line("azdrive-send-sending"));
    }
    if !form.error.is_empty() {
        rows.push(text_line(&form.error).with_css("color: system:danger;").with_id(AzString::from("__azdrive_send_error")));
    }
    // with no admin to send to there is nothing to cancel
    let leave = if form.admins.is_some() && admins.is_empty() { "azdrive-button-close" } else { "kit-button-cancel" };
    let mut row = vec![button(leave, app, on_cancel_popup)];
    if !admins.is_empty() && !form.busy {
        row.push(typed_button("azdrive-send-go", ButtonType::Primary, app, on_send).with_id(AzString::from("__azdrive_send_go")));
    }
    rows.push(buttons(row));
    Dom::create_div().with_id(AzString::from("__azdrive_send")).with_css(COLUMN).with_children(DomVec::from(rows))
}

fn day(at: u64) -> String {
    crate::browse::format_modified(Some(at), &chrono::Local)
}

/// What became of one request, in words.
fn state_text(sent: &Sent) -> String {
    let admin = |by: &str| Arg::from(if by.is_empty() { sent.admin_name.clone() } else { by.to_string() });
    match &sent.state {
        State::Waiting => t_args("azdrive-sent-waiting", &[("name", admin("")), ("date", Arg::from(day(sent.until)))]),
        State::Approved { by, at, later: false } => t_args("azdrive-sent-approved", &[("name", admin(by)), ("date", Arg::from(day(*at)))]),
        State::Approved { by, at, later: true } => t_args("azdrive-sent-approved-later", &[("name", admin(by)), ("date", Arg::from(day(*at)))]),
        State::Refused { by, at, reason } => t_args("azdrive-sent-refused", &[("name", admin(by)), ("date", Arg::from(day(*at))), ("reason", Arg::from(reason.as_str()))]),
        State::Withdrawn => t("azdrive-sent-withdrawn"),
        State::Expired => t("azdrive-sent-expired"),
    }
}

const fn state_colour(state: &State) -> &'static str {
    match state {
        State::Waiting => "#d9a400",
        State::Approved { .. } => "#2e9e4f",
        State::Refused { .. } => "#d03a3a",
        State::Withdrawn | State::Expired => "#9a9a9a",
    }
}

fn sent_row(sent: &Sent, at: usize, busy: bool, app: &RefAny) -> Dom {
    let dot = Dom::create_div().with_css(format!("width: 10px; height: 10px; min-width: 10px; margin-top: 5px; margin-right: 10px; border-radius: 5px; background: {};", state_colour(&sent.state)));
    let head = t_args("azdrive-sent-head", &[("host", Arg::from(sent.host.as_str())), ("version", Arg::from(sent.version))]);
    let mut words = vec![
        Dom::create_span_with_text(AzString::from(head)).with_css("font-weight: bold;"),
        Dom::create_span_with_text(AzString::from(state_text(sent))).with_css("font-size: 12px;").with_id(AzString::from(format!("__azdrive_sent_state_{at}"))),
    ];
    if !sent.note.is_empty() {
        words.push(Dom::create_span_with_text(AzString::from(sent.note.as_str())).with_css("font-size: 12px; opacity: 0.75;"));
    }
    let mut cells = vec![dot, Dom::create_div().with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;").with_children(DomVec::from(words))];
    if sent.state == State::Waiting && !busy {
        let row = RefAny::new(RowRef { app: app.clone(), id: sent.id.clone() });
        cells.push(
            Button::create(l10n::label("azdrive-sent-withdraw"))
                .with_on_click(row, on_withdraw as ButtonOnClickCallbackType)
                .dom()
                .with_css("margin-left: 6px; flex-shrink: 0;")
                .with_id(AzString::from(format!("__azdrive_sent_withdraw_{at}"))),
        );
    }
    Dom::create_div().with_css("display: flex; flex-direction: row; align-items: flex-start; padding: 8px 0px;").with_children(DomVec::from(cells))
}

fn sent_parts(outbox: &Outbox, app: &RefAny) -> Dom {
    let mut rows = Vec::new();
    if !outbox.code.is_empty() {
        rows.push(text_line(&Phrase::new("azdrive-sent-code").arg("code", outbox.code.as_str()).into()).with_id(AzString::from("__azdrive_sent_code")));
    }
    if outbox.list.is_empty() {
        rows.push(line(if outbox.busy { "azdrive-send-looking" } else { "azdrive-sent-none" }));
    }
    let list: Vec<Dom> = outbox.list.iter().enumerate().map(|(at, sent)| sent_row(sent, at, outbox.busy, app)).collect();
    rows.push(Dom::create_div().with_css("display: flex; flex-direction: column; max-height: 360px; overflow-y: auto;").with_children(DomVec::from(list)));
    if !outbox.error.is_empty() {
        rows.push(text_line(&outbox.error).with_css("color: system:danger;"));
    }
    let mut row = vec![button("azdrive-button-close", app, on_cancel_popup)];
    if !outbox.busy {
        row.push(typed_button("azdrive-sent-check", ButtonType::Default, app, on_look).with_id(AzString::from("__azdrive_sent_check")));
    }
    rows.push(buttons(row));
    Dom::create_div().with_id(AzString::from("__azdrive_sent")).with_css(COLUMN).with_children(DomVec::from(rows))
}

#[cfg(test)]
#[path = "page_send_test.rs"]
mod page_send_test;
