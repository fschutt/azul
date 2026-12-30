//! The question before the window of a design closes.
//!
//! A window that shows a design (the `builder_*` ops) shows the design and nothing of the app: the app has no frame around it that could
//! ask whether to save. So the engine asks, with the [`CloseGuard`] that the other apps have around their windows. It stands beside the
//! design in the document that is on screen, out of the flow and without a size, and it is in no file of the project (a node of a class
//! `__azul-*` is not taken into a design).
//!
//! "Save" writes the project as the editor's own Save does. Without a project the person chooses a folder first. A file that somebody
//! else has changed is not written over: the window stays open, and the editor shows what is different.

use std::sync::{Arc, Mutex, PoisonError};

use azul_core::{
    callbacks::Update,
    dom::{Dom, DomId},
    refany::RefAny,
    styled_dom::StyledDom,
    xml::ComponentMap,
};
use azul_css::AzString;

use super::{
    full::{remount_document, scratch, E2eScratch},
    project::{handle, ProjectOp, ProjectSession},
    replace::{Outcome, Replace},
};
use crate::{
    callbacks::CallbackInfo,
    engine_words::{say, word, word_with, WordArg},
    settings::PlatformEnv,
    widgets::close_guard::{
        CloseGuard, CloseGuardDirtyCheckCallbackType, CloseGuardDocumentState, CloseGuardEvent, CloseGuardEventKind,
        CloseGuardOnEventCallbackType,
    },
    window::LayoutWindow,
};

/// Where the guard stands: it takes no room in the design.
const OUT_OF_THE_DESIGN: &str = "position: absolute; left: 0px; top: 0px; width: 0px; height: 0px; flex-grow: 0;";

/// The guard is a document of its own: what it holds is not mistaken for a control of the design at the same place in the tree.
const SCOPE: u64 = 0x00c1_05e0;

/// The most names the question lists.
const MOST_NAMES: usize = 6;

/// What a window knows about being closed.
#[derive(Debug, Default)]
pub(super) struct Closing {
    /// The components of the window: its ops change them, and saving writes them.
    pub(super) components: Option<Arc<Mutex<ComponentMap>>>,
    question: Question,
}

impl Closing {
    /// An op of this window works on `components`.
    pub(super) fn works_on(&mut self, components: &Arc<Mutex<ComponentMap>>) {
        if self.components.is_none() {
            self.components = Some(Arc::clone(components));
        }
    }
}

/// How far the question is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Question {
    /// Nobody wants to close the window, or the person said that it stays.
    #[default]
    NotAsked,
    /// The person is asked. These parts of the design are in no file.
    Asked(Vec<String>),
    /// "Save" did not save everything, so the person is asked again.
    NotSaved(NotSaved),
    /// "Don't Save": the window closes without a further question.
    LetGo,
}

/// Why the design is not in the files of its project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NotSaved {
    /// No project is open.
    NoFolder,
    /// These files hold something that this window did not load or save.
    Different(Vec<String>),
    /// The reason, in the words of the disk or of the project.
    Failed(String),
}

/// Puts the guard beside the design that a host has just read from the mounted document.
pub(super) fn put_beside(layout_window: &LayoutWindow, styled_dom: &mut StyledDom) {
    let guard = {
        let s = layout_window.e2e_scratch.lock().unwrap_or_else(PoisonError::into_inner);
        if !s.builder.is_active() {
            return;
        }
        guard(&s.closing.question, &s.project)
    };
    let state = &layout_window.current_window_state;
    let guard = {
        let _theme = azul_core::app_theme::ThemeScope::enter(layout_window.app_theme.clone());
        guard.with_title(state.title.clone()).dom().with_css(OUT_OF_THE_DESIGN)
    };
    styled_dom.append_child(layout_window.style_user_dom_in_scope(guard, state, SCOPE));
}

/// The guard of a window whose question is `question`.
fn guard(question: &Question, project: &ProjectSession) -> CloseGuard {
    let check: CloseGuardDirtyCheckCallbackType = has_unsaved_work;
    let answer: CloseGuardOnEventCallbackType = on_answer;
    let guard = CloseGuard::create(Dom::create_div(), AzString::from_const_str(""))
        .with_dirty_check(RefAny::new(()), check)
        .with_on_event(RefAny::new(()), answer);
    let under = match question {
        Question::NotAsked | Question::LetGo => return guard,
        Question::Asked(names) => word_with("azul-design-close-names", &[("names", WordArg::Text(&listed(names)))]),
        Question::NotSaved(NotSaved::NoFolder) => word("azul-design-close-no-folder"),
        Question::NotSaved(NotSaved::Different(names)) => {
            word_with("azul-design-close-different", &[("names", WordArg::Text(&listed(names)))])
        }
        Question::NotSaved(NotSaved::Failed(why)) => word_with("azul-design-close-failed", &[("why", WordArg::Text(why))]),
    };
    let head = if project.folder().is_some() {
        word_with("azul-close-guard-question", &[("document", WordArg::Text(&project.name()))])
    } else {
        word("azul-design-close-question")
    };
    guard.with_question(say(&head), say(&under)).with_asking(true)
}

/// `names` as one line; a long list ends with "...".
fn listed(names: &[String]) -> String {
    let mut line = names.iter().take(MOST_NAMES).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > MOST_NAMES {
        line.push_str(", ...");
    }
    line
}

/// Runs `f` on the design of this window. `None`: no op has reached this window yet, so there is no design.
/// Locks the components, then the scratch (the order of the builder ops).
fn with_design<R>(
    info: &CallbackInfo,
    f: impl FnOnce(&mut E2eScratch, &mut ComponentMap, Option<&StyledDom>, &PlatformEnv) -> R,
) -> Option<R> {
    let components = scratch(info).closing.components.clone()?;
    let window = info.get_layout_window();
    let live = window.layout_results.get(&DomId::ROOT_ID).map(|result| &result.styled_dom);
    let mut components = components.lock().unwrap_or_else(PoisonError::into_inner);
    let mut design = scratch(info);
    Some(f(&mut design, &mut components, live, &window.settings.services.platform))
}

/// The window is asked to close: is a part of the design in no file, as it is now?
extern "C" fn has_unsaved_work(_: RefAny, info: CallbackInfo) -> CloseGuardDocumentState {
    with_design(&info, |s, components, _, _| match s.closing.question {
        Question::LetGo => CloseGuardDocumentState::Saved,
        Question::NotAsked | Question::Asked(_) | Question::NotSaved(_) => {
            if s.project.not_saved(&s.builder, components).is_empty() {
                CloseGuardDocumentState::Saved
            } else {
                CloseGuardDocumentState::Unsaved
            }
        }
    })
    .unwrap_or(CloseGuardDocumentState::Saved)
}

/// What the person answered.
extern "C" fn on_answer(_: RefAny, mut info: CallbackInfo, event: CloseGuardEvent) -> Update {
    match event.kind {
        CloseGuardEventKind::Ask => {
            let names = with_design(&info, |s, components, _, _| s.project.not_saved(&s.builder, components));
            show(&mut info, Question::Asked(names.unwrap_or_default()))
        }
        CloseGuardEventKind::Save => save_and_close(&mut info),
        // (the guard closes the window)
        CloseGuardEventKind::Discard => show(&mut info, Question::LetGo),
        CloseGuardEventKind::Cancel => show(&mut info, Question::NotAsked),
    }
}

/// Keeps `question` with the window and builds the document on screen again, with the guard as it is now.
fn show(info: &mut CallbackInfo, question: Question) -> Update {
    let document = with_design(info, |s, components, _, _| {
        s.closing.question = question;
        s.builder.remount_xml(components)
    });
    match document.flatten() {
        Some(document) => {
            remount_document(info, Some(document), Vec::new(), Vec::new());
            Update::RefreshDom
        }
        None => Update::DoNothing,
    }
}

/// "Save": the window closes when everything is in its file, and says what is not.
fn save_and_close(info: &mut CallbackInfo) -> Update {
    match with_design(info, save) {
        Some(Ok(())) | None => {
            let update = show(info, Question::NotAsked);
            info.close_window();
            update
        }
        Some(Err(NotSaved::NoFolder)) => save_without_a_folder(info),
        Some(Err(why)) => show(info, Question::NotSaved(why)),
    }
}

/// Writes the design into the files of its project, as the editor's Save does.
pub(super) fn save(
    s: &mut E2eScratch,
    components: &mut ComponentMap,
    live: Option<&StyledDom>,
    platform: &PlatformEnv,
) -> Result<(), NotSaved> {
    if s.project.folder().is_none() {
        return Err(NotSaved::NoFolder);
    }
    let op = ProjectOp::Save { files: &[], only_files: false, replace: Replace::AskFirst };
    let said = match handle(op, &mut s.project, &mut s.builder, components, live, platform) {
        Ok(Outcome::Done(reply)) => reply.json,
        Ok(Outcome::WouldReplace(question)) => return Err(NotSaved::Different(question.names)),
        Err(why) => return Err(NotSaved::Failed(why)),
    };
    let left = s.project.not_saved(&s.builder, components);
    if left.is_empty() {
        return Ok(());
    }
    let errors: Vec<&str> = said["errors"].as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).collect();
    Err(NotSaved::Failed(if errors.is_empty() { listed(&left) } else { errors.join("; ") }))
}

/// No project is open: the person chooses the folder that the design goes into. The question goes away meanwhile, and the window stays.
#[cfg(feature = "extra")]
fn save_without_a_folder(info: &mut CallbackInfo) -> Update {
    use azul_core::dom::FluentArgKVVec;

    let title = info.translate(AzString::from_const_str("azul-design-close-folder"), FluentArgKVVec::from_vec(Vec::new()));
    let _request = crate::desktop::dialogs::FileDialog::open_folder(
        title,
        None.into(),
        RefAny::new(()),
        crate::callbacks::ResumeCallback::create(on_folder),
    );
    show(info, Question::NotAsked)
}

/// A build without the system's dialogs says where a folder is opened.
#[cfg(not(feature = "extra"))]
fn save_without_a_folder(info: &mut CallbackInfo) -> Update {
    show(info, Question::NotSaved(NotSaved::NoFolder))
}

/// The person chose a folder, or none (then the window stays as it is).
#[cfg(feature = "extra")]
extern "C" fn on_folder(_: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = crate::desktop::dialogs::FolderPickResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let folder = match (picked.locator.into_option(), picked.error.into_option()) {
        (Some(folder), _) => folder,
        (None, Some(why)) => return show(&mut info, Question::NotSaved(NotSaved::Failed(why.as_str().to_string()))),
        (None, None) => return Update::DoNothing,
    };
    let opened = with_design(&info, |s, components, live, platform| {
        let op = ProjectOp::Open { path: folder.as_str(), create: true };
        handle(op, &mut s.project, &mut s.builder, components, live, platform).map(|_| ())
    });
    match opened {
        Some(Err(why)) => show(&mut info, Question::NotSaved(NotSaved::Failed(why))),
        Some(Ok(())) | None => save_and_close(&mut info),
    }
}
