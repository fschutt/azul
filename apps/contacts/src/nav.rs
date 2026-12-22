//! What the window's sidebar shows and what its buttons do, as plain data: the address books (the
//! smart lists) and the groups with their counts, the rail's quick-access buttons, the rows of a
//! contact's action sheet, the items File's `...` holds, the place the File tab says, the rows of the
//! list the Preview follows, and the links Call and Mail open. No azul types here (`ui_sidebar.rs`,
//! `ui_sheet.rs`, `ui_more.rs`, `ui_location.rs` turn these into widgets), so every rule is a plain
//! test (`nav_test.rs`).
//!
//! The address book of the card is made of what the data model has: one vCard file per contact, the
//! groups are vCard categories. So the sidebar's first section, "Address books", holds the smart
//! lists - All contacts, Favorites, Possible duplicates, Recently added - and the second, "Groups",
//! the groups with their member counts (left out while no contact has a group).
//!
//! A row of the sidebar carries ONE number, its tag, and the tag says what the row is: a smart list
//! (1 to 4) or the group at a place of the groups as listed now (1000 and up).

/// The most groups the sidebar lists; the rest is dropped (`groups_dropped` says how many, the app
/// says it once on stderr).
pub(crate) const MAX_GROUPS: usize = 500;

/// What the list shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shown {
    /// Every contact.
    All,
    /// The contacts marked as favorites.
    Favorites,
    /// The contacts added in the last days (`recent.rs`).
    Recent,
    /// The contacts of the group of that name.
    Group(String),
}

/// One of the smart lists of the first section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Smart {
    All,
    Favorites,
    /// The merge screen: pairs that may be one person.
    Duplicates,
    Recent,
}

/// The smart lists in the order the sidebar lists them.
pub(crate) static SMART: [Smart; 4] = [Smart::All, Smart::Favorites, Smart::Duplicates, Smart::Recent];

impl Smart {
    /// What the main view shows for this smart list; `None` for the merge screen, which replaces the
    /// list instead of filtering it.
    #[must_use]
    pub(crate) fn shown(self) -> Option<Shown> {
        match self {
            Smart::All => Some(Shown::All),
            Smart::Favorites => Some(Shown::Favorites),
            Smart::Recent => Some(Shown::Recent),
            Smart::Duplicates => None,
        }
    }

    /// The icon of the row (a Material name).
    #[must_use]
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Smart::All => "contacts",
            Smart::Favorites => "star",
            Smart::Duplicates => "merge",
            Smart::Recent => "schedule",
        }
    }
}

/// What a row of the sidebar stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavTarget {
    Smart(Smart),
    /// The group at this place of the groups as listed (by name, folded).
    Group(usize),
}

/// The tag of the first smart list; the others follow it.
const SMART_BASE: usize = 1;
/// The tag of the first group; far above the smart lists.
const GROUP_BASE: usize = 1_000;

/// The tag of the row for `target`.
#[must_use]
pub(crate) fn tag_of(target: NavTarget) -> usize {
    match target {
        NavTarget::Smart(smart) => SMART_BASE + SMART.iter().position(|s| *s == smart).unwrap_or(0),
        NavTarget::Group(i) => GROUP_BASE + i.min(MAX_GROUPS - 1),
    }
}

/// What `tag` stands for; `None` for 0 and for a number no row has.
#[must_use]
pub(crate) fn target_of(tag: usize) -> Option<NavTarget> {
    match tag {
        t if (SMART_BASE..SMART_BASE + SMART.len()).contains(&t) => Some(NavTarget::Smart(SMART[t - SMART_BASE])),
        t if (GROUP_BASE..GROUP_BASE + MAX_GROUPS).contains(&t) => Some(NavTarget::Group(t - GROUP_BASE)),
        _ => None,
    }
}

/// How many of `count` groups the sidebar leaves out.
#[must_use]
pub(crate) fn groups_dropped(count: usize) -> usize {
    count.saturating_sub(MAX_GROUPS)
}

/// A count as a row's badge: nothing for none.
#[must_use]
pub(crate) fn badge(count: usize) -> String {
    if count == 0 {
        String::new()
    } else {
        count.to_string()
    }
}

/// The words of the sidebar, said in the window's language by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub address_books: String,
    pub groups: String,
    pub all: String,
    pub favorites: String,
    pub duplicates: String,
    pub recent: String,
}

/// How many contacts each smart list holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    pub all: usize,
    pub favorites: usize,
    pub duplicates: usize,
    pub recent: usize,
}

/// What the plan reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NavInput<'a> {
    pub words: &'a Words,
    pub counts: Counts,
    /// Every group with its member count, in the order the sidebar lists them.
    pub groups: &'a [(String, usize)],
    /// What the main view shows.
    pub shown: &'a Shown,
    /// The merge screen is the main view (Possible duplicates is the row that is lit).
    pub merge_open: bool,
    /// Whether the two sections are open: address books, groups.
    pub sections_open: [bool; 2],
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NavRow {
    pub tag: usize,
    pub label: String,
    pub icon: &'static str,
    /// The count after the label; empty for none.
    pub badge: String,
    pub selected: bool,
    /// A button of the rail: the smart lists; never a group.
    pub in_rail: bool,
}

/// One section of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NavSection {
    pub title: String,
    pub open: bool,
    pub rows: Vec<NavRow>,
}

/// The sidebar's sections: the address books (the smart lists), then the groups.
#[must_use]
pub(crate) fn plan(input: &NavInput<'_>) -> Vec<NavSection> {
    let lit = |shown: &Shown| !input.merge_open && input.shown == shown;
    let smart = |which: Smart, label: &str, count: usize| NavRow {
        tag: tag_of(NavTarget::Smart(which)),
        label: label.to_string(),
        icon: which.icon(),
        badge: badge(count),
        selected: match which.shown() {
            Some(shown) => lit(&shown),
            None => input.merge_open,
        },
        in_rail: true,
    };
    let books = NavSection {
        title: input.words.address_books.clone(),
        open: input.sections_open[0],
        rows: vec![
            smart(Smart::All, &input.words.all, input.counts.all),
            smart(Smart::Favorites, &input.words.favorites, input.counts.favorites),
            smart(Smart::Duplicates, &input.words.duplicates, input.counts.duplicates),
            smart(Smart::Recent, &input.words.recent, input.counts.recent),
        ],
    };
    let mut sections = vec![books];
    if !input.groups.is_empty() {
        let rows = input
            .groups
            .iter()
            .take(MAX_GROUPS)
            .enumerate()
            .map(|(i, (name, count))| NavRow {
                tag: tag_of(NavTarget::Group(i)),
                label: name.clone(),
                icon: "label",
                badge: badge(*count),
                selected: !input.merge_open && matches!(input.shown, Shown::Group(g) if g == name),
                in_rail: false,
            })
            .collect();
        sections.push(NavSection {
            title: input.words.groups.clone(),
            open: input.sections_open[1],
            rows,
        });
    }
    sections
}

/// The name of the group at place `i` of the groups as listed.
#[must_use]
pub(crate) fn group_name(groups: &[(String, usize)], i: usize) -> Option<&str> {
    groups.get(i).map(|(name, _)| name.as_str())
}

// ---- the rail's quick-access buttons ----

/// What a quick-access button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quick {
    Favorite,
    Call,
    Edit,
    New,
}

/// The buttons in the order the rail draws them: the most used LAST, nearest to the thumb.
pub(crate) static QUICK: [Quick; 4] = [Quick::Favorite, Quick::Call, Quick::Edit, Quick::New];

/// How a quick-access button stands (the widget's `SidebarQuickState`, without the widget).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QuickState {
    Plain,
    Off,
    On,
    Disabled,
}

/// One quick-access button: what it does, its icon, its words (a key of the resources) and how it
/// stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuickPlan {
    pub quick: Quick,
    pub icon: &'static str,
    pub label: &'static str,
    pub state: QuickState,
}

/// The tag of a quick-access button: its place in [`QUICK`] plus one.
#[must_use]
pub(crate) fn quick_tag(quick: Quick) -> usize {
    1 + QUICK.iter().position(|q| *q == quick).unwrap_or(0)
}

/// The quick-access button a tag names.
#[must_use]
pub(crate) fn quick_of(tag: usize) -> Option<Quick> {
    tag.checked_sub(1).and_then(|i| QUICK.get(i)).copied()
}

/// What the quick-access buttons stand on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuickInput {
    /// A contact is selected.
    pub selected: bool,
    /// The selected contact is a favorite.
    pub favorite: bool,
    /// The selected contact has a phone number a link can call.
    pub has_phone: bool,
}

/// The rail's quick-access buttons now.
#[must_use]
pub(crate) fn quick_plan(input: QuickInput) -> Vec<QuickPlan> {
    QUICK
        .iter()
        .map(|&quick| match quick {
            Quick::Favorite => QuickPlan {
                quick,
                icon: "star",
                label: "azcontacts-favorite",
                state: match (input.selected, input.favorite) {
                    (false, _) => QuickState::Disabled,
                    (true, true) => QuickState::On,
                    (true, false) => QuickState::Off,
                },
            },
            Quick::Call => QuickPlan {
                quick,
                icon: "call",
                label: "azcontacts-cmd-call",
                state: if input.has_phone { QuickState::Plain } else { QuickState::Disabled },
            },
            Quick::Edit => QuickPlan {
                quick,
                icon: "edit",
                label: "azcontacts-edit",
                state: if input.selected { QuickState::Plain } else { QuickState::Disabled },
            },
            Quick::New => QuickPlan {
                quick,
                icon: "person_add",
                label: "azcontacts-new-contact",
                state: QuickState::Plain,
            },
        })
        .collect()
}

// ---- the contact's action sheet (a phone) ----

/// What a row of the action sheet does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SheetAction {
    Call,
    Mail,
    Share,
    Favorite,
    Edit,
    Delete,
}

/// One row of the sheet: what it does, its icon and words, and whether it is the destructive one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SheetRow {
    pub action: SheetAction,
    pub icon: &'static str,
    pub label: &'static str,
    pub danger: bool,
}

/// The rows, in the order the sheet draws them (the destructive one last). The Favorite row's icon
/// and words are the app's: they say what a tap does now ([`favorite_row`]).
pub(crate) static SHEET: [SheetRow; 6] = [
    SheetRow { action: SheetAction::Call, icon: "call", label: "azcontacts-cmd-call", danger: false },
    SheetRow { action: SheetAction::Mail, icon: "mail", label: "azcontacts-mail", danger: false },
    SheetRow { action: SheetAction::Share, icon: "share", label: "azcontacts-cmd-share", danger: false },
    SheetRow { action: SheetAction::Favorite, icon: "star_border", label: "azcontacts-favorite-add", danger: false },
    SheetRow { action: SheetAction::Edit, icon: "edit", label: "azcontacts-edit", danger: false },
    SheetRow { action: SheetAction::Delete, icon: "delete", label: "azcontacts-delete", danger: true },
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

/// The icon and the words of the Favorite row: it adds the contact to the favorites, or takes it
/// out again.
#[must_use]
pub(crate) fn favorite_row(is_favorite: bool) -> (&'static str, &'static str) {
    if is_favorite {
        ("star", "azcontacts-favorite-remove")
    } else {
        ("star_border", "azcontacts-favorite-add")
    }
}

/// What a command needs of the contact it runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Need {
    /// Any contact.
    Contact,
    /// A phone number a link can call.
    Phone,
    /// An email address a link can write to.
    Email,
}

/// Why a command cannot run now (a key of the resources), or `None` where it can.
#[must_use]
pub(crate) fn why_not(need: Need, has_contact: bool, has_phone: bool, has_email: bool) -> Option<&'static str> {
    match need {
        _ if !has_contact => Some("azcontacts-select-first"),
        Need::Phone if !has_phone => Some("azcontacts-no-phone"),
        Need::Email if !has_email => Some("azcontacts-no-email"),
        _ => None,
    }
}

/// What a sheet row needs of the contact.
#[must_use]
pub(crate) fn need_of(action: SheetAction) -> Need {
    match action {
        SheetAction::Call => Need::Phone,
        SheetAction::Mail => Need::Email,
        _ => Need::Contact,
    }
}

// ---- File's `...` ----

/// What a row of File's `...` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoreAction {
    Import,
    /// The export of another service (`import_other.rs`).
    ImportOther,
    ExportList,
    PrintList,
    Settings,
    Shortcuts,
    About,
    Close,
}

/// One row of File's `...`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoreRow {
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

/// The rows, in the order File's old items had.
pub(crate) static MORE: [MoreRow; 10] = [
    MoreRow::Item { label: "azcontacts-import-contacts", icon: "file_upload", action: MoreAction::Import },
    MoreRow::Item { label: azul_importer::ui::COMMAND, icon: azul_importer::ui::COMMAND_ICON, action: MoreAction::ImportOther },
    MoreRow::Item { label: "azcontacts-cmd-export-list", icon: "file_download", action: MoreAction::ExportList },
    MoreRow::Item { label: "azcontacts-cmd-print-list", icon: "print", action: MoreAction::PrintList },
    MoreRow::Separator,
    MoreRow::Item { label: "azcontacts-settings", icon: "tune", action: MoreAction::Settings },
    MoreRow::Item { label: "azcontacts-shortcuts", icon: "keyboard", action: MoreAction::Shortcuts },
    MoreRow::Item { label: "azcontacts-about", icon: "info", action: MoreAction::About },
    MoreRow::Separator,
    MoreRow::Item { label: "azcontacts-close", icon: "close", action: MoreAction::Close },
];

/// The rows of the phone's sheet: the same list flat, the lines left out.
#[must_use]
pub(crate) fn more_sheet_rows() -> Vec<(&'static str, &'static str, MoreAction)> {
    MORE.iter()
        .filter_map(|row| match row {
            MoreRow::Item { label, icon, action } => Some((*label, *icon, *action)),
            MoreRow::Separator => None,
        })
        .collect()
}

/// Whether the command works on the contacts of the list (it has nothing to do with none).
#[must_use]
pub(crate) fn needs_contacts(action: MoreAction) -> bool {
    matches!(action, MoreAction::ExportList | MoreAction::PrintList)
}

// ---- the place File says ----

/// What the main view is: the list (with the card in the Preview), or one of the views that
/// replace it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Card,
    /// The edit form; `new` for a contact that does not exist yet.
    Edit { new: bool },
    Import,
    Merge,
}

/// The words of the place, said in the window's language by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlaceWords {
    pub contacts: String,
    pub all: String,
    pub favorites: String,
    pub recent: String,
    pub duplicates: String,
    pub new_contact: String,
    pub edit_contact: String,
    pub import: String,
}

/// What the location block of the File tab says: the crumb over the big name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    /// The crumb: "Contacts"; a click shows all contacts.
    pub parent: String,
    /// The name, big and bold: the shown list, or the view that replaced it.
    pub name: String,
}

/// The place the window shows now.
#[must_use]
pub(crate) fn place_of(shown: &Shown, screen: Screen, words: &PlaceWords) -> Place {
    let name = match screen {
        Screen::Edit { new: true } => words.new_contact.clone(),
        Screen::Edit { new: false } => words.edit_contact.clone(),
        Screen::Import => words.import.clone(),
        Screen::Merge => words.duplicates.clone(),
        Screen::Card => match shown {
            Shown::All => words.all.clone(),
            Shown::Favorites => words.favorites.clone(),
            Shown::Recent => words.recent.clone(),
            Shown::Group(name) => name.clone(),
        },
    };
    Place {
        parent: words.contacts.clone(),
        name,
    }
}

// ---- the list the Preview follows ----

/// The most contacts the list builds rows for; the rest is left out and the list says how many
/// (a search or a group narrows it). A window with ten thousand rows is a window nobody can scroll.
pub(crate) const MAX_LIST_ROWS: usize = 2_000;

/// The contacts of `view` the list builds rows for, and how many it leaves out.
#[must_use]
pub(crate) fn capped(view: &[usize]) -> (&[usize], usize) {
    let shown = &view[..view.len().min(MAX_LIST_ROWS)];
    (shown, view.len() - shown.len())
}

/// The rows of the list in the order of the DOM: a header (`None`) for each letter, then its
/// contacts (`Some(index into the book)`), and, when the list leaves contacts out (`more`), the line
/// that says so (`None` too: it holds no contact). `azul_appkit::follow` reads this to say which
/// contact is at the list's top edge; the list's scroll box has exactly these children.
#[must_use]
pub(crate) fn rows_of(sections: &[(char, Vec<usize>)], more: usize) -> Vec<Option<usize>> {
    let mut rows = Vec::with_capacity(sections.iter().map(|(_, members)| members.len() + 1).sum::<usize>() + 1);
    for (_, members) in sections {
        rows.push(None);
        rows.extend(members.iter().map(|&i| Some(i)));
    }
    if more > 0 {
        rows.push(None);
    }
    rows
}

/// The place of contact `key` among the rows of the list.
#[must_use]
pub(crate) fn row_of(rows: &[Option<usize>], key: usize) -> Option<usize> {
    rows.iter().position(|row| *row == Some(key))
}

/// The letters of the list's headers, in order (the jump bar's and the jump menu's stops).
#[must_use]
pub(crate) fn letters_of(sections: &[(char, Vec<usize>)]) -> Vec<char> {
    sections.iter().map(|(letter, _)| *letter).collect()
}

/// The contact an arrow key goes to: `view` is the list's contacts in order, `current` the selected
/// one. With none selected (or one outside the list) the first; the ends hold.
#[must_use]
pub(crate) fn step(view: &[usize], current: Option<usize>, down: bool) -> Option<usize> {
    if view.is_empty() {
        return None;
    }
    let position = current.and_then(|i| view.iter().position(|&x| x == i));
    let next = match (position, down) {
        (None, _) => 0,
        (Some(p), true) => (p + 1).min(view.len() - 1),
        (Some(p), false) => p.saturating_sub(1),
    };
    view.get(next).copied()
}

// ---- the names of the files a print makes ----

/// The longest the name part of an exported file is.
const MAX_STEM: usize = 48;

/// The name part of a file made from a contact's name (already folded to lower case without
/// diacritics): letters and digits of ASCII, a hyphen for each run of anything else, none at the
/// ends; `contact` for a name with nothing in it.
#[must_use]
pub(crate) fn file_stem(folded: &str) -> String {
    let mut stem = String::new();
    for c in folded.chars() {
        if c.is_ascii_alphanumeric() {
            stem.push(c.to_ascii_lowercase());
        } else if !stem.ends_with('-') && !stem.is_empty() {
            stem.push('-');
        }
        if stem.len() >= MAX_STEM {
            break;
        }
    }
    let stem = stem.trim_end_matches('-');
    if stem.is_empty() {
        "contact".to_string()
    } else {
        stem.to_string()
    }
}

// ---- Call and Mail ----

/// The most digits a number the app dials has (E.164 allows 15; a few more for a prefix).
const MAX_DIGITS: usize = 20;

/// The `tel:` link of a phone number as people write it (`+49 7071 000000`, `(0151) 123-45`): its
/// digits and a leading `+`, nothing else. What follows the first letter (an extension, "ext. 12")
/// is not dialled. `None` for text with no digit in it.
#[must_use]
pub(crate) fn tel_uri(number: &str) -> Option<String> {
    let trimmed = number.trim();
    let dialled = trimmed.split(char::is_alphabetic).next().unwrap_or("");
    let digits: String = dialled.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty() || digits.len() > MAX_DIGITS {
        return None;
    }
    let plus = if dialled.trim_start().starts_with('+') { "+" } else { "" };
    Some(format!("tel:{plus}{digits}"))
}

/// The `mailto:` link of an email address; `None` for text that is no address (empty, with a space
/// in it, or without an `@`).
#[must_use]
pub(crate) fn mailto_uri(address: &str) -> Option<String> {
    let address = address.trim();
    if address.is_empty() || address.chars().any(|c| c.is_whitespace() || c.is_control()) || !address.contains('@') {
        return None;
    }
    Some(format!("mailto:{address}"))
}

#[cfg(test)]
#[path = "nav_test.rs"]
mod nav_test;
