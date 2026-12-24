//! AzNews' window, laid out like OS X Mail (Leopard) - a news reader with selectable sources:
//!
//! - the app-drawn title row (`NoTitle` + `Titlebar`) and Mail's unified grey TOOLBAR (big icons,
//!   their labels under them: Get News, Mark Read, Star, Read Later, Open, Copy Link, Mark All
//!   Read, Add Feed, Sources; the search field at the right) - [`toolbar`];
//! - the SOURCE LIST at the left ([`sidebar`]): the "Articles" section (all, unread, starred,
//!   read later, broken feeds), then one section per source, and under each source its articles
//!   grouped by topic (the feed's own categories: a forum's subforums, a blog's categories;
//!   [`crate::library::Library::topics`]), unread counts as pills; the activity area (fetching,
//!   n of m feeds, the last word) and the +, activity and actions buttons at the bottom;
//! - the ARTICLE LIST ([`table`]), the middle of three columns: a card per article (the unread
//!   dot and the star, the title, the source and the date, its opening lines) under sortable
//!   column headers (read state, star, title, source, date; a click sorts, again turns it
//!   round), the selected card in the selection colour, Outlook's date groups (azlin-pim's
//!   `DateGroup`) while it is sorted by date; a VirtualView, so only the rows in view are built;
//! - right of it, on a splitter, the READING PANE: azul's `ReadingPane` with the article read
//!   through azul's HTML5-like parser in the reader stylesheet ([`crate::reader::article`]), its
//!   pictures fetched on a Thread and put into the image cache ([`crate::jobs::spawn_pictures`]);
//! - the forms take the right side while they are open: Add feed, the OPML import preview, a
//!   feed's page, the sources page ([`sources`]: which feeds are followed; add, import, export,
//!   remove).
//!
//! Everything durable is a file in the data tree ([`crate::store`]), written on an azul Thread
//! through azlin-storage (`azul_appkit::ui::spawn_file_jobs`); feeds are refreshed on a Thread
//! with ETag / Last-Modified ([`crate::jobs::spawn_refresh`]).
//!
//! On stdout, for scripts/aznews_e2e.py: `AZNEWS_LOADED <feeds> <articles>`, `AZNEWS_VIEW <n>`,
//! `AZNEWS_SELECTED <feed id> <article id>`, `AZNEWS_REFRESHED <feed id> <new | 304 | error>`,
//! `AZNEWS_REFRESH_DONE <unread>`, `AZNEWS_FOUND <n>`, `AZNEWS_SUBSCRIBED <feed id> <url>`,
//! `AZNEWS_IMPORT_PREVIEW <rows>`, `AZNEWS_IMPORTED <n>`, `AZNEWS_EXPORTED <key>`,
//! `AZNEWS_PICTURE <url>`, `AZNEWS_SAVED <key>`, `AZNEWS_SAMPLE_WRITTEN <files>`,
//! `AZNEWS_UNSUBSCRIBED <feed id>`, `AZNEWS_MARKED_ALL <n>`, `AZNEWS_SORTED <column> <asc |
//! desc>`, `AZNEWS_FOLLOW <feed id> <on | off>`, `AZNEWS_COPIED <link>`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crate::{
    feed::Item,
    fetch::{self, Candidate, Fetched},
    ids,
    jobs::{self, FindEvent, PageEvent, PictureEvent, RefreshEvent, RefreshJob},
    library::{ArticleRef, FeedMeta, Library, Sort, SortKey, View, DAY},
    links,
    opml::{self, Subscription},
    reader, sample, store,
};
use azul::{
    audio::{AudioPlayer, AudioPlayerState},
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, ReadingPaneOnEventCallbackType,
        SeekBarOnSeekCallbackType,
        SegmentedOnChangeCallbackType, ShellOnPaneResizeCallbackType,
        SplitPaneOnResizeCallbackType, SwitchOnToggleCallbackType,
        TextInputOnTextInputCallbackType, TimerCallbackInfo, TimerCallbackReturn,
    },
    dialog::{FileDialog, FileOpenResult},
    dom::ClipboardContent,
    image::ImageRef,
    option::{OptionFileTypeList, OptionString},
    prelude::*,
    shells::{
        OfficeShell, ShellEmptyState, ShellPane, ShellPaneKind, ShellThemeAccent, ShellThemeScope,
    },
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    vec::{StringVec, StyledTextRunVec},
    widgets::{
        ButtonType, CheckBox, CheckBoxState, InfoBar, OnTextInputReturn, ReadingPane,
        ReadingPaneEvent, ReadingPaneEventKind, SeekBar, SeekBarState, Segmented,
        SegmentedState, SplitDirection,
        SplitPane, SplitPaneState, Switch, SwitchState, TextInputState, TextInputValid,
    },
};
use azul_appkit::{
    about::AboutInfo,
    args::{AppArgs, AppSpec, LanguagePref},
    files::{FileJob, FileOutcome},
    l10n::{self, t, t_args, t_text, tr, Arg, DateStyle},
    pieces::{block, button, column, flex_row, primary, text},
    settings::AppSettings,
    shortcuts::Shortcut,
    ui::{self as kit, AppSection},
};

/// The source list (left): the "Articles" section, a section per source with its topics, the
/// activity area, the buttons under it.
mod sidebar;
/// The sources page: which feeds are followed; add, import, export, remove.
mod sources;
/// The article table: sortable headers, a VirtualView of dense rows.
mod table;
/// Mail's unified toolbar.
mod toolbar;

pub use table::{list_date, TableRow};

// ==== The app's facts ====

pub const SCREENS: [&str; 6] = ["articles", "add", "import", "feed", "sources", "settings"];

pub const SPEC: AppSpec = AppSpec {
    name: "AzNews",
    binary: "AzNews",
    summary: "a feed reader: RSS, Atom and JSON Feed, read in a clean reader view",
    screens: &SCREENS,
    files_help: ".opml files to import (subscription lists from another reader)",
};

pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzNews",
    version: env!("CARGO_PKG_VERSION"),
    summary: "Your feeds - RSS, Atom and JSON Feed - in folders, refreshed politely (ETag, \
              Last-Modified), read in a clean reader view. The list is an OPML file, the articles \
              and your marks are plain files. Part of the Azlin apps, built with azul.",
    license: "MIT",
    app_folder: store::APP_FOLDER,
};

/// The keyboard shortcuts the settings page lists: their groups and what they do are keys.
pub const SHORTCUTS: [Shortcut; 12] = [
    Shortcut::new("aznews-articles", "J / Down", "aznews-shortcut-next"),
    Shortcut::new("aznews-articles", "K / Up", "aznews-shortcut-previous"),
    Shortcut::new("aznews-articles", "S", "aznews-shortcut-star"),
    Shortcut::new("aznews-articles", "M", "aznews-shortcut-read"),
    Shortcut::new("aznews-articles", "L", "aznews-shortcut-later"),
    Shortcut::new("aznews-articles", "O", "aznews-shortcut-open"),
    Shortcut::new("aznews-feeds", "R", "aznews-shortcut-get-news"),
    Shortcut::new("aznews-feeds", "Mod+N", "aznews-add-a-feed"),
    Shortcut::new("aznews-feeds", "Mod+O", "aznews-shortcut-import"),
    Shortcut::new("aznews-feeds", "Mod+E", "aznews-shortcut-export"),
    Shortcut::new("aznews-feeds", "Escape", "aznews-shortcut-leave-form"),
    Shortcut::new("aznews-panes", "F6 / Shift+F6", "aznews-shortcut-panes"),
];

/// The settings page's own categories: ids, shown as `aznews-category-reading` and
/// `aznews-category-refresh`.
pub const APP_CATEGORIES: [&str; 2] = ["Reading", "Refresh"];

const TAG_LOAD: u64 = 1;
const TAG_WRITE: u64 = 2;
const TAG_SAMPLE: u64 = 3;
const TAG_IMPORT_FILE: u64 = 4;
/// The subscription list written on the way out: the window closes when it landed.
const TAG_CLOSING: u64 = 5;

/// A library of at most this many sources opens every source's section at the start; a bigger
/// one opens a section when the user does (or picks one of its rows).
pub const OPEN_SOURCES_UP_TO: usize = 8;

/// The reading font sizes offered (px).
pub const FONT_SIZES: [u32; 5] = [16, 18, 20, 22, 24];
/// The line widths offered: (label, px).
pub const MEASURES: [(&str, u32); 3] = [
    ("aznews-measure-narrow", 560),
    ("aznews-measure-medium", 680),
    ("aznews-measure-wide", 820),
];
/// How often feeds are refreshed while the window is open: (label, minutes; 0 = never).
pub const REFRESH_EVERY: [(&str, u32); 4] = [
    ("aznews-every-never", 0),
    ("aznews-every-15-min", 15),
    ("aznews-every-hour", 60),
    ("aznews-every-4-hours", 240),
];
/// How long an article the feed dropped is kept: (label, days).
pub const KEEP: [(&str, u32); 3] = [
    ("aznews-keep-week", 7),
    ("aznews-keep-month", 30),
    ("aznews-keep-three-months", 90),
];

/// The DOM ids of the shell's two panes (what F6 finds them by).
const NAVIGATION_PANE: &str = "shell-navigation";
const MAIN_PANE: &str = "shell-reading";

/// A box that fills a splitter's pane (the pane itself is no flex box).
const FILL: &str = "display: flex; flex-direction: column; width: 100%; height: 100%; \
                    min-width: 0px; min-height: 0px; overflow: hidden;";

// ==== Settings ====

/// When the pictures of an article are fetched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pictures {
    Always,
    /// After "Load pictures" (per article).
    OnClick,
    Never,
}

impl Pictures {
    pub const ALL: [Pictures; 3] = [Pictures::Always, Pictures::OnClick, Pictures::Never];

    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Pictures::Always => "always",
            Pictures::OnClick => "click",
            Pictures::Never => "never",
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Pictures::Always => "aznews-pictures-always",
            Pictures::OnClick => "aznews-pictures-click",
            Pictures::Never => "aznews-pictures-never",
        }
    }

    #[must_use]
    pub fn parse(key: Option<&str>) -> Pictures {
        Pictures::ALL
            .into_iter()
            .find(|p| Some(p.key()) == key)
            .unwrap_or(Pictures::OnClick)
    }
}

/// The app's own settings (in `news/settings.json` through the kit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub font_px: u32,
    pub measure_px: u32,
    /// Warm paper under the article.
    pub sepia: bool,
    pub pictures: Pictures,
    pub strip_tracking: bool,
    pub refresh_on_start: bool,
    pub refresh_minutes: u32,
    pub keep_days: u32,
    /// The article table's order (the column header clicked last).
    pub sort: Sort,
    /// The articles as a magazine (cards with their pictures) instead of the list.
    pub magazine: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            font_px: 20,
            measure_px: 680,
            sepia: false,
            pictures: Pictures::OnClick,
            strip_tracking: true,
            refresh_on_start: true,
            refresh_minutes: 60,
            keep_days: 30,
            sort: Sort::default(),
            magazine: false,
        }
    }
}

/// A number setting, kept to the values offered (`default` otherwise).
fn number_in(value: Option<&str>, offered: &[u32], default: u32) -> u32 {
    value
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|v| offered.contains(v))
        .unwrap_or(default)
}

/// A table order as the settings keep it: `<column>-<asc | desc>` (`date-desc`).
#[must_use]
pub fn sort_value(sort: Sort) -> String {
    format!(
        "{}-{}",
        sort.key.key(),
        if sort.descending { "desc" } else { "asc" }
    )
}

/// The table order a settings value names (newest first for anything else).
#[must_use]
pub fn parse_sort(value: Option<&str>) -> Sort {
    let Some((key, way)) = value.and_then(|v| v.trim().split_once('-')) else {
        return Sort::default();
    };
    let key = SortKey::parse(Some(key));
    Sort {
        key,
        descending: match way {
            "asc" => false,
            "desc" => true,
            _ => key.first_descending(),
        },
    }
}

impl Settings {
    /// The settings from the kit's values (each unknown value its default).
    #[must_use]
    pub fn read(get: &dyn Fn(&str) -> Option<String>) -> Settings {
        let d = Settings::default();
        let flag = |key: &str, default: bool| match get(key).as_deref() {
            Some("true") => true,
            Some("false") => false,
            _ => default,
        };
        let measures: Vec<u32> = MEASURES.iter().map(|(_, px)| *px).collect();
        let every: Vec<u32> = REFRESH_EVERY.iter().map(|(_, m)| *m).collect();
        let keep: Vec<u32> = KEEP.iter().map(|(_, d)| *d).collect();
        Settings {
            font_px: number_in(get("font").as_deref(), &FONT_SIZES, d.font_px),
            measure_px: number_in(get("measure").as_deref(), &measures, d.measure_px),
            sepia: get("paper").as_deref() == Some("sepia"),
            pictures: Pictures::parse(get("pictures").as_deref()),
            strip_tracking: flag("strip", d.strip_tracking),
            refresh_on_start: flag("refresh_start", d.refresh_on_start),
            refresh_minutes: number_in(get("refresh_every").as_deref(), &every, d.refresh_minutes),
            keep_days: number_in(get("keep").as_deref(), &keep, d.keep_days),
            sort: parse_sort(get("sort").as_deref()),
            magazine: get("layout").as_deref() == Some("magazine"),
        }
    }
}

// ==== Ages and dates ====

/// How old something of `date` is at `now`, as the list says it: `now`, `5 min`, `2 h`, `3 d`,
/// else the date (`2026-08-01`), in the window's language.
#[must_use]
pub fn age(date: i64, now: i64) -> String {
    let secs = (now - date).max(0);
    if secs < 60 {
        t("aznews-age-now")
    } else if secs < 3_600 {
        t_args("aznews-age-min", &[("n", Arg::from(secs / 60))])
    } else if secs < DAY {
        t_args("aznews-age-h", &[("n", Arg::from(secs / 3_600))])
    } else if secs < 7 * DAY {
        t_args("aznews-age-d", &[("n", Arg::from(secs / DAY))])
    } else {
        chrono::DateTime::<chrono::Utc>::from_timestamp(date, 0)
            .map(|d| {
                d.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string()
            })
            .unwrap_or_default()
    }
}

/// When `date` was, seen from `now`: "just now", "5 min ago", a week back and more the date.
#[must_use]
pub fn ago(date: i64, now: i64) -> String {
    let secs = now - date;
    if secs < 60 {
        t("aznews-just-now")
    } else if secs >= 7 * DAY {
        age(date, now)
    } else {
        t_args("aznews-ago", &[("age", Arg::from(age(date, now)))])
    }
}

/// "Updated 5 min ago", "Updated just now", "Updated 2026-08-01" (`last` = when; 0 = never).
#[must_use]
pub fn updated_line(last: i64, now: i64) -> String {
    if last <= 0 {
        return t("aznews-not-refreshed");
    }
    t_args("aznews-updated", &[("when", Arg::from(ago(last, now)))])
}

/// An article's date for the reading pane: `Wednesday, 30 September 2026, 10:42` (local time),
/// the day in the window's language.
#[must_use]
pub fn long_date(date: i64) -> String {
    use chrono::Datelike;
    chrono::DateTime::<chrono::Utc>::from_timestamp(date, 0)
        .map(|d| {
            let local = d.with_timezone(&chrono::Local);
            let day = l10n::date_text(
                DateStyle::DayLong,
                local.year(),
                local.month(),
                local.day(),
                local.weekday().num_days_from_monday(),
            );
            format!("{day}, {}", local.format("%H:%M"))
        })
        .unwrap_or_default()
}

/// The local offset from UTC now, in seconds (the table's dates and date groups).
fn local_offset_secs() -> i64 {
    use chrono::Offset;
    i64::from(chrono::Local::now().offset().fix().local_minus_utc())
}

fn now_secs() -> i64 {
    i64::try_from(azul_storage::time::now_unix()).unwrap_or(0)
}

// ==== State ====

/// "Add feed": what was typed, what was found.
#[derive(Debug, Clone, Default)]
pub struct AddFeed {
    pub input: String,
    pub finding: bool,
    pub problem: String,
    pub candidates: Vec<Candidate>,
    pub chosen: usize,
    pub folder: String,
}

/// One row of the OPML import preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRow {
    pub sub: Subscription,
    /// Its address is subscribed already.
    pub known: bool,
    pub selected: bool,
}

/// The OPML import preview.
#[derive(Debug, Clone, Default)]
pub struct OpmlImport {
    pub path: String,
    pub reading: bool,
    pub problem: String,
    pub rows: Vec<ImportRow>,
}

/// The rows of an import preview: every subscription of the file, the ones already subscribed
/// marked and not selected.
#[must_use]
pub fn import_rows(subs: Vec<Subscription>, library: &Library) -> Vec<ImportRow> {
    subs.into_iter()
        .map(|mut sub| {
            sub.id.clear();
            let known = library.feeds.iter().any(|f| f.sub.url == sub.url);
            ImportRow {
                sub,
                known,
                selected: !known,
            }
        })
        .collect()
}

/// An article's full text (its web page's story), by article id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FullText {
    /// The page is being fetched.
    Loading,
    /// The page (its HTML); its story is the full text.
    Page { url: String, html: String },
    /// The page holds no story to show (an index, a page of links, a wall).
    NoStory,
    /// The page could not be had: why.
    Failed(String),
}

/// The podcast episode playing (or paused): what the bar over the reading pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Episode {
    /// The sound file's address (the key of its remembered position).
    pub url: String,
    pub title: String,
    pub feed: String,
    /// The player's id of it (`AudioPlayerState::track`).
    pub track: u64,
}

/// How often the episode bar follows the player (ms).
const EPISODE_TICK_MS: u64 = 250;

/// An article shorter than this (words) offers its full text: the feed carries a summary.
pub const SUMMARY_WORDS: usize = 150;

/// What the right side shows.
#[derive(Debug, Clone)]
pub enum Reading {
    /// The article table and, under it, the selected article (or the empty state).
    Article,
    AddFeed(AddFeed),
    Import(OpmlImport),
    /// A feed's page, by its id.
    Feed(String),
    /// The sources page.
    Sources,
}

/// The app's state.
pub struct NewsApp {
    pub kit: RefAny,
    pub data_root: PathBuf,
    pub sample: bool,
    pub import_files: Vec<PathBuf>,
    pub library: Library,
    pub loaded: bool,
    pub view: View,
    pub query: String,
    pub unread_only: bool,
    /// The open article: (feed id, article id).
    pub selected: Option<(String, String)>,
    pub reading: Reading,
    /// Sources whose section the user opened (`true`) or closed (`false`), by feed id; the
    /// others follow [`OPEN_SOURCES_UP_TO`].
    pub source_open: BTreeMap<String, bool>,
    /// The "Articles" section of the source list is open.
    pub articles_open: bool,
    /// The activity area under the source list shows.
    pub show_activity: bool,
    pub notice: String,
    /// Feeds still to answer in the running refresh, and how many it asked.
    pub refreshing: usize,
    pub refresh_total: usize,
    /// When the last refresh ended.
    pub last_refresh: i64,
    /// Pictures in azul's image cache, asked for, and failed (by address).
    pub pictures: BTreeSet<String>,
    pub pictures_asked: BTreeSet<String>,
    pub pictures_failed: BTreeSet<String>,
    /// Articles whose pictures the user asked for ("Load pictures"), by article id.
    pub pictures_allowed: BTreeSet<String>,
    pub settings: Settings,
    pub start_screen: String,
    /// "Mark all as read?" is asked.
    pub confirm_mark_all: bool,
    /// "Unsubscribe?" is asked on the feed page.
    pub confirm_unsubscribe: bool,
    /// "Remove?" is asked on the sources page, for this feed id.
    pub confirm_remove: Option<String>,
    /// The feed page changed the subscription list (written when the page is left, or when
    /// the window is asked to close).
    pub list_dirty: bool,
    /// The window waits for the subscription list to land before it closes.
    pub closing: bool,
    /// The "Refresh every ..." timer, while one runs.
    pub refresh_timer: Option<TimerId>,
    /// The source list's share of the window's width.
    pub nav_ratio: f32,
    /// The article table's share of the height above the reading pane.
    pub split_ratio: f32,
    /// The full texts asked for, and the articles that show theirs (by article id).
    pub full_text: BTreeMap<String, FullText>,
    pub full_shown: BTreeSet<String>,
    /// The podcast player (made with the first episode), what it plays, what it last said, the
    /// timer that follows it, and where each episode was left (by its address).
    pub player: Option<AudioPlayer>,
    pub episode: Option<Episode>,
    pub episode_state: AudioPlayerState,
    pub episode_timer: Option<TimerId>,
    pub positions: BTreeMap<String, f64>,
    /// The episode bar's times as last shown (moved in place only when they change).
    pub episode_elapsed: String,
    pub episode_total: String,
    /// The magazine's pictures were asked for ("Load pictures" over it) while pictures load on
    /// a click.
    pub card_pictures_allowed: bool,
}

impl NewsApp {
    fn new(kit_ref: RefAny, args: &AppArgs) -> NewsApp {
        let mut k = kit_ref.clone();
        let (data_root, settings) = match k.downcast_ref::<kit::Kit>() {
            Some(kit) => (
                kit.data_root.clone(),
                Settings::read(&|key| kit.settings.get(key).map(str::to_string)),
            ),
            None => (PathBuf::from("."), Settings::default()),
        };
        NewsApp {
            kit: kit_ref,
            data_root,
            sample: args.sample,
            import_files: args.files.clone(),
            library: Library::default(),
            loaded: false,
            view: View::All,
            query: String::new(),
            unread_only: false,
            selected: None,
            reading: Reading::Article,
            source_open: BTreeMap::new(),
            articles_open: true,
            show_activity: true,
            notice: String::new(),
            refreshing: 0,
            refresh_total: 0,
            last_refresh: 0,
            pictures: BTreeSet::new(),
            pictures_asked: BTreeSet::new(),
            pictures_failed: BTreeSet::new(),
            pictures_allowed: BTreeSet::new(),
            settings,
            start_screen: args.screen.clone().unwrap_or_default(),
            confirm_mark_all: false,
            confirm_unsubscribe: false,
            confirm_remove: None,
            list_dirty: false,
            closing: false,
            refresh_timer: None,
            nav_ratio: 0.2,
            split_ratio: 0.38,
            full_text: BTreeMap::new(),
            full_shown: BTreeSet::new(),
            player: None,
            episode: None,
            episode_state: AudioPlayerState::default(),
            episode_timer: None,
            positions: BTreeMap::new(),
            episode_elapsed: String::new(),
            episode_total: String::new(),
            card_pictures_allowed: false,
        }
    }

    /// The list: the view's articles that match the search (and are unread, with "Unread"),
    /// newest first.
    fn list(&self) -> Vec<ArticleRef> {
        let view = if self.unread_only && self.view == View::All {
            View::Unread
        } else {
            self.view.clone()
        };
        let mut list = self.library.list(&view, &self.query);
        if self.unread_only && view != View::Unread {
            list.retain(|r| !self.library.is_read(*r));
        }
        list
    }

    /// The list in the table's order (the column clicked last).
    fn ordered(&self) -> Vec<ArticleRef> {
        let mut list = self.list();
        self.library.sort(&mut list, self.settings.sort);
        list
    }

    /// The table's rows: [`Self::ordered`], under their days' headers when sorted by date.
    fn table_rows(&self) -> Vec<TableRow> {
        let today = chrono::Local::now().date_naive();
        table::rows(
            &self.library,
            &self.ordered(),
            self.settings.sort,
            today,
            local_offset_secs(),
        )
    }

    /// The open article.
    fn selected_ref(&self) -> Option<ArticleRef> {
        let (feed_id, item_id) = self.selected.as_ref()?;
        let feed = self.library.feed_index(feed_id)?;
        let item = self.library.feeds[feed]
            .items
            .iter()
            .position(|i| &i.id == item_id)?;
        Some(ArticleRef { feed, item })
    }

    fn reference_of(&self, r: ArticleRef) -> Option<(String, String)> {
        let item = self.library.article(r)?;
        Some((self.library.feeds[r.feed].sub.id.clone(), item.id.clone()))
    }

    /// The open article's link, without its tracking parameters when the setting says so
    /// (`None`: no article, or one without a link).
    fn selected_link(&self) -> Option<String> {
        let link = self
            .selected_ref()
            .and_then(|r| self.library.article(r))
            .map(|i| i.link.trim().to_string())
            .filter(|l| !l.is_empty())?;
        Some(if self.settings.strip_tracking {
            links::strip_tracking(&link)
        } else {
            link
        })
    }

    /// Whether the source's section in the source list is open.
    fn source_is_open(&self, id: &str) -> bool {
        self.source_open
            .get(id)
            .copied()
            .unwrap_or(self.library.feeds.len() <= OPEN_SOURCES_UP_TO)
    }

    /// Whether the article's pictures are fetched (the setting, or "Load pictures").
    fn pictures_on(&self, item: &Item) -> bool {
        match self.settings.pictures {
            Pictures::Always => true,
            Pictures::OnClick => self.pictures_allowed.contains(&item.id),
            Pictures::Never => false,
        }
    }

    /// The reader view of an article with the current settings: its full text when it shows
    /// that, else what the feed carries.
    fn article_view(&self, item: &Item) -> reader::Article {
        let css = reader::reader_css(
            self.settings.font_px,
            self.settings.measure_px,
            self.settings.sepia,
        );
        if self.full_shown.contains(&item.id) {
            if let Some(FullText::Page { url, html }) = self.full_text.get(&item.id) {
                if let Some(full) = reader::full_article(
                    html,
                    url,
                    self.pictures_on(item),
                    self.settings.strip_tracking,
                    &css,
                ) {
                    return full;
                }
            }
        }
        reader::article(
            item.body(),
            &item.base,
            self.pictures_on(item),
            self.settings.strip_tracking,
            &css,
        )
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
    // The words first: everything from here is said in the language chosen (Settings,
    // `--language`; the system's otherwise).
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != LanguagePref::System)
        .map(|language| l10n::set_locale(language.tag()));
    if args.screen.as_deref() == Some("settings") {
        kit::open_settings(&kit_ref, None);
    }
    let app = NewsApp::new(kit_ref.clone(), &args);
    let window = kit::window_options(
        &kit_ref,
        layout,
        (1200.0, 760.0),
        (720.0, 460.0),
        on_window_created,
    );
    azlin_app_identity::this_app!().create_app(RefAny::new(app), config).run(window);
}

// ==== Small pieces ====

// `text`, `block`, `column`, `flex_row`, `button` and `primary` are the shared
// azul_appkit::pieces (imported above); only the text field is AzNews' own.

fn input(
    value: &str,
    placeholder: &str,
    id: AzString,
    app: &RefAny,
    cb: TextInputOnTextInputCallbackType,
) -> Dom {
    TextInput::create()
        .with_text(value)
        .with_placeholder(placeholder)
        .with_on_text_input(app.clone(), cb)
        .dom()
        .with_id(id)
}

/// The view's name: the table's heading.
fn view_title(s: &NewsApp) -> String {
    let feed_name = |id: &str| {
        s.library
            .feed_index(id)
            .map_or_else(String::new, |i| s.library.feeds[i].name().to_string())
    };
    match &s.view {
        View::All => t("aznews-view-all"),
        View::Unread => t("aznews-unread"),
        View::Starred => t("aznews-starred"),
        View::Later => t("aznews-view-later"),
        View::Broken => t("aznews-view-broken"),
        View::Folder(name) => name.clone(),
        View::Feed(id) => feed_name(id.as_str()),
        View::Topic(id, topic) => format!("{} \u{203a} {topic}", feed_name(id.as_str())),
    }
}

/// An article's title for the table and the pane: its own, else the start of its text.
fn title_of(item: &Item) -> String {
    if item.title.trim().is_empty() {
        let start = reader::cut_at_word(&item.excerpt, 80);
        if start.is_empty() {
            t("aznews-no-title")
        } else {
            start
        }
    } else {
        item.title.clone()
    }
}

// ==== The reading pane ====

fn empty_reading(app: &RefAny) -> Dom {
    ShellEmptyState::create(t("aznews-no-article"))
        .with_icon("article")
        .with_detail(t("aznews-no-article-detail"))
        .with_action_label(t("aznews-add-feed"))
        .with_on_action(app.clone(), on_add_open as ButtonOnClickCallbackType)
        .dom()
}

fn article_view(s: &NewsApp, app: &RefAny, r: ArticleRef) -> Dom {
    let lib = &s.library;
    let feed = &lib.feeds[r.feed];
    let item = &feed.items[r.item];
    let article = s.article_view(item);
    let title = title_of(item);
    let mut pane = ReadingPane::create(title.as_str(), feed.name())
        .with_date(long_date(item.date()))
        .with_field(
            t("aznews-reading-time"),
            t_args(
                "aznews-minutes",
                &[("n", Arg::from(reader::reading_minutes(article.words)))],
            ),
        );
    if !item.author.is_empty() {
        pane = pane.with_field(t("aznews-author"), item.author.as_str());
    }
    if !item.link.is_empty() {
        pane = pane.with_field(t("aznews-link"), item.link.as_str());
    }
    // A podcast's episode and the other files the item carries: chips; a sound file plays in
    // the episode bar, another file opens where the system opens it.
    if !item.enclosures.is_empty() {
        let names: Vec<AzString> = item
            .enclosures
            .iter()
            .map(|e| {
                if e.is_sound() {
                    AzString::from(t_args("aznews-play-episode", &[("name", Arg::from(e.name()))]))
                } else {
                    AzString::from(e.name())
                }
            })
            .collect();
        pane = pane.with_attachments(StringVec::from_vec(names));
    }
    if article.blocked > 0 {
        let blocked = [("count", Arg::from(article.blocked))];
        let notice = match s.settings.pictures {
            Pictures::Never => {
                InfoBar::create(t_args("aznews-pictures-not-shown", &blocked)).with_icon("info")
            }
            _ => InfoBar::create(t_args("aznews-pictures-not-loaded", &blocked))
                .with_icon("info")
                .with_action(t("aznews-load-pictures")),
        };
        pane = pane.with_info_bar(notice);
    }
    let mut body = Dom::create_div().with_css("overflow-x: auto; user-select: text;");
    if let Some(bar) = full_text_bar(s, app, item, article.words) {
        body = body.with_child(bar);
    }
    let body = body
        .with_child(Dom::create_from_parsed_xml(article.xml))
        .with_id(ids::READER);
    let pane = pane
        .with_body(body)
        .with_on_load_images(
            app.clone(),
            on_reading_event as ReadingPaneOnEventCallbackType,
        )
        .with_on_link(
            app.clone(),
            on_reading_event as ReadingPaneOnEventCallbackType,
        )
        .with_on_attachment(
            app.clone(),
            on_reading_event as ReadingPaneOnEventCallbackType,
        )
        .dom();
    block("flex-grow: 1; min-height: 0px; overflow-y: auto;", pane)
}

/// The line over an article that offers its full text (a feed that carries a summary), says
/// it is on its way, that it is shown (with the way back to the feed's text), or why there is
/// none. `None` for an article that is all there, or has no page.
fn full_text_bar(s: &NewsApp, app: &RefAny, item: &Item, words: usize) -> Option<Dom> {
    let shown = s.full_shown.contains(&item.id);
    if item.link.trim().is_empty() || (words >= SUMMARY_WORDS && !shown) {
        return None;
    }
    let (line, action) = match s.full_text.get(&item.id) {
        _ if shown => (t("aznews-full-text-shown"), Some("aznews-show-feed-text")),
        None | Some(FullText::Page { .. }) => (t("aznews-summary-only"), Some("aznews-show-full-text")),
        Some(FullText::Loading) => (t("aznews-loading-full-text"), None),
        Some(FullText::NoStory) => (t("aznews-no-full-text"), None),
        Some(FullText::Failed(why)) => (
            t_args("aznews-full-text-failed", &[("why", Arg::from(why.as_str()))]),
            Some("aznews-try-again"),
        ),
    };
    let mut children = vec![block(
        "flex-grow: 1; font-size: 12px; color: system:secondary-text;",
        text(line),
    )];
    if let Some(action) = action {
        children.push(button(action, ids::FULL_TEXT, app, on_full_text));
    }
    Some(flex_row(
        "align-items: center; gap: 8px; padding: 6px 0px 10px 0px;",
        children,
    ))
}

/// The reading pane, the right column: the open article, or the empty state.
fn reading_view(s: &NewsApp, app: &RefAny) -> Dom {
    let content = match s.selected_ref() {
        Some(r) => article_view(s, app, r),
        None => empty_reading(app),
    };
    let mut children = Vec::new();
    if let Some(bar) = episode_bar(s, app) {
        children.push(bar);
    }
    children.push(content);
    column(FILL, children)
}

/// A text the episode bar moves in place (`marker` finds its text node).
fn live_text(content: &str, marker: AzString, css: &str) -> Dom {
    Dom::create_div().with_css(css).with_child(
        Dom::create_text_do_not_use_without_block_level_wrapper(content)
            .with_marker(OptionString::Some(marker)),
    )
}

/// The podcast episode playing or paused, over the reading pane (it stays while other
/// articles are read): play / pause, the title and the show, the time heard, the seek bar,
/// the length, and stop.
fn episode_bar(s: &NewsApp, app: &RefAny) -> Option<Dom> {
    let episode = s.episode.as_ref()?;
    let state = &s.episode_state;
    let toggle = if state.playing {
        "aznews-pause"
    } else {
        "aznews-play"
    };
    let time_css = "font-size: 12px; color: system:secondary-text; white-space: nowrap; \
                    font-variant-numeric: tabular-nums;";
    let heading = column(
        "min-width: 0px; max-width: 40%; flex-shrink: 1;",
        vec![
            block(
                "font-size: 13px; font-weight: 600; white-space: nowrap; overflow: hidden; \
                 text-overflow: ellipsis;",
                text(episode.title.as_str()),
            ),
            block(
                "font-size: 12px; color: system:secondary-text; white-space: nowrap; \
                 overflow: hidden; text-overflow: ellipsis;",
                text(episode.feed.as_str()),
            ),
        ],
    );
    let seek = SeekBar::create(state.position_s, state.duration_s)
        .with_show_times(false)
        .with_accessibility_name(t("aznews-episode-position"))
        .with_on_seek(app.clone(), on_episode_seek as SeekBarOnSeekCallbackType)
        .dom()
        .with_marker(OptionString::Some(ids::EPISODE_SEEK))
        .with_css("flex-grow: 1; min-width: 80px;");
    Some(
        flex_row(
            "align-items: center; gap: 8px; padding: 6px 10px; \
             border-bottom: 1px solid system:separator;",
            vec![
                button(toggle, ids::EPISODE_TOGGLE, app, on_episode_toggle),
                heading,
                live_text(
                    SeekBar::media_time(state.position_s).as_str(),
                    ids::EPISODE_ELAPSED,
                    time_css,
                ),
                seek,
                live_text(
                    SeekBar::media_time(state.duration_s).as_str(),
                    ids::EPISODE_TOTAL,
                    time_css,
                ),
                button("aznews-stop-episode", ids::EPISODE_STOP, app, on_episode_stop),
            ],
        )
        .with_id(ids::EPISODE_BAR),
    )
}

/// A form's section title.
fn section_title(title: &str) -> Dom {
    block(
        "padding: 12px 0px 4px 0px; font-size: 11px; font-weight: 700; opacity: 0.7;",
        text(title.to_uppercase()),
    )
}

fn problem_line(problem: &str, id: AzString) -> Dom {
    block(
        "color: system:danger; padding: 4px 0px; font-size: 13px; user-select: text;",
        text(problem),
    )
    .with_id(id)
}

/// A form's scrolling page on the right side.
fn form_page(children: Vec<Dom>) -> Dom {
    column(
        "padding: 16px; flex-grow: 1; min-height: 0px; overflow-y: auto;",
        children,
    )
}

struct PickRef {
    app: RefAny,
    index: usize,
}

fn add_feed_view(app: &RefAny, st: &AddFeed) -> Dom {
    let mut children = vec![
        block(
            "font-size: 18px; font-weight: 600; padding-bottom: 8px;",
            text(tr("aznews-add-a-feed")),
        ),
        kit::row(
            "aznews-website-or-feed",
            flex_row(
                "gap: 6px; flex-grow: 1;",
                vec![
                    block(
                        "flex-grow: 1;",
                        input(
                            &st.input,
                            "https://example.org",
                            ids::ADD_URL,
                            app,
                            on_add_input,
                        ),
                    ),
                    primary("aznews-find", ids::ADD_FIND, app, on_add_find),
                ],
            ),
        ),
    ];
    if st.finding {
        children.push(kit::note("aznews-looking-for-feeds"));
    }
    if !st.problem.is_empty() {
        children.push(problem_line(&st.problem, ids::ADD_PROBLEM));
    }
    let mut actions = Vec::new();
    if !st.candidates.is_empty() {
        children.push(section_title(&t_args(
            "aznews-found-feeds",
            &[("count", Arg::from(st.candidates.len()))],
        )));
        for (i, c) in st.candidates.iter().enumerate() {
            let chosen = i == st.chosen;
            let name = if !c.feed.title.is_empty() {
                c.feed.title.clone()
            } else if !c.link_title.is_empty() {
                c.link_title.clone()
            } else {
                c.url.clone()
            };
            let label = format!(
                "{name} \u{b7} {} \u{b7} {}",
                c.feed.format.label(),
                t_args(
                    "aznews-count-articles",
                    &[("count", Arg::from(c.feed.items.len()))]
                )
            );
            let mut pick = Button::create(label);
            if chosen {
                pick = pick.with_button_type(ButtonType::Primary);
            }
            children.push(block(
                "padding: 2px 0px;",
                pick.with_on_click(
                    RefAny::new(PickRef {
                        app: app.clone(),
                        index: i,
                    }),
                    on_add_pick as ButtonOnClickCallbackType,
                )
                .dom()
                .with_id(ids::found(i)),
            ));
            if chosen {
                for item in c.feed.items.iter().take(3) {
                    children.push(block(
                        "padding-left: 16px; font-size: 12px; opacity: 0.8;",
                        text(title_of(item)),
                    ));
                }
            }
        }
        children.push(kit::row(
            "aznews-folder",
            input(
                &st.folder,
                &t("aznews-no-folder"),
                ids::ADD_FOLDER,
                app,
                on_add_folder,
            ),
        ));
        actions.push(primary(
            "aznews-subscribe",
            ids::ADD_SUBSCRIBE,
            app,
            on_add_subscribe,
        ));
    }
    actions.push(button("kit-button-cancel", ids::ADD_CANCEL, app, on_leave));
    children.push(flex_row("gap: 6px; padding-top: 12px;", actions));
    form_page(children).with_id(ids::ADD_FEED)
}

struct ImportRowRef {
    app: RefAny,
    index: usize,
}

fn import_view(app: &RefAny, st: &OpmlImport) -> Dom {
    let mut children = vec![
        block(
            "font-size: 18px; font-weight: 600; padding-bottom: 8px;",
            text(tr("aznews-import-title")),
        ),
        kit::row(
            "aznews-file",
            flex_row(
                "gap: 6px; flex-grow: 1;",
                vec![
                    block(
                        "flex-grow: 1;",
                        input(
                            &st.path,
                            &t("aznews-opml-placeholder"),
                            ids::OPML_PATH,
                            app,
                            on_import_path,
                        ),
                    ),
                    button("aznews-choose", ids::OPML_CHOOSE, app, on_import_choose),
                    button("aznews-read-file", ids::OPML_READ, app, on_import_read),
                ],
            ),
        ),
    ];
    if st.reading {
        children.push(kit::note("aznews-reading-file"));
    }
    if !st.problem.is_empty() {
        children.push(problem_line(&st.problem, ids::OPML_SUMMARY));
    }
    if !st.rows.is_empty() {
        let new = st.rows.iter().filter(|r| !r.known).count();
        children.push(
            section_title(&t_args(
                "aznews-import-summary",
                &[
                    ("count", Arg::from(st.rows.len())),
                    ("new", Arg::from(new)),
                    ("known", Arg::from(st.rows.len() - new)),
                ],
            ))
            .with_id(ids::OPML_SUMMARY),
        );
        let mut rows = Dom::create_div()
            .with_id(ids::OPML_ROWS)
            .with_css("display: flex; flex-direction: column;");
        for (i, r) in st.rows.iter().enumerate() {
            let check = CheckBox::create(r.selected)
                .with_accessibility_name(r.sub.title.as_str())
                .with_on_toggle(
                    RefAny::new(ImportRowRef {
                        app: app.clone(),
                        index: i,
                    }),
                    on_import_toggle as CheckBoxOnToggleCallbackType,
                )
                .dom();
            let folder = if r.sub.folder.is_empty() {
                String::new()
            } else {
                format!(" \u{b7} {}", r.sub.folder)
            };
            rows.add_child(
                flex_row(
                    "gap: 8px; padding: 3px 0px; font-size: 13px;",
                    vec![
                        check,
                        column(
                            "flex-grow: 1; min-width: 0px;",
                            vec![
                                block("", text(format!("{}{folder}", r.sub.title))),
                                block("font-size: 11px; opacity: 0.7;", text(r.sub.url.as_str())),
                            ],
                        ),
                        block(
                            "font-size: 11px; opacity: 0.7;",
                            text(tr(if r.known {
                                "aznews-row-subscribed"
                            } else {
                                "aznews-row-new"
                            })),
                        ),
                    ],
                )
                .with_id(ids::opml_row(i)),
            );
        }
        children.push(rows);
    }
    let mut actions = Vec::new();
    if st.rows.iter().any(|r| r.selected) {
        actions.push(primary("aznews-import", ids::OPML_RUN, app, on_import_run));
    }
    actions.push(button("kit-button-cancel", ids::OPML_CANCEL, app, on_leave));
    children.push(flex_row("gap: 6px; padding-top: 12px;", actions));
    form_page(children).with_id(ids::OPML_IMPORT)
}

fn feed_page(s: &NewsApp, app: &RefAny, index: usize) -> Dom {
    let f = &s.library.feeds[index];
    let checked = if f.meta.checked == 0 {
        t("aznews-never")
    } else {
        ago(f.meta.checked, now_secs())
    };
    let mut children = vec![
        block(
            "font-size: 18px; font-weight: 600; padding-bottom: 8px;",
            text(f.name()),
        ),
        kit::row(
            "aznews-name",
            input(
                &f.sub.title,
                &t("aznews-feed-title-placeholder"),
                ids::FEED_TITLE,
                app,
                on_feed_title,
            ),
        ),
        kit::row(
            "aznews-folder",
            input(
                &f.sub.folder,
                &t("aznews-no-folder"),
                ids::FEED_FOLDER,
                app,
                on_feed_folder,
            ),
        ),
        kit::row("aznews-address", text(f.sub.url.as_str())),
        kit::row("aznews-website", text(f.meta.site.as_str())),
        kit::row("aznews-format", text(f.meta.kind.as_str())),
        kit::row(
            "aznews-articles",
            text(t_args(
                "aznews-articles-unread",
                &[
                    ("count", Arg::from(f.items.len())),
                    ("unread", Arg::from(s.library.unread(index))),
                ],
            )),
        ),
        kit::row(
            "aznews-followed",
            text(tr(if f.sub.paused {
                "aznews-followed-no"
            } else {
                "aznews-followed-yes"
            })),
        ),
        kit::row("aznews-last-asked", text(checked)),
    ];
    if !f.meta.error.is_empty() {
        children.push(problem_line(&refresh_failed(&f.meta), ids::ADD_PROBLEM));
    }
    let mut actions = vec![
        primary(
            "aznews-refresh-now",
            ids::FEED_REFRESH,
            app,
            on_feed_refresh,
        ),
        button(
            "aznews-show-articles",
            ids::FEED_PAGE,
            app,
            on_feed_articles,
        ),
    ];
    if s.confirm_unsubscribe {
        actions.push(
            Button::create(t("aznews-unsubscribe-delete"))
                .with_button_type(ButtonType::Danger)
                .with_on_click(
                    app.clone(),
                    on_unsubscribe_confirmed as ButtonOnClickCallbackType,
                )
                .dom()
                .with_id(ids::FEED_UNSUBSCRIBE_CONFIRM),
        );
    } else {
        actions.push(button(
            "aznews-unsubscribe",
            ids::FEED_UNSUBSCRIBE,
            app,
            on_unsubscribe,
        ));
    }
    actions.push(button("aznews-done", ids::FEED_DONE, app, on_leave));
    children.push(flex_row(
        "gap: 6px; padding-top: 12px; flex-wrap: wrap;",
        actions,
    ));
    form_page(children)
}

/// "The last refresh failed: ..." with the feed's error: a key of AzNews' own, said here with
/// the status the server answered, or the transport's or the parser's words.
fn refresh_failed(meta: &FeedMeta) -> String {
    let why = t_text(&fetch::failure(&meta.error, meta.status));
    t_args("aznews-refresh-failed", &[("why", Arg::from(why))])
}

/// The right side: the article list and the reading pane beside it (on a splitter), or the open
/// form.
fn main_pane(s: &NewsApp, app: &RefAny) -> Dom {
    match &s.reading {
        // Three columns with the source list: the articles, then the reader beside them.
        Reading::Article => SplitPane::create(
            SplitDirection::Horizontal,
            table::list_pane(s, app),
            reading_view(s, app),
        )
        .with_ratio(s.split_ratio)
        .with_on_resize(app.clone(), on_split_resize as SplitPaneOnResizeCallbackType)
        .dom(),
        Reading::AddFeed(st) => add_feed_view(app, st),
        Reading::Import(st) => import_view(app, st),
        Reading::Feed(id) => match s.library.feed_index(id) {
            Some(i) => feed_page(s, app, i),
            None => empty_reading(app),
        },
        Reading::Sources => sources::sources_page(s, app),
    }
}

// ==== Settings, the window ====

/// A settings choice of several labels (keys said in the window's language, or plain words).
fn choice(
    labels: Vec<String>,
    selected: usize,
    app: &RefAny,
    cb: SegmentedOnChangeCallbackType,
    id: AzString,
) -> Dom {
    Segmented::create(StringVec::from_vec(
        labels.iter().map(|l| l10n::label(l)).collect(),
    ))
    .with_selected_index(selected)
    .with_on_change(app.clone(), cb)
    .dom()
    .with_id(id)
}

fn switch(on: bool, app: &RefAny, cb: SwitchOnToggleCallbackType, id: AzString) -> Dom {
    Switch::create(on)
        .with_on_toggle(app.clone(), cb)
        .dom()
        .with_id(id)
}

fn settings_sections(s: &NewsApp, app: &RefAny) -> Vec<AppSection> {
    let st = &s.settings;
    let font = FONT_SIZES
        .iter()
        .position(|p| *p == st.font_px)
        .unwrap_or(2);
    let measure = MEASURES
        .iter()
        .position(|(_, px)| *px == st.measure_px)
        .unwrap_or(1);
    let pictures = Pictures::ALL
        .iter()
        .position(|p| *p == st.pictures)
        .unwrap_or(1);
    let every = REFRESH_EVERY
        .iter()
        .position(|(_, m)| *m == st.refresh_minutes)
        .unwrap_or(2);
    let keep = KEEP
        .iter()
        .position(|(_, d)| *d == st.keep_days)
        .unwrap_or(1);
    vec![
        AppSection {
            category: 0,
            title: "aznews-category-reading".to_string(),
            content: column(
                "",
                vec![
                    kit::row(
                        "aznews-font-size",
                        choice(
                            FONT_SIZES.iter().map(|p| format!("{p} px")).collect(),
                            font,
                            app,
                            on_set_font,
                            ids::SET_FONT_SIZE,
                        ),
                    ),
                    kit::row(
                        "aznews-line-width",
                        choice(
                            MEASURES.iter().map(|(l, _)| (*l).to_string()).collect(),
                            measure,
                            app,
                            on_set_measure,
                            ids::SET_LINE_WIDTH,
                        ),
                    ),
                    kit::row(
                        "aznews-paper",
                        choice(
                            vec![
                                "aznews-paper-theme".to_string(),
                                "aznews-paper-sepia".to_string(),
                            ],
                            usize::from(st.sepia),
                            app,
                            on_set_paper,
                            ids::SET_PAPER,
                        ),
                    ),
                    kit::row(
                        "aznews-pictures",
                        choice(
                            Pictures::ALL.iter().map(|p| p.label().to_string()).collect(),
                            pictures,
                            app,
                            on_set_pictures,
                            ids::SET_IMAGES,
                        ),
                    ),
                    kit::row(
                        "aznews-strip-tracking",
                        switch(st.strip_tracking, app, on_set_strip, ids::SET_STRIP_TRACKING),
                    ),
                    kit::note("aznews-reading-note"),
                ],
            ),
        },
        AppSection {
            category: 1,
            title: "aznews-category-refresh".to_string(),
            content: column(
                "",
                vec![
                    kit::row(
                        "aznews-refresh-on-start",
                        switch(st.refresh_on_start, app, on_set_refresh_start, ids::SET_REFRESH_START),
                    ),
                    kit::row(
                        "aznews-refresh-every",
                        choice(
                            REFRESH_EVERY.iter().map(|(l, _)| (*l).to_string()).collect(),
                            every,
                            app,
                            on_set_refresh_every,
                            ids::SET_REFRESH_EVERY,
                        ),
                    ),
                    kit::row(
                        "aznews-keep-articles",
                        choice(
                            KEEP.iter().map(|(l, _)| (*l).to_string()).collect(),
                            keep,
                            app,
                            on_set_keep,
                            ids::SET_KEEP_DAYS,
                        ),
                    ),
                    kit::note(&t_args(
                        "aznews-refresh-note",
                        &[(
                            "folder",
                            Arg::from(
                                azul_appkit::data::local_path(&s.data_root, store::APP_FOLDER)
                                    .display()
                                    .to_string(),
                            ),
                        )],
                    )),
                ],
            ),
        },
    ]
}

/// The window: the shell (or the settings page), the theme scope, the window keys.
extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // The window's language for every word this pass says.
    // Reading the mode makes a light / dark switch rebuild the window.
    let _mode = info.get_mode();
    let app = data.clone();
    let Some(guard) = data.downcast_ref::<NewsApp>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    let content = if kit::settings_open(&s.kit) {
        column(
            "flex-grow: 1; min-height: 0px;",
            vec![
                kit::title_row(SPEC.name),
                kit::settings_page_with_reload(
                    &s.kit,
                    settings_sections(s, &app),
                    &app,
                    reload_settings,
                ),
            ],
        )
    } else {
        OfficeShell::create()
            .with_title_row(kit::title_row(SPEC.name))
            .with_ribbon(toolbar::toolbar(s, &app))
            .with_pane(
                ShellPane::create(NAVIGATION_PANE, sidebar::sidebar(s, &app))
                    .with_kind(ShellPaneKind::Navigation)
                    .with_label(t("aznews-sources"))
                    .with_ratio(s.nav_ratio),
            )
            .with_pane(
                ShellPane::create(MAIN_PANE, main_pane(s, &app))
                    .with_kind(ShellPaneKind::Main)
                    .with_label(t("aznews-articles")),
            )
            .with_on_pane_resize(app.clone(), on_pane_resize as ShellOnPaneResizeCallbackType)
            .dom()
    };
    let root = column("flex-grow: 1; min-height: 0px;", vec![content]);
    // The theme scope's own body: no UA margin, the window's full height.
    ShellThemeScope::create(root)
        .with_accent(ShellThemeAccent::Clay)
        .body()
        .with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            app.clone(),
            on_close_requested,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app,
            on_key,
        )
}

/// The source list's width was dragged: kept for the next rebuild.
extern "C" fn on_pane_resize(
    mut data: RefAny,
    _info: CallbackInfo,
    pane: usize,
    ratio: f32,
) -> Update {
    if let Some(mut s) = data.downcast_mut::<NewsApp>() {
        if pane == 0 {
            s.nav_ratio = ratio;
        }
    }
    Update::DoNothing
}

/// The splitter between the article list and the reading pane was dragged: kept for the next
/// rebuild.
extern "C" fn on_split_resize(
    mut data: RefAny,
    _info: CallbackInfo,
    state: SplitPaneState,
) -> Update {
    if let Some(mut s) = data.downcast_mut::<NewsApp>() {
        s.split_ratio = state.ratio;
    }
    Update::DoNothing
}

// ==== Callbacks: files and threads ====

/// Runs `f` on the app's state; the window is rebuilt afterwards.
fn with_app(
    app: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut NewsApp, &mut CallbackInfo, &RefAny),
) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<NewsApp>() else {
        return Update::DoNothing;
    };
    f(&mut guard, info, &handle);
    // Whatever changed the list (a view, a search, a refresh), the magazine's cards in it ask
    // for their pictures.
    ask_card_pictures(&mut guard, info, &handle);
    Update::RefreshDom
}

/// The magazine's cards show this many of the list's pictures (the first in its order): one
/// picture job's worth.
const CARD_PICTURES: usize = jobs::MAX_PICTURES;

/// Whether the magazine's cards load their pictures: always, or after "Load pictures" while
/// pictures load on a click; never with pictures off.
fn card_pictures_on(s: &NewsApp) -> bool {
    match s.settings.pictures {
        Pictures::Always => true,
        Pictures::OnClick => s.card_pictures_allowed,
        Pictures::Never => false,
    }
}

/// Asks for the pictures of the magazine's first [`CARD_PICTURES`] cards not asked yet.
fn ask_card_pictures(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny) {
    if !s.settings.magazine || !card_pictures_on(s) || !s.loaded {
        return;
    }
    let mut order = s.list();
    s.library.sort(&mut order, s.settings.sort);
    let urls: Vec<String> = order
        .iter()
        .filter_map(|r| s.library.article(*r))
        .map(|item| item.image.trim().to_string())
        .filter(|u| links::is_web(u))
        .take(CARD_PICTURES)
        .filter(|u| {
            !s.pictures.contains(u) && !s.pictures_asked.contains(u) && !s.pictures_failed.contains(u)
        })
        .collect();
    for u in &urls {
        s.pictures_asked.insert(u.clone());
    }
    jobs::spawn_pictures(info, urls, app.clone(), on_picture_event);
}

fn write_files(s: &NewsApp, info: &mut CallbackInfo, app: &RefAny, jobs: Vec<FileJob>, tag: u64) {
    kit::spawn_file_jobs(info, &s.data_root, jobs, app.clone(), tag, on_files_done);
}

/// Writes one feed's marks.
fn save_state(s: &NewsApp, info: &mut CallbackInfo, app: &RefAny, feed: usize) {
    if let Some(f) = s.library.feeds.get(feed) {
        write_files(s, info, app, vec![store::state_job(f)], TAG_WRITE);
    }
}

/// Writes the subscription list.
fn save_list(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny) {
    write_list(s, info, app, TAG_WRITE);
}

/// Writes the subscription list as a job of `tag`.
fn write_list(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny, tag: u64) {
    s.list_dirty = false;
    let job = store::subscriptions_job(&s.library);
    write_files(s, info, app, vec![job], tag);
}

/// (Re)starts the "Refresh every ..." timer for the setting: the running one stops, a new one
/// starts unless the setting is off.
fn arm_refresh_timer(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny) {
    if let Some(id) = s.refresh_timer.take() {
        info.remove_timer(id);
    }
    if s.settings.refresh_minutes == 0 {
        return;
    }
    let every = u64::from(s.settings.refresh_minutes) * 60_000;
    let timer = Timer::create(app.clone(), on_refresh_timer, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(every)))
        .with_interval(Duration::System(SystemTimeDiff::from_millis(every)));
    let id = TimerId::unique();
    info.add_timer(id, timer);
    s.refresh_timer = Some(id);
}

/// The window is asked to close (its close button, the app's own): a feed page's renamed
/// title or folder is written when the page is left - so it is written now, and the window
/// closes once the write landed ([`on_files_done`], `TAG_CLOSING`).
extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<NewsApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    if s.closing {
        // The list is on its way: the window closes when it landed.
        info.prevent_window_close();
        return Update::DoNothing;
    }
    if !s.list_dirty {
        return Update::DoNothing;
    }
    eprintln!("[aznews] the window closes once the subscription list is written");
    s.closing = true;
    info.prevent_window_close();
    write_list(s, &mut info, &app, TAG_CLOSING);
    Update::DoNothing
}

/// Refreshes the feeds at `feeds` on a Thread (the sample's documentation addresses are not
/// asked: nothing answers there with a feed).
fn start_refresh(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny, feeds: Vec<usize>) {
    let jobs: Vec<RefreshJob> = feeds
        .into_iter()
        .filter_map(|i| s.library.feeds.get(i))
        .filter(|f| !links::is_documentation_host(&f.sub.url))
        .map(|f| RefreshJob {
            id: f.sub.id.clone(),
            url: f.sub.url.clone(),
            etag: f.meta.etag.clone(),
            last_modified: f.meta.last_modified.clone(),
        })
        .collect();
    if jobs.is_empty() {
        s.notice = t("aznews-nothing-to-refresh");
        return;
    }
    s.notice.clear();
    if s.refreshing == 0 {
        s.refresh_total = 0;
    }
    s.refreshing += jobs.len();
    s.refresh_total += jobs.len();
    jobs::spawn_refresh(info, jobs, app.clone(), on_refresh_event);
}

/// The feeds a "Get News" asks: every followed one.
fn followed_feeds(s: &NewsApp) -> Vec<usize> {
    s.library.followed()
}

/// Fetches the open article's pictures that are not in the cache yet (when they are allowed).
fn ask_pictures(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny) {
    let Some(r) = s.selected_ref() else {
        return;
    };
    let article = {
        let item = &s.library.feeds[r.feed].items[r.item];
        if !s.pictures_on(item) {
            return;
        }
        s.article_view(item)
    };
    let urls: Vec<String> = article
        .images
        .into_iter()
        .filter(|u| {
            !s.pictures.contains(u)
                && !s.pictures_asked.contains(u)
                && !s.pictures_failed.contains(u)
        })
        .collect();
    for u in &urls {
        s.pictures_asked.insert(u.clone());
    }
    jobs::spawn_pictures(info, urls, app.clone(), on_picture_event);
}

/// Opens an article: selected, marked read (its marks written), its pictures asked for.
fn select(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny, r: ArticleRef) {
    let Some(reference) = s.reference_of(r) else {
        return;
    };
    println!("AZNEWS_SELECTED {} {}", reference.0, reference.1);
    s.selected = Some(reference);
    s.reading = Reading::Article;
    s.confirm_unsubscribe = false;
    if s.library.set_read(r, true) {
        save_state(s, info, app, r.feed);
    }
    ask_pictures(s, info, app);
}

/// Leaves a form for the article (a feed page's changes to the list are written).
fn leave_form(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny) {
    if s.list_dirty {
        save_list(s, info, app);
    }
    s.reading = Reading::Article;
    s.confirm_unsubscribe = false;
    s.confirm_remove = None;
}

/// Marks the articles `refs` read and writes the marks of the feeds that changed; how many
/// were unread.
fn mark_read(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny, refs: &[ArticleRef]) -> usize {
    let unread = refs.iter().filter(|r| !s.library.is_read(**r)).count();
    let changed = s.library.mark_all_read(refs);
    let jobs: Vec<FileJob> = changed
        .iter()
        .filter_map(|&f| s.library.feeds.get(f).map(store::state_job))
        .collect();
    if !jobs.is_empty() {
        write_files(s, info, app, jobs, TAG_WRITE);
    }
    unread
}

/// Unsubscribes from the feed `id`: its files deleted, the list written, the view reset.
fn unsubscribe(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny, id: &str) {
    if s.library.unsubscribe(id).is_some() {
        println!("AZNEWS_UNSUBSCRIBED {id}");
        write_files(s, info, app, store::delete_jobs(id), TAG_WRITE);
        save_list(s, info, app);
    }
    if s.selected.as_ref().is_some_and(|(feed, _)| feed == id) {
        s.selected = None;
    }
    s.source_open.remove(id);
    s.confirm_unsubscribe = false;
    s.confirm_remove = None;
    let shown = match &s.view {
        View::Feed(feed) | View::Topic(feed, _) => feed == id,
        _ => false,
    };
    if shown {
        set_view(s, View::All);
    }
}

/// Follows the feed at `index` again, or stops following it: the list written; a feed followed
/// again is refreshed.
fn set_followed(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny, index: usize, on: bool) {
    if !s.library.set_paused(index, !on) {
        return;
    }
    let id = s.library.feeds[index].sub.id.clone();
    println!("AZNEWS_FOLLOW {id} {}", if on { "on" } else { "off" });
    s.notice = t_args(
        if on {
            "aznews-followed-again"
        } else {
            "aznews-no-longer-followed"
        },
        &[("name", Arg::from(s.library.feeds[index].name()))],
    );
    save_list(s, info, app);
    if on {
        start_refresh(s, info, app, vec![index]);
    }
}

extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<NewsApp>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    kit::on_window_created(&s.kit, &mut info);
    kit::spawn_file_jobs(
        &mut info,
        &s.data_root,
        store::load_jobs(),
        app.clone(),
        TAG_LOAD,
        on_files_done,
    );
    arm_refresh_timer(s, &mut info, &app);
    Update::DoNothing
}

/// "Refresh every ...": every followed feed, unless a refresh is running.
extern "C" fn on_refresh_timer(
    mut data: RefAny,
    mut info: TimerCallbackInfo,
) -> TimerCallbackReturn {
    let app = data.clone();
    let Some(mut s) = data.downcast_mut::<NewsApp>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    if !s.loaded || s.refreshing > 0 || s.settings.refresh_minutes == 0 {
        return TimerCallbackReturn::continue_unchanged();
    }
    let feeds = followed_feeds(&s);
    start_refresh(&mut s, &mut info.callback_info, &app, feeds);
    TimerCallbackReturn::continue_and_refresh_dom()
}

/// What the load jobs read: the library, the sample on an empty folder, the start screen.
fn after_load(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny, outcomes: Vec<FileOutcome>) {
    let mut subscriptions: Option<Vec<u8>> = None;
    let mut files = Vec::new();
    for outcome in outcomes {
        match outcome {
            FileOutcome::Got {
                result: Ok(bytes), ..
            } => subscriptions = bytes,
            FileOutcome::Got {
                result: Err(e),
                key,
            } => eprintln!("[aznews] {key}: {e}"),
            FileOutcome::GotAll {
                files: found,
                errors,
                ..
            } => {
                files = found;
                for e in errors {
                    eprintln!("[aznews] {e}");
                }
            }
            _ => {}
        }
    }
    let mut mint = azul_storage::ids::new_uuid;
    let loaded = store::load(subscriptions.as_deref(), &files, &mut mint);
    for p in &loaded.problems {
        eprintln!("[aznews] {p}");
    }
    if !loaded.problems.is_empty() {
        s.notice = t_args(
            "aznews-files-not-read",
            &[("count", Arg::from(loaded.problems.len()))],
        );
    }
    s.library = loaded.library;
    let mut sample_made = false;
    if s.library.feeds.is_empty() && s.sample {
        let now = now_secs();
        s.library = sample::sample_library(now);
        let mut jobs = vec![store::subscriptions_job(&s.library)];
        for f in &s.library.feeds {
            jobs.extend(store::feed_jobs(f));
        }
        write_files(s, info, app, jobs, TAG_SAMPLE);
        s.last_refresh = now - 600;
        sample_made = true;
    } else if loaded.minted {
        save_list(s, info, app);
    }
    s.loaded = true;
    let articles: usize = s.library.feeds.iter().map(|f| f.items.len()).sum();
    println!("AZNEWS_LOADED {} {articles}", s.library.feeds.len());
    match std::mem::take(&mut s.start_screen).as_str() {
        "add" => s.reading = Reading::AddFeed(AddFeed::default()),
        "import" => s.reading = Reading::Import(OpmlImport::default()),
        "sources" => s.reading = Reading::Sources,
        "feed" => {
            if let Some(f) = s.library.feeds.first() {
                s.reading = Reading::Feed(f.sub.id.clone());
            }
        }
        _ => {
            // The table's first article opens (and so is read), as in Mail's message view.
            if let Some(first) = s.ordered().first().copied() {
                select(s, info, app, first);
            }
        }
    }
    if let Some(path) = s.import_files.first().cloned() {
        s.import_files.clear();
        s.reading = Reading::Import(OpmlImport::default());
        read_import_file(s, info, app, &path);
    }
    if s.settings.refresh_on_start && !sample_made {
        let feeds = followed_feeds(s);
        start_refresh(s, info, app, feeds);
    }
}

/// The OPML file the import read.
fn import_file_read(s: &mut NewsApp, outcomes: Vec<FileOutcome>) {
    let Reading::Import(st) = &mut s.reading else {
        return;
    };
    st.reading = false;
    for outcome in outcomes {
        match outcome {
            FileOutcome::Got {
                result: Ok(Some(bytes)),
                ..
            } => match opml::parse(&bytes) {
                Ok(subs) => {
                    st.problem = if subs.is_empty() {
                        t("aznews-import-no-feed")
                    } else {
                        String::new()
                    };
                    st.rows = import_rows(subs, &s.library);
                    println!("AZNEWS_IMPORT_PREVIEW {}", st.rows.len());
                }
                // The one thing `opml::parse` finds wrong: the file is no OPML.
                Err(_) => st.problem = t("aznews-import-not-opml"),
            },
            FileOutcome::Got {
                result: Ok(None),
                key,
            } => st.problem = t_args("aznews-file-missing", &[("file", Arg::from(key))]),
            FileOutcome::Got { result: Err(e), .. } => {
                st.problem = t_args("aznews-file-unreadable", &[("why", Arg::from(e))]);
            }
            _ => {}
        }
    }
}

extern "C" fn on_files_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, info, handle| match reply.tag {
        TAG_LOAD => after_load(s, info, handle, reply.outcomes),
        TAG_IMPORT_FILE => import_file_read(s, reply.outcomes),
        _ => {
            let mut failed = 0;
            for outcome in &reply.outcomes {
                if let Some(e) = outcome.error() {
                    failed += 1;
                    eprintln!("[aznews] {e}");
                    continue;
                }
                if let FileOutcome::Put { key, .. } = outcome {
                    println!("AZNEWS_SAVED {key}");
                    if key.starts_with(EXPORTS_PREFIX) {
                        println!("AZNEWS_EXPORTED {key}");
                        let path = azul_appkit::data::local_path(&s.data_root, key);
                        s.notice = t_args(
                            "aznews-exported-to",
                            &[("path", Arg::from(path.display().to_string()))],
                        );
                    }
                }
            }
            if reply.tag == TAG_SAMPLE {
                println!("AZNEWS_SAMPLE_WRITTEN {}", reply.outcomes.len() - failed);
            }
            if failed > 0 {
                s.notice = t_args("aznews-files-not-written", &[("count", Arg::from(failed))]);
            }
            if reply.tag == TAG_CLOSING && s.closing {
                s.closing = false;
                if failed == 0 {
                    eprintln!("[aznews] the subscription list landed: the window closes");
                    info.close_window();
                } else {
                    // Not lost without a word: the window stays and says so; the next close
                    // quits without the list.
                    s.notice = t("aznews-list-not-written");
                }
            }
        }
    })
}

/// Where exports go (in the data tree, house rule).
const EXPORTS_PREFIX: &str = "news/exports/";

extern "C" fn on_refresh_event(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(event) = jobs::take::<RefreshEvent>(&mut msg) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, info, handle| match event {
        RefreshEvent::Done => {
            s.last_refresh = now_secs();
            println!("AZNEWS_REFRESH_DONE {}", s.library.unread_total());
        }
        RefreshEvent::Fetched { id, fetched, now } => {
            s.refreshing = s.refreshing.saturating_sub(1);
            let Some(i) = s.library.feed_index(&id) else {
                return;
            };
            let keep = s.settings.keep_days;
            let outcome = match fetched {
                Fetched::Feed {
                    feed,
                    etag,
                    last_modified,
                    status,
                } => {
                    let fresh = s.library.merge(i, feed, now, keep);
                    let meta = &mut s.library.feeds[i].meta;
                    meta.etag = etag;
                    meta.last_modified = last_modified;
                    meta.status = status;
                    fresh.to_string()
                }
                Fetched::NotModified { status } => {
                    let meta = &mut s.library.feeds[i].meta;
                    meta.checked = now;
                    meta.status = status;
                    meta.error.clear();
                    "304".to_string()
                }
                Fetched::Page { .. } => {
                    let meta = &mut s.library.feeds[i].meta;
                    meta.checked = now;
                    meta.error = fetch::ERROR_WEB_PAGE.to_string();
                    "error".to_string()
                }
                Fetched::Failed { status, error } => {
                    let meta = &mut s.library.feeds[i].meta;
                    meta.checked = now;
                    meta.status = status;
                    meta.error = error;
                    "error".to_string()
                }
            };
            println!("AZNEWS_REFRESHED {id} {outcome}");
            let jobs = store::feed_jobs(&s.library.feeds[i]);
            write_files(s, info, handle, jobs, TAG_WRITE);
        }
    })
}

extern "C" fn on_picture_event(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(event) = jobs::take::<PictureEvent>(&mut msg) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, info, _| {
        let PictureEvent { url, image, error } = event;
        s.pictures_asked.remove(&url);
        match image.and_then(|raw| ImageRef::create_rawimage(raw).into_option()) {
            Some(image) => {
                info.add_image_to_cache(url.as_str(), image);
                println!("AZNEWS_PICTURE {url}");
                s.pictures.insert(url);
            }
            None => {
                eprintln!("[aznews] picture {url} not shown: {error}");
                s.pictures_failed.insert(url);
            }
        }
    })
}

/// The full text's button: shows the full text (fetching the page the first time, or again
/// after a failure), or goes back to the feed's text.
extern "C" fn on_full_text(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let Some(r) = s.selected_ref() else {
            return;
        };
        let id = s.library.feeds[r.feed].items[r.item].id.clone();
        if s.full_shown.remove(&id) {
            return;
        }
        match s.full_text.get(&id) {
            Some(FullText::Page { .. }) => {
                s.full_shown.insert(id);
                ask_pictures(s, info, handle);
            }
            Some(FullText::Loading | FullText::NoStory) => {}
            None | Some(FullText::Failed(_)) => {
                let Some(url) = s.selected_link() else {
                    return;
                };
                s.full_text.insert(id.clone(), FullText::Loading);
                jobs::spawn_page(info, id, url, handle.clone(), on_page_event);
            }
        }
    })
}

/// An article's web page came: its story is shown when it holds one.
extern "C" fn on_page_event(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(event) = jobs::take::<PageEvent>(&mut msg) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, info, handle| {
        let PageEvent { item, url, html } = event;
        let state = match html {
            Ok(html) => match reader::full_article(&html, &url, false, false, "") {
                Some(story) => {
                    println!("AZNEWS_FULL_TEXT {item} {}", story.words);
                    s.full_shown.insert(item.clone());
                    FullText::Page { url, html }
                }
                None => {
                    println!("AZNEWS_FULL_TEXT {item} none");
                    FullText::NoStory
                }
            },
            Err(why) => {
                eprintln!("[aznews] no full text for {item}: {why}");
                FullText::Failed(why)
            }
        };
        s.full_text.insert(item.clone(), state);
        let open = s.selected.as_ref().is_some_and(|(_, id)| *id == item);
        if open && s.full_shown.contains(&item) {
            ask_pictures(s, info, handle);
        }
    })
}

// ==== Podcasts ====

/// Plays the episode at `url` (from where it was left), in the bar over the reading pane.
fn play_episode(
    s: &mut NewsApp,
    info: &mut CallbackInfo,
    app: &RefAny,
    url: String,
    title: String,
    feed: String,
) {
    if s.episode.as_ref().is_some_and(|e| e.url == url) {
        // The episode playing: its chip plays it on (after a pause).
        if let Some(p) = s.player.as_ref() {
            p.play();
        }
        return;
    }
    remember_position(s);
    let from = s.positions.get(&url).copied().unwrap_or(0.0);
    let player = s.player.get_or_insert_with(AudioPlayer::create);
    let track = player.preload_url(AzString::from(url.as_str()), from);
    player.play();
    println!("AZNEWS_EPISODE {url} {from:.1}");
    s.episode_state = AudioPlayerState::default();
    s.episode_state.position_s = from;
    s.episode = Some(Episode {
        url,
        title,
        feed,
        track,
    });
    if s.episode_timer.is_none() {
        let timer = Timer::create(app.clone(), on_episode_tick, info.get_system_time_fn())
            .with_interval(Duration::System(SystemTimeDiff::from_millis(EPISODE_TICK_MS)));
        let id = TimerId::unique();
        info.add_timer(id, timer);
        s.episode_timer = Some(id);
    }
}

/// Where the episode playing was left, kept for its next play (a finished one starts over).
fn remember_position(s: &mut NewsApp) {
    let Some(episode) = s.episode.as_ref() else {
        return;
    };
    let state = &s.episode_state;
    if state.finished {
        s.positions.remove(&episode.url);
    } else if state.track == episode.track && state.position_s > 0.0 {
        s.positions.insert(episode.url.clone(), state.position_s);
    }
}

extern "C" fn on_episode_toggle(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        if let Some(p) = s.player.as_ref() {
            if s.episode_state.finished {
                p.seek(0.0);
                p.play();
            } else {
                p.toggle();
            }
        }
    })
}

extern "C" fn on_episode_stop(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        remember_position(s);
        if let Some(p) = s.player.as_ref() {
            p.stop();
        }
        s.episode = None;
        // The timer sees no episode at its next tick and ends.
    })
}

extern "C" fn on_episode_seek(mut data: RefAny, _info: CallbackInfo, state: SeekBarState) -> Update {
    let Some(s) = data.downcast_mut::<NewsApp>() else {
        return Update::DoNothing;
    };
    if !state.dragging {
        if let Some(p) = s.player.as_ref() {
            p.seek(state.position_s);
        }
    }
    Update::DoNothing
}

/// Every [`EPISODE_TICK_MS`]: the bar follows the player in place (the seek bar, the times);
/// the window is rebuilt when it starts, pauses, ends or fails.
extern "C" fn on_episode_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut guard) = data.downcast_mut::<NewsApp>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let s = &mut *guard;
    let (Some(episode), Some(player)) = (s.episode.clone(), s.player.as_ref()) else {
        s.episode_timer = None;
        return TimerCallbackReturn::terminate_and_refresh_dom();
    };
    let state = player.get_state();
    if state.failed_track != 0 && state.failed_track == episode.track {
        let why = player
            .error_message()
            .into_option()
            .map_or_else(String::new, |w| w.as_str().to_string());
        eprintln!("[aznews] the episode {} does not play: {why}", episode.url);
        s.notice = t_args("aznews-episode-failed", &[("why", Arg::from(why))]);
        s.episode = None;
        s.episode_timer = None;
        return TimerCallbackReturn::terminate_and_refresh_dom();
    }
    if state.track != episode.track {
        // The player has not taken the episode yet.
        return TimerCallbackReturn::continue_unchanged();
    }
    let before = s.episode_state;
    s.episode_state = state;
    let changed = state.playing != before.playing
        || state.finished != before.finished
        || state.track != before.track
        || (state.duration_s > 0.0) != (before.duration_s > 0.0);
    if changed {
        let word = if state.finished {
            "finished"
        } else if state.playing {
            "playing"
        } else {
            "paused"
        };
        println!("AZNEWS_EPISODE_STATE {word} {:.1}", state.position_s);
    }
    if state.playing || state.finished {
        remember_position(s);
    }
    let cb = &mut info.callback_info;
    if let Some(seek) = cb.get_node_id_by_marker(ids::EPISODE_SEEK).into_option() {
        SeekBar::update_position(*cb, seek, state.position_s);
    }
    let elapsed = SeekBar::media_time(state.position_s).as_str().to_string();
    if elapsed != s.episode_elapsed {
        if let Some(node) = cb.get_node_id_by_marker(ids::EPISODE_ELAPSED).into_option() {
            cb.change_node_text(node, AzString::from(elapsed.as_str()));
        }
        s.episode_elapsed = elapsed;
    }
    let total = SeekBar::media_time(state.duration_s).as_str().to_string();
    if total != s.episode_total {
        if let Some(node) = cb.get_node_id_by_marker(ids::EPISODE_TOTAL).into_option() {
            cb.change_node_text(node, AzString::from(total.as_str()));
        }
        s.episode_total = total;
    }
    if changed {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

extern "C" fn on_find_event(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(event) = jobs::take::<FindEvent>(&mut msg) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, _info, _| {
        let Reading::AddFeed(st) = &mut s.reading else {
            return;
        };
        if st.input.trim() != event.input.trim() {
            // An answer for what was typed before: a newer Find is on its way.
            return;
        }
        st.finding = false;
        match event.result {
            Ok(candidates) => {
                println!("AZNEWS_FOUND {}", candidates.len());
                st.problem.clear();
                st.chosen = 0;
                st.candidates = candidates;
            }
            Err(problem) => {
                println!("AZNEWS_FOUND 0");
                st.problem = t_text(&problem);
                st.candidates.clear();
            }
        }
    })
}

// ==== Callbacks: the view, the search, mark all ====

/// Shows `view` in the table (its source's section opens).
fn set_view(s: &mut NewsApp, view: View) {
    if let View::Feed(id) | View::Topic(id, _) = &view {
        s.source_open.insert(id.clone(), true);
    }
    s.view = view;
    s.confirm_mark_all = false;
    println!("AZNEWS_VIEW {}", s.list().len());
}

extern "C" fn on_search(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let query = state.get_text().as_str().to_string();
    let update = with_app(&mut data, &mut info, |s, info, handle| {
        if !matches!(s.reading, Reading::Article) {
            leave_form(s, info, handle);
        }
        s.query = query;
        println!("AZNEWS_VIEW {}", s.list().len());
    });
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_filter(mut data: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        s.unread_only = state.selected_index == 1;
        println!("AZNEWS_VIEW {}", s.list().len());
    })
}

/// List / Magazine over the articles (kept in the settings).
extern "C" fn on_layout_change(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: SegmentedState,
) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        let magazine = state.selected_index == 1;
        if magazine == s.settings.magazine {
            return;
        }
        s.settings.magazine = magazine;
        let value = if magazine { "magazine" } else { "list" };
        azul_appkit::ui::set_value(&s.kit, info, "layout", value);
        println!("AZNEWS_LAYOUT {value}");
    })
}

/// "Load pictures" over the magazine (pictures load on a click): its cards' pictures, for
/// this session.
extern "C" fn on_load_card_pictures(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        s.card_pictures_allowed = true;
        // `with_app` asks for them once this returns.
    })
}

/// "Mark all as read": asked first, over the table.
extern "C" fn on_mark_all(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        leave_form(s, info, handle);
        s.confirm_mark_all = true;
    })
}

extern "C" fn on_mark_all_no(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        s.confirm_mark_all = false
    })
}

extern "C" fn on_mark_all_yes(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        s.confirm_mark_all = false;
        let list = s.list();
        let unread = mark_read(s, info, handle, &list);
        println!("AZNEWS_MARKED_ALL {unread}");
        s.notice = t_args("aznews-marked-read", &[("count", Arg::from(unread))]);
    })
}

// ==== Callbacks: the article ====

/// The open article's place in the table and the next / previous one (scrolled into view).
fn step(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny, forward: bool) {
    let list = s.ordered();
    if let Some(r) = s.library.next(&list, s.selected_ref(), forward) {
        select(s, info, app, r);
        table::reveal_selected(s, info);
    }
}

extern "C" fn on_prev(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        step(s, info, handle, false)
    })
}

extern "C" fn on_next(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        step(s, info, handle, true)
    })
}

extern "C" fn on_star(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        if let Some(r) = s.selected_ref() {
            s.library.toggle_star(r);
            save_state(s, info, handle, r.feed);
        }
    })
}

extern "C" fn on_later(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        if let Some(r) = s.selected_ref() {
            s.library.toggle_later(r);
            save_state(s, info, handle, r.feed);
        }
    })
}

extern "C" fn on_toggle_read(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        if let Some(r) = s.selected_ref() {
            let read = s.library.is_read(r);
            s.library.set_read(r, !read);
            save_state(s, info, handle, r.feed);
        }
    })
}

extern "C" fn on_open_original(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        let Some(link) = s.selected_link() else {
            return;
        };
        if let Err(e) = azul_appkit::files::open_external(&link) {
            s.notice = e;
        }
    })
}

/// "Copy Link": the open article's address on the clipboard (to share it anywhere).
extern "C" fn on_copy_link(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        let Some(link) = s.selected_link() else {
            s.notice = t("aznews-no-link");
            return;
        };
        info.set_clipboard_content(ClipboardContent {
            plain_text: AzString::from(link.as_str()),
            styled_runs: StyledTextRunVec::create(),
            html: OptionString::None,
            files: azul::vec::StringVec::create(),
            image: azul::option::OptionU8Vec::None,
            link: azul::option::OptionString::None,
            concealed: false,
        });
        println!("AZNEWS_COPIED {link}");
        s.notice = t("aznews-link-copied");
    })
}

extern "C" fn on_reading_event(
    mut data: RefAny,
    mut info: CallbackInfo,
    event: ReadingPaneEvent,
) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| match event.kind {
        ReadingPaneEventKind::LoadImages => {
            if let Some(id) = s.selected.as_ref().map(|(_, item)| item.clone()) {
                s.pictures_allowed.insert(id);
                ask_pictures(s, info, handle);
            }
        }
        // The feed's name: its page.
        ReadingPaneEventKind::Sender => {
            if let Some((feed, _)) = s.selected.clone() {
                s.reading = Reading::Feed(feed);
            }
        }
        ReadingPaneEventKind::Attachment => {
            let Some(r) = s.selected_ref() else {
                return;
            };
            let feed = &s.library.feeds[r.feed];
            let item = &feed.items[r.item];
            let Some(file) = item.enclosures.get(event.index).cloned() else {
                return;
            };
            if file.is_sound() {
                let title = title_of(item);
                let feed_name = feed.name().to_string();
                play_episode(s, info, handle, file.url, title, feed_name);
            } else if let Err(e) = azul_appkit::files::open_external(&file.url) {
                s.notice = e;
            }
        }
        ReadingPaneEventKind::People => {}
    })
}

// ==== Callbacks: Add feed ====

extern "C" fn on_add_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        leave_form(s, info, handle);
        let folder = match &s.view {
            View::Folder(f) => f.clone(),
            View::Feed(id) | View::Topic(id, _) => s
                .library
                .feed_index(id)
                .map_or_else(String::new, |i| s.library.feeds[i].sub.folder.clone()),
            _ => String::new(),
        };
        s.reading = Reading::AddFeed(AddFeed {
            folder,
            ..AddFeed::default()
        });
    })
}

extern "C" fn on_leave(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        leave_form(s, info, handle)
    })
}

extern "C" fn on_add_input(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let update = with_app(&mut data, &mut info, |s, _info, _| {
        if let Reading::AddFeed(st) = &mut s.reading {
            st.input = text;
        }
    });
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_add_folder(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let update = with_app(&mut data, &mut info, |s, _info, _| {
        if let Reading::AddFeed(st) = &mut s.reading {
            st.folder = text;
        }
    });
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_add_find(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let Reading::AddFeed(st) = &mut s.reading else {
            return;
        };
        if st.input.trim().is_empty() {
            st.problem = t("aznews-type-address");
            return;
        }
        st.finding = true;
        st.problem.clear();
        st.candidates.clear();
        let input = st.input.trim().to_string();
        jobs::spawn_find(info, input, handle.clone(), on_find_event);
    })
}

extern "C" fn on_add_pick(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data
        .downcast_ref::<PickRef>()
        .map(|p| (p.app.clone(), p.index))
    else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |s, _info, _| {
        if let Reading::AddFeed(st) = &mut s.reading {
            st.chosen = index;
        }
    })
}

extern "C" fn on_add_subscribe(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let (candidate, folder) = match &s.reading {
            Reading::AddFeed(st) => match st.candidates.get(st.chosen) {
                Some(c) => (c.clone(), st.folder.trim().to_string()),
                None => return,
            },
            _ => return,
        };
        let Candidate {
            url,
            link_title,
            feed,
            etag,
            last_modified,
        } = candidate;
        let id = azul_storage::ids::new_uuid();
        let title = if !feed.title.is_empty() {
            feed.title.clone()
        } else if !link_title.is_empty() {
            link_title
        } else {
            url.clone()
        };
        let index = s.library.subscribe(Subscription {
            id: id.clone(),
            title,
            url: url.clone(),
            site: feed.site.clone(),
            folder,
            paused: false,
        });
        let feed_id = s.library.feeds[index].sub.id.clone();
        if feed_id == id {
            let keep = s.settings.keep_days;
            s.library.merge(index, feed, now_secs(), keep);
            let meta = &mut s.library.feeds[index].meta;
            meta.etag = etag;
            meta.last_modified = last_modified;
            meta.status = 200;
        }
        println!("AZNEWS_SUBSCRIBED {feed_id} {url}");
        let mut jobs = vec![store::subscriptions_job(&s.library)];
        jobs.extend(store::feed_jobs(&s.library.feeds[index]));
        write_files(s, info, handle, jobs, TAG_WRITE);
        s.reading = Reading::Article;
        set_view(s, View::Feed(feed_id));
    })
}

// ==== Callbacks: OPML ====

extern "C" fn on_import_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        leave_form(s, info, handle);
        s.reading = Reading::Import(OpmlImport::default());
    })
}

extern "C" fn on_import_path(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let update = with_app(&mut data, &mut info, |s, _info, _| {
        if let Reading::Import(st) = &mut s.reading {
            st.path = text;
        }
    });
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

/// Reads an OPML file the user named (outside the data tree) on a Thread.
fn read_import_file(s: &mut NewsApp, info: &mut CallbackInfo, app: &RefAny, path: &Path) {
    let Reading::Import(st) = &mut s.reading else {
        return;
    };
    st.path = path.display().to_string();
    st.rows.clear();
    st.problem.clear();
    if kit::spawn_outside_read(info, path, app.clone(), TAG_IMPORT_FILE, on_files_done) {
        st.reading = true;
    } else {
        st.problem = t_args(
            "aznews-not-a-file",
            &[("path", Arg::from(path.display().to_string()))],
        );
    }
}

extern "C" fn on_import_read(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let path = match &s.reading {
            Reading::Import(st) => st.path.trim().to_string(),
            _ => return,
        };
        if path.is_empty() {
            if let Reading::Import(st) = &mut s.reading {
                st.problem = t("aznews-type-path");
            }
            return;
        }
        read_import_file(s, info, handle, &PathBuf::from(path));
    })
}

extern "C" fn on_import_choose(mut data: RefAny, _info: CallbackInfo) -> Update {
    let app = data.clone();
    if data.downcast_ref::<NewsApp>().is_none() {
        return Update::DoNothing;
    }
    let _request = FileDialog::open_file(
        t("aznews-import-dialog"),
        OptionString::None,
        OptionFileTypeList::None,
        app,
        on_import_file_picked,
    );
    Update::DoNothing
}

extern "C" fn on_import_file_picked(
    mut data: RefAny,
    mut info: CallbackInfo,
    result: RefAny,
) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing;
    };
    let path = PathBuf::from(path.as_string().as_str());
    with_app(&mut data, &mut info, |s, info, handle| {
        read_import_file(s, info, handle, &path)
    })
}

extern "C" fn on_import_toggle(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: CheckBoxState,
) -> Update {
    let Some((mut app, index)) = data
        .downcast_ref::<ImportRowRef>()
        .map(|r| (r.app.clone(), r.index))
    else {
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

extern "C" fn on_import_run(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let rows = match &s.reading {
            Reading::Import(st) => st.rows.clone(),
            _ => return,
        };
        let before = s.library.feeds.len();
        for row in rows.into_iter().filter(|r| r.selected && !r.known) {
            let mut sub = row.sub;
            sub.id = azul_storage::ids::new_uuid();
            s.library.subscribe(sub);
        }
        let added: Vec<usize> = (before..s.library.feeds.len()).collect();
        println!("AZNEWS_IMPORTED {}", added.len());
        s.notice = t_args("aznews-imported", &[("count", Arg::from(added.len()))]);
        save_list(s, info, handle);
        s.reading = Reading::Article;
        let followed: Vec<usize> = added
            .into_iter()
            .filter(|&i| !s.library.feeds[i].sub.paused)
            .collect();
        start_refresh(s, info, handle, followed);
    })
}

extern "C" fn on_export(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let key = format!("{EXPORTS_PREFIX}subscriptions-{}.opml", now_secs());
        let bytes = opml::write(&s.library.subscriptions(), store::OPML_TITLE).into_bytes();
        write_files(
            s,
            info,
            handle,
            vec![FileJob::Put { key, bytes }],
            TAG_WRITE,
        );
    })
}

// ==== Callbacks: a feed's page, the sources page ====

/// The feed of the page that is open.
fn page_feed(s: &NewsApp) -> Option<usize> {
    match &s.reading {
        Reading::Feed(id) => s.library.feed_index(id),
        _ => None,
    }
}

extern "C" fn on_feed_title(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let update = with_app(&mut data, &mut info, |s, _info, _| {
        if let Some(i) = page_feed(s) {
            s.library.feeds[i].sub.title = text;
            s.list_dirty = true;
        }
    });
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_feed_folder(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let text = state.get_text().as_str().trim().to_string();
    let update = with_app(&mut data, &mut info, |s, _info, _| {
        if let Some(i) = page_feed(s) {
            s.library.feeds[i].sub.folder = text;
            s.list_dirty = true;
        }
    });
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_feed_refresh(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        if let Some(i) = page_feed(s) {
            start_refresh(s, info, handle, vec![i]);
        }
    })
}

extern "C" fn on_feed_articles(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let Some(id) = page_feed(s).map(|i| s.library.feeds[i].sub.id.clone()) else {
            return;
        };
        leave_form(s, info, handle);
        set_view(s, View::Feed(id));
    })
}

extern "C" fn on_unsubscribe(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        s.confirm_unsubscribe = true
    })
}

extern "C" fn on_unsubscribe_confirmed(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        let Some(id) = page_feed(s).map(|i| s.library.feeds[i].sub.id.clone()) else {
            return;
        };
        unsubscribe(s, info, handle, &id);
        s.reading = Reading::Article;
        set_view(s, View::All);
    })
}

/// The sources page (the toolbar's "Sources", the actions menu).
extern "C" fn on_sources_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        leave_form(s, info, handle);
        s.reading = Reading::Sources;
    })
}

// ==== Callbacks: toolbar, settings, keys ====

/// "Get News": every followed feed.
extern "C" fn on_refresh(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        if s.refreshing == 0 {
            let feeds = followed_feeds(s);
            start_refresh(s, info, handle, feeds);
        }
    })
}

/// Cancel on the settings page put the settings back: the app's copy follows (and the refresh
/// timer, when its interval changed back).
fn reload_settings(app: &mut RefAny, info: &mut CallbackInfo, settings: &AppSettings) {
    let read = Settings::read(&|key| settings.get(key).map(str::to_string));
    let _update = with_app(app, info, |s, info, handle| {
        let rearm = s.settings.refresh_minutes != read.refresh_minutes;
        s.settings = read;
        if rearm {
            arm_refresh_timer(s, info, handle);
        }
    });
}

extern "C" fn on_open_settings(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |s, _info, _| {
        kit::open_settings(&s.kit, None)
    })
}

extern "C" fn on_set_font(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: SegmentedState,
) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        if let Some(px) = FONT_SIZES.get(state.selected_index) {
            s.settings.font_px = *px;
            kit::set_value(&s.kit, info, "font", &px.to_string());
        }
    })
}

extern "C" fn on_set_measure(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: SegmentedState,
) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        if let Some((_, px)) = MEASURES.get(state.selected_index) {
            s.settings.measure_px = *px;
            kit::set_value(&s.kit, info, "measure", &px.to_string());
        }
    })
}

extern "C" fn on_set_paper(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: SegmentedState,
) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        s.settings.sepia = state.selected_index == 1;
        kit::set_value(
            &s.kit,
            info,
            "paper",
            if s.settings.sepia { "sepia" } else { "theme" },
        );
    })
}

extern "C" fn on_set_pictures(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: SegmentedState,
) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        if let Some(p) = Pictures::ALL.get(state.selected_index) {
            s.settings.pictures = *p;
            kit::set_value(&s.kit, info, "pictures", p.key());
        }
    })
}

fn flag(on: bool) -> &'static str {
    if on {
        "true"
    } else {
        "false"
    }
}

extern "C" fn on_set_strip(mut data: RefAny, mut info: CallbackInfo, state: SwitchState) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        s.settings.strip_tracking = state.checked;
        kit::set_value(&s.kit, info, "strip", flag(state.checked));
    })
}

extern "C" fn on_set_refresh_start(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: SwitchState,
) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        s.settings.refresh_on_start = state.checked;
        kit::set_value(&s.kit, info, "refresh_start", flag(state.checked));
    })
}

extern "C" fn on_set_refresh_every(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: SegmentedState,
) -> Update {
    with_app(&mut data, &mut info, |s, info, handle| {
        if let Some((_, minutes)) = REFRESH_EVERY.get(state.selected_index) {
            s.settings.refresh_minutes = *minutes;
            kit::set_value(&s.kit, info, "refresh_every", &minutes.to_string());
            // The new interval takes effect now, not at the next start.
            arm_refresh_timer(s, info, handle);
        }
    })
}

extern "C" fn on_set_keep(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: SegmentedState,
) -> Update {
    with_app(&mut data, &mut info, |s, info, _| {
        if let Some((_, days)) = KEEP.get(state.selected_index) {
            s.settings.keep_days = *days;
            kit::set_value(&s.kit, info, "keep", &days.to_string());
        }
    })
}

extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit_ref) = data.downcast_ref::<NewsApp>().map(|s| s.kit.clone()) else {
        return Update::DoNothing;
    };
    if let Some(update) = kit::handle_key(&kit_ref, &mut info) {
        return update;
    }
    if kit::settings_open(&kit_ref) {
        return Update::DoNothing;
    }
    let Some(key) = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option()
    else {
        return Update::DoNothing;
    };
    let m = info.get_key_modifiers();
    let command = m.primary_down();
    use azul::dom::VirtualKeyCode as K;
    if command {
        return match key {
            K::N => {
                info.prevent_default();
                on_add_open(data, info)
            }
            K::O => {
                info.prevent_default();
                on_import_open(data, info)
            }
            K::E => {
                info.prevent_default();
                on_export(data, info)
            }
            _ => Update::DoNothing,
        };
    }
    if key == K::Escape {
        return with_app(&mut data, &mut info, |s, info, handle| {
            s.confirm_mark_all = false;
            leave_form(s, info, handle);
        });
    }
    // Typing "j" into the search box types a "j"; a button or the list with the focus (a click
    // leaves it there) takes no letters, so they are the articles' keys. The arrows are the
    // focused node's own.
    let focused = info.get_focused_node().into_option();
    let free = focused.is_none();
    if focused.is_some_and(|node| info.get_node_cursor_position(node).into_option().is_some()) {
        return Update::DoNothing;
    }
    match key {
        K::J => on_next(data, info),
        K::K => on_prev(data, info),
        K::Down if free => on_next(data, info),
        K::Up if free => on_prev(data, info),
        K::S => on_star(data, info),
        K::M => on_toggle_read(data, info),
        K::L => on_later(data, info),
        K::O => on_open_original(data, info),
        K::R => on_refresh(data, info),
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
mod tests {
    //! The parts of the window that are plain data.

    use super::*;

    #[test]
    fn ages_read_like_the_list_says_them() {
        let _words = crate::l10n::in_english();
        let now = 1_790_856_000;
        assert_eq!(age(now - 10, now), "now");
        assert_eq!(age(now - 5 * 60, now), "5 min");
        assert_eq!(age(now - 2 * 3_600 - 5, now), "2 h");
        assert_eq!(age(now - 3 * DAY, now), "3 d");
        assert_eq!(age(now + 600, now), "now", "a date in the future is now");
        assert_eq!(
            age(now - 40 * DAY, now).len(),
            10,
            "a date: {}",
            age(now - 40 * DAY, now)
        );
    }

    #[test]
    fn the_activity_says_when_the_feeds_were_last_asked() {
        let _words = crate::l10n::in_english();
        let now = 1_790_856_000;
        assert_eq!(updated_line(0, now), "Not refreshed yet");
        assert_eq!(updated_line(now - 5, now), "Updated just now");
        assert_eq!(updated_line(now - 5 * 60, now), "Updated 5 min ago");
        assert!(
            !updated_line(now - 40 * DAY, now).ends_with(" ago"),
            "a date is no age: {}",
            updated_line(now - 40 * DAY, now)
        );
    }

    #[test]
    fn settings_are_read_back_inside_what_is_offered() {
        let values = |key: &str| -> Option<String> {
            match key {
                "font" => Some("22".into()),
                "measure" => Some("999".into()),
                "paper" => Some("sepia".into()),
                "pictures" => Some("always".into()),
                "strip" => Some("false".into()),
                "refresh_every" => Some("15".into()),
                "keep" => Some("banana".into()),
                "sort" => Some("title-asc".into()),
                _ => None,
            }
        };
        let s = Settings::read(&values);
        assert_eq!(s.font_px, 22);
        assert_eq!(s.measure_px, 680, "not offered: the default");
        assert!(s.sepia);
        assert_eq!(s.pictures, Pictures::Always);
        assert!(!s.strip_tracking);
        assert!(s.refresh_on_start, "unset: the default");
        assert_eq!(s.refresh_minutes, 15);
        assert_eq!(s.keep_days, 30);
        assert_eq!(
            s.sort,
            Sort {
                key: SortKey::Title,
                descending: false,
            }
        );
        assert_eq!(
            Settings::read(&|_: &str| -> Option<String> { None }),
            Settings::default()
        );
    }

    #[test]
    fn the_table_order_round_trips_through_its_setting() {
        for key in SortKey::ALL {
            for descending in [false, true] {
                let sort = Sort { key, descending };
                assert_eq!(parse_sort(Some(sort_value(sort).as_str())), sort);
            }
        }
        assert_eq!(sort_value(Sort::default()), "date-desc");
        assert_eq!(parse_sort(None), Sort::default());
        assert_eq!(parse_sort(Some("nonsense")), Sort::default());
        assert_eq!(
            parse_sort(Some("unread-sideways")),
            Sort {
                key: SortKey::Unread,
                descending: true,
            },
            "an unknown direction: the column's own"
        );
    }

    #[test]
    fn an_import_preview_marks_what_is_subscribed_already() {
        let lib = sample::sample_library(1_790_856_000);
        let known = lib.feeds[0].sub.clone();
        let rows = import_rows(
            vec![
                known.clone(),
                Subscription {
                    id: "x".into(),
                    title: "New".into(),
                    url: "https://new.example.org/feed".into(),
                    ..Subscription::default()
                },
            ],
            &lib,
        );
        assert!(rows[0].known && !rows[0].selected);
        assert!(!rows[1].known && rows[1].selected);
        assert_eq!(rows[1].sub.id, "", "an id from another file is not ours");
    }
}
