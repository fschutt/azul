//! What the user asks of the workspace - open a folder, a file, a recent
//! folder or the sample, open a folder of the tree, refresh it, open / close
//! / save files, search the folder, quick open, the keys - and the answers
//! of the drive threads, the search threads, the sample writer and the
//! highlight walks.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use azul::{
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    dialog::{FileDialog, FileOpenResult},
    dom::{ClipboardContent, DomId, DomNodeId, FocusTarget, KeyModifiers, ScrollIntoViewOptions, VirtualKeyCode},
    option::{OptionFileTypeList, OptionString},
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    vec::StyledTextRunVec,
    widgets::{CodeViewPosition, CodeViewView},
};
use azlin_foreign_folder::formatter::{self, NoRun};
use azlin_run_program::{End, Printed, Ran, Rest};
use azul_appkit::ui as kit;

use azul_appkit::l10n::{label, t_args, Arg};

use crate::{
    actions::{self, Action},
    app::{AppState, Doc, FolderSearch, FormatJob, GitState, IndexState, Palette, PaletteKind, PanelTab, PendingSave, Side, TaskState},
    buffer::Pos,
    compile::{self, Step, Tool, Walk},
    format, git,
    highlight::HighlightJob,
    ids, keyfile,
    keymap::{self, Lookup, Preset},
    keyrow,
    nav::NavCommand,
    panes::{PaneCommand, Panes},
    navigate, popup_ops, procrun, sample,
    search::Found,
    session::{Session, SESSION_KEY},
    storage::{self, DriveJob, DriveOutcome, SearchJob, INDEX_MAX_FILES},
    tasks,
    textops::TextCommand,
    workspace::{doc_ident, key_of_path, recent_to_json, remember, Root, Tabs, Workspace},
};

/// The appkit file-job tag of the sample's files.
pub const TAG_SAMPLE: u64 = 1;
/// The settings value that keeps the recent folders (a JSON array).
pub const RECENT_KEY: &str = "recent_folders";

/// `keys` (`Mod+O`, a chord `Mod+K Mod+O`) as this platform writes them (the Mac's symbols,
/// elsewhere the key names in the window's language).
#[must_use]
pub fn keys(keys: &str) -> String {
    let mac = cfg!(target_os = "macos");
    keys.split(' ')
        .map(|part| kit::shown_keys(part, mac))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `keys` in words, for a sentence (`Cmd+K Cmd+O` on a Mac, `Ctrl+K Ctrl+O` elsewhere, in the
/// window's language): the Mac's symbols of [`keys`] are for a row of their own, where they are
/// icons.
#[must_use]
pub fn spoken_keys(keys: &str) -> String {
    let mac = cfg!(target_os = "macos");
    keys.split(' ')
        .map(|part| kit::spoken_keys(part, mac))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The sample workspace in the data tree.
#[must_use]
pub fn sample_root(data_root: &Path) -> Root {
    Root {
        drive_root: data_root.to_path_buf(),
        prefix: sample::prefix(),
        data_tree: true,
        name: "sample".to_string(),
    }
}

/// A folder of the user's as a workspace (no manifest is written there). A
/// trailing `/` (the macOS folder picker's) is left out, so the folder is
/// one recent folder however it was opened.
#[must_use]
pub fn folder_root(path: &Path) -> Root {
    let path: PathBuf = path.components().collect();
    Root {
        name: path
            .file_name()
            .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
        drive_root: path,
        prefix: String::new(),
        data_tree: false,
    }
}

/// A file on its own: its folder as the root, its name as the key.
#[must_use]
pub fn file_root(path: &Path) -> Option<(Root, String)> {
    let name = path.file_name()?.to_str()?.to_string();
    let folder = path.parent()?;
    Some((folder_root(folder), name))
}

/// The side bar's search forgotten (a search that runs is stopped).
fn reset_search(st: &mut AppState) {
    if let Some(cancel) = st.search.cancel.take() {
        cancel.store(true, Ordering::Relaxed);
    }
    let generation = st.search.generation;
    st.search = FolderSearch {
        generation,
        ..FolderSearch::default()
    };
}

/// `root` becomes the workspace: the open files close, its folder is
/// listed (and its git branch read); a folder of the user's goes first in
/// the recent list.
pub fn open_workspace(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, root: Root) {
    if st.any_dirty() {
        st.notice = t_args("azcode-save-first", &[("keys", Arg::from(keys("Mod+S")))]);
        return;
    }
    st.tabs = Tabs::default();
    st.panes = None;
    st.palette = None;
    st.index.clear();
    st.index_state = IndexState::None;
    st.notice.clear();
    st.side = Side::Explorer;
    st.side_visible = true;
    st.branch = None;
    st.reveal = None;
    reset_search(st);
    st.workspace = Some(Workspace::new(root.clone()));
    st.timing.begin_open();
    st.back = crate::nav::Back::default();
    st.complete = None;
    navigate::open_index(st, info, app);
    st.recent_files.clear();
    st.git = GitState::default();
    st.tasks = TaskState::default();
    let mut jobs = vec![DriveJob::List { folder: String::new() }, DriveJob::TaskFiles];
    if !root.data_tree {
        let folder = root.drive_root.display().to_string();
        st.recent = remember(&st.recent, &folder);
        kit::set_value(&st.kit, info, RECENT_KEY, &recent_to_json(&st.recent));
        jobs.push(DriveJob::Branch {
            folder: root.drive_root.clone(),
        });
        // One job answers the branch too; the branch alone is what the status bar shows at once.
        jobs.push(DriveJob::Status {
            folder: root.drive_root.clone(),
        });
        st.git.loading = true;
    }
    if let Some(folder) = st.workspace_folder() {
        println!("AZCODE_WORKSPACE {}", folder.display());
        st.diag.say(&t_args("azcode-opened-folder", &[("folder", Arg::from(folder.display().to_string()))]));
    }
    storage::spawn_drive_jobs(info, &root, jobs, app.clone(), on_drive_done);
}

/// File > Close Folder: the workspace closes with its files (a file with
/// changes keeps it open: save it first); the explorer says that no folder
/// is open.
pub fn close_folder(st: &mut AppState) {
    if st.workspace.is_none() {
        return;
    }
    if st.any_dirty() {
        st.notice = t_args("azcode-save-first", &[("keys", Arg::from(keys("Mod+S")))]);
        return;
    }
    st.workspace = None;
    st.code.clear();
    st.back = crate::nav::Back::default();
    st.complete = None;
    st.places.clear();
    st.recent_files.clear();
    st.tabs = Tabs::default();
    st.panes = None;
    st.palette = None;
    st.index.clear();
    st.index_state = IndexState::None;
    st.branch = None;
    st.reveal = None;
    st.notice.clear();
    st.git = GitState::default();
    st.tasks = TaskState::default();
    reset_search(st);
    println!("AZCODE_WORKSPACE -");
}

/// Recent folder `index` opened again (one that is gone leaves the list).
pub fn open_recent(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize) {
    let Some(folder) = st.recent.get(index).cloned() else {
        return;
    };
    let path = PathBuf::from(&folder);
    if path.is_dir() {
        open_workspace(st, info, app, folder_root(&path));
    } else {
        st.recent.retain(|f| *f != folder);
        kit::set_value(&st.kit, info, RECENT_KEY, &recent_to_json(&st.recent));
        st.fail(t_args("azcode-folder-gone", &[("folder", Arg::from(folder.as_str()))]), None);
    }
}

/// "Open Folder..." (the side bar, the welcome page, File > Open Folder,
/// Mod+K Mod+O, Mod+O): the OS folder dialog; the folder picked becomes the
/// workspace ([`on_folder_picked`]).
pub fn ask_folder(app: &RefAny) {
    let _request = FileDialog::open_directory(
        label("azcode-dialog-open-folder"),
        OptionString::None,
        app.clone(),
        on_folder_picked,
    );
}

/// The folder dialog's answer: the folder becomes the workspace (a cancel
/// changes nothing; stdout says which it was).
extern "C" fn on_folder_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let picked = FileOpenResult::downcast(result)
        .into_option()
        .and_then(|picked| picked.path.into_option());
    let Some(path) = picked else {
        println!("AZCODE_FOLDER_CANCELLED");
        return Update::DoNothing;
    };
    let folder = PathBuf::from(path.inner.as_str());
    println!("AZCODE_FOLDER {}", folder.display());
    crate::ui::with_state(&mut data, &mut info, |st, info, app| {
        st.sample = false;
        open_workspace(st, info, app, folder_root(&folder));
    })
}

/// "Open File..." (the welcome page, File > Open File...): the OS file
/// dialog; the file picked opens ([`open_path`]).
pub fn ask_file(app: &RefAny) {
    let _request = FileDialog::open_file(
        label("azcode-dialog-open-file"),
        OptionString::None,
        OptionFileTypeList::None,
        app.clone(),
        on_file_picked,
    );
}

/// The file dialog's answer: the file opens (a cancel changes nothing).
extern "C" fn on_file_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let file = PathBuf::from(path.inner.as_str());
    println!("AZCODE_FILE {}", file.display());
    crate::ui::with_state(&mut data, &mut info, |st, info, app| open_path(st, info, app, &file))
}

/// The sample workspace (its files are written the first time).
pub fn open_sample(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    st.sample = true;
    let root = sample_root(&st.data_root);
    open_workspace(st, info, app, root);
}

/// A folder of the tree opened (listed first if needed) or closed.
pub fn toggle_folder(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, key: &str, open: bool) {
    let Some(w) = st.workspace.as_mut() else {
        return;
    };
    if w.toggle(key, open) {
        let root = w.root.clone();
        storage::spawn_drive_jobs(
            info,
            &root,
            vec![DriveJob::List {
                folder: key.to_string(),
            }],
            app.clone(),
            on_drive_done,
        );
    }
}

/// The explorer's Refresh: every open folder listed again, quick open's
/// index forgotten.
pub fn refresh_explorer(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(w) = st.workspace.as_mut() else {
        return;
    };
    let folders = w.refresh();
    let root = w.root.clone();
    st.index.clear();
    st.index_state = IndexState::None;
    // The Run view's tasks come from files of the folder's root: read again with the listings.
    let mut jobs: Vec<DriveJob> = folders.into_iter().map(|folder| DriveJob::List { folder }).collect();
    jobs.push(DriveJob::TaskFiles);
    storage::spawn_drive_jobs(info, &root, jobs, app.clone(), on_drive_done);
}

/// The file at `path` opened: as a workspace file when it lies in the
/// workspace, else on its own (its folder as its root).
pub fn open_path(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, path: &Path) {
    if let Some(key) = st.workspace.as_ref().and_then(|w| key_of_path(&w.root, path)) {
        open_file(st, info, app, &key);
        return;
    }
    match file_root(path) {
        Some((root, key)) => open_file_in(st, info, app, root, &key),
        None => {
            st.fail(t_args("azcode-not-a-file", &[("path", Arg::from(path.display().to_string()))]), None);
        }
    }
}

/// A file of the workspace opened.
pub fn open_file(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, key: &str) {
    let Some(root) = st.workspace.as_ref().map(|w| w.root.clone()) else {
        return;
    };
    open_file_in(st, info, app, root, key);
}

/// A file of the workspace opened with `found` selected in it (a result of
/// the side bar's search): at once when it is open, else once it is read.
pub fn open_file_at(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, key: &str, found: Found) {
    let Some(root) = st.workspace.as_ref().map(|w| w.root.clone()) else {
        return;
    };
    let ident = doc_ident(&root, key);
    // On a phone the drawer gives way to the editor the file is in.
    st.phone.drawer = false;
    if let Some(i) = st.tabs.find(&ident) {
        st.tabs.active = i;
        st.tabs.docs[i].select(found);
        st.refresh_find();
        focus_soon(info, ids::EDITOR.as_str());
        return;
    }
    st.reveal = Some((ident, found));
    open_file_in(st, info, app, root, key);
}

/// File `key` of `root` opened: its tab if it is open, else it is read
/// ([`on_drive_done`] opens the tab and gives the editor the focus).
pub fn open_file_in(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, root: Root, key: &str) {
    // On a phone the drawer gives way to the editor the file is in.
    st.phone.drawer = false;
    if let Some(i) = st.tabs.find(&doc_ident(&root, key)) {
        st.tabs.active = i;
        st.refresh_find();
        reveal_active_tab(st, info);
        return;
    }
    st.timing.begin_read(key);
    storage::spawn_drive_jobs(
        info,
        &root,
        vec![DriveJob::Read { key: key.to_string() }],
        app.clone(),
        on_drive_done,
    );
}

/// The tab in front closed.
pub fn close_tab(st: &mut AppState) {
    let index = st.tabs.active;
    close_tab_at(st, index);
}

/// Tab `index` closed (a file with changes stays: save it first).
pub fn close_tab_at(st: &mut AppState, index: usize) {
    match st.tabs.docs.get(index) {
        Some(doc) if doc.dirty => {
            st.notice = t_args(
                "azcode-tab-unsaved",
                &[("name", Arg::from(doc.name.as_str())), ("keys", Arg::from(keys("Mod+S")))],
            );
        }
        Some(_) => {
            st.tabs.close(index);
            st.prune_panes();
            st.refresh_find();
        }
        None => {}
    }
}

/// Every file with changes written (through its root's drive, on a
/// Thread; one thread per root).
pub fn save(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    // The files with changes lose their tabs first (the setting; not Go, not a Makefile).
    if st.untabify_on_save() {
        for doc in st.tabs.docs.iter_mut().filter(|d| d.dirty) {
            doc.untabify(keyrow::TAB_WIDTH);
        }
    }
    // Then the formatter of their language runs (the setting): a file is written when it is done.
    let formatted = std::mem::take(&mut st.format.done);
    if st.format_on_save() {
        let wanted: Vec<usize> = st
            .tabs
            .docs
            .iter()
            .enumerate()
            .filter(|(_, d)| d.dirty && !formatted.contains(&d.ident) && !st.saving.iter().any(|p| p.ident == d.ident))
            .map(|(i, _)| i)
            .collect();
        for index in wanted {
            let _started = start_format(st, info, app, index, true);
        }
    }
    let mut batches: Vec<(Root, Vec<DriveJob>)> = Vec::new();
    for doc in st.tabs.docs.iter().filter(|d| d.dirty) {
        if st.saving.iter().any(|p| p.ident == doc.ident) || st.format.jobs.iter().any(|j| j.then_save && j.ident == doc.ident) {
            continue;
        }
        let Some((bytes, revision)) = doc.file_bytes() else {
            continue;
        };
        st.saving.push(PendingSave {
            ident: doc.ident.clone(),
            revision,
        });
        let job = DriveJob::Write {
            key: doc.key.clone(),
            bytes,
        };
        match batches.iter_mut().find(|(root, _)| *root == doc.root) {
            Some((_, jobs)) => jobs.push(job),
            None => batches.push((doc.root.clone(), vec![job])),
        }
    }
    for (root, jobs) in batches {
        storage::spawn_drive_jobs(info, &root, jobs, app.clone(), on_drive_done);
    }
}

/// Quick open (Mod+P): the palette over the workspace's files (walked the
/// first time, on a Thread), its field focused.
pub fn quick_open(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    st.note_front_file();
    let Some(root) = st.workspace.as_ref().map(|w| w.root.clone()) else {
        st.notice = t_args("azcode-quick-open-no-folder", &[("keys", Arg::from(keys("Mod+O")))]);
        return;
    };
    st.palette = Some(Palette {
        kind: PaletteKind::Files,
        query: String::new(),
    });
    if st.index_state == IndexState::None {
        st.index_state = IndexState::Running;
        storage::spawn_drive_jobs(
            info,
            &root,
            vec![DriveJob::Index {
                limit: INDEX_MAX_FILES,
            }],
            app.clone(),
            on_drive_done,
        );
    }
    focus_soon(info, ids::QUICK_OPEN.as_str());
}

/// Switch Buffer: the palette over the open files, the last used first, its field focused.
pub fn switch_buffer(st: &mut AppState, info: &mut CallbackInfo) {
    st.note_front_file();
    st.palette = Some(Palette {
        kind: PaletteKind::Buffers,
        query: String::new(),
    });
    focus_soon(info, ids::QUICK_OPEN.as_str());
}

/// A command on the two editor panes. A phone has one pane.
pub fn run_pane(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, command: PaneCommand) {
    if st.compact {
        st.notice = t_args("azcode-pane-not-on-phone", &[]);
        return;
    }
    let Some(front) = st.tabs.active() else {
        return;
    };
    let (ident, view) = (front.ident.clone(), front.view.clone());
    match command {
        PaneCommand::SplitRight => {
            // A second pane with the file in front; with two panes already, the other one shows the file in front too.
            st.panes = Some(Panes::split(&ident, &view));
            focus_soon(info, ids::EDITOR.as_str());
        }
        PaneCommand::OtherWindow => other_window(st, info),
        PaneCommand::OnlyThisWindow => st.panes = None,
        PaneCommand::FindFileOtherWindow => {
            other_window(st, info);
            quick_open(st, info, app);
        }
        PaneCommand::SwitchBufferOtherWindow => {
            other_window(st, info);
            switch_buffer(st, info);
        }
    }
}

/// The focus moves to the other pane; with one pane only, a second one is made (with the file in front) and the focus is in it.
fn other_window(st: &mut AppState, info: &mut CallbackInfo) {
    if st.panes.is_none() {
        let Some(front) = st.tabs.active() else {
            return;
        };
        st.panes = Some(Panes::split(&front.ident, &front.view));
    } else {
        st.swap_panes();
    }
    focus_soon(info, ids::EDITOR.as_str());
}

/// Mod+F (the find bar) or Mod+H (find and replace), its field focused.
pub fn open_find(st: &mut AppState, info: &mut CallbackInfo, replace: bool) {
    st.find.open = true;
    st.find.replace_open = replace;
    st.refresh_find();
    if replace && !st.find.query.is_empty() {
        focus_soon(info, ids::REPLACE_INPUT.as_str());
    } else {
        focus_soon(info, ids::FIND_INPUT.as_str());
    }
}

/// Mod+Shift+F: the side bar's search, its field focused.
pub fn show_search(st: &mut AppState, info: &mut CallbackInfo) {
    show_side(st, Side::Search);
    focus_soon(info, ids::SEARCH_INPUT.as_str());
}

/// The side bar shows `side`; on a phone the drawer opens on it (it has no side bar), over the editor.
pub fn show_side(st: &mut AppState, side: Side) {
    st.side = side;
    st.side_visible = true;
    if st.compact {
        st.phone.drawer = true;
        st.phone.editing = false;
    }
}

/// The source control view's changes asked of git again (on a Thread); nothing for the sample, which is
/// no repository.
pub fn refresh_git(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(root) = st.workspace.as_ref().map(|w| w.root.clone()) else {
        return;
    };
    if root.data_tree || st.git.loading {
        return;
    }
    st.git.loading = true;
    st.timing.begin_git();
    let folder = if st.git.scope.is_empty() { root.drive_root.clone() } else { root.drive_root.join(&st.git.scope) };
    storage::spawn_drive_jobs(
        info,
        &root,
        vec![DriveJob::Status { folder }],
        app.clone(),
        on_drive_done,
    );
}

/// The activity bar's Source Control: the side bar shows the changes, asked again (the view is
/// shown to be up to date, not to be the picture of the last time).
pub fn show_git(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    st.side = Side::Git;
    st.side_visible = true;
    refresh_git(st, info, app);
}

/// The activity bar's Run: the side bar shows the workspace's tasks.
pub fn show_run(st: &mut AppState) {
    st.side = Side::Run;
    st.side_visible = true;
}

/// The side bar's search run again for its query (the one that runs is
/// stopped): every file of the workspace, on a Thread
/// ([`on_search_done`]). An empty query clears the results.
pub fn search_folder(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if let Some(cancel) = st.search.cancel.take() {
        cancel.store(true, Ordering::Relaxed);
    }
    st.search.generation += 1;
    st.search.results.clear();
    st.search.folded.clear();
    st.search.searched = 0;
    st.search.complete = false;
    st.search.running = false;
    let Some(root) = st.workspace.as_ref().map(|w| w.root.clone()) else {
        return;
    };
    if st.search.query.is_empty() {
        return;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    st.search.cancel = Some(cancel.clone());
    st.search.running = true;
    st.search.cursor = None;
    st.walk_search = true;
    let job = SearchJob {
        query: st.search.query.clone(),
        how: st.search.how,
        generation: st.search.generation,
        cancel,
    };
    st.timing.begin_search();
    storage::spawn_search(info, &root, job, app.clone(), on_search_done);
}

/// Whether `key` is a modifier alone (it waits with a chord instead of
/// ending it).
fn modifier_alone(key: VirtualKeyCode) -> bool {
    matches!(
        key,
        VirtualKeyCode::LControl
            | VirtualKeyCode::RControl
            | VirtualKeyCode::LShift
            | VirtualKeyCode::RShift
            | VirtualKeyCode::LAlt
            | VirtualKeyCode::RAlt
            | VirtualKeyCode::LWin
            | VirtualKeyCode::RWin
    )
}

/// The command of the window key `key` with `m` held (after the kit's
/// keys), `None` for a key the window does not take. Mod+K starts a chord
/// (`chord`: the second key of it; Mod+K Mod+O opens a folder, VSCode's
/// way).
#[must_use]
pub fn command_of(key: VirtualKeyCode, m: KeyModifiers, has_file: bool) -> Option<Action> {
    use VirtualKeyCode as K;
    let primary = m.primary_down();
    let shift = m.shift;
    let action = match key {
        K::O if primary && shift && has_file => Action::Nav(NavCommand::GoToSymbolInFile),
        K::O if primary => Action::OpenFolder,
        K::P if primary && shift => Action::CommandPalette,
        K::P if primary => Action::QuickOpen,
        K::B if primary => Action::ToggleSideBar,
        K::S if primary => Action::Save,
        K::F if primary && shift => Action::FindInFiles,
        K::F if primary && has_file => Action::Find,
        K::H if primary && has_file => Action::Replace,
        K::E if primary && shift => Action::ShowExplorer,
        K::G if primary && shift => Action::ShowSourceControl,
        K::D if primary && shift => Action::ShowRun,
        K::M if primary && shift => Action::ShowProblems,
        K::U if primary && shift => Action::ShowOutput,
        K::G if primary && has_file => Action::GoToLine,
        K::F if shift && m.alt && has_file => Action::FormatFile,
        K::F12 if shift => Action::Nav(NavCommand::FindUsages),
        K::F12 => Action::Nav(NavCommand::GoToDefinition),
        K::T if primary => Action::Nav(NavCommand::GoToSymbol),
        K::Minus if m.ctrl && !shift => Action::Nav(NavCommand::NavigateBack),
        K::Slash if m.alt && has_file => Action::Nav(NavCommand::CompleteWord),
        K::Space if m.ctrl && !m.alt && !shift && has_file => Action::Nav(NavCommand::Complete),
        // Option+Escape: the key AppKit completes with (Xcode and VSCode take it on a Mac too). A Mac's Ctrl+Space is the
        // input source switch, which takes the chord before the app hears it, so this is the key the Mac menus show.
        K::Escape if m.alt && !m.ctrl && !m.meta && !shift && has_file => Action::Nav(NavCommand::Complete),
        K::F8 if shift => Action::PreviousError,
        K::F8 => Action::NextError,
        K::Backslash if primary && has_file => Action::Pane(PaneCommand::SplitRight),
        K::W if primary => Action::CloseEditor,
        K::J if primary => Action::ToggleTerminal,
        K::Grave if m.ctrl && shift => Action::NewTerminal,
        K::Grave if m.ctrl => Action::ToggleTerminal,
        _ => return None,
    };
    Some(action)
}

/// The second key of a Mod+K chord: Mod+O opens a folder, F (or Mod+F)
/// closes it.
#[must_use]
pub fn chord_command(key: VirtualKeyCode, m: KeyModifiers) -> Option<Action> {
    match key {
        VirtualKeyCode::O if m.primary_down() => Some(Action::OpenFolder),
        VirtualKeyCode::I if m.primary_down() => Some(Action::Nav(NavCommand::ShowHover)),
        VirtualKeyCode::F => Some(Action::CloseFolder),
        _ => None,
    }
}

/// The window's keys (after the kit's): the commands of [`command_of`],
/// Mod+K chords, F3 / Shift+F3 the next / previous match, Escape closes the
/// palette and the bars. `true` when the key was taken.
pub fn handle_key(
    st: &mut AppState,
    info: &mut CallbackInfo,
    app: &RefAny,
    key: VirtualKeyCode,
    m: KeyModifiers,
) -> bool {
    if modifier_alone(key) {
        return false;
    }
    // An open list takes its keys (the arrows, Tab, Return, Escape) before anything else; a card goes at any key.
    if popup_ops::on_key(st, info, key, m) {
        return true;
    }
    st.sync_keymap();
    let has_file = st.tabs.active().is_some();
    // The keymap's own keys first: the Emacs preset's, and the user's `keymap.json` over the standard ones.
    if st.keymap.has_bindings() && keymap_key(st, info, app, key, m) {
        return true;
    }
    if st.keymap.preset() == Preset::Standard {
        if st.chord {
            st.chord = false;
            st.notice.clear();
            match chord_command(key, m) {
                Some(action) => actions::run(st, info, app, action),
                None => st.notice = t_args("azcode-chord-unknown", &[("keys", Arg::from(keys("Mod+K")))]),
            }
            return true;
        }
        if key == VirtualKeyCode::K && m.primary_down() && !m.shift {
            st.chord = true;
            st.notice = t_args("azcode-chord-waiting", &[("keys", Arg::from(keys("Mod+K")))]);
            return true;
        }
        if let Some(action) = command_of(key, m, has_file) {
            actions::run(st, info, app, action);
            return true;
        }
    }
    match key {
        VirtualKeyCode::F3 if !m.primary_down() => st.step_match(!m.shift),
        // Escape - and the system's BACK, which the engine runs as an Escape pass - closes the topmost thing, one per press; where
        // there is nothing to close the key is not taken (and BACK leaves the app as the system does).
        VirtualKeyCode::Escape => match escape_closes(st) {
            Some(Closes::Palette) => {
                st.palette = None;
                if has_file {
                    focus_soon(info, ids::EDITOR.as_str());
                }
            }
            Some(Closes::Drawer) => st.phone.drawer = false,
            Some(Closes::Sheet) => crate::terminal::close(st, info),
            Some(Closes::Bars) => {
                st.find.open = false;
                st.goto = None;
                focus_soon(info, ids::EDITOR.as_str());
            }
            // Nothing to close: a mark set is let go of (the selection it made stays as the caret).
            None => match st.tabs.active_mut() {
                Some(doc) if doc.mark.is_some() => {
                    doc.collapse_selection();
                    st.notice.clear();
                }
                _ => return false,
            },
        },
        _ => return false,
    }
    true
}

// ==== The keymap and the commands of the Emacs-style keys ====

/// The file of the user's bindings, in the app's data folder.
pub const KEYMAP_FILE: &str = "keymap.json";

/// The most bytes of a kill or a copy the clipboard is given (a longer one is cut, and the notice says so).
pub const CLIPBOARD_MAX: usize = 4 * 1024 * 1024;

/// Whether the keys are the editor's now: nothing has the keyboard focus, or the editor has it (a text field,
/// the terminal and the palette have their own keys).
fn keys_are_the_editors(info: &mut CallbackInfo) -> bool {
    if info.get_focused_node().into_option().is_none() {
        return true;
    }
    let dom = DomId { inner: 0 };
    let node = info.get_node_id_by_id_attribute(dom, ids::EDITOR.as_str());
    node.into_raw() != 0 && info.has_focus(DomNodeId { dom, node })
}

/// A key of the keymap in force: its stroke, after the strokes pressed before it, is a command, the start of
/// a longer chord, or nothing. `true` when the key was taken.
fn keymap_key(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, key: VirtualKeyCode, m: KeyModifiers) -> bool {
    // A kill that follows a kill adds to it; any other key ends the run of kills.
    st.kill.was_chained = std::mem::take(&mut st.kill.chain);
    if st.pending.is_empty() && !keys_are_the_editors(info) {
        return false;
    }
    let mods = keymap::Mods {
        ctrl: m.ctrl,
        alt: m.alt,
        shift: m.shift,
        cmd: m.meta,
    };
    let stroke = keymap::stroke(&keymap::key_token(&format!("{key:?}")), mods);
    match st.keymap.lookup(&st.pending, &stroke) {
        Lookup::Command(id) => {
            st.pending.clear();
            st.notice.clear();
            run_command(st, info, app, &id)
        }
        Lookup::Prefix => {
            st.pending.push(stroke);
            st.notice = t_args("azcode-keys-waiting", &[("keys", Arg::from(keys(&st.pending.join(" "))))]);
            true
        }
        Lookup::Unbound => {
            if st.pending.is_empty() {
                return false;
            }
            st.pending.push(stroke);
            st.notice = t_args("azcode-keys-unknown", &[("keys", Arg::from(keys(&st.pending.join(" "))))]);
            st.pending.clear();
            true
        }
    }
}

/// The command a keymap names by `id` run. `false` for a key the editor widget keeps (`view`); a name that
/// is no command says so in the notice.
fn run_command(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, id: &str) -> bool {
    if id == keymap::VIEW {
        return false;
    }
    match Action::from_name(id) {
        Some(action) => {
            println!("AZCODE_COMMAND {}", action.name());
            actions::run(st, info, app, action);
        }
        None => st.notice = t_args("azcode-keys-no-command", &[("command", Arg::from(id))]),
    }
    true
}

/// `text` given to the clipboard (cut at [`CLIPBOARD_MAX`] bytes, which the notice says).
pub(crate) fn to_clipboard(st: &mut AppState, info: &mut CallbackInfo, text: &str) {
    let mut end = text.len().min(CLIPBOARD_MAX);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if end < text.len() {
        st.notice = t_args("azcode-clipboard-cut", &[("limit", Arg::from(CLIPBOARD_MAX / 1024 / 1024))]);
    }
    info.set_clipboard_content(ClipboardContent {
        plain_text: AzString::from(&text[..end]),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    });
}

/// A kill given to the clipboard: after a kill it adds to the last one (after it for a kill forward, before it
/// for a kill back), as Emacs' kill ring does.
fn kill_to_clipboard(st: &mut AppState, info: &mut CallbackInfo, killed: &str, backward: bool) {
    let text = if st.kill.was_chained && !st.kill.text.is_empty() {
        if backward {
            format!("{killed}{}", st.kill.text)
        } else {
            format!("{}{killed}", st.kill.text)
        }
    } else {
        killed.to_string()
    };
    st.kill.chain = true;
    st.kill.text.clone_from(&text);
    to_clipboard(st, info, &text);
}

/// A text command ([`TextCommand`]) run in the file in front.
pub fn run_text(st: &mut AppState, info: &mut CallbackInfo, command: TextCommand) {
    let fill = st.fill_column();
    let Some(doc) = st.tabs.active_mut() else {
        return;
    };
    let Some(done) = doc.run_text(command, keyrow::TAB_WIDTH, fill) else {
        return;
    };
    if let Some(killed) = done.killed {
        kill_to_clipboard(st, info, &killed, command == TextCommand::KillWordBack);
    }
    if !done.edits.is_empty() && st.find.open {
        st.refresh_find();
    }
}

/// The mark set at the caret.
pub fn set_mark(st: &mut AppState) {
    if let Some(doc) = st.tabs.active_mut() {
        doc.set_mark();
        st.notice = t_args("azcode-mark-set", &[]);
    }
}

/// The caret and the mark swapped.
pub fn exchange_mark(st: &mut AppState) {
    if let Some(doc) = st.tabs.active_mut() {
        if !doc.exchange_mark() {
            st.notice = t_args("azcode-mark-none", &[]);
        }
    }
}

/// The selection copied to the clipboard (and let go of).
pub fn copy_region(st: &mut AppState, info: &mut CallbackInfo) {
    let Some(doc) = st.tabs.active_mut() else {
        return;
    };
    let Some(text) = doc.selected_text() else {
        return;
    };
    doc.collapse_selection();
    to_clipboard(st, info, &text);
}

/// The selection cut to the clipboard.
pub fn kill_region(st: &mut AppState, info: &mut CallbackInfo) {
    let Some(doc) = st.tabs.active_mut() else {
        return;
    };
    if let Some(text) = doc.kill_region() {
        kill_to_clipboard(st, info, &text, false);
        if st.find.open {
            st.refresh_find();
        }
    }
}

/// The file in front read again from the disk: its tab is closed (its changes are dropped) and the file is
/// opened, the caret on the line it was.
pub fn revert_file(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let index = st.tabs.active;
    let Some(doc) = st.tabs.docs.get(index) else {
        return;
    };
    let (root, key, ident, (_, head)) = (doc.root.clone(), doc.key.clone(), doc.ident.clone(), doc.selection());
    st.tabs.close(index);
    // The index goes back to the file on the disk (it was given the buffer that is dropped now).
    navigate::file_saved(st, &root.folder().join(&key));
    st.reveal = Some((
        ident,
        Found {
            line: head.line,
            start: head.column,
            end: head.column,
        },
    ));
    open_file_in(st, info, app, root, &key);
}

/// The path of the user's `keymap.json`.
fn keymap_path(st: &AppState) -> Option<PathBuf> {
    let mut kit_ref = st.kit.clone();
    let k = kit_ref.downcast_ref::<kit::Kit>()?;
    Some(azul_appkit::data::local_path(&k.data_root, &k.key(KEYMAP_FILE)))
}

/// The user's `keymap.json` read (no file: no bindings of his) and the keymap made again. A file that is too
/// large or is not an object of chords and commands is said in the Problems; the bindings stay what they were.
pub fn load_user_keys(st: &mut AppState) {
    let Some(path) = keymap_path(st) else {
        return;
    };
    if let Ok(meta) = std::fs::metadata(&path) {
        let shown = Arg::from(path.display().to_string());
        if meta.len() > keyfile::MAX_BYTES as u64 {
            let limit = Arg::from(keyfile::MAX_BYTES / 1024);
            st.fail(t_args("azcode-keymap-file-large", &[("path", shown), ("limit", limit)]), None);
            return;
        }
        let read = std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|text| keyfile::parse(&text));
        match read {
            Ok(bindings) => st.user_keys = bindings,
            Err(why) => {
                st.fail(t_args("azcode-keymap-file-bad", &[("path", shown), ("why", Arg::from(why))]), None);
                return;
            }
        }
    } else {
        st.user_keys.clear();
    }
    let preset = st.keymap.preset();
    st.remake_keymap(preset);
}

/// The user's `keymap.json` read again (the palette's Reload Keymap).
pub fn reload_keymap(st: &mut AppState) {
    load_user_keys(st);
    st.notice = t_args("azcode-keymap-reloaded", &[("count", Arg::from(st.user_keys.len()))]);
}

/// The keys of `preset` in force, kept in the settings.
pub fn use_keymap(st: &mut AppState, info: &mut CallbackInfo, preset: Preset) {
    let kit_ref = st.kit.clone();
    kit::set_value(&kit_ref, info, crate::app::KEYMAP_KEY, preset.id());
    st.sync_keymap();
    st.notice = t_args("azcode-keymap-now", &[("name", Arg::from(label(preset.label()).as_str().to_string()))]);
}

/// The user's `keymap.json` opened in the editor (an empty one is written first when there is none).
pub fn open_keymap_file(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(path) = keymap_path(st) else {
        return;
    };
    if !path.exists() {
        if let Some(folder) = path.parent() {
            let _made = std::fs::create_dir_all(folder);
        }
        if let Err(e) = std::fs::write(&path, keyfile::TEMPLATE) {
            let shown = Arg::from(path.display().to_string());
            st.fail(t_args("azcode-keymap-file-bad", &[("path", shown), ("why", Arg::from(e.to_string()))]), None);
            return;
        }
    }
    open_path(st, info, app, &path);
}

/// Whether the file with `ident` is the user's `keymap.json` (a save of it makes the keymap again).
fn is_keymap_file(st: &AppState, ident: &str) -> bool {
    keymap_path(st)
        .and_then(|path| file_root(&path))
        .is_some_and(|(root, key)| doc_ident(&root, &key) == ident)
}

// ==== The session ====

/// The session of the last run opened again: its folder, then its files, each with its caret; the tab that was in
/// front is in front again once its file is read. A folder or file that is gone is left out.
pub fn restore_session(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, session: Session) {
    if let Some(folder) = session.folder.as_deref().map(PathBuf::from).filter(|p| p.is_dir()) {
        open_workspace(st, info, app, folder_root(&folder));
        st.recent_files = session.recent.clone();
    }
    for (index, entry) in session.files.iter().enumerate() {
        let path = PathBuf::from(&entry.path);
        if !path.is_file() {
            continue;
        }
        let target = st
            .workspace
            .as_ref()
            .and_then(|w| key_of_path(&w.root, &path).map(|key| (w.root.clone(), key)))
            .or_else(|| file_root(&path));
        let Some((root, key)) = target else {
            continue;
        };
        let ident = doc_ident(&root, &key);
        if index == session.active {
            st.restore.active = Some(ident.clone());
        }
        st.restore.positions.insert(ident, Pos::new(entry.line, entry.column));
        open_file_in(st, info, app, root, &key);
    }
    // The second pane waits until the files are open.
    if let Some((entry, right)) = session.other.as_ref().filter(|_| !st.compact) {
        let path = PathBuf::from(&entry.path);
        let target = st
            .workspace
            .as_ref()
            .and_then(|w| key_of_path(&w.root, &path).map(|key| (w.root.clone(), key)))
            .or_else(|| file_root(&path));
        if let Some((root, key)) = target.filter(|_| path.is_file()) {
            st.restore.other = Some((doc_ident(&root, &key), *right, Pos::new(entry.line, entry.column)));
        }
    }
}

/// How many ticks (a quarter second each) the window must show the same session before it is written.
const SESSION_STEADY_TICKS: u32 = 4;

/// Called every tick: the session written to the settings once it has changed and the user has stopped
/// changing it (a caret that keeps moving writes nothing).
pub fn keep_session(st: &mut AppState, info: &mut CallbackInfo) {
    if !st.keeping.on {
        return;
    }
    let now = st.session().to_json();
    if now == st.keeping.saved {
        st.keeping.stable = 0;
        return;
    }
    if now != st.keeping.seen {
        st.keeping.seen = now;
        st.keeping.stable = 0;
        return;
    }
    st.keeping.stable += 1;
    if st.keeping.stable < SESSION_STEADY_TICKS {
        return;
    }
    let kit_ref = st.kit.clone();
    kit::set_value(&kit_ref, info, SESSION_KEY, &now);
    st.keeping.saved = now;
    st.keeping.stable = 0;
}

// ==== Format ====

/// The most bytes of a file that are handed to a formatter (a larger file is saved as it is).
const FORMAT_MAX_INPUT: usize = 8 * 1024 * 1024;

/// The formatter of tab `index` started on its text: `false` when the file has none, is too large, is being
/// formatted or written already. `then_save`: the file is written when the formatter is done.
fn start_format(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize, then_save: bool) -> bool {
    let Some(doc) = st.tabs.docs.get(index) else {
        return false;
    };
    let path = doc.root.folder().join(&doc.key);
    let Some(tool) = format::tool_for(&path) else {
        return false;
    };
    if st.format.jobs.iter().any(|j| j.ident == doc.ident) {
        return false;
    }
    let Some((text, revision)) = doc.with_text(|t| (t.buffer.text(), t.buffer.revision())) else {
        return false;
    };
    if text.len() > FORMAT_MAX_INPUT {
        let limit = Arg::from(FORMAT_MAX_INPUT / (1024 * 1024));
        st.notice = t_args("azcode-format-too-large", &[("name", Arg::from(doc.name.as_str())), ("limit", limit)]);
        return false;
    }
    st.format.next += 1;
    let generation = st.format.next;
    st.format.jobs.push(FormatJob { generation, ident: doc.ident.clone(), name: doc.name.clone(), revision, then_save });
    let job = formatter::Job {
        tool,
        file: path,
        text: text.into_bytes(),
        path: st.compile.shell_path.clone().map(Into::into),
        time: format::TIME,
        most: format::MAX_OUTPUT,
    };
    procrun::spawn_formatter(info, job, generation, app.clone(), on_format_chunk);
    true
}

/// Format File: the formatter of the file in front, its answer put in the file as an edit (one undo step).
pub fn format_file(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some(doc) = st.tabs.active() else {
        return;
    };
    let name = doc.name.clone();
    if format::tool_for(&doc.root.folder().join(&doc.key)).is_none() {
        st.notice = t_args("azcode-format-none", &[("name", Arg::from(name))]);
        return;
    }
    let index = st.tabs.active;
    let _started = start_format(st, info, app, index, false);
}

/// What a formatter wrote (or why it did not) came back.
pub extern "C" fn on_format_chunk(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some((generation, chunk)) = procrun::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    match chunk {
        procrun::Chunk::Path(path) => st.compile.shell_path = Some(path),
        procrun::Chunk::Formatted(came) => finish_format(st, &mut info, &handle, generation, came),
        procrun::Chunk::Lines(_) | procrun::Chunk::Ended { .. } => {}
    }
    Update::RefreshDom
}

/// The first lines of what a formatter said on its standard error, in one line of words.
fn said(stderr: &str) -> String {
    let joined: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).take(3).collect();
    let text = joined.join(" ");
    match text.char_indices().nth(300) {
        Some((cut, _)) => format!("{}...", &text[..cut]),
        None => text,
    }
}

/// A formatter ended: its text put in the file, or what went wrong said; a file that waited to be saved is
/// saved (as it is when nothing could be done).
fn finish_format(
    st: &mut AppState,
    info: &mut CallbackInfo,
    app: &RefAny,
    generation: u64,
    came: Result<Ran, NoRun>,
) {
    let Some(at) = st.format.jobs.iter().position(|j| j.generation == generation) else {
        return;
    };
    let job = st.format.jobs.remove(at);
    let name = Arg::from(job.name.as_str());
    let problem = match came {
        Err(why) => Some(t_args("azcode-format-missing", &[("why", Arg::from(why.to_string()))])),
        Ok(Ran { end: End::OverTime(_) | End::Quiet(_), .. }) => Some(t_args("azcode-format-timeout", &[("name", name)])),
        Ok(Ran { end: End::TooMuch, .. }) => Some(t_args("azcode-format-output-large", &[("name", name)])),
        // an output that is not whole would cut the file
        Ok(Ran { end: End::Code(0), out: Printed { bytes, rest: Rest::Complete }, .. }) => match String::from_utf8(bytes) {
            Ok(text) => {
                let index = st.tabs.docs.iter().position(|d| d.ident == job.ident);
                match index.and_then(|i| st.tabs.docs.get_mut(i)) {
                    Some(doc) if doc.with_text(|t| t.buffer.revision()) == Some(job.revision) => {
                        if doc.replace_text(&text) {
                            println!("AZCODE_FORMAT_DONE {}", job.name);
                        }
                        None
                    }
                    Some(_) => Some(t_args("azcode-format-stale", &[("name", name)])),
                    None => None,
                }
            }
            Err(_) => Some(t_args("azcode-format-not-text", &[("name", name)])),
        },
        Ok(Ran { end: end @ (End::Code(_) | End::Signal(_) | End::Stopped | End::NotKnown(_)), err, .. }) => {
            let message = Some(said(&err.text())).filter(|words| !words.is_empty()).unwrap_or_else(|| end.to_string());
            Some(t_args("azcode-format-failed", &[("name", name), ("message", Arg::from(message))]))
        }
    };
    if let Some(message) = problem {
        st.fail(message, Some(job.name.as_str()));
    }
    if job.then_save {
        st.format.done.push(job.ident);
        save(st, info, app);
        start_pending_run(st, info, app);
    }
}

// ==== The compile loop ====

/// The folder a tool runs in for the file in front (else the workspace's folder): the nearest folder above it
/// with the tool's marker file (`Cargo.toml`, `go.mod`).
fn tool_folder(st: &AppState, tool: Tool) -> Result<PathBuf, String> {
    let anchor = st
        .tabs
        .active()
        .map(|d| d.root.folder().join(&d.key))
        .or_else(|| st.workspace.as_ref().map(|w| w.root.folder()));
    let Some(anchor) = anchor else {
        return Err(t_args("azcode-compile-no-folder", &[]));
    };
    compile::project_root(&anchor, tool.marker()).ok_or_else(|| {
        t_args(
            "azcode-compile-no-project",
            &[("marker", Arg::from(tool.marker())), ("where", Arg::from(anchor.display().to_string()))],
        )
    })
}

/// A tool run in the project of the file in front: the files with changes in that project are saved first (the
/// run starts when the writes are done), then the process starts on a Thread and the Compile tab shows it.
pub fn run_tool(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, tool: Tool) {
    st.compile.args = None;
    match tool_folder(st, tool) {
        Ok(folder) => run_tool_in(st, info, app, tool, folder),
        Err(why) => st.notice = why,
    }
}

/// The process of `tool` started in `folder` (the Compile tab in front).
fn start_run(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, tool: Tool, folder: PathBuf) {
    let (generation, cancel) = st.compile.begin(tool, folder.clone());
    st.walk_search = false;
    crate::terminal::show_tab(st, info, app, PanelTab::Compile);
    let (program, own) = tool.argv();
    let spec = procrun::Spec {
        program: program.to_string(),
        args: st.compile.args.clone().unwrap_or_else(|| own.iter().map(|a| (*a).to_string()).collect()),
        folder,
        path: st.compile.shell_path.clone(),
    };
    println!("AZCODE_COMPILE_START {}", tool.name());
    st.diag.say(&t_args("azcode-compile-started", &[("command", Arg::from(st.compile.run.as_ref().map_or_else(|| tool.command_line(), |r| r.command.clone())))]));
    procrun::spawn(info, spec, generation, cancel, app.clone(), on_compile_chunk);
}

/// `tool` run in `folder` with `args` in place of its own (the test at the caret): the same as [`run_tool`] otherwise.
pub fn run_tool_args(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, tool: Tool, folder: PathBuf, args: Vec<String>) {
    st.compile.args = Some(args);
    run_tool_in(st, info, app, tool, folder);
}

/// The tool that waited for the files to be written, started when nothing is being written any more.
fn start_pending_run(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if !st.is_saving() {
        if let Some((tool, folder)) = st.compile.pending.take() {
            start_run(st, info, app, tool, folder);
        }
    }
}

/// The last tool run again (in the folder it ran in).
pub fn repeat_task(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    let Some((tool, folder)) = st.compile.last.clone() else {
        st.notice = t_args("azcode-compile-nothing-to-repeat", &[]);
        return;
    };
    run_tool_in(st, info, app, tool, folder);
}

/// `tool` run in `folder`: the files with changes in it are written first, the run starts when that is done.
fn run_tool_in(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, tool: Tool, folder: PathBuf) {
    let waits = st.tabs.docs.iter().any(|d| d.dirty && d.root.folder().join(&d.key).starts_with(&folder));
    if waits {
        st.compile.pending = Some((tool, folder));
        save(st, info, app);
        if !st.is_saving() {
            if let Some((tool, folder)) = st.compile.pending.take() {
                start_run(st, info, app, tool, folder);
            }
        }
        return;
    }
    start_run(st, info, app, tool, folder);
}

/// A batch of a run's output, or its end (on the UI thread).
pub extern "C" fn on_compile_chunk(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some((generation, chunk)) = procrun::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    match chunk {
        procrun::Chunk::Path(path) => st.compile.shell_path = Some(path),
        procrun::Chunk::Lines(lines) => {
            let lines: Vec<(String, bool)> = lines.into_iter().map(|l| (l.text, l.stderr)).collect();
            st.compile.take_lines(generation, &lines);
        }
        procrun::Chunk::Formatted(_) => {}
        procrun::Chunk::Ended { code, failure } => {
            st.compile.take_end(generation, code, failure.as_deref());
            if let Some(run) = st.compile.run.as_ref().filter(|r| r.generation == generation) {
                println!(
                    "AZCODE_COMPILE_END {} {} {} {}",
                    run.tool.name(),
                    code.map_or_else(|| "-".to_string(), |c| c.to_string()),
                    run.results.errors(),
                    run.results.warnings()
                );
                let summary = t_args(
                    "azcode-compile-summary",
                    &[
                        ("command", Arg::from(run.command.as_str())),
                        ("errors", Arg::from(run.results.errors())),
                        ("warnings", Arg::from(run.results.warnings())),
                    ],
                );
                st.diag.say(&summary);
                let root = st.workspace.as_ref().map(|w| w.root.clone());
                let found = compile::problems_of(run, &|path| root.as_ref().and_then(|r| key_of_path(r, path)));
                st.diag.replace_run_problems(found);
                st.refresh_marks();
            }
        }
    }
    Update::RefreshDom
}

/// A place opened in the editor: `path` with the caret at `line` and `column` (counted from 0). A file that is
/// open comes to the front; another is read first.
pub fn open_place(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, path: &Path, line: usize, column: usize) {
    let target = st
        .workspace
        .as_ref()
        .and_then(|w| key_of_path(&w.root, path).map(|key| (w.root.clone(), key)))
        .or_else(|| file_root(path));
    let Some((root, key)) = target else {
        st.fail(t_args("azcode-not-a-file", &[("path", Arg::from(path.display().to_string()))]), None);
        return;
    };
    let ident = doc_ident(&root, &key);
    st.phone.drawer = false;
    if let Some(i) = st.tabs.find(&ident) {
        st.tabs.active = i;
        st.tabs.docs[i].select(Found { line, start: column, end: column });
        st.refresh_find();
        reveal_active_tab(st, info);
        focus_soon(info, ids::EDITOR.as_str());
        return;
    }
    st.restore.positions.insert(ident, Pos::new(line, column));
    open_file_in(st, info, app, root, &key);
}

/// F9, F10, F11: the first, the previous, the next place of the last list - the places of the last run, or the
/// matches of the last search of the folder - opened in the editor.
pub fn walk_places(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, walk: Walk) {
    let (step, place) = if st.walk_search || st.compile.run.is_none() {
        let mut places = st.search.places();
        let step = places.walk(walk);
        st.search.cursor = places.cursor();
        let place = places.current().cloned().zip(st.workspace.as_ref().map(|w| w.root.folder()));
        (step, place)
    } else {
        let Some(run) = st.compile.run.as_mut() else {
            return;
        };
        let step = run.results.walk(walk);
        let place = run.results.current().cloned().map(|item| (item, run.folder.clone()));
        (step, place)
    };
    match (step, place) {
        (Step::Empty, _) => st.notice = t_args("azcode-compile-no-places", &[]),
        (Step::NoMore, _) => st.notice = t_args("azcode-compile-no-more", &[]),
        (Step::At(_), Some((item, folder))) => {
            let path = compile::resolve_place(&folder, &item.file);
            open_place(st, info, app, &path, item.line, item.column);
            st.notice = item.text;
        }
        (Step::At(_), None) => {}
    }
}

/// A click on line `index` of the Compile tab's output: the place it names is opened.
pub fn open_compile_line(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny, index: usize) {
    let Some(run) = st.compile.run.as_ref() else {
        return;
    };
    let Some(link) = run.lines.get(index).and_then(|l| l.link.clone()) else {
        return;
    };
    let path = compile::resolve_place(&run.folder, &link.file);
    open_place(st, info, app, &path, link.line.saturating_sub(1), link.column.saturating_sub(1));
}

/// What Escape (and the phone's BACK) closes next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closes {
    /// The palette over the window.
    Palette,
    /// The phone's drawer, over its scrim.
    Drawer,
    /// The phone's panel, the bottom sheet (a desktop's panel keeps Escape for the terminal in it).
    Sheet,
    /// The find and go-to bars.
    Bars,
}

/// The topmost thing Escape closes, `None` when nothing is open that it closes: the overlays first (the palette, the drawer, the sheet),
/// then the bars of the editor.
#[must_use]
pub fn escape_closes(st: &AppState) -> Option<Closes> {
    if st.palette.is_some() {
        Some(Closes::Palette)
    } else if st.phone.drawer {
        Some(Closes::Drawer)
    } else if st.compact && st.panel.open {
        Some(Closes::Sheet)
    } else if st.find.open || st.goto.is_some() {
        Some(Closes::Bars)
    } else {
        None
    }
}

// ==== The focus of a node the next build makes ====

/// What a focus timer looks for: a DOM id.
struct FocusRequest {
    id: String,
}

/// Focuses the node with DOM id `id` once the window has it. The engine
/// resolves a focus against the layout it has NOW, so a node that the
/// rebuild this callback asks for makes (the find field, quick open) cannot
/// be focused from here: a timer looks for it every 40 ms (two seconds at
/// most), as AzMail's compose window does for its editor.
pub fn focus_soon(info: &mut CallbackInfo, id: &str) {
    let timer = Timer::create(
        RefAny::new(FocusRequest { id: id.to_string() }),
        on_focus_tick,
        info.get_system_time_fn(),
    )
    .with_interval(Duration::System(SystemTimeDiff::from_millis(40)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn on_focus_tick(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(id) = data.downcast_ref::<FocusRequest>().map(|r| r.id.clone()) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let tries = info.call_count;
    let mut callback_info = info.callback_info;
    let dom = DomId { inner: 0 };
    let node = callback_info.get_node_id_by_id_attribute(dom, id.as_str());
    if node.into_raw() == 0 {
        return if tries > 50 {
            TimerCallbackReturn::terminate_unchanged()
        } else {
            TimerCallbackReturn::continue_unchanged()
        };
    }
    callback_info.set_focus(FocusTarget::Id(DomNodeId { dom, node }));
    TimerCallbackReturn::terminate_unchanged()
}

/// What a reveal timer looks for: a DOM id.
struct RevealRequest {
    id: String,
}

/// Scrolls the node with DOM id `id` into view once the window has it (the same wait as [`focus_soon`]: the
/// node may be one the rebuild this callback asks for makes).
pub fn reveal_soon(info: &mut CallbackInfo, id: &str) {
    let timer = Timer::create(
        RefAny::new(RevealRequest { id: id.to_string() }),
        on_reveal_tick,
        info.get_system_time_fn(),
    )
    .with_interval(Duration::System(SystemTimeDiff::from_millis(40)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn on_reveal_tick(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(id) = data.downcast_ref::<RevealRequest>().map(|r| r.id.clone()) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let tries = info.call_count;
    let mut callback_info = info.callback_info;
    let dom = DomId { inner: 0 };
    let node = callback_info.get_node_id_by_id_attribute(dom, id.as_str());
    if node.into_raw() == 0 {
        return if tries > 50 {
            TimerCallbackReturn::terminate_unchanged()
        } else {
            TimerCallbackReturn::continue_unchanged()
        };
    }
    callback_info.scroll_node_into_view(DomNodeId { dom, node }, ScrollIntoViewOptions::nearest());
    TimerCallbackReturn::terminate_unchanged()
}

/// The tab in front scrolled into view in the tab strip (which scrolls sideways when the tabs do not fit): the
/// phone's slot of the tab (its name and its close button), the desktop's name.
pub fn reveal_active_tab(st: &AppState, info: &mut CallbackInfo) {
    let id = if st.compact {
        ids::tab_slot(st.tabs.active)
    } else {
        ids::tab(st.tabs.active)
    };
    reveal_soon(info, id.as_str());
}

// ==== The answers ====

/// What the drive threads did: a folder listed, a file read or written, the
/// workspace's files indexed, the folder's branch read. A listing, an index
/// or a branch of a workspace that is no longer open is dropped.
pub extern "C" fn on_drive_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = storage::take_drive_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let root = reply.root;
    let current = st.workspace.as_ref().is_some_and(|w| w.root == root);
    let mut wrote = false;
    for outcome in reply.outcomes {
        match outcome {
            DriveOutcome::Listed {
                folder,
                folders,
                files,
                error,
            } => {
                if !current {
                    continue;
                }
                if let Some(e) = error {
                    st.fail(
                        t_args(
                            "azcode-folder-unlisted",
                            &[("folder", Arg::from(folder.as_str())), ("why", Arg::from(e.to_string()))],
                        ),
                        None,
                    );
                }
                let empty_sample = folder.is_empty()
                    && folders.is_empty()
                    && files.is_empty()
                    && st.sample
                    && root.data_tree;
                if empty_sample && !st.writing_sample {
                    st.writing_sample = true;
                    kit::spawn_file_jobs(&mut info, &st.data_root, sample::jobs(), handle.clone(), TAG_SAMPLE, on_files_done);
                    continue;
                }
                let n = folders.len() + files.len();
                if let Some(w) = st.workspace.as_mut() {
                    w.set_listing(&folder, folders, files);
                }
                println!("AZCODE_LISTED {} {n}", if folder.is_empty() { "/" } else { folder.as_str() });
                if folder.is_empty() {
                    if let Some(line) = st.timing.listed(n) {
                        println!("{line}");
                    }
                }
                // A phone's first look is code: the file the start named, once the root is listed (a sample that
                // has just been written is listed again after it, so this waits for the answer with files in it).
                if folder.is_empty() && n > 0 {
                    if let Some(first) = st.open_first.take().filter(|_| st.tabs.docs.is_empty()) {
                        open_file_in(st, &mut info, &handle, root.clone(), &first);
                    }
                }
            }
            DriveOutcome::Read { key, result } => match result {
                Ok(bytes) => {
                    let id = st.new_id();
                    let grammar = st.grammar();
                    let mut doc = Doc::open(id, &root, &key, &bytes, &grammar);
                    println!("AZCODE_OPENED {key} {}", doc.line_count);
                    if let Some(line) = st.timing.read(&key, bytes.len()) {
                        println!("{line}");
                    }
                    st.diag.say(&t_args("azcode-opened-file", &[("file", Arg::from(key.as_str()))]));
                    if let Some((ident, found)) = st.reveal.take() {
                        if ident == doc.ident {
                            doc.select(found);
                        } else {
                            st.reveal = Some((ident, found));
                        }
                    }
                    // A file of the session opened again: its caret, and the tab that was in front stays in front.
                    let restoring = match st.restore.positions.remove(&doc.ident) {
                        Some(at) => {
                            doc.select(Found { line: at.line, start: at.column, end: at.column });
                            true
                        }
                        None => false,
                    };
                    st.tabs.open(doc);
                    st.refresh_marks();
                    if restoring {
                        if let Some(i) = st.restore.active.as_deref().and_then(|ident| st.tabs.find(ident)) {
                            st.tabs.active = i;
                        }
                        if st.restore.positions.is_empty() {
                            st.restore.active = None;
                            if let Some((ident, right, at)) = st.restore.other.take() {
                                if st.tabs.find(&ident).is_some() {
                                    let mut view = CodeViewView::create();
                                    view.set_cursor(CodeViewPosition::create(
                                        u32::try_from(at.line).unwrap_or(u32::MAX),
                                        u32::try_from(at.column).unwrap_or(u32::MAX),
                                    ));
                                    st.panes = Some(Panes { ident, view, other_right: right });
                                }
                            }
                        }
                    }
                    st.refresh_find();
                    focus_soon(&mut info, ids::EDITOR.as_str());
                    reveal_active_tab(st, &mut info);
                }
                Err(e) => {
                    st.fail(
                        t_args(
                            "azcode-file-unread",
                            &[("file", Arg::from(key.as_str())), ("why", Arg::from(e.to_string()))],
                        ),
                        Some(key.as_str()),
                    );
                }
            },
            DriveOutcome::Written { key, result } => {
                let ident = doc_ident(&root, &key);
                let pending = st
                    .saving
                    .iter()
                    .position(|p| p.ident == ident)
                    .map(|i| st.saving.remove(i));
                match result {
                    Ok(()) => {
                        if let (Some(p), Some(i)) = (pending, st.tabs.find(&ident)) {
                            let doc = &mut st.tabs.docs[i];
                            doc.with_text(|t| t.buffer.mark_saved_at(p.revision));
                            doc.refresh();
                        }
                        wrote = true;
                        if is_keymap_file(st, &ident) {
                            reload_keymap(st);
                        }
                        st.diag.say(&t_args("azcode-saved-file", &[("file", Arg::from(key.as_str()))]));
                        navigate::file_saved(st, &root.folder().join(&key));
                        println!("AZCODE_SAVED {key}");
                    }
                    Err(e) => {
                        st.close_after_save = false;
                        st.fail(
                            t_args(
                                "azcode-file-unsaved",
                                &[("file", Arg::from(key.as_str())), ("why", Arg::from(e.to_string()))],
                            ),
                            Some(key.as_str()),
                        );
                    }
                }
            }
            DriveOutcome::Indexed {
                files,
                complete,
                error,
            } => {
                if !current {
                    continue;
                }
                if let Some(e) = error {
                    st.fail(t_args("azcode-index-failed", &[("why", Arg::from(e.to_string()))]), None);
                } else if !complete {
                    st.notice = t_args("azcode-index-first", &[("count", Arg::from(files.len()))]);
                    st.diag.say(&st.notice.clone());
                }
                println!("AZCODE_INDEXED {}", files.len());
                st.index = files;
                st.index_state = IndexState::Done;
            }
            DriveOutcome::Branch { folder, branch } => {
                if !current || folder != root.drive_root {
                    continue;
                }
                println!("AZCODE_BRANCH {}", branch.as_deref().unwrap_or("-"));
                st.branch = branch;
            }
            DriveOutcome::Status { folder, status } => {
                let asked = if st.git.scope.is_empty() { root.drive_root.clone() } else { root.drive_root.join(&st.git.scope) };
                if !current || folder != asked {
                    continue;
                }
                println!("{}", git_line(&status));
                if let Some(line) = st.timing.git() {
                    println!("{line}");
                }
                if let git::Status::Repository { branch, .. } = &status {
                    st.branch.clone_from(branch);
                }
                st.git = GitState {
                    status: Some(status),
                    loading: false,
                    scope: std::mem::take(&mut st.git.scope),
                };
            }
            DriveOutcome::TaskFiles { files } => {
                if !current {
                    continue;
                }
                let found = tasks::detect(&files);
                println!("AZCODE_TASKS {}", found.len());
                // A cap is told: a source with this many may have had more (a package.json of thousands of scripts).
                for source in tasks::ALL {
                    if found.iter().filter(|t| t.source == source).count() >= tasks::MAX_TASKS {
                        st.diag.say(&t_args(
                            "azcode-tasks-capped",
                            &[("count", Arg::from(tasks::MAX_TASKS)), ("file", Arg::from(source.file()))],
                        ));
                    }
                }
                st.tasks = TaskState {
                    tasks: found,
                    loaded: true,
                };
            }
        }
    }
    // A file written is a change git knows of: the view's answer is asked again.
    if wrote && st.side == Side::Git {
        refresh_git(st, &mut info, &handle);
    }
    if st.close_after_save && !st.is_saving() && !st.any_dirty() {
        info.close_window();
    }
    // A tool that waited for the files to be written starts now.
    start_pending_run(st, &mut info, &handle);
    Update::RefreshDom
}

/// A search of the folder came back: its results shown (unless a newer
/// search was asked for, or the workspace changed).
pub extern "C" fn on_search_done(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(reply) = storage::take_search_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    let current = st.workspace.as_ref().is_some_and(|w| w.root == reply.root);
    if !current || reply.generation != st.search.generation {
        return Update::DoNothing;
    }
    let outcome = reply.outcome;
    st.search.running = false;
    st.search.cancel = None;
    st.search.results = outcome.files;
    st.search.searched = outcome.searched;
    st.search.complete = outcome.complete;
    if let Some(e) = outcome.error {
        st.fail(search_failed(&e.to_string()), None);
    }
    st.diag.say(&t_args(
        "azcode-searched",
        &[
            ("query", Arg::from(st.search.query.as_str())),
            ("hits", Arg::from(st.search.hit_count())),
            ("files", Arg::from(st.search.results.len())),
        ],
    ));
    println!("AZCODE_SEARCHED {} {}", st.search.hit_count(), st.search.results.len());
    if let Some(line) = st.timing.searched(st.search.hit_count(), st.search.results.len(), st.search.searched) {
        println!("{line}");
    }
    Update::RefreshDom
}

/// The sample's files were written: list the workspace again.
pub extern "C" fn on_files_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let st = &mut *guard;
    if reply.tag != TAG_SAMPLE {
        return Update::DoNothing;
    }
    st.writing_sample = false;
    // Written once: an empty listing after this is not a reason to write again.
    st.sample = false;
    if let Some(e) = reply.outcomes.iter().find_map(|o| o.error()) {
        st.fail(sample_failed(&e), None);
    }
    // The sample's files are there now: the code index reads them.
    navigate::open_index(st, &mut info, &handle);
    if let Some(root) = st.workspace.as_ref().map(|w| w.root.clone()) {
        // The tasks were asked for when the folder was still empty (the sample's Cargo.toml was not there yet).
        storage::spawn_drive_jobs(
            &mut info,
            &root,
            vec![DriveJob::List { folder: String::new() }, DriveJob::TaskFiles],
            handle,
            on_drive_done,
        );
    }
    Update::RefreshDom
}

/// Every quarter second: the open files whose view asked for a line too far
/// down get their walk on a Thread.
pub extern "C" fn highlight_tick(mut app: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let handle = app.clone();
    let jobs: Vec<(u64, HighlightJob)> = match app.downcast_ref::<AppState>() {
        Some(st) => st
            .tabs
            .docs
            .iter()
            .filter_map(|d| {
                d.with_text(|t| {
                    let line = t.walk_to.take()?;
                    if t.walking {
                        return None;
                    }
                    t.walking = true;
                    let buffer = &t.buffer;
                    Some(t.highlighter.job_for(line, &|i| buffer.line(i)))
                })
                .flatten()
                .map(|job| (d.id, job))
            })
            .collect(),
        None => return TimerCallbackReturn::continue_unchanged(),
    };
    for (doc, job) in jobs {
        storage::spawn_highlight(&mut info.callback_info, doc, job, handle.clone(), on_highlight_done);
    }
    if let Some(mut st) = app.downcast_mut::<AppState>() {
        st.note_front_file();
        keep_session(&mut st, &mut info.callback_info);
    }
    TimerCallbackReturn::continue_unchanged()
}

/// A walk came back: its checkpoints taken in (unless the text changed).
pub extern "C" fn on_highlight_done(mut app: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(reply) = storage::take_highlight_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let Some(guard) = app.downcast_ref::<AppState>() else {
        return Update::DoNothing;
    };
    let Some(doc) = guard.tabs.docs.iter().find(|d| d.id == reply.doc) else {
        return Update::DoNothing;
    };
    let result = reply.result;
    doc.with_text(|t| {
        t.walking = false;
        if let Some(r) = result {
            t.highlighter.adopt(r);
        }
    });
    Update::RefreshDom
}

/// What stdout says of a git answer (for scripts): `AZCODE_GIT <branch> <changes> <more>`, `AZCODE_GIT none`
/// (no repository), `AZCODE_GIT unavailable`.
#[must_use]
pub fn git_line(status: &git::Status) -> String {
    match status {
        git::Status::Repository { branch, changes, more, .. } => {
            format!("AZCODE_GIT {} {} {more}", branch.as_deref().unwrap_or("-"), changes.len())
        }
        git::Status::Repositories(repos) => format!("AZCODE_GIT repositories {}", repos.len()),
        git::Status::NoRepository => "AZCODE_GIT none".to_string(),
        git::Status::Unavailable(_) => "AZCODE_GIT unavailable".to_string(),
    }
}

/// The notice when the folder could not be searched (`why`: the drive's own words).
pub(crate) fn search_failed(why: &str) -> String {
    t_args("azcode-search-failed", &[("why", Arg::from(why))])
}

/// The notice when the sample's files could not be written.
pub(crate) fn sample_failed(why: &str) -> String {
    t_args("azcode-sample-failed", &[("why", Arg::from(why))])
}

#[cfg(test)]
#[path = "commands_test.rs"]
mod tests;
