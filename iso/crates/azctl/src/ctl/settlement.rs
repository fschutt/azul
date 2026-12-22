//! `azctl payments import-settlement <ebanx|dlocal> <file>`: the euros dLocal's and EBANX's
//! payments, refunds and chargebacks became, read from the settlement reports they send (their
//! APIs do not say), into the books' `payment_fx` rows - what `payments settle` would otherwise
//! take by hand, event by event.
//!
//! - **EBANX** (https://docs.ebanx.com/docs/pay-in/management/merchant-area/reports/settlement-financial-reports/settlement-report,
//!   read 2026-10-17): one CSV file of sections, each with its own header row: the settlement
//!   (`settlement_code`, `settlement_currency`, ...), its payments (`Hash`, `payment_code`, ...,
//!   `amount_gross` in the settlement's currency), refunds (`payment_hash`, ..., `amount_gross`)
//!   and chargebacks (`payment_hash`, ..., `amount_gross`).
//! - **dLocal** delivers its "Settlement - Cross-border Payins Model" report by SFTP or e-mail; its
//!   documentation names it without its columns, so they are read by name, as a third party that
//!   imports it documents them (https://docs.gr4vy.com/guides/dashboard/reports/settlement/dlocal,
//!   read 2026-10-17): `TRANSACTION_ID`, `DLOCAL_TRANSACTION_ID`, `ROW_TYPE` (PAYMENT, CAPTURE,
//!   REFUND, CHARGEBACK, ...), `SETTLEMENT_CURRENCY`, `GROSS_AMOUNT`; a column that is missing is
//!   said, never guessed (the account manager confirms the layout).
//!
//! A row names its payment by the provider's id (EBANX's hash, dLocal's payment id) or by our
//! reference (EBANX's `payment_code`, dLocal's order id: the checkout's `provider_ref`). Only the
//! settlement currency's gross amount is read, and only a report settled in euros: the reports
//! carry the payer's name and document number too, which no parser here has a field for. A row
//! whose event has its euros already is skipped, so a report imported twice changes nothing; a
//! different amount for it is a warning, never an overwrite.

use azul_pay_methods::currency::parse_decimal;
use serde::Serialize;

/// What a settlement row reports, in the payment side's words (`payment_events.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    Paid,
    Refund,
    Chargeback,
    /// Anything else the report lists (a chargeback reversal, a payout transfer, a fee): no
    /// payment event of ours stands for it.
    Other,
}

impl RowKind {
    pub fn event_kind(self) -> Option<&'static str> {
        match self {
            RowKind::Paid => Some("paid"),
            RowKind::Refund => Some("refund"),
            RowKind::Chargeback => Some("chargeback"),
            RowKind::Other => None,
        }
    }
}

/// One row of a settlement report: the ids that name its payment and the euros it settled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettlementRow {
    /// The line in the file (for the operator's eyes).
    pub line: usize,
    pub kind: RowKind,
    /// The provider's id of the payment and our reference, as far as the row has them.
    pub ids: Vec<String>,
    /// The event's own id, as our payment event keeps it (`payment_events.provider_ref`): EBANX's
    /// refund `refund.{refund_id}`, dLocal's refund id. Two part refunds of one payment are told
    /// apart by it, never by their order in the report (TESTREVIEW27 settlement_tests.rs:85).
    pub event: Option<String>,
    /// The settlement currency's gross amount, in euro cents, without its sign.
    pub eur_cents: i64,
}

/// The records of a CSV text (RFC 4180: quoted fields, doubled quotes, line breaks in quotes),
/// each with its first line number.
fn records(text: &str) -> Vec<(usize, Vec<String>)> {
    let mut out = Vec::new();
    let (mut field, mut fields) = (String::new(), Vec::new());
    let (mut quoted, mut line, mut start) = (false, 1usize, 1usize);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            ('"', true) => quoted = false,
            ('"', false) if field.is_empty() => quoted = true,
            (',', false) => fields.push(std::mem::take(&mut field)),
            ('\r', false) => {}
            ('\n', false) => {
                fields.push(std::mem::take(&mut field));
                if fields.iter().any(|f| !f.trim().is_empty()) {
                    out.push((start, std::mem::take(&mut fields)));
                }
                fields.clear();
                line += 1;
                start = line;
            }
            (c, _) => {
                if c == '\n' {
                    line += 1;
                }
                field.push(c);
            }
        }
    }
    fields.push(field);
    if fields.iter().any(|f| !f.trim().is_empty()) {
        out.push((start, fields));
    }
    out
}

/// The position of the column named `name` (case and spaces ignored) in `header`.
fn column(header: &[String], name: &str) -> Option<usize> {
    header
        .iter()
        .position(|h| h.trim().eq_ignore_ascii_case(name))
}

/// Euro cents of a report's decimal (`-150.0000`), without its sign.
fn euros(text: &str) -> Option<i64> {
    let t = text.trim();
    parse_decimal(t.strip_prefix('-').unwrap_or(t), "EUR")
}

/// EBANX's settlement report. Every section starts with its own header row; a section's rows are
/// read by its header's names.
pub fn parse_ebanx(text: &str) -> Result<Vec<SettlementRow>, String> {
    let mut out = Vec::new();
    let mut header: Option<(RowKind, Vec<String>)> = None;
    let mut currency_seen = false;
    for (line, fields) in records(text) {
        let first = fields
            .first()
            .map(|f| f.trim().to_ascii_lowercase())
            .unwrap_or_default();
        // a section's header names its first column
        let section = match first.as_str() {
            "settlement_code" => Some(RowKind::Other),
            "hash" => Some(RowKind::Paid),
            "refund_id" if column(&fields, "payment_merchant_payment_code").is_some() => {
                Some(RowKind::Refund)
            }
            "refund_id" => Some(RowKind::Other),
            "chargeback_id" if column(&fields, "chargeback_date").is_some() => {
                Some(RowKind::Chargeback)
            }
            "chargeback_id" | "request_date" => Some(RowKind::Other),
            _ => None,
        };
        if let Some(kind) = section {
            header = Some((kind, fields));
            continue;
        }
        let Some((kind, names)) = &header else {
            return Err(format!("line {line}: a row before any section's header"));
        };
        let get = |name: &str| {
            column(names, name)
                .and_then(|i| fields.get(i))
                .map(|v| v.trim().to_string())
        };
        if names
            .first()
            .is_some_and(|f| f.trim().eq_ignore_ascii_case("settlement_code"))
        {
            // the settlement itself: our books are in euros, so only a euro settlement is read
            let currency = get("settlement_currency").unwrap_or_default();
            if !currency.eq_ignore_ascii_case("EUR") {
                return Err(format!(
                    "line {line}: settlement {} is in {currency:?}; the books take a settlement in euros only (ask EBANX to settle in EUR)",
                    get("settlement_code").unwrap_or_default()
                ));
            }
            currency_seen = true;
            continue;
        }
        if *kind == RowKind::Other {
            continue;
        }
        let (ids, amount) = match kind {
            RowKind::Paid => (vec![get("hash"), get("payment_code")], get("amount_gross")),
            RowKind::Refund => (
                vec![get("payment_hash"), get("payment_merchant_payment_code")],
                get("amount_gross"),
            ),
            _ => (
                vec![get("payment_hash"), get("payment_code")],
                get("amount_gross"),
            ),
        };
        // the EBANX adapter keys a confirmed refund `refund.{its id}` (providers/ebanx.rs)
        let event = match kind {
            RowKind::Refund => get("refund_id")
                .filter(|id| !id.is_empty())
                .map(|id| format!("refund.{id}")),
            _ => None,
        };
        let eur_cents = amount
            .as_deref()
            .and_then(euros)
            .ok_or_else(|| format!("line {line}: no amount_gross in the settlement's currency"))?;
        let ids: Vec<String> = ids
            .into_iter()
            .flatten()
            .filter(|i| !i.is_empty())
            .collect();
        if ids.is_empty() {
            return Err(format!(
                "line {line}: the row names no payment (hash, payment_code)"
            ));
        }
        out.push(SettlementRow {
            line,
            kind: *kind,
            ids,
            event,
            eur_cents,
        });
    }
    if !currency_seen {
        return Err("no settlement header (settlement_code, settlement_currency): not an EBANX settlement report".into());
    }
    Ok(out)
}

/// dLocal's cross-border settlement report, its columns read by name.
pub fn parse_dlocal(text: &str) -> Result<Vec<SettlementRow>, String> {
    let mut all = records(text).into_iter();
    let (_, header) = all.next().ok_or("an empty file")?;
    let need = |name: &str| {
        column(&header, name).ok_or_else(|| format!("no column {name}: not dLocal's settlement report as documented (notes/USER-TODO.md)"))
    };
    let (kind_at, gross_at, currency_at) = (
        need("ROW_TYPE")?,
        need("GROSS_AMOUNT")?,
        need("SETTLEMENT_CURRENCY")?,
    );
    let id_columns: Vec<usize> = [
        "TRANSACTION_ID",
        "DLOCAL_TRANSACTION_ID",
        "ORDER_ID",
        "MERCHANT_REFERENCE",
        "INVOICE",
    ]
    .iter()
    .filter_map(|n| column(&header, n))
    .collect();
    let refund_at = column(&header, "TRANSACTION_ID");
    if id_columns.is_empty() {
        return Err("no column naming the payment (TRANSACTION_ID, DLOCAL_TRANSACTION_ID)".into());
    }
    let mut out = Vec::new();
    for (line, fields) in all {
        let get = |i: usize| {
            fields
                .get(i)
                .map(|v| v.trim().to_string())
                .unwrap_or_default()
        };
        let kind = match get(kind_at).to_ascii_uppercase().as_str() {
            "PAYMENT" | "CAPTURE" => RowKind::Paid,
            "REFUND" => RowKind::Refund,
            "CHARGEBACK" => RowKind::Chargeback,
            _ => RowKind::Other,
        };
        if kind == RowKind::Other {
            continue;
        }
        let currency = get(currency_at);
        if !currency.eq_ignore_ascii_case("EUR") {
            return Err(format!("line {line}: settled in {currency:?}; the books take a settlement in euros only (ask dLocal to settle in EUR)"));
        }
        let eur_cents = euros(&get(gross_at))
            .ok_or_else(|| format!("line {line}: GROSS_AMOUNT is no amount"))?;
        let ids: Vec<String> = id_columns
            .iter()
            .map(|i| get(*i))
            .filter(|i| !i.is_empty())
            .collect();
        if ids.is_empty() {
            return Err(format!("line {line}: the row names no payment"));
        }
        // a refund row's TRANSACTION_ID is the refund's id (`REF-...`), which its event keeps
        let event = match (kind, refund_at) {
            (RowKind::Refund, Some(at)) => Some(get(at)).filter(|id| !id.is_empty()),
            _ => None,
        };
        out.push(SettlementRow {
            line,
            kind,
            ids,
            event,
            eur_cents,
        });
    }
    Ok(out)
}

/// One payment event of the provider's checkouts in another currency than the euro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventFx {
    pub event_id: i64,
    pub kind: String,
    /// The checkout's reference at the provider (`pr_...`) and its provider objects.
    pub names: Vec<String>,
    /// The event's own id at the provider (`payment_events.provider_ref`), when it has one.
    pub own: Option<String>,
    /// The euros it has, when it has them.
    pub eur_cents: Option<i64>,
}

/// What an import does.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ImportPlan {
    /// `(event, euro cents)` to record.
    pub settle: Vec<(i64, i64)>,
    /// Rows whose event has these euros already.
    pub already: usize,
    /// Rows no event of ours stands for, as `line: kind ids`.
    pub unmatched: Vec<String>,
    /// Rows whose event has other euros already: said, never overwritten.
    pub differing: Vec<String>,
}

/// Each row's event: the one of its kind its own id names (a refund's), else the first of its
/// kind naming one of its ids that has no euros yet, else one that has them (counted as imported
/// before). An event a row of the report names by its own id belongs to that row alone, so two
/// part refunds of one payment each get their own amount, in whatever order the report has them.
pub fn plan(rows: &[SettlementRow], events: &[EventFx]) -> ImportPlan {
    let mut p = ImportPlan::default();
    let mut taken: Vec<i64> = Vec::new();
    let own_of = |r: &SettlementRow, e: &EventFx| {
        r.kind.event_kind() == Some(e.kind.as_str())
            && r.event.is_some()
            && e.own.as_deref() == r.event.as_deref()
    };
    let named_exactly = |e: &EventFx| rows.iter().any(|r| own_of(r, e));
    for r in rows {
        let Some(kind) = r.kind.event_kind() else {
            continue;
        };
        let exact = events.iter().any(|e| own_of(r, e));
        let named = |e: &&EventFx| {
            !taken.contains(&e.event_id)
                && if exact {
                    own_of(r, e)
                } else {
                    e.kind == kind && e.names.iter().any(|n| r.ids.contains(n)) && !named_exactly(e)
                }
        };
        if let Some(e) = events.iter().filter(named).find(|e| e.eur_cents.is_none()) {
            taken.push(e.event_id);
            p.settle.push((e.event_id, r.eur_cents));
            continue;
        }
        match events.iter().filter(named).find(|e| e.eur_cents.is_some()) {
            Some(e) if e.eur_cents == Some(r.eur_cents) => {
                taken.push(e.event_id);
                p.already += 1;
            }
            Some(e) => {
                taken.push(e.event_id);
                p.differing.push(format!(
                    "line {}: payment event #{} has EUR {} already, the report says EUR {}",
                    r.line,
                    e.event_id,
                    super::payments::euros(e.eur_cents.unwrap_or(0)),
                    super::payments::euros(r.eur_cents)
                ));
            }
            None => p
                .unmatched
                .push(format!("line {}: {kind} {}", r.line, r.ids.join(" / "))),
        }
    }
    p
}

#[cfg(test)]
#[path = "settlement_tests.rs"]
mod tests;
