//! The database tables screen: whether the control database has every table and column the
//! servers and AzCtl write to, what is missing, and the button that creates it. Creating is safe
//! to repeat (only what is missing is added) and is planned first, so the confirm lists what
//! changes.

use azul::prelude::*;

use super::calls::SetupCall;
use super::{always, plan_call, screen_primary, state_note, status_doc, status_only, tables_status, SetupAct, SetupAction, SetupScreen};
use crate::l10n::{t_args, tr, Arg};
use crate::ui::{card_help, form_row, quiet, unable, vcol};
use crate::AzCtl;

/// The screen's id.
pub const ID: &str = "tables";

static ACTIONS: [SetupAction; 1] = [SetupAction {
    label: "setup schema-apply",
    words: "azctl-setup-job-schema-apply",
    secret: None,
    long: false,
}];

/// The database tables' screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: always, fetches: status_only, view, act, actions: &ACTIONS }
}

/// How many names a list shows before it says how many more there are.
const SHOWN: usize = 8;

/// `names` as one line: the first [`SHOWN`], then how many more.
#[must_use]
pub fn names_line(names: &[String]) -> String {
    let mut line = names.iter().take(SHOWN).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > SHOWN {
        line.push_str(&t_args("azctl-setup-tables-more", &[("n", Arg::from(names.len() - SHOWN))]));
    }
    line
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let doc = status_doc(s);
    let state = tables_status(doc);
    let mut body = vcol("min-width: 0px;", vec![state_note(&state)]);
    let reachable = doc.is_some_and(|d| d.control.reachable == Some(true));
    if let Some(d) = doc.filter(|_| reachable) {
        if !d.control.missing_tables.is_empty() {
            body.add_child(quiet(t_args(
                "azctl-setup-tables-missing",
                &[
                    ("n", Arg::from(d.control.missing_tables.len())),
                    ("names", Arg::from(names_line(&d.control.missing_tables))),
                ],
            )));
        }
        if !d.control.missing_columns.is_empty() {
            body.add_child(quiet(t_args(
                "azctl-setup-tables-columns",
                &[
                    ("n", Arg::from(d.control.missing_columns.len())),
                    ("names", Arg::from(names_line(&d.control.missing_columns))),
                ],
            )));
        }
    }
    let first = doc.is_some_and(|d| d.control.missing_tables.len() > 1);
    let label = if first { "azctl-setup-tables-create" } else { "azctl-setup-tables-update" };
    let go = if reachable {
        screen_primary(label, "setup-tables-apply", app, SetupAct::new(ID, "apply"))
    } else {
        unable(label, "azctl-setup-waits-control", "setup-tables-apply")
    };
    body.add_child(form_row(vec![go]));
    body.add_child(quiet(tr("azctl-setup-tables-safe")));
    col.add_child(card_help("azctl-setup-tables-card", "azctl-setup-tables-card-tip", Vec::new(), body));
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    if a.action == "apply" {
        plan_call(app, s, info, &SetupCall::SchemaApply { dry_run: true });
    }
}
