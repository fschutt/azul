//! "Start with the computer": the setting of an app that a person wants to have open after every login (feature `azul`), over
//! [`crate::login_item`]. Off until the person switches it on.
//!
//! ```rust,ignore
//! at_login::offer(&kit, info);        // once, when the window was created
//! ```
//!
//! The switch stands in the kit's General. A phone, and an app in a box whose login items nobody starts (Flatpak, Snap), has none.

use std::path::PathBuf;

use azul::{
    callbacks::SwitchOnToggleCallbackType,
    file::FilePath,
    prelude::*,
    widgets::{Switch, SwitchState},
};

use crate::{
    files::FileOutcome,
    l10n::t,
    login_item::{self, Kind, LoginItem, Names, Places, System},
    options::notice_after_save,
    ui::{row, spawn_login_item, take_reply, Kit},
};

/// What a file thread does with the login item of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wanted {
    Start,
    StartNot,
    /// An item that is there names this program; none is made.
    AsBefore,
}

/// Whether the app starts at login, as the item says that lies there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Starts {
    AtLogin,
    ByHand,
}

/// The offer of an app: its item and what is so now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AtLogin {
    pub(crate) places: Places,
    pub(crate) item: LoginItem,
    pub(crate) now: Starts,
}

impl AtLogin {
    fn new(places: Places, item: LoginItem) -> AtLogin {
        let now = starts(&places, &item.names);
        AtLogin { places, item, now }
    }

    /// Does what is wanted (on a file thread) and says how it went.
    pub(crate) fn work(&self, wanted: Wanted) -> Vec<FileOutcome> {
        let result = match wanted {
            Wanted::Start => self.item.enable(&self.places).map(|_path| ()),
            Wanted::StartNot => login_item::disable(&self.places, &self.item.names).map(|_was| ()),
            Wanted::AsBefore => self.item.follow(&self.places).map(|_written| ()),
        };
        vec![FileOutcome::Put { key: self.places.file(&self.item.names).display().to_string(), result: result.map_err(|e| e.to_string()) }]
    }
}

fn starts(places: &Places, names: &Names) -> Starts {
    if login_item::is_enabled(places, names) {
        Starts::AtLogin
    } else {
        Starts::ByHand
    }
}

/// Where the login items of this person lie; `None`: this system starts none.
fn this_places() -> Option<Places> {
    let system = System::current().filter(|_| !login_item::is_boxed())?;
    let folder = |path: FilePath| PathBuf::from(path.inner.as_str());
    let home = FilePath::get_home_dir().into_option().map(folder)?;
    let config = FilePath::get_config_dir().into_option().map(folder)?;
    Some(Places { system, home, config })
}

/// The app may start with the computer: the setting has its row, and an item of an earlier version names this program from now on. A run
/// for a picture or a test (`--shot`, no shared config) offers nothing.
pub fn offer(kit_ref: &RefAny, info: &mut CallbackInfo, names: Names) {
    let mut kit = kit_ref.clone();
    let offered = {
        let Some(mut k) = kit.downcast_mut::<Kit>() else {
            return;
        };
        if k.config_path.is_none() {
            return;
        }
        let (Some(places), Ok(program)) = (this_places(), login_item::this_program()) else {
            return;
        };
        let item = LoginItem { names, title: k.about.name, comment: k.about.summary, program, args: Vec::new(), kind: Kind::App };
        if !item.stays() {
            return;
        }
        k.at_login = Some(AtLogin::new(places, item));
        k.at_login.clone()
    };
    if let Some(at_login) = offered.filter(|a| a.now == Starts::AtLogin) {
        spawn_login_item(info, at_login, Wanted::AsBefore, kit_ref, on_done);
    }
}

/// The row of the setting; nothing where the app does not offer it.
pub(crate) fn row_of(k: &Kit, kit_ref: &RefAny) -> Option<Dom> {
    let at_login = k.at_login.as_ref()?;
    Some(row(
        "kit-general-at-login",
        Switch::create(at_login.now == Starts::AtLogin)
            .with_accessibility_name(t("kit-general-at-login"))
            .with_on_toggle(kit_ref.clone(), on_toggle as SwitchOnToggleCallbackType)
            .dom()
            .with_id("appkit-at-login"),
    ))
}

extern "C" fn on_toggle(kit_ref: RefAny, mut info: CallbackInfo, state: SwitchState) -> Update {
    let mut kit = kit_ref.clone();
    let (wanted, now) = if state.checked { (Wanted::Start, Starts::AtLogin) } else { (Wanted::StartNot, Starts::ByHand) };
    let at_login = {
        let Some(mut k) = kit.downcast_mut::<Kit>() else {
            return Update::DoNothing;
        };
        if let Some(at_login) = &mut k.at_login {
            at_login.now = now;
        }
        k.at_login.clone()
    };
    if let Some(at_login) = at_login {
        spawn_login_item(&mut info, at_login, wanted, &kit_ref, on_done);
    }
    Update::DoNothing
}

/// The settings page is cancelled: what the switch was when the page opened.
pub(crate) fn put_back(kit_ref: &RefAny, info: &mut CallbackInfo, found: Starts) {
    let mut kit = kit_ref.clone();
    let at_login = {
        let Some(mut k) = kit.downcast_mut::<Kit>() else {
            return;
        };
        let Some(at_login) = k.at_login.as_mut().filter(|a| a.now != found) else {
            return;
        };
        at_login.now = found;
        at_login.clone()
    };
    let wanted = match found {
        Starts::AtLogin => Wanted::Start,
        Starts::ByHand => Wanted::StartNot,
    };
    spawn_login_item(info, at_login, wanted, kit_ref, on_done);
}

/// The file is written, or it could not be: the switch shows what is so, and the page says why.
extern "C" fn on_done(mut kit: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(reply) = take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let Some(mut k) = kit.downcast_mut::<Kit>() else {
        return Update::DoNothing;
    };
    let error = reply.outcomes.iter().find_map(FileOutcome::error);
    let mut turned_back = false;
    if let Some(at_login) = &mut k.at_login {
        let now = starts(&at_login.places, &at_login.item.names);
        turned_back = now != at_login.now;
        at_login.now = now;
    }
    let said = notice_after_save(&mut k.notices.at_login, error.as_deref());
    if turned_back || said {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

#[cfg(test)]
#[path = "at_login_test.rs"]
mod at_login_test;
