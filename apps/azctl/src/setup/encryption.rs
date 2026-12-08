//! The encryption screen: everything that must only ever be stored encrypted, each checked by
//! the azctl library (`setup_encryption`): the secrets store and its files, this computer's key
//! store, the control database's token and the master key, what the servers get sealed (their
//! database access, their storage keys, the temporary access keys of the coming month), the
//! off-site copy, the database's backups, and the customers' files, encrypted on their devices
//! by design. Each line says what it found and, when something is open, where it is fixed.

use azul::prelude::*;

use super::calls::{body, SetupBody, SetupCall};
use super::{open_screen, screen_button, step_help, step_title, Opens, SetupAct, SetupScreen, SetupStep, StepStatus};
use crate::l10n::{t, t_args, tr, Arg};
use crate::pages::{Fetch, Filters, Page};
use crate::ui::{badge, card_help, quiet, table, text, tip_words, vcol, Row, Tone};
use crate::AzCtl;
use azctl::api::{EncryptionCheck, Seal};

/// The screen's id.
pub const ID: &str = "encryption";

/// The slot of the encryption checks.
pub const KEY: &str = "setup-encryption";

/// The encryption checks' fetch.
#[must_use]
pub fn encryption_fetch() -> Fetch {
    Fetch {
        key: KEY.to_string(),
        args: SetupCall::Encryption.args(),
    }
}

fn fetches(_f: &Filters) -> Vec<Fetch> {
    vec![encryption_fetch()]
}

/// The encryption screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: super::always, fetches, view, act, actions: &[] }
}

/// The checklist's line: done when nothing is open.
#[must_use]
pub fn step() -> SetupStep {
    SetupStep {
        id: ID,
        title: step_title(ID),
        help: step_help(ID),
        required: true,
        opens: Opens::Screen(ID),
        fetches,
        status,
    }
}

/// What one check is called, what it means when it holds and when not, and where it is fixed.
pub struct Words {
    pub title: &'static str,
    pub tip: &'static str,
    pub ok: &'static str,
    pub open: &'static str,
    /// The screen of this page (or another page) that fixes it.
    pub fix: Option<Opens>,
}

/// The words of the check `id`; none for a check this version does not know.
#[must_use]
pub fn words(id: &str) -> Option<Words> {
    let w = |title, tip, ok, open, fix| Some(Words { title, tip, ok, open, fix });
    match id {
        "secrets-store" => w(
            "azctl-setup-enc-store",
            "azctl-setup-enc-store-tip",
            "azctl-setup-enc-store-ok",
            "azctl-setup-enc-store-open",
            Some(Opens::Screen("store")),
        ),
        "key-store" => w(
            "azctl-setup-enc-keystore",
            "azctl-setup-enc-keystore-tip",
            "azctl-setup-enc-keystore-ok",
            "azctl-setup-enc-keystore-ok",
            None,
        ),
        "control-token" => w(
            "azctl-setup-enc-token",
            "azctl-setup-enc-token-tip",
            "azctl-setup-enc-token-ok",
            "azctl-setup-enc-token-open",
            Some(Opens::Screen("control")),
        ),
        "token-master" => w(
            "azctl-setup-enc-master",
            "azctl-setup-enc-master-tip",
            "azctl-setup-enc-master-ok",
            "azctl-setup-enc-master-open",
            Some(Opens::Screen("control")),
        ),
        "node-tokens" => w(
            "azctl-setup-enc-node-tokens",
            "azctl-setup-enc-node-tokens-tip",
            "azctl-setup-enc-node-tokens-ok",
            "azctl-setup-enc-node-tokens-open",
            Some(Opens::Page(Page::Keys, crate::pages::place::KEYS_TOKENS)),
        ),
        "block-keys" => w(
            "azctl-setup-enc-block-keys",
            "azctl-setup-enc-block-keys-tip",
            "azctl-setup-enc-block-keys-ok",
            "azctl-setup-enc-block-keys-open",
            Some(Opens::Page(Page::Keys, crate::pages::place::KEYS_KEYS)),
        ),
        "block-secrets" => w(
            "azctl-setup-enc-block-secrets",
            "azctl-setup-enc-block-secrets-tip",
            "azctl-setup-enc-block-secrets-ok",
            "azctl-setup-enc-block-secrets-open",
            Some(Opens::Page(Page::Keys, crate::pages::place::KEYS_KEYS)),
        ),
        "offsite" => w(
            "azctl-setup-enc-offsite",
            "azctl-setup-enc-offsite-tip",
            "azctl-setup-enc-offsite-ok",
            "azctl-setup-enc-offsite-open",
            Some(Opens::Screen("secrets")),
        ),
        "backups" => w(
            "azctl-setup-enc-backups",
            "azctl-setup-enc-backups-tip",
            "azctl-setup-enc-backups-ok",
            "azctl-setup-enc-backups-open",
            Some(Opens::Screen("store")),
        ),
        "client" => w(
            "azctl-setup-enc-client",
            "azctl-setup-enc-client-tip",
            "azctl-setup-enc-client-ok",
            "azctl-setup-enc-client-ok",
            None,
        ),
        _ => None,
    }
}

/// The checks, when they were read.
#[must_use]
pub fn checks(s: &AzCtl) -> Option<&[EncryptionCheck]> {
    match body(s, KEY)? {
        SetupBody::Encryption(d) => Some(&d.checks),
        _ => None,
    }
}

/// Where the checks stand together: done when none is open; open names what is.
#[must_use]
pub fn summary(checks: &[EncryptionCheck]) -> StepStatus {
    let open: Vec<String> = checks
        .iter()
        .filter(|c| c.state == Seal::Open)
        .map(|c| words(&c.id).map_or_else(|| c.id.clone(), |w| t(w.title)))
        .collect();
    if !open.is_empty() {
        return StepStatus::to_do(t_args("azctl-setup-enc-todo", &[("names", Arg::from(open.join(", ")))]));
    }
    // K5: no check at all verifies nothing ("everything encrypted" for an empty list)
    if checks.is_empty() || checks.iter().any(|c| c.state == Seal::Unknown) {
        return StepStatus::unknown(t("azctl-setup-enc-unknown"));
    }
    StepStatus::done(t("azctl-setup-enc-done"))
}

fn status(s: &AzCtl) -> StepStatus {
    match checks(s) {
        Some(c) => summary(c),
        None => StepStatus::unknown(""),
    }
}

/// A check's state as a badge.
fn seal_badge(state: Seal) -> Dom {
    match state {
        Seal::Encrypted => badge(tr("azctl-setup-enc-state-yes"), Tone::Ok),
        Seal::ByDesign => badge(tr("azctl-setup-enc-state-design"), Tone::Ok),
        Seal::Open => badge(tr("azctl-setup-enc-state-no"), Tone::Bad),
        Seal::NoneYet => badge(tr("azctl-setup-enc-state-none"), Tone::Muted),
        Seal::Unknown => badge(tr("azctl-setup-enc-state-unknown"), Tone::Muted),
    }
}

/// What a check found, in words: its count when it counts.
#[must_use]
pub fn found(c: &EncryptionCheck) -> String {
    found_on(c, false)
}

/// [`found`] on the local environment (`local`) or a real one: the local environment's database
/// token and its servers' database access are sealed by design (its database takes tokens from
/// the stack's own seed, its servers get none), and say so.
#[must_use]
pub fn found_on(c: &EncryptionCheck, local: bool) -> String {
    let Some(w) = words(&c.id) else { return String::new() };
    let key = match c.state {
        Seal::ByDesign if local && matches!(c.id.as_str(), "control-token" | "node-tokens") => {
            "azctl-setup-enc-local"
        }
        Seal::Encrypted | Seal::ByDesign => w.ok,
        Seal::Open => w.open,
        Seal::NoneYet => "azctl-setup-enc-none-yet",
        Seal::Unknown => "azctl-setup-enc-unknown",
    };
    let line = t(key);
    if c.of > 0 {
        format!(
            "{line} {}",
            t_args("azctl-setup-enc-count", &[("have", Arg::from(c.have)), ("of", Arg::from(c.of))])
        )
    } else {
        line
    }
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", vec![quiet(tr("azctl-setup-enc-text"))]);
    if let Some(f) = s.slots.get(KEY).and_then(|slot| slot.error.as_ref()) {
        body.add_child(crate::ui::error_banner(s, app, "azctl-setup-enc-slot", "azctl-setup-enc-slot", f));
    }
    let local = super::sets_itself_up(s.env_or_dev());
    match checks(s) {
        Some(checks) => {
            body.add_child(super::state_note(&summary(checks)));
            let rows = checks
                .iter()
                .map(|c| {
                    let w = words(&c.id);
                    let name = w.as_ref().map_or_else(|| c.id.clone(), |w| t(w.title));
                    let tip = w.as_ref().map_or_else(String::new, |w| t(w.tip));
                    let fix = match (c.state, w.as_ref().and_then(|w| w.fix)) {
                        (Seal::Open, Some(_)) => screen_button(
                            "azctl-setup-enc-fix",
                            &format!("setup-enc-fix-{}", c.id),
                            app,
                            SetupAct::with(ID, "fix", c.id.clone()),
                        ),
                        _ => text(""),
                    };
                    Row {
                        label: format!("{} {:?}", c.id, c.state),
                        cells: vec![seal_badge(c.state), tip_words(text(name), tip), quiet(found_on(c, local)), fix],
                        pick: None,
                        picked: false,
                        values: Vec::new(),
                        menu: Vec::new(),
                    }
                })
                .collect();
            body.add_child(table(
                "setup-encryption",
                &[("", 16.0), ("azctl-setup-col-what", 26.0), ("azctl-setup-col-found", 44.0), ("", 14.0)],
                rows,
                app,
            ));
        }
        None => body.add_child(crate::view::pending(s, KEY, "azctl-setup-enc-slot")),
    }
    col.add_child(card_help(
        "azctl-setup-enc-card",
        "azctl-setup-enc-card-tip",
        vec![screen_button("azctl-setup-enc-again", "setup-enc-again", app, SetupAct::new(ID, "again"))],
        body,
    ));
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    match a.action {
        "again" => super::fetch(app, s, info, encryption_fetch()),
        "fix" => match words(&a.arg).and_then(|w| w.fix) {
            Some(Opens::Screen(id)) => open_screen(app, s, info, id),
            Some(Opens::Page(p, i)) => {
                s.filters.set_section(p, i);
                crate::show_page(app, s, info, p);
            }
            None => {}
        },
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_encryption_tests.rs"]
mod tests;
