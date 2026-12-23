//! What the window's sidebar shows and what its rows and buttons do, as plain data: the library
//! rows, the notebook tree with its sections, the pages of the shown section, the tags, the rail's
//! quick-access buttons of AzNotes' own, File's old items and the rows of a page's action sheet. No
//! azul types here (`ui_sidebar.rs`, `ui_sheet.rs`, `ui_more.rs` turn these into widgets), so every
//! rule is a plain test (`nav_test.rs`).
//!
//! AzNotes is a writing app: the main view is ONLY the page, so everything that was the note list
//! lives in the sidebar's tree. The sidebar holds, top to bottom:
//!
//! - the LIBRARY: All notes, Pinned, Trash, each with its count (no title row);
//! - NOTEBOOKS: the folders of the library as a tree (a notebook, its sections, theirs), each with
//!   the number of pages in it and under it, a triangle for a notebook with sections;
//! - the PAGES of the shown section (or of the shown tag, or of the search): the page rows; the
//!   page in the main view is the selected one;
//! - TAGS: every `#tag` of the library with its count.
//!
//! A row carries ONE number, its tag, and the tag says what the row is: a library row, a notebook
//! (its place in the depth-first list of all notebooks), a tag (its place in the library's list of
//! tags) or a page (its place in the pages as listed now). The app rebuilds the same lists from
//! its state when a row is clicked and finds the target again from the tag
//! ([`target_of`]).

use std::collections::BTreeSet;

/// The most notebooks the sidebar lists; the rest is dropped.
pub(crate) const MAX_NOTEBOOKS: usize = 2_000;
/// The most tags the sidebar lists.
pub(crate) const MAX_TAGS: usize = 500;
/// The most pages one section lists; a longer one ends with a row that says how many are left.
pub(crate) const MAX_PAGES: usize = 1_000;

/// Which groups of the sidebar (Notebooks, Pages, Tags) start open. A phone's drawer is one short column:
/// the pages are what it is opened for, so the Notebooks and the Tags start shut and open with a tap.
#[must_use]
pub(crate) fn groups_at_start(phone: bool) -> [bool; 3] {
    [!phone, true, !phone]
}

/// The tags of the library rows.
const ALL_TAG: usize = 1;
const PINNED_TAG: usize = 2;
const TRASH_TAG: usize = 3;
/// Where the tags of the notebooks, the tags and the pages start; far apart, so a count never
/// reaches the next range (`MAX_*` keep each below its span).
const NOTEBOOK_BASE: usize = 1_000;
const TAG_BASE: usize = 100_000;
const PAGE_BASE: usize = 200_000;
/// The tag of the row that stands for the pages past [`MAX_PAGES`]: it goes nowhere.
pub(crate) const MORE_PAGES_TAG: usize = PAGE_BASE + MAX_PAGES;
/// Where the tags of AzNotes' own quick-access buttons start (the flow editor's formatting buttons
/// stay below it: `azul_appkit::flow_rules::TAG_LIMIT`).
pub(crate) const OWN_QUICK_BASE: usize = 1_000;

/// What a row of the sidebar stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavTarget {
    All,
    Pinned,
    Trash,
    /// The notebook at this place of the depth-first list of every notebook.
    Notebook(usize),
    /// The tag at this place of the library's tags.
    Tag(usize),
    /// The page at this place of the pages listed now.
    Page(usize),
}

/// The tag of the row for `target`.
#[must_use]
pub(crate) fn tag_of(target: NavTarget) -> usize {
    match target {
        NavTarget::All => ALL_TAG,
        NavTarget::Pinned => PINNED_TAG,
        NavTarget::Trash => TRASH_TAG,
        NavTarget::Notebook(i) => NOTEBOOK_BASE + i.min(MAX_NOTEBOOKS - 1),
        NavTarget::Tag(i) => TAG_BASE + i.min(MAX_TAGS - 1),
        NavTarget::Page(i) => PAGE_BASE + i.min(MAX_PAGES - 1),
    }
}

/// What `tag` stands for; `None` for 0, for the row that stands for more pages and for a number
/// no row has.
#[must_use]
pub(crate) fn target_of(tag: usize) -> Option<NavTarget> {
    match tag {
        ALL_TAG => Some(NavTarget::All),
        PINNED_TAG => Some(NavTarget::Pinned),
        TRASH_TAG => Some(NavTarget::Trash),
        t if (NOTEBOOK_BASE..NOTEBOOK_BASE + MAX_NOTEBOOKS).contains(&t) => Some(NavTarget::Notebook(t - NOTEBOOK_BASE)),
        t if (TAG_BASE..TAG_BASE + MAX_TAGS).contains(&t) => Some(NavTarget::Tag(t - TAG_BASE)),
        t if (PAGE_BASE..PAGE_BASE + MAX_PAGES).contains(&t) => Some(NavTarget::Page(t - PAGE_BASE)),
        _ => None,
    }
}

/// Which row the sidebar shows the pages of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shown {
    All,
    Pinned,
    Trash,
    Notebook(usize),
    Tag(usize),
}

/// A notebook as the sidebar lists it, depth first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotebookRow {
    /// The path (`Work/Design`): what the app keeps open or closed it by.
    pub path: String,
    /// The last segment, the name shown.
    pub name: String,
    /// The pages in it and in the sections under it.
    pub count: usize,
    pub depth: usize,
    pub has_children: bool,
}

/// A page of the shown section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PageRow {
    pub title: String,
    pub pinned: bool,
}

/// The words of the sidebar, said in the window's language by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub all: String,
    pub pinned: String,
    pub trash: String,
    pub notebooks: String,
    pub tags: String,
    /// The title of the pages section: "Pages in Design", "Results for ...", ...
    pub pages: String,
    /// The row that says no page is here.
    pub no_pages: String,
    /// The row that says how many pages are not listed ("12 more pages").
    pub more_pages: String,
}

/// What the plan reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NavInput<'a> {
    pub words: &'a Words,
    /// The pages outside the Trash, the pinned ones, the ones in the Trash.
    pub counts: (usize, usize, usize),
    /// Every notebook, depth first, closed ones' children included.
    pub notebooks: &'a [NotebookRow],
    /// Every tag with its count.
    pub tags: &'a [(String, usize)],
    pub shown: Shown,
    /// The pages of the shown section, as the app lists them.
    pub pages: &'a [PageRow],
    /// The page in the main view: its place among `pages`.
    pub open_page: Option<usize>,
    /// The notebooks shown open (by path).
    pub expanded: &'a BTreeSet<String>,
    /// Whether the collapsible sections are open: notebooks, pages, tags.
    pub groups_open: [bool; 3],
    /// A phone's window: its rail has no tooltips, so the notebooks (one and the same book each) are in the drawer only.
    pub phone: bool,
}

/// The kind of a section of the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SectionKind {
    Library,
    Notebooks,
    Pages,
    Tags,
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NavRow {
    pub tag: usize,
    pub depth: usize,
    pub label: String,
    pub icon: &'static str,
    /// The count after the label; empty for none.
    pub badge: String,
    /// `Some(open)` for a notebook with sections under it.
    pub disclosure: Option<bool>,
    pub selected: bool,
    /// A button of the rail: the library and the top-level notebooks; never a page.
    pub in_rail: bool,
}

/// One section of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NavSection {
    pub kind: SectionKind,
    /// The title row; empty for none (the library).
    pub title: String,
    /// `Some(open)` for a section whose title row opens and closes it.
    pub open: Option<bool>,
    pub rows: Vec<NavRow>,
}

/// A count as a row's badge: nothing for none (a row without pages carries no "0").
#[must_use]
pub(crate) fn badge(count: usize) -> String {
    if count == 0 {
        String::new()
    } else {
        count.to_string()
    }
}

/// The icon of a notebook row: a book at the top, a folder (a section) below it.
#[must_use]
pub(crate) fn notebook_icon(depth: usize) -> &'static str {
    if depth == 0 {
        "menu_book"
    } else {
        "folder"
    }
}

/// The notebooks that show: a notebook under a closed one does not. `expanded` names the open ones
/// by path; a row keeps its place in `notebooks` (its tag), so a notebook keeps its tag while a
/// parent opens and closes.
#[must_use]
pub(crate) fn visible_notebooks(notebooks: &[NotebookRow], expanded: &BTreeSet<String>) -> Vec<usize> {
    let mut out = Vec::new();
    // the depth under which everything is hidden (a closed notebook at this depth)
    let mut hidden_under: Option<usize> = None;
    for (i, row) in notebooks.iter().enumerate().take(MAX_NOTEBOOKS) {
        if let Some(depth) = hidden_under {
            if row.depth > depth {
                continue;
            }
            hidden_under = None;
        }
        out.push(i);
        if row.has_children && !expanded.contains(&row.path) {
            hidden_under = Some(row.depth);
        }
    }
    out
}

/// The sidebar's sections now: the library, the notebooks, the pages of the shown section and the
/// tags.
#[must_use]
pub(crate) fn plan(input: &NavInput<'_>) -> Vec<NavSection> {
    let words = input.words;
    let (all, pinned, trash) = input.counts;
    let library_row = |target: NavTarget, label: &str, icon: &'static str, count: usize, selected: bool| NavRow {
        tag: tag_of(target),
        depth: 0,
        label: label.to_string(),
        icon,
        badge: badge(count),
        disclosure: None,
        selected,
        in_rail: true,
    };
    let library = NavSection {
        kind: SectionKind::Library,
        title: String::new(),
        open: None,
        rows: vec![
            library_row(NavTarget::All, &words.all, "notes", all, input.shown == Shown::All),
            library_row(NavTarget::Pinned, &words.pinned, "push_pin", pinned, input.shown == Shown::Pinned),
            library_row(NavTarget::Trash, &words.trash, "delete", trash, input.shown == Shown::Trash),
        ],
    };

    let notebooks = NavSection {
        kind: SectionKind::Notebooks,
        title: words.notebooks.clone(),
        open: Some(input.groups_open[0]),
        rows: visible_notebooks(input.notebooks, input.expanded)
            .into_iter()
            .map(|i| {
                let nb = &input.notebooks[i];
                NavRow {
                    tag: tag_of(NavTarget::Notebook(i)),
                    depth: nb.depth,
                    label: nb.name.clone(),
                    icon: notebook_icon(nb.depth),
                    badge: badge(nb.count),
                    disclosure: nb.has_children.then(|| input.expanded.contains(&nb.path)),
                    selected: input.shown == Shown::Notebook(i),
                    in_rail: nb.depth == 0 && !input.phone,
                }
            })
            .collect(),
    };

    let mut page_rows: Vec<NavRow> = input
        .pages
        .iter()
        .enumerate()
        .take(MAX_PAGES)
        .map(|(i, page)| NavRow {
            tag: tag_of(NavTarget::Page(i)),
            depth: 0,
            label: page.title.clone(),
            icon: if page.pinned { "push_pin" } else { "description" },
            badge: String::new(),
            disclosure: None,
            selected: input.open_page == Some(i),
            in_rail: false,
        })
        .collect();
    if input.pages.is_empty() {
        page_rows.push(NavRow {
            tag: 0,
            depth: 0,
            label: words.no_pages.clone(),
            icon: "",
            badge: String::new(),
            disclosure: None,
            selected: false,
            in_rail: false,
        });
    } else if input.pages.len() > MAX_PAGES {
        page_rows.push(NavRow {
            tag: MORE_PAGES_TAG,
            depth: 0,
            label: words.more_pages.clone(),
            icon: "more_horiz",
            badge: String::new(),
            disclosure: None,
            selected: false,
            in_rail: false,
        });
    }
    let pages = NavSection {
        kind: SectionKind::Pages,
        title: words.pages.clone(),
        open: Some(input.groups_open[1]),
        rows: page_rows,
    };

    let mut sections = vec![library, notebooks, pages];
    if !input.tags.is_empty() {
        sections.push(NavSection {
            kind: SectionKind::Tags,
            title: words.tags.clone(),
            open: Some(input.groups_open[2]),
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
                })
                .collect(),
        });
    }
    sections
}

/// Which of the three collapsible groups a section is (0 notebooks, 1 pages, 2 tags): what the
/// sidebar's `SectionToggled` index means for `sections` as [`plan`] lists them.
#[must_use]
pub(crate) fn group_of(sections: &[NavSection], index: usize) -> Option<usize> {
    match sections.get(index)?.kind {
        SectionKind::Library => None,
        SectionKind::Notebooks => Some(0),
        SectionKind::Pages => Some(1),
        SectionKind::Tags => Some(2),
    }
}

/// The notebooks of a path from the outermost: `Work/Design` is `Work`, then `Work/Design`
/// (`(name, path)` each); the trail of the location block. Empty segments are none.
#[must_use]
pub(crate) fn path_crumbs(path: &str) -> Vec<(String, String)> {
    let mut so_far = String::new();
    path.split('/')
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            if !so_far.is_empty() {
                so_far.push('/');
            }
            so_far.push_str(segment);
            (segment.to_string(), so_far.clone())
        })
        .collect()
}

// ---- the rail's quick-access buttons of AzNotes' own ----

/// A quick-access button that is not formatting (the formatting buttons are the flow editor's:
/// `azul_appkit::flow::quick_access`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnQuick {
    /// The bar of the Home band takes the keyboard.
    Search,
    /// A new page in the shown section: the most used, so the LAST, nearest the thumb.
    NewPage,
}

/// The buttons in the order the rail draws them after the formatting buttons.
pub(crate) static OWN_QUICK: [OwnQuick; 2] = [OwnQuick::Search, OwnQuick::NewPage];

/// The tag of an own quick-access button (from [`OWN_QUICK_BASE`] up).
#[must_use]
pub(crate) fn own_quick_tag(quick: OwnQuick) -> usize {
    OWN_QUICK_BASE + OWN_QUICK.iter().position(|q| *q == quick).unwrap_or(0)
}

/// The own quick-access button a tag names; `None` for the formatting buttons' tags.
#[must_use]
pub(crate) fn own_quick_of(tag: usize) -> Option<OwnQuick> {
    tag.checked_sub(OWN_QUICK_BASE).and_then(|i| OWN_QUICK.get(i)).copied()
}

// ---- the page's action sheet (a phone's long press on a page row) ----

/// What a row of the page's sheet does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SheetAction {
    TogglePin,
    /// Opens the command palette on "Move to": the notebooks to move the page to.
    Move,
    /// Who writes in it, and the links to it.
    Share,
    History,
    ExportPdf,
    ExportMarkdown,
    ExportText,
    /// Move to the Trash; in the Trash: delete for good.
    Delete,
}

/// One row of the sheet: what it does, its icon and words (a key of the resources), and whether it
/// is the destructive one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SheetRow {
    pub action: SheetAction,
    pub icon: &'static str,
    pub label: &'static str,
    pub danger: bool,
}

/// The rows, in the order the sheet draws them (the destructive one last). An export is handed to
/// the system's share sheet on a phone.
pub(crate) static SHEET: [SheetRow; 8] = [
    SheetRow { action: SheetAction::TogglePin, icon: "push_pin", label: "aznotes-pin-page", danger: false },
    SheetRow { action: SheetAction::Move, icon: "drive_file_move", label: "aznotes-move-page", danger: false },
    SheetRow { action: SheetAction::Share, icon: "group_add", label: "azshare-title", danger: false },
    SheetRow { action: SheetAction::History, icon: "history", label: "aznotes-version-history", danger: false },
    SheetRow { action: SheetAction::ExportPdf, icon: "picture_as_pdf", label: "aznotes-export-pdf", danger: false },
    SheetRow { action: SheetAction::ExportMarkdown, icon: "file_download", label: "aznotes-export-markdown", danger: false },
    SheetRow { action: SheetAction::ExportText, icon: "description", label: "aznotes-export-text", danger: false },
    SheetRow { action: SheetAction::Delete, icon: "delete", label: "aznotes-move-to-trash", danger: true },
];

/// The tag of a sheet row: its place in [`SHEET`] plus one.
#[must_use]
pub(crate) fn sheet_tag(index: usize) -> usize {
    index + 1
}

/// The sheet row a tag names.
#[must_use]
pub(crate) fn sheet_row_of(tag: usize) -> Option<&'static SheetRow> {
    tag.checked_sub(1).and_then(|i| SHEET.get(i))
}

// ---- the notebook's action sheet (a phone's long press on a notebook row, a desktop's right click) ----

/// What a row of the notebook's sheet does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotebookAction {
    /// The sheet that names a new notebook inside this one.
    NewInside,
    /// The sheet that names the notebook's new path.
    Rename,
    /// The notebook and its pages go to the Trash.
    Trash,
}

/// One row of the notebook's sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NotebookSheetRow {
    pub action: NotebookAction,
    pub icon: &'static str,
    pub label: &'static str,
    pub danger: bool,
}

/// The rows, in the order the sheet draws them (the destructive one last).
pub(crate) static NOTEBOOK_SHEET: [NotebookSheetRow; 3] = [
    NotebookSheetRow { action: NotebookAction::NewInside, icon: "create_new_folder", label: "aznotes-new-notebook-inside", danger: false },
    NotebookSheetRow { action: NotebookAction::Rename, icon: "drive_file_rename_outline", label: "aznotes-rename-notebook", danger: false },
    NotebookSheetRow { action: NotebookAction::Trash, icon: "delete", label: "aznotes-trash-notebook", danger: true },
];

/// The notebook row a tag names: its place in [`NOTEBOOK_SHEET`] plus one.
#[must_use]
pub(crate) fn notebook_row_of(tag: usize) -> Option<&'static NotebookSheetRow> {
    tag.checked_sub(1).and_then(|i| NOTEBOOK_SHEET.get(i))
}

// ---- File's old items, behind the `...` of the location ----

/// What a row of the `...` menu does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoreAction {
    NewPage,
    NewNotebook,
    /// A Markdown or text file becomes a page (the file picker; `arrive.rs`).
    OpenFile,
    /// The export of another service (`import_other.rs`).
    ImportOther,
    ExportPdf,
    ExportMarkdown,
    ExportText,
    /// Who writes in the page, and the links to it.
    Share,
    History,
    Palette,
    Shortcuts,
    Settings,
    About,
    Close,
}

/// A row of the `...` menu: a command, or a line between two groups (a menu only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoreRow {
    Item {
        /// A key of the resources.
        label: &'static str,
        /// A Material icon's name (the sheet draws it).
        icon: &'static str,
        action: MoreAction,
    },
    Separator,
}

/// The rows, in the order File had them: New and Open, Export, History, the palette and the keys,
/// Options, About and Close.
pub(crate) static MORE: [MoreRow; 17] = [
    MoreRow::Item { label: "aznotes-new-page", icon: "note_add", action: MoreAction::NewPage },
    MoreRow::Item { label: "aznotes-new-notebook", icon: "create_new_folder", action: MoreAction::NewNotebook },
    MoreRow::Item { label: "aznotes-open-file", icon: "file_open", action: MoreAction::OpenFile },
    MoreRow::Item { label: azul_importer::ui::COMMAND, icon: azul_importer::ui::COMMAND_ICON, action: MoreAction::ImportOther },
    MoreRow::Separator,
    MoreRow::Item { label: "aznotes-export-pdf", icon: "picture_as_pdf", action: MoreAction::ExportPdf },
    MoreRow::Item { label: "aznotes-export-markdown", icon: "file_download", action: MoreAction::ExportMarkdown },
    MoreRow::Item { label: "aznotes-export-text", icon: "description", action: MoreAction::ExportText },
    MoreRow::Item { label: "azshare-title", icon: "group_add", action: MoreAction::Share },
    MoreRow::Item { label: "aznotes-version-history", icon: "history", action: MoreAction::History },
    MoreRow::Separator,
    MoreRow::Item { label: "aznotes-shortcut-palette", icon: "search", action: MoreAction::Palette },
    MoreRow::Item { label: "aznotes-palette-shortcuts", icon: "keyboard", action: MoreAction::Shortcuts },
    MoreRow::Item { label: "aznotes-settings", icon: "settings", action: MoreAction::Settings },
    MoreRow::Item { label: "aznotes-about-aznotes", icon: "info", action: MoreAction::About },
    MoreRow::Separator,
    MoreRow::Item { label: "aznotes-close", icon: "close", action: MoreAction::Close },
];

/// Whether `action` needs a page in the main view (the menu greys it, with the reason, without one).
#[must_use]
pub(crate) fn needs_page(action: MoreAction) -> bool {
    matches!(
        action,
        MoreAction::ExportPdf | MoreAction::ExportMarkdown | MoreAction::ExportText | MoreAction::Share | MoreAction::History
    )
}

/// The rows of the phone's sheet: the same list without the lines, the page of the keys (a phone has no keyboard to
/// name them for) and Close (the system closes an app there). The file picker is the system's on a phone (it hands the
/// app a working copy), so every other row of the menu works there.
#[must_use]
pub(crate) fn more_sheet_rows() -> Vec<(&'static str, &'static str, MoreAction)> {
    MORE.iter()
        .filter_map(|row| match row {
            MoreRow::Item { action: MoreAction::Shortcuts | MoreAction::Close, .. } | MoreRow::Separator => None,
            MoreRow::Item { label, icon, action } => Some((*label, *icon, *action)),
        })
        .collect()
}

/// The tag of a row of the `...` sheet: its place among the sheet's rows plus one.
#[must_use]
pub(crate) fn more_tag(index: usize) -> usize {
    index + 1
}

/// The action a tag of the `...` sheet names.
#[must_use]
pub(crate) fn more_of(tag: usize) -> Option<MoreAction> {
    tag.checked_sub(1).and_then(|i| more_sheet_rows().get(i).map(|row| row.2))
}

#[cfg(test)]
#[path = "nav_test.rs"]
mod nav_test;
