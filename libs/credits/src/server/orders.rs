//! What a request asks of a ledger: the checks of its body and the event it becomes. The token
//! server and the sandbox's stand-in both answer by this module, so a body one of them takes the
//! other takes too.

use azlin_contract::{
    credits::{AutoRequest, CreditsRefusal, HoldRequest, LimitChange, RefundRequest, StorageReport, TopupOrder, PACKS},
    minor_digits, Currency,
};

use azul_crypto::rng::{OsRng, Rng};

use super::{config::{Config, MAX_LEASE_S}, Caller};
use crate::{
    amount::{Micros, PER_UNIT},
    day::Day,
    ledger::{
        Actor, AutoRule, Event, Ledger, Limit, RowKind, Scope, Source, StorageDue, HOLD_FACTOR_KNOWN, HOLD_FACTOR_UNKNOWN,
        MAX_LIMIT, MAX_NAME,
    },
    price::Prices,
};

/// A status and the body of a refusal.
pub type Refused = (u16, CreditsRefusal);

#[must_use]
pub fn refused(status: u16, code: &str, message: impl Into<String>) -> Refused {
    (status, CreditsRefusal { code: code.to_string(), message: message.into() })
}

/// A checked top-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub amount: Micros,
    pub currency: Currency,
    pub method: Option<String>,
    pub country: Option<String>,
    pub keep_method: bool,
}

/// Whether `text` is a name: 1 to 128 printable ASCII characters.
#[must_use]
pub fn word(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_NAME && text.bytes().all(|b| b.is_ascii_graphic())
}

/// The registry's id of a way to pay: a card when none is named, and `sepa` for the direct debit.
#[must_use]
pub fn method_id(name: Option<&str>) -> &str {
    match name {
        None => "card",
        Some("sepa") => "sepa_debit",
        Some(other) => other,
    }
}

/// Whether `amount` is one of the packs.
fn is_pack(amount: u64) -> bool {
    PACKS.iter().any(|p| p * PER_UNIT == amount)
}

/// # Errors
/// An amount that is no pack, a currency without prices or another one than the account's, a
/// method or country that does not read, a kept method without the owner.
pub fn topup(order: &TopupOrder, l: &Ledger, config: &Config, owner: bool) -> Result<Order, Refused> {
    if !is_pack(order.amount_micros) {
        return Err(refused(400, "bad_amount", "A top-up is 5, 10, 20, 50 or 100."));
    }
    let currency = match &order.currency {
        Some(c) => Currency::parse(c).map_err(|_| refused(400, "bad_currency", "The currency is EUR or USD."))?,
        None => l.currency().clone(),
    };
    if config.prices_in(&currency).is_none() {
        return Err(refused(400, "bad_currency", format!("No credits in {} here.", currency.as_str())));
    }
    if l.paid() && currency != *l.currency() {
        let message = format!("The account is in {}; a top-up in {} does not fit it.", l.currency().as_str(), currency.as_str());
        return Err(refused(409, "other_currency", message));
    }
    if order.method.as_deref().is_some_and(|m| !word(m)) || order.key.as_deref().is_some_and(|k| !word(k)) {
        return Err(refused(400, "bad_request", "A method or key is 1 to 128 printable ASCII characters."));
    }
    let country = order.country.as_deref().map(str::to_ascii_uppercase);
    if country.as_deref().is_some_and(|c| c.len() != 2 || !c.bytes().all(|b| b.is_ascii_uppercase())) {
        return Err(refused(400, "bad_request", "The country is two letters."));
    }
    if order.keep_method && !owner {
        return Err(refused(403, "owner_only", "Only an owner device keeps a way to pay for the automatic top-up."));
    }
    Ok(Order { amount: Micros(order.amount_micros), currency, method: order.method.clone(), country, keep_method: order.keep_method })
}

/// The event of a limit change by `caller`.
///
/// # Errors
/// A project and a member at once; a member's limit changed by another member.
pub fn limit(change: &LimitChange, device: &str, owner: bool, source: Source) -> Result<Event, Refused> {
    let scope = match (&change.project, &change.member) {
        (Some(_), Some(_)) => return Err(refused(400, "bad_request", "A limit is of a project or of a member.")),
        (Some(p), None) => Scope::Project(p.clone()),
        (None, Some(m)) if owner || m == device => Scope::Member(m.clone()),
        (None, Some(_)) => return Err(refused(403, "owner_only", "Only an owner device changes the limit of another member.")),
        (None, None) => Scope::Account,
    };
    let by = if owner { Actor::Owner } else { Actor::Grant };
    Ok(Event::SetLimit { source, scope, limit: Limit { monthly: Micros(change.monthly_micros), on: change.on }, by })
}

/// The hold of a job: a member's own limit counts, an owner device has none.
///
/// # Errors
/// A lease outside one second to a day, a class without a price, an estimate that overflows.
pub fn hold(req: &HoldRequest, prices: &Prices, device: &str, owner: bool, source: Source) -> Result<Event, Refused> {
    if req.lease_s == 0 || req.lease_s > MAX_LEASE_S {
        return Err(refused(400, "bad_request", "A lease is one second to one day."));
    }
    if prices.class(&req.class).is_none() {
        return Err(refused(400, "unknown_class", "No node of this class is sold here."));
    }
    let estimate = prices
        .run_cost(&req.class, req.cpu_s, req.egress_bytes)
        .ok_or_else(|| refused(400, "bad_request", "The estimate is out of range."))?;
    Ok(Event::Hold {
        source,
        job: req.job.clone(),
        project: req.project.clone(),
        member: (!owner).then(|| device.to_string()),
        estimate,
        factor: if req.known { HOLD_FACTOR_KNOWN } else { HOLD_FACTOR_UNKNOWN },
        min: prices.min_hold(),
    })
}

/// What a run cost by its node's receipt; the ledger takes at most the hold. A receipt outside
/// the numbers costs the whole hold.
#[must_use]
pub fn run_cost(prices: Option<&Prices>, class: &str, cpu_s: u64, egress_bytes: u64) -> Micros {
    prices.and_then(|p| p.run_cost(class, cpu_s, egress_bytes)).unwrap_or(Micros(u64::MAX))
}

/// The largest count of a namespace that is taken: a petabyte. Past it a report is a mistake.
pub const MAX_BYTES: u64 = 1 << 50;

/// A report of stored bytes.
///
/// # Errors
/// A name that is none, or more than [`MAX_BYTES`].
pub fn storage(r: &StorageReport) -> Result<(), Refused> {
    if r.bytes > MAX_BYTES || !word(&r.project) || !word(&r.namespace) {
        return Err(refused(400, "bad_request", "The report is out of range."));
    }
    Ok(())
}

/// The most namespaces an account stores under in a day: they are charged in one movement, and no
/// account makes the work of a thousand.
pub const MAX_NAMES: usize = 1000;

/// The answer to one namespace more than [`MAX_NAMES`].
#[must_use]
pub fn too_many_names() -> Refused {
    refused(409, "too_many_names", format!("This account stores under {MAX_NAMES} names already."))
}

/// The prices of an account's currency.
///
/// # Errors
/// `no_prices`: nothing runs and nothing is stored for a price nobody set.
pub fn prices<'a>(config: &'a Config, currency: &Currency) -> Result<&'a Prices, Refused> {
    config.prices_in(currency).ok_or_else(|| refused(409, "no_prices", "No prices in this currency."))
}

/// The source of a project's day. The name is the customer's and may hold any character, so it is
/// hashed with its length. `part` is the number of the day's namespaces charged before: a report
/// that came late is a charge of its own.
#[must_use]
pub fn storage_source(project: &str, day: u32, part: u64) -> Source {
    Source(format!("storage:{}", super::id_of(&[project.as_bytes(), &day.to_be_bytes(), &part.to_be_bytes()])))
}

/// What the days that are not charged yet cost, for the answer to a report of `project`: a
/// project, a day and all its bytes each.
#[must_use]
pub fn storage_due<'a>(prices: &Prices, project: &str, days: impl Iterator<Item = (&'a str, Day, u64)>) -> StorageDue {
    let mut due = StorageDue::default();
    for (of, day, bytes) in days {
        let cost = prices.storage_day(bytes, day.month().days());
        let add = |sum: Micros| sum.checked_add(cost).unwrap_or(Micros(u64::MAX));
        due.account = add(due.account);
        if of == project {
            due.project = add(due.project);
        }
    }
    due
}

/// What the code of a paid top-up starts with.
pub const CODE: &str = "AZKT-";

/// The code of a new top-up: 128 random bits, and nothing of the top-up's id, which stands in
/// addresses and logs. Only the machine that ordered the top-up is told it.
///
/// # Errors
/// 500 when the system gives no randomness.
pub fn redeem_code() -> Result<String, Refused> {
    let mut random = [0u8; 16];
    OsRng.fill(&mut random).map_err(|_| refused(500, "internal", "The system gives no randomness."))?;
    Ok(format!("{CODE}{}", super::hex(&random)))
}

/// Whether `given` is the code `kept`, in the same time wherever they differ.
#[must_use]
pub fn same_code(kept: &str, given: &str) -> bool {
    azul_crypto::ct::ct_eq(kept.as_bytes(), given.as_bytes())
}

/// The answer to another wish to refund a top-up that was refunded: `paid` went back.
#[must_use]
pub fn refunded(paid: Micros, currency: &str) -> Refused {
    refused(409, "refunded", format!("This top-up was refunded: {} {currency} went back.", paid.text(2, crate::Round::Down)))
}

/// Whether a change of a limit that counted before is the one asked for now: a key names one.
///
/// # Errors
/// `key_reused`.
pub fn same_limit(event: &Event, kind: &str, subject: &str, amount: Micros) -> Result<(), Refused> {
    let Event::SetLimit { scope, limit, .. } = event else {
        return Ok(());
    };
    let row = RowKind::Limit { scope: scope.clone(), on: limit.on };
    if (row.name(), row.subject().as_str(), limit.monthly) == (kind, subject, amount) {
        return Ok(());
    }
    Err(refused(422, "key_reused", "This key named another change."))
}

/// The rule of an automatic top-up.
///
/// # Errors
/// Switched on with an amount that is no pack, or with amounts above the largest limit.
pub fn auto(req: &AutoRequest) -> Result<AutoRule, Refused> {
    if !req.on {
        return Ok(AutoRule::default());
    }
    if !is_pack(req.amount_micros) {
        return Err(refused(400, "bad_amount", "An automatic top-up is 5, 10, 20, 50 or 100."));
    }
    if req.below_micros > MAX_LIMIT.0 || req.month_max_micros > MAX_LIMIT.0 {
        return Err(refused(400, "bad_request", "The amounts are out of range."));
    }
    Ok(AutoRule { on: true, below: Micros(req.below_micros), amount: Micros(req.amount_micros), month_max: Micros(req.month_max_micros) })
}

/// How a refund is split.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    /// What leaves the balance.
    pub amount: Micros,
    /// What goes back to the payer.
    pub paid: Micros,
    /// What the provider keeps.
    pub fee: Micros,
}

/// The refund of a top-up that still stands at `worth` in the account.
///
/// # Errors
/// An amount with a part of a cent, above what the top-up is worth or what is available, or that
/// the fee eats up.
pub fn refund(req: &RefundRequest, worth: Micros, l: &Ledger, config: &Config) -> Result<Split, Refused> {
    let digits = minor_digits(l.currency().as_str());
    let amount = Micros(req.amount_micros);
    let whole = Micros::from_minor(amount.to_minor(digits, crate::Round::Down), digits);
    if amount == Micros::ZERO || whole != Some(amount) {
        return Err(refused(400, "bad_amount", "A refund is a whole number of cents."));
    }
    if amount > worth || amount > l.available() {
        let most = worth.min(l.available()).text(2, crate::Round::Down);
        return Err(refused(409, "above_available", format!("At most {most} {} of this top-up can go back.", l.currency().as_str())));
    }
    let fee = config.refund_fee.on(amount, digits);
    let paid = amount.saturating_sub(fee);
    if paid == Micros::ZERO {
        return Err(refused(409, "below_fee", "The provider's fee is as much as the refund."));
    }
    Ok(Split { amount, paid, fee })
}

/// The machine behind `caller`.
///
/// # Errors
/// 403 for a service of Azlin.
pub fn machine(caller: &Caller) -> Result<(&str, bool), Refused> {
    match caller {
        Caller::Machine { device, owner } => Ok((device, *owner)),
        Caller::Service { .. } => Err(refused(403, "members_only", "Only a machine of the account's network asks for this.")),
    }
}

/// Whether the node `by` may close a hold that `node` started: 409 when it is another one's. One
/// that nobody started is released by any node, and settled by none.
///
/// # Errors
/// `hold_taken`, `not_started`.
pub fn closes(node: Option<&str>, by: &str, settles: bool) -> Result<(), Refused> {
    match node {
        Some(n) if n == by => Ok(()),
        Some(_) => Err(refused(409, "hold_taken", "Another node runs this job.")),
        None if settles => Err(refused(409, "not_started", "No node started this job.")),
        None => Ok(()),
    }
}

/// The answer to anybody else on a route of the services.
#[must_use]
pub fn not_a_service() -> Refused {
    refused(403, "service_only", "Only a machine of Azlin reports this.")
}

/// The service behind `caller`, when it has the `role`.
///
/// # Errors
/// 403 for everybody else.
pub fn service(caller: &Caller, role: super::Role) -> Result<&str, Refused> {
    match caller {
        Caller::Service { id, role: r } if *r == role => Ok(id),
        _ => Err(not_a_service()),
    }
}

/// The owner's machine behind `caller`.
///
/// # Errors
/// 403 for everybody else.
pub fn owner(caller: &Caller) -> Result<&str, Refused> {
    match machine(caller)? {
        (device, true) => Ok(device),
        _ => Err(refused(403, "owner_only", "Only an owner device asks for this.")),
    }
}
