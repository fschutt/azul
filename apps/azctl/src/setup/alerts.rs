//! The alerts screen: where the alarm service tells the operator that something broke (a chat
//! channel, a second channel, a dead man's switch that notices when the alarm service itself goes
//! quiet), a test alert through them, and the silences: alerts that still open but tell nobody
//! for a while, each with what it matches, until when and why. The channels are secrets: stored
//! through the shared editor, never shown back. The alert types a silence can name come from the
//! library's rule table, so a type a newer version adds (the off-site copy's gaps) is offered
//! without a change here.

use azul::prelude::*;

use super::calls::SetupCall;
use super::{
    field, no_fetches, open_screen, pick, picked, refuse, screen_button, screen_primary, secret, secret_act, secret_row,
    secret_set, status_doc, step_help, step_title, submit_call, Opens, SecretField, SetupAct, SetupAction, SetupScreen,
    SetupStep, Shape, StepStatus,
};
use crate::l10n::{t, t_args, tr, Arg};
use crate::model::Body;
use crate::pages::{Fetch, Filters};
use crate::ui::{card_help, form_row, quiet, table, text, unable, vcol, Row};
use crate::AzCtl;

/// The screen's id.
pub const ID: &str = "alerts";

/// The slot of the silences in force (the Alerts page's too).
pub const SILENCES: &str = "silences";

static CHANNELS: [SecretField; 3] = [
    secret("watcher.discord_webhook", "azctl-setup-alert-chat", "azctl-setup-alert-chat-tip", true, false, Shape::Https),
    secret("watcher.alert_webhook", "azctl-setup-alert-second", "azctl-setup-alert-second-tip", true, false, Shape::Https),
    secret("watcher.healthchecks_ping", "azctl-setup-alert-deadman", "azctl-setup-alert-deadman-tip", true, false, Shape::Https),
];

static ACTIONS: [SetupAction; 3] = [
    SetupAction {
        label: "setup silence-add",
        words: "azctl-setup-job-silence-add",
        secret: None,
        long: false,
    },
    SetupAction {
        label: "setup silence-expire",
        words: "azctl-setup-job-silence-expire",
        secret: None,
        long: false,
    },
    SetupAction {
        label: "setup alert-test",
        words: "azctl-setup-job-alert-test",
        secret: None,
        long: false,
    },
];

/// How long a silence lasts: the choices, at most the 90 days a silence may last.
pub const DURATIONS: [(&str, &str); 7] = [
    ("2h", "azctl-setup-alert-for-2h"),
    ("1d", "azctl-setup-alert-for-1d"),
    ("3d", "azctl-setup-alert-for-3d"),
    ("7d", "azctl-setup-alert-for-7d"),
    ("14d", "azctl-setup-alert-for-14d"),
    ("30d", "azctl-setup-alert-for-30d"),
    ("90d", "azctl-setup-alert-for-90d"),
];

fn fetches(_f: &Filters) -> Vec<Fetch> {
    vec![Fetch::new(SILENCES, &["alerts", "silence", "list"])]
}

/// The alerts screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: super::always, fetches, view, act, actions: &ACTIONS }
}

/// The checklist's line: done once a channel reaches the operator.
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

/// The channel `key` of the screen.
#[must_use]
pub fn find(key: &str) -> Option<SecretField> {
    CHANNELS.iter().find(|x| x.key == key).copied()
}

/// The alerts' line from which channels are stored (`chat`, `second`, `deadman`).
#[must_use]
pub fn channels_status(chat: bool, second: bool, deadman: bool) -> StepStatus {
    match (chat || second, deadman) {
        (true, true) => StepStatus::done(t("azctl-setup-alert-done")),
        (true, false) => StepStatus::done(t("azctl-setup-alert-done-no-deadman")),
        (false, _) => StepStatus::to_do(t("azctl-setup-alert-todo")),
    }
}

fn status(s: &AzCtl) -> StepStatus {
    let Some(d) = status_doc(s) else { return StepStatus::unknown("") };
    if d.secrets.repo.is_none() {
        return StepStatus::waits(t("azctl-setup-waits-store"));
    }
    let set = |k: &str| secret_set(s, k) == Some(true);
    channels_status(set(CHANNELS[0].key), set(CHANNELS[1].key), set(CHANNELS[2].key))
}

/// An alert type in words: its own words when the resources hold them, else its name.
#[must_use]
pub fn class_words(class: &str) -> String {
    let key = format!("azctl-setup-alert-class-{class}");
    let words = t(&key);
    if words == key {
        class.to_string()
    } else {
        words
    }
}

/// What a silence can name: any alert, or one type of the library's rule table.
#[must_use]
pub fn what_choices() -> Vec<(String, String)> {
    let mut v = vec![(String::new(), t("azctl-setup-alert-any"))];
    v.extend(
        azctl::api::alert_rules()
            .into_iter()
            .filter(|r| r.class != "test")
            .map(|r| (r.class.clone(), class_words(&r.class))),
    );
    v
}

fn duration_choices() -> Vec<(String, String)> {
    DURATIONS.iter().map(|(v, w)| ((*v).to_string(), t(w))).collect()
}

/// A server's or a storage group's number as typed (`7`, `n7`, `b2`); none when it is blank;
/// why not when it is no number.
fn number(text: &str, prefix: char) -> Result<Option<i64>, ()> {
    let v = text.trim();
    if v.is_empty() {
        return Ok(None);
    }
    v.trim_start_matches(prefix).parse::<i64>().map(Some).map_err(|_| ())
}

/// The silence the form describes: what it matches (`alert=`, `node=`, `block=`), for how
/// long, why; why not when it matches nothing or a field does not check out.
///
/// # Errors
/// No match at all, a server or group that is no number, no reason.
pub fn silence_of(what: &str, node: &str, block: &str, duration: &str, why: &str) -> Result<SetupCall, String> {
    let mut matchers = Vec::new();
    if !what.trim().is_empty() {
        matchers.push(format!("alert={}", what.trim()));
    }
    match number(node, 'n') {
        Ok(Some(n)) => matchers.push(format!("node={n}")),
        Ok(None) => {}
        Err(()) => return Err(t("azctl-setup-alert-bad-server")),
    }
    match number(block, 'b') {
        Ok(Some(b)) => matchers.push(format!("block={b}")),
        Ok(None) => {}
        Err(()) => return Err(t("azctl-setup-alert-bad-group")),
    }
    if matchers.is_empty() {
        return Err(t("azctl-setup-alert-match-something"));
    }
    if why.trim().is_empty() {
        return Err(t_args("azctl-form-missing", &[("what", Arg::from(t("azctl-setup-alert-why")))]));
    }
    Ok(SetupCall::SilenceAdd {
        matchers,
        duration: duration.to_string(),
        reason: why.trim().to_string(),
    })
}

fn channels_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let rows = CHANNELS.iter().map(|x| secret_row(s, app, ID, x)).collect();
    let any = CHANNELS.iter().take(2).any(|x| secret_set(s, x.key) == Some(true));
    let test = if any {
        screen_button("azctl-setup-alert-test", "setup-alert-test", app, SetupAct::new(ID, "test"))
    } else {
        unable("azctl-setup-alert-test", "azctl-setup-alert-test-first", "setup-alert-test")
    };
    col.add_child(card_help(
        "azctl-setup-alert-channels",
        "azctl-setup-alert-channels-tip",
        vec![test],
        vcol(
            "min-width: 0px;",
            vec![
                table(
                    "setup-alert-channels",
                    &[("azctl-setup-col-channel", 34.0), ("azctl-setup-col-state", 16.0), ("", 50.0)],
                    rows,
                    app,
                ),
                quiet(tr("azctl-setup-alert-cloud-note")),
                form_row(vec![screen_button(
                    "azctl-setup-alert-to-cloud",
                    "setup-alert-to-cloud",
                    app,
                    SetupAct::with(ID, "open", "cloud"),
                )]),
            ],
        ),
    ));
}

fn silences_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    if let Some(f) = s.slots.get(SILENCES).and_then(|slot| slot.error.as_ref()) {
        body.add_child(crate::ui::error_banner(s, app, "azctl-alerts-silences-slot", "azctl-alerts-silences-slot", f));
    }
    match s.doc(SILENCES).map(|d| &d.body) {
        Some(Body::Silences(d)) if d.silences.is_empty() => body.add_child(quiet(tr("azctl-alerts-no-silences"))),
        Some(Body::Silences(d)) => {
            let rows = d
                .silences
                .iter()
                .map(|x| Row {
                    label: format!("silence {}", x.id),
                    cells: vec![
                        text(crate::alerts::silence_words(x)),
                        text(crate::format::utc(x.ends_at)),
                        text(x.reason.clone()),
                        screen_button(
                            "azctl-setup-alert-expire",
                            &format!("setup-alert-expire-{}", x.id),
                            app,
                            SetupAct::with(ID, "expire", x.id.to_string()),
                        ),
                    ],
                    pick: None,
                    picked: false,
                    values: Vec::new(),
                    menu: Vec::new(),
                })
                .collect();
            body.add_child(table(
                "setup-alert-silences",
                &[
                    ("azctl-setup-col-what", 32.0),
                    ("azctl-setup-alert-col-until", 22.0),
                    ("azctl-setup-alert-col-why", 32.0),
                    ("", 14.0),
                ],
                rows,
                app,
            ));
        }
        _ => body.add_child(crate::view::pending(s, SILENCES, "azctl-alerts-silences-slot")),
    }
    col.add_child(card_help("azctl-setup-alert-silences", "azctl-setup-alert-silences-tip", Vec::new(), body));

    let whats = what_choices();
    let durations = duration_choices();
    col.add_child(card_help(
        "azctl-setup-alert-add",
        "azctl-setup-alert-add-tip",
        Vec::new(),
        vcol(
            "min-width: 0px;",
            vec![
                form_row(vec![
                    pick(s, app, "alerts.what", "azctl-setup-alert-what", &whats, 260.0),
                    field(s, app, "alerts.node", "azctl-setup-alert-server", "7", 90.0),
                    field(s, app, "alerts.block", "azctl-setup-alert-group", "2", 90.0),
                    pick(s, app, "alerts.for", "azctl-setup-alert-for", &durations, 140.0),
                ]),
                form_row(vec![
                    field(s, app, "alerts.why", "azctl-setup-alert-why", "", 360.0),
                    screen_primary("azctl-setup-alert-add-go", "setup-alert-add", app, SetupAct::new(ID, "silence")),
                ]),
            ],
        ),
    ));
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    if status_doc(s).is_some_and(|d| d.secrets.repo.is_none()) {
        col.add_child(crate::ui::note(tr("azctl-setup-waits-store"), crate::ui::Tone::Warn));
    }
    channels_card(col, s, app);
    silences_card(col, s, app);
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    if secret_act(app, s, info, ID, a, find) {
        return;
    }
    match a.action {
        "test" => submit_call(app, s, info, &SetupCall::AlertTest),
        "expire" => {
            if let Ok(id) = a.arg.parse::<i64>() {
                submit_call(app, s, info, &SetupCall::SilenceExpire { id });
            }
        }
        "silence" => {
            let whats = what_choices();
            let durations = duration_choices();
            let f = &s.setup.forms;
            let call = silence_of(
                picked(s, "alerts.what", &whats),
                f.get("alerts.node"),
                f.get("alerts.block"),
                picked(s, "alerts.for", &durations),
                f.get("alerts.why"),
            );
            match call {
                Ok(call) => {
                    s.setup.forms.clear("alerts.why");
                    submit_call(app, s, info, &call);
                }
                Err(why) => refuse(s, &why),
            }
        }
        "open" => {
            let id = a.arg.clone();
            open_screen(app, s, info, &id);
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_alerts_tests.rs"]
mod tests;
