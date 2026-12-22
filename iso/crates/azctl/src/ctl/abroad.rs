//! `azctl finance jurisdictions`: where our sales outside the EU stand against each country's (and
//! US state's) own tax, from the jurisdictions table (azlin-tax `jurisdictions`): the counters, the
//! alerts before a threshold is crossed, the registration checklist of one, and the rate to
//! register at checkout (`finance settings --register CC:rate`).
//!
//! The table is read from `finance.toml` `[jurisdictions] path`, else the one built into
//! azlin-tax (`data/jurisdictions.toml`). The exchange rates are the ECB's reference rates (`--fx-ecb` fetches today's),
//! else `finance.toml` `[jurisdictions.fx]`.

use std::collections::BTreeMap;

use azlin_tax::day::Day;
use azlin_tax::journal::Entry;
use azlin_tax::jurisdictions::{self, Alert, EvidenceField, Fx, Status, Table};
use azlin_tax::money::Cents;
use azul_pay_methods::currency::{parse_ecb, EcbDay};
use serde::{Deserialize, Serialize};

use super::control::Ctl;
use super::finance;
use super::out;
use azinit::util::now;

/// `finance.toml` `[jurisdictions]`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JurisdictionsConfig {
    /// The table's file; empty: the table built into azlin-tax.
    pub path: Option<String>,
    /// Units of each currency a euro buys, when the ECB is not asked.
    pub fx: BTreeMap<String, f64>,
}

/// The ECB's daily reference rates (the euro foreign exchange reference rates, XML).
pub const ECB_DAILY: &str = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
/// The ECB's XML is a few kilobytes; anything far larger is not it.
const ECB_MAX_BYTES: usize = 64 * 1024;

/// The rates of the ECB's daily XML per euro, for the jurisdictions' counters (warnings only, so
/// a float does): the newest day of the file, read by the one ECB parser
/// ([`azul_pay_methods::currency::parse_ecb`]). A broken rate refuses the file.
pub fn ecb_rates(xml: &str) -> Result<BTreeMap<String, f64>, String> {
    let day = newest_ecb_day(xml)?;
    Ok(day
        .rates
        .iter()
        .map(|(code, q)| (code.clone(), q.per_eur_micro as f64 / 1_000_000.0))
        .collect())
}

/// The newest day of an ECB rates file.
fn newest_ecb_day(xml: &str) -> Result<EcbDay, String> {
    let days = parse_ecb(xml).map_err(|e| format!("ECB: {e}"))?;
    days.into_iter()
        .filter(|d| !d.rates.is_empty())
        .max_by(|a, b| a.date.cmp(&b.date))
        .ok_or_else(|| "ECB: no rates in the answer".to_string())
}

/// `finance jurisdictions`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct JurisdictionsDoc {
    pub today: String,
    /// Where the table came from, and its version.
    pub table: String,
    pub schema_version: u32,
    pub fx: BTreeMap<String, f64>,
    /// `ecb` | `finance.toml`.
    pub fx_source: String,
    /// The jurisdictions we are registered in.
    pub registered: Vec<String>,
    pub statuses: Vec<Status>,
    pub alerts: Vec<Alert>,
    /// `--code`: its registration checklist and checkout rate.
    pub code: Option<String>,
    pub checklist: Vec<String>,
    /// The rate a registration charges, per mille; none when the rate is not a whole per mille
    /// (ARCH27 K8-10: 7.25 % is not 73).
    pub checkout_rate_permille: Option<u32>,
    /// `--code`: its checkout rate in percent, exact (`7.25`).
    pub checkout_rate_percent: Option<String>,
    /// `--code`: what the checkout would need beyond the country (optional, not collected).
    pub evidence_fields: Vec<EvidenceField>,
    pub notes: Vec<String>,
}

/// Our net turnover over the 12 months before `today`, all countries (what worldwide thresholds
/// count).
#[must_use]
pub fn worldwide(entries: &[Entry], today: Day) -> Cents {
    let from = today.plus(-364);
    entries
        .iter()
        .filter(|e| from <= e.day && e.day <= today)
        .map(|e| e.net)
        .sum()
}

/// The document from the table, the sales journal, the settings and the rates.
#[must_use]
pub fn jurisdictions_doc(
    table: &Table,
    source: &str,
    entries: &[Entry],
    settings: &BTreeMap<String, String>,
    (fx, fx_source): (&Fx, &str),
    today: Day,
    code: Option<&str>,
) -> JurisdictionsDoc {
    let registered: Vec<String> = settings
        .iter()
        .filter_map(|(k, v)| {
            let cc = k.strip_prefix(azlin_token::tax::REGISTERED_PREFIX)?;
            (v.trim() != "0").then(|| cc.to_string())
        })
        .collect();
    let statuses = jurisdictions::statuses(
        table,
        entries,
        worldwide(entries, today),
        fx,
        today,
        &registered,
    );
    let alerts = jurisdictions::alerts(&statuses);
    let picked = code.and_then(|c| table.get(&c.to_ascii_uppercase()));
    JurisdictionsDoc {
        today: today.to_string(),
        table: source.to_string(),
        schema_version: table.schema_version,
        fx: fx.per_eur.clone(),
        fx_source: fx_source.to_string(),
        registered,
        statuses,
        alerts,
        code: picked.map(|j| j.code.clone()),
        checklist: picked.map(jurisdictions::checklist).unwrap_or_default(),
        checkout_rate_permille: picked.and_then(jurisdictions::checkout_rate_permille),
        checkout_rate_percent: picked.map(|j| jurisdictions::checkout_rate(j).percent_text()),
        evidence_fields: picked
            .map(jurisdictions::evidence_fields)
            .unwrap_or_default(),
        notes: vec![
            "Checkout sells everywhere; only sanctioned destinations are blocked (the table's \
             `blocked`: Russia, Belarus, North Korea, Crimea, Sevastopol). Register where an \
             alert says so, then `finance settings --register CC:rate` makes the checkout charge \
             that tax."
                .into(),
            "A US state or a Canadian province counts the sales into it, but the checkout records \
             the buyer's country only: a region's counter is an upper bound (all of the \
             country's sales) until the region is recorded, an optional field the operator has \
             not decided on (`--code` names what a jurisdiction would need). Crimea and \
             Sevastopol can only be refused once the region is known."
                .into(),
        ],
    }
}

/// The table: `finance.toml`'s file, else the built-in one.
pub(crate) fn load_table(cfg: &JurisdictionsConfig) -> anyhow::Result<(Table, String)> {
    let Some(path) = &cfg.path else {
        let table = jurisdictions::embedded().ok_or_else(|| {
            out::err(
                out::FAILED,
                "the built-in jurisdictions table does not parse: set finance.toml \
                 [jurisdictions] path to a table that does",
            )
        })?;
        return Ok((table.clone(), "built into azlin-tax".to_string()));
    };
    let text = std::fs::read_to_string(path)?;
    let table = jurisdictions::parse(&text).map_err(|e| out::err(out::FAILED, e))?;
    Ok((table, path.clone()))
}

/// Who asks the ECB: the code that reads its file, never a person (no personal data leaves).
const ECB_USER_AGENT: &str = "azul-pay-methods (+https://github.com/fschutt/azul)";

/// The ECB's daily rates file, fetched now: only when the operator asks (`--fx-ecb`,
/// `prices rates --ecb`), never on a schedule.
async fn ecb_daily_text() -> Result<String, String> {
    ecb_text(ECB_DAILY, ECB_MAX_BYTES).await
}

/// One of the ECB's rate files at `url`, at most `max` bytes, fetched now (the operator's command
/// asked for it).
pub async fn ecb_text(url: &str, max: usize) -> Result<String, String> {
    let client = azinit::util::http::build_client(std::time::Duration::from_secs(60));
    let answer = client
        .get(url)
        .header("user-agent", ECB_USER_AGENT)
        .send()
        .await
        .map_err(|e| format!("ECB: {e}"))?;
    if !answer.status().is_success() {
        return Err(format!("ECB: HTTP {}", answer.status()));
    }
    if answer.content_length().is_some_and(|n| n > max as u64) {
        return Err("ECB: the answer is larger than its rates file can be".into());
    }
    let text = azinit::util::http::text_capped(answer, azinit::util::http::ANSWER_MAX)
        .await
        .map_err(|e| format!("ECB: {e}"))?;
    if text.len() > max {
        return Err("ECB: the answer is larger than its rates file can be".into());
    }
    Ok(text)
}

/// The ECB's rates of today, per euro, for the jurisdictions' counters.
async fn fetch_ecb() -> Result<BTreeMap<String, f64>, String> {
    ecb_rates(&ecb_daily_text().await?)
}

/// The ECB's rates of today, exact: what `prices rates --ecb` stores.
pub async fn fetch_ecb_day() -> Result<EcbDay, String> {
    newest_ecb_day(&ecb_daily_text().await?)
}

/// `finance jurisdictions [--code CC] [--fx-ecb]`.
pub async fn jurisdictions_cmd(
    ctl: &Ctl,
    code: Option<&str>,
    fx_ecb: bool,
) -> anyhow::Result<JurisdictionsDoc> {
    let cfg = finance::load_config()?;
    let (table, source) = load_table(&cfg.jurisdictions)?;
    let entries = finance::load_journal(ctl, None, None).await?;
    let settings = finance::load_settings(ctl).await?;
    let mut notes = Vec::new();
    let (per_eur, fx_source) = if fx_ecb {
        match fetch_ecb().await {
            Ok(r) => (r, "ecb".to_string()),
            Err(e) => {
                notes.push(e);
                (cfg.jurisdictions.fx.clone(), "finance.toml".to_string())
            }
        }
    } else {
        (cfg.jurisdictions.fx.clone(), "finance.toml".to_string())
    };
    let fx = Fx { per_eur };
    let today = Day::from_unix(now());
    let rates = (&fx, fx_source.as_str());
    let mut doc = jurisdictions_doc(&table, &source, &entries, &settings, rates, today, code);
    doc.notes.extend(notes);
    Ok(doc)
}

/// The text for the terminal.
pub fn jurisdictions_text(d: &JurisdictionsDoc) -> String {
    let mut out = format!(
        "Jurisdictions ({}, schema {}), rates from {}:\n",
        d.table, d.schema_version, d.fx_source
    );
    for s in &d.statuses {
        out.push_str(&format!(
            "  {:<8} {:<14} {:?} {}\n",
            s.code, s.name, s.level, s.note
        ));
    }
    for a in &d.alerts {
        out.push_str(&format!("ALERT {}: {}\n", a.code, a.text));
    }
    if let Some(c) = &d.code {
        out.push_str(&format!("{c}:\n"));
        for step in &d.checklist {
            out.push_str(&format!("  - {step}\n"));
        }
        match (d.checkout_rate_permille, d.checkout_rate_percent.as_deref()) {
            (Some(r), _) => out.push_str(&format!(
                "  register at checkout with `finance settings --register {c}:{r}`\n"
            )),
            (None, Some(p)) if p != "0" => out.push_str(&format!(
                "  its rate of {p} % is not a whole per mille: a registration (per mille) cannot charge it yet\n"
            )),
            _ => {}
        }
        for f in &d.evidence_fields {
            out.push_str(&format!("  optional evidence {}: {}\n", f.field, f.why));
        }
    }
    for n in &d.notes {
        out.push_str(&format!("note: {n}\n"));
    }
    out
}

#[cfg(test)]
#[path = "abroad_tests.rs"]
mod tests;
