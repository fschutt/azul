//! What a click in the forge views asks the app to do. The views own no state: the app that
//! embeds them keeps its window state in a `RefAny` and gives the views that `RefAny` with a
//! handler (a plain function). A click calls the handler with the app's state and the
//! [`Action`]; the handler changes the state, starts a worker thread for what is slow and says
//! whether the window is built again. Nothing here blocks.

use azul::{dom::AccessibilityRole, prelude::*};
use azul_appkit::pieces::clickable_as;

use azul_forge::provider::StateFilter;

use crate::tabs::RepoTab;

/// A thing the person asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Another tab of the repository.
    Tab(RepoTab),
    /// Into a folder of the file table (its path from the repository's root).
    OpenFolder(String),
    /// Open a file (its path from the repository's root).
    OpenFile(String),
    /// Up to the folder that holds this one.
    GoUp,
    /// Show another branch or tag.
    Switch(String),
    /// The clone dialog.
    Clone,
    /// A release (its tag).
    OpenRelease(String),
    /// The list of releases.
    OpenReleases,
    /// The commits of the branch shown.
    OpenCommits,
    /// Show open, closed or all issues (or pull requests).
    SetState(StateFilter),
    /// One issue or pull request (its number).
    OpenItem(u64),
    /// Back from an item's page to the list.
    CloseItem,
    /// The next page of the list.
    MoreItems,
    /// The form for a new issue or pull request.
    NewItem,
    /// Look again at what failed.
    Retry,
    /// Open the sign-in of the account the source strip names.
    SignIn,
}

/// The app's answer to an action: the app's state, what was asked, the callback's info.
pub type Handler = fn(app: &mut RefAny, action: Action, info: &mut CallbackInfo) -> Update;

/// The app's state and its handler, which every control of a view carries.
#[derive(Clone)]
pub struct Bound {
    app: RefAny,
    handler: Handler,
}

/// What a control keeps: where to send the action, and which.
struct Click {
    bound: Bound,
    action: Action,
}

impl Bound {
    /// Views that call `handler` with `app`.
    #[must_use]
    pub fn new(app: &RefAny, handler: Handler) -> Bound {
        Bound {
            app: app.clone(),
            handler,
        }
    }

    /// `dom` as a control that sends `action` when it is clicked (or activated by the keyboard).
    /// `name` is what a screen reader says: plain words or a key of the resources.
    #[must_use]
    pub fn clickable(&self, dom: Dom, name: &str, role: AccessibilityRole, action: Action) -> Dom {
        let click = Click {
            bound: self.clone(),
            action,
        };
        clickable_as(dom, name, role, RefAny::new(click), on_click)
    }

    /// The data of a control that is no [`Bound::clickable`] (a drop-down's change callback):
    /// call [`Bound::send`] with it.
    #[must_use]
    pub fn data_for(&self, action: Action) -> RefAny {
        RefAny::new(Click {
            bound: self.clone(),
            action,
        })
    }

    /// Sends the action a [`Bound::data_for`] holds.
    pub fn send(data: &mut RefAny, info: &mut CallbackInfo) -> Update {
        let Some(click) = data.downcast_ref::<Click>() else {
            return Update::DoNothing;
        };
        let mut app = click.bound.app.clone();
        let handler = click.bound.handler;
        let action = click.action.clone();
        drop(click);
        handler(&mut app, action, info)
    }
}

pub(crate) extern "C" fn on_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    Bound::send(&mut data, &mut info)
}
