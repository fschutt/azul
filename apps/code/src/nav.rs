//! Moving through code: the rows a list of definitions, usages, symbols or outline items shows, the list of places
//! a jump came from (navigate back), and which item of the outline holds a line. Plain Rust over the index's
//! answers; no window in it.

use std::path::{Path, PathBuf};

use azul_codeindex::{
    model::Kind,
    query::{LocKind, Location, OutlineItem, Symbol},
};

/// The most places the back list keeps (the oldest go).
pub const MAX_BACK: usize = 100;

/// The longest detail (characters) an outline row shows after the name.
const DETAIL_CHARS: usize = 70;

/// One row of a list of places: what it says, its icon, and where it goes (the line and column counted from 0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceRow {
    pub label: String,
    pub icon: &'static str,
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

/// The icon (a Material Icons name) of an item kind.
#[must_use]
pub fn kind_icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Fn | Kind::Method | Kind::IfaceMethod => "functions",
        Kind::Struct | Kind::Union | Kind::TypeDef | Kind::TypeAlias => "data_object",
        Kind::Enum | Kind::Variant => "list",
        Kind::Trait | Kind::Interface | Kind::Impl => "extension",
        Kind::Mod | Kind::Package | Kind::ExternCrate => "view_module",
        Kind::Const | Kind::Static | Kind::Var => "numbers",
        Kind::Macro => "auto_fix_high",
        Kind::Field => "label",
    }
}

/// The icon of a location's kind.
#[must_use]
pub fn loc_icon(kind: LocKind) -> &'static str {
    match kind {
        LocKind::Item(k) => kind_icon(k),
        LocKind::Local => "label",
        LocKind::Module => "view_module",
    }
}

fn index(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// The row of a definition or a usage; `shown` is its file as the list shows it (the path in the workspace).
#[must_use]
pub fn row_of_location(loc: &Location, shown: &str) -> PlaceRow {
    let mut label = loc.name.clone();
    if !loc.container.is_empty() {
        label.push_str("  ");
        label.push_str(&loc.container);
    }
    label.push_str(&format!("  {shown}:{}", loc.line + 1));
    if !loc.exact {
        // Only the name led here.
        label.push_str("  ~");
    }
    PlaceRow { label, icon: loc_icon(loc.kind), path: loc.path.clone(), line: index(loc.line), column: index(loc.column) }
}

/// The row of a symbol of the workspace.
#[must_use]
pub fn row_of_symbol(sym: &Symbol, shown: &str) -> PlaceRow {
    let mut label = sym.name.clone();
    if !sym.container.is_empty() {
        label.push_str("  ");
        label.push_str(&sym.container);
    }
    label.push_str(&format!("  {shown}:{}", sym.line + 1));
    PlaceRow { label, icon: kind_icon(sym.kind), path: sym.path.clone(), line: index(sym.line), column: index(sym.column) }
}

/// The rows of a file's outline, in source order, an item indented by its depth.
#[must_use]
pub fn rows_of_outline(path: &Path, items: &[OutlineItem]) -> Vec<PlaceRow> {
    items
        .iter()
        .map(|item| {
            let mut label = "  ".repeat(index(item.depth).min(8));
            label.push_str(&item.name);
            if !item.detail.is_empty() && item.detail != item.name {
                let detail: String = item.detail.chars().take(DETAIL_CHARS).collect();
                label.push_str("  ");
                label.push_str(&detail);
            }
            PlaceRow { label, icon: kind_icon(item.kind), path: path.to_path_buf(), line: index(item.line), column: index(item.column) }
        })
        .collect()
}

/// The innermost item of `items` (a file's outline) that holds `line`: the deepest one whose lines reach it.
#[must_use]
pub fn item_around(items: &[OutlineItem], line: u32) -> Option<&OutlineItem> {
    items.iter().filter(|i| i.line <= line && line <= i.end_line).max_by_key(|i| (i.depth, i.line))
}

/// A command that asks the code index (or, for the word, the open files).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavCommand {
    /// The definition of the name at the caret.
    GoToDefinition,
    /// The place the last jump started from.
    NavigateBack,
    /// The outline of the file in front, to pick an item of.
    GoToSymbolInFile,
    /// The symbols of the folder, for what is typed.
    GoToSymbol,
    /// Where the name at the caret is used.
    FindUsages,
    /// The signature and the first line of the documentation of the name at the caret.
    ShowHover,
    /// The word before the caret completed.
    CompleteWord,
    /// The names that fit the caret, in a list to pick from.
    Complete,
    /// The caret at the start of the item it is in.
    ItemStart,
    /// The caret at the end of the item it is in.
    ItemEnd,
    /// The test function the caret is in run.
    TestAtCaret,
    /// The tests of the package of the file in front run (the crate for Rust, the folder for Go).
    TestPackage,
}

/// Every navigation command, in the order the palette lists them.
pub static ALL: [NavCommand; 12] = [
    NavCommand::GoToDefinition,
    NavCommand::NavigateBack,
    NavCommand::GoToSymbolInFile,
    NavCommand::GoToSymbol,
    NavCommand::FindUsages,
    NavCommand::ShowHover,
    NavCommand::CompleteWord,
    NavCommand::Complete,
    NavCommand::ItemStart,
    NavCommand::ItemEnd,
    NavCommand::TestAtCaret,
    NavCommand::TestPackage,
];

impl NavCommand {
    /// Its id (what a keymap binds a chord to, and `AZCODE_COMMAND` says).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            NavCommand::GoToDefinition => "go-to-definition",
            NavCommand::NavigateBack => "navigate-back",
            NavCommand::GoToSymbolInFile => "go-to-symbol-in-file",
            NavCommand::GoToSymbol => "go-to-symbol",
            NavCommand::FindUsages => "find-usages",
            NavCommand::ShowHover => "show-hover",
            NavCommand::CompleteWord => "complete-word",
            NavCommand::Complete => "complete",
            NavCommand::ItemStart => "item-start",
            NavCommand::ItemEnd => "item-end",
            NavCommand::TestAtCaret => "test-at-caret",
            NavCommand::TestPackage => "test-package",
        }
    }

    /// The key of its words.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            NavCommand::GoToDefinition => "azcode-nav-go-to-definition",
            NavCommand::NavigateBack => "azcode-nav-navigate-back",
            NavCommand::GoToSymbolInFile => "azcode-nav-go-to-symbol-in-file",
            NavCommand::GoToSymbol => "azcode-nav-go-to-symbol",
            NavCommand::FindUsages => "azcode-nav-find-usages",
            NavCommand::ShowHover => "azcode-nav-show-hover",
            NavCommand::CompleteWord => "azcode-nav-complete-word",
            NavCommand::Complete => "azcode-nav-complete",
            NavCommand::ItemStart => "azcode-nav-item-start",
            NavCommand::ItemEnd => "azcode-nav-item-end",
            NavCommand::TestAtCaret => "azcode-nav-test-at-caret",
            NavCommand::TestPackage => "azcode-nav-test-package",
        }
    }

    /// Its icon (a Material Icons name).
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            NavCommand::GoToDefinition => "my_location",
            NavCommand::NavigateBack => "arrow_back",
            NavCommand::GoToSymbolInFile | NavCommand::GoToSymbol => "functions",
            NavCommand::FindUsages => "search",
            NavCommand::ShowHover => "info",
            NavCommand::CompleteWord => "text_fields",
            NavCommand::Complete => "lightbulb",
            NavCommand::ItemStart => "vertical_align_top",
            NavCommand::ItemEnd => "vertical_align_bottom",
            NavCommand::TestAtCaret => "science",
            NavCommand::TestPackage => "checklist",
        }
    }

    /// Whether it needs a file in front (the symbols of the folder and the way back do not).
    #[must_use]
    pub const fn needs_file(self) -> bool {
        !matches!(self, NavCommand::GoToSymbol | NavCommand::NavigateBack)
    }
}

/// A place a jump started from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackPlace {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
}

/// The places jumps started from, the last one at the end.
#[derive(Debug, Clone, Default)]
pub struct Back {
    places: Vec<BackPlace>,
}

impl Back {
    /// A place noted. The same place twice in a row is noted once.
    pub fn push(&mut self, place: BackPlace) {
        if self.places.last() == Some(&place) {
            return;
        }
        self.places.push(place);
        if self.places.len() > MAX_BACK {
            self.places.remove(0);
        }
    }

    /// The last place, taken off the list.
    pub fn pop(&mut self) -> Option<BackPlace> {
        self.places.pop()
    }

    /// How many places are noted.
    #[must_use]
    pub fn len(&self) -> usize {
        self.places.len()
    }

    /// Whether no place is noted.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }
}

#[cfg(test)]
#[path = "nav_test.rs"]
mod tests;
