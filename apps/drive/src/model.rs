//! What AzDrive's folder view is, as plain data: Explorer's eight layouts,
//! the groups ("Group by"), the columns of the Details layout and their
//! widths, the multi-selection with its anchor and focus (click, Ctrl+click,
//! Shift+click, the arrow keys - azul's `ListSelection`), type-ahead, and the
//! settings that persist. No window types here, so all of it is tested
//! without a window.

use std::collections::BTreeMap;

use azul::widgets::ListSelection;
use chrono::{DateTime, Datelike, Local, TimeDelta, TimeZone};
use serde::{Deserialize, Serialize};

use crate::browse::{self, Column, Entry, Sort};

// ==== Layouts ====

/// Explorer's eight ways to draw a folder (View > Layout).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewLayout {
    ExtraLargeIcons,
    LargeIcons,
    MediumIcons,
    SmallIcons,
    List,
    Details,
    Tiles,
    Content,
}

impl ViewLayout {
    pub const ALL: [ViewLayout; 8] = [
        ViewLayout::ExtraLargeIcons,
        ViewLayout::LargeIcons,
        ViewLayout::MediumIcons,
        ViewLayout::SmallIcons,
        ViewLayout::List,
        ViewLayout::Details,
        ViewLayout::Tiles,
        ViewLayout::Content,
    ];

    /// The label of the View menus and the Options (a key of the resources).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ViewLayout::ExtraLargeIcons => "azdrive-layout-extra-large-icons",
            ViewLayout::LargeIcons => "azdrive-layout-large-icons",
            ViewLayout::MediumIcons => "azdrive-layout-medium-icons",
            ViewLayout::SmallIcons => "azdrive-layout-small-icons",
            ViewLayout::List => "azdrive-layout-list",
            ViewLayout::Details => "azdrive-layout-details",
            ViewLayout::Tiles => "azdrive-layout-tiles",
            ViewLayout::Content => "azdrive-layout-content",
        }
    }

    /// The name in the settings file and on the command line.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            ViewLayout::ExtraLargeIcons => "extra_large_icons",
            ViewLayout::LargeIcons => "large_icons",
            ViewLayout::MediumIcons => "medium_icons",
            ViewLayout::SmallIcons => "small_icons",
            ViewLayout::List => "list",
            ViewLayout::Details => "details",
            ViewLayout::Tiles => "tiles",
            ViewLayout::Content => "content",
        }
    }

    /// The layout a name means (`large-icons` works too).
    #[must_use]
    pub fn from_name(name: &str) -> Option<ViewLayout> {
        let name = name.trim().to_ascii_lowercase().replace('-', "_");
        ViewLayout::ALL.into_iter().find(|l| l.name() == name)
    }

    /// The layout's icon (Material Icons).
    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            ViewLayout::ExtraLargeIcons => "photo_size_select_actual",
            ViewLayout::LargeIcons => "photo_size_select_large",
            ViewLayout::MediumIcons => "photo_size_select_small",
            ViewLayout::SmallIcons => "apps",
            ViewLayout::List => "view_list",
            ViewLayout::Details => "view_headline",
            ViewLayout::Tiles => "view_module",
            ViewLayout::Content => "view_agenda",
        }
    }

    /// Whether a picture's row or cell shows the picture itself (its thumbnail) in place of the
    /// file type's icon: every layout but Tiles, whose Tile draws its icon as a glyph. The
    /// small rows show it at their icon's size, as Finder's list does.
    #[must_use]
    pub fn shows_thumbnails(self) -> bool {
        self != ViewLayout::Tiles
    }

    /// The size of an item's icon, in px.
    #[must_use]
    pub fn icon_px(self) -> f32 {
        match self {
            ViewLayout::ExtraLargeIcons => 112.0,
            ViewLayout::LargeIcons => 72.0,
            ViewLayout::MediumIcons => 44.0,
            ViewLayout::SmallIcons | ViewLayout::List | ViewLayout::Details => 18.0,
            ViewLayout::Tiles => 40.0,
            ViewLayout::Content => 32.0,
        }
    }

    /// Whether the items wrap in rows (the arrow keys move by a row up and
    /// down); Details and Content are one item per line.
    #[must_use]
    pub fn is_grid(self) -> bool {
        !matches!(self, ViewLayout::Details | ViewLayout::Content)
    }

    /// The width of one item of a grid, in px.
    #[must_use]
    pub fn cell_width(self) -> f32 {
        match self {
            ViewLayout::ExtraLargeIcons => 168.0,
            ViewLayout::LargeIcons => 120.0,
            ViewLayout::MediumIcons => 96.0,
            ViewLayout::SmallIcons => 200.0,
            ViewLayout::List => 240.0,
            ViewLayout::Tiles => 250.0,
            ViewLayout::Details | ViewLayout::Content => 0.0,
        }
    }

    /// Items per row of a grid `width` px wide (at least one).
    #[must_use]
    pub fn columns_in(self, width: f32) -> usize {
        let cell = self.cell_width();
        if cell <= 0.0 || width <= cell {
            1
        } else {
            (width / cell).floor() as usize
        }
    }
}

// ==== Selection ====

/// The selected items (their keys) with Explorer's anchor (where a
/// Shift+click range starts) and focus (the item the keyboard is on). The
/// rules are azul's `ListSelection` over the items' keys
/// (`ListSelection::key_of`); this keeps the names it met, so the selection
/// reads back as keys, in the visible order.
#[derive(Debug, Clone)]
pub struct Selection {
    inner: ListSelection,
    /// Every name the selection met with its key: the latest visible order
    /// first, then the names met outside it.
    names: Vec<(u64, String)>,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            inner: ListSelection::create(),
            names: Vec::new(),
        }
    }
}

impl Selection {
    /// Remembers `name`; its key.
    fn learn(&mut self, name: &str) -> u64 {
        let key = ListSelection::key_of(name);
        if !self.names.iter().any(|(k, _)| *k == key) {
            self.names.push((key, name.to_string()));
        }
        key
    }

    /// Remembers `order` as the visible order; its keys.
    fn learn_order(&mut self, order: &[&str]) -> Vec<u64> {
        let named: Vec<(u64, String)> = order
            .iter()
            .map(|name| (ListSelection::key_of(*name), (*name).to_string()))
            .collect();
        let keys: Vec<u64> = named.iter().map(|(k, _)| *k).collect();
        let listed: std::collections::BTreeSet<u64> = keys.iter().copied().collect();
        let rest: Vec<(u64, String)> = self
            .names
            .drain(..)
            .filter(|(k, _)| !listed.contains(k))
            .collect();
        self.names = named;
        self.names.extend(rest);
        keys
    }

    /// The name of `key`.
    fn name_of(&self, key: u64) -> Option<&str> {
        self.names
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, name)| name.as_str())
    }

    /// The selected keys, in the visible order.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.names
            .iter()
            .filter(|(k, _)| self.inner.contains(*k))
            .map(|(_, name)| name.clone())
            .collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    #[must_use]
    pub fn contains(&self, key: &str) -> bool {
        self.inner.contains(ListSelection::key_of(key))
    }

    /// The item the keyboard is on.
    #[must_use]
    pub fn focus(&self) -> Option<&str> {
        self.inner
            .focus
            .into_option()
            .and_then(|k| self.name_of(k))
    }

    /// The one selected item, when exactly one is.
    #[must_use]
    pub fn single(&self) -> Option<&str> {
        self.inner.single().into_option().and_then(|k| self.name_of(k))
    }

    /// A plain click: only `key`, which is the new anchor and focus.
    pub fn click(&mut self, key: &str) {
        let k = self.learn(key);
        self.inner.click(k);
    }

    /// Ctrl+click: `key` in or out; it is the new anchor and focus.
    pub fn toggle(&mut self, key: &str) {
        let k = self.learn(key);
        self.inner.toggle(k);
    }

    /// Shift+click: the items from the anchor to `key`, nothing else; the
    /// anchor stays.
    pub fn extend(&mut self, key: &str, order: &[&str]) {
        let keys = self.learn_order(order);
        let k = self.learn(key);
        self.inner.extend_in(keys, k);
    }

    /// Ctrl+Shift+click: the items from the anchor to `key` added.
    pub fn add_range(&mut self, key: &str, order: &[&str]) {
        let keys = self.learn_order(order);
        let k = self.learn(key);
        self.inner.add_range_in(keys, k);
    }

    /// Select all.
    pub fn select_all(&mut self, order: &[&str]) {
        let keys = self.learn_order(order);
        self.inner.select_all_in(keys);
    }

    /// Select none (the focus stays).
    pub fn clear(&mut self) {
        self.inner.clear();
    }

    /// Invert selection.
    pub fn invert(&mut self, order: &[&str]) {
        let keys = self.learn_order(order);
        self.inner.invert_in(keys);
    }

    /// Keeps only the items still listed (after a listing or a search).
    pub fn retain(&mut self, order: &[&str]) {
        let keys = self.learn_order(order);
        self.inner.retain_in(keys);
    }

    /// Selects exactly `keys` (what a paste or a new folder made), the last
    /// one focused.
    pub fn set(&mut self, keys: Vec<String>) {
        let picked: Vec<u64> = keys.iter().map(|name| self.learn(name)).collect();
        self.inner.select_keys(picked);
    }

    /// An arrow key: the focus moves `delta` items in `order` (clamped);
    /// `extend` (Shift) selects from the anchor to it, `keep` (Ctrl) moves
    /// only the focus, otherwise the focused item is the selection. With
    /// nothing focused the first item (the last, going back) is the target.
    /// Returns the focused key.
    pub fn step(
        &mut self,
        order: &[&str],
        delta: isize,
        extend: bool,
        keep: bool,
    ) -> Option<String> {
        let keys = self.learn_order(order);
        // with nothing focused Home and End (`keys::Step::delta`: half of all numbers) still go to their end, not to the other one
        let far = delta.unsigned_abs() >= isize::MAX.unsigned_abs() / 2;
        let delta = if far && self.inner.focus.into_option().is_none() { delta.saturating_neg() } else { delta };
        let focused = self
            .inner
            .step_in(keys, delta as i64, extend, keep)
            .into_option()?;
        self.name_of(focused).map(str::to_string)
    }

    /// Ctrl+Space: the focused item in or out of the selection.
    pub fn toggle_focused(&mut self) {
        self.inner.toggle_focused();
    }

    /// The selection as POSITIONS in `order` (the visible order) - what a list keyed by the
    /// item's index shows (azul's IconGrid): the selected positions, the anchor's and the focus'.
    #[must_use]
    pub fn positions(&self, order: &[&str]) -> ListSelection {
        let position = |key: u64| {
            order
                .iter()
                .position(|name| ListSelection::key_of(*name) == key)
                .map(|i| i as u64)
        };
        let picked: Vec<u64> = order
            .iter()
            .enumerate()
            .filter(|(_, name)| self.contains(name))
            .map(|(i, _)| i as u64)
            .collect();
        let mut out = ListSelection::create();
        out.select_keys(picked);
        out.anchor = self.inner.anchor.into_option().and_then(&position).into();
        out.focus = self.inner.focus.into_option().and_then(&position).into();
        out
    }

    /// Takes over what a list keyed by the item's index reports (azul's IconGrid): `picked`'s
    /// keys, anchor and focus are positions in `order` (the visible order).
    pub fn adopt(&mut self, order: &[&str], picked: &ListSelection) {
        let keys = self.learn_order(order);
        let at = |i: u64| usize::try_from(i).ok().and_then(|i| keys.get(i).copied());
        let chosen: Vec<u64> = picked.keys.as_slice().iter().filter_map(|i| at(*i)).collect();
        self.inner.select_keys(chosen);
        self.inner.anchor = picked.anchor.into_option().and_then(&at).into();
        self.inner.focus = picked.focus.into_option().and_then(&at).into();
    }
}

// ==== Type-ahead ====

/// The letters typed in a row: a pause starts a new search.
#[derive(Debug, Clone, Default)]
pub struct TypeAhead {
    buffer: String,
    last_ms: u64,
}

impl TypeAhead {
    /// A pause longer than this starts a new search.
    pub const RESET_MS: u64 = 800;

    /// Adds `c` typed at `now_ms`; returns what to search for.
    pub fn push(&mut self, c: char, now_ms: u64) -> String {
        if self.buffer.is_empty() || now_ms.saturating_sub(self.last_ms) > Self::RESET_MS {
            self.buffer.clear();
        }
        self.buffer.extend(c.to_lowercase());
        self.last_ms = now_ms;
        self.buffer.clone()
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
    }
}

/// The item type-ahead lands on: the first name starting with `query` from
/// the current item on (wrapping); one letter typed again and again moves
/// to the NEXT name starting with it. Case does not matter.
#[must_use]
pub fn type_ahead_match(names: &[&str], query: &str, current: Option<usize>) -> Option<usize> {
    let query = query.to_lowercase();
    let first = query.chars().next()?;
    let n = names.len();
    if n == 0 {
        return None;
    }
    let repeated = query.chars().all(|c| c == first);
    let (needle, start) = if repeated {
        (first.to_string(), current.map_or(0, |c| c + 1))
    } else {
        (query, current.unwrap_or(0))
    };
    (0..n)
        .map(|i| (start + i) % n)
        .find(|&i| names[i].to_lowercase().starts_with(&needle))
}

// ==== Groups ====

/// View > Group by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GroupBy {
    #[default]
    None,
    Name,
    Type,
    Size,
    Modified,
}

impl GroupBy {
    pub const ALL: [GroupBy; 5] = [
        GroupBy::None,
        GroupBy::Name,
        GroupBy::Type,
        GroupBy::Size,
        GroupBy::Modified,
    ];

    /// The choice's words (a key of the resources).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            GroupBy::None => "azdrive-group-by-none",
            GroupBy::Name => "azdrive-group-by-name",
            GroupBy::Type => "azdrive-group-by-type",
            GroupBy::Size => "azdrive-group-by-size",
            GroupBy::Modified => "azdrive-group-by-modified",
        }
    }

    /// The choice's English name, for the stdout marker (`AZDRIVE_GROUP Name`).
    #[must_use]
    pub fn english(self) -> &'static str {
        match self {
            GroupBy::None => "(None)",
            GroupBy::Name => "Name",
            GroupBy::Type => "Type",
            GroupBy::Size => "Size",
            GroupBy::Modified => "Date modified",
        }
    }

    /// The group of `entry` - its place among the groups and its header (a key of the
    /// resources, or a Type's words) - `now` (seconds since 1970) in the local zone for the date
    /// groups.
    #[must_use]
    pub fn group(self, entry: &Entry, now: i64) -> (u32, String) {
        match self {
            GroupBy::None => (0, String::new()),
            GroupBy::Name => {
                let first = entry
                    .name
                    .chars()
                    .next()
                    .map(|c| c.to_ascii_uppercase())
                    .unwrap_or(' ');
                let (order, label) = match first {
                    '0'..='9' => (0, "0 - 9"),
                    'A'..='H' => (1, "A - H"),
                    'I'..='P' => (2, "I - P"),
                    'Q'..='Z' => (3, "Q - Z"),
                    _ => (4, "azdrive-group-other"),
                };
                (order, label.to_string())
            }
            GroupBy::Type if entry.is_folder => (0, entry.kind()),
            GroupBy::Type => (1, entry.kind()),
            GroupBy::Size if entry.is_folder => (0, String::from("azdrive-group-folders")),
            GroupBy::Size => {
                const KB: u64 = 1024;
                const MB: u64 = 1024 * KB;
                const GB: u64 = 1024 * MB;
                let (order, label) = match entry.size {
                    None => (8, "azdrive-group-size-unspecified"),
                    Some(0) => (1, "azdrive-refine-size-empty"),
                    Some(s) if s < 16 * KB => (2, "azdrive-refine-size-tiny"),
                    Some(s) if s < MB => (3, "azdrive-refine-size-small"),
                    Some(s) if s < 128 * MB => (4, "azdrive-refine-size-medium"),
                    Some(s) if s < GB => (5, "azdrive-refine-size-large"),
                    Some(s) if s < 4 * GB => (6, "azdrive-refine-size-huge"),
                    Some(_) => (7, "azdrive-refine-size-gigantic"),
                };
                (order, label.to_string())
            }
            GroupBy::Modified => {
                let now = Local
                    .timestamp_opt(now, 0)
                    .single()
                    .unwrap_or_else(Local::now);
                let (order, label) = date_group(entry.modified, &now);
                (order, label.to_string())
            }
        }
    }
}

/// Explorer's date groups, relative to `now`'s day in `now`'s zone: Today,
/// Yesterday, Earlier this week (weeks start on Monday), Last week, Earlier
/// this month, Last month, Earlier this year, A long time ago (their keys).
#[must_use]
pub fn date_group<Tz: TimeZone>(unix: Option<u64>, now: &DateTime<Tz>) -> (u32, &'static str) {
    const UNKNOWN: (u32, &str) = (8, "azdrive-group-date-unknown");
    let Some(secs) = unix.and_then(|s| i64::try_from(s).ok()) else {
        return UNKNOWN;
    };
    let Some(then) = now.timezone().timestamp_opt(secs, 0).single() else {
        return UNKNOWN;
    };
    let today = now.date_naive();
    let day = then.date_naive();
    if day >= today {
        return (0, "azdrive-group-date-today");
    }
    if (today - day).num_days() == 1 {
        return (1, "azdrive-group-date-yesterday");
    }
    let week_start = today - TimeDelta::days(i64::from(today.weekday().num_days_from_monday()));
    if day >= week_start {
        return (2, "azdrive-group-date-earlier-this-week");
    }
    if day >= week_start - TimeDelta::days(7) {
        return (3, "azdrive-group-date-last-week");
    }
    if day.year() == today.year() && day.month() == today.month() {
        return (4, "azdrive-group-date-earlier-this-month");
    }
    let (last_year, last_month) = if today.month() == 1 {
        (today.year() - 1, 12)
    } else {
        (today.year(), today.month() - 1)
    };
    if day.year() == last_year && day.month() == last_month {
        return (5, "azdrive-group-date-last-month");
    }
    if day.year() == today.year() {
        return (6, "azdrive-group-date-earlier-this-year");
    }
    (7, "azdrive-group-date-long-ago")
}

/// One group of the view: its header and its items in the sorted order.
#[derive(Debug, Clone)]
pub struct Group<'a> {
    pub label: String,
    pub entries: Vec<&'a Entry>,
}

/// The items in groups, in the groups' order; inside a group the items keep
/// the order they came in (the sort). `GroupBy::None` is one group without
/// a header; no items, no groups.
#[must_use]
pub fn group_entries<'a>(entries: &[&'a Entry], by: GroupBy, now: i64) -> Vec<Group<'a>> {
    if entries.is_empty() {
        return Vec::new();
    }
    if by == GroupBy::None {
        return vec![Group {
            label: String::new(),
            entries: entries.to_vec(),
        }];
    }
    let mut groups: Vec<(u32, String, Vec<&'a Entry>)> = Vec::new();
    for &entry in entries {
        let (order, label) = by.group(entry, now);
        match groups.iter_mut().find(|g| g.1 == label) {
            Some(group) => group.2.push(entry),
            None => groups.push((order, label, vec![entry])),
        }
    }
    groups.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    groups
        .into_iter()
        .map(|(_, label, entries)| Group { label, entries })
        .collect()
}

// ==== Columns ====

/// A visible column of the Details layout and its width.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColumnWidth {
    pub column: Column,
    pub width: f32,
}

/// The Details layout's columns, in order, with their widths.
///
/// Read from a settings file, the layout that is exactly the earlier default ([`EXPLORER_COLUMNS`]
/// at their default widths) is the default of today ([`DEFAULT_COLUMNS`]): that file only ever
/// held the default, nobody chose the Type column. Any other layout is kept as it is, so a Type
/// column the user brought back (it stands at the end) stays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredColumns")]
pub struct ColumnLayout {
    pub columns: Vec<ColumnWidth>,
}

/// What a settings file holds of a [`ColumnLayout`], before the earlier default is told from a
/// layout somebody chose.
#[derive(Deserialize)]
struct StoredColumns {
    columns: Vec<ColumnWidth>,
}

impl From<StoredColumns> for ColumnLayout {
    fn from(stored: StoredColumns) -> Self {
        let layout = ColumnLayout {
            columns: stored.columns,
        };
        if layout.is_earlier_default() {
            ColumnLayout::default()
        } else {
            layout
        }
    }
}

/// The columns of a window nobody has changed: Name, Date modified and Size. The Type column is
/// off: the icon says the kind, the name keeps its extension and Properties says the kind in
/// words. "Add columns" (the View tab) brings it back.
pub static DEFAULT_COLUMNS: [Column; 3] = [Column::Name, Column::Modified, Column::Size];

/// Explorer's four columns: what the default showed until the Type column went off, and what "Sort
/// by" offers whichever columns are shown.
pub static EXPLORER_COLUMNS: [Column; 4] =
    [Column::Name, Column::Modified, Column::Type, Column::Size];

/// A column's width before anyone resized it.
#[must_use]
pub fn default_width(column: Column) -> f32 {
    match column {
        Column::Name => 280.0,
        Column::Modified => 150.0,
        Column::Type => 150.0,
        Column::Size => 90.0,
        Column::Path => 220.0,
        Column::Tag => 220.0,
    }
}

/// The width of each column in a list that is `room` wide. When the columns do not fit, those that nobody has resized give way, so that
/// the last one (Size) is not cut: on a phone the date and the size to what their short forms take, then the name to what is left.
#[must_use]
pub fn fitted(columns: &[ColumnWidth], room: f32, phone: bool) -> Vec<f32> {
    const NAME_LEAST: f32 = 140.0;
    let mut widths: Vec<f32> = columns.iter().map(|c| c.width).collect();
    let all = |widths: &[f32]| widths.iter().map(|width| width + 8.0).sum::<f32>();
    let free = |c: &ColumnWidth| (c.width - default_width(c.column)).abs() < 0.5;
    if phone && all(&widths) > room {
        for (width, c) in widths.iter_mut().zip(columns).filter(|(_, c)| free(c)) {
            match c.column {
                Column::Modified => *width = 104.0,
                Column::Size => *width = 72.0,
                _ => {}
            }
        }
    }
    let over = all(&widths) - room;
    if over > 0.0 {
        if let Some((width, _)) = widths.iter_mut().zip(columns).find(|(_, c)| c.column == Column::Name && free(c)) {
            *width = (*width - over).max(NAME_LEAST);
        }
    }
    widths
}

impl ColumnLayout {
    /// The columns of `shown`, each at its default width.
    fn of_default_widths(shown: &[Column]) -> Self {
        ColumnLayout {
            columns: shown
                .iter()
                .map(|&column| ColumnWidth {
                    column,
                    width: default_width(column),
                })
                .collect(),
        }
    }

    /// Whether this is the layout the default was before the Type column went off: those four
    /// columns, in that order, every one at its default width.
    #[must_use]
    pub fn is_earlier_default(&self) -> bool {
        self.columns.len() == EXPLORER_COLUMNS.len()
            && self
                .columns
                .iter()
                .zip(EXPLORER_COLUMNS.iter())
                .all(|(c, &column)| {
                    c.column == column && (c.width - default_width(column)).abs() < 0.5
                })
    }
}

impl Default for ColumnLayout {
    fn default() -> Self {
        ColumnLayout::of_default_widths(&DEFAULT_COLUMNS)
    }
}

/// What a cell of the Details layout says. The Date modified cell is the short date
/// ([`browse::short_modified`]) as of `now` (the window's, seconds since 1970); the full stamp is its tooltip's.
#[must_use]
pub fn cell_text(entry: &Entry, column: Column, show_extensions: bool, now: i64) -> String {
    match column {
        Column::Name => entry.display_name(show_extensions),
        Column::Modified => browse::short_modified(entry.modified, now, &Local),
        Column::Type => entry.kind(),
        Column::Size => browse::format_size(entry.size),
        Column::Path => entry.key.clone(),
        Column::Tag => entry.etag.clone().unwrap_or_default(),
    }
}

impl ColumnLayout {
    /// No column gets narrower than this.
    pub const MIN_WIDTH: f32 = 40.0;
    /// "Size all columns to fit" never makes one wider than this.
    pub const MAX_FIT_WIDTH: f32 = 640.0;

    #[must_use]
    pub fn visible(&self) -> Vec<Column> {
        self.columns.iter().map(|c| c.column).collect()
    }

    #[must_use]
    pub fn is_visible(&self, column: Column) -> bool {
        self.columns.iter().any(|c| c.column == column)
    }

    #[must_use]
    pub fn width(&self, column: Column) -> f32 {
        self.columns
            .iter()
            .find(|c| c.column == column)
            .map_or_else(|| default_width(column), |c| c.width)
    }

    /// The sum of the visible columns' widths.
    #[must_use]
    pub fn total_width(&self) -> f32 {
        self.columns.iter().map(|c| c.width).sum()
    }

    /// "Add columns": shows a hidden column (at the end) or hides a shown
    /// one; Name always stays.
    pub fn toggle(&mut self, column: Column) {
        if column == Column::Name {
            return;
        }
        if self.is_visible(column) {
            self.columns.retain(|c| c.column != column);
        } else {
            self.columns.push(ColumnWidth {
                column,
                width: default_width(column),
            });
        }
    }

    /// A header's edge was dragged: the column's new width.
    pub fn resize(&mut self, column: Column, width: f32) {
        if let Some(c) = self.columns.iter_mut().find(|c| c.column == column) {
            c.width = width.max(Self::MIN_WIDTH);
        }
    }

    /// "Size all columns to fit": every column as wide as its widest text
    /// (the header's too), the dates as of `now`.
    pub fn fit(&mut self, entries: &[&Entry], show_extensions: bool, now: i64) {
        const CHAR_PX: f32 = 7.0;
        const PADDING_PX: f32 = 24.0;
        const ICON_PX: f32 = 24.0;
        for c in &mut self.columns {
            let longest = entries
                .iter()
                .map(|e| cell_text(e, c.column, show_extensions, now).chars().count())
                .max()
                .unwrap_or(0)
                .max(azul_appkit::l10n::t_label(c.column.label()).chars().count());
            let icon = if c.column == Column::Name {
                ICON_PX
            } else {
                0.0
            };
            c.width = (longest as f32 * CHAR_PX + PADDING_PX + icon)
                .clamp(Self::MIN_WIDTH, Self::MAX_FIT_WIDTH);
        }
    }
}

// ==== Density ====

/// How tight the lists are: the folder view's rows and the navigation pane's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Comfortable,
}

/// The height of a row of the folder view where a finger is the pointer (a phone), px: a touch target,
/// whatever density the user chose for the pointer of a desktop.
pub const TOUCH_ROW_PX: f32 = 48.0;

/// How tall one line of text is at the default text size, px: what a box that holds a line of text
/// grows by for every step the user's text size is above the default (the engine scales the text, a
/// box sized in px keeps its size, so the lists of fixed lines grow their lines themselves).
pub const TEXT_LINE_PX: f32 = 17.5;

/// The text scale the boxes follow, at most: the engine reads a scale up to 4.0, and a list whose
/// lines are four times as tall shows next to no line. A larger scale is read as this one.
pub const MAX_BOX_SCALE: f32 = 3.0;

/// The text scale as the boxes read it: the system's, within 1.0 (a smaller text keeps its lines) and
/// [`MAX_BOX_SCALE`]; a number that is no scale is the default.
#[must_use]
pub fn box_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(1.0, MAX_BOX_SCALE)
    } else {
        1.0
    }
}

/// `base` px, the height of a box that holds `lines` lines of text at the default text size, grown
/// for the user's text scale `scale`: the text of the box is `scale` times as tall, its padding is
/// the same.
#[must_use]
pub fn grown(base: f32, lines: f32, scale: f32) -> f32 {
    grown_by(base, lines * TEXT_LINE_PX, scale)
}

/// `base` px grown for the text scale `scale` by `per_step` px for every step above 1.0: what a box holds when it
/// stacks glyphs and text of fixed px sizes (the engine scales every px font size once, an icon glyph's too, a box in
/// px stays), as a row of an icon over a line of text: `per_step` is what those sizes add together.
#[must_use]
pub fn grown_by(base: f32, per_step: f32, scale: f32) -> f32 {
    base + (box_scale(scale) - 1.0) * per_step
}

impl Density {
    /// The height of a row of the folder view (Details, List, Small icons), px.
    #[must_use]
    pub fn row_px(self) -> f32 {
        match self {
            Density::Compact => 21.0,
            Density::Normal => 25.0,
            Density::Comfortable => 31.0,
        }
    }

    /// [`Self::row_px`] grown for the text scale `scale` ([`grown`]), or - where `touch` says a finger
    /// points - at least [`TOUCH_ROW_PX`] (a touch target that the text may outgrow).
    #[must_use]
    pub fn row_px_for(self, touch: bool, scale: f32) -> f32 {
        let row = grown(self.row_px(), 1.0, scale);
        if touch {
            row.max(TOUCH_ROW_PX)
        } else {
            row
        }
    }

    /// The height of a row of the navigation pane, px.
    #[must_use]
    pub fn nav_row_px(self) -> f32 {
        match self {
            Density::Compact => 22.0,
            Density::Normal => 25.0,
            Density::Comfortable => 30.0,
        }
    }
}

/// What the left sidebar shows: the whole list (`Expanded`), the icon rail every app starts as
/// (`Rail`) or the 16 px handle (`Handle`). The Sidebar widget asks for a state with its toggle,
/// its handle and a click on a pushed-aside view; the window keeps the answer here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SidebarMode {
    Expanded,
    #[default]
    Rail,
    Handle,
}

/// The widest a preview pane is kept (px): a size read from the settings file beyond it is
/// brought back to it (the widget keeps the pane inside its window besides).
pub const PREVIEW_SIZE_MAX: f32 = 4_000.0;

/// `size` as a preview pane's size: 0 (the widget's default) for a number that is not one, a
/// negative one or none; the largest a pane is kept at for one beyond it.
#[must_use]
pub fn clamped_preview_size(size: f32) -> f32 {
    if !size.is_finite() || size < 0.0 {
        0.0
    } else {
        size.min(PREVIEW_SIZE_MAX)
    }
}

// ==== Settings ====

/// A pinned folder of Quick access.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pinned {
    pub drive: String,
    pub prefix: String,
    /// What Quick access calls it (the folder's name, or the drive's).
    pub name: String,
}

/// What the pane beside the files shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneShows {
    /// The file itself.
    Preview,
    /// Its size, its dates, its place.
    Details,
}

/// When the pane beside the files is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneWhen {
    /// It comes for one selected item that it can show, and goes again (`pane`).
    Auto,
    Always,
    Off,
}

impl PaneWhen {
    pub const ALL: [PaneWhen; 3] = [PaneWhen::Auto, PaneWhen::Always, PaneWhen::Off];

    /// The key of its words.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            PaneWhen::Auto => "azdrive-pane-auto",
            PaneWhen::Always => "azdrive-pane-always",
            PaneWhen::Off => "azdrive-pane-off",
        }
    }
}

/// Where a new window opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartPlace {
    QuickAccess,
    ThisPc,
}

/// The page of Azlin that opens links (`libs/link-page`). It has a host of its own: it shows files of strangers, so
/// nothing else may be kept for its address.
pub const LINK_PAGE: &str = "https://open.azlin.io/";

/// What AzDrive remembers between runs (`<config dir>/azul-drive/settings.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub layout: ViewLayout,
    pub group_by: GroupBy,
    pub sort: Sort,
    pub show_hidden: bool,
    pub show_extensions: bool,
    pub item_checkboxes: bool,
    /// The left sidebar's state; it starts as the rail, as every app does.
    pub sidebar: SidebarMode,
    /// What the pane beside the files shows, and when it is there.
    pub pane_shows: PaneShows,
    pub pane_when: PaneWhen,
    /// The preview pane's width at the window's right (px; 0: the widget's default) and its
    /// height at a phone's foot, as the user last dragged them.
    pub preview_width: f32,
    pub preview_height: f32,
    pub columns: ColumnLayout,
    pub pinned: Vec<Pinned>,
    /// Ask before a delete that cannot be undone (a cloud drive, Shift+Delete).
    pub confirm_delete: bool,
    pub start: StartPlace,
    /// The search box reads the files' contents too, after their names (the Search tab's
    /// "File contents"; a folder on this computer only).
    pub search_contents: bool,
    /// The search passes over the files .gitignore and .ignore files name (the Search tab's
    /// "Skip ignored files").
    pub search_ignore_files: bool,
    /// The search box searches every folder below the open one (the Search tab's "All
    /// subfolders"); `false`: the folder's own items ("Current folder").
    pub search_subfolders: bool,
    /// The drives whose full-text index is kept (the Search tab's "Index this drive"), by id.
    pub indexed_drives: Vec<String>,
    /// The Search tab's saved searches, in the order they were saved.
    pub saved_searches: Vec<crate::find::SavedSearch>,
    /// "Index files in the cloud": a cloud drive's index downloads the files that are not on
    /// this computer (each within the cap), reads them and drops them again; off, it reads the
    /// local copies only.
    pub index_cloud_files: bool,
    /// The largest file "Index files in the cloud" downloads (MB).
    pub index_download_cap_mb: u64,
    /// The drives that sync with a folder on this computer, each with its settings
    /// (auto-download, local copies, the size cap, paused): Options > Drives > Sync.
    pub synced: Vec<azcloud_kit::sync::session::SyncSetup>,
    /// Each encrypted drive's recovery (the code's checks, the drills, the trusted contacts)
    /// and the shares this computer holds for others.
    pub recovery: crate::recovery_health::RecoverySettings,
    /// What the search box searches: the open folder, its drive (the default) or every drive.
    pub search_scope: crate::find::SearchScope,
    /// The searches run last, newest first (`find::remember_search`): the empty search view's
    /// chips.
    pub recent_searches: Vec<String>,
    /// The rows' heights of the folder view and the navigation pane.
    pub density: Density,
    /// The country of residence the buyer declared in Buy storage (ISO alpha-2): its first
    /// question is not asked again. Kept on this computer only; it leaves it in a checkout
    /// alone (the VAT country).
    pub residence_country: Option<String>,
    /// The page that opens the links of an encrypted drive (`links`): whoever runs a server can have one of
    /// their own.
    pub link_page: String,
    /// The folders that answered an offer with "Not now", the newest first (`offers`).
    pub not_now: Vec<crate::offers::NotNow>,
    /// For each drive of a space: the last time this computer left its history that the person has read about, in seconds since 1970
    /// (`space_state`).
    pub left_seen: BTreeMap<String, u64>,
    /// The storages that this computer has used: the short form of the root key, and the name of the one who runs it. Another storage may
    /// not call itself by one of these names (`storage_page`).
    pub storages: BTreeMap<String, String>,
}

/// The settings file is a document several windows (processes) change: it is saved by merging
/// ([`azul_storage::docs::Doc::save_merged`]), never by writing the whole snapshot a window read
/// at its start (AZ-U7).
impl azul_storage::docs::Document for Settings {}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            layout: ViewLayout::Details,
            group_by: GroupBy::None,
            sort: Sort::default(),
            show_hidden: false,
            show_extensions: true,
            item_checkboxes: false,
            sidebar: SidebarMode::Rail,
            pane_shows: PaneShows::Preview,
            pane_when: PaneWhen::Auto,
            preview_width: 0.0,
            preview_height: 0.0,
            columns: ColumnLayout::default(),
            pinned: Vec::new(),
            confirm_delete: true,
            start: StartPlace::ThisPc,
            search_contents: true,
            search_ignore_files: true,
            search_subfolders: true,
            indexed_drives: Vec::new(),
            saved_searches: Vec::new(),
            index_cloud_files: false,
            index_download_cap_mb: 25,
            synced: Vec::new(),
            recovery: crate::recovery_health::RecoverySettings::default(),
            search_scope: crate::find::SearchScope::Drive,
            recent_searches: Vec::new(),
            density: Density::Normal,
            residence_country: None,
            link_page: String::from(LINK_PAGE),
            not_now: Vec::new(),
            left_seen: BTreeMap::new(),
            storages: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// Whether the navigation pane (the expanded sidebar) shows.
    #[must_use]
    pub fn navigation_pane(&self) -> bool {
        self.sidebar == SidebarMode::Expanded
    }

    /// The View tab's Navigation pane: the expanded sidebar closes to the rail, anything else
    /// opens it.
    pub fn toggle_navigation_pane(&mut self) {
        self.sidebar = if self.navigation_pane() {
            SidebarMode::Rail
        } else {
            SidebarMode::Expanded
        };
    }

    /// The largest file a cloud drive's index downloads (bytes, at least 1 MB); `None` while
    /// "Index files in the cloud" is off.
    #[must_use]
    pub fn download_cap(&self) -> Option<u64> {
        const MB: u64 = 1024 * 1024;
        self.index_cloud_files
            .then(|| self.index_download_cap_mb.max(1).saturating_mul(MB))
    }

    /// The settings file's text.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The settings a file says; what it leaves out (or a broken file) keeps
    /// the defaults.
    #[must_use]
    pub fn from_json(text: &str) -> Settings {
        serde_json::from_str(text).unwrap_or_default()
    }

    /// The settings a file says, `None` when it is no settings file at all (cut off, damaged):
    /// the caller falls back to the last good copy rather than to the defaults.
    #[must_use]
    pub fn parse(text: &str) -> Option<Settings> {
        serde_json::from_str(text).ok()
    }

    /// Whether `drive` / `prefix` is pinned to Quick access.
    #[must_use]
    pub fn is_pinned(&self, drive: &str, prefix: &str) -> bool {
        self.pinned
            .iter()
            .any(|p| p.drive == drive && p.prefix == prefix)
    }

    /// The records of a removed drive go with it: its pinned folders, its saved searches, its place
    /// among the indexed drives, its sync pairing - and, when its keys are gone with it
    /// (`keys_gone`), its recovery state (the code's checks, the drills, the trusted contacts, the
    /// further codes). A drive whose keys stayed keeps its recovery state: it is what the proof of
    /// the next removal is made from.
    pub fn forget_drive(&mut self, drive: &str, keys_gone: bool) {
        self.pinned.retain(|p| p.drive != drive);
        self.saved_searches.retain(|search| search.drive != drive);
        self.indexed_drives.retain(|d| d != drive);
        self.synced.retain(|p| p.drive_id != drive);
        self.left_seen.remove(drive);
        if keys_gone {
            self.recovery.drives.retain(|r| r.drive_id != drive);
        }
    }
}

#[cfg(test)]
#[path = "model_columns_test.rs"]
mod model_columns_test;

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, TimeZone};

    use super::*;
    use crate::browse::{Column, Entry, Sort};

    fn file(name: &str, size: u64, modified: u64) -> Entry {
        Entry {
            key: format!("f/{name}"),
            name: name.to_string(),
            is_folder: false,
            size: Some(size),
            modified: Some(modified),
            etag: None,
            known: true,
        }
    }

    fn folder(name: &str) -> Entry {
        Entry {
            key: format!("f/{name}/"),
            name: name.to_string(),
            is_folder: true,
            size: None,
            modified: None,
            etag: None,
            known: true,
        }
    }

    fn keys(order: &[&str]) -> Vec<String> {
        order.iter().map(|s| s.to_string()).collect()
    }

    const ORDER: [&str; 5] = ["a", "b", "c", "d", "e"];

    /// LANE-AZ-2: the settings' records of a removed drive go with it - its pinned folders, its
    /// saved searches, its place among the indexed drives, its pairing - and its recovery state
    /// only when its keys went too; a drive whose keys stayed keeps what the next removal's proof
    /// is made from. Another drive's records stay.
    #[test]
    fn lane_az_2_the_settings_forget_a_removed_drive_and_keep_the_recovery_state_of_kept_keys() {
        use crate::{find::SavedSearch, recovery_health::RecoveryState};
        let (gone, other) = ("d_gone", "d_other");
        let mut settings = Settings::default();
        for drive in [gone, other] {
            settings.pinned.push(Pinned {
                drive: drive.to_string(),
                prefix: String::new(),
                name: String::from("a folder"),
            });
            settings.saved_searches.push(SavedSearch {
                name: format!("searches of {drive}"),
                drive: drive.to_string(),
                ..SavedSearch::default()
            });
            settings.indexed_drives.push(drive.to_string());
            settings
                .synced
                .push(azcloud_kit::sync::session::SyncSetup::new(
                    drive,
                    "",
                    std::path::Path::new("/tmp/synced"),
                ));
            settings.recovery.drives.push(RecoveryState::new(drive));
        }

        let mut kept = settings.clone();
        kept.forget_drive(gone, false);
        assert_eq!(kept.pinned.len(), 1);
        assert_eq!(kept.saved_searches.len(), 1);
        assert_eq!(kept.saved_searches[0].drive, other);
        assert_eq!(kept.indexed_drives, [other]);
        assert_eq!(kept.synced.len(), 1);
        assert_eq!(
            kept.recovery.drives.len(),
            2,
            "the keys stayed: so does their state"
        );

        settings.forget_drive(gone, true);
        assert_eq!(settings.pinned.len(), 1);
        assert_eq!(settings.pinned[0].drive, other);
        assert_eq!(settings.recovery.drives.len(), 1);
        assert_eq!(settings.recovery.drives[0].drive_id, other);
    }

    #[test]
    fn explorer_has_eight_layouts_and_each_reads_back_from_its_name() {
        assert_eq!(ViewLayout::ALL.len(), 8);
        let labels: Vec<&str> = ViewLayout::ALL.iter().map(|l| l.label()).collect();
        assert_eq!(
            labels,
            vec![
                "azdrive-layout-extra-large-icons",
                "azdrive-layout-large-icons",
                "azdrive-layout-medium-icons",
                "azdrive-layout-small-icons",
                "azdrive-layout-list",
                "azdrive-layout-details",
                "azdrive-layout-tiles",
                "azdrive-layout-content"
            ]
        );
        for layout in ViewLayout::ALL {
            assert_eq!(ViewLayout::from_name(layout.name()), Some(layout));
        }
        assert_eq!(ViewLayout::from_name("nonsense"), None);
        assert!(ViewLayout::ExtraLargeIcons.icon_px() > ViewLayout::LargeIcons.icon_px());
        assert!(ViewLayout::LargeIcons.icon_px() > ViewLayout::MediumIcons.icon_px());
        assert!(ViewLayout::MediumIcons.icon_px() > ViewLayout::SmallIcons.icon_px());
        assert!(ViewLayout::LargeIcons.is_grid() && ViewLayout::Tiles.is_grid());
        assert!(!ViewLayout::Details.is_grid() && !ViewLayout::Content.is_grid());
    }

    #[test]
    fn a_plain_click_selects_one_item_and_moves_the_anchor() {
        let mut sel = Selection::default();
        sel.click("b");
        assert_eq!(sel.keys(), keys(&["b"]).as_slice());
        assert_eq!(sel.focus(), Some("b"));
        sel.click("d");
        assert_eq!(sel.keys(), keys(&["d"]).as_slice());
        assert_eq!(sel.single(), Some("d"));
    }

    #[test]
    fn ctrl_click_toggles_and_shift_click_selects_the_range_from_the_anchor() {
        let mut sel = Selection::default();
        sel.click("b");
        sel.toggle("d");
        assert_eq!(sel.keys(), keys(&["b", "d"]).as_slice());
        assert_eq!(sel.single(), None);
        sel.toggle("b");
        assert_eq!(sel.keys(), keys(&["d"]).as_slice());
        // The anchor is the last Ctrl+clicked item, b - also when the click
        // took it out (Explorer). Shift+click on a selects a..b.
        sel.extend("a", &ORDER);
        assert_eq!(sel.keys(), keys(&["a", "b"]).as_slice());
        // A second Shift+click re-ranges from the same anchor.
        sel.extend("e", &ORDER);
        assert_eq!(sel.keys(), keys(&["b", "c", "d", "e"]).as_slice());
        // Ctrl+Shift+click adds the range to what is selected.
        sel.click("a");
        sel.add_range("b", &ORDER);
        sel.toggle("e");
        // The Ctrl+click on e made e the anchor: the range is d..e.
        sel.add_range("d", &ORDER);
        assert_eq!(sel.keys(), keys(&["a", "b", "d", "e"]).as_slice());
    }

    #[test]
    fn select_all_none_and_invert_work_over_the_visible_order() {
        let mut sel = Selection::default();
        sel.select_all(&ORDER);
        assert_eq!(sel.len(), 5);
        sel.clear();
        assert!(sel.is_empty());
        sel.click("b");
        sel.toggle("c");
        sel.invert(&ORDER);
        assert_eq!(sel.keys(), keys(&["a", "d", "e"]).as_slice());
        // Items that left the listing leave the selection.
        sel.retain(&["a", "e"]);
        assert_eq!(sel.keys(), keys(&["a", "e"]).as_slice());
    }

    #[test]
    fn the_arrow_keys_move_the_focus_and_shift_extends_ctrl_only_moves() {
        let mut sel = Selection::default();
        // Nothing focused: the first step lands on the first item.
        assert_eq!(sel.step(&ORDER, 1, false, false), Some("a".to_string()));
        assert_eq!(sel.keys(), keys(&["a"]).as_slice());
        sel.step(&ORDER, 1, false, false);
        assert_eq!(sel.keys(), keys(&["b"]).as_slice());
        sel.step(&ORDER, 2, true, false);
        assert_eq!(sel.keys(), keys(&["b", "c", "d"]).as_slice());
        // Ctrl moves the focus without touching the selection.
        sel.step(&ORDER, 1, false, true);
        assert_eq!(sel.focus(), Some("e"));
        assert_eq!(sel.keys(), keys(&["b", "c", "d"]).as_slice());
        // Clamped at the ends (Home / End are big steps).
        sel.step(&ORDER, isize::MIN / 2, false, false);
        assert_eq!(sel.keys(), keys(&["a"]).as_slice());
        sel.step(&ORDER, isize::MAX / 2, false, false);
        assert_eq!(sel.keys(), keys(&["e"]).as_slice());
        assert_eq!(Selection::default().step(&[], 1, false, false), None);
        // End and Home reach their end with nothing focused, too.
        assert_eq!(Selection::default().step(&ORDER, isize::MAX / 2, false, false), Some("e".to_string()));
        assert_eq!(Selection::default().step(&ORDER, isize::MIN / 2, false, false), Some("a".to_string()));
        // Down in a grid with fewer items than a row has columns begins at the first one.
        assert_eq!(Selection::default().step(&ORDER, 9, false, false), Some("a".to_string()));
    }

    #[test]
    fn type_ahead_finds_the_first_name_starting_with_what_was_typed() {
        let names = ["Apple", "apricot", "Banana", "blueberry", "cherry"];
        let mut ta = TypeAhead::default();
        assert_eq!(ta.push('a', 1_000), "a");
        assert_eq!(type_ahead_match(&names, "a", None), Some(0));
        // A quick second key extends the prefix.
        assert_eq!(ta.push('p', 1_300), "ap");
        assert_eq!(type_ahead_match(&names, "apr", Some(0)), Some(1));
        // After a pause the buffer starts again.
        assert_eq!(ta.push('b', 3_000), "b");
        // Repeating one letter cycles through the names starting with it.
        assert_eq!(type_ahead_match(&names, "b", Some(2)), Some(3));
        assert_eq!(type_ahead_match(&names, "bb", Some(3)), Some(2));
        assert_eq!(type_ahead_match(&names, "zz", Some(0)), None);
    }

    /// The letters typed build one search until a pause of more than 800 ms.
    #[test]
    fn type_ahead_starts_again_after_a_pause_of_more_than_800_ms() {
        let mut ta = TypeAhead::default();
        assert_eq!(ta.push('r', 10_000), "r");
        assert_eq!(ta.push('e', 10_700), "re", "700 ms later: the same search");
        assert_eq!(ta.push('p', 11_500), "rep", "800 ms later: still the same");
        assert_eq!(ta.push('x', 12_400), "x", "900 ms later: a new search");
    }

    /// The defaults are the user's settings of the design: a preview that comes and goes by itself, File contents on, and the search over the
    /// open folder's drive.
    #[test]
    fn the_defaults_are_the_users_final_settings() {
        let settings = Settings::default();
        assert_eq!(settings.sidebar, SidebarMode::Rail, "every app starts as the rail");
        assert!(!settings.navigation_pane());
        assert_eq!((settings.pane_shows, settings.pane_when), (PaneShows::Preview, PaneWhen::Auto));
        assert!(settings.search_contents, "File contents is on");
        assert_eq!(settings.search_scope, crate::find::SearchScope::Drive);
        assert_eq!(settings.density, Density::Normal);
        assert_eq!(settings.layout, ViewLayout::Details);
    }

    /// A settings file of an older AzDrive that had a status bar still reads: the switch is
    /// gone (there is no status bar any more) and the rest of the file counts.
    #[test]
    fn an_older_settings_file_with_a_status_bar_still_reads() {
        let read = Settings::from_json(r#"{"status_bar":true,"layout":"list"}"#);
        assert_eq!(read.layout, ViewLayout::List);
        assert!(!read.to_json().contains("status_bar"), "the switch is not written back");
    }

    /// Compact, normal and comfortable rows: 21, 25 and 31 px in the folder view, 22, 25 and
    /// 30 px in the navigation pane.
    #[test]
    fn the_density_sets_the_rows_heights() {
        assert_eq!(Density::Compact.row_px(), 21.0);
        assert_eq!(Density::Normal.row_px(), 25.0);
        assert_eq!(Density::Comfortable.row_px(), 31.0);
        assert_eq!(Density::Compact.nav_row_px(), 22.0);
        assert_eq!(Density::Normal.nav_row_px(), 25.0);
        assert_eq!(Density::Comfortable.nav_row_px(), 30.0);
        let read = Settings::from_json(r#"{"density":"compact"}"#);
        assert_eq!(read.density, Density::Compact);
    }

    #[test]
    fn group_by_name_size_type_and_date_puts_items_into_explorers_groups() {
        let _words = crate::l10n::in_english();
        assert_eq!(GroupBy::Name.group(&file("apple.txt", 1, 0), 0).1, "A - H");
        assert_eq!(GroupBy::Name.group(&file("Quince", 1, 0), 0).1, "Q - Z");
        assert_eq!(GroupBy::Name.group(&file("7up", 1, 0), 0).1, "0 - 9");
        assert_eq!(GroupBy::Name.group(&file("_x", 1, 0), 0).1, "azdrive-group-other");
        assert_eq!(GroupBy::Size.group(&file("e", 0, 0), 0).1, "azdrive-refine-size-empty");
        assert_eq!(
            GroupBy::Size.group(&file("t", 10_000, 0), 0).1,
            "azdrive-refine-size-tiny"
        );
        assert_eq!(
            GroupBy::Size.group(&file("s", 500_000, 0), 0).1,
            "azdrive-refine-size-small"
        );
        assert_eq!(
            GroupBy::Size.group(&file("m", 50 * 1024 * 1024, 0), 0).1,
            "azdrive-refine-size-medium"
        );
        assert_eq!(GroupBy::Size.group(&folder("x"), 0).1, "azdrive-group-folders");
        assert_eq!(GroupBy::Type.group(&folder("x"), 0).1, "File folder");
        assert_eq!(
            GroupBy::Type.group(&file("a.txt", 1, 0), 0).1,
            "Text Document"
        );
        // Folders come first in every grouping by size or type.
        assert!(
            GroupBy::Size.group(&folder("x"), 0).0 < GroupBy::Size.group(&file("e", 0, 0), 0).0
        );
    }

    #[test]
    fn dates_group_relative_to_today_in_the_local_zone() {
        let zone = FixedOffset::east_opt(0).unwrap();
        // Wednesday 2026-09-30 12:00 UTC.
        let now = zone.with_ymd_and_hms(2026, 9, 30, 12, 0, 0).unwrap();
        let at = |y, m, d| zone.with_ymd_and_hms(y, m, d, 9, 0, 0).unwrap().timestamp() as u64;
        let label = |unix: Option<u64>| date_group(unix, &now).1;
        assert_eq!(label(Some(at(2026, 9, 30))), "azdrive-group-date-today");
        assert_eq!(label(Some(at(2026, 9, 29))), "azdrive-group-date-yesterday");
        assert_eq!(label(Some(at(2026, 9, 28))), "azdrive-group-date-earlier-this-week");
        assert_eq!(label(Some(at(2026, 9, 22))), "azdrive-group-date-last-week");
        assert_eq!(label(Some(at(2026, 9, 2))), "azdrive-group-date-earlier-this-month");
        assert_eq!(label(Some(at(2026, 8, 15))), "azdrive-group-date-last-month");
        assert_eq!(label(Some(at(2026, 2, 1))), "azdrive-group-date-earlier-this-year");
        assert_eq!(label(Some(at(2019, 2, 1))), "azdrive-group-date-long-ago");
        assert_eq!(label(None), "azdrive-group-date-unknown");
        assert!(
            date_group(Some(at(2026, 9, 30)), &now).0 < date_group(Some(at(2019, 2, 1)), &now).0
        );
    }

    #[test]
    fn grouping_keeps_the_sorted_order_inside_each_group() {
        let entries = [
            folder("zeta"),
            file("apple", 1, 0),
            file("Zoo", 1, 0),
            file("avocado", 1, 0),
        ];
        let refs: Vec<&Entry> = entries.iter().collect();
        let groups = group_entries(&refs, GroupBy::Name, 0);
        let shown: Vec<(String, Vec<&str>)> = groups
            .iter()
            .map(|g| {
                (
                    g.label.clone(),
                    g.entries.iter().map(|e| e.name.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            vec![
                ("A - H".to_string(), vec!["apple", "avocado"]),
                ("Q - Z".to_string(), vec!["zeta", "Zoo"]),
            ]
        );
        assert_eq!(group_entries(&refs, GroupBy::None, 0).len(), 1);
        assert!(group_entries(&[], GroupBy::Name, 0).is_empty());
    }

    #[test]
    fn settings_round_trip_through_json_and_unknown_fields_fall_back_to_defaults() {
        let mut settings = Settings::default();
        assert_eq!(settings.layout, ViewLayout::Details);
        assert!(!settings.navigation_pane());
        settings.layout = ViewLayout::LargeIcons;
        settings.group_by = GroupBy::Type;
        settings.sort = Sort {
            column: Column::Size,
            descending: true,
        };
        settings.show_hidden = true;
        settings.pinned.push(Pinned {
            drive: "home".to_string(),
            prefix: "docs/".to_string(),
            name: "docs".to_string(),
        });
        let text = settings.to_json();
        assert_eq!(Settings::from_json(&text), settings);
        let partial = Settings::from_json(r#"{"layout":"tiles","show_extensions":false}"#);
        assert_eq!(partial.layout, ViewLayout::Tiles);
        assert!(!partial.show_extensions);
        assert_eq!(partial.group_by, GroupBy::None);
        assert_eq!(Settings::from_json("not json"), Settings::default());
    }

    /// The drives the user asked to index ("Index this drive") are remembered: none at first.
    #[test]
    fn the_drives_to_index_are_remembered() {
        assert!(Settings::default().indexed_drives.is_empty());
        let mut settings = Settings::default();
        settings.indexed_drives.push(String::from("home"));
        assert_eq!(Settings::from_json(&settings.to_json()), settings);
        let read = Settings::from_json(r#"{"indexed_drives":["home","data"]}"#);
        assert_eq!(read.indexed_drives, vec!["home", "data"]);
    }

    /// "Index files in the cloud" is off at first (a cloud drive's index reads its local copies
    /// only); on, the index downloads each file up to the cap - 25 MB unless the settings file
    /// says otherwise, at least 1 MB - to read it, and drops it again.
    #[test]
    fn indexing_files_in_the_cloud_is_off_at_first_and_capped() {
        let mut settings = Settings::default();
        assert!(!settings.index_cloud_files);
        assert_eq!(settings.index_download_cap_mb, 25);
        assert_eq!(settings.download_cap(), None, "off: nothing is downloaded for the index");
        settings.index_cloud_files = true;
        assert_eq!(settings.download_cap(), Some(25 * 1024 * 1024));
        settings.index_download_cap_mb = 0;
        assert_eq!(settings.download_cap(), Some(1024 * 1024), "at least a megabyte");
        assert_eq!(Settings::from_json(&settings.to_json()), settings);
    }

    /// The icon grid speaks positions: the selection reads back as positions in the visible
    /// order (anchor and focus too), and takes the grid's positions back as the same keys.
    #[test]
    fn the_selection_round_trips_through_positions_in_the_visible_order() {
        let order = ["a/", "a/x.txt", "a/y.txt", "a/z.txt"];
        let mut s = Selection::default();
        s.click("a/x.txt");
        s.extend("a/z.txt", &order);
        let grid = s.positions(&order);
        assert_eq!(grid.keys.as_slice(), &[1, 2, 3]);
        assert_eq!(grid.anchor.into_option(), Some(1));
        assert_eq!(grid.focus.into_option(), Some(3));
        // The grid selected its first item alone.
        let mut next = ListSelection::create();
        next.click(0);
        s.adopt(&order, &next);
        assert_eq!(s.keys(), vec![String::from("a/")]);
        assert_eq!(s.focus(), Some("a/"));
        assert_eq!(s.single(), Some("a/"));
        // Nothing selected in the grid: nothing selected here.
        s.adopt(&order, &ListSelection::create());
        assert!(s.is_empty());
    }

    #[test]
    fn every_layout_that_draws_a_picture_per_item_shows_its_thumbnail() {
        for layout in ViewLayout::ALL {
            // The Tile widget draws its icon as a glyph: a tile has no place for a picture.
            assert_eq!(
                layout.shows_thumbnails(),
                layout != ViewLayout::Tiles,
                "{layout:?}"
            );
        }
    }

    /// AZ-U7: "File > Open new window" starts a second process with its own copy of the settings;
    /// any change in it rewrote view.json whole and dropped what the first window had added since:
    /// its sync pairings, its recovery records, the share it holds for a trusted contact.
    #[test]
    fn az_u7_the_settings_of_two_windows_merge_and_neither_drops_the_others_lists() {
        use azul_storage::{testing::TempDir, Drive, LocalDrive};
        let tmp = TempDir::new("settings-two-windows");
        let drive = LocalDrive::new(tmp.path());
        let start = Settings::default();
        crate::save_settings_merged(&drive, &Settings::default(), &start).unwrap();
        // The first window pairs a folder, pins one and holds a share; the second (which started
        // from the same file) changes the sort and pins another folder.
        let mut a = start.clone();
        a.synced.push(azcloud_kit::sync::session::SyncSetup::new(
            "d1",
            "",
            std::path::Path::new("/sync/d1"),
        ));
        a.pinned.push(Pinned {
            drive: String::from("home"),
            prefix: String::from("Documents/"),
            name: String::from("Documents"),
        });
        a.recovery.held.push(crate::recovery_health::HeldShare {
            key_id: String::from("k1"),
            label: String::from("Ann"),
            sealed: String::from("sealed share"),
            split: String::from("AB12CD34"),
            made: 1,
            received: Some(2),
        });
        let mut b = start.clone();
        b.show_hidden = true;
        b.pinned.push(Pinned {
            drive: String::from("home"),
            prefix: String::from("Music/"),
            name: String::from("Music"),
        });
        crate::save_settings_merged(&drive, &start, &a).unwrap();
        crate::save_settings_merged(&drive, &start, &b).unwrap();
        let on_disk = crate::read_settings(&drive);
        assert!(on_disk.show_hidden, "the second window's change is written");
        assert_eq!(on_disk.synced.len(), 1, "the first window's pairing stays");
        assert_eq!(
            on_disk.recovery.held.len(),
            1,
            "the share held for a contact stays"
        );
        let pinned: Vec<&str> = on_disk.pinned.iter().map(|p| p.prefix.as_str()).collect();
        assert_eq!(pinned, vec!["Documents/", "Music/"], "both pins");
        // The last good copy is the merged settings too.
        let backup = Settings::parse(&String::from_utf8_lossy(
            &drive.get(crate::SETTINGS_BACKUP_KEY).unwrap(),
        ))
        .expect("a settings file");
        assert_eq!(backup, on_disk);
    }
}
