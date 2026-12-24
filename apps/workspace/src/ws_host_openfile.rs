//! The window as the host of "Open website file" (`ws_openfile`, `ws_openfile_ui`): the file dialog, a file dropped on the
//! window, and the work.

use azul::prelude::*;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_nav::View,
    ws_openfile::{self, Answer, FileAct, Out},
    ws_openfile_ui, Manager,
};

fn carry_pressed(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::File(Box::new(job)), out),
        other => carry_answered(ws, other, out),
    }
}

/// The same when an answer came back: the work that follows is counted by the one that handles the answer.
fn carry_answered(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { job, .. } | Out::Quiet(job) => out.push(Effect::Job(Box::new(WsJob::File(Box::new(job))))),
        Out::Pick => out.push(Effect::PickSdt),
        Out::Look => {
            if let Some(job) = crate::ws_deploy::look_job(&ws.workspace, &ws.services.backends) {
                out.push(Effect::Job(Box::new(WsJob::Pages(Box::new(job)))));
            }
        }
    }
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: FileAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Pages);
        ws_openfile::update(&mut ws.file_ui, &ws.workspace, &f, act)
    };
    carry(ws, cmds, Sheet::File, carry_pressed, out);
}

/// Puts an answer into the window. A file that was read is shown over the pages.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let pre = Pre::of(ws);
    if matches!(answer, Answer::Read(Ok(_))) && ws.view() != View::Pages {
        ws.open_section(crate::ws_nav::Section::Pages);
    }
    let cmds = {
        let f = facts!(ws, pre, ws.view() == View::Pages);
        ws_openfile::apply(&mut ws.file_ui, &mut ws.workspace, &f, answer)
    };
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::File, carry_answered, &mut out);
    next_of(out)
}

/// The look at the disk that the timer makes.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<FileAct> {
    let mut pre = Pre::of(ws);
    pre.now = now;
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws.services.is_real().then(|| ws_openfile::due(&ws.file_ui, &ws.workspace, &f)).flatten()
}

/// The title (a key) and the content of the sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_openfile_ui::sheet(&ws.file_ui, &ws.workspace, &ws.fleet_ui, &f, app)
}

/// The answer of the file dialog.
pub(crate) extern "C" fn on_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let picked = azul::dialog::FileOpenResult::downcast(result).into_option().and_then(|picked| picked.path.into_option());
    match picked {
        Some(path) => crate::ws_actions::run(&mut data, &mut info, Act::File(FileAct::Open(path.inner.as_str().to_string()))),
        None => Update::DoNothing,
    }
}

/// The first `.sdt` file among dropped ones.
pub(crate) fn dropped_page<'a>(files: impl IntoIterator<Item = &'a str>) -> Option<String> {
    files.into_iter().find(|file| file.to_ascii_lowercase().ends_with(".sdt")).map(str::to_string)
}

/// Files dropped on the window: a `.sdt` file is opened, whatever page is on show, and else a repository or a workflow file. Nothing happens while
/// nobody is signed in.
pub(crate) extern "C" fn on_dropped(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let dropped = info.get_dropped_files();
    let files = || dropped.as_ref().iter().map(|file| file.as_str());
    let ready = data.downcast_ref::<Manager>().is_some_and(|m| !m.ws.login.shown() && m.ws.flows.shown().is_none());
    // a sheet may show a password once: a repository does not close it
    let is_free = data.downcast_ref::<Manager>().is_some_and(|m| !crate::ws_sheet::is_open(&m.ws));
    let act = dropped_page(files()).map(|path| Act::File(FileAct::Open(path))).or_else(|| crate::ws_ci::dropped(files()).filter(|_| is_free).map(Act::Ci));
    match act {
        Some(act) if ready => crate::ws_actions::run(&mut data, &mut info, act),
        _ => Update::DoNothing,
    }
}

#[cfg(test)]
#[path = "ws_host_openfile_test.rs"]
mod ws_host_openfile_test;
