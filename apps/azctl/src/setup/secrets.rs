//! The passwords and keys screen: the secrets the system needs from other services, grouped by
//! what they are for (the DNS provider and cloud services, the off-site copy, and the server
//! provider's API once that provider is configured). Each shows only whether it is stored; Change
//! opens a field for a new value, which goes straight into the secrets store, encrypted, and is
//! never shown back. The alert channels, the servers' database access and the payment keys have
//! screens of their own.

use azul::prelude::*;

use super::calls::{body, SetupBody, SetupCall};
use super::{
    no_fetches, open_screen, screen_button, secret, secret_act, secret_row, secret_set, status_doc, status_fetch,
    step_help, step_title, Opens, Secret, SetupAct, SetupAction, SetupScreen, SetupStep, Shape, StepStatus,
    SECRET_VALUE,
};
use crate::l10n::{t, t_args, tr, Arg};
use crate::pages::{Fetch, Filters};
use crate::ui::{card_help, form_row, quiet, table};
use crate::AzCtl;

/// The slot of the secrets store's files.
pub const LIST_KEY: &str = "setup-secrets-list";

fn fetches(_f: &Filters) -> Vec<Fetch> {
    vec![status_fetch(), Fetch { key: LIST_KEY.to_string(), args: SetupCall::SecretsList.args() }]
}

/// When the file `file` (`cloudflare`) of `env`'s folder in the store last changed; none for a
/// file no commit holds yet, or one the list does not have.
#[must_use]
pub fn changed_at(list: &azctl::api::SecretsListDoc, env: &str, file: &str) -> Option<i64> {
    let name = format!("{file}.yaml.age");
    list.files
        .iter()
        .find(|f| f.env == env && std::path::Path::new(&f.path).file_name().is_some_and(|n| n.to_string_lossy() == name))
        .and_then(|f| f.changed_at)
}

/// The store's files, when they were read.
fn list(s: &AzCtl) -> Option<&azctl::api::SecretsListDoc> {
    match body(s, LIST_KEY)? {
        SetupBody::SecretsList(l) => Some(l),
        _ => None,
    }
}

/// The screen's id.
pub const ID: &str = "secrets";

static ACTIONS: [SetupAction; 1] = [SetupAction {
    label: "setup secret-set",
    words: "azctl-setup-job-secret-set",
    secret: Some(SECRET_VALUE),
    long: false,
}];

/// The secrets of one service.
pub struct Group {
    pub id: &'static str,
    pub title: &'static str,
    pub tip: &'static str,
    /// Whether the environment uses the service (a provider's group shows only then).
    pub shown: fn(&AzCtl) -> bool,
    pub secrets: &'static [Secret],
}

static DNS: [Secret; 3] = [
    secret("cloudflare.token", "azctl-setup-secret-cf-token", "azctl-setup-secret-cf-token-tip", true, true, Shape::Text),
    secret("cloudflare.zone_id", "azctl-setup-secret-cf-zone", "azctl-setup-secret-cf-zone-tip", false, true, Shape::Text),
    secret("cloudflare.account_id", "azctl-setup-secret-cf-account", "azctl-setup-secret-cf-account-tip", false, true, Shape::Text),
];

static OFFSITE: [Secret; 3] = [
    secret("offsite.url", "azctl-setup-secret-offsite-url", "azctl-setup-secret-offsite-url-tip", false, true, Shape::Https),
    secret("offsite.user", "azctl-setup-secret-offsite-user", "azctl-setup-secret-offsite-user-tip", false, true, Shape::Text),
    secret("offsite.password", "azctl-setup-secret-offsite-password", "azctl-setup-secret-offsite-password-tip", true, true, Shape::Text),
];

static SERVERS: [Secret; 4] = [
    secret("hetzner.robot_user", "azctl-setup-secret-robot-user", "azctl-setup-secret-robot-user-tip", false, true, Shape::Text),
    secret("hetzner.robot_password", "azctl-setup-secret-robot-password", "azctl-setup-secret-robot-password-tip", true, true, Shape::Text),
    secret("hetzner.cloud_token", "azctl-setup-secret-cloud-token", "azctl-setup-secret-cloud-token-tip", true, false, Shape::Text),
    secret("hetzner.dns_token", "azctl-setup-secret-dns-token", "azctl-setup-secret-dns-token-tip", true, false, Shape::Text),
];

/// The server provider's group: shown once the provider is configured for the environment (its
/// project is set) or one of its secrets is stored already.
fn provider_used(s: &AzCtl) -> bool {
    s.filters.providers || SERVERS.iter().any(|x| secret_set(s, x.key) == Some(true))
}

/// The DNS provider and cloud services are a real environment's: the local one uses none.
fn real_env(s: &AzCtl) -> bool {
    !super::sets_itself_up(s.env_or_dev())
}

/// The groups, in the screen's order.
#[must_use]
pub fn groups() -> [Group; 3] {
    [
        Group {
            id: "dns",
            title: "azctl-setup-secrets-dns",
            tip: "azctl-setup-secrets-dns-tip",
            shown: real_env,
            secrets: &DNS,
        },
        Group {
            id: "offsite",
            title: "azctl-setup-secrets-offsite",
            tip: "azctl-setup-secrets-offsite-tip",
            shown: super::always,
            secrets: &OFFSITE,
        },
        Group {
            id: "servers",
            title: "azctl-setup-secrets-servers",
            tip: "azctl-setup-secrets-servers-tip",
            shown: provider_used,
            secrets: &SERVERS,
        },
    ]
}

/// The secret `key` of the screen.
#[must_use]
pub fn find(key: &str) -> Option<Secret> {
    groups().iter().flat_map(|g| g.secrets.iter()).find(|x| x.key == key).copied()
}

/// The secrets screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: super::always, fetches, view, act, actions: &ACTIONS }
}

/// The checklist's line: done when every required secret of every group the environment uses is
/// stored.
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

/// The required secrets not stored yet, by their names on screen; none before the status came.
fn missing(s: &AzCtl) -> Option<Vec<String>> {
    status_doc(s)?;
    Some(
        groups()
            .iter()
            .filter(|g| (g.shown)(s))
            .flat_map(|g| g.secrets.iter())
            .filter(|x| x.required && secret_set(s, x.key) != Some(true))
            .map(|x| t(x.label))
            .collect(),
    )
}

fn status(s: &AzCtl) -> StepStatus {
    let Some(d) = status_doc(s) else { return StepStatus::unknown("") };
    if d.secrets.repo.is_none() {
        return StepStatus::waits(t("azctl-setup-waits-store"));
    }
    match missing(s) {
        Some(m) if m.is_empty() => StepStatus::done(t("azctl-setup-secrets-done")),
        Some(m) => StepStatus::to_do(t_args("azctl-setup-secrets-todo", &[("names", Arg::from(m.join(", ")))])),
        None => StepStatus::unknown(""),
    }
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    col.add_child(quiet(tr("azctl-setup-secrets-text")));
    if status_doc(s).is_some_and(|d| d.secrets.repo.is_none()) {
        col.add_child(crate::ui::note(tr("azctl-setup-waits-store"), crate::ui::Tone::Warn));
    }
    // the store's history: when each file changed, or plainly why that cannot be told
    let files = list(s);
    if let Some(why) = files.and_then(|l| l.history_error.as_deref()) {
        col.add_child(crate::ui::note(
            t_args("azctl-setup-secrets-history", &[("why", Arg::from(crate::model::without_commands(why)))]),
            crate::ui::Tone::Muted,
        ));
    }
    let env = s.env_or_dev().to_string();
    for g in groups().iter().filter(|g| (g.shown)(s)) {
        let rows = g.secrets.iter().map(|x| secret_row(s, app, ID, x)).collect();
        let file = g.secrets.first().and_then(|x| x.key.split_once('.')).map_or("", |(f, _)| f);
        let head = files
            .and_then(|l| changed_at(l, &env, file))
            .map(|at| {
                vec![quiet(t_args(
                    "azctl-setup-secrets-changed",
                    &[("day", Arg::from(crate::format::utc_date(at)))],
                ))]
            })
            .unwrap_or_default();
        col.add_child(card_help(
            g.title,
            g.tip,
            head,
            table(
                &format!("setup-secrets-{}", g.id),
                &[("azctl-setup-col-secret", 34.0), ("azctl-setup-col-state", 16.0), ("", 50.0)],
                rows,
                app,
            ),
        ));
    }
    col.add_child(card_help(
        "azctl-setup-secrets-elsewhere",
        "azctl-setup-secrets-elsewhere-tip",
        Vec::new(),
        form_row(vec![
            screen_button("azctl-setup-secrets-to-control", "setup-secrets-to-control", app, SetupAct::with(ID, "open", "control")),
            screen_button("azctl-setup-secrets-to-alerts", "setup-secrets-to-alerts", app, SetupAct::with(ID, "open", "alerts")),
            screen_button("azctl-setup-secrets-to-payments", "setup-secrets-to-payments", app, SetupAct::with(ID, "open", "payments")),
        ]),
    ));
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    if secret_act(app, s, info, ID, a, find) {
        return;
    }
    if a.action == "open" {
        let id = a.arg.clone();
        open_screen(app, s, info, &id);
    }
}

#[cfg(test)]
#[path = "../tests/setup_secrets_tests.rs"]
mod tests;
