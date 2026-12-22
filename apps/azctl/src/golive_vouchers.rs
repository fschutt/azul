//! Go-live > Vouchers: codes customers redeem for storage, sold for cash by post. A sheet is made
//! for months of a tier or an amount, as many as asked for, saved as a PDF where the operator
//! picks: the codes are in that PDF and nowhere else (the control database keeps only their
//! hashes). The screen also sets up cash by post itself: the postal address customers send the
//! cash to, and the key the token server checks the activation codes with.

use azctl::api::{PaymentsDoc, VoucherRequest, MAX_VOUCHERS};
use azul::prelude::*;

use crate::golive::{self, field, pick, Call, GAct, GField, SaveFor, StepStatus};
use crate::l10n::{t, t_args, tr, Arg};
use crate::model::VouchersDoc;
use crate::ui::{badge, card_help, facts_words, form_row, info, note, vcol, Tone};
use crate::AzCtl;

/// The secrets store's key of the postal address cash goes to.
pub const MAIL_TO_KEY: &str = "token-server.cash_mail_to";

/// The most months one voucher buys.
pub const MAX_MONTHS: i64 = 120;

/// What a voucher is worth: months of a tier, or an amount.
#[must_use]
pub fn kinds() -> Vec<(String, String)> {
    vec![
        ("months".to_string(), t("azctl-golive-vouchers-kind-months")),
        ("value".to_string(), t("azctl-golive-vouchers-kind-value")),
    ]
}

/// Vouchers that can still be sold: issued, neither redeemed nor voided.
#[must_use]
pub fn unused(doc: &VouchersDoc) -> i64 {
    doc.vouchers.iter().filter(|v| !v.redeemed && !v.voided).count() as i64
}

/// The vouchers' status: not needed without cash by post; else some unused ones on hand.
#[must_use]
pub fn status(payments: Option<&PaymentsDoc>, vouchers: Option<&VouchersDoc>) -> StepStatus {
    let (Some(p), Some(v)) = (payments, vouchers) else {
        return golive::unread();
    };
    if !(p.cash_key && p.cash_mail_to) {
        return StepStatus::not_needed(t("azctl-golive-vouchers-status-no-cash"));
    }
    match unused(v) {
        0 => StepStatus::to_do(t("azctl-golive-vouchers-status-none-left")),
        n => StepStatus::done(t_args("azctl-golive-vouchers-status-left", &[("n", Arg::from(n))])),
    }
}

/// An amount typed as euros (`50`, `12.50`, `12,5`) in cents.
#[must_use]
pub fn cents(typed: &str) -> Option<i64> {
    let t = typed.trim().replace(',', ".");
    let (whole, frac) = t.split_once('.').unwrap_or((t.as_str(), ""));
    if whole.is_empty() || !whole.chars().all(|c| c.is_ascii_digit()) || frac.len() > 2 || !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let euros: i64 = whole.parse().ok()?;
    let mut f = frac.to_string();
    while f.len() < 2 {
        f.push('0');
    }
    let c: i64 = f.parse().ok()?;
    euros.checked_mul(100)?.checked_add(c)
}

/// The sheet the form asks for (`kind`: `months` or `value`).
///
/// # Errors
/// A count out of range, months without a tier or out of range, an amount that is none.
pub fn request_of(kind: &str, tier: &str, months: &str, value: &str, count: &str) -> Result<VoucherRequest, String> {
    let n = match count.trim().parse::<u32>() {
        Ok(n) if (1..=MAX_VOUCHERS).contains(&n) => n,
        _ => {
            return Err(t_args(
                "azctl-golive-vouchers-err-count",
                &[("count", Arg::from(count.trim())), ("max", Arg::from(MAX_VOUCHERS))],
            ))
        }
    };
    if kind == "value" {
        let c = cents(value)
            .filter(|c| *c > 0)
            .ok_or_else(|| t_args("azctl-golive-vouchers-err-value", &[("value", Arg::from(value.trim()))]))?;
        return Ok(VoucherRequest {
            tier: None,
            months: 0,
            value_cents: c,
            count: n,
        });
    }
    let tier = tier.trim();
    if tier.is_empty() || tier.contains(char::is_whitespace) {
        return Err(t("azctl-golive-vouchers-err-tier"));
    }
    let m = match months.trim().parse::<i64>() {
        Ok(m) if (1..=MAX_MONTHS).contains(&m) => m,
        _ => {
            return Err(t_args(
                "azctl-golive-vouchers-err-months",
                &[("months", Arg::from(months.trim())), ("max", Arg::from(MAX_MONTHS))],
            ))
        }
    };
    Ok(VoucherRequest {
        tier: Some(tier.to_string()),
        months: m,
        value_cents: 0,
        count: n,
    })
}

/// What one voucher is worth, in words.
#[must_use]
pub fn worth(r: &VoucherRequest) -> String {
    if r.months > 0 {
        t_args(
            "azctl-golive-vouchers-worth-months",
            &[("months", Arg::from(r.months)), ("tier", Arg::from(r.tier.as_deref().unwrap_or("")))],
        )
    } else {
        crate::l10n::money(r.value_cents, "EUR")
    }
}

/// The sheet's proposed file name.
#[must_use]
pub fn sheet_name(now: i64) -> String {
    format!("vouchers-{}.pdf", crate::format::utc_date(now))
}

/// The postal address cash goes to, as the token server reads it: a name and the address's lines
/// (typed comma-separated).
///
/// # Errors
/// No name, or no line.
pub fn mail_to_json(name: &str, lines: &str) -> Result<String, String> {
    let name = name.trim();
    let lines: Vec<&str> = lines.split([',', ';']).map(str::trim).filter(|l| !l.is_empty()).collect();
    if name.is_empty() || lines.is_empty() {
        return Err(t("azctl-golive-vouchers-err-address"));
    }
    Ok(serde_json::json!({ "name": name, "lines": lines }).to_string())
}

pub(crate) fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &GAct) {
    match a {
        GAct::VoucherSheet => {
            let kind = golive::picked(s, GField::VoucherKind, &kinds());
            let g = |f: GField| s.golive.get(f).to_string();
            match request_of(&kind, &g(GField::VoucherTier), &g(GField::VoucherMonths), &g(GField::VoucherValue), &g(GField::VoucherCount)) {
                Ok(r) => golive::save_dialog(app, SaveFor::Vouchers(r), &sheet_name(crate::format::now())),
                Err(why) => golive::refuse(s, &why),
            }
        }
        GAct::CashKey => {
            golive::submit(app, s, info, &Call::CashKey, Vec::new());
        }
        GAct::CashAddress => match mail_to_json(s.golive.get(GField::CashName), s.golive.get(GField::CashLines)) {
            Ok(json) => {
                // the token server reads the address like its secrets: from the secrets store
                let call = Call::SecretSet { key: MAIL_TO_KEY.to_string() };
                golive::submit(app, s, info, &call, vec![(azctl::api::SECRET_VAR.to_string(), json)]);
            }
            Err(why) => golive::refuse(s, &why),
        },
        _ => {}
    }
}

/// The sheet's form.
fn sheet_card(s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    if let Some(v) = golive::vouchers_doc(s) {
        body.add_child(facts_words(vec![
            (t("azctl-golive-vouchers-issued"), v.summary.issued.to_string()),
            (t("azctl-golive-vouchers-redeemed"), v.summary.redeemed.to_string()),
            (t("azctl-golive-vouchers-unused"), unused(v).to_string()),
        ]));
    }
    let kind = golive::picked(s, GField::VoucherKind, &kinds());
    let mut row = vec![pick("azctl-golive-vouchers-kind", GField::VoucherKind, &kinds(), s, app, "golive-voucher-kind", 200.0)];
    if kind == "value" {
        row.push(field("azctl-golive-vouchers-value", GField::VoucherValue, s, app, "golive-voucher-value", "50.00", 120.0));
    } else {
        row.push(field("azctl-golive-vouchers-tier", GField::VoucherTier, s, app, "golive-voucher-tier", "azctl-golive-vouchers-tier-hint", 160.0));
        row.push(field("azctl-golive-vouchers-months", GField::VoucherMonths, s, app, "golive-voucher-months", "12", 90.0));
    }
    row.push(field("azctl-golive-vouchers-count", GField::VoucherCount, s, app, "golive-voucher-count", "10", 90.0));
    row.push(info("azctl-golive-vouchers-form-tip"));
    body.add_child(form_row(row));
    // what the sheet will hold, once the fields say it
    let g = |f: GField| s.golive.get(f);
    if let Ok(r) = request_of(&kind, g(GField::VoucherTier), g(GField::VoucherMonths), g(GField::VoucherValue), g(GField::VoucherCount)) {
        body.add_child(crate::ui::quiet(t_args(
            "azctl-golive-vouchers-preview",
            &[("n", Arg::from(r.count)), ("worth", Arg::from(worth(&r)))],
        )));
    }
    body.add_child(form_row(vec![golive::primary(
        "azctl-golive-vouchers-make",
        "golive-voucher-make",
        app,
        GAct::VoucherSheet,
    )]));
    card_help("azctl-golive-vouchers-sheet", "azctl-golive-vouchers-sheet-tip", Vec::new(), body)
}

/// Cash by post: the key and the address, stored or not, and their fields.
fn cash_card(s: &AzCtl, app: &RefAny) -> Dom {
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    let p = golive::payments_doc(s);
    let stored = |v: bool| if v { badge(t("azctl-golive-stored"), Tone::Ok) } else { badge(t("azctl-golive-not-stored"), Tone::Warn) };
    if let Some(p) = p {
        body.add_child(form_row(vec![
            crate::ui::text(t("azctl-golive-vouchers-cash-key")),
            stored(p.cash_key),
            golive::button("azctl-golive-vouchers-cash-key-make", "golive-cash-key", app, GAct::CashKey),
            info("azctl-golive-vouchers-cash-key-tip"),
        ]));
        body.add_child(form_row(vec![crate::ui::text(t("azctl-golive-vouchers-cash-address")), stored(p.cash_mail_to)]));
    }
    body.add_child(form_row(vec![
        field("azctl-golive-vouchers-cash-name", GField::CashName, s, app, "golive-cash-name", "", 220.0),
        field("azctl-golive-vouchers-cash-lines", GField::CashLines, s, app, "golive-cash-lines", "azctl-golive-vouchers-cash-lines-hint", 360.0),
        golive::button("azctl-golive-vouchers-cash-address-save", "golive-cash-address", app, GAct::CashAddress),
        info("azctl-golive-vouchers-cash-address-tip"),
    ]));
    body.add_child(note(tr("azctl-golive-vouchers-cash-push"), Tone::Muted));
    card_help("azctl-golive-vouchers-cash", "azctl-golive-vouchers-cash-tip", Vec::new(), body)
}

/// The screen: the sheet, cash by post.
pub fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let _ = golive::slot(s, app, golive::VOUCHERS_KEY, "azctl-golive-section-vouchers", col);
    col.add_child(sheet_card(s, app));
    col.add_child(cash_card(s, app));
}

#[cfg(test)]
#[path = "tests/golive_vouchers_tests.rs"]
mod tests;
