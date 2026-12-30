//! The field for the password of the local account, where the system has no dialog of its own to ask who sits at the computer
//! ([`crate::ws_person`]): on the page that signs in, and as a sheet over the workspace.

use azul::prelude::*;
use azul_appkit::pieces;
use azworkspace_core::{checks::Level, secret_stores::Zeroizing, words::Words};

use crate::{
    ws::{Field, Ws},
    ws_actions::{Act, Effect},
    ws_jobs::WsJob,
    ws_look::{self, button, controls, dot, first_secret_field, idle_button, plain, primary},
    ws_person::{PasswordField, SystemCheck},
};

/// The password as it is typed. It is zeroed when it goes, and it prints as `***`.
#[derive(Clone, Default)]
pub(crate) struct PasswordDraft(Zeroizing<String>);

impl PasswordDraft {
    pub(crate) fn of(text: &str) -> PasswordDraft {
        PasswordDraft(Zeroizing::new(text.to_string()))
    }

    pub(crate) fn text(&self) -> &str {
        &self.0
    }

    /// The password for whoever checks it.
    pub(crate) fn taken(self) -> Zeroizing<String> {
        self.0
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for PasswordDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.is_empty() { "PasswordDraft()" } else { "PasswordDraft(***)" })
    }
}

/// What the buttons beside the field do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PersonAct {
    Confirm,
    Cancel,
}

pub(crate) fn reduce(ws: &mut Ws, act: PersonAct, out: &mut Vec<Effect>) {
    match act {
        PersonAct::Confirm => {
            let typed = std::mem::take(&mut ws.drafts.local_password);
            let Some(system) = &ws.services.secrets.system else { return };
            if let Some(job) = SystemCheck::typed(system, typed.0) {
                out.push(Effect::Job(Box::new(WsJob::Password(Box::new(job)))));
            }
        }
        PersonAct::Cancel => ws.close_password(),
    }
}

impl Ws {
    /// The field for the password, when this window has to show it.
    pub(crate) fn password_field(&self) -> Option<PasswordField> {
        self.services.secrets.system.as_ref().and_then(|system| system.password_field())
    }

    /// The field goes, and what was typed. The work that waited hears that the person closed the question.
    pub(crate) fn close_password(&mut self) {
        self.drafts.local_password = PasswordDraft::default();
        if self.readable == Field::LocalPassword {
            self.readable = Field::None;
        }
        if let Some(system) = &self.services.secrets.system {
            system.close_field();
        }
    }

    /// What lies on top closes: the question who somebody is, else the sheet.
    pub(crate) fn close_top(&mut self) {
        if self.password_field().is_some() {
            self.close_password();
        } else {
            self.close_sheet();
        }
    }
}

/// The field and its buttons. `cancel`: what "Cancel" does here.
pub(crate) fn rows(ws: &Ws, app: &RefAny, field: PasswordField, cancel: Act) -> Vec<Dom> {
    let further = ws.services.secrets.system.as_ref().and_then(|system| system.further_question());
    let (name, placeholder) = if further.is_some() { ("azworkspace-person-more", "azworkspace-person-more") } else { ("azworkspace-person-password", "azworkspace-person-placeholder") };
    let mut rows = Vec::new();
    if let Some(question) = further {
        rows.push(plain(&ws_look::say(&Words::new("azworkspace-person-more-asked").arg("question", question))).with_id("workspace-person-more"));
    }
    rows.push(first_secret_field(app, Field::LocalPassword, ws.drafts.local_password.text(), name, placeholder, "workspace-person-password", "gap: 3px; align-items: stretch;"));
    let wrong = |text: &str| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&azul_appkit::l10n::t(text))]).with_id("workspace-person-wrong");
    let (label, id, confirm) = ("azworkspace-person-confirm", "workspace-person-confirm", Act::Person(PersonAct::Confirm));
    let confirm = match field {
        PasswordField::Waits | PasswordField::WaitsForMore => primary(app, label, id, confirm),
        PasswordField::WasWrong => {
            rows.push(wrong("azworkspace-person-wrong"));
            primary(app, label, id, confirm)
        }
        PasswordField::OneWasWrong => {
            rows.push(wrong("azworkspace-person-one-wrong"));
            primary(app, label, id, confirm)
        }
        PasswordField::Checks => idle_button(app, label, id, confirm, "azworkspace-forget-checking"),
    };
    rows.push(controls(vec![confirm, button(app, "azworkspace-cancel", "workspace-login-cancel", cancel)]).with_id("workspace-login-buttons"));
    rows
}

/// The title (a key) and the content of the sheet over the workspace.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, field: PasswordField) -> (&'static str, Dom) {
    ("azworkspace-person-title", pieces::column("gap: 12px; padding: 4px 4px 12px 4px; min-width: 0px;", rows(ws, app, field, Act::Person(PersonAct::Cancel))))
}
