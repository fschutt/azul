//! The answer of `GET /v1/tiers`, built from what the operator signed: the open and the closed tiers with their prices,
//! the announced price changes, and the signed ladders themselves, so an app checks every price with the operator's key
//! and takes the server's word for none (iso/docs/PRICES.md 2.3 and 2.4).
//!
//! Pure: the database, the clock and the gate's numbers come in. The token server verifies the rows
//! ([`azlin_proto::prices::Book::from_rows`]) before they get here; [`signed_rows`] hands on exactly the rows that
//! verified, never one that was refused.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use azlin_contract::{
    Currency, LadderRef, Months, Prepay, Rfc3339, ScheduledChange, StoredBytes, TierClosed, TierId,
    TierOffer, TierPriceWire,
};
use azlin_proto::placement::prices::{SignedList, SignedPrices};
use azlin_proto::placement::sign::KeyRow;
use azlin_proto::prices::{
    self, Book, Closed, Gate, Ladder, LadderTier, SignedRow, TierPrice, TierState,
};

/// The method of an order paid with cash by post.
pub const CASH: &str = "cash";

/// The rows of `rows` whose ladders are in `book` - which holds verified versions only -, by version, as an app
/// gets them. A row without a signature or a key never is one of them.
pub fn signed_rows(book: &Book, rows: &[SignedRow]) -> BTreeMap<u64, SignedList> {
    rows.iter()
        .filter(|row| book.version(row.version).is_some())
        .filter_map(|row| {
            let signed = SignedList {
                key_gen: row.key_gen?,
                body: row.body.clone(),
                sig: row.sig.clone()?.trim().to_string(),
            };
            Some((row.version, signed))
        })
        .collect()
}

/// The payment methods the server takes (`cash` only where it takes cash by post).
pub fn all_methods(cash: bool) -> Vec<&'static str> {
    prices::METHODS
        .iter()
        .copied()
        .filter(|method| cash || *method != CASH)
        .collect()
}

/// The prices of a ladder tier in the contract's words. A code that is no currency is left out and said in
/// `problems`: a signed ladder names ISO codes only.
pub fn prices_wire(
    prices: &BTreeMap<String, TierPrice>,
    problems: &mut Vec<String>,
) -> BTreeMap<Currency, TierPriceWire> {
    let mut out = BTreeMap::new();
    for (code, price) in prices {
        match Currency::parse(code) {
            Ok(currency) => {
                let wire = TierPriceWire {
                    month_cents: u64::try_from(price.month_cents).unwrap_or(0),
                    year_cents: u64::try_from(price.year_cents).unwrap_or(0),
                };
                out.insert(currency, wire);
            }
            Err(e) => problems.push(e.to_string()),
        }
    }
    out
}

/// A ladder tier as `GET /v1/tiers` offers it, priced in `currency`; `None` (said in `problems`) for a tier whose id
/// or currency the contract cannot carry.
pub fn tier_offer(
    tier: &LadderTier,
    currency: &str,
    cash: bool,
    problems: &mut Vec<String>,
) -> Option<TierOffer> {
    let price = tier.price(currency);
    let methods: Vec<String> = if tier.methods.is_empty() {
        all_methods(cash).into_iter().map(String::from).collect()
    } else {
        tier.methods
            .iter()
            .filter(|method| cash || method.as_str() != CASH)
            .cloned()
            .collect()
    };
    let months: &[i64] = if tier.yearly_only {
        &[12, 24]
    } else {
        &prices::PREPAY_MONTHS
    };
    let prepay = months
        .iter()
        .filter_map(|months| {
            let months = u32::try_from(*months).ok()?;
            Months::try_from(months).ok()
        })
        .collect();
    let (Ok(id), Ok(currency), Ok(prepay)) = (
        TierId::parse(&tier.id),
        Currency::parse(currency),
        Prepay::new(prepay),
    ) else {
        problems.push(format!(
            "the tier {:?} in {currency:?} is not offered: no contract id",
            tier.id
        ));
        return None;
    };
    let cents = |amount: i64| u64::try_from(amount).ok();
    Some(TierOffer {
        id,
        quota: StoredBytes(u64::try_from(tier.quota_bytes).unwrap_or(0)),
        price_cents_month: price
            .filter(|_| !tier.yearly_only)
            .and_then(|price| cents(price.month_cents)),
        price_cents_year: price.and_then(|price| cents(price.year_cents)),
        currency,
        prices: prices_wire(&tier.prices, problems),
        yearly_only: tier.yearly_only,
        methods,
        first_month_free: true,
        prepay,
        closed: None,
        waitlist: false,
        reason: None,
    })
}

/// Why a tier is closed, in the contract's words.
pub fn closed_wire(why: Closed) -> TierClosed {
    match why {
        Closed::CapacityFull => TierClosed::CapacityFull,
        Closed::CapacityUnknown => TierClosed::CapacityUnknown,
        Closed::NotSold => TierClosed::NotSold,
        Closed::NotReady => TierClosed::NotReady,
    }
}

/// The tiers of `ladder` on sale and the closed ones, each priced in `wanted` where the ladder has a row in it, else in
/// the ladder's own currency.
pub fn offers(
    ladder: &Ladder,
    gate: &Gate,
    wanted: Option<&str>,
    cash: bool,
    problems: &mut Vec<String>,
) -> (Vec<TierOffer>, Vec<TierOffer>) {
    let (mut open, mut closed) = (Vec::new(), Vec::new());
    for tier in &ladder.tiers {
        let currency = wanted
            .filter(|wanted| tier.price(wanted).is_some())
            .unwrap_or(ladder.currency.as_str());
        let Some(mut offer) = tier_offer(tier, currency, cash, problems) else {
            continue;
        };
        match gate.state(&tier.id) {
            TierState::Open => open.push(offer),
            TierState::Closed(why) => {
                offer.reason = Some(String::from("temporarily_unavailable"));
                offer.waitlist = true;
                offer.closed = Some(closed_wire(why));
                closed.push(offer);
            }
        }
    }
    (open, closed)
}

/// The announced price changes, with the prices they move each tier to (`None`: the tier's price ends), and the signed
/// ladders those prices are from.
pub fn scheduled_changes(
    book: &Book,
    signed: &BTreeMap<u64, SignedList>,
    now: i64,
    problems: &mut Vec<String>,
) -> (Vec<ScheduledChange>, Vec<SignedList>) {
    let mut changes = Vec::new();
    let mut ladders = BTreeMap::new();
    for change in book.scheduled(now) {
        let from = book.version(change.from_version);
        let to = book.version(change.to_version);
        let mut moves = BTreeMap::new();
        for tier in from.map(|ladder| ladder.tiers.as_slice()).unwrap_or(&[]) {
            let Ok(id) = TierId::parse(&tier.id) else {
                continue;
            };
            if !change.covers(&tier.id) {
                continue;
            }
            let next = to
                .and_then(|ladder| ladder.tier(&tier.id))
                .map(|next| prices_wire(&next.prices, problems));
            moves.insert(id, next);
        }
        if let Some(row) = signed.get(&change.to_version) {
            ladders.insert(change.to_version, row.clone());
        }
        changes.push(ScheduledChange {
            id: change.id,
            from_version: change.from_version,
            to_version: change.to_version,
            announced_at: Rfc3339::from_unix(change.announced_at),
            effective_at: Rfc3339::from_unix(change.effective_at),
            prices: moves,
            note: change.note.clone(),
        });
    }
    (changes, ladders.into_values().collect())
}

/// What the answer says of `ladder`: its version, its currency and its beginning.
pub fn ladder_ref(ladder: &Ladder) -> Option<LadderRef> {
    Currency::parse(&ladder.currency)
        .ok()
        .map(|currency| LadderRef {
            version: ladder.version,
            currency,
            active_from: ladder.active_from.map(Rfc3339::from_unix),
        })
}

/// What an app checks the prices with, also the body of the answer to `price_list`: the signed `ladder`, the ladders that announced
/// changes lead to (`coming`, from [`scheduled_changes`]), and from `keys` the rows of the map keys that signed them. `None` when
/// nobody signed `ladder`, as with the seed of a dev server.
pub fn signed_prices(
    ladder: &Ladder,
    coming: Vec<SignedList>,
    signed: &BTreeMap<u64, SignedList>,
    keys: &[KeyRow],
) -> Option<SignedPrices> {
    let on_sale = signed.get(&ladder.version)?.clone();
    let lists = std::iter::once(on_sale).chain(coming).collect();
    Some(SignedPrices::of(lists, keys))
}

#[cfg(test)]
mod tests;
