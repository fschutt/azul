//! What the window's sidebar shows and what its rows and buttons do, as plain data: the smart
//! lists and the user's lists (with their groups) and the tags, each with its count, the rail's
//! quick-access buttons, the rows of a task's action sheet, File's old items behind the `...` of the
//! location, the place the File tab says, the rows of the task list the Preview follows, and the rule
//! that says when the Preview shows. No azul types here (`ui_sidebar.rs`, `ui_sheet.rs`, `ui_more.rs`,
//! `ui_location.rs`, `ui_list.rs` turn these into widgets), so every rule is a plain test
//! (`nav_test.rs`, which `rustc --test` also checks standalone).
//!
//! The sidebar holds, top to bottom:
//!
//! - SMART LISTS: Today, Upcoming, Scheduled, Flagged, All, Completed, each with its count (Completed
//!   shows none: it only grows);
//! - LISTS: the user's lists in the order the app keeps them, a list group as a row with a triangle
//!   and its lists under it, each list with its open count and its color, and as the last row "New list"
//!   (the section is there even while there is no list);
//! - TAGS: every tag of an open task with its count (left out while there is none).
//!
//! A row carries ONE number, its tag, and the tag says what the row is: a smart list (1 to 6, the
//! place in `views::Smart::ALL`), a list (its place in the app's lists), a group (its place among the
//! groups as listed now), a tag (its place in the tags as listed now) or the row "New list". The app builds the same lists
//! from its state when a row is clicked and finds the target again from the tag ([`target_of`]).

use std::collections::BTreeSet;

/// The most lists the sidebar lists; the rest is dropped.
pub const MAX_LISTS: usize = 1_000;
/// The most list groups the sidebar lists.
pub const MAX_GROUPS: usize = 200;
/// The most tags the sidebar lists.
pub const MAX_TAGS: usize = 500;
/// The most task rows the main view builds; the rest is left out and the list says how many.
pub const MAX_ROWS: usize = 1_000;
/// How many smart lists there are (`views::Smart::ALL`).
pub const SMART_COUNT: usize = 6;
/// The place of "All" among the smart lists: what the crumb "Tasks" of the location shows.
pub const SMART_ALL: usize = 4;
/// The places of the other smart lists among `views::Smart::ALL` (what a drop on their rows does is decided by place: `drop_effect`).
pub const SMART_TODAY: usize = 0;
pub const SMART_UPCOMING: usize = 1;
pub const SMART_SCHEDULED: usize = 2;
pub const SMART_FLAGGED: usize = 3;
pub const SMART_COMPLETED: usize = 5;

/// Where the tags of each kind of row start; far apart, so a count never reaches the next range.
const SMART_BASE: usize = 1;
const LIST_BASE: usize = 1_000;
const GROUP_BASE: usize = 10_000;
const TAG_BASE: usize = 20_000;
/// The tag of the row "New list".
const NEW_LIST_TAG: usize = 30_000;

/// What a row of the sidebar stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTarget {
    /// The smart list at this place of `views::Smart::ALL`.
    Smart(usize),
    /// The list at this place of the app's lists.
    List(usize),
    /// The group at this place of the groups as listed now.
    Group(usize),
    /// The tag at this place of the tags as listed now.
    Tag(usize),
    /// The row "New list" at the foot of the lists section.
    NewList,
}

/// The tag of the row for `target` (a place past the limit is held to the last of its range).
#[must_use]
pub fn tag_of(target: NavTarget) -> usize {
    match target {
        NavTarget::Smart(i) => SMART_BASE + i.min(SMART_COUNT - 1),
        NavTarget::List(i) => LIST_BASE + i.min(MAX_LISTS - 1),
        NavTarget::Group(i) => GROUP_BASE + i.min(MAX_GROUPS - 1),
        NavTarget::Tag(i) => TAG_BASE + i.min(MAX_TAGS - 1),
        NavTarget::NewList => NEW_LIST_TAG,
    }
}

/// What `tag` stands for; `None` for 0 and for a number no row has.
#[must_use]
pub fn target_of(tag: usize) -> Option<NavTarget> {
    match tag {
        t if (SMART_BASE..SMART_BASE + SMART_COUNT).contains(&t) => Some(NavTarget::Smart(t - SMART_BASE)),
        t if (LIST_BASE..LIST_BASE + MAX_LISTS).contains(&t) => Some(NavTarget::List(t - LIST_BASE)),
        t if (GROUP_BASE..GROUP_BASE + MAX_GROUPS).contains(&t) => Some(NavTarget::Group(t - GROUP_BASE)),
        t if (TAG_BASE..TAG_BASE + MAX_TAGS).contains(&t) => Some(NavTarget::Tag(t - TAG_BASE)),
        NEW_LIST_TAG => Some(NavTarget::NewList),
        _ => None,
    }
}

/// What tasks dropped on a row of the sidebar become (the rules of the old navigation pane): on a list they move there (the place of the
/// list among the app's lists), on Today they are due today, on Upcoming and Scheduled tomorrow, on Flagged they are flagged, on Completed
/// they are completed, on a tag (its place among the tags listed) they are tagged; a group, All and anything else take nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropEffect {
    MoveTo(usize),
    DueToday,
    DueTomorrow,
    Flag,
    Complete,
    Tag(usize),
    Nothing,
}

/// The effect of a drop on the row `target` stands for (`None`: a row that is no row of the plan).
#[must_use]
pub fn drop_effect(target: Option<NavTarget>) -> DropEffect {
    match target {
        Some(NavTarget::List(i)) => DropEffect::MoveTo(i),
        Some(NavTarget::Tag(i)) => DropEffect::Tag(i),
        Some(NavTarget::Smart(SMART_TODAY)) => DropEffect::DueToday,
        Some(NavTarget::Smart(SMART_UPCOMING | SMART_SCHEDULED)) => DropEffect::DueTomorrow,
        Some(NavTarget::Smart(SMART_FLAGGED)) => DropEffect::Flag,
        Some(NavTarget::Smart(SMART_COMPLETED)) => DropEffect::Complete,
        _ => DropEffect::Nothing,
    }
}

/// Whether the row with this tag takes a drop (the sidebar lights it while a drag is over it and reports the drop).
#[must_use]
pub fn accepts_drops(tag: usize) -> bool {
    drop_effect(target_of(tag)) != DropEffect::Nothing
}

/// A count as a row's badge: nothing for none (a row without tasks carries no "0").
#[must_use]
pub fn badge(count: usize) -> String {
    if count == 0 {
        String::new()
    } else {
        count.to_string()
    }
}

/// The color of `#rrggbb` as its three bytes; `None` for text that is no such color.
#[must_use]
pub fn hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let digits = hex.trim().strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some((byte(0)?, byte(2)?, byte(4)?))
}

/// What the list in the main view shows, as far as the sidebar lights a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// The smart list at this place of `views::Smart::ALL`.
    Smart(usize),
    /// The list at this place of the app's lists.
    List(usize),
    /// The tag at this place of the tags as listed now.
    Tag(usize),
    /// A search: no row of the sidebar is lit.
    Search,
}

/// The words of the sidebar's three sections, said in the window's language by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    pub smart_lists: String,
    pub lists: String,
    pub tags: String,
    /// The row at the foot of the lists section.
    pub new_list: String,
}

/// One smart list as the app counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmartInput {
    pub label: String,
    /// A Material icon's name.
    pub icon: &'static str,
    /// The count after the label; 0 for none shown.
    pub count: usize,
}

/// One list as the sidebar lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListInput {
    /// Its place in the app's lists (the tag of its row).
    pub index: usize,
    pub name: String,
    /// The open tasks in it.
    pub open: usize,
    /// Its color, `#rrggbb`.
    pub color: String,
}

/// An entry of the lists section: a list of its own, or a group with the lists in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListEntry {
    List(ListInput),
    Group {
        name: String,
        /// The open tasks of all its lists.
        open: usize,
        members: Vec<ListInput>,
    },
}

/// What the plan reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavInput<'a> {
    pub words: &'a Words,
    /// The smart lists in the order of `views::Smart::ALL`.
    pub smart: &'a [SmartInput],
    pub lists: &'a [ListEntry],
    /// Every tag with its count.
    pub tags: &'a [(String, usize)],
    pub shown: Shown,
    /// The groups shown folded (by name).
    pub folded: &'a BTreeSet<String>,
    /// Whether the three sections are open: smart lists, lists, tags.
    pub groups_open: [bool; 3],
}

/// The kind of a section of the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionKind {
    Smart,
    Lists,
    Tags,
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavRow {
    pub tag: usize,
    pub depth: usize,
    pub label: String,
    pub icon: &'static str,
    /// The count after the label; empty for none.
    pub badge: String,
    /// `Some(open)` for a group row.
    pub disclosure: Option<bool>,
    pub selected: bool,
    /// A button of the rail: the smart lists, the lists and the groups; never a list inside a
    /// group, never a tag.
    pub in_rail: bool,
    /// The color of a list's icon.
    pub tint: Option<(u8, u8, u8)>,
}

/// One section of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavSection {
    pub kind: SectionKind,
    pub title: String,
    /// The title row opens and closes the section.
    pub open: bool,
    pub rows: Vec<NavRow>,
}

fn list_row(list: &ListInput, depth: usize, shown: Shown) -> NavRow {
    NavRow {
        tag: tag_of(NavTarget::List(list.index)),
        depth,
        label: list.name.clone(),
        icon: "checklist",
        badge: badge(list.open),
        disclosure: None,
        selected: shown == Shown::List(list.index),
        // a list in a group is reached through its group's button
        in_rail: depth == 0,
        tint: hex_rgb(&list.color),
    }
}

/// The sidebar's sections now: the smart lists, the lists with their groups, the tags.
#[must_use]
pub fn plan(input: &NavInput<'_>) -> Vec<NavSection> {
    let smart = NavSection {
        kind: SectionKind::Smart,
        title: input.words.smart_lists.clone(),
        open: input.groups_open[0],
        rows: input
            .smart
            .iter()
            .enumerate()
            .take(SMART_COUNT)
            .map(|(i, row)| NavRow {
                tag: tag_of(NavTarget::Smart(i)),
                depth: 0,
                label: row.label.clone(),
                icon: row.icon,
                badge: badge(row.count),
                disclosure: None,
                selected: input.shown == Shown::Smart(i),
                in_rail: true,
                tint: None,
            })
            .collect(),
    };

    let mut rows: Vec<NavRow> = Vec::new();
    let mut group = 0;
    let mut lists_seen = 0;
    for entry in input.lists {
        match entry {
            ListEntry::List(list) => {
                if lists_seen < MAX_LISTS {
                    rows.push(list_row(list, 0, input.shown));
                }
                lists_seen += 1;
            }
            ListEntry::Group { name, open, members } => {
                if group >= MAX_GROUPS {
                    continue;
                }
                let folded = input.folded.contains(name);
                rows.push(NavRow {
                    tag: tag_of(NavTarget::Group(group)),
                    depth: 0,
                    label: name.clone(),
                    icon: "folder",
                    badge: badge(*open),
                    disclosure: Some(!folded),
                    selected: false,
                    in_rail: true,
                    tint: None,
                });
                group += 1;
                if !folded {
                    for list in members {
                        if lists_seen < MAX_LISTS {
                            rows.push(list_row(list, 1, input.shown));
                        }
                        lists_seen += 1;
                    }
                }
            }
        }
    }

    // the last row of the lists section makes a list; the section is there while there is no list, too
    rows.push(NavRow {
        tag: tag_of(NavTarget::NewList),
        depth: 0,
        label: input.words.new_list.clone(),
        icon: "playlist_add",
        badge: String::new(),
        disclosure: None,
        selected: false,
        in_rail: false,
        tint: None,
    });
    let mut sections = vec![
        smart,
        NavSection {
            kind: SectionKind::Lists,
            title: input.words.lists.clone(),
            open: input.groups_open[1],
            rows,
        },
    ];
    if !input.tags.is_empty() {
        sections.push(NavSection {
            kind: SectionKind::Tags,
            title: input.words.tags.clone(),
            open: input.groups_open[2],
            rows: input
                .tags
                .iter()
                .enumerate()
                .take(MAX_TAGS)
                .map(|(i, (tag, count))| NavRow {
                    tag: tag_of(NavTarget::Tag(i)),
                    depth: 0,
                    label: format!("#{tag}"),
                    icon: "sell",
                    badge: badge(*count),
                    disclosure: None,
                    selected: input.shown == Shown::Tag(i),
                    in_rail: false,
                    tint: None,
                })
                .collect(),
        });
    }
    sections
}

/// Which of the three collapsible groups a section is (0 smart lists, 1 lists, 2 tags): what the
/// sidebar's `SectionToggled` index means for `sections` as [`plan`] lists them.
#[must_use]
pub fn group_of(sections: &[NavSection], index: usize) -> Option<usize> {
    match sections.get(index)?.kind {
        SectionKind::Smart => Some(0),
        SectionKind::Lists => Some(1),
        SectionKind::Tags => Some(2),
    }
}

/// How many of `count` lists the sidebar leaves out.
#[must_use]
pub fn lists_dropped(count: usize) -> usize {
    count.saturating_sub(MAX_LISTS)
}

// ---- the rail's quick-access buttons ----

/// What a quick-access button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick {
    /// The bar of the Home band takes the keyboard.
    Search,
    /// Flag or unflag the selected task.
    Flag,
    /// Complete the selected task, or open it again.
    Complete,
    /// A new task: the quick-add line takes the keys.
    NewTask,
}

/// The buttons in the order the rail draws them: the most used LAST, nearest to the thumb.
pub static QUICK: [Quick; 4] = [Quick::Search, Quick::Flag, Quick::Complete, Quick::NewTask];

/// How a quick-access button stands (the widget's `SidebarQuickState`, without the widget).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickState {
    Plain,
    Off,
    On,
    Disabled,
}

/// One quick-access button: what it does, its icon, its words (a key of the resources) and how it
/// stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickPlan {
    pub quick: Quick,
    pub icon: &'static str,
    pub label: &'static str,
    pub state: QuickState,
}

/// The tag of a quick-access button: its place in [`QUICK`] plus one.
#[must_use]
pub fn quick_tag(quick: Quick) -> usize {
    1 + QUICK.iter().position(|q| *q == quick).unwrap_or(0)
}

/// The quick-access button a tag names.
#[must_use]
pub fn quick_of(tag: usize) -> Option<Quick> {
    tag.checked_sub(1).and_then(|i| QUICK.get(i)).copied()
}

/// What the quick-access buttons stand on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickInput {
    /// Exactly one task is selected.
    pub selected: bool,
    /// The selected task is flagged.
    pub flagged: bool,
    /// The selected task is completed.
    pub done: bool,
}

/// The rail's quick-access buttons now.
#[must_use]
pub fn quick_plan(input: QuickInput) -> Vec<QuickPlan> {
    QUICK
        .iter()
        .map(|&quick| match quick {
            Quick::Search => QuickPlan {
                quick,
                icon: "search",
                label: "aztasks-search",
                state: QuickState::Plain,
            },
            Quick::Flag => QuickPlan {
                quick,
                icon: "flag",
                label: "aztasks-cmd-flag",
                state: match (input.selected, input.flagged) {
                    (false, _) => QuickState::Disabled,
                    (true, true) => QuickState::On,
                    (true, false) => QuickState::Off,
                },
            },
            Quick::Complete => QuickPlan {
                quick,
                icon: "task_alt",
                label: "aztasks-cmd-complete",
                state: match (input.selected, input.done) {
                    (false, _) => QuickState::Disabled,
                    (true, true) => QuickState::On,
                    (true, false) => QuickState::Off,
                },
            },
            Quick::NewTask => QuickPlan {
                quick,
                icon: "add_task",
                label: "aztasks-cmd-new-task",
                state: QuickState::Plain,
            },
        })
        .collect()
}

// ---- the task's action sheet (a phone's long press on a row) ----

/// What a row of the task's sheet does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetAction {
    Complete,
    /// To do -> Doing, and back: shown where the board is (the only place Doing is seen).
    Start,
    Flag,
    Today,
    Tomorrow,
    /// Opens the sheet of the lists: the task moves to the list that is chosen there.
    MoveTo,
    Delete,
}

/// One row of the sheet: what it does, its icon and words (a key of the resources), and whether it is
/// the destructive one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SheetRow {
    pub action: SheetAction,
    pub icon: &'static str,
    pub label: &'static str,
    pub danger: bool,
}

/// The rows, in the order the sheet draws them (the destructive one last). The Complete and the Flag
/// row say what a tap does now ([`complete_row`], [`flag_row`]).
pub static SHEET: [SheetRow; 7] = [
    SheetRow { action: SheetAction::Complete, icon: "task_alt", label: "aztasks-cmd-complete", danger: false },
    SheetRow { action: SheetAction::Start, icon: "play_arrow", label: "aztasks-cmd-start", danger: false },
    SheetRow { action: SheetAction::Flag, icon: "flag", label: "aztasks-cmd-flag", danger: false },
    SheetRow { action: SheetAction::Today, icon: "today", label: "aztasks-due-today", danger: false },
    SheetRow { action: SheetAction::Tomorrow, icon: "event", label: "aztasks-due-tomorrow", danger: false },
    SheetRow { action: SheetAction::MoveTo, icon: "drive_file_move", label: "aztasks-move-to", danger: false },
    SheetRow { action: SheetAction::Delete, icon: "delete", label: "aztasks-cmd-delete", danger: true },
];

/// The tag of a sheet row: its place in [`SHEET`] plus one.
#[must_use]
pub fn sheet_tag(index: usize) -> usize {
    index + 1
}

/// The sheet row a tag names.
#[must_use]
pub fn sheet_row_of(tag: usize) -> Option<&'static SheetRow> {
    tag.checked_sub(1).and_then(|i| SHEET.get(i))
}

/// The icon and the words of the Complete row: it completes the task, or opens it again.
#[must_use]
pub fn complete_row(done: bool) -> (&'static str, &'static str) {
    if done {
        ("undo", "aztasks-open-again")
    } else {
        ("task_alt", "aztasks-cmd-complete")
    }
}

/// The icon and the words of the Start row: it starts the task (Doing), or puts it back to To do.
#[must_use]
pub fn start_row(started: bool) -> (&'static str, &'static str) {
    if started {
        ("arrow_back", "aztasks-back-to-todo")
    } else {
        ("play_arrow", "aztasks-cmd-start")
    }
}

/// Whether a task's sheet has the row of `action` now: the Start row only where the board is the layout
/// (Doing is a column there and nowhere else) and for a task that is not completed (it has the Complete row,
/// which opens it again); every other row always.
#[must_use]
pub fn sheet_has(action: SheetAction, board: bool, done: bool) -> bool {
    match action {
        SheetAction::Start => board && !done,
        _ => true,
    }
}

/// The icon and the words of the Flag row: it flags the task, or takes the flag off.
#[must_use]
pub fn flag_row(flagged: bool) -> (&'static str, &'static str) {
    if flagged {
        ("flag", "aztasks-unflag")
    } else {
        ("outlined_flag", "aztasks-cmd-flag")
    }
}

// ---- File's old items, behind the `...` of the location ----

/// What a row of File's `...` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreAction {
    NewList,
    Import,
    /// The export of another service (`import_other.rs`).
    ImportOther,
    /// The shown list as an iCalendar file in the app's folder (and, where the platform has a share
    /// sheet, handed to it).
    Export,
    Settings,
    Shortcuts,
    About,
    Close,
}

/// One row of File's `...`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoreRow {
    Item {
        /// A key of the resources.
        label: &'static str,
        /// A Material icon's name (the sheet draws it).
        icon: &'static str,
        action: MoreAction,
    },
    /// A line between two groups of rows (a menu only).
    Separator,
}

/// The rows, in the order File's old items had: the lists and the files, the settings, About, Close.
pub static MORE: [MoreRow; 11] = [
    MoreRow::Item { label: "aztasks-cmd-new-list", icon: "playlist_add", action: MoreAction::NewList },
    MoreRow::Separator,
    MoreRow::Item { label: "aztasks-import-tasks", icon: "file_upload", action: MoreAction::Import },
    MoreRow::Item { label: azul_importer::ui::COMMAND, icon: azul_importer::ui::COMMAND_ICON, action: MoreAction::ImportOther },
    MoreRow::Item { label: "aztasks-export-tasks", icon: "file_download", action: MoreAction::Export },
    MoreRow::Separator,
    MoreRow::Item { label: "aztasks-cmd-settings", icon: "tune", action: MoreAction::Settings },
    MoreRow::Item { label: "aztasks-cmd-shortcuts", icon: "keyboard", action: MoreAction::Shortcuts },
    MoreRow::Item { label: "aztasks-cmd-about", icon: "info", action: MoreAction::About },
    MoreRow::Separator,
    MoreRow::Item { label: "aztasks-close", icon: "close", action: MoreAction::Close },
];

/// The rows of the phone's sheet: the same list without the lines, the page of the keys (a phone has no keyboard to name them
/// for) and Close (the system closes an app there).
#[must_use]
pub fn more_sheet_rows() -> Vec<(&'static str, &'static str, MoreAction)> {
    MORE.iter()
        .filter_map(|row| match row {
            MoreRow::Item { action: MoreAction::Shortcuts | MoreAction::Close, .. } | MoreRow::Separator => None,
            MoreRow::Item { label, icon, action } => Some((*label, *icon, *action)),
        })
        .collect()
}

/// The tag of a row of the `...` sheet: its place among the sheet's rows plus one.
#[must_use]
pub fn more_tag(index: usize) -> usize {
    index + 1
}

/// The action a tag of the `...` sheet names.
#[must_use]
pub fn more_of(tag: usize) -> Option<MoreAction> {
    tag.checked_sub(1).and_then(|i| more_sheet_rows().get(i).map(|row| row.2))
}

/// Whether `action` works on the tasks of the shown list (it has nothing to do with none): the menu
/// greys it, with the reason.
#[must_use]
pub fn needs_tasks(action: MoreAction) -> bool {
    matches!(action, MoreAction::Export)
}

// ---- the place File says ----

/// What the location block of the File tab says: the crumbs over the big name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The crumbs from the outermost, `(words, tag)`; a tag of 0 goes nowhere.
    pub trail: Vec<(String, usize)>,
    /// The name, big and bold: the shown smart list, list, tag or search.
    pub name: String,
}

/// The place of the window: "Tasks" (a click shows All), the group of the shown list when it has one,
/// then the name of what the main view shows.
#[must_use]
pub fn place_of(root: &str, group: &str, name: &str) -> Place {
    let mut trail = vec![(root.to_string(), tag_of(NavTarget::Smart(SMART_ALL)))];
    if !group.is_empty() {
        trail.push((group.to_string(), 0));
    }
    Place {
        trail,
        name: name.to_string(),
    }
}

// ---- the rows of the task list the Preview follows ----

/// One section of the task list as the app has it: whether it has a title row, whether it is the
/// completed section (its title row is the fold button and it shows no task while folded), the tasks
/// (indices into the app's tasks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionInfo {
    pub has_title: bool,
    pub completed: bool,
    pub tasks: Vec<usize>,
}

/// One section of the task list as it is built: a title row or none, and the tasks it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListSection {
    pub header: bool,
    pub tasks: Vec<usize>,
}

/// The sections as the main view builds them, and how many tasks it leaves out past `max_rows` (a
/// folded completed section builds none and leaves none out: they are folded, not cut).
#[must_use]
pub fn plan_list(sections: &[SectionInfo], completed_open: bool, max_rows: usize) -> (Vec<ListSection>, usize) {
    let mut built = Vec::with_capacity(sections.len());
    let mut room = max_rows;
    let mut left_out = 0;
    for section in sections {
        let header = section.has_title || section.completed;
        let shown: &[usize] = if section.completed && !completed_open {
            &[]
        } else {
            &section.tasks
        };
        let take = shown.len().min(room);
        room -= take;
        left_out += shown.len() - take;
        built.push(ListSection {
            header,
            tasks: shown[..take].to_vec(),
        });
    }
    (built, left_out)
}

/// The rows of the task list in the order of the DOM: a header (`None`) for each title row, then its
/// tasks (`Some(index into the app's tasks)`). `azul_appkit::follow` reads this to say which task is
/// at the list's top edge; the list's scroll box has exactly these children.
#[must_use]
pub fn rows_of(sections: &[ListSection]) -> Vec<Option<usize>> {
    let mut rows = Vec::with_capacity(sections.iter().map(|s| s.tasks.len() + 1).sum());
    for section in sections {
        if section.header {
            rows.push(None);
        }
        rows.extend(section.tasks.iter().map(|&i| Some(i)));
    }
    rows
}

/// The place of task `key` among the rows of the list.
#[must_use]
pub fn row_of(rows: &[Option<usize>], key: usize) -> Option<usize> {
    rows.iter().position(|row| *row == Some(key))
}

/// The tasks of the rows in order, headers left out: what the arrow keys walk.
#[must_use]
pub fn order_of(rows: &[Option<usize>]) -> Vec<usize> {
    rows.iter().flatten().copied().collect()
}

/// The task an arrow key goes to: `order` is the list's tasks in order, `current` the selected one.
/// With none selected (or one outside the list) the first; the ends hold.
#[must_use]
pub fn step(order: &[usize], current: Option<usize>, down: bool) -> Option<usize> {
    if order.is_empty() {
        return None;
    }
    let position = current.and_then(|i| order.iter().position(|&x| x == i));
    let next = match (position, down) {
        (None, _) => 0,
        (Some(p), true) => (p + 1).min(order.len() - 1),
        (Some(p), false) => p.saturating_sub(1),
    };
    order.get(next).copied()
}

// ---- the layouts of the main view ----

/// How the main view lays out its tasks: the list, a list's board (To do, Doing, Done), or the
/// planned month of the Scheduled tasks. The same tasks, three ways to see them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    List,
    Board,
    Month,
}

/// The layouts in the order the ribbon's View tab lists them.
pub static LAYOUTS: [Layout; 3] = [Layout::List, Layout::Board, Layout::Month];

/// The layout the main view has now: a board shows for a list whose board is switched on, the month
/// for Scheduled with the month switched on, every other view is the list.
#[must_use]
pub fn layout_now(is_list: bool, is_scheduled: bool, board: bool, month: bool) -> Layout {
    if is_list && board {
        Layout::Board
    } else if is_scheduled && month {
        Layout::Month
    } else {
        Layout::List
    }
}

/// Why `layout` cannot be chosen for the view shown now (a key of the resources), or `None`: a board
/// is the board of ONE list, the month plans the Scheduled tasks.
#[must_use]
pub fn layout_why_not(layout: Layout, is_list: bool, is_scheduled: bool) -> Option<&'static str> {
    match layout {
        Layout::Board if !is_list => Some("aztasks-layout-board-needs-list"),
        Layout::Month if !is_scheduled => Some("aztasks-layout-month-needs-scheduled"),
        _ => None,
    }
}

// ---- a phone's planned month and board ----

/// The dots a day of a phone's month draws at most: a dot is a task, a day with more shows these and a "+".
pub const MONTH_DOTS: usize = 3;

/// How many dots a day with `count` planned tasks draws, and whether a "+" follows them.
#[must_use]
pub const fn dots_of(count: usize) -> (usize, bool) {
    if count > MONTH_DOTS {
        (MONTH_DOTS, true)
    } else {
        (count, false)
    }
}

/// The column a swipe of `step` columns (-1 shows the one to the left, +1 the one to the right) leads to from
/// `current` among `len` columns: the first and the last stop the swipe, the columns are no ring.
#[must_use]
pub fn column_step(current: usize, step: i32, len: usize) -> usize {
    let last = len.saturating_sub(1);
    let moved = i64::try_from(current.min(last)).unwrap_or(0) + i64::from(step);
    usize::try_from(moved.max(0)).unwrap_or(0).min(last)
}

// ---- the Preview ----

/// Whether the Preview shows: the View tab's switch is on and, on a phone, something is chosen (a
/// task or a list's settings: a bottom pane over an empty choice would take room for nothing); a
/// desktop's dock stays and says what to do.
#[must_use]
pub fn preview_open(show: bool, phone: bool, selected: usize, editing_list: bool) -> bool {
    show && (!phone || selected > 0 || editing_list)
}

/// What a (?) button of the Preview opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailKind {
    /// Due date and time, repeat, reminder.
    Schedule,
    /// The sub-tasks.
    Steps,
    /// The notes.
    Notes,
    /// Priority, flag, list, tags.
    Organize,
    /// The attached files, and when the task was made.
    Files,
}

/// One (?) button: what it opens, its icon and its name (a key of the resources).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetailRow {
    pub kind: DetailKind,
    pub icon: &'static str,
    pub label: &'static str,
}

/// The (?) buttons of a task in the Preview, in the order the header draws them. The widget holds
/// six at most (`MAX_DETAILS`).
pub static DETAILS: [DetailRow; 5] = [
    DetailRow { kind: DetailKind::Schedule, icon: "event", label: "aztasks-detail-schedule" },
    DetailRow { kind: DetailKind::Steps, icon: "checklist", label: "aztasks-detail-steps" },
    DetailRow { kind: DetailKind::Notes, icon: "notes", label: "aztasks-detail-notes" },
    DetailRow { kind: DetailKind::Organize, icon: "label", label: "aztasks-detail-organize" },
    DetailRow { kind: DetailKind::Files, icon: "attach_file", label: "aztasks-detail-files" },
];

// ---- the sample (a phone has no command line) ----

/// What the sample command does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleStep {
    /// The files are not read yet: the load adds the sample to an empty folder.
    AfterLoad,
    /// The folder is empty: add the sample now.
    Add,
    /// There are tasks already: add nothing (the command can run twice).
    Skip,
}

/// What the sample command (`--sample`, the scenario files' `aztasks_load_sample`) does: it adds the
/// sample lists and tasks to an empty folder, once.
#[must_use]
pub fn sample_step(loaded: bool, tasks: usize) -> SampleStep {
    match (loaded, tasks) {
        (false, _) => SampleStep::AfterLoad,
        (true, 0) => SampleStep::Add,
        (true, _) => SampleStep::Skip,
    }
}

#[cfg(test)]
#[path = "nav_test.rs"]
mod nav_test;
