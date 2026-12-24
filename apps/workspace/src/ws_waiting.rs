//! What other programs want of this window: AzDrive hands over a folder, an app wants its update, AzWorkspace is started again for one of its
//! pages. An order never closes what the person has open: a password that is shown once would be gone, and so would a form that is half
//! typed. It waits until the sheet, the first setup or the install is closed, and until somebody is signed in.
//!
//! A folder that is to be put online before there is a web server is an open point of the Overview (`ws_half`): it is saved with the workspace, and
//! its form opens when there is one.

use std::path::{Path, PathBuf};

use azul::prelude::*;
use azul_appkit::l10n::{t, t_args, Arg};
use azworkspace_core::half::{FirstTo, SentFolder};

use crate::{
    wish::Wish,
    ws::{Sheet, Ws},
    ws_actions::{self, Act},
    ws_ci::CiAct,
    ws_deploy::{DeployAct, DeploySheet, TakesFolder},
    ws_half::HalfAct,
    ws_host_deploy::takes_folder,
    ws_look,
    ws_nav::{Section, View},
    ws_newsite::NewSheet,
    ws_pages::PageSheet,
    Manager,
};

/// The most orders that wait: a program that asks again and again fills no memory.
const MOST: usize = 16;

/// An order that waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Order {
    pub(crate) wish: Wish,
    /// The account that the window was on when the order came: it opens for nobody else. `None`: nobody was signed in, and whoever signs in
    /// next has sent it.
    account: Option<String>,
}

/// The account that is signed in.
fn account_of(ws: &Ws) -> Option<String> {
    ws.login.signed_in_id().map(str::to_string)
}

/// Whether the form for `folder` is open or about to open: whoever presses the button of AzDrive twice wants it once.
fn has_form(ws: &Ws, folder: &str) -> bool {
    ws.deploy_ui.new_page.as_deref() == Some(folder)
        || match &ws.sheet {
            Sheet::Deploy(DeploySheet::Into { folder: asked }) | Sheet::Pages(PageSheet::AddFor { folder: asked, .. }) => asked == folder,
            Sheet::Deploy(DeploySheet::Deploy { .. }) => ws.deploy_ui.path() == folder,
            Sheet::NewSite(NewSheet::Form) => ws.newsite_ui.folder.as_deref() == Some(folder),
            _ => false,
        }
}

/// Puts `wish` at the end of what waits. One that waits already is there once.
pub(crate) fn add(ws: &mut Ws, wish: Wish) {
    let is_new = match &wish {
        Wish::Window => false,
        Wish::Deploy(folder) | Wish::RollOut(folder) if has_form(ws, folder) => false,
        Wish::Screen(_) | Wish::Update(_) | Wish::Deploy(_) | Wish::RollOut(_) | Wish::Jobs(_) | Wish::Join(_) => !ws.waiting.iter().any(|order| order.wish == wish),
    };
    if is_new && ws.waiting.len() < MOST {
        let account = account_of(ws);
        ws.waiting.push(Order { wish, account });
    }
}

/// The order was taken already, and what it wants cannot open now: it is the next one.
fn put_back(ws: &mut Ws, wish: Wish) {
    // after a sleep nobody is signed in, and the login screen still names the account that was
    let account = account_of(ws).or_else(|| ws.login.file.as_ref().map(|file| file.key_id().to_string()));
    ws.waiting.insert(0, Order { wish, account });
}

/// Somebody is there: what another account sent is left out, and what came before the sign-in belongs to this one.
fn keep_own(ws: &mut Ws) {
    let here = account_of(ws);
    ws.waiting.retain(|order| order.account.is_none() || order.account == here);
    for order in &mut ws.waiting {
        order.account.clone_from(&here);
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

/// Whether nothing is open that a form would close, and somebody is there. A token that is typed at the records of a domain counts: it is shown
/// once by its maker.
fn nothing_is_open(ws: &Ws) -> bool {
    !ws_actions::nobody_acts(ws) && !ws.onboarding_open && ws.sheet == Sheet::None && ws.proving.is_none() && ws.zone_ui.open.is_none()
}

/// Whether the form for `folder`, which was looked at meanwhile, may open. The question for its page makes room for it; anything else that was
/// opened since stays, and the folder waits for its end.
pub(crate) fn makes_room(ws: &mut Ws, folder: &str) -> bool {
    let was_asked = matches!(&ws.sheet, Sheet::Deploy(DeploySheet::Into { folder: asked }) if asked == folder);
    let has_room = was_asked && !ws_actions::nobody_acts(ws) || nothing_is_open(ws);
    if !has_room {
        put_back(ws, Wish::Deploy(folder.to_string()));
    }
    has_room
}

/// Takes the first order that waits, when it can be done now.
pub(crate) fn take(m: &mut Manager, when: When) -> Due {
    if (m.ws.waiting.is_empty() && m.ws.workspace.sent.is_empty()) || ws_actions::nobody_acts(&m.ws) {
        return Due::Nothing;
    }
    keep_own(&mut m.ws);
    let has_time = match when {
        When::Asked => true,
        // bad news of the work before stay until the person has read them and presses something
        When::Later => m.ws.running == 0 && m.ws.notice.as_ref().is_none_or(|words| crate::ws_close::went_well(&words.key)),
    };
    let is_free = m.ws.flows.shown().is_none() && m.ws.deploy_ui.new_page.is_none() && nothing_is_open(&m.ws);
    if !has_time || !is_free {
        return Due::Nothing;
    }
    if m.ws.waiting.is_empty() {
        return kept(&m.ws).map_or(Due::Nothing, |path| Due::Act(Act::Half(HalfAct::PutOnline(path))));
    }
    match m.ws.waiting.remove(0).wish {
        Wish::Window => Due::Shown,
        Wish::Screen(name) => {
            crate::begin(m, Some(&name), false);
            Due::Shown
        }
        Wish::Update(_) => {
            crate::begin(m, None, true);
            Due::Shown
        }
        Wish::Deploy(path) if takes_folder(&m.ws) == TakesFolder::NoWebServer => Due::Act(Act::Half(HalfAct::KeepFolder(SentFolder { path, first: FirstTo::Everybody }))),
        Wish::RollOut(path) if takes_folder(&m.ws) == TakesFolder::NoWebServer => Due::Act(Act::Half(HalfAct::KeepFolder(SentFolder { path, first: FirstTo::AFew }))),
        Wish::Deploy(folder) => Due::Act(Act::Deploy(DeployAct::Folder(folder))),
        Wish::Join(link) => {
            crate::ws_invite::link_came(&mut m.ws, &link);
            Due::Shown
        }
        Wish::RollOut(folder) => Due::Act(Act::Deploy(DeployAct::RollOutFolder(folder))),
        Wish::Jobs(folder) => {
            m.ws.open_section(Section::Runners);
            m.ws.tab = m.ws.views().iter().position(|view| *view == View::CiJobs).unwrap_or(0);
            Due::Act(Act::Ci(CiAct::Open(PathBuf::from(folder))))
        }
    }
}

/// The folder that waited for a web server and goes on by itself now. Whoever works on another page is not taken away from there: the Overview has
/// the button.
fn kept(ws: &Ws) -> Option<String> {
    let is_near = match ws.section {
        Section::Overview | Section::Servers | Section::Pages => true,
        Section::Domains | Section::Mail | Section::People | Section::Databases | Section::Runners | Section::Updates | Section::Settings => false,
    };
    ws.workspace.sent.first().filter(|_| is_near && takes_folder(ws) == TakesFolder::Yes).map(|folder| folder.path.clone())
}

/// The order that `act` was made of.
fn order_of(act: Act) -> Option<Wish> {
    match act {
        Act::Deploy(DeployAct::Folder(folder)) => Some(Wish::Deploy(folder)),
        Act::Deploy(DeployAct::RollOutFolder(folder)) => Some(Wish::RollOut(folder)),
        Act::Half(HalfAct::KeepFolder(SentFolder { path, first: FirstTo::Everybody })) => Some(Wish::Deploy(path)),
        Act::Half(HalfAct::KeepFolder(SentFolder { path, first: FirstTo::AFew })) => Some(Wish::RollOut(path)),
        Act::Ci(CiAct::Open(folder)) => folder.into_os_string().into_string().ok().map(Wish::Jobs),
        _ => None,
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
        // the computer slept, and the action found that nobody is signed in any more
        if let (true, Some(wish)) = (m.ws.login.shown(), order_of(act)) {
            put_back(&mut m.ws, wish);
        }
    }
    updated
}

/// The line that says what opens next; none when nothing waits.
pub(crate) fn line(ws: &Ws) -> Option<Dom> {
    let what = match &ws.waiting.first()?.wish {
        Wish::Window => return None,
        Wish::Screen(name) => Section::all().find(|section| section.name() == name).map_or_else(|| name.clone(), |section| t(section.def().name)),
        Wish::Update(_) => t(Section::Updates.def().name),
        Wish::Join(_) => t("azworkspace-guide-join"),
        Wish::Deploy(folder) | Wish::RollOut(folder) | Wish::Jobs(folder) => Path::new(folder).file_name().map_or_else(|| folder.clone(), |name| name.to_string_lossy().into_owned()),
    };
    Some(ws_look::muted(&t_args("azworkspace-waiting", &[("what", Arg::from(what))])).with_id("workspace-waiting"))
}

#[cfg(test)]
#[path = "ws_waiting_test.rs"]
mod ws_waiting_test;
