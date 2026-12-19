//! The plan of a sidebar as plain data (no libazul): what every Azlin app hands to the one builder, [`crate::sidebar::build`].
//!
//! An app says WHAT its sidebar holds, in modules. The widget (azul's `Sidebar`) says where each module stands and how it looks:
//!
//! - [`Section`]: a titled list of [`Row`]s. A row is a destination, a folder of a tree ([`Row::depth`], [`Row::disclosure`]),
//!   a sub page ([`Row::sub`]) or an item with a count ([`Row::badge`]).
//! - [`Tool`]: a quick button of the rail and of the tools zone.
//! - [`Status`]: a pie or a badge of the status slot, above the toggle.
//! - [`User`]: the account at the foot, with its settings and Sign out.
//! - [`Plan`]: all of them, with the sidebar's name, its id and the Help row.
//!
//! [`tree`] writes the rows of an app whose pages all show (AzWorkspace: every section with its sub pages under it, nothing
//! folded). [`page_tag`] and [`of_tag`] are the tags of such a tree.
//!
//! Tested without a window: `cargo test -p azlin-appkit sidebar_rules`.

pub use crate::docs::Tone;

/// One row of a sidebar. `Row::default()` is a row at the top level with no icon and no count, as azul's `SidebarRow::create`
/// makes it: a row with an icon is a button of the rail (`in_rail` is true).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// What the app calls the row: handed back in every report about it.
    pub tag: usize,
    /// How deep a tree row is, 0 at the top.
    pub depth: usize,
    /// The words of the row, as shown (never read as a key: a folder may be named like one).
    pub label: String,
    /// The icon, a Material name; empty for none.
    pub icon: &'static str,
    /// The count after the label; empty for none.
    pub badge: String,
    /// What the rail's button says under the pointer; empty: the label.
    pub tooltip: String,
    /// The DOM id of the row, for a scenario or a test; empty for none.
    pub dom_id: String,
    /// `Some(open)`: the row has children and a triangle, and they show or not. `None`: no triangle.
    pub disclosure: Option<bool>,
    /// Whether this is the row the main view shows.
    pub selected: bool,
    /// Whether the row is a button of the rail (only a top-level row with an icon ever is).
    pub in_rail: bool,
    /// `Some(checked)`: a check box before the icon (a calendar that shows or hides).
    pub mark: Option<bool>,
    /// A colour for the icon; none: the sidebar's ink.
    pub tint: Option<(u8, u8, u8)>,
    /// The row's own pie (a room's presence, a document's save state).
    pub pie: Option<Pie>,
    /// A glyph at the row's end that says the row's state, with its spoken name.
    pub glyph: Option<Glyph>,
    /// Whether things dragged in the window can be dropped on the row.
    pub accepts_drops: bool,
    /// Whether the label is in the quiet ink: a command at the foot of a section ("New list").
    pub quiet: bool,
}

impl Default for Row {
    fn default() -> Self {
        Self {
            tag: 0,
            depth: 0,
            label: String::new(),
            icon: "",
            badge: String::new(),
            tooltip: String::new(),
            dom_id: String::new(),
            disclosure: None,
            selected: false,
            in_rail: true,
            mark: None,
            tint: None,
            pie: None,
            glyph: None,
            accepts_drops: false,
            quiet: false,
        }
    }
}

impl Row {
    /// A page: a top-level row with an icon, a button of the rail.
    #[must_use]
    pub fn page(tag: usize, label: impl Into<String>, icon: &'static str) -> Self {
        Self { tag, label: label.into(), icon, ..Self::default() }
    }

    /// A sub page: one step in, no icon, no triangle, never in the rail. It always shows.
    #[must_use]
    pub fn sub(tag: usize, label: impl Into<String>) -> Self {
        Self { tag, depth: 1, label: label.into(), in_rail: false, ..Self::default() }
    }
}

/// A pie in thousandths (so a row compares exactly) with what it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pie {
    /// How full, 0 to 1000.
    pub permille: u16,
    /// What the number means.
    pub tone: Tone,
}

impl Pie {
    /// A pie `fraction` full (held to 0..=1; not a number is empty).
    #[must_use]
    pub fn of(fraction: f32, tone: Tone) -> Self {
        let held = if fraction.is_finite() { fraction.clamp(0.0, 1.0) } else { 0.0 };
        // 0.0..=1000.0 after the clamp: the cast cannot wrap or lose a sign
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let permille = (held * 1000.0).round() as u16;
        Self { permille, tone }
    }

    /// The fraction, 0 to 1.
    #[must_use]
    pub fn fraction(self) -> f32 {
        f32::from(self.permille.min(1000)) / 1000.0
    }
}

/// A glyph at a row's end: a Material name and what it says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    /// The icon, a Material name.
    pub icon: &'static str,
    /// Its spoken name ("Needs attention").
    pub tip: String,
}

/// A titled list of rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Section {
    /// The title over the rows, as shown; empty for none.
    pub title: String,
    /// The rows, top to bottom.
    pub rows: Vec<Row>,
    /// `Some(open)`: the title folds the section, and it is open or not. `None`: the section never folds.
    pub open: Option<bool>,
}

impl Section {
    /// A section that never folds.
    #[must_use]
    pub fn fixed(title: impl Into<String>, rows: Vec<Row>) -> Self {
        Self { title: title.into(), rows, open: None }
    }

    /// A section its title folds, `open` now.
    #[must_use]
    pub fn folding(title: impl Into<String>, rows: Vec<Row>, open: bool) -> Self {
        Self { title: title.into(), rows, open: Some(open) }
    }
}

/// What a tool is doing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ToolState {
    /// A plain button: it does something and has no state.
    #[default]
    Plain,
    /// A toggle that is off.
    Off,
    /// A toggle that is on.
    On,
    /// Dimmed: a press reports nothing.
    Disabled,
}

impl ToolState {
    /// A toggle that is `on`.
    #[must_use]
    pub const fn toggle(on: bool) -> Self {
        if on {
            Self::On
        } else {
            Self::Off
        }
    }
}

/// Where a tool shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ToolPlace {
    /// Only in the collapsed rail.
    #[default]
    Rail,
    /// Only in the tools zone of the expanded sidebar.
    Zone,
    /// In both.
    Both,
}

/// A tool: a quick button of the rail and of the tools zone. The last one is the nearest to the thumb.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tool {
    /// What the app calls the tool: handed back in the report.
    pub tag: usize,
    /// Its name: a key of the app's words, or the words (`l10n::label` reads it).
    pub label: String,
    /// The icon, a Material name.
    pub icon: &'static str,
    /// A toggle's state, plain or dimmed.
    pub state: ToolState,
    /// Rail, tools zone or both.
    pub place: ToolPlace,
    /// The title over the tool's group in the tools zone, as shown; empty for none.
    pub group: String,
    /// A colour bar under the icon (the font colour).
    pub swatch: Option<(u8, u8, u8)>,
}

impl Tool {
    /// A plain tool of the rail.
    #[must_use]
    pub fn plain(tag: usize, label: impl Into<String>, icon: &'static str) -> Self {
        Self { tag, label: label.into(), icon, ..Self::default() }
    }

    /// The tool with this state.
    #[must_use]
    pub fn in_state(mut self, state: ToolState) -> Self {
        self.state = state;
        self
    }
}

/// One indicator of the status slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// What it is ("Sync"), as shown.
    pub label: String,
    /// The short text: beside a pie, inside a badge.
    pub text: String,
    /// A line of detail for the popover; empty for none.
    pub detail: String,
    /// What it means.
    pub tone: Tone,
    /// `Some(permille)`: a pie that full. `None`: a badge.
    pub pie: Option<u16>,
}

impl Status {
    /// A badge of `text`.
    #[must_use]
    pub fn badge(label: impl Into<String>, text: impl Into<String>, tone: Tone) -> Self {
        Self { label: label.into(), text: text.into(), detail: String::new(), tone, pie: None }
    }

    /// A pie `fraction` full.
    #[must_use]
    pub fn pie(label: impl Into<String>, fraction: f32, tone: Tone) -> Self {
        Self { label: label.into(), text: String::new(), detail: String::new(), tone, pie: Some(Pie::of(fraction, tone).permille) }
    }

    /// The status with this text.
    #[must_use]
    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// The status with this line of detail.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }
}

/// The account at the foot of the sidebar. Every part is words as shown; an empty part is left out, and a user with no
/// label and no button is no user area at all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct User {
    /// Who is signed in: a short label (a key's short id, a name), not a sentence.
    pub label: String,
    /// The name of the settings button; empty: no button.
    pub settings: String,
    /// The name of the Sign out button; empty: no button.
    pub sign_out: String,
}

impl User {
    /// Whether there is nothing to show.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.label.is_empty() && self.settings.is_empty() && self.sign_out.is_empty()
    }
}

/// A whole sidebar.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The sidebar's spoken name: a key of the app's words, or the words.
    pub label: String,
    /// The DOM id of the sidebar; empty for none.
    pub dom_id: &'static str,
    /// The sections, top to bottom.
    pub sections: Vec<Section>,
    /// The tools.
    pub tools: Vec<Tool>,
    /// The status slot, in order (the widget shows six at most).
    pub statuses: Vec<Status>,
    /// The Help row: a key of the app's words, or the words; empty for none.
    pub help: String,
    /// The account at the foot.
    pub user: User,
}

// ---- a tree whose sub pages all show ----

/// The most sub pages one page of a [`tree`] has: a tag keeps the sub page in its low byte.
pub const MAX_SUBS: usize = 255;

/// The tag of a page of a [`tree`] (`sub` is `None`) or of one of its sub pages, both counted from 0. Never 0, so a row
/// without a tag is no page. A sub page past [`MAX_SUBS`] is held to the last one.
#[must_use]
pub const fn page_tag(page: usize, sub: Option<usize>) -> usize {
    let low = match sub {
        None => 0,
        Some(sub) if sub >= MAX_SUBS => MAX_SUBS,
        Some(sub) => sub + 1,
    };
    (page + 1) * (MAX_SUBS + 1) + low
}

/// The page and the sub page a tag of [`page_tag`] names; `None` for any other number.
#[must_use]
pub const fn of_tag(tag: usize) -> Option<(usize, Option<usize>)> {
    let high = tag / (MAX_SUBS + 1);
    if high == 0 {
        return None;
    }
    let low = tag % (MAX_SUBS + 1);
    Some((high - 1, if low == 0 { None } else { Some(low - 1) }))
}

/// A sub page of a [`Page`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sub {
    /// What the app counts the sub page by (its place among the page's views): the number in the row's tag.
    pub number: usize,
    /// Its name, as shown.
    pub label: String,
}

/// A page of a [`tree`] with its sub pages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// The page's row: label, icon, id, glyph. Its tag, depth and selection are written by [`tree`].
    pub row: Row,
    /// The sub pages that have a row of their own, in order. A view the page's own row stands for (the first view of a
    /// page of the same name) is left out here: the page's row is the selected one while it shows.
    pub subs: Vec<Sub>,
}

/// The rows of a tree in which every sub page shows, nothing folds: each page, then its sub pages one step in. `open` is the page
/// and the number of the view the main window shows now. Expanded, the open sub page is the selected row (the page's own row
/// when no sub page has that number); as a rail (`rail`), where only the pages are buttons, the open page is.
#[must_use]
pub fn tree(pages: &[Page], open: (usize, usize), rail: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let here = index == open.0;
        let on_a_sub = page.subs.iter().take(MAX_SUBS).any(|sub| sub.number == open.1);
        rows.push(Row {
            tag: page_tag(index, None),
            depth: 0,
            selected: here && (rail || !on_a_sub),
            in_rail: true,
            ..page.row.clone()
        });
        for sub in page.subs.iter().take(MAX_SUBS) {
            let mut row = Row::sub(page_tag(index, Some(sub.number)), sub.label.as_str());
            row.selected = here && !rail && sub.number == open.1;
            if !page.row.dom_id.is_empty() {
                row.dom_id = format!("{}-{}", page.row.dom_id, sub.number);
            }
            rows.push(row);
        }
    }
    rows
}

#[cfg(test)]
#[path = "sidebar_rules_test.rs"]
mod sidebar_rules_test;
