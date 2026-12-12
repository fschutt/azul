//! What a person can do to an item from its page: write a comment, close or reopen it, mark a
//! draft ready, approve, merge. The controls follow the host's capability flags and the sign-in:
//! a control the host cannot do is not there (never a button that fails), and a page read with no
//! account has none. A click is a [`WriteOp`]; [`write_then_load`] does it on a worker and brings
//! back the page as the host has it afterwards.
//!
//! A write that fails is not lost: the page says why and the comment's text stays in the field.

use azul::{
    callbacks::TextAreaOnTextInputCallbackType,
    prelude::*,
    str::String as AzString,
    vec::DomVec,
    widgets::{Button, ButtonType, OnTextInputReturn, TextArea, TextAreaState},
};
use azul_appkit::{l10n::t, pieces};
use azul_forge::{
    caps::{Capabilities, Capability},
    error::ForgeError,
    model::{CheckState, ForgeKind, ItemKind, ItemState, MergeMethod, ReviewState},
    provider::Provider,
    write::{ItemEdit, MergeRequest, NewReview, Openness, Rerun},
};

use crate::{
    action::{on_click, Action, Bound, Field},
    actions::{load_actions, ActionsRequest, ActionsView},
    code::card_css,
    page::{load_page, PageRequest, PageView},
    strip::Source,
};

/// One thing a person asks of an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOp {
    /// Add the typed comment.
    Comment,
    Close,
    Reopen,
    /// A draft becomes ready for review.
    Ready,
    Approve,
    /// A review that asks for changes; the typed text is its reason.
    RequestChanges,
    Merge(MergeMethod),
    /// Add the named label (the typed name) to the item.
    AddLabel,
    /// Take the named label off the item.
    RemoveLabel,
    /// Assign the named person (a login) to the item.
    AddAssignee,
    /// Take the named person off the item.
    RemoveAssignee,
    /// Ask the named person (a login) to review a pull request.
    RequestReviewer,
}

impl WriteOp {
    /// Whether the text of the operation is the name typed into the fields' box, not the comment.
    #[must_use]
    pub fn is_named(self) -> bool {
        matches!(
            self,
            WriteOp::AddLabel
                | WriteOp::RemoveLabel
                | WriteOp::AddAssignee
                | WriteOp::RemoveAssignee
                | WriteOp::RequestReviewer
        )
    }
}

/// Which controls the page shows. All `false` is the safe default: no account, no controls.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offers {
    pub comment: bool,
    pub close_reopen: bool,
    pub ready: bool,
    pub approve: bool,
    /// A review that asks for changes. GitHub only: GitLab has no such verdict.
    pub request_changes: bool,
    pub merge: bool,
    pub squash: bool,
    /// Every job of a finished run again (GitHub).
    pub rerun_all: bool,
    /// Labels can be added and taken off by name.
    pub edit_labels: bool,
    /// People can be assigned and unassigned by login.
    pub edit_assignees: bool,
    /// People can be asked for a review by login.
    pub request_reviewers: bool,
    /// A new issue can be written from the list.
    pub create_issue: bool,
    /// A new pull request can be written from the list.
    pub create_change: bool,
    /// The failed jobs of a finished run again (GitHub and GitLab).
    pub rerun_failed: bool,
    /// Stop a run that has not ended.
    pub cancel: bool,
    /// The pull request can be checked out into the folder of the repository on this computer. It
    /// needs no sign-in and no host flag: the place sets it from what the app says about its folder.
    pub checkout: bool,
}

impl Offers {
    /// What `forge`'s capability flags allow, for a page read through `source`. A page read with
    /// no sign-in, from the offline copy, or through a provider that has no writes offers nothing.
    #[must_use]
    pub fn of(forge: ForgeKind, source: &Source, provider_writes: bool) -> Offers {
        if !provider_writes || !matches!(source, Source::Live { .. }) {
            return Offers::default();
        }
        let caps = Capabilities::preset(forge);
        Offers {
            comment: caps.offers(Capability::IssuesWrite),
            close_reopen: caps.offers(Capability::IssuesWrite),
            ready: caps.offers(Capability::ChangesDraft),
            approve: caps.offers(Capability::Approve),
            request_changes: caps.offers(Capability::RequestChanges) && forge == ForgeKind::Github,
            merge: caps.offers(Capability::MergeMethods),
            squash: caps.offers(Capability::MergeMethods),
            // GitLab can only retry what failed; it has no "all jobs again".
            rerun_all: caps.offers(Capability::RunsRerun) && forge == ForgeKind::Github,
            edit_labels: caps.offers(Capability::Labels),
            edit_assignees: caps.offers(Capability::IssuesWrite),
            request_reviewers: caps.offers(Capability::RequestReviewers),
            create_issue: caps.offers(Capability::IssuesWrite),
            create_change: caps.offers(Capability::ChangesCreate),
            rerun_failed: caps.offers(Capability::RunsRerun),
            cancel: caps.offers(Capability::RunsCancel),
            checkout: false,
        }
    }

    /// Whether any control of an item's page shows.
    #[must_use]
    pub fn any(&self) -> bool {
        self.comment
            || self.close_reopen
            || self.ready
            || self.approve
            || self.request_changes
            || self.merge
            || self.squash
            || self.checkout
    }

    /// Whether any control of a run shows.
    #[must_use]
    pub fn any_run(&self) -> bool {
        self.rerun_all || self.rerun_failed || self.cancel
    }

    /// Whether the fields' box (labels, assignees, reviewers) shows for an item of `kind`.
    #[must_use]
    pub fn any_edit(&self, kind: ItemKind) -> bool {
        self.edit_labels || self.edit_assignees || (self.request_reviewers && kind == ItemKind::Change)
    }
}

/// One thing a person asks of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOp {
    /// Every job again.
    RerunAll,
    /// The failed jobs again.
    RerunFailed,
    /// Stop it.
    Cancel,
}

/// What to do and to which run.
#[derive(Debug, Clone)]
pub struct RunWrite {
    /// The runs, read again afterwards.
    pub actions: ActionsRequest,
    /// The run the change is about.
    pub run_id: String,
    pub op: RunOp,
}

/// Does `request.op` to the run through the provider's writes.
///
/// # Errors
///
/// [`ForgeError::Limit`] when the connection has no writes; the host's error otherwise.
pub fn perform_run(provider: &mut dyn Provider, request: &RunWrite) -> Result<(), ForgeError> {
    let repo = &request.actions.repo;
    let Some(writer) = provider.writer() else {
        return Err(ForgeError::Limit(String::from("this connection cannot change anything")));
    };
    match request.op {
        RunOp::RerunAll => writer.rerun(repo, &request.run_id, Rerun::All),
        RunOp::RerunFailed => writer.rerun(repo, &request.run_id, Rerun::Failed),
        RunOp::Cancel => writer.cancel_run(repo, &request.run_id),
    }
}

/// Does the change, then reads the runs again. A failure is on the page as its error.
#[must_use]
pub fn run_then_load(provider: &mut dyn Provider, request: &RunWrite) -> ActionsView {
    let outcome = perform_run(provider, request);
    let mut view = load_actions(provider, &request.actions);
    if let Err(error) = outcome {
        view.error = Some(error);
    }
    view
}

/// The buttons of the selected run: re-run, re-run the failed jobs, cancel. A button the host's
/// flags do not allow is not there, and a run in progress is cancelled, not re-run.
#[must_use]
pub fn run_dom(view: &ActionsView, bound: &Bound) -> Option<Dom> {
    let offers = &view.offers;
    let run = view
        .run
        .as_ref()
        .and_then(|id| view.runs.iter().find(|r| &r.id == id))
        .filter(|_| offers.any_run())?;
    let mut buttons: Vec<Dom> = Vec::new();
    if run.state.is_done() {
        if offers.rerun_all {
            buttons.push(button("azforge-run-rerun", ButtonType::Default, Action::RunOp(RunOp::RerunAll), bound));
        }
        let failed = matches!(run.state, CheckState::Failure | CheckState::TimedOut);
        if offers.rerun_failed && (failed || !offers.rerun_all) {
            buttons.push(button(
                "azforge-run-rerun-failed",
                ButtonType::Default,
                Action::RunOp(RunOp::RerunFailed),
                bound,
            ));
        }
    } else if offers.cancel {
        buttons.push(button("azforge-run-cancel", ButtonType::Default, Action::RunOp(RunOp::Cancel), bound));
    }
    if buttons.is_empty() {
        return None;
    }
    Some(pieces::flex_row("align-items: center; flex-wrap: wrap; margin-top: 8px;", buttons))
}

/// What to do and to which page.
#[derive(Debug, Clone)]
pub struct WriteRequest {
    /// The page, read again afterwards.
    pub page: PageRequest,
    pub op: WriteOp,
    /// The comment's text.
    pub text: String,
    /// The head commit the person looked at: a merge is refused when it moved.
    pub head: Option<String>,
}

/// Does `request.op` through the provider's writes.
///
/// # Errors
///
/// [`ForgeError::Limit`] when the connection has no writes or the text cannot be sent as it is
/// (too long, empty); the host's error otherwise.
pub fn perform(provider: &mut dyn Provider, request: &WriteRequest) -> Result<(), ForgeError> {
    let repo = &request.page.repo;
    let (kind, number) = (request.page.kind, request.page.number);
    // A label or an assignee is added to the list the host has now, not to the one the page showed.
    let current = match request.op {
        WriteOp::AddLabel | WriteOp::RemoveLabel | WriteOp::AddAssignee | WriteOp::RemoveAssignee => {
            Some(provider.item(repo, kind, number)?)
        }
        _ => None,
    };
    let Some(writer) = provider.writer() else {
        return Err(ForgeError::Limit(String::from("this connection cannot change anything")));
    };
    let state = |state| ItemEdit { state: Some(state), ..ItemEdit::default() };
    let name = request.text.trim().to_string();
    match request.op {
        WriteOp::Comment => writer.comment(repo, kind, number, &request.text).map(|_| ()),
        WriteOp::Close => writer.edit_item(repo, kind, number, &state(Openness::Closed)).map(|_| ()),
        WriteOp::Reopen => writer.edit_item(repo, kind, number, &state(Openness::Open)).map(|_| ()),
        WriteOp::Ready => writer.set_draft(repo, number, false),
        WriteOp::Approve => writer.submit_review(
            repo,
            number,
            &NewReview { verdict: ReviewState::Approved, body: String::new(), commit_sha: None, comments: Vec::new() },
        ),
        WriteOp::RequestChanges => writer.submit_review(
            repo,
            number,
            &NewReview {
                verdict: ReviewState::ChangesRequested,
                body: request.text.clone(),
                commit_sha: None,
                comments: Vec::new(),
            },
        ),
        WriteOp::AddLabel | WriteOp::RemoveLabel => {
            let mut labels: Vec<String> = current
                .as_ref()
                .map(|item| item.labels.iter().map(|l| l.name.clone()).collect())
                .unwrap_or_default();
            if request.op == WriteOp::AddLabel {
                if !labels.contains(&name) {
                    labels.push(name);
                }
            } else {
                labels.retain(|have| *have != name);
            }
            writer
                .edit_item(repo, kind, number, &ItemEdit { labels: Some(labels), ..ItemEdit::default() })
                .map(|_| ())
        }
        WriteOp::AddAssignee | WriteOp::RemoveAssignee => {
            let mut people: Vec<String> = current
                .as_ref()
                .map(|item| item.assignees.iter().map(|u| u.login.clone()).collect())
                .unwrap_or_default();
            if request.op == WriteOp::AddAssignee {
                if !people.contains(&name) {
                    people.push(name);
                }
            } else {
                people.retain(|have| *have != name);
            }
            writer
                .edit_item(repo, kind, number, &ItemEdit { assignees: Some(people), ..ItemEdit::default() })
                .map(|_| ())
        }
        WriteOp::RequestReviewer => writer.request_reviewers(repo, number, &[name]),
        WriteOp::Merge(method) => writer
            .merge(
                repo,
                number,
                &MergeRequest { method, expected_head: request.head.clone(), ..MergeRequest::default() },
            )
            .map(|_| ()),
    }
}

/// Does the write, then reads the page again. A failure is on the page as its error and the
/// comment's text is kept in [`PageView::draft`]; a success empties it.
#[must_use]
pub fn write_then_load(provider: &mut dyn Provider, request: &WriteRequest) -> PageView {
    let outcome = perform(provider, request);
    let mut view = load_page(provider, &request.page);
    match outcome {
        Ok(()) => {
            view.draft = String::new();
            view.name = String::new();
        }
        Err(error) => {
            // The text a person wrote stays where it was typed.
            let comment = matches!(request.op, WriteOp::Comment | WriteOp::RequestChanges);
            view.draft = if comment { request.text.clone() } else { String::new() };
            view.name = if request.op.is_named() { request.text.clone() } else { String::new() };
            view.error = Some(error);
        }
    }
    view
}

/// What the typed text of the comment field does: it goes to the app's handler as a typed secret,
/// like every other field.
pub(crate) extern "C" fn on_comment(mut data: RefAny, mut info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let keep = OnTextInputReturn { update: Update::DoNothing, valid: azul::widgets::TextInputValid::Yes };
    // The handler keeps the text and builds nothing: a new window would empty the field.
    let text = azul_forge::secret::Secret::new(state.get_text().as_str().to_string());
    let _ = Bound::send_typed(&mut data, &mut info, text);
    keep
}

pub(crate) fn button(label_key: &str, kind: ButtonType, action: Action, bound: &Bound) -> Dom {
    Button::with_type(AzString::from(t(label_key)), kind)
        .with_on_click(bound.data_for(action), on_click)
        .dom()
        .with_css("margin-right: 8px;")
}

/// The comment field and the buttons of an item, under its conversation. Empty when the page
/// offers nothing.
#[must_use]
pub fn write_dom(view: &PageView, bound: &Bound) -> Option<Dom> {
    let offers = &view.offers;
    let item = view.item.as_ref().filter(|_| offers.any())?;
    let mut rows: Vec<Dom> = Vec::new();
    if offers.comment {
        let field = TextArea::create()
            .with_text(view.draft.as_str())
            .with_placeholder(AzString::from(t("azforge-write-comment-placeholder")))
            .with_on_text_input(bound.typing_data(Field::Comment), on_comment as TextAreaOnTextInputCallbackType)
            .dom()
            .with_css("min-height: 90px; margin-bottom: 8px;");
        rows.push(field);
    }
    let mut buttons: Vec<Dom> = Vec::new();
    if offers.comment {
        buttons.push(button("azforge-write-comment", ButtonType::Primary, Action::Write(WriteOp::Comment), bound));
    }
    match (item.state, item.change.as_ref()) {
        (ItemState::Open, change) => {
            if let Some(change) = change {
                if change.draft && offers.ready {
                    buttons.push(button("azforge-write-ready", ButtonType::Default, Action::Write(WriteOp::Ready), bound));
                }
                if !change.draft && offers.approve {
                    buttons.push(button("azforge-write-approve", ButtonType::Default, Action::Write(WriteOp::Approve), bound));
                }
                if !change.draft && offers.request_changes {
                    buttons.push(button(
                        "azforge-write-request-changes",
                        ButtonType::Default,
                        Action::Write(WriteOp::RequestChanges),
                        bound,
                    ));
                }
                if !change.draft && offers.merge {
                    buttons.push(button(
                        "azforge-write-merge",
                        ButtonType::Default,
                        Action::Write(WriteOp::Merge(MergeMethod::Merge)),
                        bound,
                    ));
                }
                if !change.draft && offers.squash {
                    buttons.push(button(
                        "azforge-write-squash",
                        ButtonType::Default,
                        Action::Write(WriteOp::Merge(MergeMethod::Squash)),
                        bound,
                    ));
                }
            }
            if offers.close_reopen {
                buttons.push(button("azforge-write-close", ButtonType::Default, Action::Write(WriteOp::Close), bound));
            }
        }
        (ItemState::Closed, _) if offers.close_reopen => {
            buttons.push(button("azforge-write-reopen", ButtonType::Default, Action::Write(WriteOp::Reopen), bound));
        }
        _ => {}
    }
    if offers.checkout && item.change.is_some() {
        buttons.push(button("azforge-write-checkout", ButtonType::Default, Action::Checkout(item.number), bound));
    }
    if !buttons.is_empty() {
        rows.push(pieces::flex_row("align-items: center; flex-wrap: wrap;", buttons));
    }
    if rows.is_empty() {
        return None;
    }
    Some(
        Dom::create_div()
            .with_css(format!("{} padding: 12px 16px; margin: 12px 0px;", card_css()))
            .with_children(DomVec::from_vec(rows)),
    )
}

/// The box under the fields of an item: one name or login, and what to do with it (a label, an
/// assignee, a reviewer). A button the host's flags do not allow is not there.
#[must_use]
pub fn edit_dom(view: &PageView, bound: &Bound) -> Option<Dom> {
    let offers = &view.offers;
    view.item.as_ref().filter(|_| offers.any_edit(view.kind))?;
    let mut buttons: Vec<Dom> = Vec::new();
    if offers.edit_labels {
        buttons.push(button("azforge-edit-add-label", ButtonType::Default, Action::Write(WriteOp::AddLabel), bound));
        buttons.push(button("azforge-edit-remove-label", ButtonType::Default, Action::Write(WriteOp::RemoveLabel), bound));
    }
    if offers.edit_assignees {
        buttons.push(button("azforge-edit-assign", ButtonType::Default, Action::Write(WriteOp::AddAssignee), bound));
        buttons.push(button("azforge-edit-unassign", ButtonType::Default, Action::Write(WriteOp::RemoveAssignee), bound));
    }
    if offers.request_reviewers && view.kind == ItemKind::Change {
        buttons.push(button("azforge-edit-review", ButtonType::Default, Action::Write(WriteOp::RequestReviewer), bound));
    }
    Some(pieces::column(
        "margin-top: 18px;",
        vec![
            pieces::text(t("azforge-edit-heading")).with_css("font-weight: bold; font-size: 13px; display: block;"),
            bound
                .text_input_with(Field::Name, false, &t("azforge-edit-hint"), &view.name)
                .with_css("margin-top: 6px;"),
            pieces::flex_row("flex-wrap: wrap; margin-top: 8px;", buttons),
        ],
    ))
}

#[cfg(test)]
#[path = "write_ui_test.rs"]
mod write_ui_test;
