//! "New from template": a menu with the templates that are used most, and "More templates", one window with the whole list
//! ([`azlin_sdt::starters`]), a name, and "Create". Whoever chose a template in the menu is asked for the name alone. The folder is made in the
//! open folder, or inside the folder that was right-clicked.
//!
//! The list, its order, its groups and the files are the shared table's: a row that is added there shows up here by itself. A WordPress comes
//! from its makers ([`azlin_sdt::parts`]): the files are compared with their checksums before anything is made. Nothing else asks the network.
//!
//! On stdout, for scripts: `AZDRIVE_WEBSITE <id> <key>` for a folder that was made.

use std::collections::HashSet;

use azlin_sdt::{
    parts::{self, Known, Part},
    framework::Framework,
    starters::{self, Group, MadeWith, Starter, STARTERS},
    SdtError,
};
use azul::{
    callbacks::{ButtonOnClickCallbackType, TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType},
    dom::{DomId, DomNodeId, ScrollIntoViewOptions, VirtualKeyCode},
    prelude::*,
    str::String as AzString,
    widgets::{ButtonType, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::{self, t, t_args, Arg, Phrase, Text};
use azul_storage::{CallLimits, Drive, DriveError, HttpCall, ListRequest, Method, Precondition, Transport};

use crate::{
    browse::Place,
    fileops, hot_row, key,
    l10n::drive_error_text,
    look,
    jobs::Job,
    open_slot,
    page_deploy::PageJob,
    spawn,
    ui_dialogs::{button, buttons, enter_presses, is_enter, label, line, on_cancel_popup, text_line, typed_button},
    with_state, DriveState, Popup,
};

/// Where the new folder goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewIn {
    OpenFolder,
    SelectedFolder,
}

/// What the menu offers, in the order of the list. The others are behind "More templates".
pub(crate) const MOST_USED: [MadeWith; 8] = [
    MadeWith::Framework(Framework::StaticHtml),
    MadeWith::Framework(Framework::Astro),
    MadeWith::Framework(Framework::NextJs),
    MadeWith::Framework(Framework::React),
    MadeWith::Framework(Framework::Vue),
    MadeWith::Framework(Framework::Hugo),
    MadeWith::Php,
    MadeWith::WordPress,
];

/// The row of the list for `with`.
pub(crate) fn starter_of(with: MadeWith) -> Option<&'static Starter> {
    STARTERS.iter().find(|starter| starter.with == with)
}

/// Whether the window asks or works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Choosing,
    Making,
}

/// The window.
#[derive(Clone, Debug)]
pub(crate) struct Dialog {
    drive_id: String,
    /// The folder the website is made in: empty for the drive itself, else with its `/`.
    folder: String,
    /// The name of that folder, for the title.
    place: String,
    /// What was chosen in the menu: the window asks for the name alone.
    fixed: Option<&'static Starter>,
    query: String,
    /// The chosen row of the shown ones.
    hot: usize,
    name: String,
    stage: Stage,
    error: Text,
}

/// Why a website was not made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Problem {
    /// Something has the name.
    Taken(String),
    Drive(DriveError),
    /// The host of a download does not answer, or not with the file.
    NoAnswer(String),
    /// Its host sent another file than the known one, or a damaged one.
    OtherFile(String),
}

impl Problem {
    fn words(&self) -> Text {
        match self {
            Problem::Taken(name) => Phrase::new("azdrive-website-taken").arg("name", name.as_str()).into(),
            Problem::Drive(error) => Text::key("azdrive-website-failed").then(" ").then(drive_error_text(error)),
            Problem::NoAnswer(host) => Phrase::new("azdrive-website-no-answer").arg("host", host.as_str()).into(),
            Problem::OtherFile(host) => Phrase::new("azdrive-website-other-file").arg("host", host.as_str()).into(),
        }
    }
}

/// What a worker makes.
#[derive(Clone, Debug)]
pub(crate) struct Order {
    pub(crate) starter: &'static Starter,
    /// The new folder, with its `/`.
    pub(crate) key: String,
    /// The language of a WordPress.
    pub(crate) language: &'static str,
}

/// What became of an order.
#[derive(Clone, Debug)]
pub(crate) struct Made {
    order: Order,
    end: Result<(), Problem>,
}

impl Made {
    #[cfg(test)]
    pub(crate) fn is_ok(&self) -> bool {
        self.end.is_ok()
    }
}

// ---- the work ----

/// Makes the website of `order` in `drive`.
pub(crate) fn make(drive: &dyn Drive, transport: &dyn Transport, order: Order) -> Made {
    Made { end: files(drive, transport, &order), order }
}

fn files(drive: &dyn Drive, transport: &dyn Transport, order: &Order) -> Result<(), Problem> {
    let name = key::last_segment(&order.key).to_string();
    let there = drive.list(&ListRequest { max_keys: 1, ..ListRequest::recursive(&order.key) }).map_err(Problem::Drive)?;
    if !there.objects.is_empty() || !there.folders.is_empty() {
        return Err(Problem::Taken(name));
    }
    // The downloads come first: a folder without its app is no website.
    let parts = order.starter.parts(order.language).into_iter().map(|part| Ok((part, download(transport, part, order.language)?))).collect::<Result<Vec<_>, Problem>>()?;
    let mut folder = Folder { drive, key: &order.key, made: HashSet::new(), written: HashSet::new() };
    drive.create_folder(&order.key).map_err(Problem::Drive)?;
    for (path, text) in order.starter.render(&name, order.language) {
        folder.put(&path, text.as_bytes()).map_err(Problem::Drive)?;
    }
    for (part, bytes) in parts {
        let mut broken = None;
        parts::unpack(part, order.language, &bytes, &mut |path, body| {
            folder.put(path, body).map_err(|error| {
                let said = SdtError::io(error.to_string());
                broken = Some(error);
                said
            })
        })
        .map_err(|_| broken.take().map_or_else(|| Problem::OtherFile(host_of(part)), Problem::Drive))?;
    }
    Ok(())
}

/// The new folder while it is filled.
struct Folder<'a> {
    drive: &'a dyn Drive,
    key: &'a str,
    made: HashSet<String>,
    written: HashSet<String>,
}

impl Folder<'_> {
    /// Writes a file. The first one of a path stays: the settings of the template win over the ones that a download brings.
    fn put(&mut self, path: &str, bytes: &[u8]) -> Result<(), DriveError> {
        if !self.written.insert(path.to_string()) {
            return Ok(());
        }
        if let Some((folder, _)) = path.rsplit_once('/') {
            if self.made.insert(folder.to_string()) {
                self.drive.create_folder(&format!("{}{folder}/", self.key))?;
            }
        }
        let key = format!("{}{path}", self.key);
        match self.drive.put_if(&key, bytes, &Precondition::Absent) {
            Err(DriveError::Unsupported(_)) => self.drive.put(&key, bytes),
            other => other.map(|_| ()),
        }
    }
}

/// The host of a download, for a message.
fn host_of(part: &Part) -> String {
    part.url.split('/').nth(2).unwrap_or(part.url).to_string()
}

/// Gets a part and compares it with its checksum.
fn download(transport: &dyn Transport, part: &'static Part, language: &str) -> Result<Vec<u8>, Problem> {
    let call = HttpCall { method: Method::Get, url: parts::fill(part.url, language), headers: Vec::new(), body: Vec::new(), content_type: String::new(), limits: CallLimits::object(part.most_bytes) };
    let reply = transport.send(&call).ok().filter(|reply| reply.status == 200).ok_or_else(|| Problem::NoAnswer(host_of(part)))?;
    match parts::known(part, &reply.body) {
        Known::Yes => Ok(reply.body),
        Known::Other(_) => Err(Problem::OtherFile(host_of(part))),
    }
}

// ---- what happens ----

/// The words of a group.
fn group_key(group: Group) -> &'static str {
    match group {
        Group::Websites => "azdrive-website-group-websites",
        Group::Documentation => "azdrive-website-group-documentation",
        Group::Blogs => "azdrive-website-group-blogs",
        Group::Servers => "azdrive-website-group-servers",
    }
}

impl Dialog {
    /// The rows that the search leaves.
    fn shown(&self) -> Vec<&'static Starter> {
        starters::search(&self.query, &|group| t(group_key(group)))
    }

    fn chosen(&self) -> Option<&'static Starter> {
        self.fixed.or_else(|| self.shown().get(self.hot).copied())
    }

    /// The window as a scene gives it. A scene has no words: the row is found in the whole list.
    ///
    /// # Errors
    ///
    /// Why the scene cannot be: no folder is open, or no row has that id.
    pub(crate) fn of_scene(place: &Place, starter: &str, name: &str) -> Result<Dialog, String> {
        let Place::Folder { drive, prefix } = place else { return Err("a new website needs an open folder".to_string()) };
        let hot = STARTERS.iter().position(|one| one.id() == starter).ok_or_else(|| format!("nothing in the list has the id \"{starter}\""))?;
        Ok(Dialog { drive_id: drive.clone(), folder: prefix.clone(), place: key::last_segment(prefix).to_string(), fixed: None, query: String::new(), hot, name: name.to_string(), stage: Stage::Choosing, error: Text::default() })
    }

    /// The id of the chosen row, and the name, for a scene. A window with a search in it is none, nor is one without the list.
    pub(crate) fn scene(&self) -> Option<(String, String)> {
        let starter = STARTERS.get(self.hot).filter(|_| self.query.is_empty() && self.fixed.is_none())?;
        Some((starter.id().to_string(), self.name.clone()))
    }

    /// Another search: the chosen row stays when it still fits, else the first one is chosen.
    fn search(&mut self, query: String) {
        let before = self.chosen().map(Starter::id);
        self.query = query;
        self.hot = self.shown().iter().position(|starter| Some(starter.id()) == before).unwrap_or_default();
    }
}

fn dialog_mut(s: &mut DriveState) -> Option<&mut Dialog> {
    match s.popup.as_mut() {
        Some(Popup::NewWebsite(dialog)) => Some(dialog),
        _ => None,
    }
}

/// The folder that a new website goes into, and what it is called.
///
/// # Errors
///
/// The key of the words that say why there is none.
pub(crate) fn place(s: &DriveState, into: NewIn) -> Result<(String, String), &'static str> {
    match into {
        NewIn::OpenFolder => s.current_drive().map(|_| (s.prefix().to_string(), s.place_name())).ok_or("azdrive-why-open-folder"),
        NewIn::SelectedFolder => s.single_selected().filter(|entry| entry.is_folder && s.selection.len() == 1).map(|entry| (entry.key.clone(), entry.name.clone())).ok_or("azdrive-why-select"),
    }
}

/// The window opens: with the list, or for the template that was chosen in the menu.
pub(crate) fn open(s: &mut DriveState, into: NewIn, with: Option<MadeWith>) {
    let (Ok((folder, place)), Some(drive_id)) = (place(s, into), s.current_drive_id()) else { return };
    let taken: Vec<String> = match into {
        NewIn::OpenFolder => s.entries.iter().map(|entry| entry.name.to_lowercase()).collect(),
        NewIn::SelectedFolder => Vec::new(),
    };
    let name = fileops::new_name(&t("azdrive-website-name"), &|name: &str| taken.contains(&name.to_lowercase()));
    s.popups_opened += 1;
    s.popup.open(Popup::NewWebsite(Box::new(Dialog { drive_id, folder, place, fixed: with.and_then(starter_of), query: String::new(), hot: 0, name, stage: Stage::Choosing, error: Text::default() })));
}

/// "Create", and Enter in a field.
fn create(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let language = starters::wordpress_language(&l10n::locale());
    let Some(dialog) = dialog_mut(s).filter(|dialog| dialog.stage == Stage::Choosing) else { return };
    let Some(starter) = dialog.chosen() else { return };
    let name = dialog.name.trim().to_string();
    if let Err(why) = fileops::check_name(&name) {
        dialog.error = why;
        return;
    }
    let order = Order { starter, key: format!("{}{name}/", dialog.folder), language };
    let drive_id = dialog.drive_id.clone();
    // Thousands of files one by one: that is for a disk.
    if !starter.parts(language).is_empty() && !s.is_local_drive(&drive_id) {
        if let Some(dialog) = dialog_mut(s) {
            dialog.error = Phrase::new("azdrive-website-local").arg("name", starter.name).into();
        }
        return;
    }
    let Some(drive) = s.slot_index(&drive_id).and_then(|index| open_slot(s, index)) else { return };
    if let Some(dialog) = dialog_mut(s) {
        dialog.stage = Stage::Making;
        dialog.error = Text::default();
    }
    spawn(info, app, s, Job::Page(PageJob::Website { drive, order }));
}

/// Takes the answer of the worker. Whether files of the open folder may have changed.
pub(crate) fn done(s: &mut DriveState, made: Made) -> bool {
    let Made { order, end } = made;
    let waits = dialog_mut(s).is_some_and(|dialog| dialog.stage == Stage::Making);
    match end {
        Ok(()) => {
            println!("AZDRIVE_WEBSITE {} {}", order.starter.id(), order.key);
            if waits {
                s.popup.close();
            }
            let words = if order.starter.is_finished() { "azdrive-website-made" } else { "azdrive-website-made-readme" };
            s.success(Phrase::new(words).arg("name", key::last_segment(&order.key)));
            if order.key.strip_prefix(s.prefix()).is_some_and(|name| name.matches('/').count() == 1) {
                s.selection.set(vec![order.key]);
            }
        }
        // The window was closed while it worked: the person is told all the same.
        Err(problem) => match dialog_mut(s).filter(|_| waits) {
            Some(dialog) => {
                dialog.stage = Stage::Choosing;
                dialog.error = problem.words();
            }
            None => s.error(problem.words()),
        },
    }
    true
}

/// The window is a window of the system: what is typed there is drawn there.
fn everywhere(update: Update) -> Update {
    match update {
        Update::RefreshDom => Update::RefreshDomAllWindows,
        other => other,
    }
}

extern "C" fn on_create(mut data: RefAny, mut info: CallbackInfo) -> Update {
    everywhere(with_state(&mut data, &mut info, create))
}

extern "C" fn on_search(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let update = with_state(&mut data, &mut info, |_, _, s| {
        if let Some(dialog) = dialog_mut(s) {
            dialog.search(text);
        }
    });
    OnTextInputReturn { update: everywhere(update), valid: TextInputValid::Yes }
}

/// The arrows walk through the list while a name is typed, and Enter creates.
extern "C" fn on_search_key(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> OnTextInputReturn {
    let pressed = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let step = match pressed {
        Some(VirtualKeyCode::Down) => 1,
        Some(VirtualKeyCode::Up) => -1,
        other => {
            let update = if is_enter(other) { on_create(data, info) } else { Update::DoNothing };
            return OnTextInputReturn { update, valid: TextInputValid::Yes };
        }
    };
    info.stop_propagation();
    let update = with_state(&mut data, &mut info, |info, _, s| {
        let Some(dialog) = dialog_mut(s) else { return };
        dialog.hot = hot_row::step(dialog.hot, step, dialog.shown().len());
        if let Some(starter) = dialog.chosen() {
            reveal(info, starter);
        }
    });
    OnTextInputReturn { update: everywhere(update), valid: TextInputValid::Yes }
}

/// The row of `starter` scrolls into view.
fn reveal(info: &mut CallbackInfo, starter: &Starter) {
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, AzString::from(row_id(starter)));
    if node.into_raw() != 0 {
        info.scroll_node_into_view(DomNodeId { dom, node }, ScrollIntoViewOptions::nearest());
    }
}

extern "C" fn on_name(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        if let Some(dialog) = dialog_mut(&mut s) {
            dialog.name = state.get_text().as_str().to_string();
        }
    }
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

struct RowRef {
    app: RefAny,
    index: usize,
}

extern "C" fn on_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<RowRef>().map(|row| (row.app.clone(), row.index)) else { return Update::DoNothing };
    everywhere(with_state(&mut app, &mut info, |_, _, s| {
        if let Some(dialog) = dialog_mut(s) {
            dialog.hot = index;
        }
    }))
}

// ---- what it shows ----

fn row_id(starter: &Starter) -> String {
    format!("__azdrive_website_{}", starter.id())
}

/// The rows, each group under its name.
fn list(dialog: &Dialog, app: &RefAny) -> Dom {
    let mut rows = Vec::new();
    let mut group = None;
    for (index, starter) in dialog.shown().into_iter().enumerate() {
        if group.replace(starter.group) != Some(starter.group) {
            rows.push(label(group_key(starter.group)).with_css("margin-left: 8px;"));
        }
        let picked = index == dialog.hot;
        let height = if azul_appkit::shell::is_phone() { "min-height: 44px;" } else { "" };
        rows.push(
            Dom::create_div()
                .with_css(format!("{} {} padding-left: 8px; flex-shrink: 0; {height}", look::ROW, if picked { look::ROW_SELECTED } else { "" }))
                .with_child(Dom::create_span_with_text(AzString::from(starter.name)))
                .with_callback(EventFilter::Hover(HoverEventFilter::Click), RefAny::new(RowRef { app: app.clone(), index }), on_row)
                .with_id(AzString::from(row_id(starter))),
        );
    }
    if rows.is_empty() {
        rows.push(line("azdrive-website-none"));
    }
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; margin-top: 8px; height: 320px; overflow-y: auto;")
        .with_children(DomVec::from(rows))
        .with_id(AzString::from("__azdrive_website_list"))
}

/// The title and the content of the window.
pub(crate) fn dialog_parts(dialog: &Dialog, app: &RefAny) -> (String, Dom) {
    let place = Arg::from(dialog.place.as_str());
    let title = match dialog.fixed {
        Some(starter) => t_args("azdrive-website-title-of", &[("name", Arg::from(starter.name)), ("place", place)]),
        None => t_args("azdrive-website-title", &[("place", place)]),
    };
    let search = TextInput::create()
        .with_text(AzString::from(dialog.query.as_str()))
        .with_placeholder(l10n::label("azdrive-website-search"))
        .with_accessibility_name(l10n::label("azdrive-website-search"))
        .with_on_text_input(app.clone(), on_search as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(app.clone(), on_search_key as TextInputOnVirtualKeyDownCallbackType)
        .dom()
        .with_id(AzString::from("__azdrive_website_search"));
    let name = TextInput::create()
        .with_text(AzString::from(dialog.name.as_str()))
        .with_accessibility_name(l10n::label("azdrive-website-name-label"))
        .with_on_text_input(app.clone(), on_name as TextInputOnTextInputCallbackType);
    let mut rows = match dialog.fixed {
        Some(_) => Vec::new(),
        None => vec![search, list(dialog, app)],
    };
    rows.extend([label("azdrive-website-name-label"), enter_presses(name, app.clone(), on_create).dom().with_id(AzString::from("__azdrive_website_name"))]);
    if !dialog.error.is_empty() {
        rows.push(text_line(&dialog.error).with_css("color: system:danger;").with_id(AzString::from("__azdrive_website_error")));
    }
    let mut row = vec![button("kit-button-cancel", app, on_cancel_popup)];
    match dialog.stage {
        Stage::Making => rows.push(line("azdrive-website-making")),
        Stage::Choosing if dialog.chosen().is_some() => row.push(typed_button("azdrive-website-create", ButtonType::Primary, app, on_create as ButtonOnClickCallbackType).with_id(AzString::from("__azdrive_website_create"))),
        Stage::Choosing => {}
    }
    rows.push(buttons(row));
    (title, Dom::create_div().with_id(AzString::from("__azdrive_website")).with_css(look::dialog_column()).with_children(DomVec::from(rows)))
}

#[cfg(test)]
#[path = "new_website_test.rs"]
mod new_website_test;
