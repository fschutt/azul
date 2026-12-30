//! The one task store of the Azlin apps: the tasks, the lists and the settings, and their
//! files. AzTasks edits them; AzCalendar's and (later) AzMail's To-Do bars read and write the
//! same files. Moved here from AzTasks' `model.rs`:
//! AzCalendar used to write its own `azcalendar.task` files under the same layout, which AzTasks
//! refused; [`crate::task_store`] migrates them.
//!
//! Durable data is files in the per-user layout the S3 bucket will have (the azlin cloud
//! storage split), written through `azlin-storage`'s `Drive`:
//!
//! ```text
//! tasks/settings.json                         the task settings
//! tasks/<list id>/list.json                   a list: name, colour, order, group
//! tasks/<list id>/<task id>.json              a task
//! tasks/<list id>/<task id>/<file name>       a task's attachments, next to it
//! ```
//!
//! Ids are version 4 UUIDs (`[0-9a-f-]`); every key is checked to stay inside `tasks/`.
//! Dates and times are the user's wall clock (no time zone in the files), as AzCalendar keeps
//! them: `"due": "2026-10-02"`, `"time": "09:00"`, `"created": "2026-10-01T08:15:00"`. Only the date of
//! the last change is a moment in UTC, `"changed": "2026-09-30T16:12:40Z"`: devices in two time zones
//! compare it ([`crate::task_merge`]).
//!
//! A task file, version 1 (empty or default fields are left out; the format is named after
//! AzTasks, which wrote it first):
//!
//! ```json
//! {
//!   "format": "aztasks.task", "version": 1,
//!   "id": "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a", "list": "9d4c1f3a-...",
//!   "title": "Pay rent", "notes": "Transfer from the joint account",
//!   "due": "2026-10-02", "time": "09:00",
//!   "repeat": { "every": 1, "unit": "month", "day": 2 },
//!   "reminder": { "before_minutes": 15 }, "reminded": "2026-09-02T08:45:00",
//!   "priority": "high", "flagged": true, "tags": ["home"],
//!   "subtasks": [ { "id": "s1", "title": "Check the amount", "done": true } ],
//!   "attachments": [ { "name": "contract.pdf", "size": 48213 } ],
//!   "order": 3072,
//!   "created": "2026-09-01T10:00:00", "changed": "2026-09-30T16:12:40Z",
//!   "completed": "2026-10-02T09:03:11",
//!   "started": "2026-10-01T08:00:00",
//!   "kept": [ { "field": "title", "value": "Pay the rent" } ]
//! }
//! ```
//!
//! `kept` holds what lost when two devices changed one field at the same time
//! ([`crate::task_merge`]), until the user takes it or drops it.
//!
//! A file with a higher `version` was written by a newer app and is left alone, never
//! guessed at; fields this version does not know are ignored.

use std::{collections::HashSet, fmt};

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, SubsecRound, Utc, Weekday};
use serde::{Deserialize, Serialize};

use crate::{
    ahead::{dated_at, Dated},
    dates::{in_the_calendar, weekday_from_key, weekday_key},
    repeat::{self, Repeat, Unit},
};

/// The `format` of a task file.
pub const TASK_FORMAT: &str = "aztasks.task";
/// The `format` of a task file AzCalendar's To-Do bar wrote before the store was shared
/// (`{"format": "azcalendar.task", "version": 1, "id", "title", "done"}`): read, never written.
pub const CALENDAR_TASK_FORMAT: &str = "azcalendar.task";
/// The `format` of a list file.
pub const LIST_FORMAT: &str = "aztasks.list";
/// The `format` of the settings file.
pub const SETTINGS_FORMAT: &str = "aztasks.settings";
/// The version this AzTasks writes, and the newest it reads.
pub const VERSION: u64 = 1;
/// The folder (key prefix) of every AzTasks file.
pub const TASKS_DIR: &str = "tasks";
/// A list's own file in its folder.
pub const LIST_FILE: &str = "list.json";
/// The settings file's key.
pub const SETTINGS_KEY: &str = "tasks/settings.json";

const DATE_FORMAT: &str = "%Y-%m-%d";
const TIME_FORMAT: &str = "%H:%M";
const STAMP_FORMAT: &str = "%Y-%m-%dT%H:%M:%S";

// ==== Priority ====

/// A task's priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Priority {
    #[default]
    None,
    Low,
    Medium,
    High,
}

impl Priority {
    /// Lowest first, as the priority control lists them.
    pub const ALL: [Priority; 4] = [
        Priority::None,
        Priority::Low,
        Priority::Medium,
        Priority::High,
    ];

    /// The name in a task file.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Priority::None => "none",
            Priority::Low => "low",
            Priority::Medium => "medium",
            Priority::High => "high",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Priority> {
        Priority::ALL.into_iter().find(|p| p.name() == name)
    }

    /// "None", "Low", "Medium", "High".
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Priority::None => "None",
            Priority::Low => "Low",
            Priority::Medium => "Medium",
            Priority::High => "High",
        }
    }

    /// Its word in azlin-appkit's resources (`kit-task-priority-high`): an app says it in the
    /// window's language.
    #[must_use]
    pub fn message_id(self) -> &'static str {
        match self {
            Priority::None => "kit-task-priority-none",
            Priority::Low => "kit-task-priority-low",
            Priority::Medium => "kit-task-priority-medium",
            Priority::High => "kit-task-priority-high",
        }
    }

    /// The row's mark: nothing, `!`, `!!`, `!!!`.
    #[must_use]
    pub fn mark(self) -> &'static str {
        match self {
            Priority::None => "",
            Priority::Low => "!",
            Priority::Medium => "!!",
            Priority::High => "!!!",
        }
    }

    /// The position in [`Priority::ALL`].
    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }

    /// The priority at `index` of [`Priority::ALL`] (`None` past the end).
    #[must_use]
    pub fn from_index(index: usize) -> Priority {
        Priority::ALL.get(index).copied().unwrap_or_default()
    }
}

// ==== Task ====

/// One step of a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtask {
    pub id: String,
    pub title: String,
    pub done: bool,
}

/// A file attached to a task: `tasks/<list>/<task>/<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    /// Bytes.
    pub size: u64,
}

/// The value of a field that another device's change of the same field won over: `field` as the file
/// names it (`title`, `notes`, `due`, ...), the value as text ([`crate::task_merge`] reads it back).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub field: String,
    pub value: String,
}

/// When a task reminds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reminder {
    /// At this moment.
    At(NaiveDateTime),
    /// This many minutes before the due time (a date without a time: before the
    /// settings' reminder time on that day). Moves with the due date.
    Before(i64),
}

/// A task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// A version 4 UUID, the name of the task's file.
    pub id: String,
    /// The id of the task's list (its folder).
    pub list: String,
    pub title: String,
    pub notes: String,
    pub due: Option<NaiveDate>,
    /// The due time; only with a due date.
    pub due_time: Option<NaiveTime>,
    pub repeat: Option<Repeat>,
    pub reminder: Option<Reminder>,
    /// The reminder moment that was already shown (so a restart does not show it again);
    /// a changed reminder or due date reminds again.
    pub reminded: Option<NaiveDateTime>,
    pub priority: Priority,
    pub flagged: bool,
    /// Without `#`, each once (case-insensitively).
    pub tags: Vec<String>,
    pub subtasks: Vec<Subtask>,
    pub attachments: Vec<Attachment>,
    /// The manual order in its list, ascending.
    pub order: i64,
    pub created: NaiveDateTime,
    /// When it was changed last ([`Task::touch`]); `None`: it is as it was made.
    pub changed: Option<DateTime<Utc>>,
    pub completed: Option<NaiveDateTime>,
    /// An open task someone works on: since when (a board's "Doing" column; iCalendar's
    /// `STATUS:IN-PROCESS`). `None`: not started.
    pub started: Option<NaiveDateTime>,
    /// What lost a conflict with another device, oldest first.
    pub kept: Vec<Kept>,
}

impl Task {
    /// A new open task with nothing set but its title.
    #[must_use]
    pub fn new(id: String, list: String, title: String, now: NaiveDateTime) -> Task {
        Task {
            id,
            list,
            title,
            notes: String::new(),
            due: None,
            due_time: None,
            repeat: None,
            reminder: None,
            reminded: None,
            priority: Priority::None,
            flagged: false,
            tags: Vec::new(),
            subtasks: Vec::new(),
            attachments: Vec::new(),
            order: 0,
            created: now,
            changed: None,
            completed: None,
            started: None,
            kept: Vec::new(),
        }
    }

    /// The task was changed at `now`. A device whose clock is a little behind still marks its change as
    /// newer than the version it changed. A stamp that is still to come (another device's clock is
    /// wrong) goes: every later change would have it too, and nobody could tell which is newer.
    pub fn touch(&mut self, now: DateTime<Utc>) {
        // The file has whole seconds: what is shown is what is read back.
        let now = now.trunc_subsecs(0);
        self.changed = Some(match self.changed.map(|last| (last, dated_at(last, now))) {
            Some((last, Dated::Honest)) => last.max(now),
            Some((_, Dated::StillToCome)) | None => now,
        });
    }

    /// The id of the occurrence that follows this one: the same on every device, so that two that
    /// complete the task leave one next occurrence and not two.
    #[must_use]
    pub fn next_id(&self) -> String {
        let due = self.due.map(format_date).unwrap_or_default();
        crate::shared_files::derived_id(&[b"next occurrence", self.id.as_bytes(), due.as_bytes()])
    }

    #[must_use]
    pub fn is_done(&self) -> bool {
        self.completed.is_some()
    }

    /// The task's file key.
    #[must_use]
    pub fn key(&self) -> String {
        task_key(&self.list, &self.id)
    }

    /// `(done, total)` of the steps, `None` without steps.
    #[must_use]
    pub fn subtask_progress(&self) -> Option<(usize, usize)> {
        if self.subtasks.is_empty() {
            return None;
        }
        let done = self.subtasks.iter().filter(|s| s.done).count();
        Some((done, self.subtasks.len()))
    }

    /// Whether the task carries `tag` (with or without `#`, any case).
    #[must_use]
    pub fn has_tag(&self, tag: &str) -> bool {
        let tag = normalize_tag(tag);
        self.tags
            .iter()
            .any(|t| t.to_lowercase() == tag.to_lowercase())
    }

    /// Adds `tag` (without its `#`); `false` when it is empty or already there.
    pub fn add_tag(&mut self, tag: &str) -> bool {
        let tag = normalize_tag(tag);
        if tag.is_empty() || self.has_tag(&tag) {
            return false;
        }
        self.tags.push(tag);
        true
    }

    /// The tags become `tokens` (a token field's, in its order): each without its `#`, once
    /// (any case), the empty ones left out; `false` when that changed nothing.
    pub fn set_tags<'a>(&mut self, tokens: impl IntoIterator<Item = &'a str>) -> bool {
        let before = std::mem::take(&mut self.tags);
        for token in tokens {
            self.add_tag(token);
        }
        self.tags != before
    }

    /// Removes `tag`; `false` when the task did not carry it.
    pub fn remove_tag(&mut self, tag: &str) -> bool {
        let tag = normalize_tag(tag).to_lowercase();
        let before = self.tags.len();
        self.tags.retain(|t| t.to_lowercase() != tag);
        self.tags.len() != before
    }

    /// The task a completed repeating task leaves behind: the next occurrence
    /// ([`repeat::next_occurrence`]) under `new_id`, open, its steps not done, its reminder
    /// moved by as many days as the due date, no attachments (they stay with the completed
    /// task's files). `None` for a task that does not repeat, or whose next date would be after the year 9999.
    #[must_use]
    pub fn spawn_next(
        &self,
        new_id: String,
        completed_on: NaiveDate,
        today: NaiveDate,
        now: NaiveDateTime,
    ) -> Option<Task> {
        let repeat = self.repeat.as_ref()?;
        let due = self.due.unwrap_or(completed_on);
        let rule = repeat.clone().anchored(due);
        let next_due = repeat::next_occurrence(&rule, due, completed_on, today)?;
        let shift = next_due - due;
        let mut next = self.clone();
        next.id = new_id;
        next.due = Some(next_due);
        next.repeat = Some(rule);
        next.completed = None;
        next.started = None;
        next.reminded = None;
        next.reminder = self.reminder.and_then(|r| match r {
            // a moment after the year 9999 cannot be written: that reminder is left out
            Reminder::At(at) => at
                .checked_add_signed(shift)
                .filter(|at| in_the_calendar(at.date()).is_some())
                .map(Reminder::At),
            before => Some(before),
        });
        for step in &mut next.subtasks {
            step.done = false;
        }
        next.attachments = Vec::new();
        next.kept = Vec::new();
        next.created = now;
        next.changed = None;
        Some(next)
    }
}

impl Task {
    /// Completes the task at `now` on the user's wall, which is the moment `at`. A repeating task hands back its next occurrence
    /// ([`Task::spawn_next`] under `new_id`), which takes the rule: the completed one keeps none,
    /// so opening it again does not make a second one. What AzTasks' check box and every To-Do
    /// bar do.
    pub fn complete(&mut self, new_id: String, now: NaiveDateTime, at: DateTime<Utc>) -> Option<Task> {
        self.completed = Some(now);
        self.touch(at);
        let mut next = self.spawn_next(new_id, now.date(), now.date(), now)?;
        next.touch(at);
        self.repeat = None;
        Some(next)
    }

    /// Opens a completed task again at the moment `at`.
    pub fn reopen(&mut self, at: DateTime<Utc>) {
        self.completed = None;
        self.touch(at);
    }

    /// Marks the task started (it keeps the first start) or not started, at `now` on the user's wall, which is the moment `at`.
    pub fn set_started(&mut self, started: bool, now: NaiveDateTime, at: DateTime<Utc>) {
        match (started, self.started) {
            (true, Some(_)) => return,
            (true, None) => self.started = Some(now),
            (false, None) => return,
            (false, Some(_)) => self.started = None,
        }
        self.touch(at);
    }
}

/// A tag as a task keeps it: trimmed, without its leading `#`s.
#[must_use]
pub fn normalize_tag(tag: &str) -> String {
    tag.trim().trim_start_matches('#').trim().to_string()
}

// ==== List ====

/// A list's colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ListColor {
    #[default]
    Blue,
    Green,
    Red,
    Orange,
    Purple,
    Teal,
    Gray,
    Pink,
}

impl ListColor {
    pub const ALL: [ListColor; 8] = [
        ListColor::Blue,
        ListColor::Green,
        ListColor::Red,
        ListColor::Orange,
        ListColor::Purple,
        ListColor::Teal,
        ListColor::Gray,
        ListColor::Pink,
    ];

    /// The name in a list file.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            ListColor::Blue => "blue",
            ListColor::Green => "green",
            ListColor::Red => "red",
            ListColor::Orange => "orange",
            ListColor::Purple => "purple",
            ListColor::Teal => "teal",
            ListColor::Gray => "gray",
            ListColor::Pink => "pink",
        }
    }

    /// The colour a file names; blue for a name this version does not know.
    #[must_use]
    pub fn from_name(name: &str) -> ListColor {
        ListColor::ALL
            .into_iter()
            .find(|c| c.name() == name)
            .unwrap_or_default()
    }

    /// "Blue", "Green", ...
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ListColor::Blue => "Blue",
            ListColor::Green => "Green",
            ListColor::Red => "Red",
            ListColor::Orange => "Orange",
            ListColor::Purple => "Purple",
            ListColor::Teal => "Teal",
            ListColor::Gray => "Gray",
            ListColor::Pink => "Pink",
        }
    }

    /// Its word in azlin-appkit's resources (`kit-task-color-teal`).
    #[must_use]
    pub fn message_id(self) -> &'static str {
        match self {
            ListColor::Blue => "kit-task-color-blue",
            ListColor::Green => "kit-task-color-green",
            ListColor::Red => "kit-task-color-red",
            ListColor::Orange => "kit-task-color-orange",
            ListColor::Purple => "kit-task-color-purple",
            ListColor::Teal => "kit-task-color-teal",
            ListColor::Gray => "kit-task-color-gray",
            ListColor::Pink => "kit-task-color-pink",
        }
    }

    /// The colour's dot: `#rrggbb` for the light mode, a lighter twin for the dark one.
    #[must_use]
    pub fn hex(self, dark: bool) -> &'static str {
        match (self, dark) {
            (ListColor::Blue, false) => "#2f6fd6",
            (ListColor::Blue, true) => "#7aa7f0",
            (ListColor::Green, false) => "#2e8b57",
            (ListColor::Green, true) => "#76c893",
            (ListColor::Red, false) => "#c62828",
            (ListColor::Red, true) => "#ef7b7b",
            (ListColor::Orange, false) => "#d9730d",
            (ListColor::Orange, true) => "#f2a65a",
            (ListColor::Purple, false) => "#7b4fc4",
            (ListColor::Purple, true) => "#b39af0",
            (ListColor::Teal, false) => "#13827f",
            (ListColor::Teal, true) => "#5cc6c1",
            (ListColor::Gray, false) => "#6b7280",
            (ListColor::Gray, true) => "#a5abb5",
            (ListColor::Pink, false) => "#c2185b",
            (ListColor::Pink, true) => "#f48fb1",
        }
    }
}

/// A list of tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskList {
    /// A version 4 UUID, the name of the list's folder.
    pub id: String,
    pub name: String,
    pub color: ListColor,
    /// The list's place in the navigation pane, ascending.
    pub order: i64,
    /// The group the list sits in ("Azlin launch"); empty = none.
    pub group: String,
    /// What lost a conflict with another device (`name`, `group`), oldest first.
    pub kept: Vec<Kept>,
}

impl TaskList {
    #[must_use]
    pub fn new(id: String, name: String, order: i64) -> TaskList {
        TaskList {
            id,
            name,
            color: ListColor::Blue,
            order,
            group: String::new(),
            kept: Vec::new(),
        }
    }

    /// The list's file key.
    #[must_use]
    pub fn key(&self) -> String {
        list_key(&self.id)
    }
}

// ==== Settings ====

/// How a list orders its tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SortMode {
    /// The order the user dragged them into.
    #[default]
    Manual,
    Due,
    Priority,
    Title,
    Created,
}

impl SortMode {
    pub const ALL: [SortMode; 5] = [
        SortMode::Manual,
        SortMode::Due,
        SortMode::Priority,
        SortMode::Title,
        SortMode::Created,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            SortMode::Manual => "manual",
            SortMode::Due => "due",
            SortMode::Priority => "priority",
            SortMode::Title => "title",
            SortMode::Created => "created",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<SortMode> {
        SortMode::ALL.into_iter().find(|m| m.name() == name)
    }

    /// "Manual", "Due date", ...
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            SortMode::Manual => "Manual",
            SortMode::Due => "Due date",
            SortMode::Priority => "Priority",
            SortMode::Title => "Title",
            SortMode::Created => "Created",
        }
    }

    /// Its word in azlin-appkit's resources (`kit-task-sort-due`).
    #[must_use]
    pub fn message_id(self) -> &'static str {
        match self {
            SortMode::Manual => "kit-task-sort-manual",
            SortMode::Due => "kit-task-sort-due",
            SortMode::Priority => "kit-task-sort-priority",
            SortMode::Title => "kit-task-sort-title",
            SortMode::Created => "kit-task-sort-created",
        }
    }
}

/// The app's settings (`tasks/settings.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The list new tasks go to outside a list (Today, All, ...); empty = the first list.
    pub default_list: String,
    /// The first day of the week the app shows.
    pub week_start: Weekday,
    /// When a reminder of a task due on a day without a time goes off.
    pub reminder_time: NaiveTime,
    /// Reminders play the system sound.
    pub sounds: bool,
    /// Reminders also post an OS notification (where the OS allows one).
    pub notifications: bool,
    /// A list shows its completed tasks under the open ones.
    pub show_completed: bool,
    pub sort: SortMode,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            default_list: String::new(),
            week_start: Weekday::Mon,
            reminder_time: NaiveTime::from_hms_opt(9, 0, 0).unwrap_or(NaiveTime::MIN),
            sounds: true,
            notifications: true,
            show_completed: true,
            sort: SortMode::Manual,
        }
    }
}

// ==== Keys ====

/// Whether `id` can name a list or task folder / file: 1 to 64 of `[0-9a-z-]`.
#[must_use]
pub fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || b == b'-')
}

/// `tasks/<list>/list.json`.
#[must_use]
pub fn list_key(list: &str) -> String {
    format!("{TASKS_DIR}/{list}/{LIST_FILE}")
}

/// `tasks/<list>/<task>.json`.
#[must_use]
pub fn task_key(list: &str, task: &str) -> String {
    format!("{TASKS_DIR}/{list}/{task}.json")
}

/// `tasks/<list>/<task>/`: the folder of a task's attachments.
#[must_use]
pub fn attachments_prefix(list: &str, task: &str) -> String {
    format!("{TASKS_DIR}/{list}/{task}/")
}

/// `tasks/<list>/<task>/<name>`, the name made safe for every drive
/// (`azul_storage::key::safe_file_name`); `None` when nothing usable is left.
#[must_use]
pub fn attachment_key(list: &str, task: &str, name: &str) -> Option<String> {
    let name = azul_storage::key::safe_file_name(name)?;
    Some(format!("{}{name}", attachments_prefix(list, task)))
}

/// What a key under `tasks/` is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyKind {
    Settings,
    List {
        list: String,
    },
    Task {
        list: String,
        task: String,
    },
    Attachment {
        list: String,
        task: String,
        name: String,
    },
    /// Anything else (a file this version does not know, a bad id): left alone.
    Other,
}

/// What `key` is in the AzTasks layout.
#[must_use]
pub fn parse_key(key: &str) -> KeyKind {
    if key == SETTINGS_KEY {
        return KeyKind::Settings;
    }
    let Some(rest) = key
        .strip_prefix(TASKS_DIR)
        .and_then(|r| r.strip_prefix('/'))
    else {
        return KeyKind::Other;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [list, file] if is_id(list) => {
            if *file == LIST_FILE {
                KeyKind::List {
                    list: (*list).to_string(),
                }
            } else {
                match file.strip_suffix(".json") {
                    Some(task) if is_id(task) => KeyKind::Task {
                        list: (*list).to_string(),
                        task: task.to_string(),
                    },
                    _ => KeyKind::Other,
                }
            }
        }
        [list, task, name]
            if is_id(list) && is_id(task) && !name.is_empty() && *name != "." && *name != ".." =>
        {
            KeyKind::Attachment {
                list: (*list).to_string(),
                task: (*task).to_string(),
                name: (*name).to_string(),
            }
        }
        _ => KeyKind::Other,
    }
}

// ==== Files ====

/// Why a file cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// The file is not JSON.
    NotJson(String),
    /// JSON, but not this kind of AzTasks file (`format` missing or different).
    WrongFormat,
    /// Written by a newer AzTasks.
    NewerVersion(u64),
    /// A field is missing or of the wrong form.
    Malformed(String),
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileError::NotJson(e) => write!(f, "not JSON: {e}"),
            FileError::WrongFormat => write!(f, "not an AzTasks file of this kind"),
            FileError::NewerVersion(v) => {
                write!(f, "written by a newer AzTasks (version {v}); left alone")
            }
            FileError::Malformed(e) => write!(f, "malformed: {e}"),
        }
    }
}

impl std::error::Error for FileError {}

/// For `skip_serializing_if`: a `false` flag is left out of the file.
#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_false(flag: &bool) -> bool {
    !*flag
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_zero(n: &i64) -> bool {
    *n == 0
}

fn is_no_priority(p: &str) -> bool {
    p.is_empty() || p == Priority::None.name()
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct RepeatFile {
    every: u32,
    unit: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    days: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    day: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    from_completion: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct ReminderFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before_minutes: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SubtaskFile {
    id: String,
    title: String,
    #[serde(default, skip_serializing_if = "is_false")]
    done: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct AttachmentFile {
    name: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Serialize, Deserialize)]
struct TaskFile {
    format: String,
    version: u64,
    id: String,
    list: String,
    title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    notes: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    due: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repeat: Option<RepeatFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reminder: Option<ReminderFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reminded: Option<String>,
    #[serde(default, skip_serializing_if = "is_no_priority")]
    priority: String,
    #[serde(default, skip_serializing_if = "is_false")]
    flagged: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    subtasks: Vec<SubtaskFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<AttachmentFile>,
    #[serde(default, skip_serializing_if = "is_zero")]
    order: i64,
    created: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    changed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    completed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    kept: Vec<Kept>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ListFile {
    format: String,
    version: u64,
    id: String,
    name: String,
    #[serde(default)]
    color: String,
    #[serde(default)]
    order: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    group: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    kept: Vec<Kept>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
struct SettingsFile {
    format: String,
    version: u64,
    default_list: String,
    week_start: String,
    reminder_time: String,
    sounds: bool,
    notifications: bool,
    show_completed: bool,
    sort: String,
}

impl Default for SettingsFile {
    fn default() -> Self {
        settings_file(&Settings::default())
    }
}

fn settings_file(s: &Settings) -> SettingsFile {
    SettingsFile {
        format: SETTINGS_FORMAT.to_string(),
        version: VERSION,
        default_list: s.default_list.clone(),
        week_start: weekday_key(s.week_start).to_string(),
        reminder_time: format_time(s.reminder_time),
        sounds: s.sounds,
        notifications: s.notifications,
        show_completed: s.show_completed,
        sort: s.sort.name().to_string(),
    }
}

/// `2026-10-02`.
#[must_use]
pub fn format_date(date: NaiveDate) -> String {
    date.format(DATE_FORMAT).to_string()
}

/// `09:00`.
#[must_use]
pub fn format_time(time: NaiveTime) -> String {
    time.format(TIME_FORMAT).to_string()
}

/// `2026-10-02T09:00:00`.
#[must_use]
pub fn format_stamp(stamp: NaiveDateTime) -> String {
    stamp.format(STAMP_FORMAT).to_string()
}

pub(crate) fn parse_date(field: &str, text: &str) -> Result<NaiveDate, FileError> {
    NaiveDate::parse_from_str(text, DATE_FORMAT)
        .ok()
        .and_then(in_the_calendar)
        .ok_or_else(|| FileError::Malformed(format!("{field} \"{text}\" is not a YYYY-MM-DD date")))
}

pub(crate) fn parse_time(field: &str, text: &str) -> Result<NaiveTime, FileError> {
    NaiveTime::parse_from_str(text, TIME_FORMAT)
        .map_err(|_| FileError::Malformed(format!("{field} \"{text}\" is not an HH:MM time")))
}

pub(crate) fn parse_stamp(field: &str, text: &str) -> Result<NaiveDateTime, FileError> {
    NaiveDateTime::parse_from_str(text, STAMP_FORMAT)
        .ok()
        .filter(|at| in_the_calendar(at.date()).is_some())
        .ok_or_else(|| {
            FileError::Malformed(format!(
                "{field} \"{text}\" is not a YYYY-MM-DDTHH:MM:SS moment"
            ))
        })
}

/// `2026-10-02T07:00:00Z`.
fn format_moment(at: DateTime<Utc>) -> String {
    format!("{}Z", format_stamp(at.naive_utc()))
}

/// A moment in UTC. A time that does not say so may be the one on any wall, and is refused.
fn parse_moment(field: &str, text: &str) -> Result<DateTime<Utc>, FileError> {
    let at = text
        .strip_suffix('Z')
        .ok_or_else(|| FileError::Malformed(format!("{field} \"{text}\" is not a YYYY-MM-DDTHH:MM:SSZ moment in UTC")))?;
    parse_stamp(field, at).map(|at| at.and_utc())
}

/// Checks `format` and `version` of a parsed file.
fn check_header(format: &str, version: u64, expected: &str) -> Result<(), FileError> {
    if format != expected {
        return Err(FileError::WrongFormat);
    }
    if version > VERSION {
        return Err(FileError::NewerVersion(version));
    }
    Ok(())
}

/// Reads `format` and `version` first, so a newer file is refused for its version and not
/// for a field it renamed.
fn header_of(json: &str, expected: &str) -> Result<(), FileError> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| FileError::NotJson(e.to_string()))?;
    let format = value.get("format").and_then(|f| f.as_str()).unwrap_or("");
    let version = value
        .get("version")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    check_header(format, version, expected)
}

pub(crate) fn repeat_file(r: &Repeat) -> RepeatFile {
    RepeatFile {
        every: r.every,
        unit: r.unit.name().to_string(),
        days: r
            .weekdays
            .iter()
            .map(|d| weekday_key(*d).to_string())
            .collect(),
        day: r.month_day,
        from_completion: r.from_completion,
    }
}

pub(crate) fn repeat_of(f: &RepeatFile) -> Result<Repeat, FileError> {
    let unit = Unit::from_name(&f.unit)
        .ok_or_else(|| FileError::Malformed(format!("repeat unit \"{}\"", f.unit)))?;
    let mut days = Vec::new();
    for d in &f.days {
        days.push(
            weekday_from_key(d)
                .ok_or_else(|| FileError::Malformed(format!("repeat day \"{d}\"")))?,
        );
    }
    let mut rule = Repeat::new(f.every, unit)
        .on_weekdays(&days)
        .counting_from_completion(f.from_completion);
    if let Some(day) = f.day {
        rule = rule.on_month_day(day);
    }
    Ok(rule)
}

/// The task's file.
#[must_use]
pub fn task_to_json(t: &Task) -> String {
    let file = TaskFile {
        format: TASK_FORMAT.to_string(),
        version: VERSION,
        id: t.id.clone(),
        list: t.list.clone(),
        title: t.title.clone(),
        notes: t.notes.clone(),
        due: t.due.map(format_date),
        time: t.due.and(t.due_time).map(format_time),
        repeat: t.repeat.as_ref().map(repeat_file),
        reminder: t.reminder.map(|r| match r {
            Reminder::At(at) => ReminderFile {
                at: Some(format_stamp(at)),
                before_minutes: None,
            },
            Reminder::Before(minutes) => ReminderFile {
                at: None,
                before_minutes: Some(minutes),
            },
        }),
        reminded: t.reminded.map(format_stamp),
        priority: t.priority.name().to_string(),
        flagged: t.flagged,
        tags: t.tags.clone(),
        subtasks: t
            .subtasks
            .iter()
            .map(|s| SubtaskFile {
                id: s.id.clone(),
                title: s.title.clone(),
                done: s.done,
            })
            .collect(),
        attachments: t
            .attachments
            .iter()
            .map(|a| AttachmentFile {
                name: a.name.clone(),
                size: a.size,
            })
            .collect(),
        order: t.order,
        created: format_stamp(t.created),
        changed: t.changed.map(format_moment),
        completed: t.completed.map(format_stamp),
        started: t.started.map(format_stamp),
        kept: t.kept.clone(),
    };
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// A task from its file.
pub fn task_from_json(json: &str) -> Result<Task, FileError> {
    header_of(json, TASK_FORMAT)?;
    let f: TaskFile =
        serde_json::from_str(json).map_err(|e| FileError::Malformed(e.to_string()))?;
    if !is_id(&f.id) {
        return Err(FileError::Malformed(format!("id \"{}\"", f.id)));
    }
    if !is_id(&f.list) {
        return Err(FileError::Malformed(format!("list \"{}\"", f.list)));
    }
    let due = f.due.as_deref().map(|d| parse_date("due", d)).transpose()?;
    let due_time = match (due, f.time.as_deref()) {
        (Some(_), Some(t)) => Some(parse_time("time", t)?),
        _ => None,
    };
    let reminder = match f.reminder {
        None => None,
        Some(ReminderFile { at: Some(at), .. }) => {
            Some(Reminder::At(parse_stamp("reminder", &at)?))
        }
        Some(ReminderFile {
            before_minutes: Some(minutes),
            ..
        }) => Some(Reminder::Before(minutes)),
        Some(_) => None,
    };
    let created = parse_stamp("created", &f.created)?;
    let changed = f.changed.as_deref().map(|at| parse_moment("changed", at)).transpose()?;
    let priority = if f.priority.is_empty() {
        Priority::None
    } else {
        Priority::from_name(&f.priority)
            .ok_or_else(|| FileError::Malformed(format!("priority \"{}\"", f.priority)))?
    };
    let mut task = Task {
        id: f.id,
        list: f.list,
        title: f.title,
        notes: f.notes,
        due,
        due_time,
        repeat: f.repeat.as_ref().map(repeat_of).transpose()?,
        reminder,
        reminded: f
            .reminded
            .as_deref()
            .map(|r| parse_stamp("reminded", r))
            .transpose()?,
        priority,
        flagged: f.flagged,
        tags: Vec::new(),
        subtasks: f
            .subtasks
            .into_iter()
            .map(|s| Subtask {
                id: s.id,
                title: s.title,
                done: s.done,
            })
            .collect(),
        attachments: f
            .attachments
            .into_iter()
            .map(|a| Attachment {
                name: a.name,
                size: a.size,
            })
            .collect(),
        order: f.order,
        created,
        changed,
        completed: f
            .completed
            .as_deref()
            .map(|c| parse_stamp("completed", c))
            .transpose()?,
        started: f
            .started
            .as_deref()
            .map(|s| parse_stamp("started", s))
            .transpose()?,
        kept: f.kept,
    };
    // each once; a set, because a file of somebody else can hold a hundred thousand of them
    let mut seen = HashSet::new();
    for tag in &f.tags {
        let tag = normalize_tag(tag);
        if !tag.is_empty() && seen.insert(tag.to_lowercase()) {
            task.tags.push(tag);
        }
    }
    Ok(task)
}

/// A task from a file AzCalendar's To-Do bar wrote ([`CALENDAR_TASK_FORMAT`]): a task of `list`
/// made at `now`, completed then when it was done. The file's id must be a task id and its title
/// not empty, as AzCalendar checked them.
pub fn task_from_calendar_json(
    json: &str,
    list: &str,
    now: NaiveDateTime,
) -> Result<Task, FileError> {
    #[derive(Deserialize)]
    struct CalendarTaskFile {
        id: String,
        title: String,
        #[serde(default)]
        done: bool,
    }
    header_of(json, CALENDAR_TASK_FORMAT)?;
    let f: CalendarTaskFile =
        serde_json::from_str(json).map_err(|e| FileError::Malformed(e.to_string()))?;
    if !is_id(&f.id) {
        return Err(FileError::Malformed(format!("id \"{}\"", f.id)));
    }
    let title = f.title.trim();
    if title.is_empty() {
        return Err(FileError::Malformed(String::from("the task has no title")));
    }
    let mut task = Task::new(f.id, list.to_string(), title.to_string(), now);
    if f.done {
        task.completed = Some(now);
    }
    Ok(task)
}

/// The list's file.
#[must_use]
pub fn list_to_json(l: &TaskList) -> String {
    let file = ListFile {
        format: LIST_FORMAT.to_string(),
        version: VERSION,
        id: l.id.clone(),
        name: l.name.clone(),
        color: l.color.name().to_string(),
        order: l.order,
        group: l.group.clone(),
        kept: l.kept.clone(),
    };
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// A list from its file.
pub fn list_from_json(json: &str) -> Result<TaskList, FileError> {
    header_of(json, LIST_FORMAT)?;
    let f: ListFile =
        serde_json::from_str(json).map_err(|e| FileError::Malformed(e.to_string()))?;
    if !is_id(&f.id) {
        return Err(FileError::Malformed(format!("id \"{}\"", f.id)));
    }
    Ok(TaskList {
        id: f.id,
        name: f.name,
        color: ListColor::from_name(&f.color),
        order: f.order,
        group: f.group.trim().to_string(),
        kept: f.kept,
    })
}

/// The settings file.
#[must_use]
pub fn settings_to_json(s: &Settings) -> String {
    serde_json::to_string_pretty(&settings_file(s)).unwrap_or_default()
}

/// The settings from their file; a field that is missing or unreadable keeps its default.
pub fn settings_from_json(json: &str) -> Result<Settings, FileError> {
    header_of(json, SETTINGS_FORMAT)?;
    let f: SettingsFile =
        serde_json::from_str(json).map_err(|e| FileError::Malformed(e.to_string()))?;
    let defaults = Settings::default();
    Ok(Settings {
        default_list: if is_id(&f.default_list) {
            f.default_list
        } else {
            String::new()
        },
        week_start: weekday_from_key(&f.week_start).unwrap_or(defaults.week_start),
        reminder_time: NaiveTime::parse_from_str(&f.reminder_time, TIME_FORMAT)
            .unwrap_or(defaults.reminder_time),
        sounds: f.sounds,
        notifications: f.notifications,
        show_completed: f.show_completed,
        sort: SortMode::from_name(&f.sort).unwrap_or(defaults.sort),
    })
}

/// The moment `minutes` before `at`; `at` itself when there is no such moment. A shared list can hold any number of minutes.
#[must_use]
pub fn minutes_before(at: NaiveDateTime, minutes: i64) -> NaiveDateTime {
    Duration::try_minutes(minutes)
        .and_then(|before| at.checked_sub_signed(before))
        .unwrap_or(at)
}

// ==== Order ====

/// The step between two tasks' manual `order`: room to drop one between two others.
pub const ORDER_STEP: i64 = 1024;

/// The list tasks go to when nothing names one and the store has no list yet: the folder
/// AzCalendar's To-Do bar always wrote to (`tasks/default/`), so its old tasks and the new ones
/// meet in one list.
pub const DEFAULT_LIST: &str = "default";

/// The name a list without its `list.json` shows: "Tasks" for [`DEFAULT_LIST`], else
/// "Untitled list" (the list file is written when that list is next changed).
#[must_use]
pub fn unnamed_list_name(id: &str) -> &'static str {
    if id == DEFAULT_LIST {
        "Tasks"
    } else {
        "Untitled list"
    }
}

/// The order a new task takes at the end of `list`.
#[must_use]
pub fn next_order(tasks: &[Task], list: &str) -> i64 {
    tasks
        .iter()
        .filter(|t| t.list == list)
        .map(|t| t.order)
        .max()
        .map_or(ORDER_STEP, |m| m + ORDER_STEP)
}

/// The lists by `order`, then name.
#[must_use]
pub fn ordered_lists(lists: &[TaskList]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..lists.len()).collect();
    idx.sort_by(|&a, &b| {
        (lists[a].order, lists[a].name.to_lowercase())
            .cmp(&(lists[b].order, lists[b].name.to_lowercase()))
    });
    idx
}

/// An entry of the "My lists" tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavEntry {
    /// A list outside any group (index into the lists).
    List(usize),
    /// A group and its lists, in order.
    Group { name: String, lists: Vec<usize> },
}

/// The "My lists" tree: lists and groups in list order, a group where its first list is.
#[must_use]
pub fn nav_entries(lists: &[TaskList]) -> Vec<NavEntry> {
    let mut out: Vec<NavEntry> = Vec::new();
    for i in ordered_lists(lists) {
        let group = lists[i].group.trim();
        if group.is_empty() {
            out.push(NavEntry::List(i));
            continue;
        }
        let existing = out.iter_mut().find_map(|e| match e {
            NavEntry::Group { name, lists } if name.eq_ignore_ascii_case(group) => Some(lists),
            _ => None,
        });
        match existing {
            Some(members) => members.push(i),
            None => out.push(NavEntry::Group {
                name: group.to_string(),
                lists: vec![i],
            }),
        }
    }
    out
}

/// The lists in the order the navigation pane shows them (groups unfolded).
#[must_use]
pub fn lists_in_nav_order(lists: &[TaskList]) -> Vec<usize> {
    nav_entries(lists)
        .into_iter()
        .flat_map(|e| match e {
            NavEntry::List(i) => vec![i],
            NavEntry::Group { lists, .. } => lists,
        })
        .collect()
}

/// The list new tasks go to outside a list (AzTasks' Today, a To-Do bar): the settings'
/// default list when it is one of `lists`, else the first list in the navigation's order;
/// `None` without lists.
#[must_use]
pub fn default_list(lists: &[TaskList], settings: &Settings) -> Option<String> {
    if !settings.default_list.is_empty() && lists.iter().any(|l| l.id == settings.default_list) {
        return Some(settings.default_list.clone());
    }
    lists_in_nav_order(lists)
        .first()
        .map(|&i| lists[i].id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A priority's, a list colour's and a sort's words are messages of azlin-appkit's
    /// resources (an app says them in the window's language), one each.
    #[test]
    fn the_words_of_a_priority_a_colour_and_a_sort_are_messages_of_the_kit() {
        assert_eq!(Priority::High.message_id(), "kit-task-priority-high");
        assert_eq!(ListColor::Teal.message_id(), "kit-task-color-teal");
        assert_eq!(SortMode::Due.message_id(), "kit-task-sort-due");
        let ids: Vec<&str> = Priority::ALL
            .iter()
            .map(|p| p.message_id())
            .chain(ListColor::ALL.iter().map(|c| c.message_id()))
            .chain(SortMode::ALL.iter().map(|m| m.message_id()))
            .collect();
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "{ids:?}");
    }

    const LIST: &str = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";
    const TASK: &str = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
        day(y, m, d).and_hms_opt(h, min, 0).unwrap()
    }

    fn full_task() -> Task {
        let mut t = Task::new(
            TASK.into(),
            LIST.into(),
            "Pay rent".into(),
            at(2026, 9, 1, 10, 0),
        );
        t.notes = "Transfer from the joint account\nRef: 2026-10".into();
        t.due = Some(day(2026, 10, 2));
        t.due_time = NaiveTime::from_hms_opt(9, 0, 0);
        t.repeat = Some(Repeat::monthly().on_month_day(2));
        t.reminder = Some(Reminder::Before(15));
        t.reminded = Some(at(2026, 9, 2, 8, 45));
        t.priority = Priority::High;
        t.flagged = true;
        t.add_tag("#home");
        t.subtasks = vec![
            Subtask {
                id: "s1".into(),
                title: "Check the amount".into(),
                done: true,
            },
            Subtask {
                id: "s2".into(),
                title: "Send it".into(),
                done: false,
            },
        ];
        t.attachments = vec![Attachment {
            name: "contract.pdf".into(),
            size: 48213,
        }];
        t.order = 3072;
        t.changed = Some(at(2026, 9, 30, 18, 12).and_utc());
        t
    }

    #[test]
    fn a_task_round_trips_through_its_file() {
        let t = full_task();
        let json = task_to_json(&t);
        assert!(json.contains("\"format\": \"aztasks.task\""), "{json}");
        assert!(json.contains("\"due\": \"2026-10-02\""), "{json}");
        assert!(json.contains("\"time\": \"09:00\""), "{json}");
        assert_eq!(task_from_json(&json), Ok(t));
    }

    /// Two devices compare the date of change, each in its own time zone.
    #[test]
    fn the_date_of_a_change_is_a_moment_in_utc() {
        let mut t = full_task();
        let json = task_to_json(&t);
        assert!(json.contains("\"changed\": \"2026-09-30T18:12:00Z\""), "{json}");
        let on_a_wall = json.replace("18:12:00Z", "18:12:00");
        assert!(matches!(task_from_json(&on_a_wall), Err(FileError::Malformed(_))), "whose wall?");
        let before = json.replace("\"changed\": \"2026-09-30T18:12:00Z\"", "\"modified\": \"2026-09-30T18:12:00\"");
        assert_eq!(task_from_json(&before).map(|t| t.changed), Ok(None), "the date on a wall in the files before says nothing");
        t.touch(at(2026, 10, 1, 8, 0).and_utc() + Duration::milliseconds(700));
        assert_eq!(task_from_json(&task_to_json(&t)), Ok(t), "what is shown is what is read back");
    }

    #[test]
    fn a_started_task_keeps_its_start_in_its_file() {
        let mut t = full_task();
        t.set_started(true, at(2026, 9, 30, 8, 0), at(2026, 9, 30, 6, 0).and_utc());
        assert_eq!(t.started, Some(at(2026, 9, 30, 8, 0)));
        t.set_started(true, at(2026, 10, 1, 9, 0), at(2026, 10, 1, 7, 0).and_utc());
        assert_eq!(t.started, Some(at(2026, 9, 30, 8, 0)), "the first start stays");
        let json = task_to_json(&t);
        assert!(json.contains("\"started\": \"2026-09-30T08:00:00\""), "{json}");
        assert_eq!(task_from_json(&json), Ok(t.clone()));
        t.set_started(false, at(2026, 10, 1, 9, 0), at(2026, 10, 1, 7, 0).and_utc());
        assert_eq!(t.started, None);
        assert!(!task_to_json(&t).contains("started"), "not started is left out");
    }

    #[test]
    fn the_next_occurrence_of_a_started_task_is_not_started() {
        let mut t = full_task();
        t.set_started(true, at(2026, 10, 1, 8, 0), at(2026, 10, 1, 6, 0).and_utc());
        let next = t
            .complete("n-started".into(), at(2026, 10, 2, 9, 30), at(2026, 10, 2, 7, 30).and_utc())
            .expect("a repeating task");
        assert_eq!(next.started, None);
    }

    #[test]
    fn a_minimal_task_file_reads_with_every_default() {
        let json = format!(
            r#"{{"format":"aztasks.task","version":1,"id":"{TASK}","list":"{LIST}",
               "title":"Buy milk","created":"2026-10-01T08:00:00","later":"ignored"}}"#
        );
        let t = task_from_json(&json).unwrap();
        assert_eq!(t.title, "Buy milk");
        assert_eq!(t.due, None);
        assert_eq!(t.priority, Priority::None);
        assert_eq!(t.changed, None, "it is as it was made");
        assert!(!t.is_done() && t.tags.is_empty() && t.subtasks.is_empty());
        let written = task_to_json(&t);
        assert!(
            !written.contains("\"priority\""),
            "defaults are left out: {written}"
        );
        assert!(!written.contains("\"flagged\""), "{written}");
    }

    #[test]
    fn a_file_of_another_format_or_a_newer_version_is_refused() {
        assert_eq!(
            task_from_json(r#"{"format":"azcalendar.event","version":1}"#),
            Err(FileError::WrongFormat)
        );
        assert_eq!(
            task_from_json(r#"{"format":"aztasks.task","version":7,"renamed":"x"}"#),
            Err(FileError::NewerVersion(7))
        );
        assert!(matches!(
            task_from_json("not json"),
            Err(FileError::NotJson(_))
        ));
        let bad_due = format!(
            r#"{{"format":"aztasks.task","version":1,"id":"{TASK}","list":"{LIST}",
               "title":"x","due":"tomorrow","created":"2026-10-01T08:00:00"}}"#
        );
        assert!(matches!(
            task_from_json(&bad_due),
            Err(FileError::Malformed(_))
        ));
        let bad_id = r#"{"format":"aztasks.task","version":1,"id":"../x","list":"a",
               "title":"x","created":"2026-10-01T08:00:00"}"#;
        assert!(matches!(
            task_from_json(bad_id),
            Err(FileError::Malformed(_))
        ));
    }

    #[test]
    fn a_time_without_a_date_is_not_kept() {
        let mut t = full_task();
        t.due = None;
        let back = task_from_json(&task_to_json(&t)).unwrap();
        assert_eq!(back.due_time, None);
    }

    #[test]
    fn a_list_round_trips_and_an_unknown_colour_is_blue() {
        let mut l = TaskList::new(LIST.into(), "Design".into(), 5);
        l.color = ListColor::Teal;
        l.group = "Azlin launch".into();
        assert_eq!(list_from_json(&list_to_json(&l)), Ok(l.clone()));
        let json = format!(
            r#"{{"format":"aztasks.list","version":1,"id":"{LIST}","name":"X","color":"chartreuse"}}"#
        );
        assert_eq!(list_from_json(&json).unwrap().color, ListColor::Blue);
    }

    #[test]
    fn settings_round_trip_and_missing_fields_keep_their_defaults() {
        let s = Settings {
            default_list: LIST.into(),
            week_start: Weekday::Sun,
            reminder_time: NaiveTime::from_hms_opt(7, 30, 0).unwrap(),
            sounds: false,
            notifications: false,
            show_completed: false,
            sort: SortMode::Priority,
        };
        assert_eq!(settings_from_json(&settings_to_json(&s)), Ok(s));
        let partial = r#"{"format":"aztasks.settings","version":1,"week_start":"sat"}"#;
        let read = settings_from_json(partial).unwrap();
        assert_eq!(read.week_start, Weekday::Sat);
        assert_eq!(read.reminder_time, Settings::default().reminder_time);
        assert!(read.sounds && read.notifications && read.show_completed);
    }

    #[test]
    fn keys_follow_the_bucket_layout() {
        assert_eq!(list_key(LIST), format!("tasks/{LIST}/list.json"));
        assert_eq!(task_key(LIST, TASK), format!("tasks/{LIST}/{TASK}.json"));
        assert_eq!(
            attachment_key(LIST, TASK, "a/b:c.pdf"),
            Some(format!("tasks/{LIST}/{TASK}/b_c.pdf")),
            "the last segment, made safe"
        );
        assert_eq!(attachment_key(LIST, TASK, ".."), None);
        assert_eq!(parse_key(SETTINGS_KEY), KeyKind::Settings);
        assert_eq!(
            parse_key(&list_key(LIST)),
            KeyKind::List { list: LIST.into() }
        );
        assert_eq!(
            parse_key(&task_key(LIST, TASK)),
            KeyKind::Task {
                list: LIST.into(),
                task: TASK.into()
            }
        );
        assert_eq!(
            parse_key(&format!("tasks/{LIST}/{TASK}/photo.jpg")),
            KeyKind::Attachment {
                list: LIST.into(),
                task: TASK.into(),
                name: "photo.jpg".into()
            }
        );
        for other in [
            "notes/a/b.md",
            "tasks/UPPER/list.json",
            "tasks/a/b/c/d.txt",
            "tasks/a/readme.txt",
            "tasks",
        ] {
            assert_eq!(parse_key(other), KeyKind::Other, "{other}");
        }
    }

    #[test]
    fn completing_a_repeating_task_leaves_the_next_occurrence_with_fresh_steps() {
        let mut t = full_task();
        t.reminder = Some(Reminder::At(at(2026, 10, 2, 8, 0)));
        let now = at(2026, 10, 2, 9, 3);
        let next = t
            .spawn_next("new-id".into(), day(2026, 10, 2), day(2026, 10, 2), now)
            .unwrap();
        assert_eq!(next.id, "new-id");
        assert_eq!(next.list, t.list);
        assert_eq!(next.due, Some(day(2026, 11, 2)));
        assert_eq!(next.due_time, t.due_time);
        assert_eq!(next.reminder, Some(Reminder::At(at(2026, 11, 2, 8, 0))));
        assert_eq!(next.reminded, None);
        assert!(next.subtasks.iter().all(|s| !s.done));
        assert_eq!(next.subtasks.len(), 2);
        assert!(
            next.attachments.is_empty(),
            "files stay with the completed task"
        );
        assert!(!next.is_done());
        assert_eq!(next.created, now);
        assert_eq!(next.tags, t.tags);
    }

    #[test]
    fn a_reminder_before_the_due_time_moves_with_it_and_a_task_without_a_repeat_spawns_nothing() {
        let mut t = full_task();
        t.repeat = Some(Repeat::weekly());
        let next = t
            .spawn_next(
                "n".into(),
                day(2026, 10, 2),
                day(2026, 10, 2),
                at(2026, 10, 2, 9, 0),
            )
            .unwrap();
        assert_eq!(next.due, Some(day(2026, 10, 9)));
        assert_eq!(next.reminder, Some(Reminder::Before(15)));
        t.repeat = None;
        assert_eq!(
            t.spawn_next(
                "n".into(),
                day(2026, 10, 2),
                day(2026, 10, 2),
                at(2026, 10, 2, 9, 0)
            ),
            None
        );
    }

    #[test]
    fn tags_are_kept_once_without_their_hash() {
        let mut t = Task::new(TASK.into(), LIST.into(), "x".into(), at(2026, 10, 1, 8, 0));
        assert!(t.add_tag("#Home"));
        assert!(!t.add_tag("home"), "the same tag in another case");
        assert!(!t.add_tag("  # "), "nothing left");
        assert_eq!(t.tags, vec!["Home"]);
        assert!(t.has_tag("#HOME"));
        assert!(t.remove_tag("home"));
        assert!(t.tags.is_empty());
    }

    #[test]
    fn a_token_fields_tokens_become_the_tags_in_order_once_without_their_hash() {
        let mut t = Task::new(TASK.into(), LIST.into(), "x".into(), at(2026, 10, 1, 8, 0));
        assert!(t.set_tags(["#home", "garden", "HOME", " ", "#Work "]));
        assert_eq!(t.tags, vec!["home", "garden", "Work"]);
        assert!(!t.set_tags(["home", "garden", "Work"]), "the same tags change nothing");
        assert!(t.set_tags(["garden"]), "a removed token removes its tag");
        assert_eq!(t.tags, vec!["garden"]);
        assert!(t.set_tags([]));
        assert!(t.tags.is_empty());
    }

    #[test]
    fn step_progress_counts_the_done_steps() {
        let t = full_task();
        assert_eq!(t.subtask_progress(), Some((1, 2)));
        let bare = Task::new(TASK.into(), LIST.into(), "x".into(), at(2026, 10, 1, 8, 0));
        assert_eq!(bare.subtask_progress(), None);
    }

    #[test]
    fn priorities_and_sort_modes_have_stable_names() {
        for p in Priority::ALL {
            assert_eq!(Priority::from_name(p.name()), Some(p));
            assert_eq!(Priority::from_index(p.index()), p);
        }
        assert_eq!(Priority::High.mark(), "!!!");
        assert!(Priority::High > Priority::Low);
        for m in SortMode::ALL {
            assert_eq!(SortMode::from_name(m.name()), Some(m));
        }
        assert!(is_id(TASK) && !is_id("") && !is_id("a/b") && !is_id("A"));
    }

    #[test]
    fn completing_a_repeating_task_hands_its_rule_to_the_next_one() {
        let mut t = full_task();
        let now = at(2026, 10, 2, 9, 3);
        let moment = at(2026, 10, 2, 7, 3).and_utc();
        let next = t.complete("n2".into(), now, moment).unwrap();
        assert_eq!(t.completed, Some(now));
        assert_eq!((t.changed, next.changed), (Some(moment), Some(moment)));
        assert_eq!(t.repeat, None, "reopening it must not spawn a second one");
        assert_eq!(next.repeat, Some(Repeat::monthly().on_month_day(2)));
        assert_eq!(next.due, Some(day(2026, 11, 2)));
        t.reopen(at(2026, 10, 2, 7, 5).and_utc());
        assert!(!t.is_done());
        let mut plain = Task::new(TASK.into(), LIST.into(), "x".into(), now);
        assert_eq!(plain.complete("n3".into(), now, moment), None);
        assert!(plain.is_done());
    }

    #[test]
    fn new_tasks_go_to_the_default_list_else_the_first_in_the_navigation() {
        let mut work = TaskList::new("work".into(), "Work".into(), 2);
        work.group = "Office".into();
        let home = TaskList::new("home".into(), "Home".into(), 1);
        let errands = TaskList::new("errands".into(), "Errands".into(), 3);
        let lists = vec![work, home, errands];
        let mut settings = Settings::default();
        assert_eq!(default_list(&lists, &settings).as_deref(), Some("home"));
        settings.default_list = "errands".into();
        assert_eq!(default_list(&lists, &settings).as_deref(), Some("errands"));
        settings.default_list = "gone".into();
        assert_eq!(default_list(&lists, &settings).as_deref(), Some("home"));
        assert_eq!(default_list(&[], &settings), None);
        let tasks = vec![
            Task::new("a".into(), "home".into(), "a".into(), at(2026, 10, 1, 8, 0)),
            {
                let mut t = Task::new("b".into(), "home".into(), "b".into(), at(2026, 10, 1, 8, 0));
                t.order = 5000;
                t
            },
        ];
        assert_eq!(next_order(&tasks, "home"), 5000 + ORDER_STEP);
        assert_eq!(next_order(&tasks, "work"), ORDER_STEP);
        assert_eq!(unnamed_list_name(DEFAULT_LIST), "Tasks");
        assert_eq!(unnamed_list_name("x"), "Untitled list");
    }
}
