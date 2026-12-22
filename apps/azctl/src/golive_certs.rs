//! Go-live > Certificates: every server gets a certificate of its own, ordered and renewed by the
//! token server. The operator names a challenge zone (a DNS zone only the token server writes
//! into, with a token that may write nothing else), creates the records this screen lists at the
//! DNS provider (each with a copy button, checked over DNS: green when it is there), and switches
//! the renewal on once every record and key is in place.

use azctl::api::{CertCheckRow, CertRecordKind, CertSetupDoc, CertState};
use azul::prelude::*;

use crate::golive::{self, field, secret_field, Call, GAct, GField, Plan, Reply, StepStatus};
use crate::l10n::{t, t_args, tr, Arg};
use crate::ui::{badge, card_help, form_row, hrow, info, note, quiet, unable, vcol, Tone};
use crate::AzCtl;

/// The secrets store's key of the challenge zone's token.
pub const ZONE_TOKEN_KEY: &str = "token-server.challenge_zone_token";

/// The certificates' status: on, not yet needed (no server), or to do.
#[must_use]
pub fn status(state: Option<&CertState>) -> StepStatus {
    let Some(c) = state else {
        return golive::unread();
    };
    match &c.enabled {
        Some(domains) => StepStatus::done(t_args("azctl-golive-certs-status-on", &[("domains", Arg::from(domains.as_str()))])),
        None if c.servers == 0 => StepStatus::not_needed(t("azctl-golive-certs-status-no-server")),
        None => StepStatus::to_do(t("azctl-golive-certs-status-off")),
    }
}

/// The zone the check asks for: the one typed, else none (the one kept). A typed zone that is
/// none is refused in the window's words.
///
/// # Errors
/// A typed name that is no DNS zone.
pub fn zone_input(typed: &str) -> Result<Option<String>, String> {
    let z = typed.trim();
    if z.is_empty() {
        return Ok(None);
    }
    if azctl::api::cert_zone_ok(z) {
        Ok(Some(z.trim_end_matches('.').to_ascii_lowercase()))
    } else {
        Err(t_args("azctl-golive-certs-err-zone", &[("zone", Arg::from(z))]))
    }
}

/// Whether the switch-on may be offered: the last check found everything in place and the
/// renewal is not on yet.
#[must_use]
pub fn can_enable(check: Option<&CertSetupDoc>) -> bool {
    check.is_some_and(|d| d.all_ok && !d.enabled)
}

/// The words of a secret the check lists (`acme_account_key`, `challenge_zone_token`).
fn secret_words(key: &str) -> String {
    t(match key {
        "acme_account_key" => "azctl-golive-certs-secret-account",
        "challenge_zone_token" => "azctl-golive-certs-secret-zone-token",
        _ => "azctl-golive-certs-secret-other",
    })
}

pub(crate) fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &GAct) {
    match a {
        GAct::CertCheck => match zone_input(s.golive.get(GField::CertZone)) {
            Ok(zone) => golive::read(app, s, info, golive::CERT_CHECK_KEY, &Call::CertCheck { zone }, true),
            Err(why) => golive::refuse(s, &why),
        },
        GAct::CertSaveToken => golive::store_secret(app, s, info, ZONE_TOKEN_KEY, GField::CertZoneToken),
        GAct::PlanCertEnable => golive::plan(app, s, info, Plan::CertEnable, &Call::CertEnable { dry_run: true }),
        _ => {}
    }
}

fn check_of(s: &AzCtl) -> Option<&CertSetupDoc> {
    match golive::reply(s, golive::CERT_CHECK_KEY) {
        Some(Reply::CertCheck(d)) => Some(d),
        _ => None,
    }
}

/// One record: in place or not, what it is, a copy button for the line to enter.
fn record_row(i: usize, c: &CertCheckRow, app: &RefAny) -> Dom {
    let kind = match c.record.kind {
        CertRecordKind::Caa => "CAA",
        CertRecordKind::Cname => "CNAME",
    };
    let state = if c.ok {
        badge(t("azctl-golive-certs-record-ok"), Tone::Ok)
    } else {
        badge(t("azctl-golive-certs-record-missing"), Tone::Bad)
    };
    let mut row = vcol("gap: 2px; min-width: 0px;", Vec::new());
    row.add_child(hrow(
        "gap: 8px; min-width: 0px;",
        vec![
            state,
            quiet(kind.to_string()),
            crate::ui::para(c.record.name.clone(), look_mono()),
            golive::copy_button("azctl-golive-certs-record", &c.record.zone_line(), app, &format!("golive-record-{i}")),
        ],
    ));
    row.add_child(crate::ui::para(c.record.value.clone(), look_mono()));
    if !c.ok && !c.seen.is_empty() {
        row.add_child(quiet(t_args("azctl-golive-certs-record-seen", &[("seen", Arg::from(c.seen.join(" | ")))])));
    }
    row
}

fn look_mono() -> &'static str {
    crate::look::MONO
}

/// The zone, its token and the buttons.
fn zone_card(s: &AzCtl, app: &RefAny) -> Dom {
    let state = golive::cert_state(s);
    let kept = state.and_then(|c| c.zone.clone());
    let placeholder = kept.clone().unwrap_or_else(|| "azctl-golive-certs-zone-placeholder".to_string());
    let token = match state {
        Some(c) if c.zone_token => badge(t("azctl-golive-stored"), Tone::Ok),
        Some(_) => badge(t("azctl-golive-not-stored"), Tone::Warn),
        None => quiet(String::new()),
    };
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    body.add_child(form_row(vec![
        field("azctl-golive-certs-zone", GField::CertZone, s, app, "golive-cert-zone", &placeholder, 280.0),
        info("azctl-golive-certs-zone-tip"),
    ]));
    body.add_child(form_row(vec![
        secret_field("azctl-golive-certs-zone-token", GField::CertZoneToken, s, app, "golive-cert-token", 280.0),
        golive::button("azctl-golive-save-secret", "golive-cert-token-save", app, GAct::CertSaveToken),
        token,
        info("azctl-golive-certs-zone-token-tip"),
    ]));
    let check = check_of(s);
    let enable = if can_enable(check) {
        golive::primary("azctl-golive-certs-enable", "golive-cert-enable", app, GAct::PlanCertEnable)
    } else {
        unable("azctl-golive-certs-enable", "azctl-golive-certs-enable-why", "golive-cert-enable")
    };
    body.add_child(form_row(vec![
        golive::button("azctl-golive-certs-check", "golive-cert-check", app, GAct::CertCheck),
        enable,
    ]));
    if let Some(domains) = state.and_then(|c| c.enabled.as_deref()) {
        body.add_child(note(t_args("azctl-golive-certs-status-on", &[("domains", Arg::from(domains))]), Tone::Ok));
    }
    card_help("azctl-golive-certs-zone-title", "azctl-golive-certs-zone-help", Vec::new(), body)
}

/// The records and keys the last check found, each with what to enter.
fn records_card(s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("gap: 10px; min-width: 0px;", Vec::new());
    let _ = golive::slot(s, app, golive::CERT_CHECK_KEY, "azctl-golive-certs-records", &mut body);
    match check_of(s) {
        None => body.add_child(quiet(tr("azctl-golive-certs-not-checked"))),
        Some(d) => {
            for (key, set) in &d.secrets {
                let b = if *set {
                    badge(t("azctl-golive-stored"), Tone::Ok)
                } else {
                    badge(t("azctl-golive-not-stored"), Tone::Bad)
                };
                body.add_child(hrow("gap: 8px;", vec![b, quiet(secret_words(key))]));
            }
            for (i, c) in d.checks.iter().enumerate() {
                body.add_child(record_row(i, c, app));
            }
            let missing = d.checks.iter().filter(|c| !c.ok).count();
            body.add_child(if missing == 0 {
                note(tr("azctl-golive-certs-all-there"), Tone::Ok)
            } else {
                note(golive::count("azctl-golive-certs-missing", missing), Tone::Warn)
            });
        }
    }
    card_help("azctl-golive-certs-records", "azctl-golive-certs-records-tip", Vec::new(), body)
}

/// The screen: the zone and its token, the records, the switch.
pub fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let _ = golive::slot(s, app, golive::CERT_KEY, "azctl-golive-section-certs", col);
    col.add_child(zone_card(s, app));
    col.add_child(records_card(s, app));
}

#[cfg(test)]
#[path = "tests/golive_certs_tests.rs"]
mod tests;
