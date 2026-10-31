//! The cluster-map key screen: the key that signs every cluster map and price list, which the
//! servers accept only when it signed them. It shows whether this computer holds the key and
//! whether the control database knows it (both read from public halves, nothing unlocked), makes
//! the first one, and replaces it. Making or replacing it signs, so the computer asks its owner
//! to confirm once (Touch ID on a Mac); the key then stays unlocked for five minutes.

use azul::prelude::*;

use super::calls::SetupCall;
use super::{
    no_fetches, plan_call, screen_button, screen_primary, state_note, status_doc, step_help, step_title, Opens,
    SetupAct, SetupAction, SetupScreen, SetupStep, StepStatus,
};
use crate::l10n::{t, t_args, tr, Arg};
use crate::pages::{Fetch, Filters};
use crate::ui::{card_help, facts_words, form_row, quiet, vcol};
use crate::AzCtl;

/// The screen's id.
pub const ID: &str = "map-key";

static ACTIONS: [SetupAction; 2] = [
    SetupAction {
        label: "setup map-key-init",
        words: "azctl-setup-job-map-key-init",
        secret: None,
        long: false,
    },
    SetupAction {
        label: "setup map-key-rotate",
        words: "azctl-setup-job-map-key-rotate",
        secret: None,
        long: false,
    },
];

fn fetches(_f: &Filters) -> Vec<Fetch> {
    vec![Fetch::new(crate::setup::MAP_KEY, &["map", "show"])]
}

/// The cluster-map key's screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: super::always, fetches, view, act, actions: &ACTIONS }
}

/// The checklist's line.
#[must_use]
pub fn step() -> SetupStep {
    SetupStep {
        id: ID,
        title: step_title(ID),
        help: step_help(ID),
        required: true,
        opens: Opens::Screen(ID),
        fetches: no_fetches,
        status,
    }
}

/// Where the key stands, from this computer's generation (`here`) and the database's newest
/// (`db`); `reachable`: the database answered.
#[must_use]
pub fn key_status(here: Option<u32>, db: Option<u32>, same: Option<bool>, reachable: bool) -> StepStatus {
    match (here, db) {
        // the database's generation with another public half: not this computer's key
        // (TESTREVIEW27 setup_mapkey_tests.rs:34)
        (Some(h), Some(d)) if h == d && same == Some(false) => {
            StepStatus::to_do(t("azctl-setup-mapkey-not-in-db"))
        }
        (Some(h), Some(d)) if h == d => StepStatus::done(t_args("azctl-setup-mapkey-done", &[("gen", Arg::from(h))])),
        // a generation the database does not vouch for: the servers do not trust it (K3-5)
        (Some(h), Some(d)) if h > d => StepStatus::to_do(t("azctl-setup-mapkey-not-in-db")),
        (Some(h), Some(d)) => StepStatus::to_do(t_args(
            "azctl-setup-mapkey-older",
            &[("gen", Arg::from(h)), ("db", Arg::from(d))],
        )),
        (None, Some(d)) => StepStatus::to_do(t_args("azctl-setup-mapkey-elsewhere", &[("db", Arg::from(d))])),
        (Some(_), None) if reachable => StepStatus::to_do(t("azctl-setup-mapkey-not-in-db")),
        (None, None) if reachable => StepStatus::to_do(t("azctl-setup-mapkey-none")),
        _ => StepStatus::waits(t("azctl-setup-waits-control")),
    }
}

fn status(s: &AzCtl) -> StepStatus {
    match status_doc(s) {
        Some(d) => key_status(
            d.keys.map_key,
            d.keys.map_key_db,
            d.keys.map_key_same,
            d.control.reachable == Some(true),
        ),
        None => StepStatus::unknown(""),
    }
}

/// The cluster whose published map a new key signs again: the map's, when there is one.
fn cluster(s: &AzCtl) -> String {
    crate::servers::map_doc_at(s, crate::setup::MAP_KEY)
        .map(|d| d.cluster.clone())
        .unwrap_or_default()
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let Some(d) = status_doc(s) else {
        col.add_child(crate::view::pending(s, super::STATUS_KEY, "azctl-setup-status-slot"));
        return;
    };
    let gen = |g: Option<u32>| g.map_or_else(|| t("azctl-word-none"), |g| g.to_string());
    let st = status(s);
    let mut body = vcol(
        "min-width: 0px;",
        vec![
            facts_words(vec![
                (t("azctl-setup-mapkey-here"), gen(d.keys.map_key)),
                (t("azctl-setup-mapkey-db"), gen(d.keys.map_key_db)),
            ]),
            state_note(&st),
            quiet(tr("azctl-setup-mapkey-confirm")),
        ],
    );
    let reachable = d.control.reachable == Some(true);
    let needs_init = d.keys.map_key.is_none() || d.keys.map_key_db.is_none();
    let made_elsewhere = d.keys.map_key.is_none() && d.keys.map_key_db.is_some();
    if reachable && needs_init && !made_elsewhere {
        body.add_child(form_row(vec![screen_primary(
            "azctl-setup-mapkey-make",
            "setup-mapkey-make",
            app,
            SetupAct::new(ID, "make"),
        )]));
    }
    col.add_child(card_help("azctl-setup-mapkey-card", "azctl-setup-mapkey-card-tip", Vec::new(), body));
    if reachable && d.keys.map_key.is_some() && !needs_init {
        col.add_child(card_help(
            "azctl-setup-mapkey-replace",
            "azctl-setup-mapkey-replace-tip",
            Vec::new(),
            vcol(
                "min-width: 0px;",
                vec![
                    quiet(tr("azctl-setup-mapkey-replace-text")),
                    form_row(vec![screen_button(
                        "azctl-setup-mapkey-replace-go",
                        "setup-mapkey-replace",
                        app,
                        SetupAct::new(ID, "replace"),
                    )]),
                ],
            ),
        ));
    }
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    match a.action {
        "make" => plan_call(app, s, info, &SetupCall::MapKeyInit { dry_run: true }),
        "replace" => {
            let cluster = cluster(s);
            plan_call(app, s, info, &SetupCall::MapKeyRotate { cluster, dry_run: true });
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_mapkey_tests.rs"]
mod tests;
