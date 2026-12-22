//! The marks of an earlier version in the window: a bar asks whether they were made in this folder, and one line says that they are here. What is
//! looked for, whose it can be and how it is taken over is `earlier.rs`; the disk is read and written on Threads.

use azul::{
    callbacks::WriteBackCallbackType,
    dom::{AccessibilityInfo, AccessibilityRole},
    prelude::*,
    str::String as AzString,
};
use azul_appkit::l10n::{label, t_args, Arg};

use crate::{
    earlier::{self, Offer, Taken},
    session_io, AppState,
};

/// What the window knows of it.
#[derive(Debug, Default)]
pub struct State {
    /// What this folder is asked about.
    offer: Option<Offer>,
    /// It is being taken over.
    working: bool,
    /// The files whose marks lie beside their archives now and are not in the window yet: it is the open file, whose archive was being read.
    beside: Vec<String>,
    /// What came of it, until it is read.
    said: Option<String>,
    /// How many marks were taken over in this run.
    taken: usize,
}

impl State {
    /// What the state dump says.
    #[must_use]
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "asked": self.offer.as_ref().map(|o| serde_json::json!({"marks": o.marks, "files": o.files, "boards": o.boards.len(), "read": o.read, "certain": o.certain})),
            "working": self.working,
            "taken": self.taken,
            "said": self.said,
        })
    }
}

// ==== words ====

/// What there is, in words: `12 marks and 1 whiteboard`, or the pages that were read when that is all.
#[must_use]
pub fn what_words(marks: usize, boards: usize, read: usize) -> String {
    let count = |key: &str, n: usize| (n > 0).then(|| t_args(key, &[("count", Arg::from(n))]));
    match (count("azreview-earlier-marks", marks), count("azreview-earlier-boards", boards)) {
        (Some(one), Some(two)) => t_args("azreview-earlier-both", &[("one", Arg::from(one)), ("two", Arg::from(two))]),
        (one, two) => one.or(two).or_else(|| count("azreview-earlier-read", read)).unwrap_or_default(),
    }
}

/// The line that says what is here now.
fn here_words(marks: usize, boards: usize, read: usize) -> String {
    let what = [("what", Arg::from(what_words(marks, boards, read))), ("count", Arg::from(marks + boards))];
    t_args(if marks + boards > 0 { "azreview-earlier-here" } else { "azreview-earlier-here-read" }, &what)
}

fn question(offer: &Offer, folder: &str) -> String {
    let mut named: Vec<&String> = offer.files.iter().collect();
    for file in offer.boards.iter().flat_map(|b| &b.files) {
        if !named.contains(&file) {
            named.push(file);
        }
    }
    let mut files: Vec<String> = named.iter().take(earlier::NAMED).map(ToString::to_string).collect();
    if named.len() > earlier::NAMED {
        files.push("\u{2026}".to_string());
    }
    let args = [("what", Arg::from(what_words(offer.marks, offer.boards.len(), offer.read))), ("files", Arg::from(files.join(", "))), ("folder", Arg::from(folder.to_string()))];
    t_args(if files.is_empty() { "azreview-earlier-ask" } else { "azreview-earlier-ask-files" }, &args)
}

const BAR: &str = "display: flex; flex-direction: row; align-items: center; gap: 10px; flex-wrap: wrap; padding: 7px 14px; flex-shrink: 0; \
                   border-left: 4px solid system:accent; border-bottom: 1px solid system:separator; background: system:control-background; \
                   font-size: 13px;";

/// The bar over the pages: the question, or what came of it.
#[must_use]
pub fn bar(s: &AppState, app: &RefAny) -> Option<Dom> {
    let state = &s.earlier;
    let bar = |id: &str, words: &str| {
        Dom::create_div()
            .with_id(AzString::from(format!("__azreview_earlier-{id}")))
            .with_accessibility_info(AccessibilityInfo::named(AzString::from(words), AccessibilityRole::Grouping))
            .with_css(BAR)
            .with_child(Dom::create_span_with_text(words).with_css("flex-grow: 1;"))
    };
    let key = |id: &str, words: &str, primary: bool, on_click: extern "C" fn(RefAny, CallbackInfo) -> Update| crate::companion_ui::button(AzString::from(format!("__azreview_earlier-{id}")), &label(words), primary, app, on_click);
    if let Some(said) = &state.said {
        return Some(bar("here", said).with_child(key("dismiss", "azreview-dismiss", false, on_dismiss)));
    }
    let offer = state.offer.as_ref().filter(|_| !state.working)?;
    let folder = s.root.file_name().map_or_else(|| s.root.display().to_string(), |n| n.to_string_lossy().into_owned());
    Some(
        bar("ask", &question(offer, &folder))
            .with_child(key("yes", "azreview-earlier-yes", true, on_yes))
            .with_child(key("no", "azreview-earlier-no", false, on_no)),
    )
}

// ==== looking ====

struct LookInit {
    job: Option<(std::path::PathBuf, std::path::PathBuf, u64)>,
}

/// The offer for the workspace with this number.
struct Looked {
    workspace: u64,
    offer: Option<Offer>,
}

/// The whiteboard of the open folder has started: what an earlier version kept is looked for, on a Thread.
pub fn start(app: &RefAny, info: &mut CallbackInfo) {
    let mut handle = app.clone();
    let job = {
        let Some(mut s) = handle.downcast_mut::<AppState>() else {
            return;
        };
        s.earlier = State::default();
        if s.root.as_os_str().is_empty() || s.data_root.as_os_str().is_empty() {
            return;
        }
        (earlier::dir_of(&s.data_root), s.root.clone(), s.workspace)
    };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(LookInit { job: Some(job) }), app.clone(), look_worker));
}

extern "C" fn look_worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((dir, folder, workspace)) = init.downcast_mut::<LookInit>().and_then(|mut i| i.job.take()) else {
        return;
    };
    let offer = earlier::offer(&earlier::look_for(&dir, &folder), &folder);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_looked as WriteBackCallbackType, RefAny::new(Some(Looked { workspace, offer })))));
}

extern "C" fn on_looked(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(looked) = msg.downcast_mut::<Option<Looked>>().and_then(|mut m| m.take()) else {
        return Update::DoNothing;
    };
    let certain = {
        let Some(mut s) = app.downcast_mut::<AppState>().filter(|s| s.workspace == looked.workspace) else {
            return Update::DoNothing;
        };
        s.earlier.offer = looked.offer;
        let Some(offer) = &s.earlier.offer else {
            return Update::DoNothing;
        };
        println!("AZREVIEW_EARLIER marks={} files={} boards={} read={} certain={}", offer.marks, offer.files.len(), offer.boards.len(), offer.read, offer.certain);
        offer.certain
    };
    if certain {
        take_over(&app, &mut info);
    }
    Update::RefreshDom
}

// ==== the answers ====

extern "C" fn on_yes(data: RefAny, mut info: CallbackInfo) -> Update {
    take_over(&data, &mut info);
    Update::RefreshDom
}

struct NoInit {
    job: Option<(std::path::PathBuf, String, std::path::PathBuf)>,
}

/// Not of this folder: another one is asked about them, this one is not again.
extern "C" fn on_no(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let job = data.downcast_mut::<AppState>().and_then(|mut s| {
        let offer = s.earlier.offer.take()?;
        Some((earlier::dir_of(&s.data_root), offer.root, s.root.clone()))
    });
    if job.is_some() {
        info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(NoInit { job }), data.clone(), no_worker));
    }
    Update::RefreshDom
}

extern "C" fn no_worker(mut init: RefAny, _sender: ThreadSender, _receiver: ThreadReceiver) {
    if let Some((dir, root, folder)) = init.downcast_mut::<NoInit>().and_then(|mut i| i.job.take()) {
        if let Err(why) = earlier::turn_down(&dir, &root, &folder) {
            eprintln!("[AzReview] an answer could not be kept: {why}");
        }
    }
}

extern "C" fn on_dismiss(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut s) = data.downcast_mut::<AppState>() {
        s.earlier.said = None;
    }
    Update::RefreshDom
}

// ==== taking over ====

struct TakeInit {
    job: Option<Job>,
}

struct Job {
    workspace: u64,
    dir: std::path::PathBuf,
    folder: std::path::PathBuf,
    offer: Offer,
    /// Which board goes to which file, and the id it has in the list.
    boards: Vec<(String, String, String)>,
}

struct Done {
    workspace: u64,
    dir: std::path::PathBuf,
    folder: std::path::PathBuf,
    root: String,
    taken: Taken,
    boards: Vec<(String, String, String)>,
}

/// The marks that are offered are taken over, on a Thread. The boards have their places in the list before.
fn take_over(app: &RefAny, info: &mut CallbackInfo) {
    let mut handle = app.clone();
    let job = {
        let Some(mut s) = handle.downcast_mut::<AppState>() else {
            return;
        };
        if s.earlier.working {
            return;
        }
        let Some(offer) = s.earlier.offer.clone() else {
            return;
        };
        s.earlier.working = true;
        let wb = &mut s.wb.get_mut().panel.wb;
        let mut boards = Vec::new();
        for b in &offer.boards {
            let fresh = crate::whiteboard_boards_ui::default_name(wb.boards().next_number());
            if let Some((id, file)) = wb.bring_in(&b.name, &fresh, b.created_ms, b.modified_ms) {
                boards.push((b.file.clone(), file, id));
            }
        }
        Job { workspace: s.workspace, dir: earlier::dir_of(&s.data_root), folder: s.root.clone(), offer, boards }
    };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(TakeInit { job: Some(job) }), app.clone(), take_worker));
}

extern "C" fn take_worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init.downcast_mut::<TakeInit>().and_then(|mut i| i.job.take()) else {
        return;
    };
    let pairs: Vec<(String, String)> = job.boards.iter().map(|(from, to, _)| (from.clone(), to.clone())).collect();
    let taken = earlier::take(&job.dir, &job.offer, &job.folder, &pairs);
    let done = Done { workspace: job.workspace, dir: job.dir, folder: job.folder, root: job.offer.root, taken, boards: job.boards };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_taken as WriteBackCallbackType, RefAny::new(Some(done)))));
}

extern "C" fn on_taken(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(done) = msg.downcast_mut::<Option<Done>>().and_then(|mut m| m.take()) else {
        return Update::DoNothing;
    };
    for why in &done.taken.failed {
        println!("AZREVIEW_EARLIER_ERROR {why}");
    }
    let plan = {
        let Some(mut s) = app.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        if s.workspace != done.workspace {
            // another folder is open by now. The marks are in their places and are read when that one opens again; the list its boards were to
            // come into is gone with its window: they are offered again
            let boards: Vec<(String, String)> = done.boards.into_iter().map(|(from, to, _)| (from, to)).filter(|(_, to)| done.taken.boards.contains(to)).collect();
            earlier::give_back(&done.dir, &done.root, &done.folder, &boards);
            return Update::DoNothing;
        }
        settle(&mut s, &done.taken);
        let missing: Vec<String> = done.boards.iter().filter(|(_, to, _)| !done.taken.boards.contains(to)).map(|(_, _, id)| id.clone()).collect();
        // (none came: the list is as it was, and is not written, for another window may have written it with them)
        (!done.boards.is_empty()).then(|| s.wb.get_mut().panel.wb.brought_in(&missing)).filter(|_| !done.taken.boards.is_empty())
    };
    if let Some(plan) = plan {
        crate::whiteboard_plug::on_plan(&mut app, plan, &mut info);
    }
    crate::progress_store::save(&app, &mut info);
    marks_came(&app, &mut info);
    info.trigger_all_virtual_view_rerender();
    Update::RefreshDom
}

/// The marks beside the archive of the open file come into the window. While that archive is being read they wait: `session_io` calls this again
/// when it was. (Every other file has them when it opens.)
pub(crate) fn marks_came(app: &RefAny, info: &mut CallbackInfo) {
    let mut handle = app.clone();
    let come = {
        let Some(mut s) = handle.downcast_mut::<AppState>().filter(|s| !s.earlier.beside.is_empty()) else {
            return;
        };
        let open = s.file().map(|f| f.display.clone());
        if !open.is_some_and(|open| s.earlier.beside.contains(&open)) {
            s.earlier.beside.clear();
            false
        } else if s.shelf.unread() {
            // (it is told again when the archive was read)
            false
        } else {
            s.earlier.beside.clear();
            s.take_in_earlier_now()
        }
    };
    if come {
        session_io::save_session(app, info);
        info.trigger_all_virtual_view_rerender();
    }
}

/// What the window knows after the files are in their places: the pages that were read, and the line that says what is here.
fn settle(s: &mut AppState, taken: &Taken) {
    let read = taken.read.as_ref().map(|bytes| earlier::read_here(bytes, &s.root)).unwrap_or_default();
    let files = read.len();
    if files > 0 {
        s.progress.merge(read);
        s.progress.set_dirty();
    }
    s.earlier.offer = None;
    s.earlier.working = false;
    s.earlier.taken += taken.marks;
    s.earlier.beside.clone_from(&taken.files);
    let mut said = if taken.marks + taken.boards.len() + files == 0 { String::new() } else { here_words(taken.marks, taken.boards.len(), files) };
    if !taken.failed.is_empty() {
        if !said.is_empty() {
            said.push(' ');
        }
        said.push_str(&t_args("azreview-earlier-failed", &[("count", Arg::from(taken.failed.len()))]));
    }
    s.earlier.said = Some(said).filter(|said| !said.is_empty());
}

#[cfg(test)]
#[path = "earlier_ui_test.rs"]
mod earlier_ui_test;
