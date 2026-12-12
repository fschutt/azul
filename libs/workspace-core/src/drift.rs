//! The drift view: what a look at the server found, as rows the page shows.
//!
//! The server is the truth (the saved progress is only a hint). A row says one of four things for
//! one step: done and as wanted, not done, done but different, or "could not look". A difference
//! comes with the lines of what differs, and two buttons: "Put it back" does the step again, "Keep
//! it" takes the new value as the wanted one ([`Install::accept_drift`]). The app never fixes a
//! difference without a press.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::Install,
    stalwart_plan::{CheckReport, CheckState, StepId},
    words::{Outcome, Words},
};

/// What one row says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowState {
    /// Done and as wanted.
    Done,
    /// Done, but a difference the user chose to keep is the only one.
    Kept,
    /// Not done.
    Needed,
    /// Done, but different.
    Differs,
    /// The look failed: the reason.
    Unknown(Words),
}

/// A button of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    /// Do the step ("Apply this step").
    Apply,
    /// Do the step again so that the server is as wanted ("Put it back").
    PutBack,
    /// Take what the server has as the wanted state ("Keep it").
    Keep,
    /// Look again ("Check again").
    CheckAgain,
}

impl Action {
    /// The label of the button.
    #[must_use]
    pub fn words(self) -> Words {
        Words::new(match self {
            Action::Apply => "azworkspace-drift-action-apply",
            Action::PutBack => "azworkspace-drift-action-put-back",
            Action::Keep => "azworkspace-drift-action-keep",
            Action::CheckAgain => "azworkspace-drift-action-check-again",
        })
    }
}

/// One line of the view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub step: StepId,
    /// What the step does, in words.
    pub title: Words,
    pub state: RowState,
    /// One line for each difference, then one for each part that is not there.
    pub lines: Vec<Words>,
    /// The codes of the differences (what "Keep it" saves).
    pub codes: Vec<String>,
    pub actions: Vec<Action>,
}

impl Row {
    /// Nothing needs the user.
    #[must_use]
    pub fn is_good(&self) -> bool {
        matches!(self.state, RowState::Done | RowState::Kept)
    }
}

/// The rows for the answers of a look. A difference that is all kept is `Kept`; one new code makes
/// the row `Differs` again.
#[must_use]
pub fn drift_view(reports: &[(StepId, Outcome<CheckReport>)], install: &Install) -> Vec<Row> {
    reports.iter().map(|(step, outcome)| row_for(*step, outcome, install)).collect()
}

fn row_for(step: StepId, outcome: &Outcome<CheckReport>, install: &Install) -> Row {
    let title = step.words();
    let report = match outcome {
        Ok(report) => report,
        Err(words) => {
            return Row { step, title, state: RowState::Unknown(words.clone()), lines: Vec::new(), codes: Vec::new(), actions: vec![Action::CheckAgain] };
        }
    };
    let kept = install.accepted_for(step);
    let mut lines = report.drift_words();
    lines.extend(report.missing_words());
    let codes = report.drift.clone();
    let (state, actions) = match report.state {
        Some(CheckState::Unchanged) => (RowState::Done, Vec::new()),
        Some(CheckState::Needed) => (RowState::Needed, vec![Action::Apply]),
        Some(CheckState::Drift) if !codes.is_empty() && codes.iter().all(|code| kept.contains(code)) => (RowState::Kept, Vec::new()),
        Some(CheckState::Drift) => (RowState::Differs, vec![Action::PutBack, Action::Keep]),
        None => (RowState::Unknown(Words::new("azworkspace-check-no-answer").arg("step", step.name())), vec![Action::CheckAgain]),
    };
    Row { step, title, state, lines, codes, actions }
}

/// "Keep it" on a row: the differences it shows become the wanted state.
pub fn keep(install: &mut Install, row: &Row) {
    install.accept_drift(row.step, &row.codes);
}
