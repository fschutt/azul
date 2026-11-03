//! Prices as the token server sells them: frozen, signed, versioned ladders of fixed tiers.
//!
//! - **A ladder** is a fixed list of tiers (an id like `1TB`, its quota, its prices per
//!   currency, the payment methods, whether it is sold only yearly). The operator computes it
//!   with the ladder function ([`crate::ladder`]) or writes it by hand, then signs it into
//!   `price_ladders` with the operator's key: the map key of [`crate::placement::sign`], which
//!   only the operator holds. A Turso writer can neither lower a price nor change a quota, and
//!   the token server refuses any row that does not verify.
//! - **A tier id is its size** (`1TB` is always 10^12 bytes), so the blind-signature issuer of
//!   a tier always stands for one quota.
//! - **New customers only:** the active ladder (the newest signed one that has started) prices
//!   new checkouts. A checkout records its version; a renewal pays that version's price, or
//!   today's when that is lower, until a signed [`PriceChange`] moves that version's customers
//!   to another version. A change that costs them more takes effect [`NOTICE_DAYS`] after its
//!   announcement at the earliest.
//! - **The competitor table** the function reads is signed the same way (`competitor_tables`);
//!   only `azctl` reads it.
//! - **The capacity gate:** each sold tier reserves its full quota. A tier is sold only while
//!   the sold quota plus its own fits the usable capacity of the current signed cluster map.
//! - **Other currencies are frozen at signing:** a euro ladder's rows become price points in
//!   other currencies with a currency converter ([`freeze_currencies`]), and the ladder records
//!   each rate it used. Customers see stable prices; a new rate is a new signed version for new
//!   customers, and a renewal keeps the currency and the price it locked.
//!
//! Everything here is pure: no clock, no I/O.

use std::collections::{BTreeMap, BTreeSet};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use azul_pay_methods::currency::{convert_minor, CurrencyConverter, MICRO};
use azul_pay_methods::Amount;

use crate::keys::ed;
use crate::ladder::{self, Competitors, LadderParams, GB};
use crate::master::Trust;
use crate::placement::map::ClusterMap;
use crate::placement::sign::{MapKey, Refusal, KEY_OVERLAP_SECS};
use crate::rowsig::Msg;

/// The payment methods a tier may name; an empty list on a tier means every one.
pub const METHODS: [&str; 7] = [
    "sepa",
    "bank_transfer",
    "prepaid",
    "voucher",
    "app_store",
    "card",
    "cash",
];
/// The prepayments a checkout may choose, in months.
pub const PREPAY_MONTHS: [i64; 5] = [1, 3, 6, 12, 24];
/// No price under 0.50: a typo like `5` for `599` is refused.
pub const MIN_PRICE_CENTS: i64 = 50;
pub const MAX_PRICE_CENTS: i64 = ladder::MAX_CENTS;
pub const MAX_TIERS: usize = 32;
/// The most currencies a tier is priced in: every currency the payment methods registry knows.
pub const MAX_CURRENCIES: usize = 48;
/// A signed document's JSON is at most this long: 32 tiers in 48 currencies with their rates.
pub const MAX_BODY: usize = 128 * 1024;
/// A frozen rate's source is one line.
const MAX_SOURCE: usize = 200;
/// How many rows of each table the token server reads.
pub const MAX_ROWS: usize = 256;
/// A price increase for existing customers takes effect at least this long after it is
/// announced: two months, the longest notice comparable German rules ask for (see the operator
/// documentation on price changes).
pub const NOTICE_DAYS: crate::units::Days = crate::units::Days::new(60);
/// The fill trend looks this far back.
pub const TREND_DAYS: crate::units::Days = crate::units::Days::new(30);
/// A trend needs samples at least this far apart.
pub const MIN_TREND_DAYS: crate::units::Days = crate::units::Days::new(7);
/// The fill alert fires when a watched tier is projected full within this many days.
pub const FILL_HORIZON_DAYS: crate::units::Days = crate::units::Days::new(90);
/// How many changes a lock follows at most (a chain that loops ends there).
pub const MAX_CHANGE_HOPS: usize = 16;
const DAY: i64 = 86_400;
const MAX_NOTE: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PriceError {
    #[error("{0}")]
    Invalid(String),
}

fn invalid<T>(why: impl Into<String>) -> Result<T, PriceError> {
    Err(PriceError::Invalid(why.into()))
}

/// A tier id as people type it: ` 1 tb ` is `1TB`.
pub fn normalize_id(id: &str) -> String {
    id.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase()
}

/// One tier's prices in one currency, including VAT.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TierPrice {
    /// A month paid monthly; 0 when the tier is sold only yearly.
    pub month_cents: i64,
    /// A year paid at once.
    pub year_cents: i64,
}

/// One tier of a frozen ladder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LadderTier {
    /// The size as people write it (`1TB`): checkouts, drives and issuer keys name it.
    pub id: String,
    /// The quota a drive of this tier gets; the id is always its size.
    pub quota_bytes: i64,
    /// Prices per currency (`EUR`); the ladder's currency is always there.
    pub prices: BTreeMap<String, TierPrice>,
    /// The payment methods this tier takes; empty: every one.
    #[serde(default)]
    pub methods: Vec<String>,
    /// Sold only for 12 or 24 months.
    #[serde(default)]
    pub yearly_only: bool,
    /// The fill monitoring watches this tier (the big ones lose money when they fill up).
    #[serde(default)]
    pub watch_fill: bool,
}

impl LadderTier {
    pub fn price(&self, currency: &str) -> Option<&TierPrice> {
        self.prices.get(currency)
    }

    /// The price of `months` months: the yearly price per 12 months, the monthly price for the
    /// rest. None for a currency the tier lacks, or for months a yearly-only tier does not sell.
    pub fn amount_cents(&self, currency: &str, months: i64) -> Option<i64> {
        amount(self.price(currency)?, self.yearly_only, months)
    }

    /// Whether a checkout may pay this tier with `method`.
    pub fn takes(&self, method: &str) -> bool {
        self.methods.is_empty() || self.methods.iter().any(|m| m == method)
    }

    /// The tier's size in GB.
    pub fn size_gb(&self) -> u64 {
        u64::try_from(self.quota_bytes).unwrap_or(0) / GB
    }
}

fn amount(p: &TierPrice, yearly_only: bool, months: i64) -> Option<i64> {
    if months <= 0 {
        return None;
    }
    let (years, rest) = (months / 12, months % 12);
    if rest != 0 && yearly_only {
        return None;
    }
    years
        .checked_mul(p.year_cents)?
        .checked_add(rest.checked_mul(p.month_cents)?)
}

/// A frozen ladder: one signed version of the fixed tiers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ladder {
    /// Strictly increasing over the signed versions; a draft has 0. Checkouts record it.
    pub version: u64,
    /// The operator's name for it (`default`, `decided`).
    pub name: String,
    /// The currency every tier is priced in (more may be listed).
    pub currency: String,
    /// When new customers start buying from it; none: a draft.
    #[serde(default)]
    pub active_from: Option<i64>,
    /// When it stops pricing new checkouts (the version before takes over); none: until a newer
    /// one starts.
    #[serde(default)]
    pub active_until: Option<i64>,
    /// The tiers in the order they are shown.
    pub tiers: Vec<LadderTier>,
    /// How much of the usable capacity may be sold (1000: all of it, never more).
    pub sell_limit_permille: u32,
    /// The growth alert fires when the sold quota passes this share of the limit.
    pub growth_alert_permille: u32,
    /// The fill alert fires when a watched tier's average fill passes this.
    pub fill_alert_permille: u32,
    /// Where it came from, in words (the parameters it was computed from).
    #[serde(default)]
    pub note: String,
    /// The rate each currency other than the ladder's own was frozen at ([`freeze_currencies`]),
    /// by code: every such price row names the rate that made it. Empty for a euro-only ladder,
    /// whose JSON then has no `rates` at all.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rates: BTreeMap<String, FrozenRate>,
}

/// The rate a currency's prices were frozen at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenRate {
    /// Units of the currency one euro bought, in millionths.
    pub per_eur_micro: i64,
    /// The day of the rate (`2026-10-16`).
    pub date: String,
    /// Who published it.
    pub source: String,
}

fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Ladder {
    pub fn tier(&self, id: &str) -> Option<&LadderTier> {
        let id = normalize_id(id);
        self.tiers.iter().find(|t| t.id == id)
    }

    /// Whether new checkouts buy from this ladder at `now`.
    pub fn is_active(&self, now: i64) -> bool {
        self.active_from.is_some_and(|f| f <= now) && self.active_until.is_none_or(|u| now < u)
    }

    /// Everything the token server relies on: tier ids that are their sizes, prices in range,
    /// known methods, a window that makes sense.
    pub fn validate(&self) -> Result<(), PriceError> {
        if i64::try_from(self.version).is_err() {
            return invalid("the version stays below 2^63");
        }
        if !name_ok(&self.name) {
            return invalid("the name is 1-32 of a-z, 0-9 and -");
        }
        if !ladder::currency_ok(&self.currency) {
            return invalid("the currency is like EUR");
        }
        match (self.active_from, self.active_until) {
            (None, Some(_)) => return invalid("an end needs a start"),
            (Some(f), Some(u)) if u <= f => return invalid("the end is before the start"),
            _ => {}
        }
        if self.tiers.is_empty() || self.tiers.len() > MAX_TIERS {
            return invalid(format!("1 to {MAX_TIERS} tiers"));
        }
        for (what, v) in [
            ("the sell limit", self.sell_limit_permille),
            ("the growth alert", self.growth_alert_permille),
            ("the fill alert", self.fill_alert_permille),
        ] {
            if !(1..=1000).contains(&v) {
                return invalid(format!("{what} is 1 to 1000 permille"));
            }
        }
        if self.note.len() > MAX_NOTE {
            return invalid("the note is too long");
        }
        self.rates_ok()?;
        let mut ids = BTreeSet::new();
        for t in &self.tiers {
            tier_ok(t, &self.currency, &self.rates)?;
            if !ids.insert(t.id.as_str()) {
                return invalid(format!("tier {} is listed twice", t.id));
            }
        }
        Ok(())
    }

    /// Frozen rates belong to a euro ladder, each to a currency some tier is priced in.
    fn rates_ok(&self) -> Result<(), PriceError> {
        if self.rates.is_empty() {
            return Ok(());
        }
        if self.currency != "EUR" {
            return invalid(
                "frozen rates are rates against the euro: the ladder's currency is EUR",
            );
        }
        for (code, r) in &self.rates {
            if !ladder::currency_ok(code) || *code == self.currency {
                return invalid(format!("a rate for {code:?}"));
            }
            if r.per_eur_micro <= 0
                || r.date.len() != 10
                || r.source.is_empty()
                || r.source.len() > MAX_SOURCE
            {
                return invalid(format!(
                    "the rate of {code} is not a rate with a day and a source"
                ));
            }
            if !self.tiers.iter().any(|t| t.prices.contains_key(code)) {
                return invalid(format!("a rate for {code}, in which no tier is priced"));
            }
        }
        Ok(())
    }
}

/// The price range of `currency`: the euro range converted at its frozen rate, the fixed range
/// for the ladder's own currency; none for a currency without a rate.
fn range_of(
    currency: &str,
    base: &str,
    rates: &BTreeMap<String, FrozenRate>,
) -> Option<(i64, i64)> {
    if currency == base {
        return Some((MIN_PRICE_CENTS, MAX_PRICE_CENTS));
    }
    // the rates are per euro: the euro's own is one, never frozen
    let rate = if currency == "EUR" {
        MICRO
    } else {
        rates.get(currency)?.per_eur_micro
    };
    let at = |cents: i64| convert_minor(cents, "EUR", MICRO, currency, rate);
    Some((at(MIN_PRICE_CENTS)?, at(MAX_PRICE_CENTS)?))
}

fn tier_ok(
    t: &LadderTier,
    currency: &str,
    rates: &BTreeMap<String, FrozenRate>,
) -> Result<(), PriceError> {
    let id = &t.id;
    let bytes = u64::try_from(t.quota_bytes).unwrap_or(0);
    let gb = u32::try_from(bytes / GB).unwrap_or(0);
    if bytes == 0 || bytes % GB != 0 || gb == 0 || ladder::size_id(gb) != *id {
        return invalid(format!("tier {id}: its id is its size in whole GB or TB"));
    }
    if t.prices.is_empty() || t.prices.len() > MAX_CURRENCIES {
        return invalid(format!("tier {id}: 1 to {MAX_CURRENCIES} currencies"));
    }
    if !t.prices.contains_key(currency) {
        return invalid(format!("tier {id}: no price in {currency}"));
    }
    for (cur, p) in &t.prices {
        if !ladder::currency_ok(cur) {
            return invalid(format!("tier {id}: {cur:?} is not a currency"));
        }
        let Some((min, max)) = range_of(cur, currency, rates) else {
            return invalid(format!("tier {id}: the {cur} prices name no frozen rate"));
        };
        let range = min..=max;
        if !range.contains(&p.year_cents) {
            return invalid(format!("tier {id}: the yearly price is out of range"));
        }
        let month_ok = if t.yearly_only {
            p.month_cents == 0
        } else {
            range.contains(&p.month_cents)
        };
        if !month_ok {
            return invalid(format!(
                "tier {id}: the monthly price is out of range (0 when sold only yearly)"
            ));
        }
    }
    let mut seen = BTreeSet::new();
    for m in &t.methods {
        if !METHODS.contains(&m.as_str()) || !seen.insert(m.as_str()) {
            return invalid(format!(
                "tier {id}: method {m:?} is unknown or listed twice"
            ));
        }
    }
    Ok(())
}

/// The canonical bytes of a ladder: what its signature and hash cover.
pub fn canonical(l: &Ladder) -> Vec<u8> {
    let mut m = Msg::new("price_ladders")
        .int(i64::try_from(l.version).unwrap_or(-1))
        .text(&l.name)
        .text(&l.currency)
        .opt_int(l.active_from)
        .opt_int(l.active_until)
        .int(i64::from(l.sell_limit_permille))
        .int(i64::from(l.growth_alert_permille))
        .int(i64::from(l.fill_alert_permille))
        .text(&l.note)
        .int(l.tiers.len() as i64);
    for t in &l.tiers {
        m = m
            .text(&t.id)
            .int(t.quota_bytes)
            .int(i64::from(t.yearly_only))
            .int(i64::from(t.watch_fill))
            .int(t.methods.len() as i64);
        for method in &t.methods {
            m = m.text(method);
        }
        m = m.int(t.prices.len() as i64);
        for (cur, p) in &t.prices {
            m = m.text(cur).int(p.month_cents).int(p.year_cents);
        }
    }
    // a ladder without frozen rates keeps the bytes it was always signed with
    if !l.rates.is_empty() {
        m = m.int(l.rates.len() as i64);
        for (cur, r) in &l.rates {
            m = m
                .text(cur)
                .int(r.per_eur_micro)
                .text(&r.date)
                .text(&r.source);
        }
    }
    m.bytes()
}

/// `l` (a euro ladder) priced in `currencies` too: each tier's euro row converted with `conv`
/// and rounded to the currency's price point, each currency's rate recorded. Every row comes
/// from the euro row, so freezing again never compounds a rounding; a currency not named loses
/// its row. A month of a yearly-only tier stays 0.
pub fn freeze_currencies(
    l: &Ladder,
    conv: &CurrencyConverter,
    currencies: &[String],
) -> Result<Ladder, PriceError> {
    if l.currency != "EUR" {
        return invalid("only a ladder in euros is frozen into other currencies");
    }
    let mut out = l.clone();
    out.rates = BTreeMap::new();
    for t in out.tiers.iter_mut() {
        t.prices.retain(|cur, _| *cur == l.currency);
    }
    for cur in currencies.iter().filter(|c| **c != l.currency) {
        let rate = conv
            .rate(cur)
            .ok_or_else(|| PriceError::Invalid(format!("no exchange rate for {cur}")))?;
        for t in out.tiers.iter_mut() {
            let Some(base) = t.prices.get(&l.currency).cloned() else {
                return invalid(format!("tier {}: no price in {}", t.id, l.currency));
            };
            let point = |cents: i64| -> Result<i64, PriceError> {
                if cents == 0 {
                    return Ok(0);
                }
                conv.price_point(&Amount::new(&l.currency, cents), cur)
                    .map(|a| a.minor)
                    .map_err(|e| PriceError::Invalid(e.to_string()))
            };
            let frozen = TierPrice {
                month_cents: point(base.month_cents)?,
                year_cents: point(base.year_cents)?,
            };
            t.prices.insert(cur.clone(), frozen);
        }
        out.rates.insert(
            cur.clone(),
            FrozenRate {
                per_eur_micro: rate.per_eur_micro,
                date: rate.date.clone(),
                source: rate.source.clone(),
            },
        );
    }
    out.validate()?;
    Ok(out)
}

/// Hex BLAKE3 of a ladder's canonical bytes.
pub fn ladder_hash_hex(l: &Ladder) -> String {
    crate::hex(blake3::hash(&canonical(l)).as_bytes())
}

/// One signed row of `price_ladders`, `competitor_tables` or `price_changes`. `version` is the
/// ladder's or table's version, or the change's id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedRow {
    pub version: u64,
    /// The document as JSON.
    pub body: String,
    /// Hex BLAKE3 of the canonical bytes.
    pub hash: String,
    /// The operator key's generation; none on a row nobody signed.
    pub key_gen: Option<u32>,
    /// Ed25519 over the canonical bytes, base64.
    pub sig: Option<String>,
    pub created_at: i64,
}

pub type LadderRow = SignedRow;
pub type ChangeRow = SignedRow;
pub type CompetitorRow = SignedRow;

fn sign_row(key: &MapKey, version: u64, body: String, bytes: &[u8], now: i64) -> SignedRow {
    SignedRow {
        version,
        body,
        hash: crate::hex(blake3::hash(bytes).as_bytes()),
        key_gen: Some(key.gen),
        sig: Some(key.sign_bytes(bytes)),
        created_at: now,
    }
}

fn to_json<T: Serialize>(doc: &T) -> Result<String, PriceError> {
    serde_json::to_string(doc).map_err(|e| PriceError::Invalid(format!("not JSON: {e}")))
}

fn parse_json<T: DeserializeOwned>(body: &str) -> Result<T, PriceError> {
    if body.len() > MAX_BODY {
        return invalid(format!("the body is longer than {MAX_BODY} bytes"));
    }
    serde_json::from_str(body).map_err(|e| PriceError::Invalid(format!("not a document: {e}")))
}

/// The checks every signed row passes, in the order a node checks a map row: something
/// trusted, a signature, a body that parses, the right row, the hash, a trusted and current key,
/// a signature that verifies.
fn verify_signed<T>(
    trust: &Trust,
    row: &SignedRow,
    now: i64,
    parse: impl Fn(&str) -> Result<T, PriceError>,
    canonical: impl Fn(&T) -> Vec<u8>,
    version: impl Fn(&T) -> u64,
) -> Result<T, Refusal> {
    if trust.trusted.is_empty() {
        return Err(Refusal::NoTrustedKey);
    }
    let sig = row.sig.as_deref().filter(|s| !s.trim().is_empty());
    let (Some(gen), Some(sig)) = (row.key_gen, sig) else {
        return Err(Refusal::Unsigned);
    };
    let doc = parse(&row.body).map_err(|e| Refusal::BadBody { why: e.to_string() })?;
    if version(&doc) != row.version {
        return Err(Refusal::WrongRow {
            why: format!("the row says {}, its body {}", row.version, version(&doc)),
        });
    }
    let bytes = canonical(&doc);
    let hash = crate::hex(blake3::hash(&bytes).as_bytes());
    if !crate::ct_eq(hash.as_bytes(), row.hash.trim().as_bytes()) {
        return Err(Refusal::HashMismatch);
    }
    let Some(pin) = trust.pin(gen) else {
        return Err(Refusal::UntrustedKey { key_gen: gen });
    };
    if ed::verify_b64(&pin.pubkey, &bytes, sig.trim()).is_err() {
        return Err(Refusal::BadSignature { key_gen: gen });
    }
    if !trust.accepts(gen, now, KEY_OVERLAP_SECS.to_i64()) {
        return Err(Refusal::RetiredKey { key_gen: gen });
    }
    Ok(doc)
}

impl SignedRow {
    /// The ladder in the row, parsed and checked (not the signature: see [`verify_ladder`]).
    pub fn ladder(&self) -> Result<Ladder, PriceError> {
        let l: Ladder = parse_json(&self.body)?;
        l.validate()?;
        Ok(l)
    }
}

/// The signed row of a ladder. A draft (no start) or an invalid ladder is never signed.
pub fn sign_ladder(key: &MapKey, l: &Ladder, now: i64) -> Result<LadderRow, PriceError> {
    l.validate()?;
    if l.version == 0 || l.active_from.is_none() {
        return invalid("a signed ladder has a version from 1 and a start");
    }
    Ok(sign_row(key, l.version, to_json(l)?, &canonical(l), now))
}

/// A ladder row's ladder, if the operator's key signed exactly it.
pub fn verify_ladder(trust: &Trust, row: &LadderRow, now: i64) -> Result<Ladder, Refusal> {
    verify_signed(
        trust,
        row,
        now,
        |b| {
            let l: Ladder = parse_json(b)?;
            l.validate()?;
            Ok(l)
        },
        canonical,
        |l| l.version,
    )
}

/// What a new version must keep of the ones before: a higher version, and the quota of every
/// tier id it shares with them.
pub fn check_successor(prev: &[Ladder], next: &Ladder) -> Result<(), PriceError> {
    if let Some(top) = prev.iter().map(|l| l.version).max() {
        if next.version <= top {
            return invalid(format!(
                "version {} is not above version {top}",
                next.version
            ));
        }
    }
    for t in &next.tiers {
        for l in prev {
            if let Some(old) = l.tier(&t.id) {
                if old.quota_bytes != t.quota_bytes {
                    return invalid(format!(
                        "tier {} had {} bytes in version {}",
                        t.id, old.quota_bytes, l.version
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The canonical bytes of a competitor table.
pub fn competitors_canonical(c: &Competitors) -> Vec<u8> {
    let mut m = Msg::new("competitor_tables")
        .int(i64::try_from(c.version).unwrap_or(-1))
        .text(&c.read_on)
        .text(&c.note)
        .int(c.plans.len() as i64);
    for p in &c.plans {
        m = m
            .text(&p.provider)
            .text(&p.plan)
            .int(i64::from(p.size_gb))
            .opt_int(p.month_cents)
            .opt_int(p.year_cents)
            .text(&p.currency)
            .text(&p.read_on)
            .text(&p.source);
    }
    m.bytes()
}

pub fn sign_competitors(
    key: &MapKey,
    c: &Competitors,
    now: i64,
) -> Result<CompetitorRow, PriceError> {
    c.validate()
        .map_err(|e| PriceError::Invalid(e.to_string()))?;
    if c.version == 0 {
        return invalid("a signed competitor table has a version from 1");
    }
    Ok(sign_row(
        key,
        c.version,
        to_json(c)?,
        &competitors_canonical(c),
        now,
    ))
}

pub fn verify_competitors(
    trust: &Trust,
    row: &CompetitorRow,
    now: i64,
) -> Result<Competitors, Refusal> {
    verify_signed(
        trust,
        row,
        now,
        |b| {
            let c: Competitors = parse_json(b)?;
            c.validate()
                .map_err(|e| PriceError::Invalid(e.to_string()))?;
            Ok(c)
        },
        competitors_canonical,
        |c| c.version,
    )
}

/// The operator's schedule for existing customers: from `effective_at` on, renewals of
/// checkouts that locked `from_version` pay `to_version`'s prices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceChange {
    pub id: u64,
    pub from_version: u64,
    pub to_version: u64,
    /// The tiers it moves; empty: every tier of `from_version`.
    #[serde(default)]
    pub tiers: Vec<String>,
    /// When the customers were told (AzDrive shows it from then on).
    pub announced_at: i64,
    pub effective_at: i64,
    #[serde(default)]
    pub note: String,
}

impl PriceChange {
    pub fn covers(&self, tier: &str) -> bool {
        self.tiers.is_empty() || self.tiers.iter().any(|t| t == tier)
    }

    pub fn validate(&self) -> Result<(), PriceError> {
        if i64::try_from(self.id).is_err() || self.id == 0 {
            return invalid("the id is 1 to 2^63");
        }
        if self.from_version == self.to_version {
            return invalid("a change moves to another version");
        }
        if self.tiers.len() > MAX_TIERS {
            return invalid(format!("at most {MAX_TIERS} tiers"));
        }
        let mut seen = BTreeSet::new();
        for t in &self.tiers {
            if normalize_id(t) != *t || !seen.insert(t.as_str()) {
                return invalid(format!("tier {t:?} is not an id or is listed twice"));
            }
        }
        if self.effective_at < self.announced_at {
            return invalid("it takes effect before it is announced");
        }
        if self.note.len() > MAX_NOTE {
            return invalid("the note is too long");
        }
        Ok(())
    }
}

/// Whether moving a customer of `from` to `to` costs them more (or ends a price they have).
fn raises(from: &LadderTier, to: Option<&LadderTier>) -> bool {
    let Some(to) = to else {
        return true;
    };
    from.prices.iter().any(|(cur, p)| match to.price(cur) {
        None => true,
        Some(q) => {
            q.year_cents > p.year_cents
                || (!from.yearly_only && (to.yearly_only || q.month_cents > p.month_cents))
        }
    })
}

/// A change between the two versions it names: the tiers it names exist, and a change that
/// costs anyone more takes effect [`NOTICE_DAYS`] after its announcement at the earliest.
pub fn check_change(c: &PriceChange, from: &Ladder, to: &Ladder) -> Result<(), PriceError> {
    c.validate()?;
    if from.version != c.from_version || to.version != c.to_version {
        return invalid("the change names other versions");
    }
    for t in &c.tiers {
        if from.tier(t).is_none() {
            return invalid(format!("version {} has no tier {t}", from.version));
        }
    }
    let more = from
        .tiers
        .iter()
        .filter(|t| c.covers(&t.id))
        .any(|t| raises(t, to.tier(&t.id)));
    if more && c.effective_at.saturating_sub(c.announced_at) < NOTICE_DAYS.to_i64() * DAY {
        return invalid(format!(
            "it costs customers more, so it takes effect at least {NOTICE_DAYS} days after its announcement", NOTICE_DAYS = NOTICE_DAYS.get()
        ));
    }
    Ok(())
}

pub fn change_canonical(c: &PriceChange) -> Vec<u8> {
    let mut m = Msg::new("price_changes")
        .int(i64::try_from(c.id).unwrap_or(-1))
        .int(i64::try_from(c.from_version).unwrap_or(-1))
        .int(i64::try_from(c.to_version).unwrap_or(-1))
        .int(c.tiers.len() as i64);
    for t in &c.tiers {
        m = m.text(t);
    }
    m.int(c.announced_at)
        .int(c.effective_at)
        .text(&c.note)
        .bytes()
}

pub fn sign_change(key: &MapKey, c: &PriceChange, now: i64) -> Result<ChangeRow, PriceError> {
    c.validate()?;
    Ok(sign_row(key, c.id, to_json(c)?, &change_canonical(c), now))
}

pub fn verify_change(trust: &Trust, row: &ChangeRow, now: i64) -> Result<PriceChange, Refusal> {
    verify_signed(
        trust,
        row,
        now,
        |b| {
            let c: PriceChange = parse_json(b)?;
            c.validate()?;
            Ok(c)
        },
        change_canonical,
        |c| c.id,
    )
}

/// A row that did not count, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowRefusal {
    /// `price_ladders` or `price_changes`.
    pub table: String,
    pub id: u64,
    pub refusal: Refusal,
}

/// A price a renewal pays under a lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locked {
    /// The version whose price it pays.
    pub version: u64,
    pub price: TierPrice,
    /// Whether only years are sold at this price.
    pub yearly_only: bool,
    /// The announced change that moves it next, as AzDrive shows it.
    pub next: Option<Next>,
    /// When an announced change ends this tier's price altogether (the customer picks another).
    pub ends_at: Option<i64>,
}

impl Locked {
    pub fn amount_cents(&self, months: i64) -> Option<i64> {
        amount(&self.price, self.yearly_only, months)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Next {
    pub version: u64,
    pub price: TierPrice,
    pub effective_at: i64,
}

/// Every signed version and change that verified, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Book {
    pub ladders: Vec<Ladder>,
    pub changes: Vec<PriceChange>,
}

impl Book {
    /// The book of what Turso lists: every row verified ([`verify_ladder`], [`verify_change`]),
    /// each version checked against the ones before it ([`check_successor`]), each change
    /// against its versions ([`check_change`]). What fails is left out and reported; the versions
    /// before it stay, so a bad newest row falls back to the last good one.
    pub fn from_rows(
        trust: &Trust,
        ladders: &[LadderRow],
        changes: &[ChangeRow],
        now: i64,
    ) -> (Book, Vec<RowRefusal>) {
        let mut refused = Vec::new();
        let mut book = Book::default();
        let refuse = |table: &str, id: u64, refusal: Refusal| RowRefusal {
            table: table.to_string(),
            id,
            refusal,
        };
        let mut rows: Vec<&LadderRow> = ladders.iter().take(MAX_ROWS).collect();
        rows.sort_by_key(|r| r.version);
        for r in rows {
            let checked = verify_ladder(trust, r, now).and_then(|l| {
                check_successor(&book.ladders, &l)
                    .map(|()| l)
                    .map_err(|e| Refusal::BadBody { why: e.to_string() })
            });
            match checked {
                Ok(l) => book.ladders.push(l),
                Err(refusal) => refused.push(refuse("price_ladders", r.version, refusal)),
            }
        }
        let mut rows: Vec<&ChangeRow> = changes.iter().take(MAX_ROWS).collect();
        rows.sort_by_key(|r| r.version);
        for r in rows {
            let checked = verify_change(trust, r, now).and_then(|c| {
                let fits = match (book.version(c.from_version), book.version(c.to_version)) {
                    (Some(from), Some(to)) => check_change(&c, from, to),
                    _ => invalid("it names a version that is not signed"),
                };
                let twice = book.changes.iter().any(|o| o.id == c.id);
                match (fits, twice) {
                    (Ok(()), false) => Ok(c),
                    (Err(e), _) => Err(Refusal::BadBody { why: e.to_string() }),
                    (Ok(()), true) => Err(Refusal::BadBody {
                        why: format!("change {} is listed twice", c.id),
                    }),
                }
            });
            match checked {
                Ok(c) => book.changes.push(c),
                Err(refusal) => refused.push(refuse("price_changes", r.version, refusal)),
            }
        }
        (book, refused)
    }

    pub fn version(&self, v: u64) -> Option<&Ladder> {
        self.ladders.iter().find(|l| l.version == v)
    }

    /// The newest signed version.
    pub fn newest(&self) -> Option<&Ladder> {
        self.ladders.iter().max_by_key(|l| l.version)
    }

    /// The ladder new checkouts buy from at `now`: of those in their window, the one that
    /// started last (the higher version on a tie).
    pub fn active(&self, now: i64) -> Option<&Ladder> {
        self.ladders
            .iter()
            .filter(|l| l.is_active(now))
            .max_by_key(|l| (l.active_from, l.version))
    }

    /// Every tier id of every version: the issuer keys a year needs.
    pub fn tier_ids(&self) -> BTreeSet<String> {
        self.ladders
            .iter()
            .flat_map(|l| l.tiers.iter().map(|t| t.id.clone()))
            .collect()
    }

    /// A tier as the newest version that has it describes it (its quota never changes).
    pub fn tier_anywhere(&self, id: &str) -> Option<&LadderTier> {
        let mut by_version: Vec<&Ladder> = self.ladders.iter().collect();
        by_version.sort_by_key(|l| std::cmp::Reverse(l.version));
        by_version.into_iter().find_map(|l| l.tier(id))
    }

    fn next_change(
        &self,
        version: u64,
        tier: &str,
        effective: bool,
        now: i64,
    ) -> Option<&PriceChange> {
        self.changes
            .iter()
            .filter(|c| c.from_version == version && c.covers(tier))
            .filter(|c| {
                if effective {
                    c.effective_at <= now
                } else {
                    c.announced_at <= now && now < c.effective_at
                }
            })
            .min_by_key(|c| (c.effective_at, c.id))
    }

    /// What a renewal of `tier` locked at `version` pays at `now`: the version its changes have
    /// moved it to by then, or today's price where that is lower. None when the tier's price
    /// ended (a change moved it to a version without the tier).
    pub fn locked(&self, version: u64, tier: &str, currency: &str, now: i64) -> Option<Locked> {
        let id = normalize_id(tier);
        let mut v = version;
        for _ in 0..MAX_CHANGE_HOPS {
            match self.next_change(v, &id, true, now) {
                Some(c) => v = c.to_version,
                None => break,
            }
        }
        let held_tier = self.version(v)?.tier(&id)?;
        let held = held_tier.price(currency)?.clone();
        let mut out = Locked {
            version: v,
            price: held.clone(),
            yearly_only: held_tier.yearly_only,
            next: None,
            ends_at: None,
        };
        if let Some(c) = self.next_change(v, &id, false, now) {
            let to = self.version(c.to_version).and_then(|l| l.tier(&id));
            match to.and_then(|t| t.price(currency)) {
                Some(p) => {
                    out.next = Some(Next {
                        version: c.to_version,
                        price: p.clone(),
                        effective_at: c.effective_at,
                    })
                }
                None => out.ends_at = Some(c.effective_at),
            }
        }
        // today's price where it is lower: a lock never costs more than a new customer pays
        let current = self.active(now).and_then(|l| {
            let t = l.tier(&id)?;
            Some((l.version, t.yearly_only, t.price(currency)?.clone()))
        });
        if let Some((cv, cur_yearly_only, cur)) = current {
            let year = cur.year_cents.min(held.year_cents);
            let month = if !held_tier.yearly_only && !cur_yearly_only {
                cur.month_cents.min(held.month_cents)
            } else {
                held.month_cents
            };
            if year == cur.year_cents && (held_tier.yearly_only || month == cur.month_cents) {
                out.version = cv;
            }
            out.price = TierPrice {
                month_cents: month,
                year_cents: year,
            };
        }
        Some(out)
    }

    /// The changes announced and not yet in effect at `now`: what AzDrive shows.
    pub fn scheduled(&self, now: i64) -> Vec<&PriceChange> {
        self.changes
            .iter()
            .filter(|c| c.announced_at <= now && now < c.effective_at)
            .collect()
    }
}

/// What the current signed cluster map can hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capacity {
    pub cluster: String,
    pub epoch: u64,
    /// The map's rule by name (`one-server`, `three-dcs`): the stage.
    pub stage: String,
    /// Disks that take data (`In`, weight above 0).
    pub in_disks: usize,
    pub raw_bytes: u64,
    /// 4 of every 6 shards are data: what customers can store at most.
    pub usable_bytes: u64,
}

/// The capacity of a map: the disks that take data, 4/6 of their raw size.
pub fn capacity_of(map: &ClusterMap) -> Capacity {
    let taking = map.disks.iter().filter(|k| k.weight() > 0);
    let (mut disks, mut gb) = (0usize, 0u128);
    for k in taking {
        disks += 1;
        gb += u128::from(k.capacity_gb);
    }
    let raw = gb * u128::from(GB);
    let usable = raw * crate::placement::DATA_SHARDS as u128 / crate::placement::SHARDS as u128;
    Capacity {
        cluster: map.cluster.clone(),
        epoch: map.epoch,
        stage: map.rule.name().to_string(),
        in_disks: disks,
        raw_bytes: u64::try_from(raw).unwrap_or(u64::MAX),
        usable_bytes: u64::try_from(usable).unwrap_or(u64::MAX),
    }
}

/// The quota sold in one tier: live drives, the pool's unsold ones not counted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoldTier {
    pub drives: u64,
    pub quota_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sold {
    pub tiers: BTreeMap<String, SoldTier>,
}

impl Sold {
    pub fn total(&self) -> u64 {
        self.tiers
            .values()
            .fold(0u64, |a, t| a.saturating_add(t.quota_bytes))
    }
}

/// Why a tier is not sold now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Closed {
    /// Its full quota does not fit what is left of the capacity.
    CapacityFull,
    /// No signed cluster map verified: nothing is sold blind.
    CapacityUnknown,
    /// The active ladder has no such tier.
    NotSold,
    /// The token server cannot issue the tier's period tokens yet (no issuer key for the year).
    NotReady,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "state", content = "reason")]
pub enum TierState {
    Open,
    Closed(Closed),
}

/// The capacity gate at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gate {
    pub capacity_known: bool,
    /// What may be sold: the usable capacity times the ladder's sell limit.
    pub limit_bytes: u64,
    pub sold_bytes: u64,
    pub free_bytes: u64,
    /// Sold against the limit.
    pub used_permille: u32,
    /// The sold quota passed the ladder's growth alert: order capacity.
    pub growth_alert: bool,
    pub tiers: BTreeMap<String, TierState>,
}

impl Gate {
    pub fn state(&self, tier: &str) -> TierState {
        self.tiers
            .get(&normalize_id(tier))
            .copied()
            .unwrap_or(TierState::Closed(Closed::NotSold))
    }

    pub fn open(&self, tier: &str) -> bool {
        self.state(tier) == TierState::Open
    }
}

/// The gate for `ladder`'s tiers: each open while the sold quota plus its full quota stays within
/// the limit; all closed without a capacity.
pub fn gate(ladder: &Ladder, capacity: Option<&Capacity>, sold: &Sold) -> Gate {
    let sold_bytes = sold.total();
    let Some(c) = capacity else {
        return Gate {
            capacity_known: false,
            limit_bytes: 0,
            sold_bytes,
            free_bytes: 0,
            used_permille: 0,
            growth_alert: false,
            tiers: ladder
                .tiers
                .iter()
                .map(|t| (t.id.clone(), TierState::Closed(Closed::CapacityUnknown)))
                .collect(),
        };
    };
    let limit =
        u128::from(c.usable_bytes) * u128::from(ladder.sell_limit_permille.min(1000)) / 1000;
    let limit = u64::try_from(limit).unwrap_or(u64::MAX);
    let used = crate::placement::balance::permille(sold_bytes, limit);
    let tiers = ladder
        .tiers
        .iter()
        .map(|t| {
            let q = u64::try_from(t.quota_bytes).unwrap_or(u64::MAX);
            let fits = sold_bytes.checked_add(q).is_some_and(|s| s <= limit);
            let state = if fits {
                TierState::Open
            } else {
                TierState::Closed(Closed::CapacityFull)
            };
            (t.id.clone(), state)
        })
        .collect();
    Gate {
        capacity_known: true,
        limit_bytes: limit,
        sold_bytes,
        free_bytes: limit.saturating_sub(sold_bytes),
        used_permille: used,
        growth_alert: used >= ladder.growth_alert_permille,
        tiers,
    }
}

/// One tier's stored bytes against its sold quota at one time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FillSample {
    pub at: i64,
    pub stored_bytes: u64,
    pub quota_bytes: u64,
}

/// Where a tier's fill is and where it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FillTrend {
    pub permille: u32,
    /// The change over the last 30 days (projected from the samples' span).
    pub per_30_days_permille: i64,
    /// When it reaches 100 % at that pace; none when it does not rise.
    pub days_to_full: Option<i64>,
}

/// The fill now (the newest sample) and its pace against the sample nearest to 30 days before,
/// at least a week older.
pub fn fill_trend(samples: &[FillSample], now: i64) -> Option<FillTrend> {
    let last = samples
        .iter()
        .filter(|s| s.at <= now && s.quota_bytes > 0)
        .max_by_key(|s| s.at)?;
    let p_now = crate::placement::balance::permille(last.stored_bytes, last.quota_bytes);
    let target = last.at - TREND_DAYS.to_i64() * DAY;
    let base = samples
        .iter()
        .filter(|s| s.quota_bytes > 0 && s.at <= last.at - MIN_TREND_DAYS.to_i64() * DAY)
        .min_by_key(|s| (s.at - target).abs());
    let (per_30, days) = match base {
        Some(b) => {
            let dt = i128::from(last.at - b.at);
            let dp = i128::from(p_now)
                - i128::from(crate::placement::balance::permille(
                    b.stored_bytes,
                    b.quota_bytes,
                ));
            let per_30 = dp * i128::from(TREND_DAYS.to_i64() * DAY) / dt.max(1);
            let days = if dp > 0 {
                let left = i128::from(1000u32.saturating_sub(p_now));
                Some(left * dt / (dp * i128::from(DAY)))
            } else {
                None
            };
            (per_30, days)
        }
        None => (0, None),
    };
    let to_i64 = |x: i128| i64::try_from(x).unwrap_or(i64::MAX);
    Some(FillTrend {
        permille: p_now,
        per_30_days_permille: to_i64(per_30),
        days_to_full: days.map(to_i64),
    })
}

/// Whether a watched tier's fill needs the operator: past the ladder's fill alert, or full
/// within [`FILL_HORIZON_DAYS`] at its pace.
pub fn fill_alert(ladder: &Ladder, t: &FillTrend) -> bool {
    t.permille >= ladder.fill_alert_permille
        || t.days_to_full
            .is_some_and(|d| d <= FILL_HORIZON_DAYS.to_i64())
}

/// The buckets of one quota on one block: what a node reports hourly (`quota_usage`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaClass {
    pub quota_bytes: i64,
    pub buckets: u64,
    pub stored_bytes: u64,
}

/// The most quota classes a node reports: far more than there are tiers.
pub const MAX_QUOTA_CLASSES: usize = 64;

/// Buckets grouped by quota, `(quota, stored bytes)` each: the fill per tier without naming a
/// bucket. Past [`MAX_QUOTA_CLASSES`] the classes with the fewest buckets are dropped.
pub fn quota_classes(buckets: impl IntoIterator<Item = (i64, u64)>) -> Vec<QuotaClass> {
    let mut by: BTreeMap<i64, (u64, u64)> = BTreeMap::new();
    for (quota, stored) in buckets {
        let e = by.entry(quota).or_insert((0, 0));
        e.0 = e.0.saturating_add(1);
        e.1 = e.1.saturating_add(stored);
    }
    let mut out: Vec<QuotaClass> = by
        .into_iter()
        .map(|(quota_bytes, (buckets, stored_bytes))| QuotaClass {
            quota_bytes,
            buckets,
            stored_bytes,
        })
        .collect();
    if out.len() > MAX_QUOTA_CLASSES {
        out.sort_by(|a, b| {
            b.buckets
                .cmp(&a.buckets)
                .then(a.quota_bytes.cmp(&b.quota_bytes))
        });
        out.truncate(MAX_QUOTA_CLASSES);
        out.sort_by_key(|c| c.quota_bytes);
    }
    out
}

fn tier(gb: u32, month: i64, year: i64, yearly_only: bool) -> LadderTier {
    let mut prices = BTreeMap::new();
    prices.insert(
        "EUR".to_string(),
        TierPrice {
            month_cents: month,
            year_cents: year,
        },
    );
    LadderTier {
        id: ladder::size_id(gb),
        quota_bytes: i64::from(gb) * GB as i64,
        prices,
        methods: Vec::new(),
        yearly_only,
        watch_fill: gb >= 1000,
    }
}

fn draft(name: &str, tiers: Vec<LadderTier>, note: &str) -> Ladder {
    Ladder {
        version: 0,
        name: name.to_string(),
        currency: "EUR".to_string(),
        active_from: None,
        active_until: None,
        tiers,
        sell_limit_permille: 1000,
        growth_alert_permille: 700,
        fill_alert_permille: 500,
        note: note.to_string(),
        rates: BTreeMap::new(),
    }
}

/// The drafts a new database is seeded with; which one is signed is the user's call.
pub fn seeds() -> Vec<Ladder> {
    let mut out = Vec::new();
    let params = LadderParams::default();
    if let Ok(rows) = ladder::freeze(&params, &ladder::competitors_2026_10_14()) {
        let tiers = rows
            .iter()
            .map(|r| tier(r.size_gb, r.month_cents, r.year_cents, false))
            .collect();
        out.push(draft(
            "default",
            tiers,
            "Computed by the ladder function from its default parameters and the competitor table of 2026-10-14: no loss at 30 % fill on one server, 25 % under the competitors up to 200 GB, 10 % up to 2 TB, their price above.",
        ));
    }
    let fixed = |rows: &[(u32, i64, i64, bool)]| -> Vec<LadderTier> {
        rows.iter()
            .map(|(gb, m, y, yo)| tier(*gb, *m, *y, *yo))
            .collect()
    };
    out.push(draft(
        "decided",
        fixed(&[
            (100, 149, 1499, false),
            (200, 249, 2499, false),
            (500, 549, 5999, false),
            (1000, 599, 5999, false),
            (2000, 1199, 11_999, false),
            (5000, 2899, 28_900, false),
            (10_000, 5699, 56_900, false),
            (20_000, 10_999, 109_900, false),
        ]),
        "The user's ladder of 2026-10-15: strict up to 500 GB, competitive from 1 TB, monthly and yearly.",
    ));
    out.push(draft(
        "strict",
        fixed(&[
            (100, 149, 1499, false),
            (200, 249, 2499, false),
            (500, 549, 5999, false),
            (1000, 999, 10_999, false),
            (2000, 1999, 21_900, false),
            (5000, 4799, 53_900, false),
            (10_000, 9499, 107_900, false),
            (20_000, 18_900, 214_900, false),
        ]),
        "Every tier a bit profitable at 100 % fill on one server.",
    ));
    out.push(draft(
        "competitive",
        fixed(&[
            (100, 149, 1499, false),
            (200, 249, 2499, false),
            (500, 549, 5999, false),
            (1000, 0, 5999, true),
            (2000, 0, 11_999, true),
            (5000, 0, 28_900, true),
            (10_000, 0, 56_900, true),
            (20_000, 0, 109_900, true),
        ]),
        "Google and iCloud level from 1 TB, sold yearly, as first proposed.",
    ));
    out
}

/// The seed named `name`.
pub fn seed(name: &str) -> Option<Ladder> {
    seeds().into_iter().find(|l| l.name == name)
}
