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
    whiteboard_git, AppState,
};

/// What the window knows of it.
#[derive(Debug, Default)]
pub struct State {
    /// What this folder is asked about.
    offer: Option<Offer>,
    /// It is being taken over.
    working: bool,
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

/// What there is, in words: `12 marks, 1 whiteboard`, or the pages that were read when that is all.
#[must_use]
pub fn what_words(marks: usize, boards: usize, read: usize) -> String {
    let count = |key: &str, n: usize| (n > 0).then(|| t_args(key, &[("count", Arg::from(n))]));
    let mut words: Vec<String> = [count("azreview-earlier-marks", marks), count("azreview-earlier-boards", boards)].into_iter().flatten().collect();
    if words.is_empty() {
        words.extend(count("azreview-earlier-read", read));
    }
    words.join(", ")
}

fn question(offer: &Offer, folder: &str) -> String {
    let mut files: Vec<String> = offer.files.iter().take(earlier::NAMED).cloned().collect();
    if offer.files.len() > earlier::NAMED {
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
        s.earlier = State { taken: s.earlier.taken, ..State::default() };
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
    let offer = earlier::offer(&earlier::look(&dir), &folder, &|rev| whiteboard_git::has_been_at(&folder, rev));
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
    open: Option<String>,
    /// Which board goes to which file, and the id it has in the list.
    boards: Vec<(String, String, String)>,
}

struct Done {
    workspace: u64,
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
        let boards = offer.boards.iter().filter_map(|b| wb.bring_in(&b.name, b.created_ms, b.modified_ms).map(|(id, file)| (b.file.clone(), file, id))).collect();
        Job { workspace: s.workspace, dir: earlier::dir_of(&s.data_root), folder: s.root.clone(), open: s.file().map(|f| f.display.clone()), offer, boards }
    };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(TakeInit { job: Some(job) }), app.clone(), take_worker));
}

extern "C" fn take_worker(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some(job) = init.downcast_mut::<TakeInit>().and_then(|mut i| i.job.take()) else {
        return;
    };
    let pairs: Vec<(String, String)> = job.boards.iter().map(|(from, to, _)| (from.clone(), to.clone())).collect();
    let taken = earlier::take(&job.dir, &job.offer, &job.folder, job.open.as_deref(), &pairs);
    let done = Done { workspace: job.workspace, root: job.offer.root, taken, boards: job.boards };
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(on_taken as WriteBackCallbackType, RefAny::new(Some(done)))));
}

extern "C" fn on_taken(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(done) = msg.downcast_mut::<Option<Done>>().and_then(|mut m| m.take()) else {
        return Update::DoNothing;
    };
    for why in &done.taken.failed {
        println!("AZREVIEW_EARLIER_ERROR {why}");
    }
    let (plan, open) = {
        let Some(mut s) = app.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        if s.workspace != done.workspace {
            // another folder is open by now. The marks are in their places and are read when that one opens again; the list its boards were to
            // come into is gone with its window: they are offered again
            earlier::give_back(&earlier::dir_of(&s.data_root), &done.root, &done.taken.boards);
            return Update::DoNothing;
        }
        settle(&mut s, &done.taken);
        let missing: Vec<String> = done.boards.iter().filter(|(_, to, _)| !done.taken.boards.contains(to)).map(|(_, _, id)| id.clone()).collect();
        let plan = (!done.boards.is_empty()).then(|| s.wb.get_mut().panel.wb.brought_in(&missing));
        (plan, s.file().map(|f| f.display.clone()))
    };
    if let Some(plan) = plan {
        crate::whiteboard_plug::on_plan(&mut app, plan, &mut info);
    }
    crate::progress_store::save(&app, &mut info);
    // the open file is left as it is and comes back with what it had before
    if let Some(open) = open {
        let _opened = crate::session_io::go_to_file(&app, &mut info, &open);
    }
    info.trigger_all_virtual_view_rerender();
    Update::RefreshDom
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
    let what = what_words(taken.marks, taken.boards.len(), files);
    let mut said = if what.is_empty() { String::new() } else { t_args("azreview-earlier-here", &[("what", Arg::from(what))]) };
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
