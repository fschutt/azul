//! What an op may reach beyond the window: files, folders, keys, other programs.
//!
//! The dispatcher makes one [`May`] for each request, asks it about the op, and hands it to the op's code: that is the only way to a file.
//! What it allows depends on who wrote the scenario ([`Scenarios`]) and on who asks ([`AskedBy`]).
//!
//! - `Own`: a developer debugs their app with `AZ_DEBUG=8765`, or runs a file they wrote, `AZ_E2E=save.json`. An op may name any file, as a
//!   command in the developer's terminal may.
//! - `OfOthers`: a person works in `AzBuilder` with a project that somebody sent. A test in it is a text of a stranger. `assert_screenshot`
//!   with `"save_actual": "/Users/anna/.zshrc"` would write a picture over that file, and `project_open` with `~` would let the next step
//!   write what it likes into the home folder. There an op names only files of the open project, and a step of a test drives the window
//!   and does nothing else.
//!
//! What the person does in the page itself (open a folder, save) stays allowed. The page marks each step of a test that it sends
//! (`"asked_by": "test"`), the runner of whole tests marks them itself.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use super::{
    project::{ensure_inside, rel_components},
    DebugEvent,
};
use crate::settings::Scenarios;

/// Who asks for an op.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskedBy {
    /// A person: a button of the editor's page, or a program that they let talk to the debug server.
    Person,
    /// A step of a test, or its setup.
    Test,
}

/// The files that an op may name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Files {
    /// Each file that the process can open.
    Any,
    /// Those in the open project; the path is its canonical folder.
    InProject(PathBuf),
    /// None: no project is open.
    NoProject,
}

impl Files {
    fn of(scenarios: Scenarios, project: Option<&Path>) -> Self {
        match (scenarios, project) {
            (Scenarios::Own, _) => Self::Any,
            (Scenarios::OfOthers, Some(root)) => Self::InProject(root.to_path_buf()),
            (Scenarios::OfOthers, None) => Self::NoProject,
        }
    }

    /// The place of the file that `op` calls `path`. In a project it is a path below the project's folder (`shots/start.png`); one that
    /// begins with the folder itself is taken too.
    ///
    /// # Errors
    /// The sentence for the answer: no project is open, or the path leaves its folder, by `..`, by its spelling or through a link.
    fn place(&self, op: &str, path: &str) -> Result<PathBuf, String> {
        let root = match self {
            Self::Any => return Ok(PathBuf::from(path)),
            Self::NoProject => return Err(format!("{op}: {path:?} is refused: open a project first, an op names only files in it")),
            Self::InProject(root) => root,
        };
        let below = Path::new(path).strip_prefix(root).ok().and_then(Path::to_str).unwrap_or(path);
        let refused = |why: String| format!("{op}: {path:?} is refused, an op names only files in the open project: {why}");
        let parts = rel_components(below).map_err(refused)?;
        if parts.is_empty() {
            return Err(refused("it names no file".to_string()));
        }
        let mut file = root.clone();
        file.extend(parts);
        ensure_inside(root, &file, below).map_err(refused)?;
        Ok(file)
    }
}

/// How far an op reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    /// The window and what it shows. A file that it names goes through [`May::place`].
    Window,
    /// The project: which folder is open, what is in it, and the design and components that the window will save into it.
    Project,
    /// The computer: keys of the person, the clipboard, notifications, other programs. The commands and the state of the app itself are here
    /// too: what they reach, only the app knows.
    Computer,
}

/// Every op is named here, so a new one does not compile before somebody has said how far it reaches.
const fn reach_of(event: &DebugEvent) -> Reach {
    match event {
        DebugEvent::CallbackApi { .. } | DebugEvent::OpenFile { .. } | DebugEvent::Share { .. } | DebugEvent::SimulateOpen { .. }
        | DebugEvent::DumpProfile { .. } | DebugEvent::NotificationEvent { .. } | DebugEvent::CustomOp { .. }
        | DebugEvent::SetAppState { .. } => Reach::Computer,
        DebugEvent::ProjectInfo { .. } | DebugEvent::ProjectOpen { .. } | DebugEvent::ProjectClose { .. } | DebugEvent::ProjectList { .. }
        | DebugEvent::ProjectReadFile { .. } | DebugEvent::ProjectWriteFile { .. } | DebugEvent::ProjectCreate { .. }
        | DebugEvent::ProjectRename { .. } | DebugEvent::ProjectDelete { .. } | DebugEvent::ProjectSave { .. }
        | DebugEvent::ProjectLoad { .. } | DebugEvent::ProjectExportZip { .. } | DebugEvent::ProjectImportZip { .. }
        | DebugEvent::BuilderInsert { .. } | DebugEvent::BuilderMove { .. } | DebugEvent::BuilderDelete { .. }
        | DebugEvent::BuilderSetAttribute { .. } | DebugEvent::BuilderSetStylesheet { .. } | DebugEvent::BuilderDuplicate { .. }
        | DebugEvent::BuilderLoadDocument { .. } | DebugEvent::BuilderUndo { .. } | DebugEvent::BuilderRedo { .. }
        | DebugEvent::BuilderReset { .. } | DebugEvent::BuilderConvertToComponent { .. } | DebugEvent::ImportComponentLibrary { .. }
        | DebugEvent::CreateLibrary { .. } | DebugEvent::DeleteLibrary { .. } | DebugEvent::CreateComponent { .. }
        | DebugEvent::DeleteComponent { .. } | DebugEvent::UpdateComponent { .. } | DebugEvent::UpdateComponentRenderFn { .. } => Reach::Project,
        DebugEvent::GetProfileReport { .. } | DebugEvent::ListAppOps { .. } | DebugEvent::MouseMove { .. }
        | DebugEvent::MouseDown { .. } | DebugEvent::MouseUp { .. } | DebugEvent::Click { .. } | DebugEvent::DoubleClick { .. }
        | DebugEvent::Scroll { .. } | DebugEvent::Wheel { .. } | DebugEvent::KeyDown { .. } | DebugEvent::KeyUp { .. }
        | DebugEvent::TextInput { .. } | DebugEvent::Paste { .. } | DebugEvent::ImeCompositionUpdate { .. }
        | DebugEvent::ImeCompositionCommit { .. } | DebugEvent::ImeCompositionCancel { .. } | DebugEvent::TouchStart { .. }
        | DebugEvent::TouchMove { .. } | DebugEvent::TouchEnd { .. } | DebugEvent::TouchCancel { .. } | DebugEvent::PenDown { .. }
        | DebugEvent::PenMove { .. } | DebugEvent::PenUp { .. } | DebugEvent::Swipe { .. } | DebugEvent::Pinch { .. }
        | DebugEvent::Rotate { .. } | DebugEvent::LongPress { .. } | DebugEvent::Resize { .. } | DebugEvent::Move { .. }
        | DebugEvent::Focus { .. } | DebugEvent::Blur { .. } | DebugEvent::FocusNode { .. } | DebugEvent::AccessibilityAction { .. }
        | DebugEvent::Close { .. } | DebugEvent::DpiChanged { .. } | DebugEvent::GetMode { .. } | DebugEvent::SetMode { .. }
        | DebugEvent::GetTheme { .. } | DebugEvent::SetTheme { .. } | DebugEvent::GetDisplayFeatures { .. }
        | DebugEvent::SetDisplayPreset { .. } | DebugEvent::SetKeyboardInset { .. } | DebugEvent::GetSystemAccessibility { .. }
        | DebugEvent::SetSystemAccessibility { .. } | DebugEvent::GetSystemLanguage { .. } | DebugEvent::SetSystemLanguage { .. }
        | DebugEvent::SetSystemAnimations { .. } | DebugEvent::ToggleTabContent { .. } | DebugEvent::GetTabContent { .. }
        | DebugEvent::GetState { .. } | DebugEvent::GetDom { .. } | DebugEvent::HitTest { .. } | DebugEvent::GetLogs { .. }
        | DebugEvent::GetHtmlString { .. } | DebugEvent::GetNodeCssProperties { .. } | DebugEvent::GetNodeLayout { .. }
        | DebugEvent::TickAnimations { .. } | DebugEvent::GetAnimations { .. } | DebugEvent::GetAllNodesLayout { .. }
        | DebugEvent::GetDomTree { .. } | DebugEvent::ListDoms { .. } | DebugEvent::ListWindows { .. } | DebugEvent::ListPopups { .. }
        | DebugEvent::Back { .. } | DebugEvent::GetNodeHierarchy { .. } | DebugEvent::GetLayoutTree { .. }
        | DebugEvent::GetDisplayList { .. } | DebugEvent::GetScrollStates { .. } | DebugEvent::GetScrollableNodes { .. }
        | DebugEvent::ScrollNodeBy { .. } | DebugEvent::ScrollNodeTo { .. } | DebugEvent::ScrollIntoView { .. }
        | DebugEvent::FindNodeByText { .. } | DebugEvent::ClickNode { .. } | DebugEvent::GetScrollbarInfo { .. }
        | DebugEvent::GetVirtualViewStates { .. } | DebugEvent::GetVirtualViewLayout { .. } | DebugEvent::GetSelectionState { .. }
        | DebugEvent::DumpSelectionManager { .. } | DebugEvent::GetDragState { .. } | DebugEvent::GetDragContext { .. }
        | DebugEvent::Relayout { .. } | DebugEvent::Redraw { .. } | DebugEvent::WaitFrame { .. } | DebugEvent::WaitSettled { .. }
        | DebugEvent::Wait { .. } | DebugEvent::Mock { .. } | DebugEvent::GlobalHotkey { .. } | DebugEvent::GlobalHotkeyAnswer { .. }
        | DebugEvent::GlobalHotkeySettle { .. } | DebugEvent::GamepadConnect { .. } | DebugEvent::GamepadDisconnect { .. }
        | DebugEvent::GamepadButton { .. } | DebugEvent::GamepadAxis { .. } | DebugEvent::SimulateLifecycle { .. }
        | DebugEvent::Suspend { .. } | DebugEvent::ListWebviews { .. } | DebugEvent::SimulateWebviewNavigation { .. }
        | DebugEvent::SimulateWebviewLoadFinished { .. } | DebugEvent::SimulateWebviewTitle { .. }
        | DebugEvent::SimulateWebviewLoadFailed { .. } | DebugEvent::Print { .. } | DebugEvent::PrintResponse { .. }
        | DebugEvent::TakeScreenshot { .. } | DebugEvent::TakeNativeScreenshot { .. } | DebugEvent::GetAppState { .. }
        | DebugEvent::GetNodeDataset { .. } | DebugEvent::GetFocusState { .. }
        | DebugEvent::GetCursorState { .. } | DebugEvent::GetAccessibilityTree { .. } | DebugEvent::GetNodeAccessibility { .. }
        | DebugEvent::Mount { .. } | DebugEvent::Unmount { .. } | DebugEvent::SnapshotFrame { .. } | DebugEvent::SnapshotResources { .. }
        | DebugEvent::SnapshotManagers { .. } | DebugEvent::TickMs { .. } | DebugEvent::AddTimer { .. } | DebugEvent::RemoveTimer { .. }
        | DebugEvent::GetFrameReport { .. } | DebugEvent::CaptureDamagePng { .. } | DebugEvent::ResetFrameCounters { .. }
        | DebugEvent::RunE2eTests { .. } | DebugEvent::InsertNode { .. } | DebugEvent::DeleteNode { .. } | DebugEvent::SetNodeText { .. }
        | DebugEvent::SetNodeClasses { .. } | DebugEvent::SetNodeCssOverride { .. } | DebugEvent::SetNodeImage { .. }
        | DebugEvent::AddImageToCache { .. } | DebugEvent::RemoveImageFromCache { .. } | DebugEvent::ResolveFunctionPointers { .. }
        | DebugEvent::GetComponentRegistry { .. } | DebugEvent::GetLibraries { .. } | DebugEvent::GetLibraryComponents { .. }
        | DebugEvent::ExportCode { .. } | DebugEvent::ExportCodeZip { .. } | DebugEvent::ExportComponentLibrary { .. }
        | DebugEvent::GetComponentPreview { .. } | DebugEvent::GetComponentRenderTree { .. } | DebugEvent::GetComponentSource { .. }
        | DebugEvent::BuilderGetDocument { .. } | DebugEvent::BuilderGetStylesheet { .. } | DebugEvent::BuilderHitTest { .. }
        | DebugEvent::BuilderSaveDocument { .. } | DebugEvent::GetComponentThumbnail { .. } | DebugEvent::GetCodegenLanguages { .. }
        | DebugEvent::GetCssRules { .. } | DebugEvent::CompileCss { .. } | DebugEvent::HtmlToCode { .. }
        | DebugEvent::ExportSubtreeCode { .. } | DebugEvent::ExportComponentCode { .. } => Reach::Window,
    }
}

/// How far a check of a test (`assert_...`) reaches. `None`: nobody has said it yet, so a test of a stranger does not get it.
fn reach_of_check(name: &str) -> Option<Reach> {
    match name {
        "assert_text" | "assert_exists" | "assert_not_exists" | "assert_node_count" | "assert_layout" | "assert_css" | "assert_window_state"
        | "assert_dom" | "assert_app_state" | "assert_scroll" | "assert_above_keyboard" | "assert_caret" | "assert_tooltip"
        | "assert_screenshot" | "assert_damage" | "assert_changed" | "assert_damage_covers_changes" | "assert_damage_incremental"
        | "assert_idle_stable" | "assert_idle_frames" | "assert_work_bounded" | "assert_resource_counts" | "assert_memory_growth"
        | "assert_state_machines_idle" | "assert_manager_invariants" | "assert_only_managers_changed" | "assert_composition"
        | "assert_damage_sound" | "assert_stderr" | "assert_saved_file" | "assert_no_unmocked_requests" | "assert_unmocked_request"
        | "assert_notification" | "assert_shared" | "assert_sound" | "assert_no_sound" | "assert_global_hotkeys" | "assert_response" => {
            Some(Reach::Window)
        }
        // It reads the data folder of the app.
        "assert_file" => Some(Reach::Computer),
        _ => None,
    }
}

/// What one request may touch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct May {
    asked_by: AskedBy,
    scenarios: Scenarios,
    files: Files,
}

impl May {
    /// `project`: the canonical folder of the project that is open in the window.
    pub(super) fn of(asked_by: AskedBy, scenarios: Scenarios, project: Option<&Path>) -> Self {
        Self { asked_by, scenarios, files: Files::of(scenarios, project) }
    }

    /// Whether the request may do `event` at all.
    ///
    /// # Errors
    /// The sentence for the answer.
    pub(super) fn run(&self, event: &DebugEvent) -> Result<(), String> {
        self.reach(Some(reach_of(event)))
    }

    /// Whether the test may make the check `name` (`assert_text`).
    ///
    /// # Errors
    /// The sentence for the answer.
    pub(super) fn check(&self, name: &str) -> Result<(), String> {
        self.reach(reach_of_check(name)).map_err(|why| format!("{name}: {why}"))
    }

    fn reach(&self, reach: Option<Reach>) -> Result<(), String> {
        let refused = match (self.scenarios, self.asked_by, reach) {
            (Scenarios::Own, _, _) | (Scenarios::OfOthers, AskedBy::Person, _) | (Scenarios::OfOthers, AskedBy::Test, Some(Reach::Window)) => {
                return Ok(());
            }
            (Scenarios::OfOthers, AskedBy::Test, Some(Reach::Project)) => "a test does not change the project it stands in, only the editor does",
            (Scenarios::OfOthers, AskedBy::Test, Some(Reach::Computer)) => "a test in the editor drives only the window",
            (Scenarios::OfOthers, AskedBy::Test, None) => "a test in the editor makes only the checks of the window",
        };
        Err(format!("{refused}. Run it as your own scenario: AZ_E2E=<file>"))
    }

    /// The place of the file that `op` calls `path`: every op that names a file asks here.
    ///
    /// # Errors
    /// The sentence for the answer: no project is open, or the path leaves its folder.
    pub(super) fn place(&self, op: &str, path: &str) -> Result<PathBuf, String> {
        self.files.place(op, path)
    }

    /// Whether `open_file` may open `file` in its program. `named` are the source files that `resolve_function_pointers` has named in this
    /// window: a project brings texts of its own, and `open` starts a program when the file is one.
    ///
    /// # Errors
    /// The sentence for the answer.
    pub(super) fn open_source(&self, file: &str, named: &BTreeSet<String>) -> Result<(), String> {
        match self.scenarios {
            Scenarios::OfOthers if !named.contains(file) => Err(format!("open_file: {file:?} is refused: it is no source file of this program")),
            Scenarios::OfOthers | Scenarios::Own => Ok(()),
        }
    }
}

#[cfg(all(test, feature = "std"))]
#[path = "reach_tests.rs"]
mod tests;
