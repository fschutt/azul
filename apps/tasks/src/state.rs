//! The app's state and every change to it, without the window: the panes call these and
//! rebuild. A change to a task, a list or the settings goes to the write queue at once
//! (`save_*`); the queue is drained on a `Thread` (`jobs.rs`).
//!
//! On stdout, for scripts (`scripts/aztasks_e2e.py`): `AZTASKS_ADDED <task> <list> <due|->`,
//! `AZTASKS_COMPLETED <task>`, `AZTASKS_REOPENED <task>`, `AZTASKS_SPAWNED <task> <due>`,
//! `AZTASKS_DELETED <task>`, `AZTASKS_MOVED <task> <list>`, `AZTASKS_SELECTED <task>`,
//! `AZTASKS_VIEW <view>`, `AZTASKS_LIST <list> <name>` (a new list).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use azul::widgets::{FormFactor, ListSelection, SidebarState};
use azul_appkit::follow::{Follow, ListScroll};
use azul_pim::{
    lookout::Lookout,
    shared_files::Saved,
    task_merge,
    task_sync::{Book, News, TaskFiles, TaskScan},
};
use azul_storage::Drive;
use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};

use crate::{
    model::{self, Settings, Task, TaskList},
    nav,
    parse::{self, Parsed},
    store::{self, WriteQueue},
    views::{self, Section, SectionKind, Smart, View},
};

/// A FILE page: one of the pages inside the frame while FILE is the selected pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Settings,
    Shortcuts,
    About,
}

impl Page {
    /// In the order of the list of pages.
    pub const ALL: [Page; 3] = [Page::Settings, Page::Shortcuts, Page::About];

    /// The page's name: a key of the resources.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Page::Settings => "aztasks-cmd-settings",
            Page::Shortcuts => "aztasks-cmd-shortcuts",
            Page::About => "aztasks-page-about",
        }
    }

    /// The glyph of the page's row in the list of pages.
    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            Page::Settings => "settings",
            Page::Shortcuts => "keyboard",
            Page::About => "info",
        }
    }

    /// The word the page's id carries (`ids::backstage_page`).
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            Page::Settings => "settings",
            Page::Shortcuts => "shortcuts",
            Page::About => "about",
        }
    }
}

/// A question a dialog asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    /// Delete this list and its tasks.
    DeleteList(String),
    /// Delete the completed tasks older than 30 days.
    ClearCompleted,
}

/// The phone's quick-action sheet that is open over the frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sheet {
    /// The actions of a task (a long press on its row): the task's id.
    Task(String),
    /// File's old items (the `...` of the location).
    File,
    /// The lists a task can move to (its sheet's Move to row): the task's id.
    MoveTo(String),
}

/// The tasks the last delete removed, for "Undo", or the attachment that was taken off a task; their
/// files (folders, or the one file) are deleted when the undo is gone.
#[derive(Debug, Clone, Default)]
pub struct Undo {
    pub tasks: Vec<Task>,
    pub prefixes: Vec<String>,
    /// The task a file was taken off, and the file.
    pub file: Option<(String, model::Attachment)>,
}

/// The quick-add line.
#[derive(Debug, Clone, Default)]
pub struct QuickAdd {
    pub text: String,
    /// Word indices the user clicked away (taken literally).
    pub ignore: Vec<usize>,
    /// The chip labels the window shows, to rebuild only when they change.
    pub shown: Vec<String>,
}

/// The text fields' texts as typed (the fields are built with them; see the progress
/// file's note on text fields).
#[derive(Debug, Clone, Default)]
pub struct Drafts {
    /// The task the title / notes drafts belong to.
    pub task: String,
    pub title: String,
    pub notes: String,
    /// The title and notes the fields started from: what differs from them was typed here, and only
    /// that is written.
    pub title_from: String,
    pub notes_from: String,
    /// The title or the notes were typed into and still have the keyboard: a change from another
    /// device does not touch the fields.
    pub writing: bool,
    /// The "Add a step" line.
    pub step: String,
    /// The tag field's typed text.
    pub tag: String,
    /// The tag field's highlighted suggestion.
    pub tag_active: Option<usize>,
    /// The list being edited in the list settings.
    pub list: String,
    pub list_name: String,
    pub list_group: String,
    pub list_name_from: String,
    pub list_group_from: String,
    /// The To-Do bar's task line.
    pub todo: String,
    /// The repeat editor ("Custom...") is open.
    pub custom_repeat: bool,
}

/// File work running on a thread (besides the write queue).
#[derive(Debug, Clone, Default)]
pub struct FileWork {
    pub running: usize,
    pub last_error: String,
}

/// What the last look at the files of the folder gave.
#[must_use]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Reading {
    #[default]
    NotYet,
    Read,
    /// They were never read; why.
    Refused(String),
    /// They were read before, and the folder is away now (a disk, a share); why. The window keeps what it has.
    Away(String),
}

impl Reading {
    /// The first look is over.
    #[must_use]
    pub fn is_over(&self) -> bool {
        match self {
            Reading::NotYet => false,
            Reading::Read | Reading::Refused(_) | Reading::Away(_) => true,
        }
    }

    /// The files were read at least once.
    #[must_use]
    pub fn was_read(&self) -> bool {
        match self {
            Reading::NotYet | Reading::Refused(_) => false,
            Reading::Read | Reading::Away(_) => true,
        }
    }

    /// What it is after a look that failed.
    pub fn failed(&self, why: String) -> Reading {
        if self.was_read() { Reading::Away(why) } else { Reading::Refused(why) }
    }

    /// The sentence over the list; empty while there is nothing to say.
    #[must_use]
    pub fn words(&self) -> String {
        let say = |key: &str, why: &str| azul_appkit::l10n::t_args(key, &[("why", azul_appkit::l10n::Arg::from(why))]);
        match self {
            Reading::NotYet | Reading::Read => String::new(),
            Reading::Refused(why) => say("aztasks-load-failed", why),
            Reading::Away(why) => say("aztasks-folder-away", why),
        }
    }
}

/// Everything AzTasks knows.
pub struct Tasks {
    // ---- data
    pub lists: Vec<TaskList>,
    pub tasks: Vec<Task>,
    pub settings: Settings,
    pub reading: Reading,
    pub skipped: Vec<store::Skipped>,
    // ---- storage
    pub drive: Arc<dyn Drive>,
    /// The import window (azlin-importer).
    pub(crate) importer: azul_importer::ui::Host,
    /// The data folder (the drive's root).
    pub root: PathBuf,
    pub queue: WriteQueue,
    /// The task files as this device last read or wrote them: a save merges with what another device
    /// changed since, and a scan finds it (`jobs.rs`).
    pub task_files: TaskFiles,
    /// When the folder is looked at and failed writes are tried again.
    pub lookout: Lookout,
    /// The attachment folders of deleted tasks, deleted once the tasks' files are.
    pub doomed_files: Vec<String>,
    /// The window's close, held while the queue's writes land (`jobs.rs` closes the window
    /// once they did); writes that failed are said once, and the next close passes.
    pub close_hold: store::CloseHold,
    pub files: FileWork,
    /// The kit: the look and the language, which hold for every Azlin app (Settings > General). No kit until the start makes it.
    pub kit: azul::prelude::RefAny,
    /// The Data settings' import path, and what the last import or export did.
    pub import_path: String,
    /// `import_path` is a file the picker gave: the field shows its name only. What the person types is shown as typed.
    pub import_arrived: bool,
    pub io_message: String,
    /// Fill an empty data folder with the sample once it is read.
    pub sample_requested: bool,
    // ---- what is shown
    pub view: View,
    /// The selected tasks, keyed by `ListSelection::key_of(id)` (azul's list
    /// selection: the anchor of a Shift range and the row the keyboard is on).
    pub selection: ListSelection,
    pub search: String,
    pub quick: QuickAdd,
    pub drafts: Drafts,
    /// The sidebar's three sections are open: smart lists, lists, tags.
    pub nav_open: [bool; 3],
    /// List groups folded in the "My lists" tree.
    pub folded_groups: BTreeSet<String>,
    /// A list's "Completed (n)" section is unfolded.
    pub completed_open: bool,
    /// Scheduled shows the planned month (else the list of days), and the month it shows (any
    /// day of it).
    pub planned_month: bool,
    pub month: NaiveDate,
    /// A list shows its board (To do / Doing / Done) instead of the list.
    pub board: bool,
    /// A phone's planned month lists the tasks of ONE day under its grid: the day picked (none: today when the
    /// month has it, else the first of the month, `views::day_listed`).
    pub month_day: Option<NaiveDate>,
    /// A phone's board shows ONE column at a time: its place in `views::Column::ALL`.
    pub board_column: usize,
    /// The ribbon's tab: 0 File (the location), 1 Home, 2 View.
    pub ribbon_tab: usize,
    pub page: Option<Page>,
    pub settings_category: usize,
    pub settings_search: String,
    /// The bar's state: the text, the popup, the history (azlin-appkit's `command_bar`).
    pub bar: azul_appkit::command_bar::BarState,
    /// The To-Do bar (the month and the day's tasks) stands beside the list (a desktop only).
    pub show_todo_bar: bool,
    /// The To-Do bar's day.
    pub todo_day: NaiveDate,
    /// The list whose settings the reading pane shows.
    pub editing_list: Option<String>,
    pub confirm: Option<Confirm>,
    // ---- reminders
    /// Tasks reminding now (ids), shown in the banner.
    pub banners: Vec<String>,
    /// The snoozed tasks' own reminders, by id: until when it is snoozed, and the reminder that is
    /// put back when the task is completed (a repeating task's next occurrence takes it).
    pub snoozed: BTreeMap<String, (NaiveDateTime, Option<model::Reminder>)>,
    /// `PlatformCapability::notifications()`: available, and the backend or why not.
    pub os_notifications: (bool, String),
    // ---- feedback
    pub notice: String,
    pub undo: Option<Undo>,
    /// The task a drag carries.
    pub drag: Option<String>,
    /// The moment the window was last built for (a new day rebuilds).
    pub clock: NaiveDateTime,
    // ---- the window on the widget family
    /// Desktop or phone: `AZTASKS_FORM`, else the window decides.
    pub form: FormFactor,
    /// Whether the last layout was a phone's (`azul_appkit::form::phone_of`: the engine's rule, which
    /// sees a desktop window that simulates a phone): what an event handler asks.
    pub phone: bool,
    /// The form the sidebar's state was decided for (`azul_appkit::shell::follow_form_factor`): a window that becomes a phone's or a
    /// desktop's again gets the state of that form.
    pub form_seen: Option<bool>,
    /// The sidebar's state: the rail, expanded, or the handle.
    pub sidebar: SidebarState,
    /// The phone's quick-action sheet, when one is open.
    pub sheet: Option<Sheet>,
    /// What the list's scroll reported, and the choice that holds the selection against it.
    pub scroll: ListScroll,
    /// The Preview shows (View > Preview).
    pub show_preview: bool,
    /// The size the Preview's drag left it at (0: the default).
    pub preview_size: f32,
    /// The export file that is shared once the write queue has landed it (set only where the
    /// platform has a share sheet, `share.rs`).
    pub pending_share: Option<String>,
}

/// A monthly or yearly repeat follows its task's due day of the month (the due date moved).
pub fn reanchor(t: &mut Task) {
    if let (Some(rule), Some(due)) = (t.repeat.as_mut(), t.due) {
        if matches!(rule.unit, crate::recur::Unit::Month | crate::recur::Unit::Year) {
            rule.month_day = Some(due.day());
        }
    }
}

/// The user's wall clock now, to the second.
#[must_use]
pub fn now() -> NaiveDateTime {
    let now = Local::now().naive_local();
    now.with_nanosecond(0).unwrap_or(now)
}

/// A local moment in UTC (the earlier of two at a clock change; as it is in a gap).
#[must_use]
pub fn local_to_utc(at: NaiveDateTime) -> NaiveDateTime {
    Local
        .from_local_datetime(&at)
        .earliest()
        .map_or(at, |local| local.naive_utc())
}

/// A UTC moment in local time.
#[must_use]
pub fn utc_to_local(at: NaiveDateTime) -> NaiveDateTime {
    Local.from_utc_datetime(&at).naive_local()
}

/// A new id: a random version-4 UUID (lower case), azul's `Uuid::from_seed` of a random
/// seed (as AzCalendar mints its event ids).
#[must_use]
pub fn new_id() -> String {
    azul::uuid::Uuid::from_seed(azul_storage::ids::random_seed())
        .as_str()
        .to_string()
}

impl Tasks {
    /// An empty state over `drive`, before the files are read.
    pub fn new(drive: Arc<dyn Drive>, root: PathBuf, view: View) -> Tasks {
        let clock = now();
        Tasks {
            lists: Vec::new(),
            tasks: Vec::new(),
            settings: Settings::default(),
            reading: Reading::NotYet,
            skipped: Vec::new(),
            drive,
            root,
            queue: WriteQueue::new(),
            task_files: TaskFiles::new(),
            lookout: Lookout::new(),
            doomed_files: Vec::new(),
            close_hold: store::CloseHold::default(),
            files: FileWork::default(),
            kit: azul::prelude::RefAny::new(()),
            import_path: String::new(),
            import_arrived: false,
            io_message: String::new(),
            sample_requested: false,
            view,
            selection: ListSelection::create(),
            search: String::new(),
            quick: QuickAdd::default(),
            drafts: Drafts::default(),
            nav_open: [true, true, true],
            folded_groups: BTreeSet::new(),
            completed_open: false,
            planned_month: false,
            month: clock.date(),
            board: false,
            month_day: None,
            board_column: 0,
            ribbon_tab: 1,
            page: None,
            settings_category: 0,
            settings_search: String::new(),
            bar: azul_appkit::command_bar::BarState::default(),
            show_todo_bar: false,
            todo_day: clock.date(),
            editing_list: None,
            confirm: None,
            banners: Vec::new(),
            snoozed: BTreeMap::new(),
            os_notifications: (false, String::new()),
            notice: String::new(),
            undo: None,
            drag: None,
            clock,
            form: FormFactor::Auto,
            phone: false,
            form_seen: None,
            sidebar: SidebarState::Rail,
            sheet: None,
            importer: azul_importer::ui::Host::default(),
            scroll: ListScroll::new(),
            show_preview: true,
            preview_size: 0.0,
            pending_share: None,
        }
    }

    // ==== Lookups ====

    #[must_use]
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.tasks.iter().position(|t| t.id == id)
    }

    #[must_use]
    pub fn list_index(&self, id: &str) -> Option<usize> {
        self.lists.iter().position(|l| l.id == id)
    }

    /// The name of list `id` ("" when it is not there).
    #[must_use]
    pub fn list_name(&self, id: &str) -> String {
        self.list_index(id)
            .map(|i| self.lists[i].name.clone())
            .unwrap_or_default()
    }

    /// The selected task, when exactly one is selected.
    #[must_use]
    pub fn selected_one(&self) -> Option<usize> {
        if self.selection.len() != 1 {
            return None;
        }
        self.selected().first().copied()
    }

    /// The selected tasks' indices.
    #[must_use]
    pub fn selected(&self) -> Vec<usize> {
        (0..self.tasks.len())
            .filter(|&i| self.is_selected(&self.tasks[i].id))
            .collect()
    }

    /// Whether task `id` is selected.
    #[must_use]
    pub fn is_selected(&self, id: &str) -> bool {
        self.selection.contains(ListSelection::key_of(id))
    }

    /// The selected tasks' ids.
    #[must_use]
    pub fn selected_ids(&self) -> Vec<String> {
        self.selected()
            .into_iter()
            .map(|i| self.tasks[i].id.clone())
            .collect()
    }

    /// The selection keys of the tasks on screen, top to bottom.
    fn shown_keys(&self) -> Vec<u64> {
        self.visible_order(now())
            .into_iter()
            .map(|i| ListSelection::key_of(self.tasks[i].id.as_str()))
            .collect()
    }

    /// What the task list shows now.
    #[must_use]
    pub fn sections(&self, now: NaiveDateTime) -> Vec<Section> {
        views::sections(
            &self.view,
            &self.tasks,
            &self.lists,
            now,
            self.settings.sort,
            self.settings.show_completed,
        )
    }

    /// The task list's rows top to bottom (a folded "Completed" section left out): what the
    /// arrow keys walk.
    #[must_use]
    pub fn visible_order(&self, now: NaiveDateTime) -> Vec<usize> {
        self.sections(now)
            .iter()
            .filter(|s| s.kind != views::SectionKind::Completed || self.completed_open)
            .flat_map(|s| s.tasks.iter().copied())
            .collect()
    }

    /// The list new tasks go to outside a list: the settings' default, else the first - the
    /// task store's rule, which every To-Do bar follows too.
    #[must_use]
    pub fn default_list(&self) -> Option<String> {
        model::default_list(&self.lists, &self.settings)
    }

    /// The parse context of the quick-add line now.
    pub fn parse_quick(&self, text: &str, now: NaiveDateTime) -> Parsed {
        let lists: Vec<(String, String)> = self
            .lists
            .iter()
            .map(|l| (l.id.clone(), l.name.clone()))
            .collect();
        let ctx = parse::Context {
            now,
            week_start: self.settings.week_start,
            lists: &lists,
        };
        parse::parse_with(text, &ctx, &self.quick.ignore)
    }

    // ==== Import / export (iCalendar VTODO, `vtodo.rs`) ====

    /// Exports the list shown (outside a list: every task) as an iCalendar file into AzTasks'
    /// folder of the data tree (`aztasks/exports/<list>.ics`), through the write queue; `now`
    /// is local, `to_utc` turns a local moment into UTC. Returns the file's key and how many
    /// to-dos it holds.
    pub fn export_tasks(
        &mut self,
        now: NaiveDateTime,
        to_utc: &dyn Fn(NaiveDateTime) -> NaiveDateTime,
    ) -> (String, usize) {
        let list = match &self.view {
            View::List(id) => self.lists.iter().find(|l| &l.id == id).cloned(),
            _ => None,
        };
        let name = list.as_ref().map_or("Tasks", |l| l.name.as_str());
        let tasks: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| list.as_ref().is_none_or(|l| t.list == l.id))
            .collect();
        let count = tasks.len();
        let text = crate::vtodo::write(&tasks, name, to_utc(now), to_utc);
        let key = azul_appkit::data::app_key(
            crate::ABOUT.app_folder,
            &format!("exports/{}", crate::vtodo::file_name_for(name)),
        );
        self.queue.put(key.clone(), text.into_bytes());
        (key, count)
    }

    /// Imports the to-dos of the iCalendar `text` into the default list, after its tasks, each
    /// queued; `to_local` turns a UTC moment into local time. Returns what could not be read.
    pub fn import_tasks(
        &mut self,
        text: &str,
        now: NaiveDateTime,
        to_local: &dyn Fn(NaiveDateTime) -> NaiveDateTime,
    ) -> Vec<String> {
        let Some(list) = self.default_list() else {
            return vec![azul_appkit::l10n::t("aztasks-import-no-list")];
        };
        let mut ids = new_id;
        let imported = crate::vtodo::read(text, &list, now, &mut ids, to_local);
        for mut t in imported.tasks {
            t.order = model::next_order(&self.tasks, &list);
            self.tasks.push(t);
            self.save_task(self.tasks.len() - 1);
        }
        imported.problems
    }

    // ==== Saving ====

    /// Queues task `i`'s file (with the date of its change), and its list's when another device deleted that.
    pub fn save_task(&mut self, i: usize) {
        let Some(t) = self.tasks.get_mut(i) else {
            return;
        };
        t.touch(Utc::now());
        let key = t.key();
        let json = model::task_to_json(t);
        let list = t.list.clone();
        self.queue.put(key, json.into_bytes());
        self.task_files.keep_list(&mut self.queue, &self.lists, &list);
    }

    /// Queues list `i`'s file.
    pub fn save_list(&mut self, i: usize) {
        let Some(l) = self.lists.get(i) else {
            return;
        };
        self.queue.put(l.key(), model::list_to_json(l).into_bytes());
    }

    pub fn save_settings(&mut self) {
        self.queue.put(
            model::SETTINGS_KEY.to_string(),
            model::settings_to_json(&self.settings).into_bytes(),
        );
    }

    // ==== Views and selection ====

    /// Shows `view`, keeping the selection only where it is still on screen; with none left, the
    /// first task of the view is selected (the Preview shows the top of the list).
    pub fn show(&mut self, view: View) {
        self.commit_drafts();
        self.view = view;
        self.editing_list = None;
        self.page = None;
        self.sheet = None;
        self.scroll.reset();
        let shown = self.shown_keys();
        self.selection.retain_in(shown);
        self.ensure_selection();
        self.sync_drafts();
        println!("AZTASKS_VIEW {}", self.view.name());
    }

    /// Selects the first task of the list when none is selected: the Preview shows the item at the
    /// top of the list, as the wireframe's rule has it. A list with no tasks selects nothing.
    pub fn ensure_selection(&mut self) {
        if !self.selection.is_empty() {
            return;
        }
        let order = self.visible_order(now());
        if let Some(&first) = order.first() {
            self.selection.click(ListSelection::key_of(self.tasks[first].id.as_str()));
        }
    }

    /// Selects task `id`: alone, toggled into the selection (`ctrl`), or the range from the
    /// anchor (`shift`) in the shown order. A choice holds the selection against the list's scroll
    /// until the list is scrolled on (`azul_appkit::follow`).
    pub fn select(&mut self, id: &str, shift: bool, ctrl: bool) {
        self.commit_drafts();
        self.editing_list = None;
        let shown = self.shown_keys();
        self.selection
            .select_in(shown, ListSelection::key_of(id), shift, ctrl);
        self.chose(id);
        if !shift {
            println!("AZTASKS_SELECTED {id}");
        }
    }

    /// The list reports that task `id` is the one the reader chose: the scroll holds it.
    fn chose(&mut self, id: &str) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        let rows = self.list_rows(now());
        if let Some(row) = nav::row_of(&rows, i) {
            self.scroll.chose(row);
        }
    }

    /// The task the list's top edge reached while it was scrolled: it is the selection and what the
    /// Preview shows (`task` is its index). Only a single selection follows: several tasks picked
    /// with Ctrl or Shift stay picked while the list scrolls (a range across a screen is possible).
    pub fn follow_top(&mut self, task: usize) {
        let Some(t) = self.tasks.get(task) else {
            return;
        };
        let id = t.id.clone();
        self.commit_drafts();
        self.selection.click(ListSelection::key_of(id.as_str()));
        self.sync_drafts();
        println!("AZTASKS_FOLLOW {id}");
    }

    /// What the list's scroll to rows `start..end` does to the selection and the Preview.
    pub fn scrolled(&mut self, start: usize, end: usize) -> bool {
        if self.selection.len() > 1 || self.editing_list.is_some() || self.page.is_some() {
            return false;
        }
        let rows = self.list_rows(now());
        let shown = self.selected_one();
        match self.scroll.scrolled(&rows, start, end, shown) {
            Follow::Keep => false,
            Follow::Move { key, .. } => {
                self.follow_top(key);
                true
            }
        }
    }

    // ==== The task list as the main view builds it ====

    /// The sections of the task list as the main view builds them, and how many tasks it leaves out
    /// (past `nav::MAX_ROWS`).
    #[must_use]
    pub fn list_plan(&self, sections: &[Section]) -> (Vec<nav::ListSection>, usize) {
        let info: Vec<nav::SectionInfo> = sections
            .iter()
            .map(|section| nav::SectionInfo {
                has_title: !section.title.is_empty(),
                completed: section.kind == SectionKind::Completed,
                tasks: section.tasks.clone(),
            })
            .collect();
        nav::plan_list(&info, self.completed_open, nav::MAX_ROWS)
    }

    /// Whether the main view is the list of tasks (a board and the planned month are the other
    /// layouts of the same tasks: they have no rows the Preview follows).
    #[must_use]
    pub fn shows_list(&self) -> bool {
        match &self.view {
            View::List(_) => !self.board,
            View::Smart(Smart::Scheduled) => !self.planned_month,
            _ => true,
        }
    }

    /// The rows of the task list in the order of the DOM (`None`: a title row); none while a board
    /// or the month is shown.
    #[must_use]
    pub fn list_rows(&self, now: NaiveDateTime) -> Vec<Option<usize>> {
        if !self.shows_list() {
            return Vec::new();
        }
        let sections = self.sections(now);
        nav::rows_of(&self.list_plan(&sections).0)
    }

    /// What the import file field says: the name of a file the picker gave (the folders of the person's machine do not belong on a
    /// screen), else what was typed. The file is read from `import_path` either way.
    #[must_use]
    pub fn import_field_text(&self) -> String {
        if self.import_arrived {
            azul_appkit::arrive::file_label(std::path::Path::new(&self.import_path))
        } else {
            self.import_path.clone()
        }
    }

    /// The selected task, when exactly one is selected.
    #[must_use]
    pub fn selected_task(&self) -> Option<&Task> {
        self.selected_one().and_then(|i| self.tasks.get(i))
    }

    /// The tasks a drop lands: the dragged one, or the whole selection when it is part of it;
    /// the drag is over.
    pub fn take_dropped(&mut self) -> Vec<String> {
        let Some(dragged) = self.drag.take() else {
            return Vec::new();
        };
        if self.is_selected(&dragged) {
            self.selected_ids()
        } else {
            vec![dragged]
        }
    }

    /// A drop on a row of the sidebar (`nav::drop_effect`): the tasks the drag carries (`take_dropped`) are moved to the list, dated today or
    /// tomorrow, flagged, completed or tagged; they remind again where their day changed. The attachment folders to move are returned.
    pub fn apply_drop(&mut self, effect: nav::DropEffect, now: NaiveDateTime) -> Vec<(String, String)> {
        use nav::DropEffect as E;
        let ids = self.take_dropped();
        if ids.is_empty() {
            return Vec::new();
        }
        match effect {
            E::Nothing => {}
            E::MoveTo(place) => {
                if let Some(list) = self.lists.get(place).map(|l| l.id.clone()) {
                    return self.move_tasks(&ids, &list);
                }
            }
            E::Tag(place) => {
                if let Some((tag, _)) = views::tags(&self.tasks).get(place).cloned() {
                    for id in &ids {
                        if let Some(i) = self.index_of(id) {
                            if self.tasks[i].add_tag(&tag) {
                                self.save_task(i);
                            }
                        }
                    }
                }
            }
            E::DueToday | E::DueTomorrow | E::Flag | E::Complete => {
                for id in &ids {
                    let Some(i) = self.index_of(id) else {
                        continue;
                    };
                    match effect {
                        E::DueToday => self.tasks[i].due = Some(now.date()),
                        E::DueTomorrow => self.tasks[i].due = Some(now.date() + chrono::Duration::days(1)),
                        E::Flag => self.tasks[i].flagged = true,
                        _ => {
                            if !self.tasks[i].is_done() {
                                self.toggle_done(i, now);
                            }
                            continue;
                        }
                    }
                    self.tasks[i].reminded = None;
                    if effect != E::Flag {
                        reanchor(&mut self.tasks[i]);
                    }
                    self.save_task(i);
                }
            }
        }
        Vec::new()
    }

    /// Moves the selection one row up or down (`extend`: Shift held).
    pub fn step_selection(&mut self, down: bool, extend: bool) {
        self.commit_drafts();
        self.editing_list = None;
        let shown = self.shown_keys();
        let delta = if down { 1 } else { -1 };
        let Some(key) = self.selection.step_in(shown, delta, extend, false).into_option() else {
            return;
        };
        let id = self
            .tasks
            .iter()
            .find(|t| ListSelection::key_of(t.id.as_str()) == key)
            .map(|t| t.id.clone());
        if let Some(id) = id {
            self.chose(&id);
            if !extend {
                println!("AZTASKS_SELECTED {id}");
            }
        }
    }

    /// Whether something is on its way to the drive: queued writes, or files being copied or moved
    /// (attachments). A close waits for it.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        !self.queue.is_idle()
            || self.files.running > 0
            || (!self.doomed_files.is_empty() && self.queue.failures().is_empty())
    }

    // ==== Drafts ====

    /// Keeps the notes as typed so far (the tick calls it): a crash or a phone that ends the app
    /// loses a few seconds, not the text. The title waits for Enter or the blur: Escape takes it back.
    pub fn keep_typed_notes(&mut self) {
        let Some(i) = self.index_of(&self.drafts.task) else {
            return;
        };
        if self.commit_notes(i) {
            self.save_task(i);
        }
    }

    /// The typed notes go into task `i`. Notes another device wrote since the field was filled, which
    /// the user did not see, are kept with the task. Whether the task changed.
    fn commit_notes(&mut self, i: usize) -> bool {
        let d = &mut self.drafts;
        if d.notes == d.notes_from {
            return false;
        }
        let t = &mut self.tasks[i];
        let changed = t.notes != d.notes;
        if changed && t.notes != d.notes_from {
            let theirs = t.notes.clone();
            task_merge::keep_value(t, task_merge::NOTES, theirs);
        }
        t.notes.clone_from(&d.notes);
        d.notes_from.clone_from(&d.notes);
        changed
    }

    /// The step typed into "Add a step" becomes one of task `i`.
    fn commit_step(&mut self, i: usize) -> bool {
        let title = std::mem::take(&mut self.drafts.step).trim().to_string();
        if title.is_empty() {
            return false;
        }
        let steps = &mut self.tasks[i].subtasks;
        let mut n = steps.len() + 1;
        while steps.iter().any(|x| x.id == format!("s{n}")) {
            n += 1;
        }
        steps.push(model::Subtask { id: format!("s{n}"), title, done: false });
        true
    }

    /// The tag typed into the tags' field becomes one of task `i`.
    fn commit_tag(&mut self, i: usize) -> bool {
        self.drafts.tag_active = None;
        let tag = std::mem::take(&mut self.drafts.tag);
        self.tasks[i].add_tag(&tag)
    }

    /// The typed title goes into task `i`, as [`Tasks::commit_notes`]; an empty one is none.
    fn commit_title(&mut self, i: usize) -> bool {
        let d = &mut self.drafts;
        let title = d.title.trim().to_string();
        if d.title == d.title_from || title.is_empty() {
            return false;
        }
        let t = &mut self.tasks[i];
        let changed = t.title != title;
        if changed && t.title != d.title_from {
            let theirs = t.title.clone();
            task_merge::keep_value(t, task_merge::TITLE, theirs);
        }
        t.title = title;
        d.title_from.clone_from(&d.title);
        changed
    }

    /// The fields show the task again after another device changed it, unless they are being typed
    /// into. Whether a field's text is another one now.
    pub fn refresh_drafts(&mut self) -> bool {
        let Some(i) = self.index_of(&self.drafts.task).filter(|_| !self.drafts.writing) else {
            return self.refresh_list_drafts();
        };
        let (t, d) = (&self.tasks[i], &mut self.drafts);
        let mut changed = false;
        if d.title == d.title_from && d.title != t.title {
            d.title.clone_from(&t.title);
            d.title_from.clone_from(&t.title);
            changed = true;
        }
        if d.notes == d.notes_from && d.notes != t.notes {
            d.notes.clone_from(&t.notes);
            d.notes_from.clone_from(&t.notes);
            changed = true;
        }
        changed | self.refresh_list_drafts()
    }

    /// [`Tasks::refresh_drafts`] of the list settings' fields.
    fn refresh_list_drafts(&mut self) -> bool {
        let d = &mut self.drafts;
        let mut changed = false;
        if let Some(l) = self.lists.iter().find(|l| l.id == d.list) {
            if d.list_name == d.list_name_from && d.list_name != l.name {
                d.list_name.clone_from(&l.name);
                d.list_name_from.clone_from(&l.name);
                changed = true;
            }
            if d.list_group == d.list_group_from && d.list_group != l.group {
                d.list_group.clone_from(&l.group);
                d.list_group_from.clone_from(&l.group);
                changed = true;
            }
        }
        changed
    }

    /// The fields of the list settings show list `li`.
    pub fn open_list_drafts(&mut self, li: usize) {
        let Some(l) = self.lists.get(li) else {
            return;
        };
        let d = &mut self.drafts;
        d.list.clone_from(&l.id);
        d.list_name.clone_from(&l.name);
        d.list_name_from.clone_from(&l.name);
        d.list_group.clone_from(&l.group);
        d.list_group_from.clone_from(&l.group);
    }

    /// Writes the name and group typed in the list settings into their list.
    pub fn commit_list_drafts(&mut self) {
        let Some(li) = self.list_index(&self.drafts.list.clone()) else {
            return;
        };
        let name = self.drafts.list_name.trim().to_string();
        let group = self.drafts.list_group.trim().to_string();
        let mut changed = false;
        let typed_name = self.drafts.list_name != self.drafts.list_name_from;
        if typed_name && !name.is_empty() && self.lists[li].name != name {
            // Renamed elsewhere since the field was filled: that name is kept too.
            if self.lists[li].name != self.drafts.list_name_from {
                let theirs = self.lists[li].name.clone();
                task_merge::keep_list_value(&mut self.lists[li], task_merge::NAME, theirs);
            }
            self.lists[li].name = name;
            self.drafts.list_name_from = self.drafts.list_name.clone();
            changed = true;
        }
        let typed_group = self.drafts.list_group != self.drafts.list_group_from;
        if typed_group && self.lists[li].group != group {
            if self.lists[li].group != self.drafts.list_group_from {
                let theirs = self.lists[li].group.clone();
                task_merge::keep_list_value(&mut self.lists[li], task_merge::GROUP, theirs);
            }
            self.lists[li].group = group;
            self.drafts.list_group_from = self.drafts.list_group.clone();
            changed = true;
        }
        if changed {
            self.save_list(li);
        }
    }

    /// Writes the title and notes typed in the detail pane into their task (and the list
    /// settings' name and group into their list).
    pub fn commit_drafts(&mut self) {
        self.commit_list_drafts();
        let Some(i) = self.index_of(&self.drafts.task.clone()) else {
            return;
        };
        let title = self.commit_title(i);
        let notes = self.commit_notes(i);
        let step = self.commit_step(i);
        let tag = self.commit_tag(i);
        if title || notes || step || tag {
            self.save_task(i);
        }
    }

    /// Points the title / notes drafts at the selected task (when it changed).
    pub fn sync_drafts(&mut self) {
        let Some(i) = self.selected_one() else {
            self.drafts.task.clear();
            self.drafts.writing = false;
            return;
        };
        if self.drafts.task != self.tasks[i].id {
            self.drafts.task = self.tasks[i].id.clone();
            self.drafts.title = self.tasks[i].title.clone();
            self.drafts.title_from = self.tasks[i].title.clone();
            self.drafts.notes = self.tasks[i].notes.clone();
            self.drafts.notes_from = self.tasks[i].notes.clone();
            self.drafts.writing = false;
            self.drafts.step.clear();
            self.drafts.tag.clear();
            self.drafts.tag_active = None;
            self.drafts.custom_repeat = false;
        }
    }

    // ==== Tasks ====

    /// A list to put a task in: the one named, else the view's, else the default; a first
    /// list "Tasks" is made when there is none.
    pub fn target_list(&mut self, named: Option<String>) -> String {
        if let Some(id) = named.filter(|id| self.list_index(id).is_some()) {
            return id;
        }
        if let View::List(id) = &self.view {
            if self.list_index(id).is_some() {
                return id.clone();
            }
        }
        match self.default_list() {
            Some(id) => id,
            // A list's name in its file: in the window's language.
            None => self.new_list(&azul_appkit::l10n::t("aztasks-tasks"), ""),
        }
    }

    /// Adds the task a quick-add line describes, in the shown view's sense (Today: due
    /// today; Flagged: flagged; a tag: tagged), selects it and returns its index.
    pub fn add_parsed(&mut self, p: Parsed, now: NaiveDateTime) -> usize {
        let list = self.target_list(p.list.clone());
        let mut t = Task::new(new_id(), list.clone(), p.title.clone(), now);
        t.due = p.due;
        t.due_time = p.due.and(p.time);
        t.repeat = p.repeat.clone();
        t.priority = p.priority.unwrap_or_default();
        t.flagged = p.flagged;
        for tag in &p.tags {
            t.add_tag(tag);
        }
        match &self.view {
            View::Smart(Smart::Today | Smart::Upcoming | Smart::Scheduled) if t.due.is_none() => {
                t.due = Some(now.date());
            }
            View::Smart(Smart::Flagged) => t.flagged = true,
            View::Tag(tag) => {
                let tag = tag.clone();
                t.add_tag(&tag);
            }
            _ => {}
        }
        t.order = views::next_order(&self.tasks, &list);
        println!(
            "AZTASKS_ADDED {} {} {}",
            t.id,
            list,
            t.due.map_or_else(|| "-".to_string(), model::format_date)
        );
        let id = t.id.clone();
        self.tasks.push(t);
        let i = self.tasks.len() - 1;
        self.save_task(i);
        self.selection.click(ListSelection::key_of(id.as_str()));
        i
    }

    /// Task `id` reminds again ten minutes after `now`.
    pub fn snooze(&mut self, id: &str, now: NaiveDateTime) {
        let Some(i) = self.index_of(id) else {
            return;
        };
        let until = now + chrono::Duration::minutes(10);
        let own = match self.snoozed.get(id) {
            // Snoozed once more: its own reminder is the one from before the first time.
            Some((at, own)) if self.tasks[i].reminder == Some(model::Reminder::At(*at)) => *own,
            _ => self.tasks[i].reminder,
        };
        self.snoozed.insert(id.to_string(), (until, own));
        self.tasks[i].reminder = Some(model::Reminder::At(until));
        self.tasks[i].reminded = None;
        self.banners.retain(|b| b != id);
        self.save_task(i);
    }

    /// Completes task `i` (or opens it again). A repeating task leaves its next occurrence
    /// behind as a new task, which takes the rule; the completed one keeps none, so opening
    /// it again does not make a second one. Returns the new task's index.
    pub fn toggle_done(&mut self, i: usize, now: NaiveDateTime) -> Option<usize> {
        if i >= self.tasks.len() {
            return None;
        }
        if self.tasks[i].is_done() {
            self.tasks[i].completed = None;
            println!("AZTASKS_REOPENED {}", self.tasks[i].id);
            self.save_task(i);
            return None;
        }
        // The snooze is over: the next occurrence reminds as this one was meant to.
        if let Some((until, own)) = self.snoozed.remove(&self.tasks[i].id) {
            if self.tasks[i].reminder == Some(model::Reminder::At(until)) {
                self.tasks[i].reminder = own;
            }
        }
        // The task store's completion (shared with the To-Do bars): a repeating task hands its
        // rule to the next occurrence.
        let next_id = self.tasks[i].next_id();
        // The next occurrence may be there already: ticked off on another device too, which gives it the
        // same id. It stays as it is.
        let next = self.tasks[i].complete(next_id, now, Utc::now()).filter(|t| self.index_of(&t.id).is_none());
        println!("AZTASKS_COMPLETED {}", self.tasks[i].id);
        let spawned = next.map(|t| {
            println!(
                "AZTASKS_SPAWNED {} {}",
                t.id,
                t.due.map_or_else(|| "-".to_string(), model::format_date)
            );
            self.tasks.push(t);
            self.tasks.len() - 1
        });
        self.save_task(i);
        if let Some(n) = spawned {
            self.save_task(n);
        }
        self.banners.retain(|id| *id != self.tasks[i].id);
        spawned
    }

    /// A board's drop: task `i` to `column` at `now` - To do and Doing open it (again) and
    /// mark it not started / started, Done completes it (a repeating task leaves its next
    /// occurrence behind). Returns the index of a spawned next occurrence.
    pub fn move_to_column(&mut self, i: usize, column: views::Column, now: NaiveDateTime) -> Option<usize> {
        if i >= self.tasks.len() || views::Column::of(&self.tasks[i]) == column {
            return None;
        }
        println!("AZTASKS_COLUMN {} {}", self.tasks[i].id, column.key());
        if column == views::Column::Done {
            return self.toggle_done(i, now);
        }
        if self.tasks[i].is_done() {
            self.toggle_done(i, now);
        }
        self.tasks[i].set_started(column == views::Column::Doing, now, Utc::now());
        self.save_task(i);
        None
    }

    /// The planned month's drop: task `i` due on `day` (its time kept; a monthly or yearly
    /// repeat takes the new day of the month; it reminds again).
    pub fn reschedule(&mut self, i: usize, day: NaiveDate) {
        let Some(t) = self.tasks.get_mut(i) else {
            return;
        };
        if t.due == Some(day) {
            return;
        }
        t.due = Some(day);
        t.reminded = None;
        reanchor(t);
        println!("AZTASKS_DUE {} {}", t.id, model::format_date(day));
        self.save_task(i);
    }

    /// Starts the selected tasks that are open (To do -> Doing), or puts them back when they are all started already
    /// (Doing -> To do): a completed task is left as it is (the Complete row opens it again).
    pub fn toggle_started_selected(&mut self, now: NaiveDateTime) {
        let picked: Vec<usize> = self.selected().into_iter().filter(|&i| !self.tasks[i].is_done()).collect();
        let all_started = !picked.is_empty() && picked.iter().all(|&i| self.tasks[i].started.is_some());
        let target = if all_started { views::Column::ToDo } else { views::Column::Doing };
        for i in picked {
            self.move_to_column(i, target, now);
        }
    }

    /// Completes the selected tasks (or opens them again when all are completed).
    pub fn toggle_selected(&mut self, now: NaiveDateTime) {
        let picked = self.selected();
        let all_done = !picked.is_empty() && picked.iter().all(|&i| self.tasks[i].is_done());
        for i in picked {
            if self.tasks[i].is_done() == all_done {
                self.toggle_done(i, now);
            }
        }
    }

    /// Deletes the tasks `ids` (kept for "Undo"); returns the attachment folders of the
    /// PREVIOUS undo, which are now gone for good (the caller deletes them).
    pub fn delete_tasks(&mut self, ids: &[String]) -> Vec<String> {
        self.commit_drafts();
        let mut undo = Undo::default();
        // (each once through the tasks, the files and the selection, not once for every task that goes)
        let mut place: HashMap<&str, usize> = HashMap::new();
        for (at, id) in ids.iter().enumerate() {
            place.entry(id.as_str()).or_insert(at);
        }
        let (mut going, staying): (Vec<Task>, Vec<Task>) =
            std::mem::take(&mut self.tasks).into_iter().partition(|t| place.contains_key(t.id.as_str()));
        self.tasks = staying;
        going.sort_by_key(|t| place.get(t.id.as_str()).copied());
        let keys: Vec<String> = going.iter().map(Task::key).collect();
        self.task_files.delete(&mut self.queue, &keys);
        for t in going {
            if !t.attachments.is_empty() {
                undo.prefixes.push(model::attachments_prefix(&t.list, &t.id));
            }
            println!("AZTASKS_DELETED {}", t.id);
            undo.tasks.push(t);
        }
        let gone: HashSet<u64> = ids.iter().map(|id| ListSelection::key_of(id.as_str())).collect();
        let kept: Vec<u64> = self
            .selection
            .keys
            .as_ref()
            .iter()
            .copied()
            .filter(|k| !gone.contains(k))
            .collect();
        self.selection.retain_in(kept);
        self.ensure_selection();
        self.sync_drafts();
        self.banners.retain(|id| !place.contains_key(id.as_str()));
        let n = undo.tasks.len();
        self.notice = match n {
            0 => String::new(),
            1 => azul_appkit::l10n::t_args(
                "aztasks-deleted-one",
                &[("title", azul_appkit::l10n::Arg::from(undo.tasks[0].title.as_str()))],
            ),
            n => azul_appkit::l10n::t_args("aztasks-deleted-many", &[("count", azul_appkit::l10n::Arg::from(n))]),
        };
        let gone = self.undo.take().map(|u| u.prefixes).unwrap_or_default();
        if n > 0 {
            self.undo = Some(undo);
        }
        gone
    }

    /// The window closes, and "Undo" ends with it: the files of what was deleted go too (the close waits
    /// for that). Left there, a removed file would be nobody's.
    pub fn end_undo(&mut self) {
        if let Some(undo) = self.undo.take() {
            self.doomed_files.extend(undo.prefixes);
        }
    }

    /// Takes the file `n` off task `i`, for "Undo"; returns the files of the undo before, which are gone
    /// for good now.
    pub fn remove_file(&mut self, i: usize, n: usize) -> Vec<String> {
        if self.tasks.get(i).is_none_or(|t| n >= t.attachments.len()) {
            return Vec::new();
        }
        let file = self.tasks[i].attachments.remove(n);
        let t = &self.tasks[i];
        self.notice = azul_appkit::l10n::t_args(
            "aztasks-removed-file",
            &[("name", azul_appkit::l10n::Arg::from(file.name.as_str()))],
        );
        let undo = Undo {
            tasks: Vec::new(),
            prefixes: model::attachment_key(&t.list, &t.id, &file.name).into_iter().collect(),
            file: Some((t.id.clone(), file)),
        };
        self.save_task(i);
        self.undo.replace(undo).map(|u| u.prefixes).unwrap_or_default()
    }

    /// Puts the last deleted tasks (or the removed file) back.
    pub fn undo_delete(&mut self) {
        let Some(undo) = self.undo.take() else {
            return;
        };
        if let Some((id, file)) = undo.file {
            if let Some(i) = self.index_of(&id) {
                if !self.tasks[i].attachments.iter().any(|a| a.name == file.name) {
                    self.tasks[i].attachments.push(file);
                    self.save_task(i);
                }
            }
        }
        for t in undo.tasks {
            let id = t.id.clone();
            if self.index_of(&id).is_some() {
                // Another device edited it, and it is back already.
                continue;
            }
            self.tasks.push(t);
            let i = self.tasks.len() - 1;
            self.save_task(i);
            self.selection.click(ListSelection::key_of(id.as_str()));
        }
        self.notice.clear();
    }

    /// Moves the tasks `ids` to list `list` (at its end). Returns the attachment folders to
    /// move: `(from, to)`.
    pub fn move_tasks(&mut self, ids: &[String], list: &str) -> Vec<(String, String)> {
        let mut moves = Vec::new();
        if self.list_index(list).is_none() {
            return moves;
        }
        for id in ids {
            let Some(i) = self.index_of(id) else {
                continue;
            };
            if self.tasks[i].list == list {
                continue;
            }
            let old_list = self.tasks[i].list.clone();
            if !self.tasks[i].attachments.is_empty() {
                moves.push((
                    model::attachments_prefix(&old_list, id),
                    model::attachments_prefix(list, id),
                ));
            }
            self.tasks[i].order = views::next_order(&self.tasks, list);
            self.tasks[i].list = list.to_string();
            println!("AZTASKS_MOVED {id} {list}");
            self.save_task(i);
            self.task_files.moved(&mut self.queue, &self.tasks[i], &old_list);
        }
        moves
    }

    /// Moves task `moving` in front of task `before` (a drop); across lists it moves to
    /// that list first. Returns attachment folders to move.
    pub fn drop_before(&mut self, moving: &str, before: Option<&str>) -> Vec<(String, String)> {
        let Some(m) = self.index_of(moving) else {
            return Vec::new();
        };
        let target_list = before
            .and_then(|b| self.index_of(b))
            .map(|b| self.tasks[b].list.clone());
        let mut moves = Vec::new();
        if let Some(list) = target_list.filter(|l| *l != self.tasks[m].list) {
            moves = self.move_tasks(&[moving.to_string()], &list);
        }
        let (Some(m), b) = (self.index_of(moving), before.and_then(|b| self.index_of(b))) else {
            return moves;
        };
        for i in views::reorder(&mut self.tasks, m, b) {
            self.save_task(i);
        }
        moves
    }

    /// Alt+Up / Alt+Down on the selected task.
    pub fn step_order(&mut self, up: bool) {
        let Some(i) = self.selected_one() else {
            return;
        };
        for j in views::move_step(&mut self.tasks, i, up) {
            self.save_task(j);
        }
    }

    // ==== Lists ====

    /// Makes a list (at the end) and returns its id.
    pub fn new_list(&mut self, name: &str, group: &str) -> String {
        let order = self.lists.iter().map(|l| l.order).max().unwrap_or(0) + 1;
        let mut l = TaskList::new(new_id(), name.to_string(), order);
        l.group = group.trim().to_string();
        let palette = model::ListColor::ALL;
        l.color = palette[self.lists.len() % palette.len()];
        let id = l.id.clone();
        println!("AZTASKS_LIST {} {}", l.id, l.name);
        self.lists.push(l);
        self.save_list(self.lists.len() - 1);
        id
    }

    /// Deletes list `id` and its tasks; returns the folders whose files go with them.
    pub fn delete_list(&mut self, id: &str) -> Vec<String> {
        let Some(li) = self.list_index(id) else {
            return Vec::new();
        };
        let l = self.lists.remove(li);
        self.queue.delete(l.key());
        // Every file of it that is known here. A task another device put there meanwhile stays, and
        // brings the list back.
        for key in self.task_files.keys_of_list(id) {
            self.queue.delete(key);
        }
        self.task_files.deleted_list(l.clone());
        let ids: Vec<String> = self
            .tasks
            .iter()
            .filter(|t| t.list == id)
            .map(|t| t.id.clone())
            .collect();
        let mut gone = self.delete_tasks(&ids);
        // The list's tasks do not come back with "Undo" (their list is gone).
        if let Some(u) = self.undo.take() {
            gone.extend(u.prefixes);
        }
        self.notice = azul_appkit::l10n::t_args(
            "aztasks-deleted-list",
            &[("name", azul_appkit::l10n::Arg::from(l.name.as_str()))],
        );
        if self.view == View::List(id.to_string()) {
            self.view = View::Smart(Smart::Today);
        }
        if self.settings.default_list == id {
            self.settings.default_list.clear();
            self.save_settings();
        }
        gone
    }

    /// Deletes the completed tasks finished more than 30 days ago; returns attachment
    /// folders to delete.
    pub fn clear_completed(&mut self, now: NaiveDateTime) -> Vec<String> {
        let cutoff = now - chrono::Duration::days(30);
        let ids: Vec<String> = self
            .tasks
            .iter()
            .filter(|t| t.completed.is_some_and(|c| c < cutoff))
            .map(|t| t.id.clone())
            .collect();
        let mut gone = self.delete_tasks(&ids);
        if let Some(u) = self.undo.take() {
            gone.extend(u.prefixes);
        }
        self.notice = azul_appkit::l10n::t_args(
            "aztasks-cleared",
            &[("count", azul_appkit::l10n::Arg::from(ids.len()))],
        );
        gone
    }

    // ==== What another device's change won over ====

    /// Task `id` takes the kept value `n`; the value it had is kept in its place. Returns the attachment
    /// folders to move (the value may be the list).
    pub fn take_kept(&mut self, id: &str, n: usize) -> Vec<(String, String)> {
        self.commit_drafts();
        let Some(i) = self.index_of(id) else {
            return Vec::new();
        };
        let Some(kept) = self.tasks[i].kept.get(n).cloned() else {
            return Vec::new();
        };
        let mut moves = Vec::new();
        if kept.field == task_merge::LIST {
            let old = self.tasks[i].list.clone();
            moves = self.move_tasks(&[id.to_string()], &kept.value);
            if self.tasks[i].list == old {
                // That list is gone.
                return moves;
            }
            self.tasks[i].kept[n].value = old;
        } else if !task_merge::take_kept(&mut self.tasks[i], n) {
            return moves;
        }
        self.save_task(i);
        self.drafts.writing = false;
        self.refresh_drafts();
        moves
    }

    /// Task `id` drops the kept value `n`.
    pub fn drop_kept(&mut self, id: &str, n: usize) {
        if let Some(i) = self.index_of(id) {
            if n < self.tasks[i].kept.len() {
                self.tasks[i].kept.remove(n);
                self.save_task(i);
            }
        }
    }

    /// [`Tasks::take_kept`] of list `id`: its name or its group.
    pub fn take_list_kept(&mut self, id: &str, n: usize) {
        self.commit_list_drafts();
        if let Some(li) = self.list_index(id) {
            if task_merge::take_list_kept(&mut self.lists[li], n) {
                self.save_list(li);
                self.open_list_drafts(li);
            }
        }
    }

    /// [`Tasks::drop_kept`] of list `id`.
    pub fn drop_list_kept(&mut self, id: &str, n: usize) {
        if let Some(li) = self.list_index(id) {
            if n < self.lists[li].kept.len() {
                self.lists[li].kept.remove(n);
                self.save_list(li);
            }
        }
    }

    /// Adds the sample lists and tasks (the empty state's "Add the sample tasks").
    pub fn add_sample(&mut self, now: NaiveDateTime) {
        let mut mint = new_id;
        let (lists, tasks) = crate::sample::sample_in(&azul_appkit::l10n::locale(), now, &mut mint);
        let first_list = self.lists.len();
        let first_task = self.tasks.len();
        let base = self.lists.iter().map(|l| l.order).max().unwrap_or(0);
        for mut l in lists {
            l.order += base;
            self.lists.push(l);
        }
        self.tasks.extend(tasks);
        for i in first_list..self.lists.len() {
            self.save_list(i);
        }
        for i in first_task..self.tasks.len() {
            self.save_task(i);
        }
        self.notice = azul_appkit::l10n::t("aztasks-sample-added");
    }

    // ==== Loading ====

    /// Runs `f` on the task files with the lists and tasks of the window.
    fn with_book(&mut self, f: impl FnOnce(&mut TaskFiles, &mut Book<'_>) -> News) -> News {
        let mut files = std::mem::take(&mut self.task_files);
        let d = &self.drafts;
        let typing = d.writing || !d.step.is_empty() || !d.tag.is_empty();
        let mut book = Book {
            lists: &mut self.lists,
            tasks: &mut self.tasks,
            settings: &mut self.settings,
            queue: &mut self.queue,
            typing: typing.then_some(self.drafts.task.as_str()),
        };
        let news = f(&mut files, &mut book);
        self.task_files = files;
        news
    }

    /// Takes in what a batch did: a task another device changed meanwhile was merged on the way.
    pub fn take_saved(&mut self, saved: &Saved) -> News {
        self.keep_typed_notes();
        let news = self.with_book(|files, book| files.take_saved(book, saved, Utc::now()));
        self.show_news(&news);
        news
    }

    /// Says that a task, or a list, has two versions of one field, or that a task was made of two versions and may show
    /// again what one of them had taken away.
    fn tell_conflicts(&mut self, news: &News) {
        let word = |is_kept: bool| if is_kept { "aztasks-both-kept" } else { "aztasks-both-in-one" };
        let task = news.conflicts.first().and_then(|id| self.index_of(id)).map(|i| &self.tasks[i]);
        let task = task.map(|t| (word(!t.kept.is_empty()), t.title.clone()));
        let list = news.lists.first().map(|name| {
            let is_kept = self.lists.iter().any(|l| l.name == *name && !l.kept.is_empty());
            (word(is_kept), name.clone())
        });
        if let Some((word, title)) = task.or(list) {
            self.notice = azul_appkit::l10n::t_args(word, &[("title", azul_appkit::l10n::Arg::from(title))]);
        } else if news.settings {
            self.notice = azul_appkit::l10n::t("aztasks-settings-both-in-one");
        }
    }

    /// What another device did shows in the window: the selection, the reminders and "Undo" follow.
    fn show_news(&mut self, news: &News) {
        if !news.changed {
            return;
        }
        for id in &news.arrived {
            println!("AZTASKS_ARRIVED {id}");
        }
        for id in &news.gone {
            println!("AZTASKS_GONE {id}");
        }
        self.banners.retain(|id| !news.gone.contains(id));
        // A deleted task that was edited elsewhere is back, and its files stay.
        let back = |list: &str| news.arrived.iter().any(|id| list.ends_with(&format!("/{id}/")));
        self.doomed_files.retain(|prefix| !back(prefix));
        if let Some(undo) = &mut self.undo {
            let before = undo.tasks.len();
            undo.tasks.retain(|t| !news.arrived.contains(&t.id));
            undo.prefixes.retain(|prefix| !back(prefix));
            if undo.tasks.is_empty() && before > 0 {
                self.undo = None;
                self.notice = azul_appkit::l10n::t("aztasks-deleted-is-back");
            }
        }
        self.tell_conflicts(news);
        if let View::List(id) = &self.view {
            if self.list_index(id).is_none() {
                self.view = View::Smart(Smart::Today);
            }
        }
        if self.editing_list.as_ref().is_some_and(|id| self.list_index(id).is_none()) {
            self.editing_list = None;
        }
        let there: Vec<u64> = self.tasks.iter().map(|t| ListSelection::key_of(t.id.as_str())).collect();
        self.selection.retain_in(there);
        self.ensure_selection();
        self.sync_drafts();
    }

    /// Takes in a scan of the files. The first one is the start: an empty folder gets a first list named
    /// `first_list` ("Tasks" in the window's language), or the sample when `--sample` asked for it.
    pub fn take_scan(&mut self, scan: TaskScan, now: NaiveDateTime, first_list: &str) -> News {
        self.skipped.clone_from(&scan.skipped);
        self.keep_typed_notes();
        let news = self.with_book(|files, book| files.take_scan(book, scan, Utc::now()));
        let first = !std::mem::replace(&mut self.reading, Reading::Read).was_read();
        if first {
            self.start_with(now, first_list);
            self.tell_conflicts(&news);
        } else {
            self.show_news(&news);
        }
        news
    }

    /// The window's first look at its files.
    fn start_with(&mut self, now: NaiveDateTime, first_list: &str) {
        if self.lists.is_empty() && self.tasks.is_empty() {
            if self.sample_requested {
                self.add_sample(now);
                // asked for on the command line (or by the scenario op): it is no news in the window
                self.notice.clear();
            } else {
                // The first list's name in its file: in the window's language, said by the caller (a job's answer
                // is no layout pass: `t` has no language there and would write the key into the file).
                self.new_list(first_list, "");
            }
        } else if self.sample_requested {
            self.notice = azul_appkit::l10n::t("aztasks-sample-not-added");
        }
        if let View::List(id) = &self.view {
            if self.list_index(id).is_none() {
                self.view = View::Smart(Smart::Today);
            }
        }
        self.ensure_selection();
        self.sync_drafts();
        println!(
            "AZTASKS_LOADED {} {} {}",
            self.lists.len(),
            self.tasks.len(),
            self.skipped.len()
        );
    }
}

#[cfg(test)]
#[path = "state_follow_test.rs"]
mod state_follow_test;

#[cfg(test)]
#[path = "state_keep_test.rs"]
mod state_keep_test;

#[cfg(test)]
#[path = "state_sync_test.rs"]
mod state_sync_test;

#[cfg(test)]
#[path = "state_import_test.rs"]
mod state_import_test;

#[cfg(test)]
mod tests {
    use azul_pim::testing::TempDir;
    use azul_storage::LocalDrive;

    use super::*;

    #[test]
    fn a_task_azcalendars_old_to_do_bar_wrote_is_written_back_in_the_shared_format() {
        let _words = crate::l10n::in_english();
        // AzTasks and AzCalendar share one store; a file of the old
        // `azcalendar.task` format in it is read and rewritten as an AzTasks task.
        let dir = TempDir::create();
        let drive = LocalDrive::new(&dir.0);
        let id = "0b0f6f2e-5b8e-4c43-9a57-3f1f0d6f4b1a";
        let key = model::task_key("default", id);
        let old = format!(
            "{{\"format\": \"azcalendar.task\", \"version\": 1, \"id\": \"{id}\", \
             \"title\": \"Book the room\", \"done\": false}}"
        );
        drive.put(&key, old.as_bytes()).unwrap();
        let scan = azul_pim::task_sync::read(&drive, &std::collections::HashMap::new(), Utc::now()).unwrap();
        let mut s = Tasks::new(
            Arc::new(LocalDrive::new(&dir.0)),
            dir.0.clone(),
            View::Smart(Smart::Today),
        );
        s.take_scan(scan, now(), "Tasks");
        assert_eq!(s.tasks.len(), 1);
        assert_eq!(s.tasks[0].title, "Book the room");
        let batch = s.queue.take().expect("the old file is queued for a rewrite");
        assert!(batch.iter().any(|w| w.key() == key), "{batch:?}");
    }

    fn state_in(dir: &TempDir) -> Tasks {
        Tasks::new(
            Arc::new(LocalDrive::new(&dir.0)),
            dir.0.clone(),
            View::Smart(Smart::Today),
        )
    }

    /// The Data settings' export: the list shown (else every task) as an iCalendar file in
    /// AzTasks' own folder of the data tree, written through the queue.
    #[test]
    fn an_export_writes_the_list_shown_into_the_data_tree() {
        let dir = TempDir::create();
        let mut s = state_in(&dir);
        let at = now();
        s.lists = vec![
            TaskList::new("work".into(), "Work".into(), 1),
            TaskList::new("home".into(), "Home".into(), 2),
        ];
        for (id, list, title) in [("a", "work", "Report"), ("b", "home", "Ferns"), ("c", "work", "Mail")] {
            s.tasks.push(Task::new(id.into(), list.into(), title.into(), at));
        }
        s.view = View::List("work".into());
        let (key, count) = s.export_tasks(at, &|d| d);
        assert_eq!((key.as_str(), count), ("aztasks/exports/Work.ics", 2));
        let batch = s.queue.take().expect("the export is queued");
        let text = match batch.iter().find(|w| w.key() == key) {
            Some(store::Write::Put { bytes, .. }) => String::from_utf8_lossy(bytes).into_owned(),
            other => panic!("no put of {key}: {other:?}"),
        };
        assert!(text.contains("SUMMARY:Report") && text.contains("SUMMARY:Mail"), "{text}");
        assert!(!text.contains("SUMMARY:Ferns"), "only the list shown: {text}");
        s.queue.finish(Vec::new());
        // Outside a list: every task, the file named after the app.
        s.view = View::Smart(Smart::Today);
        let (key, count) = s.export_tasks(at, &|d| d);
        assert_eq!((key.as_str(), count), ("aztasks/exports/Tasks.ics", 3));
    }

    /// A board's drop moves a task between To do, Doing and Done: the file keeps it.
    #[test]
    fn a_board_drop_starts_completes_and_reopens_a_task() {
        let dir = TempDir::create();
        let mut s = state_in(&dir);
        let at = now();
        s.lists = vec![TaskList::new("work".into(), "Work".into(), 1)];
        s.tasks.push(Task::new("a".into(), "work".into(), "Report".into(), at));
        let column = |s: &Tasks| views::Column::of(&s.tasks[0]);
        s.move_to_column(0, views::Column::Doing, at);
        assert_eq!(column(&s), views::Column::Doing);
        assert_eq!(s.tasks[0].started, Some(at));
        assert!(s.queue.take().is_some(), "the start is saved");
        s.queue.finish(Vec::new());
        s.move_to_column(0, views::Column::Done, at);
        assert_eq!(column(&s), views::Column::Done);
        s.move_to_column(0, views::Column::ToDo, at);
        assert_eq!(column(&s), views::Column::ToDo, "opened again, not started");
        assert_eq!(s.tasks[0].started, None);
        s.move_to_column(0, views::Column::Doing, at);
        s.move_to_column(0, views::Column::Done, at);
        s.move_to_column(0, views::Column::Doing, at);
        assert_eq!(column(&s), views::Column::Doing, "opened again, started");
    }

    /// Tasks dropped on a row of the sidebar become what the row stands for (`nav::drop_effect`).
    #[test]
    fn tasks_dropped_on_the_sidebar_move_date_flag_complete_and_tag() {
        let _words = crate::l10n::in_english();
        use nav::DropEffect as E;
        let dir = TempDir::create();
        let mut s = state_in(&dir);
        let at = now();
        s.lists = vec![
            TaskList::new("work".into(), "Work".into(), 1),
            TaskList::new("home".into(), "Home".into(), 2),
        ];
        for (id, title) in [("a", "Report"), ("b", "Mail"), ("c", "Rent")] {
            s.tasks.push(Task::new(id.into(), "work".into(), title.into(), at));
        }
        // an open task of its own carries the only tag the sidebar lists
        s.tasks[2].add_tag("home");
        s.view = View::List("work".into());
        // a drag of one task that is not selected carries that task alone
        s.drag = Some("a".into());
        assert!(s.apply_drop(E::MoveTo(1), at).is_empty(), "no attachments to move");
        assert_eq!(s.tasks[0].list, "home");
        assert_eq!(s.tasks[1].list, "work");
        assert_eq!(s.drag, None, "the drag is over");
        s.drag = Some("a".into());
        s.apply_drop(E::DueToday, at);
        assert_eq!(s.tasks[0].due, Some(at.date()));
        s.drag = Some("a".into());
        s.apply_drop(E::DueTomorrow, at);
        assert_eq!(s.tasks[0].due, Some(at.date() + chrono::Duration::days(1)));
        s.drag = Some("a".into());
        s.apply_drop(E::Flag, at);
        assert!(s.tasks[0].flagged);
        s.drag = Some("b".into());
        s.apply_drop(E::Complete, at);
        assert!(s.tasks[1].is_done());
        s.drag = Some("b".into());
        s.apply_drop(E::Complete, at);
        assert!(s.tasks[1].is_done(), "a completed task dropped on Completed stays completed");
        // the first tag listed is the one place 0 stands for
        let first = views::tags(&s.tasks).first().map(|t| t.0.clone()).expect("a tag");
        s.drag = Some("a".into());
        s.apply_drop(E::Tag(0), at);
        assert!(s.tasks[0].tags.contains(&first), "{:?}", s.tasks[0].tags);
        // nothing: nothing changes, a place that is not there too, and the drag is over either way
        let before = s.tasks[0].clone();
        s.drag = Some("a".into());
        s.apply_drop(E::Nothing, at);
        s.drag = Some("a".into());
        s.apply_drop(E::MoveTo(99), at);
        assert_eq!(s.tasks[0], before);
        assert_eq!(s.drag, None);
        // no drag: no effect
        s.apply_drop(E::Flag, at);
        assert_eq!(s.tasks[0], before);
    }

    /// A phone's Start row: the selected open tasks go To do -> Doing and, when all are started, back; a completed one stays.
    #[test]
    fn start_moves_the_selected_open_tasks_to_doing_and_back_and_leaves_a_completed_one() {
        let _words = crate::l10n::in_english();
        let dir = TempDir::create();
        let mut s = state_in(&dir);
        let at = now();
        s.lists = vec![TaskList::new("work".into(), "Work".into(), 1)];
        for (id, title) in [("a", "Report"), ("b", "Mail"), ("c", "Rent")] {
            s.tasks.push(Task::new(id.into(), "work".into(), title.into(), at));
        }
        s.view = View::List("work".into());
        s.toggle_done(2, at);
        let columns = |s: &Tasks| -> Vec<views::Column> { s.tasks.iter().map(views::Column::of).collect() };
        s.select("a", false, false);
        s.toggle_started_selected(at);
        assert_eq!(columns(&s), [views::Column::Doing, views::Column::ToDo, views::Column::Done]);
        s.toggle_started_selected(at);
        assert_eq!(columns(&s)[0], views::Column::ToDo, "all selected were started: back to To do");
        // one started and one not: the Start row starts both (it puts back only when every one is started)
        s.tasks[0].set_started(true, at, Utc::now());
        s.select("a", false, false);
        s.select("b", false, true);
        s.toggle_started_selected(at);
        assert_eq!(columns(&s), [views::Column::Doing, views::Column::Doing, views::Column::Done]);
        // the completed task is not touched, selected or not
        s.select("c", false, true);
        s.toggle_started_selected(at);
        assert_eq!(columns(&s)[2], views::Column::Done);
    }

    /// The planned month's drop moves the due day, keeps the time, and reminds again.
    #[test]
    fn a_drop_on_a_day_moves_the_due_day_and_keeps_the_time() {
        let dir = TempDir::create();
        let mut s = state_in(&dir);
        let at = now();
        let mut t = Task::new("a".into(), "work".into(), "Rent".into(), at);
        t.due = NaiveDate::from_ymd_opt(2026, 10, 2);
        t.due_time = chrono::NaiveTime::from_hms_opt(9, 0, 0);
        t.repeat = Some(crate::recur::Repeat::monthly().on_month_day(2));
        t.reminded = Some(at);
        s.tasks.push(t);
        let day = NaiveDate::from_ymd_opt(2026, 10, 5).unwrap();
        s.reschedule(0, day);
        assert_eq!(s.tasks[0].due, Some(day));
        assert_eq!(s.tasks[0].due_time, chrono::NaiveTime::from_hms_opt(9, 0, 0));
        assert_eq!(s.tasks[0].reminded, None, "it reminds again");
        assert_eq!(s.tasks[0].repeat.as_ref().and_then(|r| r.month_day), Some(5), "monthly on the 5th now");
        assert!(s.queue.take().is_some(), "the new day is saved");
    }

    /// The imported to-dos join the default list after its tasks, and each is queued.
    #[test]
    fn imported_to_dos_join_the_default_list_after_its_tasks() {
        let _words = crate::l10n::in_english();
        let dir = TempDir::create();
        let mut s = state_in(&dir);
        let at = now();
        s.lists = vec![TaskList::new("work".into(), "Work".into(), 1)];
        let mut old = Task::new("a".into(), "work".into(), "Report".into(), at);
        old.order = 4;
        s.tasks.push(old);
        let text = "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nSUMMARY:One\r\nEND:VTODO\r\n\
                    BEGIN:VTODO\r\nSUMMARY:Two\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
        let problems = s.import_tasks(text, at, &|d| d);
        assert!(problems.is_empty(), "{problems:?}");
        let added: Vec<(&str, &str, i64)> = s
            .tasks
            .iter()
            .filter(|t| t.id != "a")
            .map(|t| (t.title.as_str(), t.list.as_str(), t.order))
            .collect();
        let step = model::ORDER_STEP;
        assert_eq!(added, [("One", "work", 4 + step), ("Two", "work", 4 + 2 * step)]);
        let batch = s.queue.take().expect("the new tasks are queued");
        assert_eq!(batch.len(), 2);
        // No list yet: nothing to import into.
        let mut empty = state_in(&dir);
        let problems = empty.import_tasks(text, at, &|d| d);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(empty.tasks.is_empty());
    }
}
