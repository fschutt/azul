//! What an export holds, whatever service wrote it: the items, and what could not become one.

use std::fmt;

use azcal_core::ics;
use azcontacts_core::contact::Contact;
use azul_appkit::phrase::Phrase;
use azul_pim::task::Task;

/// What an item becomes. Each app takes its own kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Notes,
    Tasks,
    Contacts,
    Events,
    Pictures,
    Files,
}

impl Kind {
    pub const ALL: [Kind; 6] = [Kind::Notes, Kind::Tasks, Kind::Contacts, Kind::Events, Kind::Pictures, Kind::Files];

    /// The message of the resources that names it (`{ $count } notes`).
    #[must_use]
    pub const fn message_id(self) -> &'static str {
        match self {
            Kind::Notes => "azimport-kind-notes",
            Kind::Tasks => "azimport-kind-tasks",
            Kind::Contacts => "azimport-kind-contacts",
            Kind::Events => "azimport-kind-events",
            Kind::Pictures => "azimport-kind-pictures",
            Kind::Files => "azimport-kind-files",
        }
    }

    /// The app that takes it.
    #[must_use]
    pub const fn app(self) -> &'static str {
        match self {
            Kind::Notes => "AzNotes",
            Kind::Tasks => "AzTasks",
            Kind::Contacts => "AzContacts",
            Kind::Events => "AzCalendar",
            Kind::Pictures => "AzPhoto",
            Kind::Files => "AzDrive",
        }
    }
}

/// Who wrote the export. The names are product names: the same in every language.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Service {
    ICloudNotes,
    GoogleKeep,
    GoogleTasks,
    GooglePhotos,
    Google,
    Notion,
    Trello,
    Todoist,
    WhatsApp,
    Telegram,
    Outlook,
    /// Files with no service of their own: `.vcf`, `.ics`, `.md`.
    Plain,
}

impl Service {
    pub const ALL: [Service; 12] = [
        Service::ICloudNotes,
        Service::GoogleKeep,
        Service::GoogleTasks,
        Service::GooglePhotos,
        Service::Google,
        Service::Notion,
        Service::Trello,
        Service::Todoist,
        Service::WhatsApp,
        Service::Telegram,
        Service::Outlook,
        Service::Plain,
    ];

    /// Whether the service gives every item an id for life: two items with one id are then one item, exported twice.
    #[must_use]
    pub const fn ids_for_life(self) -> bool {
        matches!(self, Service::ICloudNotes | Service::GoogleTasks | Service::Notion | Service::Trello)
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Service::ICloudNotes => "iCloud Notes",
            Service::GoogleKeep => "Google Keep",
            Service::GoogleTasks => "Google Tasks",
            Service::GooglePhotos => "Google Photos",
            Service::Google => "Google Takeout",
            Service::Notion => "Notion",
            Service::Trello => "Trello",
            Service::Todoist => "Todoist",
            Service::WhatsApp => "WhatsApp",
            Service::Telegram => "Telegram",
            Service::Outlook => "Outlook",
            Service::Plain => "Import",
        }
    }

    /// Its word in the ids of the imported items. It never changes: an id made from another word is another item.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Service::ICloudNotes => "icloud-notes",
            Service::GoogleKeep => "google-keep",
            Service::GoogleTasks => "google-tasks",
            Service::GooglePhotos => "google-photos",
            Service::Google => "google",
            Service::Notion => "notion",
            Service::Trello => "trello",
            Service::Todoist => "todoist",
            Service::WhatsApp => "whatsapp",
            Service::Telegram => "telegram",
            Service::Outlook => "outlook",
            Service::Plain => "plain",
        }
    }
}

impl fmt::Display for Service {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Where the bytes of an item are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    Bytes(Vec<u8>),
    /// The entry of the bundle with this index; its size as the archive says it.
    Entry { index: usize, size: u64 },
}

impl Body {
    #[must_use]
    pub fn size(&self) -> u64 {
        match self {
            Body::Bytes(bytes) => bytes.len() as u64,
            Body::Entry { size, .. } => *size,
        }
    }
}

/// A file that belongs to a note or a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    /// Its name as the service has it (made safe when it becomes a file name).
    pub name: String,
    pub body: Body,
}

/// The mark in a note's Markdown where the path of its asset `n` goes. The control character cannot come from an export: the readers
/// drop control characters from text.
#[must_use]
pub fn asset_mark(n: usize) -> String {
    format!("\u{1}asset{n}\u{1}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteItem {
    pub service: Service,
    /// What tells this note from every other one of the service, the same in every export of it.
    pub source_id: String,
    /// The notebook under the service's own (`Work/Plans`); empty: the service's notebook itself.
    pub notebook: String,
    pub title: String,
    /// The text; [`asset_mark`]s stand for the assets.
    pub markdown: String,
    pub created: Option<u64>,
    pub modified: Option<u64>,
    /// When this copy of it was made at the service, if the export says so: of two copies whose own dates say nothing the later one is newer.
    pub exported: Option<u64>,
    /// How much this copy is to be doubted: 0 not at all, 1 nothing told whether its text is its own, 2 it has no text. A copy never takes the
    /// place of one that is doubted less.
    pub doubt: u8,
    pub tags: Vec<String>,
    pub pinned: bool,
    /// Lines of the page's own front matter, kept as they are (an Obsidian `aliases:`).
    pub front: Vec<String>,
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskItem {
    pub service: Service,
    pub source_id: String,
    /// The list: what tells it from the service's other lists, its name, the group it stands in.
    pub list_id: String,
    pub list_name: String,
    pub group: String,
    /// The task; its `id` and `list` are set by the plan.
    pub task: Task,
    pub assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactItem {
    pub service: Service,
    pub contact: Contact,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventItem {
    pub service: Service,
    /// The calendar's name (`X-WR-CALNAME`, else the file's).
    pub calendar: String,
    pub event: ics::Imported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileItem {
    pub service: Service,
    /// A picture or film (the Pictures folder) or any other file (Documents).
    pub picture: bool,
    /// The folders under the service's own.
    pub folders: Vec<String>,
    pub name: String,
    pub body: Body,
    pub crc: Option<u32>,
    /// When it was taken or last changed, seconds since 1970.
    pub modified: Option<u64>,
}

/// Why something was not taken over, or not as it was.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Why {
    /// The name leads out of the archive, or is none.
    UnsafeName,
    /// A link, not a file.
    Link,
    Encrypted,
    /// The archive unpacks to far more than it weighs, or its entries share their bytes.
    Suspicious,
    TooLarge { limit_mib: u64 },
    /// More of them than an app holds.
    TooMany { limit: usize },
    /// It cannot be read (what the reader says).
    Unreadable(String),
    /// The name is there twice in one archive; one of them can be read.
    SameNameTwice,
    /// The export has only a link or a name for it, not the file.
    NotInExport,
    /// A part of the export (`-003.zip`) is not among the files.
    PartMissing,
    /// It was in the trash at the service.
    Trashed,
    /// It has no date or no title an app could keep.
    Empty,
    /// The event lasts longer than one in AzCalendar can.
    TooLong,
    /// A list of what macOS or Windows leave in archives.
    SystemFile,
    /// The free space does not hold it.
    NoRoom,
    /// The export has the same thing twice: it is here once.
    TwiceInExport,
    /// The export has it twice, in two versions: the newer one is taken.
    OlderCopy,
    /// A list without a single item.
    EmptyList,
    /// Fields the service has and the app does not (their names).
    FieldsLeft(String),
    /// Only one reminder of several.
    OtherReminders,
    /// Undo keeps it: a later import wrote it (again).
    LaterImport,
    /// Undo keeps it: the import was cut off, and nothing tells whether the file is as it was imported.
    Unsure,
    /// Undo keeps it: it was changed after the import.
    ChangedSince,
    /// Undo keeps the list or calendar: something else is in it now.
    InUse,
    /// The import was stopped before it.
    NotReached,
    /// Writing it failed (what the disk says).
    NotWritten(String),
    /// It is a setting or a hook of a git repository, and git starts the programs that these name.
    GitSettings,
    /// The page showed text outside the area the person recorded for the browser extension (how many characters).
    NotRecorded(u64),
    /// The browser extension waited for a text and the page showed none.
    NoText,
    /// Another copy of it in the export has the text this one lacks: that one is taken.
    BetterCopy,
    /// The text of this one is, word for word, the text of another one: perhaps it was a word of the page.
    SameText,
    /// The page still changed the text while it was read.
    StillChanging,
    /// The browser extension could not save a file the page showed (its reason).
    NotSaved(String),
    /// A format of the service that is not read (`what` names the one that is).
    OtherFormat { wanted: &'static str },
    // From here on the item IS taken over, with a difference.
    /// The folder is a git repository, and its `HEAD` has the name `_HEAD` here. So git reads nothing in it until the person has looked and renames the file.
    GitHead,
    /// The repeat rule stays behind; the text of it is in the notes.
    RepeatAsText,
    /// The date could not be read; its text is in the notes.
    DateAsText,
    /// The export says only dates, no rule.
    RepeatUnknown,
    /// Day and month could be the other way round.
    DateOrder,
    /// It runs past midnight: it ends at 23:59 here.
    PastMidnight,
    /// Its time zone is not in the file: the times are as written.
    ZoneUnknown,
    /// Only the first date of a series.
    FirstDateOnly,
    /// The title, the location or the notes were too long: the end is missing.
    TextCut,
    /// It has more attendees than an event holds: the last ones are missing.
    GuestsLeft,
    /// Its reminder is too long before it: it has none here.
    NoReminder,
    /// These fields (their names) are in the notes, as text.
    InNotes(String),
    /// Its title is shortened; it stands in full in the text.
    Shortened,
    /// The page showed neither an id nor a title: nothing tells whether the text belongs to this entry of the list.
    NotCompared,
    /// Links between pages lead to the old service.
    LinksKept,
    /// The service leaves something out of its export by itself (completed tasks, older comments).
    ServiceLeavesOut(&'static str),
}

impl Why {
    /// Whether the thing is missing here (else it is here, with a difference).
    #[must_use]
    pub const fn is_lost(&self) -> bool {
        !matches!(
            self,
            Why::GitHead
                | Why::RepeatAsText
                | Why::DateAsText
                | Why::RepeatUnknown
                | Why::DateOrder
                | Why::PastMidnight
                | Why::ZoneUnknown
                | Why::FirstDateOnly
                | Why::TextCut
                | Why::GuestsLeft
                | Why::NoReminder
                | Why::LinksKept
                | Why::InNotes(_)
                | Why::Shortened
                | Why::NotCompared
                | Why::BetterCopy
                | Why::SameText
                | Why::StillChanging
                | Why::TwiceInExport
        )
    }

    /// The words of it (keys of the resources).
    #[must_use]
    pub fn phrase(&self) -> Phrase {
        match self {
            Why::UnsafeName => Phrase::new("azimport-why-unsafe-name"),
            Why::Link => Phrase::new("azimport-why-link"),
            Why::Encrypted => Phrase::new("azimport-why-encrypted"),
            Why::Suspicious => Phrase::new("azimport-why-suspicious"),
            Why::TooLarge { limit_mib } => Phrase::new("azimport-why-too-large").arg("limit", *limit_mib),
            Why::TooMany { limit } => Phrase::new("azimport-why-too-many").arg("limit", *limit),
            Why::Unreadable(said) => Phrase::new("azimport-why-unreadable").arg("said", said.as_str()),
            Why::NoText => Phrase::new("azimport-why-no-text"),
            Why::BetterCopy => Phrase::new("azimport-why-better-copy"),
            Why::SameText => Phrase::new("azimport-why-same-text"),
            Why::StillChanging => Phrase::new("azimport-why-still-changing"),
            Why::NotCompared => Phrase::new("azimport-why-not-compared"),
            Why::NotSaved(said) => Phrase::new("azimport-why-not-saved").arg("said", said.as_str()),
            Why::NotRecorded(count) => Phrase::new("azimport-why-not-recorded").arg("count", *count),
            Why::SameNameTwice => Phrase::new("azimport-why-same-name-twice"),
            Why::NotInExport => Phrase::new("azimport-why-not-in-export"),
            Why::PartMissing => Phrase::new("azimport-why-part-missing"),
            Why::Trashed => Phrase::new("azimport-why-trashed"),
            Why::Empty => Phrase::new("azimport-why-empty"),
            Why::SystemFile => Phrase::new("azimport-why-system-file"),
            Why::NoRoom => Phrase::new("azimport-why-no-room"),
            Why::TwiceInExport => Phrase::new("azimport-why-twice-in-export"),
            Why::ChangedSince => Phrase::new("azimport-why-changed-since"),
            Why::OlderCopy => Phrase::new("azimport-why-older-copy"),
            Why::EmptyList => Phrase::new("azimport-why-empty-list"),
            Why::FieldsLeft(names) => Phrase::new("azimport-why-fields-left").arg("fields", names.as_str()),
            Why::OtherReminders => Phrase::new("azimport-why-other-reminders"),
            Why::LaterImport => Phrase::new("azimport-why-later-import"),
            Why::Unsure => Phrase::new("azimport-why-unsure"),
            Why::InNotes(names) => Phrase::new("azimport-why-in-notes").arg("fields", names.as_str()),
            Why::Shortened => Phrase::new("azimport-why-shortened"),
            Why::InUse => Phrase::new("azimport-why-in-use"),
            Why::NotReached => Phrase::new("azimport-why-not-reached"),
            Why::NotWritten(said) => Phrase::new("azimport-why-not-written").arg("said", said.as_str()),
            Why::GitSettings => Phrase::new("azimport-why-git-settings"),
            Why::GitHead => Phrase::new("azimport-why-git-head"),
            Why::OtherFormat { wanted } => Phrase::new("azimport-why-other-format").arg("wanted", *wanted),
            Why::RepeatAsText => Phrase::new("azimport-why-repeat-as-text"),
            Why::DateAsText => Phrase::new("azimport-why-date-as-text"),
            Why::RepeatUnknown => Phrase::new("azimport-why-repeat-unknown"),
            Why::DateOrder => Phrase::new("azimport-why-date-order"),
            Why::PastMidnight => Phrase::new("azimport-why-past-midnight"),
            Why::ZoneUnknown => Phrase::new("azimport-why-zone-unknown"),
            Why::FirstDateOnly => Phrase::new("azimport-why-first-date-only"),
            Why::TooLong => Phrase::new("azimport-why-too-long"),
            Why::TextCut => Phrase::new("azimport-why-text-cut"),
            Why::GuestsLeft => Phrase::new("azimport-why-guests-left"),
            Why::NoReminder => Phrase::new("azimport-why-no-reminder"),
            Why::LinksKept => Phrase::new("azimport-why-links-kept"),
            Why::ServiceLeavesOut(key) => Phrase::new(key),
        }
    }
}

/// One line of "not taken over": what, why, and how many of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    pub what: String,
    pub why: Why,
    pub count: usize,
}

impl Left {
    #[must_use]
    pub fn one(what: impl Into<String>, why: Why) -> Left {
        Left { what: what.into(), why, count: 1 }
    }

    #[must_use]
    pub fn many(what: impl Into<String>, why: Why, count: usize) -> Left {
        Left { what: what.into(), why, count }
    }
}

/// Everything the readers found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub notes: Vec<NoteItem>,
    pub tasks: Vec<TaskItem>,
    pub contacts: Vec<ContactItem>,
    pub events: Vec<EventItem>,
    pub files: Vec<FileItem>,
    pub left: Vec<Left>,
}

impl Found {
    #[must_use]
    pub fn count(&self, kind: Kind) -> usize {
        match kind {
            Kind::Notes => self.notes.len(),
            Kind::Tasks => self.tasks.len(),
            Kind::Contacts => self.contacts.len(),
            Kind::Events => self.events.len(),
            Kind::Pictures => self.files.iter().filter(|f| f.picture).count(),
            Kind::Files => self.files.iter().filter(|f| !f.picture).count(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        Kind::ALL.iter().all(|k| self.count(*k) == 0)
    }
}
