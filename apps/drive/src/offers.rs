//! What a folder can do, said once when it opens: a website can be deployed and, when it is on a page already, rolled out to a few visitors
//! first; CI jobs can be run. People find it that way without knowing the menus.
//!
//! The look at the folder is the one of [`crate::website_folder`], in the background and by the files alone. The offer comes when the look has
//! ended, once for each folder in a run of AzDrive, and never again after "Not now" (the settings remember it). It gives way to everything else:
//! a dialog, a message, a selection, a file that is looked at. AzWorkspace does the work, so there is no offer where it is not installed.
//!
//! On stdout, for scripts: `AZDRIVE_OFFER <website, live or jobs> <folder>`.

use std::path::{Path, PathBuf};

use azul::{callbacks::ButtonOnClickCallbackType, prelude::*, widgets::ButtonType};
use azul_appkit::l10n::t;
use serde::{Deserialize, Serialize};

use crate::{
    browse::Place,
    ids, look, save_settings, ui_dialogs,
    website_folder::{self, Found, Jobs, Live, Look, Task},
    with_state, DriveState,
};

/// What a folder is offered for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Kind {
    /// A website that is on no page yet.
    Website,
    /// A website that is on a page.
    Live,
    /// CI jobs.
    Jobs,
}

/// A button of the offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    Go(Task),
    NotNow,
}

impl Kind {
    /// The word for scripts and for the id of an offer in the settings.
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Kind::Website => "website",
            Kind::Live => "live",
            Kind::Jobs => "jobs",
        }
    }

    /// The key of the title.
    const fn title(self) -> &'static str {
        match self {
            Kind::Website | Kind::Live => "azdrive-offer-website",
            Kind::Jobs => "azdrive-offer-jobs",
        }
    }

    /// The buttons, the main one last.
    const fn buttons(self) -> &'static [Press] {
        match self {
            Kind::Website => &[Press::NotNow, Press::Go(Task::Deploy)],
            Kind::Live => &[Press::NotNow, Press::Go(Task::RollOut), Press::Go(Task::Deploy)],
            Kind::Jobs => &[Press::NotNow, Press::Go(Task::Jobs)],
        }
    }
}

impl Press {
    /// The key of the button's words.
    const fn label(self) -> &'static str {
        match self {
            Press::NotNow => "azdrive-offer-not-now",
            Press::Go(Task::Deploy) => "azdrive-offer-deploy",
            Press::Go(Task::RollOut) => "azdrive-offer-roll-out",
            Press::Go(Task::Jobs) => "azdrive-offer-run",
        }
    }

    const fn look(self) -> ButtonType {
        match self {
            Press::NotNow => ButtonType::Link,
            Press::Go(Task::Deploy | Task::Jobs) => ButtonType::Primary,
            Press::Go(Task::RollOut) => ButtonType::Default,
        }
    }

    const fn callback(self) -> ButtonOnClickCallbackType {
        match self {
            Press::NotNow => on_not_now,
            Press::Go(Task::Deploy) => on_deploy,
            Press::Go(Task::RollOut) => on_roll_out,
            Press::Go(Task::Jobs) => on_jobs,
        }
    }
}

/// "Not now": this folder is not offered for this again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotNow {
    pub(crate) folder: String,
    pub(crate) kind: Kind,
}

/// The most answers that are remembered. The oldest leave first.
const MOST: usize = 400;

/// The offers of this run.
#[derive(Debug, Default)]
pub(crate) struct Offers {
    /// The open folder, when it was looked at: it has had its turn, and reading it again brings nothing new.
    folder: Option<PathBuf>,
    /// What is offered for it now.
    now: Option<Kind>,
    /// What this run offered already.
    made: Vec<(PathBuf, Kind)>,
}

/// What `found` can be offered for, the best first.
fn kinds(found: Found) -> Vec<Kind> {
    let mut kinds = Vec::new();
    match (found.look, found.live) {
        (Look::Site(_) | Look::Unnamed, Live::Yes) => kinds.push(Kind::Live),
        (Look::Site(_) | Look::Unnamed, Live::No) => kinds.push(Kind::Website),
        (Look::NoWebsite | Look::Unreadable, _) => {}
    }
    match found.jobs {
        Jobs::Some => kinds.push(Kind::Jobs),
        Jobs::None => {}
    }
    kinds
}

/// The window went somewhere, or reads the open folder again: an offer for another folder is over.
pub(crate) fn moved(s: &mut DriveState) {
    let here = website_folder::open_folder(s);
    if s.offers.folder != here {
        s.offers.folder = None;
        s.offers.now = None;
    }
}

/// The look at `folder` has ended.
pub(crate) fn came(s: &mut DriveState, folder: &Path, found: Found) {
    came_with(s, folder, found, website_folder::can_hand_over);
}

fn came_with(s: &mut DriveState, folder: &Path, found: Found, can_hand_over: fn() -> bool) {
    let is_open = website_folder::open_folder(s).as_deref() == Some(folder);
    if !is_open || s.offers.folder.as_deref() == Some(folder) {
        return;
    }
    s.offers.folder = Some(folder.to_path_buf());
    let is_left = |kind: &Kind| {
        let refused = s.settings.not_now.iter().any(|answer| answer.kind == *kind && Path::new(&answer.folder) == folder);
        !refused && !s.offers.made.iter().any(|(made, of)| made == folder && of == kind)
    };
    let Some(kind) = kinds(found).into_iter().find(is_left) else { return };
    if can_hand_over() {
        println!("AZDRIVE_OFFER {} {}", kind.word(), folder.display());
        s.offers.made.truncate(MOST - 1);
        s.offers.made.insert(0, (folder.to_path_buf(), kind));
        s.offers.now = Some(kind);
    }
}

/// An offer of a scene.
pub(crate) fn of_scene(s: &mut DriveState, kind: Kind) {
    s.offers.now = Some(kind);
}

/// The offer that stands in the window. Everything that asks or shows something goes first, and a selection is never covered.
fn shown(s: &DriveState) -> Option<Kind> {
    let is_calm = matches!(s.place, Place::Folder { .. })
        && s.popup.as_ref().is_none()
        && s.sheet.is_none()
        && s.backstage.is_none()
        && s.picker.is_none()
        && s.renaming.is_none()
        && s.find.is_none()
        && s.message.is_none()
        && s.toasts.is_empty()
        && !s.quick_look
        && !s.tab_overview
        && s.selection.len() == 0;
    s.offers.now.filter(|_| is_calm)
}

/// The offer at the foot of the window.
pub(crate) fn toast(s: &DriveState, app: &RefAny) -> Option<Dom> {
    let kind = shown(s)?;
    let mut buttons = Dom::create_div().with_css(if s.phone { look::OFFER_BUTTONS_PHONE } else { look::OFFER_BUTTONS });
    for press in kind.buttons() {
        buttons.add_child(ui_dialogs::typed_button(press.label(), press.look(), app, press.callback()).with_id(ids::offer(press.label())));
    }
    let card = Dom::create_div()
        .with_id(ids::OFFER)
        .with_css(if s.phone { look::OFFER_PHONE } else { look::OFFER })
        .with_child(Dom::create_span_with_text(t(kind.title())).with_css(look::OFFER_TITLE))
        .with_child(buttons);
    Some(Dom::create_div().with_css(if s.phone { look::OFFER_PLACE_PHONE } else { look::OFFER_PLACE }).with_child(card))
}

/// A press in the offer.
fn pressed(mut app: RefAny, mut info: CallbackInfo, press: Press) -> Update {
    with_state(&mut app, &mut info, |info, app, s| {
        let (Some(kind), Some(folder)) = (s.offers.now.take(), s.offers.folder.clone()) else { return };
        match press {
            Press::Go(task) => website_folder::hand_over(info, app, s, task, folder),
            Press::NotNow => {
                refuse(&mut s.settings.not_now, &folder, kind);
                save_settings(info, app, s);
            }
        }
    })
}

/// Writes "Not now" down.
fn refuse(answers: &mut Vec<NotNow>, folder: &Path, kind: Kind) {
    // drop: a name that is no text cannot stand in the settings, and the folder is offered in the next run again
    let Some(folder) = folder.to_str() else { return };
    answers.insert(0, NotNow { folder: folder.to_string(), kind });
    answers.truncate(MOST);
}

extern "C" fn on_not_now(app: RefAny, info: CallbackInfo) -> Update {
    pressed(app, info, Press::NotNow)
}

extern "C" fn on_deploy(app: RefAny, info: CallbackInfo) -> Update {
    pressed(app, info, Press::Go(Task::Deploy))
}

extern "C" fn on_roll_out(app: RefAny, info: CallbackInfo) -> Update {
    pressed(app, info, Press::Go(Task::RollOut))
}

extern "C" fn on_jobs(app: RefAny, info: CallbackInfo) -> Update {
    pressed(app, info, Press::Go(Task::Jobs))
}

#[cfg(test)]
#[path = "offers_test.rs"]
mod offers_test;
