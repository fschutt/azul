//! The control database screen: where AzCtl and the servers keep their shared state. It shows
//! whether the environment is connected and the database answers, connects a database the
//! operator has (its address, and its access token as a secret), or makes a new one at Turso
//! through Turso's Platform API (the owner's choice: AzCtl does it, the operator only brings the
//! Platform API token), and keeps the Platform API's facts that let the system give each server a
//! short-lived access of its own, and the Workers' own access (their address and token in the
//! secrets store, which a database made here stores by itself). On the local environment the
//! stack is all of it: the screen shows where it stands, with nothing to type.

use azul::prelude::*;

use super::calls::SetupCall;
use super::{
    always, control_status, field, plan_call, refuse, screen_button, screen_primary, secret_field, secret_set,
    state_note, status_doc, status_only, stored_badge, submit_call, SetupAct, SetupAction, SetupScreen,
};
use crate::l10n::{t, t_args, tr, Arg};
use crate::ui::{badge, card_help, facts_dom, form_row, quiet, text, vcol, Tone};
use crate::AzCtl;

/// The screen's id: its sub-page and its fields' prefix.
pub const ID: &str = "control";

/// The Platform API's facts in the secrets store, for the servers' own tokens.
pub const PLATFORM: [&str; 3] = ["token-server.turso_api_token", "token-server.turso_org", "token-server.turso_database"];

/// The Workers' access to the control database in the secrets store: the token server's and the
/// watcher's address and token (what `secrets push` gives them).
pub const WORKERS: [&str; 4] =
    ["token-server.control_url", "token-server.control_token", "watcher.control_url", "watcher.control_token"];

static ACTIONS: [SetupAction; 3] = [
    SetupAction {
        label: "setup connect",
        words: "azctl-setup-job-connect",
        secret: Some("control.token"),
        long: false,
    },
    SetupAction {
        label: "setup turso-create",
        words: "azctl-setup-job-turso-create",
        secret: Some("control.api-token"),
        long: true,
    },
    SetupAction {
        label: "setup secrets-set",
        words: "azctl-setup-job-secrets-set",
        secret: Some("control.platform"),
        long: false,
    },
];

/// The control database's screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: always, fetches: status_only, view, act, actions: &ACTIONS }
}

/// A database name to start from: `azlin-<environment>`.
#[must_use]
pub fn suggested_database(env: &str) -> String {
    format!("azlin-{env}")
}

/// The Platform API's facts as the run stores them: a JSON object of the secrets' names and
/// values; why not when one is missing.
///
/// # Errors
/// A value left empty (the words say which are needed).
pub fn platform_values(token: &str, org: &str, database: &str) -> Result<String, String> {
    let values = [token.trim(), org.trim(), database.trim()];
    if values.iter().any(|v| v.is_empty()) {
        return Err(t("azctl-setup-control-platform-needs"));
    }
    let mut map = serde_json::Map::new();
    for (k, v) in PLATFORM.iter().zip(values) {
        map.insert((*k).to_string(), serde_json::Value::String(v.to_string()));
    }
    Ok(serde_json::Value::Object(map).to_string())
}

/// The Workers' access as the run stores it: a JSON object of the secrets' names and values,
/// the address and the token for both Workers; why not when one is missing or no address.
///
/// # Errors
/// An empty token, or an address that is no database's.
pub fn workers_values(url: &str, token: &str) -> Result<String, String> {
    let (url, token) = (url.trim(), token.trim());
    if !azctl::api::control_url_ok(url) {
        return Err(t("azctl-setup-control-bad-url"));
    }
    if token.is_empty() {
        return Err(t("azctl-setup-control-workers-needs"));
    }
    let mut map = serde_json::Map::new();
    for (k, v) in WORKERS.iter().zip([url, token, url, token]) {
        map.insert((*k).to_string(), serde_json::Value::String(v.to_string()));
    }
    Ok(serde_json::Value::Object(map).to_string())
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let doc = status_doc(s);
    let mut state = vcol("min-width: 0px;", Vec::new());
    if let Some(d) = doc {
        let answers = match d.control.reachable {
            Some(true) => badge(tr("azctl-word-yes"), Tone::Ok),
            Some(false) => badge(tr("azctl-word-no"), Tone::Bad),
            None => badge(tr("azctl-word-unknown"), Tone::Muted),
        };
        state.add_child(facts_dom(vec![
            ("azctl-setup-control-address", text(crate::ui::or_dash(d.control.url.as_deref()))),
            ("azctl-setup-control-has-token", stored_badge(d.control.token)),
            ("azctl-setup-control-answers", answers),
        ]));
    }
    state.add_child(state_note(&control_status(doc)));
    col.add_child(card_help(
        "azctl-setup-control-card",
        "azctl-setup-control-card-tip",
        vec![screen_button("azctl-setup-control-test", "setup-control-test", app, SetupAct::new(ID, "test"))],
        state,
    ));
    // the local environment's database and the Workers' access are the stack's own
    let local = super::sets_itself_up(s.env_or_dev());
    col.add_child(workers_card(s, app, local));
    if local {
        return;
    }

    col.add_child(card_help(
        "azctl-setup-control-connect",
        "azctl-setup-control-connect-tip",
        Vec::new(),
        vcol(
            "min-width: 0px;",
            vec![
                form_row(vec![
                    field(s, app, "control.url", "azctl-setup-control-url", "libsql://", 360.0),
                    secret_field(s, app, "control.token", "azctl-setup-control-token-field", 260.0),
                ]),
                form_row(vec![screen_primary(
                    "azctl-setup-control-connect-go",
                    "setup-control-connect",
                    app,
                    SetupAct::new(ID, "connect"),
                )]),
            ],
        ),
    ));

    let env = s.env_or_dev();
    col.add_child(card_help(
        "azctl-setup-control-make",
        "azctl-setup-control-make-tip",
        Vec::new(),
        vcol(
            "min-width: 0px;",
            vec![
                quiet(tr("azctl-setup-control-make-text")),
                form_row(vec![
                    secret_field(s, app, "control.api-token", "azctl-setup-control-api-token", 260.0),
                    field(s, app, "control.org", "azctl-setup-control-org", "", 180.0),
                ]),
                form_row(vec![
                    field(s, app, "control.database", "azctl-setup-control-database", &suggested_database(env), 200.0),
                    field(s, app, "control.group", "azctl-setup-control-group", "default", 140.0),
                ]),
                form_row(vec![screen_primary(
                    "azctl-setup-control-make-go",
                    "setup-control-make",
                    app,
                    SetupAct::new(ID, "make"),
                )]),
            ],
        ),
    ));

    // the servers' own access: what a database made here stores by itself
    let mut platform = vcol("min-width: 0px;", Vec::new());
    let stored = PLATFORM.iter().all(|k| secret_set(s, k) == Some(true));
    platform.add_child(form_row(vec![
        text(t("azctl-setup-control-platform-state")),
        stored_badge(stored),
    ]));
    platform.add_child(form_row(vec![
        secret_field(s, app, "control.p-token", "azctl-setup-control-api-token", 260.0),
        field(s, app, "control.p-org", "azctl-setup-control-org", "", 180.0),
        field(s, app, "control.p-database", "azctl-setup-control-database", &suggested_database(env), 200.0),
    ]));
    platform.add_child(form_row(vec![screen_button(
        "azctl-setup-control-platform-go",
        "setup-control-platform",
        app,
        SetupAct::new(ID, "platform"),
    )]));
    col.add_child(card_help("azctl-setup-control-platform", "azctl-setup-control-platform-tip", Vec::new(), platform));
}

/// The Workers' access: stored or not, and (not on the local environment, whose stack stores
/// it) the address and the token to store for both Workers.
fn workers_card(s: &AzCtl, app: &RefAny, local: bool) -> Dom {
    let stored = WORKERS.iter().all(|k| secret_set(s, k) == Some(true));
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(form_row(vec![text(t("azctl-setup-control-workers-state")), stored_badge(stored)]));
    if !local {
        body.add_child(form_row(vec![
            field(s, app, "control.w-url", "azctl-setup-control-url", "libsql://", 360.0),
            secret_field(s, app, "control.w-token", "azctl-setup-control-token-field", 260.0),
        ]));
        body.add_child(form_row(vec![screen_button(
            "azctl-setup-control-workers-go",
            "setup-control-workers",
            app,
            SetupAct::new(ID, "workers"),
        )]));
    }
    card_help("azctl-setup-control-workers", "azctl-setup-control-workers-tip", Vec::new(), body)
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    match a.action {
        "test" => super::fetch(app, s, info, super::status_fetch()),
        "connect" => {
            let url = s.setup.forms.get("control.url").trim().to_string();
            if !azctl::api::control_url_ok(&url) {
                refuse(s, &t("azctl-setup-control-bad-url"));
                return;
            }
            plan_call(app, s, info, &SetupCall::Connect { url, dry_run: true });
        }
        "make" => {
            let f = &s.setup.forms;
            let missing = |what: &str| t_args("azctl-form-missing", &[("what", Arg::from(t(what)))]);
            if f.get("control.api-token").trim().is_empty() {
                let why = missing("azctl-setup-control-api-token");
                refuse(s, &why);
                return;
            }
            let org = f.get("control.org").trim().to_string();
            if org.is_empty() {
                let why = missing("azctl-setup-control-org");
                refuse(s, &why);
                return;
            }
            let or = |v: &str, default: String| if v.trim().is_empty() { default } else { v.trim().to_string() };
            let database = or(f.get("control.database"), suggested_database(s.env_or_dev()));
            let group = or(f.get("control.group"), "default".to_string());
            plan_call(app, s, info, &SetupCall::TursoCreate { org, database, group, dry_run: true });
        }
        "workers" => {
            let f = &s.setup.forms;
            match workers_values(f.get("control.w-url"), f.get("control.w-token")) {
                Ok(json) => {
                    // the run takes the values as its secret, from the field the change names
                    s.setup.forms.set("control.platform", &json);
                    s.setup.forms.clear("control.w-token");
                    submit_call(app, s, info, &SetupCall::SecretsSet);
                }
                Err(why) => refuse(s, &why),
            }
        }
        "platform" => {
            let database = {
                let d = s.setup.forms.get("control.p-database");
                if d.trim().is_empty() { suggested_database(s.env_or_dev()) } else { d.to_string() }
            };
            let f = &s.setup.forms;
            match platform_values(f.get("control.p-token"), f.get("control.p-org"), &database) {
                Ok(json) => {
                    s.setup.forms.set("control.platform", &json);
                    s.setup.forms.clear("control.p-token");
                    submit_call(app, s, info, &SetupCall::SecretsSet);
                }
                Err(why) => refuse(s, &why),
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_control_tests.rs"]
mod tests;
