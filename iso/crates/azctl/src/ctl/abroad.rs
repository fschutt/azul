//! `azctl finance jurisdictions`: where our sales outside the EU stand against each country's (and
//! US state's) own tax, from the jurisdictions table (azlin-tax `jurisdictions`): the counters, the
//! alerts before a threshold is crossed, the registration checklist of one, and the rate to
//! register at checkout (`finance settings --register CC:rate`).
//!
//! The table is read from `finance.toml` `[jurisdictions] path`, else the one built into
//! azlin-tax. The exchange rates are the ECB's reference rates (`--fx-ecb` fetches today's),
//! else `finance.toml` `[jurisdictions.fx]`.

use std::collections::BTreeMap;

use azlin_tax::day::Day;
use azlin_tax::journal::Entry;
use azlin_tax::jurisdictions::{self, Alert, Fx, Status, Table};
use azlin_tax::money::Cents;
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

/// The rates of the ECB's daily XML: every `currency='USD' rate='1.0812'` pair.
#[must_use]
pub fn ecb_rates(xml: &str) -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    for part in xml.split("currency=").skip(1) {
        let quoted = |s: &str| -> Option<String> {
            let q = s.chars().next().filter(|c| *c == '\'' || *c == '"')?;
            let rest = s.get(1..)?;
            Some(rest.split(q).next()?.to_string())
        };
        let Some(code) = quoted(part) else {
            continue;
        };
        let Some(rate) = part
            .split_once("rate=")
            .and_then(|(_, r)| quoted(r))
            .and_then(|r| r.trim().parse::<f64>().ok())
        else {
            continue;
        };
        if code.len() == 3 && rate > 0.0 {
            out.insert(code, rate);
        }
    }
    out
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
    pub checkout_rate_permille: Option<u32>,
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
        checkout_rate_permille: picked.map(jurisdictions::checkout_rate_permille),
        notes: vec![
            "Checkout sells everywhere; only sanctioned destinations are blocked (the table's \
             `blocked`). Register where an alert says so, then `finance settings --register \
             CC:rate` makes the checkout charge that VAT."
                .into(),
            "A US state counts the sales into the state; the checkout records the country only \
             so far, so the states stay unknown until it records the state too."
                .into(),
        ],
    }
}

/// The table: `finance.toml`'s file, else the built-in one.
fn load_table(cfg: &JurisdictionsConfig) -> anyhow::Result<(Table, String)> {
    let (text, source) = match (&cfg.path, jurisdictions::EMBEDDED) {
        (Some(p), _) => (std::fs::read_to_string(p)?, p.clone()),
        (None, Some(t)) => (t.to_string(), "built into azlin-tax".to_string()),
        (None, None) => {
            return Err(out::err(
                out::NOT_CONFIGURED,
                "no jurisdictions table: set finance.toml [jurisdictions] path to \
                 iso/crates/azlin-tax/data/jurisdictions.toml",
            ))
        }
    };
    let table = jurisdictions::parse(&text).map_err(|e| out::err(out::FAILED, e))?;
    Ok((table, source))
}

/// The ECB's rates of today.
async fn fetch_ecb() -> Result<BTreeMap<String, f64>, String> {
    let client = azinit::util::http::build_client(std::time::Duration::from_secs(20));
    let answer = client
        .get(ECB_DAILY)
        .header(
            "user-agent",
            "azul-supply-chain-gate (+https://github.com/fschutt/azul)",
        )
        .send()
        .await
        .map_err(|e| format!("ECB: {e}"))?;
    let text = answer.text().await.map_err(|e| format!("ECB: {e}"))?;
    if text.len() > ECB_MAX_BYTES {
        return Err("ECB: the answer is too large to be the daily rates".into());
    }
    let rates = ecb_rates(&text);
    if rates.is_empty() {
        return Err("ECB: no rates in the answer".into());
    }
    Ok(rates)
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
        if let Some(r) = d.checkout_rate_permille {
            out.push_str(&format!(
                "  register at checkout with `finance settings --register {c}:{r}`\n"
            ));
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
