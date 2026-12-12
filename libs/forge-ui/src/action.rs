//! What a click in the forge views asks the app to do. The views own no state: the app that
//! embeds them keeps its window state in a `RefAny` and gives the views that `RefAny` with a
//! handler (a plain function). A click calls the handler with the app's state and the
//! [`Action`]; the handler changes the state, starts a worker thread for what is slow and says
//! whether the window is built again. Nothing here blocks.

use azul::{
    dom::AccessibilityRole,
    prelude::*,
    str::String as AzString,
    widgets::{OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::pieces::clickable_as;

use azul_forge::{accounts::AccountId, provider::StateFilter, secret::Secret};

use crate::{add::Choice, change::PrTab, commits::Since, migrate::MigrateStep, tabs::RepoTab, write_ui::{RunOp, WriteOp}};

/// A text field of the forge views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// The host of a self-hosted forge (`git.corp.example`).
    Host,
    /// A token the person pastes.
    Token,
    /// The search text of the commits page.
    CommitSearch,
    /// The comment being written on an item's page.
    Comment,
    /// The title of the new issue or pull request.
    NewTitle,
    /// The text of the new issue or pull request.
    NewBody,
    /// The branch with the work of a new pull request.
    NewHead,
    /// The branch a new pull request goes into.
    NewBase,
    /// The label, assignee or reviewer being named on an item's page.
    Name,
}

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
    /// Show the commits of one author (`None` is everyone).
    SetCommitUser(Option<String>),
    /// Show the commits of the last day, week or month, or of all time.
    SetCommitSince(Since),
    /// Filter the commits by the text typed in the search field.
    ApplyCommitSearch,
    /// The next page of commits.
    MoreCommits,
    /// One commit (its id).
    OpenCommit(String),
    /// Copy a commit id to the clipboard.
    CopySha(String),
    /// Browse the files as they were at this commit (its id).
    BrowseAt(String),
    /// Show open, closed or all issues (or pull requests).
    SetState(StateFilter),
    /// One issue or pull request (its number).
    OpenItem(u64),
    /// An inner tab of a pull request page.
    SetPrTab(PrTab),
    /// A file of the Files changed tab (its path): its diff opens.
    SelectFile(String),
    /// Mark a file as viewed, or take the mark back (its path).
    ToggleViewed(String),
    /// Back from an item's page to the list.
    CloseItem,
    /// The next page of the list.
    MoreItems,
    /// A workflow run (its id).
    SelectRun(String),
    /// A job of the selected run (its id).
    SelectJob(String),
    /// Fold or unfold a step of the log (its number in the log).
    ToggleGroup(usize),
    /// The next page of runs.
    MoreRuns,
    /// The form for a new issue or pull request.
    NewItem,
    /// Fetch the head of a pull request (its number) into the folder and switch to it. The app does
    /// it; the place only says it was asked for.
    Checkout(u64),
    /// Read the issues and pull requests from the copy in the repository's own refs.
    UseCopy,
    /// Read them from the host again.
    UseHost,
    /// The text of a field after a key press. The handler keeps it in the app's state and does
    /// not ask for a new window (that would reset the field). A token is a [`Secret`].
    Typed(Field, Secret),
    /// The Add account dialog.
    AddAccount,
    /// One of the doors of the Add account dialog.
    PickDoor(Choice),
    /// Use the login the person's own CLI already has (an index of the dialog's found list).
    UseCli(usize),
    /// Check what was typed and add the account.
    SubmitAdd,
    /// Close the Add account dialog without adding anything.
    CancelAdd,
    /// The account was added; close the dialog.
    DoneAdd,
    /// The list of accounts (from the Git page, or after the dialog).
    OpenAccounts,
    /// Remove the account from the list (its id).
    SignOut(String),
    /// Sign in again to an account whose sign-in was rejected (its id).
    SignInAgain(String),
    /// Write the credential helper into the git configuration for the hosts that lack it.
    SetUpHelper,
    /// The page that moves the issues and pull requests into the repository.
    OpenMigrate,
    /// One step of that page.
    SetMigrateStep(MigrateStep),
    /// Run the copy (again).
    StartCopy,
    /// The Git page of the options: which account serves which repository.
    OpenMapping,
    /// A rule for the repositories its pattern covers: they use this account.
    PinRule(String, AccountId),
    /// Take a rule back (its pattern).
    RemovePin(String),
    /// Show all repositories of the Git page, or only the first ones.
    ToggleAllRepos,
    /// Several accounts fit the repository and the person picked this one (its id).
    PickAccount(AccountId),
    /// Change the item on the page: comment, close, reopen, ready, approve, merge.
    Write(WriteOp),
    /// Change the selected run of the Actions tab: run it again, run the failed jobs again, stop it.
    RunOp(RunOp),
    /// Create the issue or the pull request the form describes.
    SubmitCompose,
    /// Close the form without creating anything.
    CancelCompose,
    /// A pull request opens as a draft, or does not.
    ToggleComposeDraft,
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

/// What a text field keeps: where to send the text, and which field it is.
struct Typing {
    bound: Bound,
    field: Field,
}

impl Bound {
    /// The data of a field that is no [`Bound::text_input`] (a text area): its callback hands the
    /// text to [`Bound::send_typed`].
    #[must_use]
    pub fn typing_data(&self, field: Field) -> RefAny {
        RefAny::new(Typing {
            bound: self.clone(),
            field,
        })
    }

    /// Sends the text typed into a field made with [`Bound::typing_data`] as [`Action::Typed`].
    pub fn send_typed(data: &mut RefAny, info: &mut CallbackInfo, text: Secret) -> Update {
        let Some(typing) = data.downcast_ref::<Typing>() else {
            return Update::DoNothing;
        };
        let mut app = typing.bound.app.clone();
        let handler = typing.bound.handler;
        let field = typing.field;
        drop(typing);
        handler(&mut app, Action::Typed(field, text), info)
    }

    /// A text field that sends [`Action::Typed`] on every key press. A password field shows
    /// bullets and its text is a secret in the widget as well.
    #[must_use]
    pub fn text_input(&self, field: Field, password: bool, placeholder: &str) -> Dom {
        self.text_input_with(field, password, placeholder, "")
    }

    /// As [`Bound::text_input`], with `text` in the field when it is built.
    #[must_use]
    pub fn text_input_with(&self, field: Field, password: bool, placeholder: &str, text: &str) -> Dom {
        let base = if password { TextInput::create_password() } else { TextInput::create() };
        let base = if text.is_empty() { base } else { base.with_text(AzString::from(text)) };
        let typing = RefAny::new(Typing {
            bound: self.clone(),
            field,
        });
        base.with_placeholder(AzString::from(placeholder))
            .with_on_text_input(typing, on_typed as azul::callbacks::TextInputOnTextInputCallbackType)
            .dom()
    }
}

extern "C" fn on_typed(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    let Some(typing) = data.downcast_ref::<Typing>() else {
        return keep;
    };
    let mut app = typing.bound.app.clone();
    let handler = typing.bound.handler;
    let field = typing.field;
    drop(typing);
    let text = Secret::new(state.get_text().as_str().to_string());
    // What the handler answers is dropped on purpose: a new window would reset the field.
    let _ = handler(&mut app, Action::Typed(field, text), &mut info);
    keep
}

pub(crate) extern "C" fn on_click(mut data: RefAny, mut info: CallbackInfo) -> Update {
    Bound::send(&mut data, &mut info)
}
