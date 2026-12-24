//! The quick-access strip of the collapsed rail (the Sidebar's `SidebarQuickAction` group): the few
//! commands of a file manager that are worth a thumb's reach without opening the ribbon - Search,
//! Undo, Paste and New folder, top to bottom, so the one used most (New folder) is the nearest to
//! the bottom of the rail, where the thumb of a right-handed user holding the phone upright rests.
//! The strip shows only while the sidebar is the rail (the widget leaves it out of the expanded
//! list), on a desktop as well as on a phone.
//!
//! A command the window cannot do now (nothing to undo, nothing copied to paste) is dimmed, and its
//! name says why ("Paste: nothing was copied"), as the ribbon's greyed buttons do; the window's own
//! words for the reason are [`actions::why_not`]'s. The rest is the ribbon's: a button runs the
//! same [`Action`] its ribbon twin runs, Search gives the bar the keyboard.

use azul::{
    prelude::*,
    str::String as AzString,
    widgets::{SidebarQuickAction, SidebarQuickState},
};
use azul_appkit::l10n::{t, t_label};

use crate::{
    actions::{self, why_not, Action},
    ui_command_bar, DriveState,
};

/// What the strip offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Quick {
    Search,
    Undo,
    Paste,
    NewFolder,
}

/// The strip, top to bottom: the last button is the nearest to the thumb. A button's tag in the
/// widget is its place here.
pub(crate) static ORDER: [Quick; 4] = [Quick::Search, Quick::Undo, Quick::Paste, Quick::NewFolder];

impl Quick {
    /// The tag the widget hands back for this button.
    #[must_use]
    pub(crate) fn tag(self) -> usize {
        ORDER.iter().position(|quick| *quick == self).unwrap_or(0)
    }

    /// The button a tag of the widget's report names.
    #[must_use]
    pub(crate) fn of_tag(tag: usize) -> Option<Quick> {
        ORDER.get(tag).copied()
    }

    /// The key of its name in the window's language (the tooltip and the screen reader's name).
    #[must_use]
    pub(crate) fn key(self) -> &'static str {
        match self {
            Quick::Search => "azdrive-tab-search",
            Quick::Undo => "azdrive-undo",
            Quick::Paste => "azdrive-ribbon-paste",
            Quick::NewFolder => "azdrive-ribbon-new-folder",
        }
    }

    /// The Material icon of the button (the ribbon's own for the same command).
    #[must_use]
    pub(crate) fn icon(self) -> &'static str {
        match self {
            Quick::Search => "search",
            Quick::Undo => "undo",
            Quick::Paste => "content_paste",
            Quick::NewFolder => "create_new_folder",
        }
    }

    /// The command the ribbon runs for it; Search is the command line's, not an [`Action`].
    #[must_use]
    pub(crate) fn action(self) -> Option<Action> {
        match self {
            Quick::Search => None,
            Quick::Undo => Some(Action::Undo),
            Quick::Paste => Some(Action::Paste),
            Quick::NewFolder => Some(Action::NewFolder),
        }
    }
}

/// Why each command cannot run now, in the window's words; `None` where it can.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Whys {
    pub undo: Option<String>,
    pub paste: Option<String>,
    pub new_folder: Option<String>,
}

/// What the window says of each command of the strip now.
#[must_use]
pub(crate) fn whys(s: &DriveState) -> Whys {
    Whys {
        undo: why_not(s, &Action::Undo),
        paste: why_not(s, &Action::Paste),
        new_folder: why_not(s, &Action::NewFolder),
    }
}

/// The buttons in their order with the reason each one is dimmed for, if it is. Search is always
/// there for the asking.
#[must_use]
pub(crate) fn specs(whys: &Whys) -> Vec<(Quick, Option<String>)> {
    ORDER
        .iter()
        .map(|quick| {
            let why = match quick {
                Quick::Search => None,
                Quick::Undo => whys.undo.clone(),
                Quick::Paste => whys.paste.clone(),
                Quick::NewFolder => whys.new_folder.clone(),
            };
            (*quick, why)
        })
        .collect()
}

/// A button's name as the widget shows it: the command's name, and while it cannot run, the reason
/// after it. [`actions::why_not`] gives a key of the resources (or a ban's words as they are).
#[must_use]
pub(crate) fn name_of(quick: Quick, why: Option<&str>) -> String {
    let name = t(quick.key());
    match why {
        Some(why) => format!("{name}: {}", t_label(why)),
        None => name,
    }
}

/// The strip as the widget takes it.
pub(crate) fn buttons(s: &DriveState) -> Vec<SidebarQuickAction> {
    // The bar at the foot of a phone has room for the last two, with their names under them: Search, which always runs, and New folder.
    let bar = s.phone || crate::ui_frame::touch_platform();
    let mut specs = specs(&whys(s));
    if bar {
        specs[..ORDER.len() - 1].rotate_left(1);
    }
    specs
        .into_iter()
        .map(|(quick, why)| {
            let state = if why.is_some() {
                SidebarQuickState::Disabled
            } else {
                SidebarQuickState::Plain
            };
            SidebarQuickAction::create(
                AzString::from(name_of(quick, why.as_deref().filter(|_| !bar))),
                AzString::from(quick.icon()),
            )
            .with_tag(quick.tag())
            .with_state(state)
        })
        .collect()
}

/// A button was pressed: Search gives the bar the keyboard, the others run the
/// command the ribbon runs (a command that cannot run now is not run: the widget sends no report
/// for a dimmed button, and a report that raced a change of the window is dropped here).
pub(crate) fn run(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, tag: usize) {
    let Some(quick) = Quick::of_tag(tag) else {
        return;
    };
    match quick.action() {
        None => ui_command_bar::start_search(info, app, s),
        Some(action) => {
            if why_not(s, &action).is_none() {
                actions::run_action(info, app, s, action);
            }
        }
    }
}

#[cfg(test)]
#[path = "ui_quick_test.rs"]
mod ui_quick_test;
