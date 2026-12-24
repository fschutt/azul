//! The window as the host of the screen of the calls to the machines that serve a page (`ws_deploy`, `ws_deploy_ui`): what it
//! hands the screen, and what it does with what the screen asks. A call goes to a worker; its answer comes back through
//! [`apply`].

use std::path::Path;

use azul::prelude::*;
use azul_appkit::websites;
use azworkspace_core::networks::MemberChange;

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, work_quietly, Effect},
    ws_deploy::{self, Answer, DeployAct, DeploySheet, Out, TakesFolder, FIRST_SHARE},
    ws_deploy_ui,
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_lines::Line,
    ws_nav::{Section, View},
    ws_newsite::{FromFolder, NewAct},
    ws_pages::{PageSheet, PagesAct},
};

/// A sheet of the calls was closed, by whatever way: the links that were made are gone.
pub(crate) fn closed(ws: &mut Ws) {
    ws.deploy_ui.forget_links();
    ws.deploy_ui.new_page = None;
}

/// What the window does with what the screen asks only for itself: a call goes to a worker, a page is shown.
fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { busy, job } => work(ws, busy, WsJob::Pages(Box::new(job)), out),
        Out::Quietly(job) => work_quietly(ws, WsJob::Pages(Box::new(job)), out),
        Out::Page(id) => ws.sheet = Sheet::Pages(PageSheet::Page { id }),
        // the look at the folder took a moment, and a password may stand on the screen now
        Out::NewPage { folder, .. } | Out::NewSite { folder, .. } if !crate::ws_waiting::makes_room(ws, &folder) => {}
        Out::NewPage { folder, address } => crate::ws_host_pages::reduce(ws, PagesAct::Sheet(PageSheet::AddFor { folder, address }), out),
        Out::NewSite { folder, address, setup } => crate::ws_host_newsite::reduce(ws, NewAct::OpenFor(Box::new(FromFolder { folder, address, setup })), out),
        Out::From { page, folder } => made_from(ws, page, folder),
        Out::Gone { host } if ws.services.is_real() => said(websites::forget(&ws.home, &host)),
        Out::Gone { .. } => {}
        Out::RollOut { page } => {
            let has_room = match &ws.sheet {
                Sheet::None => true,
                // a phone went back to the page
                Sheet::Pages(PageSheet::Page { id }) => *id == page,
                // the version waits, and "Roll out" stands on its page
                _ => false,
            };
            if has_room {
                reduce(ws, DeployAct::Sheet(DeploySheet::Rollout { page }), out);
                reduce(ws, DeployAct::Percent(FIRST_SHARE), out);
            }
        }
    }
}

/// `page` was made from `folder`: its form starts with it, and AzDrive knows the folder as one that is live.
pub(crate) fn made_from(ws: &mut Ws, page: String, folder: String) {
    let host = ws.workspace.page(&page).map(|page| page.address.clone()).filter(|host| !host.is_empty());
    // a sample run writes nothing down
    if let (true, Some(host)) = (ws.services.is_real(), host) {
        said(websites::remember(&ws.home, Path::new(&folder), &host));
    }
    ws.deploy_ui.paths.insert(page, folder);
}

/// The list only saves the person a question: a disk that does not take it stops nothing.
fn said(written: std::io::Result<()>) {
    if let Err(error) = written {
        eprintln!("[azworkspace] {}: {error}", websites::FILE);
    }
}

/// The folders that the pages were made from last, as the runs before this one wrote them down.
pub(crate) fn read_folders(ws: &mut Ws) {
    for website in websites::read(&ws.home) {
        let page = ws.workspace.pages.list.iter().find(|page| page.address == website.host).map(|page| page.id.clone());
        if let (Some(page), Ok(folder)) = (page, website.folder.into_os_string().into_string()) {
            ws.deploy_ui.paths.entry(page).or_insert(folder);
        }
    }
}

/// The job that carries a change of a Pages network to its machines, then looks at them.
pub(crate) fn sync_job(ws: &Ws, network: &str, change: MemberChange) -> Option<WsJob> {
    ws_deploy::sync_job(&ws.workspace, &ws.services.backends, network, change).map(|job| WsJob::Pages(Box::new(job)))
}

/// The looks that run by themselves: at the folder in the form as soon as it stands there, at the machines once a minute.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<DeployAct> {
    let sheet = match &ws.sheet {
        Sheet::Deploy(sheet) => Some(sheet),
        _ => None,
    };
    if let Some(look) = ws_deploy::folder_due(&ws.deploy_ui, sheet) {
        return Some(look);
    }
    let mut pre = Pre::of(ws);
    pre.now = now;
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_deploy::due(&ws.deploy_ui, &ws.workspace, &f)
}

/// The lines of the machines that do not answer.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    ws_deploy::lines(&ws.deploy_ui, &ws.workspace)
}

/// What a button of a page cannot do now, as the key of the words that say why. None: it can.
#[cfg(test)]
pub(crate) fn why_not(ws: &Ws, page: &str) -> Option<&'static str> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, false);
    ws_deploy::why_not(&ws.workspace, &f, page)
}

/// Whether the visitors can go back now, and the reason when not.
#[cfg(test)]
pub(crate) fn why_not_roll_back(ws: &Ws, page: &str) -> Option<&'static str> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, false);
    ws_deploy::why_not_roll_back(&ws.workspace, &f, page)
}

/// The commands a terminal types for what the open sheet is about.
#[cfg(test)]
pub(crate) fn commands(ws: &Ws, sheet: &DeploySheet) -> Vec<String> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, false);
    ws_deploy::commands(&ws.deploy_ui, &ws.workspace, &f, sheet)
}

/// Whether a folder of another program can get its page now.
pub(crate) fn takes_folder(ws: &Ws) -> TakesFolder {
    let pre = Pre::of(ws);
    ws_deploy::takes_folder(&ws.workspace, &facts!(ws, pre, false))
}

/// What the buttons of the calls to the machines do.
pub(crate) fn reduce(ws: &mut Ws, act: DeployAct, out: &mut Vec<Effect>) {
    let pre = Pre::of(ws);
    // a folder that has no page to go to is said where the person is
    let goes = matches!(act, DeployAct::Folder(_) | DeployAct::RollOutFolder(_)) && takes_folder(ws) == TakesFolder::Yes;
    if goes {
        ws.open_section(Section::Pages);
    }
    let shown = ws.view() == View::Pages;
    let cmds = {
        let f = facts!(ws, pre, shown);
        let sheet = match &ws.sheet {
            Sheet::Deploy(sheet) => Some(sheet),
            _ => None,
        };
        ws_deploy::update(&mut ws.deploy_ui, &mut ws.workspace, &f, sheet, act)
    };
    carry(ws, cmds, Sheet::Deploy, carry_out, out);
}

/// Puts an answer into the window: the words for the person, what the model notes, what the machines hold.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    ws.look_keys();
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, false);
        ws_deploy::apply(&mut ws.deploy_ui, &mut ws.workspace, &f, answer)
    };
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::Deploy, carry_out, &mut out);
    next_of(out)
}

/// The buttons of the page, the line that says whether the servers agree, and what each server reported.
#[cfg(test)]
pub(crate) fn part(ws: &Ws, app: &RefAny, page: &azworkspace_core::pages::Page, row: &azworkspace_core::pages::PageRow) -> Vec<Dom> {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_deploy_ui::part(&ws.deploy_ui, &ws.workspace, &f, app, page, row)
}

/// The title (a key) and the content of a sheet of the calls to the machines.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &DeploySheet) -> (&'static str, Dom) {
    let pre = Pre::of(ws);
    let f = facts!(ws, pre, ws.view() == View::Pages);
    ws_deploy_ui::sheet(&ws.deploy_ui, &ws.workspace, &f, app, sheet)
}

/// Which machines did not answer, from what a look found (the same as an answer does).
#[cfg(test)]
fn update_silence(ws: &mut Ws, reads: &[azworkspace_core::pages_backend::NetworkRead], at: u64) {
    let mut cmds = Vec::new();
    ws_deploy::update_silence(&mut ws.deploy_ui, &ws.workspace, reads, at, &mut cmds);
    let mut out = Vec::new();
    carry(ws, cmds, Sheet::Deploy, carry_out, &mut out);
}

#[cfg(test)]
#[path = "ws_host_deploy_test.rs"]
mod ws_host_deploy_test;

#[cfg(test)]
#[path = "ws_host_deploy_ui_test.rs"]
mod ws_host_deploy_ui_test;
