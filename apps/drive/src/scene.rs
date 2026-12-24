//! AzDrive's whole state as a scene: fake drives, the open folder's rows, the view, the tabs, a search, the command line's
//! output, a preview and one dialog - as JSON, in the envelope of `azul_appkit::app_state` (kind `azdrive`).
//!
//! The e2e runner sets it with `setup.app_state`, the website's pictures are made from it, and no file of the user, no
//! configured drive, no keyring and no network is read for it. The state that comes out of a scene is a whole
//! [`DriveState`] made by [`DriveState::new`], the way the window's start makes one, with these parts from fixtures:
//!
//! - the folders: a sandbox folder (the scene's `sandbox`, else a private folder of scratch) holds the home, data,
//!   downloads and cache folders, and the drives file's place. Nothing is listed from them: the rows are the scene's;
//! - the kit: made over [`KitWorld::sandbox`], so it reads no variable, no shared config and no data of an older build;
//! - the keyring: its gate is the one the start makes, closed. A scene never opens it, and no row of a scene needs it;
//! - the drives: [`Slot::new`] of each entry, never opened (no secret, no transport).
//!
//! Not in a scene (the state keeps its start values): jobs and timers, transfers and their queue, the undo list, the
//! clipboard, thumbnails, Azlin drives' sessions, the sync, the recovery and encryption dialogs. A dialog other than the
//! Add drive form is written as no dialog. `to_scene` writes what `from_scene` reads, so a state made from a scene
//! writes the scene back (`check_state_type` in the tests).
//!
//! The listing of the window's own start (its jobs) may still answer after a scene was set: the state a scene makes
//! counts its listings from [`SCENE_SERIAL`], so an answer for an older one is dropped by the rule that drops it already.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};

use azul::{
    image::{ImageRef, RawImage},
    vec::U8VecRef,
};
use azul_appkit::{
    app_state::SceneState,
    ui::{create_kit_in, KitWorld},
    AppArgs,
};
use azul_storage::config::{DriveEntry, DriveLocation};
use serde::{Deserialize, Serialize};

use crate::{
    add_drive::{AddDialog, AddPage},
    browse::{self, Entry, Place, Sort},
    find::{FindEnd, FindState, Found, FoundLine},
    jobs::PreviewContent,
    keyrings,
    location_tabs::{LocationTabs, TabState},
    model::{Density, GroupBy, PaneShows, PaneWhen, Selection, Settings, SidebarMode, ViewLayout},
    ui_command_bar::RunState,
    DriveState, Popup, PreviewState, Slot, StateParts, DATA_ID, HOME_ID,
};

/// The scene format's version. Version 1 is the first.
pub(crate) const SCENE_VERSION: u32 = 1;

/// Where the listings of a scene's state count from: far above what a started window counts, so that the answer of a
/// listing the window's start began before the scene was set is dropped.
pub(crate) const SCENE_SERIAL: u64 = 1 << 40;

/// The most rows a scene holds (a folder's, a search's): a scene is made for a picture, not a listing.
pub(crate) const MAX_SCENE_ROWS: usize = 100_000;

/// The most drives, tabs and values a scene lists.
pub(crate) const MAX_SCENE_ITEMS: usize = 1_000;

/// The longest side of a preview picture a scene makes, px.
pub(crate) const MAX_PREVIEW_SIDE: u32 = 2_048;

/// The layout the window is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SceneForm {
    /// The window decides (a phone's by its size).
    #[default]
    Auto,
    Desktop,
    Phone,
}

/// Where the dialogs open: in their own windows, or inside the window (a picture of the window holds them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SceneDialogs {
    #[default]
    Windows,
    Inline,
}

/// A place of the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ScenePlace {
    QuickAccess,
    ThisPc,
    /// A folder of a drive: `prefix` is `""` for its root, else `Garden/`.
    Folder {
        drive: String,
        #[serde(default)]
        prefix: String,
    },
}

impl Default for ScenePlace {
    fn default() -> Self {
        Self::ThisPc
    }
}

impl ScenePlace {
    fn of(place: &Place) -> Self {
        match place {
            Place::QuickAccess => Self::QuickAccess,
            Place::ThisPc => Self::ThisPc,
            Place::Folder { drive, prefix } => Self::Folder { drive: drive.clone(), prefix: prefix.clone() },
        }
    }

    fn place(&self) -> Place {
        match self {
            Self::QuickAccess => Place::QuickAccess,
            Self::ThisPc => Place::ThisPc,
            Self::Folder { drive, prefix } => Place::folder(drive, prefix),
        }
    }
}

/// A row of the open folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneEntry {
    /// The name, without the folder's prefix.
    pub name: String,
    #[serde(default)]
    pub folder: bool,
    /// Bytes; none for a folder.
    #[serde(default)]
    pub size: Option<u64>,
    /// Seconds since 1970.
    #[serde(default)]
    pub modified: Option<u64>,
}

/// What a drive volume says of its space: the sidebar's and This PC's bars.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneVolume {
    pub drive: String,
    pub total: u64,
    pub free: u64,
}

/// How the folder view is drawn (the settings' view part).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct SceneView {
    pub layout: ViewLayout,
    pub group_by: GroupBy,
    pub sort: Sort,
    pub show_hidden: bool,
    pub show_extensions: bool,
    pub sidebar: SidebarMode,
    pub pane_shows: PaneShows,
    pub pane_when: PaneWhen,
    pub density: Density,
}

impl Default for SceneView {
    fn default() -> Self {
        let s = Settings::default();
        Self {
            layout: s.layout,
            group_by: s.group_by,
            sort: s.sort,
            show_hidden: s.show_hidden,
            show_extensions: s.show_extensions,
            sidebar: s.sidebar,
            pane_shows: s.pane_shows,
            pane_when: s.pane_when,
            density: s.density,
        }
    }
}

/// One location tab: the place it shows and its search box's text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneTab {
    pub place: ScenePlace,
    #[serde(default)]
    pub search: String,
}

/// The line a result's contents matched on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneLine {
    pub line: u64,
    pub text: String,
    /// The match in `text`, in bytes.
    pub start: usize,
    pub end: usize,
}

/// A result of the search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneHit {
    /// The drive's key: `Garden/seed-order.txt`; a folder's ends in `/`.
    pub key: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub modified: Option<u64>,
    #[serde(default)]
    pub line: Option<SceneLine>,
}

/// The search in the bar: its text, its results, whether they show as the popover under the bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneSearch {
    pub query: String,
    /// The results show as a panel under the bar (the folder stays open) and not as the folder view.
    #[serde(default)]
    pub popover: bool,
    /// The files' contents were searched too.
    #[serde(default)]
    pub contents: bool,
    pub hits: Vec<SceneHit>,
}

/// The command at the foot: its text, and the last program's output.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct SceneCommandBar {
    /// What the line holds now.
    pub text: String,
    pub run: Option<SceneRun>,
}

/// A program that ran: the line, what it printed (the screen's text), how it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneRun {
    pub line: String,
    pub output: String,
    /// The exit code; none: a signal ended it.
    #[serde(default)]
    pub exit: Option<i32>,
}

/// What the preview pane shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ScenePreviewContent {
    /// A made-up picture: a diagonal gradient from `from` to `to` (`#rrggbb`).
    Image { width: u32, height: u32, from: String, to: String },
    Text {
        text: String,
        #[serde(default)]
        cut: bool,
    },
}

/// The file the preview shows and what it shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ScenePreview {
    pub key: String,
    pub content: ScenePreviewContent,
}

/// The dialog over the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SceneDialog {
    /// "Add drive" > Connect data source, on the form of the source `service` (a catalog id: `s3`).
    AddDrive {
        service: String,
        /// The drive's name as typed.
        name: String,
        /// The form's fields by key (`endpoint`, `region`, `bucket`, `access_key_id`, `secret_access_key`).
        #[serde(default)]
        values: BTreeMap<String, String>,
    },
    /// Share on an encrypted drive: the form for `share`, the link that was made for it, or "My links".
    Links {
        /// The path of what is shared.
        #[serde(default)]
        share: Option<String>,
        #[serde(default)]
        made: Option<SceneLink>,
        #[serde(default)]
        mine: Option<Vec<SceneLink>>,
    },
    /// The versions of `file`, the newest first.
    Versions { file: String, versions: Vec<SceneVersion> },
    /// "New website" in the open folder, with the row of `starter` chosen (its id: `next`).
    NewWebsite { starter: String, name: String },
}

/// A version of a file on an encrypted drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneVersion {
    /// When it became the drive's file, in seconds since 1970.
    pub at: i64,
    #[serde(default)]
    pub device: String,
}

/// A link of an encrypted drive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneLink {
    pub path: String,
    pub files: u64,
    /// When it ends, in seconds since 1970.
    pub ends: u64,
    #[serde(default)]
    pub password: bool,
    /// `changed`, `gone`, `closing`, or nothing.
    #[serde(default)]
    pub since: String,
}

/// The size of the window the scene is made for, px (the window's own size estimates the rows in view until it has drawn).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SceneWindow {
    pub width: f32,
    pub height: f32,
}

/// The whole scene.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct DriveScene {
    /// The folder the run owns, where the fixtures' folders are made. None: a private folder of the run's scratch.
    pub sandbox: Option<String>,
    pub form: SceneForm,
    pub dialogs: SceneDialogs,
    /// None: the size a window opens at.
    pub window: Option<SceneWindow>,
    /// The drives besides Home and the data drive (which are always there), as the drives file lists them.
    pub drives: Vec<DriveEntry>,
    /// The space of the drives on this computer, by drive.
    pub volumes: Vec<SceneVolume>,
    /// The standard folders of Home that FAVORITES lists (`Documents`, `Pictures`).
    pub favorites: Vec<String>,
    /// The place the window shows.
    pub place: ScenePlace,
    /// The rows of the open folder.
    pub entries: Vec<SceneEntry>,
    /// The selected rows, by name.
    pub selection: Vec<String>,
    pub view: SceneView,
    /// Every location tab, in order; empty: one tab on `place`. The tab showing is `tab`, and its place is `place`.
    pub tabs: Vec<SceneTab>,
    pub tab: usize,
    pub search: Option<SceneSearch>,
    pub command_bar: Option<SceneCommandBar>,
    pub preview: Option<ScenePreview>,
    pub dialog: Option<SceneDialog>,
    /// Notices shown as toasts at the window's foot.
    pub toasts: Vec<String>,
    /// What the open folder is offered for.
    pub(crate) offer: Option<crate::offers::Kind>,
}

impl SceneState for DriveState {
    const KIND: &'static str = "azdrive";
    const VERSION: u32 = SCENE_VERSION;
    type Scene = DriveScene;

    fn to_scene(&self) -> DriveScene {
        DriveScene::of(self)
    }

    fn from_scene(scene: DriveScene, _version: u32) -> Result<Self, String> {
        scene.into_state()
    }
}

/// The last segment of a drive key: `Garden/seed.txt` and `Garden/` give `seed.txt` and `Garden`.
fn name_of(key: &str) -> &str {
    key.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

/// The key of a row named `name` in the folder `prefix`.
fn key_in(prefix: &str, name: &str, folder: bool) -> String {
    format!("{prefix}{name}{}", if folder { "/" } else { "" })
}

fn too_many(what: &str, count: usize, cap: usize) -> Result<(), String> {
    if count > cap {
        return Err(format!("the scene lists {count} {what}, over the cap of {cap}"));
    }
    Ok(())
}

/// A terminal screen's text as lines ending in `\n`: no space at the end of a line, no empty line at the end.
fn screen_lines(screen: &str) -> String {
    let mut lines: Vec<&str> = screen.split('\n').map(|line| line.trim_end()).collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

/// `#rrggbb` as its three bytes.
fn rgb_of(text: &str) -> Result<[u8; 3], String> {
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("the colour \"{text}\" is not of the form #rrggbb"));
    }
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).map_err(|e| e.to_string());
    Ok([byte(0)?, byte(2)?, byte(4)?])
}

/// A portable pixmap (P6) of a diagonal gradient: the picture of a made-up preview, which azul decodes like any file.
fn gradient_ppm(width: u32, height: u32, from: [u8; 3], to: [u8; 3]) -> Vec<u8> {
    let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
    let span = (width + height).saturating_sub(2).max(1) as f32;
    for y in 0..height {
        for x in 0..width {
            let t = (x + y) as f32 / span;
            for c in 0..3 {
                let value = f32::from(from[c]) + (f32::from(to[c]) - f32::from(from[c])) * t;
                out.push(value.round().clamp(0.0, 255.0) as u8);
            }
        }
    }
    out
}

impl ScenePreviewContent {
    pub(crate) fn make(&self) -> Result<PreviewContent, String> {
        match self {
            Self::Text { text, cut } => Ok(PreviewContent::Text { text: text.clone(), cut: *cut }),
            Self::Image { width, height, from, to } => {
                if *width == 0 || *height == 0 || *width > MAX_PREVIEW_SIDE || *height > MAX_PREVIEW_SIDE {
                    return Err(format!(
                        "the preview picture is {width}x{height} px, a side is 1 to {MAX_PREVIEW_SIDE}"
                    ));
                }
                let bytes = gradient_ppm(*width, *height, rgb_of(from)?, rgb_of(to)?);
                match RawImage::decode_image_bytes_any(U8VecRef::from(bytes.as_slice())) {
                    azul::error::ResultRawImageDecodeImageError::Ok(image) => {
                        let (width, height) = (image.width, image.height);
                        match ImageRef::create_rawimage(image).into_option() {
                            Some(image) => Ok(PreviewContent::Image { image, width, height }),
                            None => Err("the preview picture could not be prepared".to_string()),
                        }
                    }
                    azul::error::ResultRawImageDecodeImageError::Err(_) => {
                        Err("the preview picture could not be decoded".to_string())
                    }
                }
            }
        }
    }
}

impl DriveScene {
    /// The scene of `state`: what a scene holds of it (see the module's words for what it does not). A list is cut at
    /// its cap, a secret typed in a form is not written.
    pub(crate) fn of(state: &DriveState) -> DriveScene {
        let entries: Vec<SceneEntry> = state
            .entries
            .iter()
            .take(MAX_SCENE_ROWS)
            .map(|e| SceneEntry {
                name: e.name.clone(),
                folder: e.is_folder,
                size: e.size,
                modified: e.modified,
            })
            .collect();
        let tabs: Vec<SceneTab> = if state.tabs.len() > 1 {
            let live = TabState {
                search: state.search.clone(),
                ..TabState::at(state.place.clone(), state.settings.layout)
            };
            state
                .tabs
                .snapshot(live)
                .iter()
                .take(MAX_SCENE_ITEMS)
                .map(|t| SceneTab { place: ScenePlace::of(&t.place), search: t.search.clone() })
                .collect()
        } else {
            Vec::new()
        };
        let search = state.find.as_ref().map(|find| SceneSearch {
            query: find.query.clone(),
            popover: state.search_popover,
            contents: find.contents,
            hits: find
                .rows
                .iter()
                .take(MAX_SCENE_ROWS)
                .map(|row| SceneHit {
                    key: row.key.clone(),
                    size: row.size,
                    modified: row.modified,
                    line: find.lines.get(&row.key).map(|l| SceneLine {
                        line: l.line,
                        text: l.text.clone(),
                        start: l.start,
                        end: l.end,
                    }),
                })
                .collect(),
        });
        let run = state.command_bar.run.as_ref().map(|run| SceneRun {
            line: run.line.clone(),
            output: screen_lines(&crate::ui_command_bar::screen_text(&run.session)),
            exit: match run.state {
                RunState::Ended(code) => code,
                RunState::Running | RunState::Stopped => None,
            },
        });
        // The bar holds the search's text while a search is open: that is the search's, not a second thing to write.
        let text = match &search {
            Some(search) if search.query == state.command_bar.bar.text() => String::new(),
            _ => state.command_bar.bar.text().to_string(),
        };
        let command_bar = (run.is_some() || !text.is_empty()).then_some(SceneCommandBar { text, run });
        let dialog = match state.popup.as_ref() {
            Some(Popup::AddDrive(d)) if d.page == AddPage::Form => d.spec().map(|spec| SceneDialog::AddDrive {
                service: spec.id.to_string(),
                name: d.name.clone(),
                values: d
                    .values
                    .iter()
                    .filter(|(key, _)| !spec.secret_keys().any(|secret| secret == key.as_str()))
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect(),
            }),
            Some(Popup::NewWebsite(d)) => d.scene().map(|(starter, name)| SceneDialog::NewWebsite { starter, name }),
            _ => None,
        };
        let listed = |key: &String| entries.iter().any(|e| e.name == name_of(key));
        DriveScene {
            sandbox: None,
            form: match state.form {
                azul::widgets::FormFactor::Auto => SceneForm::Auto,
                azul::widgets::FormFactor::Desktop => SceneForm::Desktop,
                azul::widgets::FormFactor::Phone => SceneForm::Phone,
            },
            dialogs: if state.inline_dialogs { SceneDialogs::Inline } else { SceneDialogs::Windows },
            window: Some(SceneWindow { width: state.window_width, height: state.window_height }),
            drives: state
                .slots
                .iter()
                .filter(|slot| slot.entry.id != HOME_ID && slot.entry.id != DATA_ID)
                .take(MAX_SCENE_ITEMS)
                .map(|slot| slot.entry.clone())
                .collect(),
            volumes: {
                let mut volumes: Vec<SceneVolume> = state
                    .disk
                    .iter()
                    .map(|(drive, (total, free))| SceneVolume { drive: drive.clone(), total: *total, free: *free })
                    .collect();
                volumes.sort_by(|a, b| a.drive.cmp(&b.drive));
                volumes.truncate(MAX_SCENE_ITEMS);
                volumes
            },
            favorites: state.standard_folders.iter().map(|f| f.name.clone()).collect(),
            place: ScenePlace::of(&state.place),
            selection: state
                .selection
                .keys()
                .iter()
                .filter(|key| listed(key))
                .map(|key| name_of(key).to_string())
                .collect(),
            entries,
            view: SceneView {
                layout: state.settings.layout,
                group_by: state.settings.group_by,
                sort: state.settings.sort,
                show_hidden: state.settings.show_hidden,
                show_extensions: state.settings.show_extensions,
                sidebar: state.settings.sidebar,
                pane_shows: state.settings.pane_shows,
                pane_when: state.settings.pane_when,
                density: state.settings.density,
            },
            tabs,
            tab: state.tabs.current(),
            search,
            command_bar,
            preview: state.preview.as_ref().and_then(|p| match &p.content {
                Some(PreviewContent::Text { text, cut }) => Some(ScenePreview {
                    key: p.key.clone(),
                    content: ScenePreviewContent::Text { text: text.clone(), cut: *cut },
                }),
                _ => None,
            }),
            dialog,
            toasts: Vec::new(),
            offer: None,
        }
    }

    /// The state this scene makes, or why it makes none.
    pub(crate) fn into_state(self) -> Result<DriveState, String> {
        too_many("rows", self.entries.len(), MAX_SCENE_ROWS)?;
        too_many("drives", self.drives.len(), MAX_SCENE_ITEMS)?;
        too_many("tabs", self.tabs.len(), MAX_SCENE_ITEMS)?;
        too_many("volumes", self.volumes.len(), MAX_SCENE_ITEMS)?;
        too_many("toasts", self.toasts.len(), MAX_SCENE_ITEMS)?;
        if let Some(search) = &self.search {
            too_many("search results", search.hits.len(), MAX_SCENE_ROWS)?;
        }
        for drive in &self.drives {
            if drive.id == HOME_ID || drive.id == DATA_ID {
                return Err(format!("the drive id \"{}\" is the window's own: a scene lists the other drives", drive.id));
            }
        }
        for (i, drive) in self.drives.iter().enumerate() {
            if self.drives[..i].iter().any(|d| d.id == drive.id) {
                return Err(format!("the drive id \"{}\" is listed twice", drive.id));
            }
        }
        let known_drive = |id: &str| id == HOME_ID || id == DATA_ID || self.drives.iter().any(|d| d.id == id);
        let check_place = |place: &ScenePlace| match place {
            ScenePlace::Folder { drive, .. } if !known_drive(drive) => {
                Err(format!("a place names the drive \"{drive}\", which the scene does not list"))
            }
            _ => Ok(()),
        };
        check_place(&self.place)?;
        for tab in &self.tabs {
            check_place(&tab.place)?;
        }
        for volume in &self.volumes {
            if !known_drive(&volume.drive) {
                return Err(format!("a volume names the drive \"{}\", which the scene does not list", volume.drive));
            }
        }
        if !self.tabs.is_empty() {
            let showing = self.tabs.get(self.tab).ok_or_else(|| {
                format!("the tab showing is {}, the scene has {} tabs", self.tab, self.tabs.len())
            })?;
            if showing.place != self.place {
                return Err("the place of the tab showing is not the scene's place".to_string());
            }
            if let Some(search) = &self.search {
                if showing.search != search.query {
                    return Err("the search of the tab showing is not the search's query".to_string());
                }
            }
        }
        let prefix = match &self.place {
            ScenePlace::Folder { prefix, .. } => prefix.clone(),
            _ => String::new(),
        };
        if !self.entries.is_empty() && !matches!(self.place, ScenePlace::Folder { .. }) {
            return Err("rows are the rows of a folder: the place is not one".to_string());
        }
        for (i, entry) in self.entries.iter().enumerate() {
            if entry.name.is_empty() || entry.name.contains('/') {
                return Err(format!("the row name \"{}\" is empty or holds a slash", entry.name));
            }
            if self.entries[..i].iter().any(|e| e.name == entry.name && e.folder == entry.folder) {
                return Err(format!("the row \"{}\" is listed twice", entry.name));
            }
        }
        for name in &self.selection {
            if !self.entries.iter().any(|e| &e.name == name) {
                return Err(format!("the selection names \"{name}\", which is not a row"));
            }
        }

        // The folders of the run.
        let root = match &self.sandbox {
            Some(folder) => PathBuf::from(folder),
            None => crate::scratch_dir("scene"),
        };
        let folder = |name: &str| -> Result<PathBuf, String> {
            let path = root.join(name);
            std::fs::create_dir_all(&path)
                .map_err(|e| format!("the folder {} could not be made: {e}", path.display()))?;
            Ok(path)
        };
        let home = folder("home")?;
        let data = folder("data")?;
        let downloads = folder("downloads")?;
        let cache = folder("cache")?;
        let drives_file = root.join("drives.json");

        // The runtime parts, from fixtures.
        let kit = create_kit_in(
            crate::args::SPEC,
            crate::ABOUT,
            &crate::keys::SHORTCUTS,
            &crate::ui_dialogs::CATEGORIES,
            AppArgs { data_dir: Some(data.clone()), ..AppArgs::default() },
            &KitWorld::sandbox(),
        );
        let keyrings = keyrings::Keyrings::closed();
        let period_tokens = crate::period_token_store(root.join("period-tokens"), &keyrings);
        let token = azcloud_kit::endpoints::token_endpoint(None, None, &|_: &str| None, None);
        let sign_in_settings = crate::sign_in::SignInSettings::resolve(&|_: &str| None, None);

        let mut slots = vec![
            Slot::new(DriveEntry {
                id: HOME_ID.to_string(),
                name: String::from("Home"),
                location: DriveLocation::Local { root: home.to_string_lossy().into_owned() },
            }),
            crate::data_slot(&data),
        ];
        slots.extend(self.drives.iter().cloned().map(Slot::new));

        let mut settings = Settings::default();
        let view = &self.view;
        settings.layout = view.layout;
        settings.group_by = view.group_by;
        settings.sort = view.sort;
        settings.show_hidden = view.show_hidden;
        settings.show_extensions = view.show_extensions;
        settings.sidebar = view.sidebar;
        settings.pane_shows = view.pane_shows;
        settings.pane_when = view.pane_when;
        settings.density = view.density;
        let (form, phone) = match self.form {
            SceneForm::Auto => (azul::widgets::FormFactor::Auto, false),
            SceneForm::Desktop => (azul::widgets::FormFactor::Desktop, false),
            SceneForm::Phone => (azul::widgets::FormFactor::Phone, true),
        };
        let mut state = DriveState::new(StateParts {
            slots,
            place: self.place.place(),
            settings: settings.clone(),
            settings_base: settings,
            form,
            phone,
            backstage: None,
            bridge: crate::ui_bridge::BridgeView::default(),
            message: None,
            picker: None,
            drives_file: Some(drives_file),
            settings_drive: Some(azul_storage::LocalDrive::new(data)),
            downloads,
            cache_dir: Some(cache),
            inline_dialogs: self.dialogs == SceneDialogs::Inline,
            kit,
            token,
            keyrings,
            period_tokens,
            sign_in_settings,
        });

        // The listing: the rows are the scene's, and the folder is listed.
        state.list_serial = SCENE_SERIAL;
        state.find_serial = SCENE_SERIAL;
        state.loading = false;
        state.listing_done = true;
        state.entries = self
            .entries
            .iter()
            .map(|e| Entry {
                key: key_in(&prefix, &e.name, e.folder),
                name: e.name.clone(),
                is_folder: e.folder,
                size: if e.folder { None } else { e.size },
                modified: e.modified,
                etag: None,
                known: true,
            })
            .collect();
        browse::sort_entries(&mut state.entries, state.settings.sort);
        let mut selection = Selection::default();
        selection.set(
            self.selection
                .iter()
                .filter_map(|name| self.entries.iter().find(|e| &e.name == name))
                .map(|e| key_in(&prefix, &e.name, e.folder))
                .collect(),
        );
        state.selection = selection;
        state.disk = self.volumes.iter().map(|v| (v.drive.clone(), (v.total, v.free))).collect();
        state.standard_folders = self
            .favorites
            .iter()
            .filter_map(|name| crate::ui_sidebar::favorite_named(name))
            .collect();
        if let Some(window) = self.window {
            state.window_width = window.width;
            state.window_height = window.height;
        }

        // A scene is a window at rest: the pane has come, or it has gone.
        let wanted = crate::ui_preview::wanted(&state);
        state.pane.set(wanted.as_deref());

        // The tabs: every tab parked, the one showing live.
        if !self.tabs.is_empty() {
            let layout = state.settings.layout;
            let tab_of = |t: &SceneTab| TabState { search: t.search.clone(), ..TabState::at(t.place.place(), layout) };
            let mut tabs = LocationTabs::new(tab_of(&self.tabs[0]));
            let mut live = tab_of(&self.tabs[0]);
            for t in &self.tabs[1..] {
                let fresh = tabs.open(live);
                live = TabState { place: t.place.place(), search: t.search.clone(), ..fresh };
            }
            let showing = tabs.switch(self.tab, live.clone()).unwrap_or(live);
            state.tabs = tabs;
            state.search = showing.search;
        }

        if let Some(search) = &self.search {
            let mut find = FindState::new(
                search.query.clone(),
                search.contents,
                false,
                SCENE_SERIAL,
                Arc::new(AtomicBool::new(false)),
            );
            find.merge(
                search
                    .hits
                    .iter()
                    .map(|hit| Found {
                        entry: Entry {
                            key: hit.key.clone(),
                            name: name_of(&hit.key).to_string(),
                            is_folder: hit.key.ends_with('/'),
                            size: hit.size,
                            modified: hit.modified,
                            etag: None,
                            known: true,
                        },
                        line: hit.line.as_ref().map(|l| FoundLine {
                            line: l.line,
                            text: l.text.clone(),
                            start: l.start,
                            end: l.end,
                        }),
                    })
                    .collect(),
            );
            find.job_ended(FindEnd::default());
            state.find = Some(find);
            state.search = search.query.clone();
            state.search_open = !search.popover;
            state.search_popover = search.popover;
            state.command_bar.bar.restore_text(&search.query);
        }

        if let Some(bar) = &self.command_bar {
            if !bar.text.is_empty() {
                state.command_bar.bar.restore_text(&bar.text);
            }
            if let Some(run) = &bar.run {
                state.command_bar.run = Some(crate::ui_command_bar::recorded_run(
                    &run.line,
                    root.join("home"),
                    &run.output,
                    run.exit,
                ));
                state.command_bar.output_open = true;
            }
        }

        if let Some(preview) = &self.preview {
            state.preview = Some(PreviewState {
                key: preview.key.clone(),
                content: Some(preview.content.make()?),
            });
        }

        if let Some(SceneDialog::AddDrive { service, name, values }) = &self.dialog {
            too_many("form values", values.len(), MAX_SCENE_ITEMS)?;
            let spec = azul_storage::catalog::service(service)
                .filter(|spec| spec.available())
                .ok_or_else(|| format!("the data source \"{service}\" is not one this build can open"))?;
            for key in values.keys() {
                if spec.field(key).is_none() {
                    return Err(format!("the data source \"{service}\" has no field \"{key}\""));
                }
            }
            // The form of the source at its defaults, as `AddDialog::open_service` makes it, with the name the scene gives (that
            // function says the source's default name in the window's language, and a scene has no words: it must not ask).
            let mut dialog = AddDialog::new(1);
            dialog.service = Some(spec.id);
            dialog.values = spec.defaults();
            dialog.name = name.clone();
            dialog.page = AddPage::Form;
            for (key, value) in values {
                dialog.set_value(key, value);
            }
            state.popups_opened = 1;
            state.popup.open(Popup::AddDrive(dialog));
        }

        if let Some(SceneDialog::Links { share, made, mine }) = &self.dialog {
            too_many("links", mine.as_ref().map_or(0, Vec::len), MAX_SCENE_ITEMS)?;
            #[cfg(not(feature = "encryption"))]
            return Err(format!("this build has no links ({share:?}, {made:?})"));
            #[cfg(feature = "encryption")]
            {
                let dialog = crate::links::of_scene(share.as_deref(), made.as_ref(), mine.as_deref());
                state.popups_opened = 1;
                state.popup.open(Popup::Links(Box::new(dialog)));
            }
        }

        if let Some(SceneDialog::Versions { file, versions }) = &self.dialog {
            too_many("versions", versions.len(), MAX_SCENE_ITEMS)?;
            #[cfg(not(feature = "encryption"))]
            return Err(format!("this build keeps no versions ({file})"));
            #[cfg(feature = "encryption")]
            {
                let dialog = crate::versions::of_scene(file, versions);
                state.popups_opened = 1;
                state.popup.open(Popup::Versions(Box::new(dialog)));
            }
        }

        if let Some(SceneDialog::NewWebsite { starter, name }) = &self.dialog {
            let dialog = crate::new_website::Dialog::of_scene(&state.place, starter, name)?;
            state.popups_opened = 1;
            state.popup.open(Popup::NewWebsite(Box::new(dialog)));
        }

        for text in &self.toasts {
            state.info(text.as_str());
        }
        if let Some(kind) = self.offer {
            crate::offers::of_scene(&mut state, kind);
        }
        Ok(state)
    }
}
