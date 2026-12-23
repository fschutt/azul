//! What other programs want of this window: AzDrive hands over a folder, an app wants its update, AzWorkspace is started again for one of its
//! pages. An order never closes what the person has open: a password that is shown once would be gone, and so would a form that is half
//! typed. It waits until the sheet, the first setup or the install is closed, and until somebody is signed in.

use azul::prelude::*;
use azul_appkit::l10n::{t, t_args, Arg};

use crate::{
    wish::Wish,
    ws::{Sheet, Ws},
    ws_actions::{self, Act},
    ws_deploy::DeployAct,
    ws_look,
    ws_nav::Section,
    Manager,
};

/// The most orders that wait: a program that asks again and again fills no memory.
const MOST: usize = 16;

/// Puts `wish` at the end of what waits. One that waits already is there once.
pub(crate) fn add(ws: &mut Ws, wish: Wish) {
    let is_new = match &wish {
        Wish::Window => false,
        Wish::Screen(_) | Wish::Update(_) | Wish::Deploy(_) => !ws.waiting.contains(&wish),
    };
    if is_new && ws.waiting.len() < MOST {
        ws.waiting.push(wish);
    }
}

/// When the window looks at what waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum When {
    /// Somebody asked this moment.
    Asked,
    /// Something was closed or ended, or the timer looks. Work that still runs goes first: its answer may open a sheet of its own.
    Later,
}

/// What the window does now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Due {
    Nothing,
    /// The window stands where the order wanted it.
    Shown,
    Act(Act),
}

/// Whether nothing is open that an order would close, and somebody is there.
fn is_free(m: &Manager) -> bool {
    let ws = &m.ws;
    !ws_actions::nobody_acts(ws) && !m.install_open && !ws.onboarding_open && ws.sheet == Sheet::None && ws.proving.is_none() && ws.deploy_ui.new_page.is_none()
}

/// Takes the first order that waits, when it can be done now.
pub(crate) fn take(m: &mut Manager, when: When) -> Due {
    let has_time = match when {
        When::Asked => true,
        When::Later => m.ws.running == 0,
    };
    if m.ws.waiting.is_empty() || !has_time || !is_free(m) {
        return Due::Nothing;
    }
    match m.ws.waiting.remove(0) {
        Wish::Window => Due::Shown,
        Wish::Screen(name) => {
            crate::begin(m, Some(&name), false);
            Due::Shown
        }
        Wish::Update(_) => {
            crate::begin(m, None, true);
            Due::Shown
        }
        Wish::Deploy(folder) => Due::Act(Act::Deploy(DeployAct::Folder(folder))),
    }
}

/// Does the first order that waits, when it can be done now.
pub(crate) fn go_on(app: &mut RefAny, info: &mut CallbackInfo, when: When) -> Update {
    let due = match app.downcast_mut::<Manager>() {
        Some(mut m) => take(&mut m, when),
        None => return Update::DoNothing,
    };
    let act = match due {
        Due::Nothing => return Update::DoNothing,
        Due::Shown => return Update::RefreshDom,
        Due::Act(act) => act,
    };
    let updated = ws_actions::run(app, info, act.clone());
    if let Some(mut m) = app.downcast_mut::<Manager>() {
        put_back(&mut m.ws, act);
    }
    updated
}

/// The computer slept, and the action found that nobody is signed in any more: the order waits for the next sign-in.
fn put_back(ws: &mut Ws, act: Act) {
    if let (true, Act::Deploy(DeployAct::Folder(folder))) = (ws.login.shown(), act) {
        ws.waiting.insert(0, Wish::Deploy(folder));
    }
}

/// The line that says what opens next; none when nothing waits.
pub(crate) fn line(ws: &Ws) -> Option<Dom> {
    let what = match ws.waiting.first()? {
        Wish::Window => return None,
        Wish::Screen(name) => Section::all().find(|section| section.name() == name).map_or_else(|| name.clone(), |section| t(section.def().name)),
        Wish::Update(_) => t(Section::Updates.def().name),
        Wish::Deploy(folder) => std::path::Path::new(folder).file_name().map_or_else(|| folder.clone(), |name| name.to_string_lossy().into_owned()),
    };
    Some(ws_look::muted(&t_args("azworkspace-waiting", &[("what", Arg::from(what))])).with_id("workspace-waiting"))
}

#[cfg(test)]
#[path = "ws_waiting_test.rs"]
mod ws_waiting_test;
