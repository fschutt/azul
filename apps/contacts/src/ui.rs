//! AzContacts' window on azul's widget family. The frame is `ui_frame` (azul's `AppFrame`): the
//! sidebar with the address books and the groups (`ui_sidebar`), the ribbon whose first tab, File,
//! is the location (`ui_ribbon`, `ui_location`), the list of the people (`ui_list`), the Preview
//! with the contact's card (`ui_preview`), the footer (`ui_status`) and the phone's quick-action
//! sheets (`ui_sheet`, `ui_more`). What the plain model decides is `nav.rs`; what a command does is
//! `actions.rs`.
//!
//! This file keeps the state, the start, the three screens that REPLACE the list while they are
//! open (the edit form, the import preview with its CSV column mapping, the merge screen), the
//! settings page, the keys and the callbacks of the files.
//!
//! Every contact is one file, `contacts/<uid>.vcf` (vCard 4.0) in the user's data folder; the files
//! are read when the window opens and written or deleted after each change, always on an azul
//! Thread through azlin-storage (appkit::ui::spawn_file_jobs). `--sample` fills an empty folder with
//! the plan's 300 sample contacts (a phone has no command line: the e2e command
//! `azcontacts_load_sample` does the same, `e2e_ops.rs`); a `.vcf` given on the command line opens
//! the import preview.
//!
//! On stdout, for scripts/wp_b_audit.py and the log of a scenario run (the scenarios themselves ask the
//! state op, `e2e_ops.rs`): `AZCONTACTS_LOADED <n>`,
//! `AZCONTACTS_VIEW <n>` (the list's length after a search or a filter),
//! `AZCONTACTS_SELECTED <uid> <name>`, `AZCONTACTS_SAVED <uid>`,
//! `AZCONTACTS_DELETED <uid>`, `AZCONTACTS_PROBLEMS <text>`,
//! `AZCONTACTS_IMPORT_PREVIEW <rows> <summary>`, `AZCONTACTS_IMPORTED <n>`,
//! `AZCONTACTS_EXPORTED <key>`, `AZCONTACTS_DUPLICATES <n>`,
//! `AZCONTACTS_MERGED <uid>`, `AZCONTACTS_JUMP <letter>`, `AZCONTACTS_CALL <link>`,
//! `AZCONTACTS_MAIL <link>`, `AZCONTACTS_SHEET open <uid>`, `AZCONTACTS_PRINTED <key>`.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, ChipOnRemoveCallbackType,
        DatePickerOnChangeCallbackType, DropDownOnChoiceChangeCallbackType,
        NumberInputOnValueChangeCallbackType, SegmentedOnChangeCallbackType, SwitchOnToggleCallbackType,
        TextAreaOnTextInputCallbackType, TextInputOnTextInputCallbackType, TimerCallbackInfo, TimerCallbackReturn,
    },
    dialog::{FileDialog, FileOpenResult},
    dom::{AccessibilityInfo, AccessibilityRole, ClipboardContent},
    error::ResultRawImageDecodeImageError,
    image::{ImageRef, RawImage},
    option::{OptionFileTypeList, OptionString},
    prelude::*,
    shells::ShellEmptyState,
    str::String as AzString,
    time::{Duration, SystemTimeDiff},
    vec::{StyledTextRunVec, U8VecRef},
    widgets::{
        Avatar, AvatarSize, ButtonType, CheckBoxState, Chip, ChipState, DatePicker, DatePickerState, DropDown,
        FormFactor, NumberInput, NumberInputState, OnTextInputReturn, Segmented, SegmentedState, SidebarState, Switch,
        SwitchState, TextArea, TextAreaState, TextInputState, TextInputValid,
    },
};
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec},
    files::{FileJob, FileOutcome},
    follow::ListScroll,
    form::{self, form_from_env, initial_sidebar, touch_platform},
    l10n::{date_text, label, named, t, t_args, t_text, Arg, DateStyle, Phrase, Text},
    pieces::{block, button, column, flex_row, primary, strs, text},
    settings::AppSettings,
    shortcuts::Shortcut,
    ui::{self as kit, AppSection},
};
use azul_appkit::shared_folder::{self, Answer, Rules, SharedFolder};
use azul_pim::{
    records::{self, Record},
    write_queue::{CloseHold, MainClose, Write, WriteQueue},
};

use crate::{
    actions::{self, Action},
    book::{self, SortBy},
    contact::{Address, Birthday, Contact, Labeled},
    dupes::{self, MergePlan, Pair, Pick},
    ids,
    nav::{self, Counts, Shown},
    recent, sample, server_book, shared, store,
    store::{ImportRow, ImportStatus},
    ui_frame, ui_sheet::Sheet,
    vcard::{Property, Version},
};

// ==== The app's facts ====

pub const SCREENS: [&str; 5] = ["list", "new", "duplicates", "import", "settings"];

pub const SPEC: AppSpec = AppSpec {
    name: "AzContacts",
    binary: "AzContacts",
    summary: "an address book: one vCard file per contact",
    screens: &SCREENS,
    files_help: ".vcf files to import (vCard 3.0 or 4.0)",
};

pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzContacts",
    version: env!("CARGO_PKG_VERSION"),
    // The About page says it by `azcontacts-about-summary` (l10n::app_word).
    summary: "Your contacts as plain vCard files, one per person, with groups, search, import, export \
              and a duplicates finder. Part of the Azlin apps, built with azul.",
    license: "MIT",
    app_folder: "contacts",
};

/// The keys (the group and what each does are keys of the resources).
pub static SHORTCUTS: [Shortcut; 11] = [
    Shortcut::new("azcontacts-contacts", "Mod+F", "azcontacts-shortcut-bar"),
    Shortcut::new("azcontacts-contacts", "Mod+N", "azcontacts-new-contact"),
    Shortcut::new("azcontacts-contacts", "Mod+E", "azcontacts-shortcut-edit"),
    Shortcut::new("azcontacts-contacts", "Mod+S", "azcontacts-shortcut-save"),
    Shortcut::new("azcontacts-contacts", "Escape", "azcontacts-shortcut-cancel"),
    Shortcut::new("azcontacts-contacts", "Up / Down", "azcontacts-shortcut-up-down"),
    Shortcut::new("azcontacts-contacts", "Mod+I", "azcontacts-shortcut-import"),
    Shortcut::new("azcontacts-contacts", "Mod+Shift+E", "azcontacts-shortcut-export"),
    Shortcut::new("azcontacts-contacts", "Mod+P", "azcontacts-shortcut-print"),
    Shortcut::new("azcontacts-contacts", "Mod+D", "azcontacts-possible-duplicates"),
    Shortcut::new("azcontacts-shortcut-panes", "F6 / Shift+F6", "azcontacts-shortcut-panes-next"),
];

/// The app's category of the settings page (said by `azcontacts-category-contacts`).
static APP_CATEGORIES: [&str; 2] = ["Contacts", "Accounts"];

/// The labels the edit form offers: vCard's words, kept in the files as they are; the window
/// says them by `azcontacts-label-<label>` ([`label_word`]).
pub static PHONE_LABELS: [&str; 6] = ["mobile", "work", "home", "main", "fax", "other"];
pub static EMAIL_LABELS: [&str; 3] = ["home", "work", "other"];
pub static ADDRESS_LABELS: [&str; 3] = ["home", "work", "other"];

const TAG_BOOK: u64 = 1;
const TAG_IMPORT_FILE: u64 = 3;

/// The contact files in the data folder, which another device or the Azlin Bridge writes into too.
const BOOK_RULES: Rules = Rules {
    prefixes: &["contacts/"],
    reads: shared::reads,
    merged: shared::reads,
    merge: shared::merge_file,
    kind: records::kind::<Contact>,
};
/// How often the window looks whether something outside changed, and starts waiting writes, ms.
const TICK_MS: u64 = 1000;

/// How many of the sample's contacts are "recently added" (the last days, three days apart).
const SAMPLE_RECENT: usize = 6;

// ==== State ====

/// The edit form: a draft of the contact and the texts that are not fields of it yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub draft: Contact,
    /// The contact as it was (`None` for a new one).
    pub original: Option<Contact>,
    pub birthday_text: String,
    pub new_group: String,
    /// What the form refuses (said at layout).
    pub problems: Vec<Text>,
    /// Cancel was pressed with changes: ask before discarding.
    pub confirm_discard: bool,
}

impl Form {
    pub(crate) fn new(contact: Option<&Contact>) -> Form {
        let draft = contact.cloned().unwrap_or_default();
        Form {
            birthday_text: draft.birthday.map(|b| b.to_form()).unwrap_or_default(),
            draft,
            original: contact.cloned(),
            new_group: String::new(),
            problems: Vec::new(),
            confirm_discard: false,
        }
    }

    /// Whether the draft differs from what was opened.
    #[must_use]
    pub fn changed(&self) -> bool {
        let base = self.original.clone().unwrap_or_default();
        let birthday = Birthday::parse(&self.birthday_text);
        self.draft != base || birthday != base.birthday || !self.new_group.trim().is_empty()
    }
}

/// The import preview.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportState {
    /// The path the file is read from: what the person typed, or the path of a file that arrived.
    pub path: String,
    /// `path` is a file that arrived (a picker, a drop, the system's open): the file field shows its name only.
    pub arrived: bool,
    pub rows: Vec<ImportRow>,
    /// What the file or the reading said (said at layout).
    pub problems: Vec<Text>,
    pub group: String,
    pub reading: bool,
    /// A CSV file's table and how its columns map to contact fields (`None`: a .vcf).
    pub csv: Option<CsvImport>,
}

/// A CSV import's table and its column mapping (one field per column, `csv::guess`ed from
/// the header, changed in the preview).
#[derive(Clone, Debug, PartialEq)]
pub struct CsvImport {
    pub table: crate::csv::Table,
    pub mapping: Vec<crate::csv::Field>,
}

/// The file is a CSV file (by its name).
fn is_csv(path: &str) -> bool {
    path.trim().to_ascii_lowercase().ends_with(".csv")
}

/// The merge screen.
#[derive(Clone, Debug, PartialEq)]
pub struct MergeState {
    pub pairs: Vec<Pair>,
    pub index: usize,
    pub plan: MergePlan,
}

/// What the main view shows: the list (with the selected contact's card in the Preview), or a
/// screen that replaces the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Reading {
    /// The list and the card.
    Card,
    /// The edit form (boxed: it holds two contacts, the screens beside it are small).
    Edit(Box<Form>),
    Import(ImportState),
    Merge(MergeState),
}

impl Reading {
    /// The edit form for `contact` (a new one for `None`).
    pub(crate) fn edit(contact: Option<&Contact>) -> Reading {
        Reading::Edit(Box::new(Form::new(contact)))
    }
}

/// The app's state.
pub struct ContactsApp {
    pub kit: RefAny,
    /// The import window (azlin-importer).
    pub(crate) importer: azul_importer::ui::Host,
    pub data_root: PathBuf,
    pub sample: bool,
    pub import_files: Vec<PathBuf>,
    pub book: Vec<Contact>,
    pub loaded: bool,
    /// What the list shows: a smart list or a group.
    pub(crate) shown: Shown,
    pub query: String,
    pub sort: SortBy,
    /// The selected contact's UID.
    pub selected: Option<String>,
    pub reading: Reading,
    /// The sidebar's two sections: the address books, the groups.
    pub nav_open: [bool; 2],
    pub notice: String,
    /// What is said about the last copy when the clipboard has answered it.
    pub(crate) copying: azul_appkit::copying::Copying<String>,
    /// The writes that wait for the drive, and the batch on its way.
    pub(crate) queue: WriteQueue,
    pub(crate) flight: Vec<Write>,
    /// The contact files as this device last read or wrote them: a save merges with what another
    /// device changed since.
    pub(crate) folder: SharedFolder,
    /// The window's close, held while the writes land.
    pub(crate) close_hold: CloseHold,
    /// The sample's files are being written: they are said as one.
    pub(crate) sample_writes: bool,
    /// Delete was pressed: ask first.
    pub confirm_delete: bool,
    /// Pairs the user said are not duplicates (by UID).
    pub ignored: Vec<(String, String)>,
    pub export_version: Version,
    /// The screen `--screen` asked for, applied once the contacts are loaded.
    pub start_screen: String,
    /// Decoded photos by `photo::key` (`None`: azul could not decode it - the initials show),
    /// filled after each change for the contact shown and the form (`refresh_photos`).
    pub photos: BTreeMap<u64, Option<ImageRef>>,
    /// The form the window is built for: `AZCONTACTS_FORM` (`phone` / `desktop`), else `Auto`, the
    /// engine's own rule.
    pub(crate) form: FormFactor,
    /// Whether the last layout was a phone's (`form` answered by the engine): what an event handler
    /// asks.
    pub(crate) phone: bool,
    /// The form the sidebar's state was decided for (`azul_appkit::shell::follow_form_factor`): a window that becomes a phone's or a desktop's
    /// again gets the state of that form.
    pub(crate) form_seen: Option<bool>,
    /// The A-Z strip's state: whether a finger is down on it and over which letter (`azul_appkit::scrub`).
    pub(crate) scrub: azul_appkit::scrub::Scrub,
    /// The sidebar's state: the rail, or expanded (a phone's drawer).
    pub(crate) sidebar: SidebarState,
    /// Whether the Preview shows (View > Preview).
    pub(crate) preview_open: bool,
    /// The size the Preview was dragged to (0: its default).
    pub(crate) preview_size: f32,
    /// What the list reported of its scroll, and the choice that holds the selection.
    pub(crate) scroll: ListScroll,
    /// What a long press opened a phone's sheet on.
    pub(crate) sheet: Option<Sheet>,
    /// The ribbon's active tab (File is 0; it starts on Home).
    pub(crate) ribbon_tab: usize,
    /// Whether the platform has a share sheet to offer (WP-F; asked of the engine whenever a
    /// callback has it at hand, `share.rs`).
    pub(crate) can_share: bool,
    /// What the system asked the app to open before the address book was read (the request that started the app): it arrives when the load
    /// answers, the import preview compares the file with the contacts that are there.
    pub(crate) pending_open: Vec<azul_appkit::arrive::Opened>,
    /// The bar's state: the text, the popup, the history (azlin-appkit's `command_bar`).
    pub(crate) bar: azul_appkit::command_bar::BarState,
    /// Contacts a merge took the place of: the file of the merged contact, and the file to delete once
    /// that one is written (a merge whose file cannot be written must leave both contacts on disk).
    pub(crate) merged_away: Vec<(String, String)>,
    /// An action the bar left to run once its own call is over (a PDF renders with the state let go).
    pub(crate) deferred: Option<Action>,
    /// The address books on a server (`server_book.rs`).
    pub(crate) server: server_book::ServerBook,
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `uid1|uid2,uid3|uid4` (the settings value) to pairs.
#[must_use]
pub fn parse_ignored(text: &str) -> Vec<(String, String)> {
    text.split(',')
        .filter_map(|p| p.split_once('|'))
        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        .collect()
}

/// Pairs to the settings value.
#[must_use]
pub fn write_ignored(pairs: &[(String, String)]) -> String {
    pairs.iter().map(|(a, b)| format!("{a}|{b}")).collect::<Vec<_>>().join(",")
}

// ---- when a contact was added (`recent.rs`: the property, the 30 days) ----

/// When AzContacts added the contact: its `X-AZLIN-ADDED` property (the earliest, if a merge left
/// two); `None` for a contact that never had one.
#[must_use]
pub(crate) fn added_of(c: &Contact) -> Option<u64> {
    c.extra
        .iter()
        .filter(|p| p.name == recent::PROPERTY)
        .filter_map(|p| recent::parse_stamp(p.value.trim()))
        .min()
}

/// The contact says it was added at `secs` (and only once).
pub(crate) fn set_added(c: &mut Contact, secs: u64) {
    c.extra.retain(|p| p.name != recent::PROPERTY);
    c.extra.push(Property::text_value(recent::PROPERTY, &recent::stamp(secs)));
}

/// A contact that was never dated is dated `now`: it was added just now.
pub(crate) fn mark_added(c: &mut Contact, now: u64) {
    if added_of(c).is_none() {
        set_added(c, now);
    }
}

/// `new` replaces `old` (an import of a contact that exists): the date it was added carries over.
pub(crate) fn carry_added(old: &Contact, new: &mut Contact) {
    if added_of(new).is_none() {
        if let Some(at) = added_of(old) {
            set_added(new, at);
        }
    }
}

/// Two dates a merge left in one contact become the earlier one.
pub(crate) fn keep_earliest_added(c: &mut Contact) {
    if let Some(at) = added_of(c) {
        set_added(c, at);
    }
}

/// The sample's last days: its first contacts were added `3, 6, 9 ...` days ago, so that
/// "Recently added" is not empty in the pictures.
fn mark_sample_added(book: &mut [Contact], now: u64) {
    for (k, c) in book.iter_mut().take(SAMPLE_RECENT).enumerate() {
        set_added(c, now.saturating_sub((k as u64 + 1) * 3 * 86_400));
    }
}

/// The contacts of the list, in sections, and what the list leaves out.
pub(crate) struct ListView {
    /// The contacts (indices into the book) the list builds rows for, in order.
    pub view: Vec<usize>,
    pub sections: Vec<(char, Vec<usize>)>,
    /// The rows of the list's scroll box: a header (`None`) per letter, then its contacts.
    pub rows: Vec<Option<usize>>,
    /// How many contacts the list leaves out (`nav::MAX_LIST_ROWS`).
    pub more: usize,
}

/// What one layout of the window reads of the book, found once (the duplicates finder walks the
/// whole book).
pub(crate) struct Facts {
    pub list: ListView,
    pub groups: Vec<(String, usize)>,
    pub counts: Counts,
}

impl Facts {
    pub(crate) fn of(s: &ContactsApp) -> Facts {
        let now = now_secs();
        let groups = book::group_counts(&s.book);
        let dropped = nav::groups_dropped(groups.len());
        if dropped > 0 {
            eprintln!("[azcontacts] {dropped} groups are not listed in the sidebar (the most it lists is {})", nav::MAX_GROUPS);
        }
        Facts {
            list: s.list(),
            counts: Counts {
                all: s.book.len(),
                favorites: s.book.iter().filter(|c| c.favorite).count(),
                duplicates: s.duplicates().len(),
                recent: s.book.iter().filter(|c| recent::is_recent(added_of(c), now)).count(),
            },
            groups,
        }
    }
}

impl ContactsApp {
    pub(crate) fn new(kit_ref: RefAny, args: &AppArgs) -> ContactsApp {
        let mut k = kit_ref.clone();
        let (data_root, sort, version, ignored, collapsed, preview_open) = match k.downcast_ref::<kit::Kit>() {
            Some(kit) => (
                kit.data_root.clone(),
                sort_of(&kit.settings),
                export_version_of(&kit.settings),
                parse_ignored(kit.settings.get("ignored").unwrap_or("")),
                kit.settings.get("sidebar") == Some("rail"),
                kit.settings.get("preview") != Some("hidden"),
            ),
            None => (PathBuf::from("."), SortBy::First, Version::V4, Vec::new(), false, true),
        };
        let form = form_from_env("AZCONTACTS_FORM");
        let target = k.downcast_ref::<kit::Kit>().and_then(|kit| server_book::target_of(&kit.settings).map(str::to_string));
        let server = server_book::ServerBook::new(&data_root, target.as_deref());
        let folder_root = data_root.clone();
        ContactsApp {
            kit: kit_ref,
            data_root,
            sample: args.sample,
            import_files: args.files.clone(),
            book: Vec::new(),
            loaded: false,
            shown: Shown::All,
            query: String::new(),
            sort,
            selected: None,
            reading: Reading::Card,
            nav_open: [true, true],
            notice: String::new(),
            copying: azul_appkit::copying::Copying::default(),
            queue: WriteQueue::new(),
            flight: Vec::new(),
            folder: SharedFolder::new(TAG_BOOK, &folder_root, store::APP_FOLDER, BOOK_RULES),
            close_hold: CloseHold::default(),
            sample_writes: false,
            confirm_delete: false,
            ignored,
            export_version: version,
            start_screen: args.screen.clone().unwrap_or_default(),
            photos: BTreeMap::new(),
            form,
            phone: form == FormFactor::Phone,
            form_seen: Some(form::starts_as_phone(form, touch_platform())),
            scrub: azul_appkit::scrub::Scrub::default(),
            sidebar: initial_sidebar(form, touch_platform(), collapsed),
            preview_open,
            preview_size: 0.0,
            scroll: ListScroll::new(),
            sheet: None,
            importer: azul_importer::ui::Host::default(),
            ribbon_tab: 1,
            can_share: false,
            pending_open: Vec::new(),
            bar: azul_appkit::command_bar::BarState::default(),
            merged_away: Vec::new(),
            deferred: None,
            server,
        }
    }

    /// The list: indices into `book` in display order.
    pub(crate) fn view(&self) -> Vec<usize> {
        let filter = match &self.shown {
            Shown::Favorites => book::Filter::Favorites,
            Shown::Group(name) => book::Filter::Group(name.clone()),
            Shown::All | Shown::Recent => book::Filter::All,
        };
        let mut view = book::view(&self.book, self.sort, &filter, &self.query);
        if self.shown == Shown::Recent {
            let now = now_secs();
            view.retain(|&i| recent::is_recent(added_of(&self.book[i]), now));
        }
        view
    }

    /// The list as the window builds it: the contacts it has rows for, their sections, the rows.
    pub(crate) fn list(&self) -> ListView {
        let all = self.view();
        let (view, more) = nav::capped(&all);
        let sections = book::sections(&self.book, view, self.sort);
        let rows = nav::rows_of(&sections, more);
        ListView {
            view: view.to_vec(),
            sections,
            rows,
            more,
        }
    }

    pub(crate) fn selected_index(&self) -> Option<usize> {
        let uid = self.selected.as_ref()?;
        self.book.iter().position(|c| &c.uid == uid)
    }

    pub(crate) fn duplicates(&self) -> Vec<Pair> {
        let mut pairs = dupes::find_duplicates(&self.book, dupes::THRESHOLD, &self.ignored);
        // The first one stays when the two are merged: of a contact of this device and one of a server's address book the
        // server's, which the person's other devices have too.
        for pair in &mut pairs {
            if self.server.has(&self.book[pair.b].uid) && !self.server.has(&self.book[pair.a].uid) {
                std::mem::swap(&mut pair.a, &mut pair.b);
            }
        }
        pairs
    }

    pub(crate) fn select(&mut self, uid: Option<String>) {
        self.selected = uid;
        self.confirm_delete = false;
        if let Some(i) = self.selected_index() {
            println!("AZCONTACTS_SELECTED {} {}", self.book[i].uid, self.book[i].display_name());
        }
    }

    /// An explicit choice of the selected contact (a tap, a click, a key): it holds the selection
    /// and the Preview until the list is scrolled on (`azul_appkit::follow`).
    pub(crate) fn chose_selected(&mut self) {
        if let Some(i) = self.selected_index() {
            let rows = self.list().rows;
            if let Some(row) = nav::row_of(&rows, i) {
                self.scroll.chose(row);
            }
        }
    }

    /// What the engine says this window is - a phone's or a desktop's - asked once per layout. A window
    /// that turns into a phone's (resized below the breakpoint, a simulated phone chosen, a foldable
    /// closed) starts as a phone does: with the drawer shut, not pushing the view aside; one that is
    /// widened is a desktop's again, with its sidebar open (`azul_appkit::shell::follow_form_factor`).
    pub(crate) fn set_phone(&mut self, phone: bool) {
        self.phone = phone;
        azul_appkit::shell::follow_form_factor(&mut self.form_seen, &mut self.sidebar, phone);
    }

    /// A phone's drawer gives way to what was chosen in it (a desktop's sidebar stays).
    pub(crate) fn close_drawer(&mut self) {
        self.sidebar = form::after_choice(self.sidebar, self.phone);
    }

    /// The contact the commands of the window act on: the selected one while its card or the list is what one sees. While a form, an
    /// import or the duplicates have the window there is none, so that no command means somebody who is out of sight.
    pub(crate) fn at_hand(&self) -> Option<usize> {
        matches!(self.reading, Reading::Card).then(|| self.selected_index()).flatten()
    }

    /// Whether the contact at hand has a phone number a link can call, and an email address a link can write to.
    pub(crate) fn reachable(&self) -> (bool, bool) {
        self.at_hand().map_or((false, false), |i| {
            let c = &self.book[i];
            (
                c.phones.iter().any(|p| nav::tel_uri(&p.value).is_some()),
                c.emails.iter().any(|e| nav::mailto_uri(&e.value).is_some()),
            )
        })
    }
}

/// The app's start: switches, the kit (settings, data root), the window.
pub fn start() {
    let args = match AppArgs::from_env(&SPEC) {
        Ok(a) => a,
        Err(message) => {
            println!("{message}");
            std::process::exit(if message.contains("USAGE") { 0 } else { 2 });
        }
    };
    let kit_ref = kit::create_kit(SPEC, ABOUT, &SHORTCUTS, &APP_CATEGORIES, args.clone());
    if args.screen.as_deref() == Some("settings") {
        kit::open_settings(&kit_ref, None);
    }
    let app = ContactsApp::new(kit_ref.clone(), &args);
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    crate::e2e_ops::register_ops(&mut config);
    // The phone's layout asked for on a desktop (`AZCONTACTS_FORM=phone`: the scenarios and the
    // pictures) is a phone's window: a phone's size, and no desktop minimum in its way.
    let (size, minimum) = if app.form == FormFactor::Phone {
        ((411.0, 760.0), (320.0, 480.0))
    } else {
        ((1280.0, 800.0), (800.0, 520.0))
    };
    // a phone's window draws under the system bars: the tab strip takes the status bar's place (`azul_appkit::shell`)
    let window = azul_appkit::shell::for_the_phone(kit::window_options(&kit_ref, layout, size, minimum, on_window_created));
    azlin_app_identity::this_app!().create_app(RefAny::new(app), config).run(window);
}

// ==== Words ====

/// A contact's name as the window shows it: its display name; a contact without a name, an
/// email or a phone number in the window's language.
pub(crate) fn shown_name(c: &Contact) -> String {
    let name = c.display_name();
    if name == crate::contact::NO_NAME {
        t("azcontacts-no-name")
    } else {
        name
    }
}

/// A birthday in the window's language: "14 March 1987", "14 March" without its year.
pub(crate) fn birthday_text(b: &Birthday) -> String {
    match b.year {
        Some(year) => date_text(DateStyle::Date, year, b.month, b.day, 0),
        None => date_text(DateStyle::DayMonth, 2000, b.month, b.day, 0),
    }
}

/// A row's label (vCard's `mobile`, `work`, or the user's own) in the window's language.
pub(crate) fn label_word(label: &str) -> String {
    named(SPEC.name, "label", label)
}

/// The lines of a text (an address, a note), one under the other.
pub(crate) fn lines(items: Vec<String>) -> Dom {
    column("", items.into_iter().map(|l| Dom::create_div().with_child(text(l))).collect())
}

// ==== The edit form ====

/// A text field of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormField {
    Given,
    Family,
    Org,
    Department,
    Title,
    Nickname,
    Birthday,
    NewGroup,
    Phone(usize),
    Email(usize),
    Street(usize),
    Postcode(usize),
    City(usize),
    Region(usize),
    Country(usize),
    CustomLabel(usize),
    CustomValue(usize),
    ImportPath,
    ImportGroup,
}

/// A repeated row of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Phone,
    Email,
    Address,
    Custom,
    Group,
}

struct FieldRef {
    app: RefAny,
    field: FormField,
}

struct LabelRef {
    app: RefAny,
    kind: RowKind,
    index: usize,
}

struct RowKindRef {
    app: RefAny,
    kind: RowKind,
    index: usize,
}

/// A section of a list that starts empty (phones, addresses): while it is, its button alone says all of it.
fn list_section(title: &str, empty: bool, children: Vec<Dom>) -> Dom {
    if empty {
        column("padding: 0.25rem 0px; align-items: flex-start;", children)
    } else {
        form_section(title, children)
    }
}

fn input(app: &RefAny, field: FormField, value: &str, placeholder: &str, id: AzString) -> Dom {
    TextInput::create()
        .with_text(value)
        .with_placeholder(label(placeholder))
        .with_accessibility_name(label(placeholder))
        .with_on_text_input(
            RefAny::new(FieldRef { app: app.clone(), field }),
            on_form_text as TextInputOnTextInputCallbackType,
        )
        .dom()
        .with_id(id)
}

fn label_drop(app: &RefAny, kind: RowKind, index: usize, labels: &[&str], current: &str, id: AzString) -> Dom {
    let mut choices: Vec<&str> = labels.to_vec();
    if !choices.contains(&current) && !current.is_empty() {
        choices.push(current);
    }
    let selected = choices.iter().position(|l| *l == current).unwrap_or(0);
    let said: Vec<String> = choices.iter().map(|l| label_word(l)).collect();
    let said: Vec<&str> = said.iter().map(String::as_str).collect();
    DropDown::create(strs(&said))
        .with_selected(selected)
        .with_accessibility_name(label("azcontacts-label"))
        .with_on_choice_change(
            RefAny::new(LabelRef { app: app.clone(), kind, index }),
            on_label_change as DropDownOnChoiceChangeCallbackType,
        )
        .dom()
        .with_id(id)
}

fn remove_button(app: &RefAny, kind: RowKind, index: usize, id: AzString) -> Dom {
    // an icon alone: its words are what a screen reader says
    let name = t(match kind {
        RowKind::Phone => "azcontacts-remove-phone",
        RowKind::Email => "azcontacts-remove-email",
        RowKind::Address => "azcontacts-remove-address",
        RowKind::Custom | RowKind::Group => "azcontacts-remove-field",
    });
    Button::create("")
        .with_icon("remove_circle_outline")
        .with_on_click(RefAny::new(RowKindRef { app: app.clone(), kind, index }), on_remove_row as ButtonOnClickCallbackType)
        .dom()
        .with_id(id)
        .with_accessibility_assign(AccessibilityInfo::named(name, AccessibilityRole::PushButton))
}

fn add_button(app: &RefAny, kind: RowKind, text: &str, id: AzString) -> Dom {
    Button::create(label(text))
        .with_icon("add")
        .with_on_click(RefAny::new(RowKindRef { app: app.clone(), kind, index: 0 }), on_add_row as ButtonOnClickCallbackType)
        .dom()
        .with_id(id)
}

fn form_section(title: &str, children: Vec<Dom>) -> Dom {
    let title = t(title).to_uppercase();
    let mut all = vec![block("padding: 0.625rem 0px 0.25rem 0px; font-size: 0.6875rem; font-weight: 700; opacity: 0.7;", text(title))];
    all.extend(children);
    column("", all)
}

/// The labels a picked label list offers (the label itself if it is the user's own).
fn labels_for(kind: RowKind) -> &'static [&'static str] {
    match kind {
        RowKind::Phone => &PHONE_LABELS,
        RowKind::Email => &EMAIL_LABELS,
        _ => &ADDRESS_LABELS,
    }
}

/// The birthday on a calendar: azul's DatePicker on the birthday's month (a birthday
/// without a year in a leap year), its year as a number, "Year unknown"; without a birthday,
/// a button that starts one. Each sets the form's text (`DD.MM.YYYY` / `DD.MM.`).
fn birthday_picker(app: &RefAny, form: &Form) -> Dom {
    let Some(b) = Birthday::parse(&form.birthday_text) else {
        return flex_row(
            "padding-top: 6px;",
            vec![Button::create(label("azcontacts-add-birthday"))
                .with_icon("add")
                .with_on_click(app.clone(), on_birthday_add as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::EDIT_BIRTHDAY_ADD)],
        );
    };
    let year = u32::try_from(b.picker_year()).unwrap_or(2000);
    let mut controls = vec![
        DatePicker::create(year, b.month, b.day)
            .with_week_start(azul_appkit::l10n::week_start())
            .with_accessibility_name(label("azcontacts-birthday"))
            .with_on_change(app.clone(), on_birthday_picked as DatePickerOnChangeCallbackType)
            .dom()
            .with_id(ids::EDIT_BIRTHDAY_PICKER),
    ];
    let mut side = vec![flex_row(
        "gap: 6px; align-items: center;",
        vec![
            CheckBox::create(b.year.is_none())
                .with_accessibility_name(label("azcontacts-year-unknown"))
                .with_on_toggle(app.clone(), on_birthday_no_year as CheckBoxOnToggleCallbackType)
                .dom()
                .with_id(ids::EDIT_BIRTHDAY_NO_YEAR),
            text(label("azcontacts-year-unknown")),
        ],
    )];
    if let Some(y) = b.year {
        // The calendar's arrows step months: a year decades back is typed.
        side.push(flex_row(
            "gap: 6px; align-items: center;",
            vec![
                text(label("azcontacts-year")),
                NumberInput::create(y as f32)
                    .with_accessibility_name(label("azcontacts-birth-year"))
                    .with_on_value_change(app.clone(), on_birthday_year as NumberInputOnValueChangeCallbackType)
                    .dom()
                    .with_id(ids::EDIT_BIRTHDAY_YEAR),
            ],
        ));
    }
    controls.push(column("gap: 8px; padding-left: 12px;", side));
    flex_row("padding-top: 6px; align-items: flex-start;", controls)
}

pub(crate) fn edit_view(s: &ContactsApp, app: &RefAny, form: &Form) -> Dom {
    let d = &form.draft;
    // The name of the form with Cancel and Save, a question and what is wrong stand over the fields, which scroll.
    let mut head = Vec::new();
    let mut children = Vec::new();
    head.push(flex_row(
        "padding: 10px 0px; gap: 8px;",
        vec![
            block(
                "font-size: 1.125rem; font-weight: 600; flex-grow: 1; min-width: 0px;",
                text(label(if form.original.is_some() { "azcontacts-edit-contact" } else { "azcontacts-new-contact" })),
            ),
            button("kit-button-cancel", ids::EDIT_CANCEL, app, on_edit_cancel),
            primary("azcontacts-save", ids::EDIT_SAVE, app, on_edit_save),
        ],
    ));
    if form.original.is_none() {
        children.extend(server_book::target_row(s, app));
    }
    let mut photo_row = vec![
        avatar(s, d, AvatarSize::Medium),
        button(
            if d.photo.trim().is_empty() { "azcontacts-add-photo" } else { "azcontacts-change-photo" },
            ids::EDIT_PHOTO,
            app,
            on_photo_choose,
        ),
    ];
    if !d.photo.trim().is_empty() {
        photo_row.push(button("azcontacts-remove-photo", ids::EDIT_PHOTO_REMOVE, app, on_photo_remove));
    }
    children.push(flex_row("gap: 8px; padding-bottom: 6px; flex-wrap: wrap;", photo_row));
    if form.confirm_discard {
        head.push(flex_row(
            "padding: 6px 0px; gap: 6px; flex-wrap: wrap;",
            vec![
                block("padding-right: 8px;", text(label("azcontacts-discard-ask"))),
                Button::create(label("azcontacts-discard"))
                    .with_button_type(ButtonType::Danger)
                    .with_on_click(app.clone(), on_edit_discard as ButtonOnClickCallbackType)
                    .dom()
                    .with_id(ids::EDIT_DISCARD),
                button("azcontacts-keep-editing", ids::EDIT_KEEP, app, on_edit_keep),
            ],
        ));
    }
    if !form.problems.is_empty() {
        head.push(
            // Under flora a problem is marked in its clay stone.
            column(
                "padding: 6px 8px; border-left: 3px solid system:danger;",
                form.problems.iter().map(|p| Dom::create_div().with_child(text(t_text(p)))).collect(),
            )
                .with_id(ids::EDIT_PROBLEMS),
        );
    }
    // two fields side by side on a desktop, one under the other on a phone
    let phone = s.phone;
    let pair = |a: Dom, b: Dom| {
        if phone {
            column("gap: 0.25rem; padding: 0.125rem 0px;", vec![a, b])
        } else {
            flex_row("padding: 2px 0px; gap: 6px;", vec![block("flex-grow: 1;", a), block("flex-grow: 1;", b)])
        }
    };
    children.push(form_section(
        "azcontacts-name",
        vec![
            pair(
                {
                    let given = input(app, FormField::Given, &d.given, "azcontacts-first-name", ids::EDIT_GIVEN);
                    // a new contact starts with the name: the keyboard is there at once
                    if form.original.is_none() { given.with_attribute(azul::dom::AttributeType::Autofocus) } else { given }
                },
                input(app, FormField::Family, &d.family, "azcontacts-last-name", ids::EDIT_FAMILY),
            ),
            pair(
                input(app, FormField::Org, &d.org, "azcontacts-company", ids::EDIT_ORG),
                input(app, FormField::Department, &d.department, "azcontacts-department", ids::EDIT_DEPARTMENT),
            ),
            pair(
                input(app, FormField::Title, &d.title, "azcontacts-job-title", ids::EDIT_TITLE),
                input(app, FormField::Nickname, &d.nickname, "azcontacts-nickname", ids::EDIT_NICKNAME),
            ),
        ],
    ));
    let mut phones: Vec<Dom> = d
        .phones
        .iter()
        .enumerate()
        .map(|(i, p)| {
            flex_row(
                "gap: 6px; padding: 2px 0px; flex-wrap: wrap;",
                vec![
                    label_drop(app, RowKind::Phone, i, &PHONE_LABELS, &p.label, ids::edit_phone_label(i)),
                    block("flex-grow: 1; min-width: 8rem;", input(app, FormField::Phone(i), &p.value, "azcontacts-phone", ids::edit_phone(i))),
                    remove_button(app, RowKind::Phone, i, ids::edit_phone_remove(i)),
                ],
            )
        })
        .collect();
    phones.push(add_button(app, RowKind::Phone, "azcontacts-add-phone", ids::EDIT_ADD_PHONE));
    children.push(list_section("azcontacts-phone", d.phones.is_empty(), phones));
    let mut emails: Vec<Dom> = d
        .emails
        .iter()
        .enumerate()
        .map(|(i, e)| {
            flex_row(
                "gap: 6px; padding: 2px 0px; flex-wrap: wrap;",
                vec![
                    label_drop(app, RowKind::Email, i, &EMAIL_LABELS, &e.label, ids::edit_email_label(i)),
                    block("flex-grow: 1; min-width: 8rem;", input(app, FormField::Email(i), &e.value, "azcontacts-email", ids::edit_email(i))),
                    remove_button(app, RowKind::Email, i, ids::edit_email_remove(i)),
                ],
            )
        })
        .collect();
    emails.push(add_button(app, RowKind::Email, "azcontacts-add-email", ids::EDIT_ADD_EMAIL));
    children.push(list_section("azcontacts-email", d.emails.is_empty(), emails));
    let mut addresses: Vec<Dom> = Vec::new();
    for (i, a) in d.addresses.iter().enumerate() {
        addresses.push(flex_row(
            "gap: 6px; padding: 2px 0px; flex-wrap: wrap;",
            vec![
                label_drop(app, RowKind::Address, i, &ADDRESS_LABELS, &a.label, ids::edit_address_label(i)),
                block("flex-grow: 1; min-width: 8rem;", input(app, FormField::Street(i), &a.street, "azcontacts-street", ids::edit_street(i))),
                remove_button(app, RowKind::Address, i, ids::edit_address_remove(i)),
            ],
        ));
        addresses.push(flex_row(
            "gap: 6px; padding: 2px 0px 6px 0px; flex-wrap: wrap;",
            vec![
                block("width: 6rem; flex-shrink: 0;", input(app, FormField::Postcode(i), &a.postcode, "azcontacts-postcode", ids::edit_postcode(i))),
                block("flex-grow: 1; min-width: 7rem;", input(app, FormField::City(i), &a.locality, "azcontacts-city", ids::edit_city(i))),
                block("flex-grow: 1; min-width: 7rem;", input(app, FormField::Region(i), &a.region, "azcontacts-region", ids::edit_region(i))),
                block("flex-grow: 1; min-width: 7rem;", input(app, FormField::Country(i), &a.country, "azcontacts-country", ids::edit_country(i))),
            ],
        ));
    }
    addresses.push(add_button(app, RowKind::Address, "azcontacts-add-address", ids::EDIT_ADD_ADDRESS));
    children.push(list_section("azcontacts-address", d.addresses.is_empty(), addresses));
    children.push(if form.birthday_text.is_empty() {
        birthday_picker(app, form)
    } else {
        form_section(
            "azcontacts-birthday",
            vec![
                input(app, FormField::Birthday, &form.birthday_text, "azcontacts-birthday-format", ids::EDIT_BIRTHDAY),
                birthday_picker(app, form),
            ],
        )
    });
    let chips: Vec<Dom> = d
        .groups
        .iter()
        .enumerate()
        .map(|(i, g)| {
            Chip::create(g.as_str())
                .with_removable(true)
                .with_on_remove(RefAny::new(RowKindRef { app: app.clone(), kind: RowKind::Group, index: i }), on_remove_group as ChipOnRemoveCallbackType)
                .dom()
        })
        .collect();
    children.push(form_section(
        "azcontacts-groups",
        vec![
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-wrap: wrap; gap: 4px; padding-bottom: 4px;")
                .with_children(DomVec::from_vec(chips)),
            flex_row(
                "gap: 6px; flex-wrap: wrap;",
                vec![
                    block("flex-grow: 1; min-width: 8rem;", input(app, FormField::NewGroup, &form.new_group, "azcontacts-add-to-a-group", ids::EDIT_NEW_GROUP)),
                    add_button(app, RowKind::Group, "azcontacts-add", ids::EDIT_ADD_GROUP),
                ],
            ),
        ],
    ));
    let mut custom: Vec<Dom> = d
        .custom
        .iter()
        .enumerate()
        .map(|(i, f)| {
            flex_row(
                "gap: 6px; padding: 2px 0px; flex-wrap: wrap;",
                vec![
                    block("flex-grow: 1; min-width: 7rem;", input(app, FormField::CustomLabel(i), &f.label, "azcontacts-field-name", ids::edit_field_label(i))),
                    block("flex-grow: 2; min-width: 7rem;", input(app, FormField::CustomValue(i), &f.value, "azcontacts-value", ids::edit_field(i))),
                    remove_button(app, RowKind::Custom, i, ids::edit_field_remove(i)),
                ],
            )
        })
        .collect();
    custom.push(add_button(app, RowKind::Custom, "azcontacts-add-field", ids::EDIT_ADD_FIELD));
    children.push(list_section("azcontacts-more-fields", d.custom.is_empty(), custom));
    children.push(form_section(
        "azcontacts-notes",
        vec![TextArea::create()
            .with_text(d.notes.as_str())
            .with_accessibility_name(label("azcontacts-notes"))
            .with_on_text_input(app.clone(), on_notes as TextAreaOnTextInputCallbackType)
            .dom()
            .with_id(ids::EDIT_NOTES)],
    ));
    children.push(flex_row(
        "padding: 8px 0px;",
        vec![
            Switch::create(d.favorite)
                .with_accessibility_name(label("azcontacts-favorite"))
                .with_on_toggle(app.clone(), on_form_favorite as SwitchOnToggleCallbackType)
                .dom()
                .with_id(ids::EDIT_FAVORITE),
            block("padding-left: 8px;", text(label("azcontacts-favorite"))),
        ],
    ));
    column(
        "flex-grow: 1; min-height: 0px;",
        vec![
            column("padding: 0px 16px; flex-shrink: 0;", head),
            column("padding: 0px 16px 16px 16px; overflow-y: auto; flex-grow: 1; min-height: 0px;", children),
        ],
    )
    .with_id(ids::CONTACT_EDIT)
}

// ==== Import ====

struct ImportRowRef {
    app: RefAny,
    index: usize,
}

fn status_text(status: &ImportStatus, book: &[Contact]) -> String {
    match status {
        ImportStatus::New => t("azcontacts-status-new"),
        ImportStatus::Update(i) => t_args(
            "azcontacts-status-updates",
            &[("name", Arg::from(book.get(*i).map(shown_name).unwrap_or_default()))],
        ),
        ImportStatus::Duplicate(i, score) => t_args(
            "azcontacts-status-duplicate",
            &[
                ("name", Arg::from(book.get(*i).map(shown_name).unwrap_or_default())),
                ("score", Arg::from(format!("{score:.2}"))),
            ],
        ),
    }
}

/// A CSV column of the import preview.
struct ImportColumnRef {
    app: RefAny,
    index: usize,
}

/// The CSV columns and what each becomes: the header, an example value, a drop-down of the
/// contact's fields (`#import-column-<n>`).
fn csv_mapping(app: &RefAny, csv: &CsvImport, phone: bool) -> Dom {
    let labels: Vec<&str> = crate::csv::Field::ALL.iter().map(|f| f.label()).collect();
    let mut rows = vec![block("padding: 8px 0px 4px 0px; font-weight: 600;", text(label("azcontacts-columns")))];
    for (i, header) in csv.table.headers.iter().enumerate() {
        let field = csv.mapping.get(i).copied().unwrap_or(crate::csv::Field::Skip);
        let example = csv
            .table
            .rows
            .iter()
            .map(|r| r.get(i).map(String::as_str).unwrap_or_default().trim())
            .find(|v| !v.is_empty())
            .unwrap_or("\u{2014}")
            .to_string();
        // The first value of the column, cut short where the row has no room for it.
        let example_cell = |css: &str| {
            block(
                &format!("{css} min-width: 0px; opacity: 0.7; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;"),
                text(example.as_str()),
            )
        };
        let picker = DropDown::create(strs(&labels))
            .with_selected(field.index())
            .with_accessibility_name(t_args("azcontacts-column", &[("header", Arg::from(header.as_str()))]))
            .with_on_choice_change(
                RefAny::new(ImportColumnRef { app: app.clone(), index: i }),
                on_import_column as DropDownOnChoiceChangeCallbackType,
            )
            .dom()
            .with_id(ids::import_column(i))
            .with_css("flex-shrink: 0;");
        rows.push(if phone {
            // a phone: the header and the picker on one line, the first value under them
            column(
                "padding: 0.25rem 0px; gap: 0.125rem; font-size: 0.8125rem;",
                vec![
                    flex_row(
                        "gap: 0.5rem;",
                        vec![block("flex-grow: 1; min-width: 0px; overflow-wrap: anywhere;", text(header.as_str())), picker],
                    ),
                    example_cell("flex-grow: 0;"),
                ],
            )
        } else {
            flex_row(
                "gap: 8px; padding: 2px 0px; font-size: 0.8125rem;",
                vec![
                    block("width: 8.75rem; flex-shrink: 0;", text(header.as_str())),
                    example_cell("flex-grow: 1;"),
                    picker,
                ],
            )
        });
    }
    column("", rows).with_id(ids::IMPORT_COLUMNS)
}

/// A column of the import preview: `grow` shares of the row (a zero basis, so the shares hold
/// whatever the values say), a value too long for its share cut with an ellipsis.
fn preview_cell(grow: u32, css: &str) -> String {
    format!(
        "flex-grow: {grow}; flex-basis: 0px; min-width: 0px; white-space: nowrap; overflow: hidden; \
         text-overflow: ellipsis; {css}"
    )
}

/// What the file field of the import screen says: the name of a file that arrived (the folders of the person's machine do not belong on
/// a screen), else what was typed.
#[must_use]
pub(crate) fn import_field_text(st: &ImportState) -> String {
    if st.arrived {
        azul_appkit::arrive::file_label(Path::new(&st.path))
    } else {
        st.path.clone()
    }
}

pub(crate) fn import_view(s: &ContactsApp, app: &RefAny, st: &ImportState) -> Dom {
    let mut children = vec![
        block("font-size: 1.125rem; font-weight: 600; padding: 10px 0px;", text(label("azcontacts-import-contacts"))),
        if s.phone {
            // a phone has no paths to type: the button, then the name of the file that was chosen
            flex_row(
                "gap: 8px; flex-wrap: wrap;",
                vec![
                    button("azcontacts-choose-file", ids::IMPORT_CHOOSE, app, on_import_choose),
                    block(
                        "flex-grow: 1; min-width: 0px; overflow-wrap: anywhere;",
                        text(if st.path.is_empty() { String::new() } else { azul_appkit::arrive::file_label(Path::new(&st.path)) }),
                    ),
                ],
            )
        } else {
            flex_row(
                "gap: 6px; flex-wrap: wrap;",
                vec![
                    block("flex-grow: 1; min-width: 12rem;", input(app, FormField::ImportPath, &import_field_text(st), "azcontacts-import-path", ids::IMPORT_PATH)),
                    button("azcontacts-read", ids::IMPORT_READ, app, on_import_read),
                    button("azcontacts-choose-file", ids::IMPORT_CHOOSE, app, on_import_choose),
                ],
            )
        },
    ];
    if st.reading {
        children.push(block("padding: 8px 0px;", text(label("azcontacts-reading"))));
    }
    for p in &st.problems {
        children.push(block("font-size: 0.75rem; opacity: 0.8;", text(t_text(p))));
    }
    if let Some(csv) = &st.csv {
        children.push(csv_mapping(app, csv, s.phone));
    }
    if !st.rows.is_empty() {
        children.push(
            block("padding: 8px 0px; font-weight: 600;", text(t_text(&store::import_summary(&st.rows))))
                .with_id(ids::IMPORT_SUMMARY),
        );
        let mut table = Vec::new();
        for (i, r) in st.rows.iter().enumerate() {
            let c = &r.contact;
            let check = CheckBox::create(r.selected)
                .with_accessibility_name(t_args("azcontacts-import-one", &[("name", Arg::from(shown_name(c)))]))
                .with_on_toggle(RefAny::new(ImportRowRef { app: app.clone(), index: i }), on_import_toggle as CheckBoxOnToggleCallbackType)
                .dom()
                .with_id(ids::import_row(i));
            let email = c.emails.first().map(|e| e.value.clone()).unwrap_or_else(|| "\u{2014}".into());
            let phone = c.phones.first().map(|p| p.value.clone()).unwrap_or_else(|| "\u{2014}".into());
            let status = status_text(&r.status, &s.book);
            table.push(if s.phone {
                // a phone: the check box and the name on one line, what is known of the person under it
                column(
                    "padding: 0.25rem 0px; gap: 0.125rem; font-size: 0.8125rem;",
                    vec![
                        flex_row("gap: 0.5rem;", vec![check, block("flex-grow: 1; min-width: 0px;", text(shown_name(c)))]),
                        block(
                            "padding-left: 2rem; opacity: 0.8; font-size: 0.75rem; overflow-wrap: anywhere;",
                            text(format!("{email} \u{b7} {phone}")),
                        ),
                        block("padding-left: 2rem; opacity: 0.8; font-size: 0.75rem;", text(status)),
                    ],
                )
            } else {
                flex_row(
                    "gap: 8px; padding: 2px 0px; font-size: 0.8125rem;",
                    vec![
                        check,
                        block(&preview_cell(3, ""), text(shown_name(c))),
                        block(&preview_cell(3, "opacity: 0.8;"), text(email)),
                        block(&preview_cell(2, "opacity: 0.8;"), text(phone)),
                        block(&preview_cell(3, "opacity: 0.8;"), text(status)),
                    ],
                )
            });
        }
        children.push(column("", table).with_id(ids::IMPORT_ROWS));
        children.push(flex_row(
            "gap: 6px; padding-top: 10px; flex-wrap: wrap;",
            vec![
                block("", text(label("azcontacts-add-to-group"))),
                block("flex-grow: 1; min-width: 8rem;", input(app, FormField::ImportGroup, &st.group, "azcontacts-group-optional", ids::IMPORT_GROUP)),
                button("kit-button-cancel", ids::IMPORT_CANCEL, app, on_import_cancel),
                primary("azcontacts-import", ids::IMPORT_RUN, app, on_import_run),
            ],
        ));
    } else if !st.reading {
        children.push(block(
            "padding-top: 12px; opacity: 0.75; font-size: 0.8125rem;",
            text(label("azcontacts-import-what")),
        ));
        children.push(flex_row("padding-top: 8px;", vec![button("kit-button-cancel", ids::IMPORT_CANCEL, app, on_import_cancel)]));
    }
    column("padding: 0px 16px 16px 16px; overflow-y: auto; flex-grow: 1; min-height: 0px;", children).with_id(ids::CONTACT_IMPORT)
}

// ==== Merge ====

/// A single field of the merge screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeField {
    Name,
    Company,
    Birthday,
    Photo,
    Notes,
}

impl MergeField {
    /// The field of the merge it stands for.
    fn single(self) -> dupes::Single {
        match self {
            MergeField::Name => dupes::Single::Name,
            MergeField::Company => dupes::Single::Company,
            MergeField::Birthday => dupes::Single::Birthday,
            MergeField::Photo => dupes::Single::Photo,
            MergeField::Notes => dupes::Single::Notes,
        }
    }
}

/// The job title, the department and the company of a contact in one line: the block a merge takes as a whole.
fn company_text(c: &Contact) -> String {
    [&c.title, &c.department, &c.org].into_iter().map(|v| v.trim()).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" \u{b7} ")
}

/// What the merge of `a` and `b` keeps from one of them (from `a`, or from `b`) without a question.
pub(crate) fn kept_lines(a: &Contact, b: &Contact, from_a: bool) -> Vec<String> {
    let c = if from_a { a } else { b };
    let without_a_question = |field: dupes::Single, value: String| (!value.is_empty() && !dupes::asks(a, b, field)).then_some(value);
    let mut out: Vec<String> = [
        without_a_question(dupes::Single::Company, company_text(c)),
        without_a_question(dupes::Single::Birthday, c.birthday.map(|b| birthday_text(&b)).unwrap_or_default()),
        without_a_question(dupes::Single::Photo, if c.photo.is_empty() { String::new() } else { label_word("photo") }),
        without_a_question(dupes::Single::Notes, c.notes.trim().to_string()),
    ]
    .into_iter()
    .flatten()
    .collect();
    out.extend(c.phones.iter().map(|p| format!("{}: {}", label_word(&p.label), p.value)));
    out.extend(c.emails.iter().map(|e| format!("{}: {}", label_word(&e.label), e.value)));
    out.extend(c.addresses.iter().map(|x| format!("{}: {}", label_word(&x.label), x.lines().join(", "))));
    out
}

struct MergeRef {
    app: RefAny,
    field: MergeField,
}

/// A merge field's left or right value: the two share the row's room evenly whatever they say
/// (a zero basis), so every field's Left / Right picker stands in one column.
const MERGE_VALUE: &str = "flex-grow: 1; flex-basis: 0px; min-width: 0px; font-size: 0.8125rem;";

/// What one of the two contacts brings along: half the screen, a long address goes on in the next line.
const KEPT: &str = "flex-grow: 1; flex-basis: 0px; min-width: 0px; overflow-wrap: anywhere; font-size: 0.75rem;";

pub(crate) fn merge_view(s: &ContactsApp, app: &RefAny, st: &MergeState) -> Dom {
    let Some(pair) = st.pairs.get(st.index) else {
        return ShellEmptyState::create(label("azcontacts-no-duplicates"))
            .with_icon("merge")
            .dom()
            .with_id(ids::MERGE_EMPTY);
    };
    let (a, b) = (&s.book[pair.a], &s.book[pair.b]);
    let phone = s.phone;
    // a question only where a merge has to give one of the two up (`dupes::asks`)
    let pick_row = |label: &str, field: MergeField, pick: Pick, left: Dom, right: Dom, id: AzString| {
        if !dupes::asks(a, b, field.single()) {
            return Dom::create_div();
        }
        let name = block("min-width: 5.5rem; font-size: 0.75rem; opacity: 0.7;", text(azul_appkit::l10n::label(label)));
        let left = block(MERGE_VALUE, left);
        let picker = Segmented::create(strs(&["azcontacts-left", "azcontacts-right"]))
            .with_selected_index(usize::from(pick == Pick::B))
            .with_on_change(RefAny::new(MergeRef { app: app.clone(), field }), on_merge_pick as SegmentedOnChangeCallbackType)
            .dom()
            .with_id(id);
        let right = block(MERGE_VALUE, right);
        if phone {
            // a phone: the field's name, the two values side by side, the picker under them
            column(
                "gap: 0.25rem; padding: 0.375rem 0px;",
                vec![name, flex_row("gap: 0.5rem; align-items: flex-start;", vec![left, right]), picker],
            )
        } else {
            flex_row("gap: 8px; padding: 4px 0px;", vec![name, left, picker, right])
        }
    };
    let birthday = |c: &Contact| c.birthday.map(|b| birthday_text(&b)).unwrap_or_default();
    let picture = |c: &Contact| avatar(s, c, AvatarSize::Large);
    let children = vec![
        flex_row(
            "padding: 10px 0px; gap: 8px;",
            vec![
                block(
                    "font-size: 1.125rem; font-weight: 600; flex-grow: 1;",
                    text(t_args("azcontacts-duplicates-count", &[("count", Arg::from(st.pairs.len()))])),
                ),
                button("\u{2039}", ids::MERGE_PREV, app, on_merge_prev)
                    .with_accessibility_assign(AccessibilityInfo::named(t("azcontacts-merge-previous"), AccessibilityRole::PushButton)),
                block(
                    "font-size: 0.8125rem; white-space: nowrap; flex-shrink: 0;",
                    text(t_args(
                        "azcontacts-pair-of",
                        &[("pair", Arg::from(st.index + 1)), ("pairs", Arg::from(st.pairs.len()))],
                    )),
                )
                .with_id(ids::MERGE_POSITION),
                button("\u{203a}", ids::MERGE_NEXT, app, on_merge_next)
                    .with_accessibility_assign(AccessibilityInfo::named(t("azcontacts-merge-next"), AccessibilityRole::PushButton)),
            ],
        ),
        block(
            "font-size: 0.8125rem; padding-bottom: 8px;",
            text(t_args(
                "azcontacts-pair",
                &[
                    ("a", Arg::from(shown_name(a))),
                    ("b", Arg::from(shown_name(b))),
                    ("why", Arg::from(pair.reasons.iter().map(t_text).collect::<Vec<_>>().join(", "))),
                ],
            )),
        )
        .with_id(ids::MERGE_PAIR),
        pick_row("azcontacts-name", MergeField::Name, st.plan.name, text(shown_name(a)), text(shown_name(b)), ids::MERGE_NAME),
        pick_row("azcontacts-company", MergeField::Company, st.plan.company, text(company_text(a)), text(company_text(b)), ids::MERGE_COMPANY),
        pick_row("azcontacts-birthday", MergeField::Birthday, st.plan.birthday, text(birthday(a)), text(birthday(b)), ids::MERGE_BIRTHDAY),
        pick_row("azcontacts-photo", MergeField::Photo, st.plan.photo, picture(a), picture(b), ids::MERGE_PHOTO),
        pick_row("azcontacts-notes", MergeField::Notes, st.plan.notes, text(a.notes.as_str()), text(b.notes.as_str()), ids::MERGE_NOTES),
        if !dupes::asks(a, b, dupes::Single::Notes) {
            Dom::create_div()
        } else {
            flex_row(
                if phone { "padding: 4px 0px;" } else { "padding: 4px 0px 4px 98px;" },
                vec![
                    Switch::create(st.plan.notes_both)
                        .with_accessibility_name(label("azcontacts-keep-both-notes"))
                        .with_on_toggle(app.clone(), on_merge_notes_both as SwitchOnToggleCallbackType)
                        .dom()
                        .with_id(ids::MERGE_NOTES_BOTH),
                    block("padding-left: 8px; font-size: 0.8125rem;", text(label("azcontacts-keep-both-notes"))),
                ],
            )
        },
        block(
            "padding: 8px 0px 2px 0px; font-size: 0.6875rem; font-weight: 700; opacity: 0.7;",
            text(t("azcontacts-kept-from-both").to_uppercase()),
        ),
        flex_row(
            "align-items: flex-start; gap: 16px;",
            vec![
                block(KEPT, lines(kept_lines(a, b, true))),
                block(KEPT, lines(kept_lines(a, b, false))),
            ],
        ),
        flex_row(
            "gap: 6px; padding-top: 12px; flex-wrap: wrap; justify-content: flex-end;",
            vec![
                button("azcontacts-not-a-duplicate", ids::MERGE_IGNORE, app, on_merge_ignore),
                primary("azcontacts-merge-contacts", ids::MERGE_RUN, app, on_merge_run),
            ],
        ),
    ];
    column("padding: 0px 16px 16px 16px; overflow-y: auto; flex-grow: 1; min-height: 0px;", children).with_id(ids::CONTACT_MERGE)
}

fn settings_sections(s: &ContactsApp, app: &RefAny) -> Vec<AppSection> {
    vec![azlin_dav_ui::section::<ContactsApp>(&s.server.page, app, 1), AppSection {
        category: 0,
        title: "azcontacts-list-and-files".to_string(),
        content: column(
            "",
            vec![
                kit::row(
                    "azcontacts-sort-by",
                    Segmented::create(strs(&["azcontacts-first-name", "azcontacts-last-name"]))
                        .with_selected_index(usize::from(s.sort == SortBy::Last))
                        .with_on_change(app.clone(), crate::ui_list::on_sort as SegmentedOnChangeCallbackType)
                        .dom()
                        .with_id(ids::SET_SORT),
                ),
                kit::row(
                    "azcontacts-export-as",
                    Segmented::create(strs(&["vCard 4.0", "vCard 3.0"]))
                        .with_selected_index(usize::from(s.export_version == Version::V3))
                        .with_on_change(app.clone(), on_export_version as SegmentedOnChangeCallbackType)
                        .dom()
                        .with_id(ids::SET_EXPORT_VERSION),
                ),
            ],
        ),
    }]
}


// ==== The main view and the window ====

/// What the main view shows: the list of the people, or the screen that replaces it (the edit form,
/// the import preview, the merge screen).
pub(crate) fn reading_body(s: &ContactsApp, app: &RefAny, facts: &Facts) -> Dom {
    match &s.reading {
        Reading::Edit(form) => edit_view(s, app, form),
        Reading::Import(st) => import_view(s, app, st),
        Reading::Merge(st) => merge_view(s, app, st),
        Reading::Card => crate::ui_list::list_pane(s, app, facts),
    }
}

/// The settings page: the title row (this screen has no ribbon whose tab strip the window is moved
/// by) over the kit's page, the app's own sections first.
pub(crate) fn settings_page(s: &ContactsApp, app: &RefAny) -> Dom {
    column(
        "flex-grow: 1; min-height: 0px;",
        vec![
            kit::title_row(SPEC.name),
            kit::settings_page_with_reload(&s.kit, settings_sections(s, app), app, reload_settings),
        ],
    )
}

/// The window: the frame (or the settings page), the window's keys, its close and the files dropped
/// on it.
extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window; the layout's language
    // says the words (a switch of it too).
    let _mode = info.get_mode();
    let app = data.clone();
    // What the engine says this window is - a phone's or a desktop's, a simulated phone too - is
    // asked once per layout and kept for what an event handler asks.
    if let Some(mut s) = data.downcast_mut::<ContactsApp>() {
        let phone = s.form.resolved() == FormFactor::Phone;
        s.set_phone(phone);
    }
    let Some(guard) = data.downcast_ref::<ContactsApp>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    Dom::create_body()
        .with_css(WINDOW_BODY_CSS)
        .with_child(ui_frame::window(s, &app, &info))
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app.clone(), on_key)
        .with_callback(EventFilter::Window(WindowEventFilter::CloseRequested), app.clone(), on_close_requested)
        .with_callback(EventFilter::Window(WindowEventFilter::WindowFocusReceived), app.clone(), on_window_focus)
        .with_callback(EventFilter::Window(WindowEventFilter::CopyAnswered), app.clone(), on_copy_answer)
        .with_callback(EventFilter::Window(WindowEventFilter::DroppedFile), app, on_dropped_file)
}

/// The clipboard has answered the last copy: the status line says that it is copied, or why it is not.
extern "C" fn on_copy_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        if let Some(words) = s.copying.words(info) {
            s.notice = words;
        }
    })
}

/// The body of the window: a column as tall as the window (`height: 100%` of the viewport - a flex
/// body without it is only as tall as its content).
const WINDOW_BODY_CSS: &str = "display: flex; flex-direction: column; height: 100%; margin: 0px;";

/// Files dropped on the window arrive (`arrive_files`).
extern "C" fn on_dropped_file(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let dropped: Vec<PathBuf> = info
        .get_dropped_files()
        .as_ref()
        .iter()
        .map(|f| PathBuf::from(f.as_str()))
        .collect();
    if dropped.is_empty() {
        return Update::DoNothing;
    }
    with_app(&mut data, &mut info, |s, info, app| arrive_files(s, info, app, &dropped))
}

/// Files arrive together (a drop on the window, the debug server's op, the system's open handler once
/// WP-F lands): the first contacts file (`.vcf`, `.csv`) opens as the import preview, as a file given
/// on the command line does (`open_import_file`); every file that is none, and every contacts file
/// after the first, is named in the status line - no file is dropped without a word.
pub(crate) fn arrive_files(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny, paths: &[PathBuf]) {
    let arrival = crate::arrive::sort_out(paths);
    let mut said = Vec::new();
    if let Some(name) = &arrival.first_refused {
        said.push(t_args(
            "azcontacts-arrive-not-contacts",
            &[("count", Arg::from(arrival.refused)), ("name", Arg::from(name.as_str()))],
        ));
    }
    if arrival.left_out > 0 {
        said.push(t_args("azcontacts-arrive-left-out", &[("count", Arg::from(arrival.left_out))]));
    }
    if let Some(path) = &arrival.open {
        if leave_reading(s) {
            s.reading = Reading::Import(empty_import());
            open_import_file(s, info, app, path);
            s.close_drawer();
        }
    }
    if !said.is_empty() {
        s.notice = said.join(" ");
    }
}


/// The system asks the app to open something (`set_open_handler`: "Open with", "Share to"): its files arrive as a drop's do (`arrive_files`) and
/// the files that did not arrive are named in the status line. A text or a link is none of AzContacts' business (it declares vCard files only).
extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let opened = azul_appkit::arrive::opened(&info);
    if opened.is_empty() {
        return Update::DoNothing;
    }
    println!(
        "AZCONTACTS_OPEN_REQUEST files {} failed {} launched {}",
        opened.files.len(),
        opened.failed.len(),
        u8::from(opened.launched_app)
    );
    with_app(&mut data, &mut info, |s, info, app| {
        if s.loaded {
            arrive_opened(s, info, app, &opened);
        } else {
            // the request that started the app comes before the address book is read: the import preview compares with what is in it
            s.pending_open.push(opened);
        }
    })
}

/// One request of the system arrives: its files as a drop's (`arrive_files`), then what the status line says besides - the files that did not
/// arrive with their reasons, the items the system's request left out.
pub(crate) fn arrive_opened(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny, opened: &azul_appkit::arrive::Opened) {
    let before = std::mem::take(&mut s.notice);
    arrive_files(s, info, app, &opened.files);
    let mut said = Vec::new();
    if !s.notice.is_empty() {
        said.push(std::mem::take(&mut s.notice));
    }
    said.extend(opened.failures().iter().map(azul_appkit::l10n::t_phrase));
    if opened.skipped > 0 {
        said.push(t_args("azcontacts-arrive-left-out", &[("count", Arg::from(opened.skipped))]));
    }
    s.notice = if said.is_empty() { before } else { said.join(" ") };
}

// ==== Callbacks: files ====

/// The window is asked to close: it waits for the contact files on their way (their answer
/// closes it, `on_files_done`), and says once what could not be written.
extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<ContactsApp>() else {
        return Update::DoNothing;
    };
    if holds_unsaved_form(&mut s) {
        println!("AZCONTACTS_CLOSE_ASKS");
        info.prevent_window_close();
        return Update::RefreshDom;
    }
    if s.server.page.holds_close() {
        println!("AZCONTACTS_CLOSE_WAITS");
        info.prevent_window_close();
        return Update::DoNothing;
    }
    match close_step(&mut s) {
        MainClose::Close => Update::DoNothing,
        MainClose::Wait => {
            println!("AZCONTACTS_CLOSE_WAITS");
            info.prevent_window_close();
            Update::DoNothing
        }
        MainClose::Tell => {
            let failed = s.queue.failures().len();
            s.notice = t_args("azcontacts-not-written-close", &[("count", Arg::from(failed))]);
            info.prevent_window_close();
            Update::RefreshDom
        }
    }
}

/// What a close request does now: writes on their way hold it, failed ones are said once.
fn close_step(s: &mut ContactsApp) -> MainClose {
    let failures = s.queue.failures().len();
    s.close_hold.request(!s.queue.is_idle(), failures)
}

/// Runs `f` on the app's state; the window is rebuilt afterwards.
pub(crate) fn with_app(
    app: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut ContactsApp, &mut CallbackInfo, &RefAny),
) -> Update {
    with_app_if(app, info, |s, info, handle| {
        f(s, info, handle);
        true
    })
}

/// [`with_app`] where `f` says whether anything changed: the window is rebuilt only then.
pub(crate) fn with_app_if(
    app: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut ContactsApp, &mut CallbackInfo, &RefAny) -> bool,
) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<ContactsApp>() else {
        return Update::DoNothing;
    };
    // the platform's share sheet is asked here, where a callback has the engine at hand
    guard.can_share = crate::share::can_share(info);
    if f(&mut guard, info, &handle) {
        refresh_photos(&mut guard);
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The photo as a picture azul shows: decoded and scaled to the largest avatar.
fn decode_photo(photo: &str) -> Option<ImageRef> {
    let bytes = crate::photo::image_bytes(photo)?;
    let image = match RawImage::decode_image_bytes_any(U8VecRef::from(bytes.as_slice())) {
        ResultRawImageDecodeImageError::Ok(image) => image,
        ResultRawImageDecodeImageError::Err(_) => return None,
    };
    let image = image.thumbnail(PHOTO_PX, PHOTO_PX).into_option()?;
    ImageRef::create_rawimage(image).into_option()
}

/// The largest a decoded photo is kept, in pixels (the large avatar, on a 2x screen).
const PHOTO_PX: u32 = 160;

/// Decodes the photos the window shows next - the list's visible contacts are many, so only
/// the selected contact's and the form's - once each (`photo::KEPT` at most).
pub(crate) fn refresh_photos(s: &mut ContactsApp) {
    let mut wanted: Vec<String> = Vec::new();
    if let Some(c) = s.selected.as_ref().and_then(|uid| s.book.iter().find(|c| &c.uid == uid)) {
        wanted.push(c.photo.clone());
    }
    if let Reading::Edit(form) = &s.reading {
        wanted.push(form.draft.photo.clone());
    }
    for photo in wanted.into_iter().filter(|p| !p.trim().is_empty()) {
        let key = crate::photo::key(&photo);
        if s.photos.contains_key(&key) {
            continue;
        }
        if s.photos.len() >= crate::photo::KEPT {
            s.photos.clear();
        }
        s.photos.insert(key, decode_photo(&photo));
    }
}

/// The contact's avatar: its photo when one is decoded, else its initials.
pub(crate) fn avatar(s: &ContactsApp, c: &Contact, size: AvatarSize) -> Dom {
    let mut a = Avatar::create(book::initials(c)).with_size(size);
    if let Some(Some(image)) = s.photos.get(&crate::photo::key(&c.photo)) {
        a = a.with_image(image.clone());
    }
    a.dom()
}

/// Queues `writes` and starts them when nothing else is on its way.
pub(crate) fn write_files(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny, writes: Vec<Write>) {
    for write in writes {
        match write {
            Write::Put { key, bytes } => s.queue.put(key, bytes),
            Write::Delete { key } => s.queue.delete(key),
        }
    }
    pump(s, info, app);
}

/// Starts the next batch of writes when no batch and no scan is on its way.
fn pump(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny) {
    if let Some(batch) = s.folder.pump(&mut s.queue, info, app, on_folder_done) {
        s.flight = batch;
    }
}

/// The write of a contact's file.
fn put_contact(c: &Contact) -> Write {
    let (key, bytes) = store::file_of(c);
    Write::Put { key, bytes }
}

/// Puts a contact into the book (replacing the one with its UID) and writes its file; a contact
/// that is new is dated: it was added now.
pub(crate) fn save_contact(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny, mut c: Contact) {
    store::ensure_uid(&mut c);
    let existing = s.book.iter().position(|x| x.uid == c.uid);
    if existing.is_none() {
        mark_added(&mut c, now_secs());
    }
    let on_server = server_book::store(s, &mut c);
    match existing {
        Some(i) => s.book[i] = c.clone(),
        None => s.book.push(c.clone()),
    }
    if !on_server {
        write_files(s, info, app, vec![put_contact(&c)]);
    }
    server_book::go(s, info, app);
    s.select(Some(c.uid));
    s.chose_selected();
}

pub(crate) fn copy_to_clipboard(info: &mut CallbackInfo, text: &str) {
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(text),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
}

/// Writes the contacts at `indices` as one `.vcf` under `exports/` in the data root.
pub(crate) fn export_contacts(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny, indices: &[usize]) {
    if indices.is_empty() {
        s.notice = t("azcontacts-nothing-to-export");
        return;
    }
    let text = store::export(&s.book, indices, s.export_version);
    let key = format!("exports/contacts-{}.vcf", now_secs());
    s.notice = t_args(
        "azcontacts-exporting",
        &[
            ("count", Arg::from(indices.len())),
            ("path", Arg::from(azul_appkit::data::local_path(&s.data_root, &key).display().to_string())),
        ],
    );
    write_files(s, info, app, vec![Write::Put { key, bytes: text.into_bytes() }]);
}

/// A file arrives (a command-line argument, a drop on the window, File's Import picker or the typed
/// path; the system's open handler once WP-F lands): ONE rule opens it as the import preview, after
/// the kit's check (`azul_appkit::arrive`: a folder, a file too large, one that is not there or
/// cannot be read is said in the preview, in the kit's words).
pub(crate) fn open_import_file(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny, path: &Path) {
    match azul_appkit::arrive::check(path, crate::arrive::MAX_FILE_BYTES) {
        Ok(_) => read_import_file(s, info, app, path),
        Err(refusal) => {
            let mut state = match std::mem::replace(&mut s.reading, Reading::Card) {
                Reading::Import(st) => st,
                _ => empty_import(),
            };
            state.path = path.display().to_string();
            state.arrived = true;
            state.rows.clear();
            state.csv = None;
            state.reading = false;
            state.problems = vec![Text::from(refusal.phrase(&azul_appkit::arrive::file_label(path)))];
            s.reading = Reading::Import(state);
        }
    }
}

/// Reads a `.vcf` or `.csv` file for the import preview (on a Thread; the drive is its folder).
fn read_import_file(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny, path: &Path) {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        if let Reading::Import(st) = &mut s.reading {
            st.problems = vec![Phrase::new("azcontacts-import-not-a-file").arg("path", path.display().to_string()).into()];
        }
        return;
    };
    let folder = if folder.as_os_str().is_empty() { Path::new(".") } else { folder };
    let mut state = match std::mem::replace(&mut s.reading, Reading::Card) {
        Reading::Import(st) => st,
        _ => empty_import(),
    };
    state.path = path.display().to_string();
    state.arrived = true;
    state.rows.clear();
    state.problems.clear();
    state.csv = None;
    state.reading = true;
    s.reading = Reading::Import(state);
    kit::spawn_file_jobs(
        info,
        folder,
        vec![FileJob::Get { key: name.to_string_lossy().into_owned() }],
        app.clone(),
        TAG_IMPORT_FILE,
        on_files_done,
    );
}

/// Fills an EMPTY book with the sample contacts and writes their files (`--sample` at the start; the
/// e2e command of a phone, which has no command line); `false` when the book has contacts already.
pub(crate) fn load_sample(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny) -> bool {
    if !s.book.is_empty() {
        return false;
    }
    s.book = sample::sample_book_in(&azul_appkit::l10n::locale());
    mark_sample_added(&mut s.book, now_secs());
    s.sample_writes = true;
    let writes = s.book.iter().map(put_contact).collect();
    write_files(s, info, app, writes);
    true
}

/// After loading: the screen `--screen` asked for, the files given to import.
fn after_load(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny) {
    if s.selected.is_none() {
        let first = s.view().first().map(|&i| s.book[i].uid.clone());
        s.select(first);
    }
    match std::mem::take(&mut s.start_screen).as_str() {
        "new" => s.reading = Reading::edit(None),
        "duplicates" => open_duplicates(s),
        "import" => s.reading = Reading::Import(empty_import()),
        _ => {}
    }
    if let Some(path) = s.import_files.first().cloned() {
        s.import_files.clear();
        open_import_file(s, info, app, &path);
    }
    // what the system sent while the address book was being read
    for opened in std::mem::take(&mut s.pending_open) {
        arrive_opened(s, info, app, &opened);
    }
}

pub(crate) fn empty_import() -> ImportState {
    ImportState {
        path: String::new(),
        arrived: false,
        rows: Vec::new(),
        problems: Vec::new(),
        // A group's name in the files: the default in the window's language.
        group: t("azcontacts-imported-group"),
        reading: false,
        csv: None,
    }
}

/// Where the merge screen is: its place, the two contacts and what is chosen for them.
pub(crate) struct MergePlace {
    index: usize,
    pair: Option<(String, String)>,
    plan: MergePlan,
}

/// The place of the merge screen, when it is open.
pub(crate) fn merge_place(s: &ContactsApp) -> Option<MergePlace> {
    let Reading::Merge(st) = &s.reading else { return None };
    let uid = |i: usize| s.book.get(i).map(|c| c.uid.clone());
    Some(MergePlace { index: st.index, pair: st.pairs.get(st.index).and_then(|p| Some((uid(p.a)?, uid(p.b)?))), plan: st.plan })
}

/// The book is another one: the merge screen stays at its two contacts with what is chosen; when they are no pair any
/// more, it shows the next one.
pub(crate) fn merge_goes_on(s: &mut ContactsApp, place: MergePlace) {
    let pairs = s.duplicates();
    let is_pair = |p: &Pair| place.pair.as_ref().is_some_and(|(a, b)| s.book[p.a].uid == *a && s.book[p.b].uid == *b);
    let (index, plan) = match pairs.iter().position(is_pair) {
        Some(index) => (index, place.plan),
        None => (place.index.min(pairs.len().saturating_sub(1)), MergePlan::default()),
    };
    s.reading = Reading::Merge(MergeState { pairs, index, plan });
}

pub(crate) fn open_duplicates(s: &mut ContactsApp) {
    let pairs = s.duplicates();
    println!("AZCONTACTS_DUPLICATES {}", pairs.len());
    s.reading = Reading::Merge(MergeState {
        pairs,
        index: 0,
        plan: MergePlan::default(),
    });
}

extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut s) = data.downcast_mut::<ContactsApp>() else {
        return Update::DoNothing;
    };
    // whether the platform has a share sheet is known from the start: the first layouts after it show the Share button and the sheet's Share row
    // (the answer is asked again whenever a callback runs, `with_app_if`)
    s.can_share = crate::share::can_share(&info);
    kit::on_window_created(&s.kit, &mut info);
    // The files other apps open with AzContacts or share to it (the types it opens are declared in scripts/demo_apps.toml): the request that
    // started the app waits for this handler and arrives when it is set.
    info.set_open_handler(app.clone(), on_open);
    let timer = Timer::create(app.clone(), on_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS)));
    info.add_timer(TimerId::unique(), timer);
    let s = &mut *s;
    s.folder.look(&s.queue, &mut info, &app, on_folder_done);
    Update::DoNothing
}

/// Every second: what another device changed, the writes that wait.
extern "C" fn on_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<ContactsApp>() {
        let s = &mut *s;
        let info = &mut info.callback_info;
        s.folder.tick(&mut s.queue, info, &app, on_folder_done);
        pump(s, info, &app);
    }
    TimerCallbackReturn::continue_unchanged()
}

/// The user is back at the window: what changed outside meanwhile is read.
pub(crate) extern "C" fn on_window_focus(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<ContactsApp>() {
        let s = &mut *s;
        if s.loaded {
            s.folder.look(&s.queue, &mut info, &app, on_folder_done);
        }
    }
    Update::DoNothing
}

/// The answer of a scan or of a batch of writes.
extern "C" fn on_folder_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(answer) = shared_folder::take_answer(&mut msg) else {
        return Update::DoNothing;
    };
    with_app_if(&mut app, &mut info, |s, info, handle| {
        let changed = folder_answered(s, info, handle, answer);
        pump(s, info, handle);
        changed
    })
}

/// Takes in what another device changed; whether the window shows something else now. Called after every
/// batch and look, also without a change ([`records::apply`]).
pub(crate) fn take_changes(s: &mut ContactsApp, changes: &[azul_pim::shared_files::Change]) -> bool {
    let place = merge_place(s);
    let news = records::apply(&mut s.book, &mut s.queue, &mut s.folder.known, changes);
    if !news.changed {
        return false;
    }
    for (word, keys) in [("azcontacts-both-in-one", &news.unsure), ("azcontacts-both-kept", &news.both)] {
        if let Some(name) = keys.first().and_then(|key| s.book.iter().find(|c| c.key() == *key)).map(shown_name) {
            s.notice = t_args(word, &[("name", Arg::from(name))]);
        }
    }
    // The merge screen names its pairs by their places in the book.
    if let Some(place) = place {
        merge_goes_on(s, place);
    }
    if s.loaded && s.selected_index().is_none() {
        s.confirm_delete = false;
        let first = s.view().first().map(|&i| s.book[i].uid.clone());
        s.select(first);
    }
    true
}

fn folder_answered(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny, answer: Answer) -> bool {
    let taken = s.folder.take(&mut s.queue, answer);
    let unread = s.folder.known.unread().len();
    if !taken.of_batch {
        for key in s.folder.known.unread() {
            eprintln!("[azcontacts] {key} is not read: no vCard, or not a contact's file name");
        }
    }
    for (key, why) in &taken.errors {
        eprintln!("[azcontacts] {key}: {why}");
    }
    let mut changed = take_changes(s, &taken.changes);
    if !s.loaded {
        let problems = unread + taken.errors.len();
        if problems > 0 {
            s.notice = t_args("azcontacts-files-not-read", &[("count", Arg::from(problems))]);
        }
        if s.sample {
            load_sample(s, info, app);
        }
        s.loaded = true;
        println!("AZCONTACTS_LOADED {}", s.book.len());
        after_load(s, info, app);
        azlin_dav_ui::start::<ContactsApp>(app, &mut s.server.page, info);
        changed = true;
    }
    if !taken.of_batch {
        return changed;
    }
    let batch = std::mem::take(&mut s.flight);
    let deleted = |key: &str| batch.iter().any(|w| matches!(w, Write::Delete { key: k } if k == key));
    let sample = std::mem::take(&mut s.sample_writes);
    for key in &taken.landed {
        match store::uid_of_key(key) {
            Some(uid) if deleted(key) => println!("AZCONTACTS_DELETED {uid}"),
            Some(_) if sample => {}
            Some(uid) => println!("AZCONTACTS_SAVED {uid}"),
            None if deleted(key) => {}
            None => {
                println!("AZCONTACTS_EXPORTED {key}");
                s.notice = t_args(
                    "azcontacts-exported",
                    &[("path", Arg::from(azul_appkit::data::local_path(&s.data_root, key).display().to_string()))],
                );
            }
        }
    }
    if sample {
        println!("AZCONTACTS_SAMPLE_WRITTEN {}", taken.landed.len());
    }
    if taken.copies {
        s.notice = t("azcontacts-both-kept-some");
    }
    for (write, why) in &taken.failed {
        eprintln!("[azcontacts] {}: {why}", write.key());
    }
    if !taken.failed.is_empty() {
        s.notice = t_args("azcontacts-not-written", &[("count", Arg::from(taken.failed.len()))]);
    }
    // Before a held close is let go: it waits for these too.
    for key in taken.landed.iter().filter(|key| !deleted(key)) {
        // The merged contact is on disk: the one it took in goes now.
        while s.merged_away.iter().any(|(kept, _)| kept == key) {
            if let Some(gone) = take_merged_away(s, key) {
                s.queue.delete(gone);
            }
        }
    }
    server_book::go(s, info, app);
    let failed = s.queue.failures().len();
    match s.close_hold.landed(!s.queue.is_idle(), failed) {
        // What went into a server's address book with these files is on its way too: that closes the window.
        Some(MainClose::Close) if s.server.page.holds_close() => {}
        Some(MainClose::Close) => {
            println!("AZCONTACTS_CLOSED_AFTER_WRITES");
            info.close_window();
        }
        Some(_) => s.notice = t_args("azcontacts-not-written-close", &[("count", Arg::from(failed))]),
        None => {}
    }
    true
}

extern "C" fn on_files_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, _info, _| match reply.tag {
        TAG_IMPORT_FILE => {
            let mut bytes = None;
            let mut problem = None;
            for outcome in reply.outcomes {
                match outcome {
                    FileOutcome::Got { result: Ok(Some(read)), .. } => bytes = Some(read),
                    FileOutcome::Got { result: Ok(None), key } => {
                        problem = Some(Text::from(Phrase::new("azcontacts-file-missing").arg("file", key.as_str())));
                    }
                    // The file thread's own words.
                    FileOutcome::Got { result: Err(e), .. } => problem = Some(Text::plain(e)),
                    _ => {}
                }
            }
            let book = s.book.clone();
            if let Reading::Import(st) = &mut s.reading {
                st.reading = false;
                // the kit's rule for what is text: a byte-order mark goes, the line ends are one kind, a
                // picture with a contacts file's name is refused by name
                let text = match bytes.map(|b| azul_appkit::arrive::decode(&b)) {
                    Some(Ok(text)) => Some(text),
                    Some(Err(refusal)) => {
                        let file = azul_appkit::arrive::file_label(Path::new(&st.path));
                        problem = Some(Text::from(refusal.phrase(&file)));
                        None
                    }
                    None => None,
                };
                if let Some(p) = problem {
                    st.problems = vec![p];
                }
                if let Some(text) = text {
                    // A CSV file: its columns mapped by their headers, the user changes the
                    // mapping in the preview.
                    let (rows, problems) = if is_csv(&st.path) {
                        match crate::csv::parse(&text) {
                            Ok(table) => {
                                let mapping: Vec<crate::csv::Field> =
                                    table.headers.iter().map(|h| crate::csv::guess(h)).collect();
                                let preview = store::csv_preview(&table, &mapping, &book);
                                st.csv = Some(CsvImport { table, mapping });
                                preview
                            }
                            // The CSV reader's own words (appkit's csv).
                            Err(e) => (Vec::new(), vec![Text::plain(e)]),
                        }
                    } else {
                        store::import_preview(&text, &book)
                    };
                    if rows.is_empty() && problems.is_empty() {
                        st.problems.push(Text::key(if st.csv.is_some() {
                            "azcontacts-import-no-person"
                        } else {
                            "azcontacts-import-no-vcard"
                        }));
                    }
                    st.problems.extend(problems);
                    st.rows = rows;
                    println!("AZCONTACTS_IMPORT_PREVIEW {} {}", st.rows.len(), t_text(&store::import_summary(&st.rows)));
                }
            }
        }
        _ => {}
    })
}

/// The file of the contact the merged one written as `key` took in (the oldest merge first), taken off
/// the list of what waits to be deleted. One in a server's address book has no file: it is deleted there. One that
/// another device edited meanwhile is in the book again, and stays.
pub(crate) fn take_merged_away(s: &mut ContactsApp, key: &str) -> Option<String> {
    let at = s.merged_away.iter().position(|(kept, _)| kept == key)?;
    let gone = s.merged_away.remove(at).1;
    let uid = store::uid_of_key(&gone);
    let on_server = uid.as_ref().is_some_and(|uid| server_book::remove(s, uid));
    if let (true, Some(uid)) = (on_server, uid) {
        // a sync may have shown it again meanwhile
        s.book.retain(|c| c.uid != uid);
    }
    let is_back = store::uid_of_key(&gone).is_some_and(|uid| s.book.iter().any(|c| c.uid == uid));
    (!on_server && !is_back).then_some(gone)
}

// ==== The list, the settings ====

/// Leaves the reading pane's form or screen for the card; `false` when the
/// edit form has changes (it asks first).
pub(crate) fn leave_reading(s: &mut ContactsApp) -> bool {
    if let Reading::Edit(form) = &mut s.reading {
        if form.changed() {
            form.confirm_discard = true;
            return false;
        }
    }
    s.reading = Reading::Card;
    // (a question about the contact of the list does not wait behind the next screen)
    s.confirm_delete = false;
    s.server.forget_base();
    true
}

/// Whether the edit form has changes a close of the window would lose: the form asks about them, as
/// its Cancel does.
pub(crate) fn holds_unsaved_form(s: &mut ContactsApp) -> bool {
    match &mut s.reading {
        Reading::Edit(form) if form.changed() => {
            form.confirm_discard = true;
            true
        }
        _ => false,
    }
}

/// The list shows `shown` (a smart list or a group); the selection goes to its first contact when
/// the selected one is not in it.
pub(crate) fn set_shown(s: &mut ContactsApp, shown: Shown) {
    if !leave_reading(s) {
        return;
    }
    s.shown = shown;
    s.scroll.reset();
    let view = s.view();
    println!("AZCONTACTS_VIEW {}", view.len());
    if !s.selected_index().is_some_and(|i| view.contains(&i)) {
        let first = view.first().map(|&i| s.book[i].uid.clone());
        s.select(first);
    }
}

/// A desktop remembers whether the sidebar was left open or shut to its rail.
pub(crate) fn remember_sidebar(s: &ContactsApp, info: &mut CallbackInfo) {
    if !s.phone {
        kit::set_value(&s.kit, info, "sidebar", if s.sidebar == SidebarState::Expanded { "open" } else { "rail" });
    }
}

/// The window is closed by the menu or a key: it waits for the contact files on their way (their
/// answer closes it, `on_files_done`), and says once what could not be written.
pub(crate) fn request_close(s: &mut ContactsApp, info: &mut CallbackInfo) {
    if holds_unsaved_form(s) {
        println!("AZCONTACTS_CLOSE_ASKS");
        return;
    }
    if s.server.page.holds_close() {
        println!("AZCONTACTS_CLOSE_WAITS");
        return;
    }
    match close_step(s) {
        MainClose::Close => info.close_window(),
        MainClose::Wait => println!("AZCONTACTS_CLOSE_WAITS"),
        MainClose::Tell => {
            let failed = s.queue.failures().len();
            s.notice = t_args("azcontacts-not-written-close", &[("count", Arg::from(failed))]);
        }
    }
}

/// The list's order the settings name (first names unless `sort` is `last`).
fn sort_of(settings: &AppSettings) -> SortBy {
    if settings.get("sort") == Some("last") {
        SortBy::Last
    } else {
        SortBy::First
    }
}

/// The vCard version an export writes (4.0 unless `export` is `3.0`).
fn export_version_of(settings: &AppSettings) -> Version {
    if settings.get("export") == Some("3.0") {
        Version::V3
    } else {
        Version::V4
    }
}

/// Cancel on the settings page put the settings back: the order and the export version follow.
fn reload_settings(app: &mut RefAny, _info: &mut CallbackInfo, settings: &AppSettings) {
    if let Some(mut s) = app.downcast_mut::<ContactsApp>() {
        s.sort = sort_of(settings);
        s.export_version = export_version_of(settings);
    };
}

extern "C" fn on_export_version(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        s.export_version = if state.selected_index == 1 { Version::V3 } else { Version::V4 };
        kit::set_value(&s.kit, info, "export", s.export_version.label());
    })
}

/// The selected contact is deleted (the question was answered yes): its file goes too, the selection
/// moves to the contact that takes its place in the list.
pub(crate) fn delete_selected(s: &mut ContactsApp, info: &mut CallbackInfo, app: &RefAny) {
    let Some(i) = s.selected_index() else {
        return;
    };
    let view = s.view();
    let pos = view.iter().position(|&x| x == i).unwrap_or(0);
    let removed = s.book.remove(i);
    if !server_book::remove(s, &removed.uid) {
        let key = store::contact_key(&removed.uid);
        let copies = s.folder.known.held_copies(&key);
        write_files(s, info, app, copies.into_iter().chain([key]).map(|key| Write::Delete { key }).collect());
    }
    server_book::go(s, info, app);
    let view = s.view();
    let next = view.get(pos.min(view.len().saturating_sub(1))).map(|&j| s.book[j].uid.clone());
    s.select(next);
    s.notice = t_args("azcontacts-deleted", &[("name", Arg::from(shown_name(&removed)))]);
}


// ==== Callbacks: the edit form ====

/// Runs `f` on the edit form, if the reading pane shows one.
fn with_form(app: &mut RefAny, info: &mut CallbackInfo, f: impl FnOnce(&mut Form)) -> Update {
    with_app(app, info, |s, _info, _| {
        if let Reading::Edit(form) = &mut s.reading {
            f(form);
        }
    })
}

/// A day picked on the birthday's calendar (or its month turned): the birthday is that day,
/// its year kept unknown when it was.
extern "C" fn on_birthday_picked(mut data: RefAny, mut info: CallbackInfo, state: DatePickerState) -> Update {
    with_form(&mut data, &mut info, |form| {
        let year_known = Birthday::parse(&form.birthday_text).is_none_or(|b| b.year.is_some());
        let year = i32::try_from(state.year).unwrap_or(2000);
        if let Some(b) = Birthday::picked(year, state.month, state.day, year_known) {
            form.birthday_text = b.to_form();
        }
    })
}

/// "Year unknown": the birthday loses its year, or gets the one the calendar shows.
extern "C" fn on_birthday_no_year(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    with_form(&mut data, &mut info, |form| {
        if let Some(b) = Birthday::parse(&form.birthday_text) {
            if let Some(next) = Birthday::picked(b.picker_year(), b.month, b.day, !state.checked) {
                form.birthday_text = next.to_form();
            }
        }
    })
}

/// The birth year typed.
extern "C" fn on_birthday_year(mut data: RefAny, mut info: CallbackInfo, state: NumberInputState) -> Update {
    with_form(&mut data, &mut info, |form| {
        let year = state.number.round();
        if !(1.0..=9999.0).contains(&year) {
            return;
        }
        if let Some(b) = Birthday::parse(&form.birthday_text) {
            // 29 February in a year without one: the 28th.
            let picked = Birthday::picked(year as i32, b.month, b.day, true)
                .or_else(|| Birthday::picked(year as i32, b.month, b.day.saturating_sub(1), true));
            if let Some(next) = picked {
                form.birthday_text = next.to_form();
            }
        }
    })
}

/// "Add a birthday": 1 January, year unknown, to change on the calendar.
extern "C" fn on_birthday_add(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_form(&mut data, &mut info, |form| {
        form.birthday_text = Birthday { year: None, month: 1, day: 1 }.to_form();
    })
}

fn set_field(form: &mut Form, field: FormField, value: String) {
    let d = &mut form.draft;
    match field {
        FormField::Given => d.given = value,
        FormField::Family => d.family = value,
        FormField::Org => d.org = value,
        FormField::Department => d.department = value,
        FormField::Title => d.title = value,
        FormField::Nickname => d.nickname = value,
        FormField::Birthday => form.birthday_text = value,
        FormField::NewGroup => form.new_group = value,
        FormField::Phone(i) => {
            if let Some(p) = d.phones.get_mut(i) {
                p.value = value;
            }
        }
        FormField::Email(i) => {
            if let Some(e) = d.emails.get_mut(i) {
                e.value = value;
            }
        }
        FormField::Street(i) => {
            if let Some(a) = d.addresses.get_mut(i) {
                a.street = value;
            }
        }
        FormField::Postcode(i) => {
            if let Some(a) = d.addresses.get_mut(i) {
                a.postcode = value;
            }
        }
        FormField::City(i) => {
            if let Some(a) = d.addresses.get_mut(i) {
                a.locality = value;
            }
        }
        FormField::Region(i) => {
            if let Some(a) = d.addresses.get_mut(i) {
                a.region = value;
            }
        }
        FormField::Country(i) => {
            if let Some(a) = d.addresses.get_mut(i) {
                a.country = value;
            }
        }
        FormField::CustomLabel(i) => {
            if let Some(f) = d.custom.get_mut(i) {
                f.label = value;
            }
        }
        FormField::CustomValue(i) => {
            if let Some(f) = d.custom.get_mut(i) {
                f.value = value;
            }
        }
        FormField::ImportPath | FormField::ImportGroup => {}
    }
}

/// A text field of the form or the import screen. The draft takes the text; the
/// window is not rebuilt (the field shows what was typed).
extern "C" fn on_form_text(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    let Some((mut app, field)) = data.downcast_ref::<FieldRef>().map(|f| (f.app.clone(), f.field)) else {
        return keep;
    };
    let value = state.get_text().as_str().to_string();
    let _ = with_app(&mut app, &mut info, |s, _info, _| match (&mut s.reading, field) {
        (Reading::Import(st), FormField::ImportPath) => {
            st.path = value;
            st.arrived = false;
        }
        (Reading::Import(st), FormField::ImportGroup) => st.group = value,
        (Reading::Edit(form), field) => set_field(form, field, value),
        _ => {}
    });
    keep
}

extern "C" fn on_notes(mut data: RefAny, mut info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let notes: String = state.get_text().to_string();
    let _ = with_form(&mut data, &mut info, |form| form.draft.notes = notes);
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_form_favorite(mut data: RefAny, mut info: CallbackInfo, state: SwitchState) -> Update {
    with_form(&mut data, &mut info, |form| form.draft.favorite = state.checked)
}

extern "C" fn on_label_change(mut data: RefAny, mut info: CallbackInfo, choice: usize) -> Update {
    let Some((mut app, kind, index)) = data.downcast_ref::<LabelRef>().map(|l| (l.app.clone(), l.kind, l.index)) else {
        return Update::DoNothing;
    };
    with_form(&mut app, &mut info, |form| {
        let d = &mut form.draft;
        let current = match kind {
            RowKind::Phone => d.phones.get(index).map(|p| p.label.clone()),
            RowKind::Email => d.emails.get(index).map(|e| e.label.clone()),
            RowKind::Address => d.addresses.get(index).map(|a| a.label.clone()),
            _ => None,
        };
        let Some(current) = current else {
            return;
        };
        // The same choices label_drop offered: the standard labels, then the row's own.
        let mut choices: Vec<String> = labels_for(kind).iter().map(|l| (*l).to_string()).collect();
        if !choices.contains(&current) && !current.is_empty() {
            choices.push(current);
        }
        let Some(label) = choices.get(choice).cloned() else {
            return;
        };
        match kind {
            RowKind::Phone => d.phones[index].label = label,
            RowKind::Email => d.emails[index].label = label,
            RowKind::Address => d.addresses[index].label = label,
            _ => {}
        }
    })
}

extern "C" fn on_add_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, kind)) = data.downcast_ref::<RowKindRef>().map(|r| (r.app.clone(), r.kind)) else {
        return Update::DoNothing;
    };
    with_form(&mut app, &mut info, |form| {
        let d = &mut form.draft;
        match kind {
            RowKind::Phone => {
                let label = if d.phones.is_empty() { "mobile" } else { "work" };
                d.phones.push(Labeled::new(label, ""));
            }
            RowKind::Email => {
                let label = if d.emails.is_empty() { "home" } else { "work" };
                d.emails.push(Labeled::new(label, ""));
            }
            RowKind::Address => d.addresses.push(Address {
                label: if d.addresses.is_empty() { "home".into() } else { "work".into() },
                ..Address::default()
            }),
            RowKind::Custom => d.custom.push(Labeled::new("", "")),
            RowKind::Group => {
                let group = form.new_group.trim().to_string();
                if !group.is_empty() && !form.draft.groups.contains(&group) {
                    form.draft.groups.push(group);
                }
                form.new_group.clear();
            }
        }
    })
}

extern "C" fn on_remove_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, kind, index)) = data.downcast_ref::<RowKindRef>().map(|r| (r.app.clone(), r.kind, r.index)) else {
        return Update::DoNothing;
    };
    with_form(&mut app, &mut info, |form| {
        let d = &mut form.draft;
        let len = match kind {
            RowKind::Phone => d.phones.len(),
            RowKind::Email => d.emails.len(),
            RowKind::Address => d.addresses.len(),
            RowKind::Custom => d.custom.len(),
            RowKind::Group => d.groups.len(),
        };
        if index >= len {
            return;
        }
        match kind {
            RowKind::Phone => {
                d.phones.remove(index);
            }
            RowKind::Email => {
                d.emails.remove(index);
            }
            RowKind::Address => {
                d.addresses.remove(index);
            }
            RowKind::Custom => {
                d.custom.remove(index);
            }
            RowKind::Group => {
                d.groups.remove(index);
            }
        }
    })
}

extern "C" fn on_remove_group(data: RefAny, info: CallbackInfo, _state: ChipState) -> Update {
    on_remove_row(data, info)
}

/// The draft as it is saved: empty rows dropped, the birthday from its text,
/// a group still in the "add" field added.
#[must_use]
pub fn finished_draft(form: &Form) -> (Contact, Vec<Text>) {
    let mut c = form.draft.clone();
    c.phones.retain(|p| !p.value.trim().is_empty());
    c.emails.retain(|e| !e.value.trim().is_empty());
    c.urls.retain(|u| !u.value.trim().is_empty());
    c.addresses.retain(|a| !a.is_empty());
    c.custom.retain(|f| !f.value.trim().is_empty());
    for p in c.phones.iter_mut().chain(c.emails.iter_mut()) {
        p.value = p.value.trim().to_string();
    }
    let group = form.new_group.trim();
    if !group.is_empty() && !c.groups.iter().any(|g| g == group) {
        c.groups.push(group.to_string());
    }
    c.birthday = Birthday::parse(&form.birthday_text);
    let problems = c.problems(Some(&form.birthday_text));
    (c, problems)
}

/// The form's `contact` with what another device changed in it while the form was open (`original` is
/// the contact the form was opened with), and the other version when both changed one field.
#[must_use]
pub fn with_changes_outside(book: &[Contact], original: Option<&Contact>, contact: Contact) -> (Contact, Option<Contact>) {
    let now = original.and_then(|o| book.iter().find(|c| c.uid == o.uid));
    match (original, now) {
        (Some(original), Some(now)) if now != original => {
            let (one, conflict) = Contact::merge(Some(original), &contact, now);
            (one, conflict.then(|| now.as_other()))
        }
        _ => (contact, None),
    }
}

extern "C" fn on_edit_save(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let Reading::Edit(form) = &mut s.reading else {
            return;
        };
        let original = form.original.clone();
        let (contact, problems) = finished_draft(form);
        if !problems.is_empty() {
            let said: Vec<String> = problems.iter().map(t_text).collect();
            println!("AZCONTACTS_PROBLEMS {}", said.join(" | "));
            form.problems = problems;
            return;
        }
        s.reading = Reading::Card;
        let (contact, other) = with_changes_outside(&s.book, original.as_ref(), contact);
        if let Some(other) = other {
            s.notice = t_args("azcontacts-both-kept", &[("name", Arg::from(shown_name(&other)))]);
            save_contact(s, info, handle, other);
        }
        save_contact(s, info, handle, contact);
    })
}

extern "C" fn on_edit_cancel(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        leave_reading(s);
    })
}

extern "C" fn on_edit_discard(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        s.reading = Reading::Card;
        s.server.forget_base();
    })
}

extern "C" fn on_edit_keep(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_form(&mut data, &mut info, |form| form.confirm_discard = false)
}

/// The image type of a picture file by its name.
#[must_use]
pub fn image_mime(path: &str) -> &'static str {
    let lower = path.to_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "image/jpeg"
    }
}

extern "C" fn on_photo_choose(mut data: RefAny, _info: CallbackInfo) -> Update {
    let app = data.clone();
    if data.downcast_ref::<ContactsApp>().is_none() {
        return Update::DoNothing;
    }
    let _request = FileDialog::open_file(
        label("azcontacts-choose-photo"),
        OptionString::None,
        OptionFileTypeList::None,
        app,
        on_photo_picked,
    );
    Update::DoNothing
}

/// The picture is read as it is picked (the dialog's answer arrives in a
/// callback, the file is small): the bytes become the card's data: URI.
extern "C" fn on_photo_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let path = PathBuf::from(path.as_string().as_str());
    with_app(&mut data, &mut info, |s, info, handle| {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        kit::spawn_file_jobs(
            info,
            folder,
            vec![FileJob::Get { key: name.to_string_lossy().into_owned() }],
            handle.clone(),
            TAG_PHOTO,
            on_photo_read,
        );
        s.notice = t_args("azcontacts-reading-file", &[("path", Arg::from(path.display().to_string()))]);
    })
}

const TAG_PHOTO: u64 = 5;

extern "C" fn on_photo_read(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, _info, _| {
        for outcome in reply.outcomes {
            if let FileOutcome::Got { key, result } = outcome {
                match result {
                    Ok(Some(bytes)) if bytes.len() <= 2 * 1024 * 1024 => {
                        if let Reading::Edit(form) = &mut s.reading {
                            form.draft.photo = azul_pim::data_uri::data_uri(image_mime(&key), &bytes);
                            s.notice = t("azcontacts-photo-done");
                        }
                    }
                    Ok(Some(_)) => s.notice = t("azcontacts-photo-too-large"),
                    Ok(None) => s.notice = t_args("azcontacts-file-missing", &[("file", Arg::from(key.as_str()))]),
                    // The file thread's own words.
                    Err(e) => s.notice = e,
                }
            }
        }
    })
}

extern "C" fn on_photo_remove(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_form(&mut data, &mut info, |form| form.draft.photo.clear())
}

// ==== Callbacks: import ====

extern "C" fn on_import_read(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let path = match &s.reading {
            Reading::Import(st) => st.path.trim().to_string(),
            _ => return,
        };
        if path.is_empty() {
            if let Reading::Import(st) = &mut s.reading {
                st.problems = vec![Text::key("azcontacts-import-type-path")];
            }
            return;
        }
        open_import_file(s, info, handle, &PathBuf::from(path));
    })
}

extern "C" fn on_import_choose(mut data: RefAny, _info: CallbackInfo) -> Update {
    let app = data.clone();
    if data.downcast_ref::<ContactsApp>().is_none() {
        return Update::DoNothing;
    }
    let _request = FileDialog::open_file(
        label("azcontacts-import-contacts"),
        OptionString::None,
        OptionFileTypeList::None,
        app,
        on_import_file_picked,
    );
    Update::DoNothing
}

extern "C" fn on_import_file_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing;
    };
    let path = PathBuf::from(path.as_string().as_str());
    with_app(&mut data, &mut info, |s, info, handle| open_import_file(s, info, handle, &path))
}

extern "C" fn on_import_toggle(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<ImportRowRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, _info, _| {
        if let Reading::Import(st) = &mut s.reading {
            if let Some(r) = st.rows.get_mut(index) {
                r.selected = state.checked;
            }
        }
    })
}

/// A CSV column mapped to another field: the preview's rows are made again.
extern "C" fn on_import_column(mut data: RefAny, mut info: CallbackInfo, choice: usize) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<ImportColumnRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    let Some(field) = crate::csv::Field::ALL.get(choice).copied() else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, _info, _| {
        let book = s.book.clone();
        if let Reading::Import(st) = &mut s.reading {
            if let Some(csv) = st.csv.as_mut() {
                if let Some(slot) = csv.mapping.get_mut(index) {
                    *slot = field;
                }
                let (rows, problems) = store::csv_preview(&csv.table, &csv.mapping, &book);
                st.rows = rows;
                st.problems = problems;
                println!("AZCONTACTS_IMPORT_PREVIEW {} {}", st.rows.len(), t_text(&store::import_summary(&st.rows)));
            }
        }
    })
}

extern "C" fn on_import_cancel(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| s.reading = Reading::Card)
}

extern "C" fn on_import_run(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let Reading::Import(st) = std::mem::replace(&mut s.reading, Reading::Card) else {
            return;
        };
        let group = st.group.trim().to_string();
        let mut writes = Vec::new();
        let mut first = None;
        let mut count = 0;
        let mut read_only = false;
        for row in st.rows.into_iter().filter(|r| r.selected) {
            let mut c = row.contact;
            store::ensure_uid(&mut c);
            if server_book::is_read_only(s, &c.uid) {
                read_only = true;
                continue;
            }
            if !group.is_empty() && !c.groups.contains(&group) {
                c.groups.push(group.clone());
            }
            // a contact that exists keeps the date it was added; a new one was added now
            match s.book.iter().position(|x| x.uid == c.uid) {
                Some(i) => {
                    carry_added(&s.book[i], &mut c);
                    // a contact of a server's address book has no file here: it is changed there
                    if s.server.has(&c.uid) {
                        server_book::store(s, &mut c);
                        s.book[i] = c.clone();
                        first.get_or_insert(c.uid.clone());
                        count += 1;
                        continue;
                    }
                    s.book[i] = c.clone();
                }
                None => {
                    mark_added(&mut c, now_secs());
                    s.book.push(c.clone());
                }
            }
            writes.push(put_contact(&c));
            first.get_or_insert(c.uid.clone());
            count += 1;
        }
        println!("AZCONTACTS_IMPORTED {count}");
        s.notice = t_args("azcontacts-imported", &[("count", Arg::from(count))]);
        if read_only {
            s.notice = format!("{} {}", s.notice, t("azcontacts-server-read-only"));
        }
        write_files(s, info, handle, writes);
        server_book::go(s, info, handle);
        if first.is_some() {
            s.select(first);
        }
    })
}

// ==== Callbacks: duplicates ====

fn with_merge(app: &mut RefAny, info: &mut CallbackInfo, f: impl FnOnce(&mut MergeState)) -> Update {
    with_app(app, info, |s, _info, _| {
        if let Reading::Merge(st) = &mut s.reading {
            f(st);
        }
    })
}

extern "C" fn on_merge_pick(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let Some((mut app, field)) = data.downcast_ref::<MergeRef>().map(|m| (m.app.clone(), m.field)) else {
        return Update::DoNothing;
    };
    let pick = if state.selected_index == 1 { Pick::B } else { Pick::A };
    with_merge(&mut app, &mut info, |st| match field {
        MergeField::Name => st.plan.name = pick,
        MergeField::Company => st.plan.company = pick,
        MergeField::Birthday => st.plan.birthday = pick,
        MergeField::Photo => st.plan.photo = pick,
        MergeField::Notes => st.plan.notes = pick,
    })
}

extern "C" fn on_merge_notes_both(mut data: RefAny, mut info: CallbackInfo, state: SwitchState) -> Update {
    with_merge(&mut data, &mut info, |st| st.plan.notes_both = state.checked)
}

extern "C" fn on_merge_prev(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_merge(&mut data, &mut info, |st| {
        if !st.pairs.is_empty() {
            st.index = (st.index + st.pairs.len() - 1) % st.pairs.len();
            st.plan = MergePlan::default();
        }
    })
}

extern "C" fn on_merge_next(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_merge(&mut data, &mut info, |st| {
        if !st.pairs.is_empty() {
            st.index = (st.index + 1) % st.pairs.len();
            st.plan = MergePlan::default();
        }
    })
}

/// The merge screen after the book changed: the pairs again, near the same place.
fn refresh_pairs(s: &mut ContactsApp, index: usize) {
    let pairs = s.duplicates();
    println!("AZCONTACTS_DUPLICATES {}", pairs.len());
    let index = index.min(pairs.len().saturating_sub(1));
    s.reading = Reading::Merge(MergeState {
        pairs,
        index,
        plan: MergePlan::default(),
    });
}

extern "C" fn on_merge_ignore(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        let Reading::Merge(st) = &s.reading else {
            return;
        };
        let Some(pair) = st.pairs.get(st.index).cloned() else {
            return;
        };
        let index = st.index;
        let (a, b) = (s.book[pair.a].uid.clone(), s.book[pair.b].uid.clone());
        s.ignored.push((a, b));
        let value = write_ignored(&s.ignored);
        kit::set_value(&s.kit, info, "ignored", &value);
        refresh_pairs(s, index);
    })
}

extern "C" fn on_merge_run(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let Reading::Merge(st) = &s.reading else {
            return;
        };
        let Some(pair) = st.pairs.get(st.index).cloned() else {
            return;
        };
        let (index, plan) = (st.index, st.plan);
        if [pair.a, pair.b].iter().any(|&i| server_book::is_read_only(s, &s.book[i].uid)) {
            s.notice = t("azcontacts-server-read-only");
            return;
        }
        let mut merged = dupes::merge(&s.book[pair.a], &s.book[pair.b], &plan);
        // two dates became one: the earlier
        keep_earliest_added(&mut merged);
        s.book[pair.a] = merged.clone();
        let other = s.book.remove(pair.b);
        // The other file goes once this one is written (`folder_answered`).
        s.merged_away.push((merged.key(), store::contact_key(&other.uid)));
        println!("AZCONTACTS_MERGED {}", merged.uid);
        s.notice = t_args("azcontacts-merged", &[("name", Arg::from(shown_name(&merged)))]);
        if !server_book::store_merged(s, &merged, other) {
            write_files(s, info, handle, vec![put_contact(&merged)]);
        }
        server_book::go(s, info, handle);
        s.selected = Some(merged.uid.clone());
        refresh_pairs(s, index);
    })
}

// ==== Keyboard ====

/// A command of the keys: the key's own handling is stopped (Mod+N is no letter in a field).
fn command(data: &mut RefAny, info: &mut CallbackInfo, action: Action) -> Update {
    info.prevent_default();
    actions::run(data, info, action)
}

extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit_ref) = data.downcast_ref::<ContactsApp>().map(|s| s.kit.clone()) else {
        return Update::DoNothing;
    };
    if let Some(update) = kit::handle_key(&kit_ref, &mut info) {
        return update;
    }
    if kit::settings_open(&kit_ref) {
        return Update::DoNothing;
    }
    let Some(key) = info.get_current_keyboard_state().current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let m = info.get_key_modifiers();
    let primary = m.primary_down();
    use azul::dom::VirtualKeyCode as K;
    match (key, primary, m.shift) {
        (K::N, true, _) => command(&mut data, &mut info, Action::New),
        (K::E, true, false) => command(&mut data, &mut info, Action::Edit),
        (K::E, true, true) => command(&mut data, &mut info, Action::ExportList),
        (K::P, true, _) => command(&mut data, &mut info, Action::PrintContact),
        (K::S, true, _) => {
            info.prevent_default();
            on_edit_save(data, info)
        }
        (K::I, true, _) => command(&mut data, &mut info, Action::Import),
        (K::D, true, _) => command(&mut data, &mut info, Action::Duplicates),
        (K::Escape, false, _) => with_app(&mut data, &mut info, |s, _info, _| {
            // a sheet or the question closes first, then the screen over the list
            if s.sheet.is_some() || s.confirm_delete {
                s.sheet = None;
                s.confirm_delete = false;
            } else {
                leave_reading(s);
            }
        }),
        (K::Up | K::Down, false, _) => with_app(&mut data, &mut info, |s, info, _| {
            if !matches!(s.reading, Reading::Card) {
                return;
            }
            // the list owns the arrow keys: the engine's own scroll of the box under the pointer must not follow them
            info.prevent_default();
            let list = s.list();
            let Some(next) = nav::step(&list.view, s.selected_index(), key == K::Down) else {
                return;
            };
            let uid = s.book[next].uid.clone();
            s.select(Some(uid.clone()));
            // the choice holds until the list is scrolled on; the row comes into view
            if let Some(row) = nav::row_of(&list.rows, next) {
                s.scroll.chose(row);
            }
            crate::ui_list::show_row(info, &uid);
        }),
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ui_test.rs"]
pub(crate) mod ui_test;
