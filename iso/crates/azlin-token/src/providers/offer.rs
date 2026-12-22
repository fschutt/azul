//! What the token server offers a payer, read from the payment methods registry and narrowed by
//! Azlin's own rules.
//!
//! The registry says what people in the payer's country pay with, in their order of use, and
//! which provider carries each method and how. Azlin adds what is true of Azlin alone: it is a
//! German company (a route must be open to German businesses), a checkout charges the payer's own
//! currency where the signed price ladder has a price in it and the route takes it, else the
//! ladder's own currency, which a method paid in another currency needs its provider to convert;
//! a monthly plan needs a route that charges later periods by itself, a fee may not eat more than
//! a share of the price, a tier may be sold with some ladder methods only, and a bank transfer is
//! for yearly plans. One function answers both the options route and the checkout's check of a
//! chosen method, so the two never disagree.

use std::collections::BTreeMap;

use azul_pay_methods::{
    Amount, Family, Method, PayerData, ProviderKind, Registry, Route, Settles, Status,
};

use super::{MethodOffer, OfferCtx, Provider, ProviderOffer, Providers, SurfaceKind};

/// Azlin's company is German: a provider must take German businesses on a route to sell it.
pub const MERCHANT_COUNTRY: &str = "DE";

/// A route whose fee is more than this share of the price (basis points) is not offered: on a
/// 0.99 EUR month a fixed fee of 0.36 takes over a third. 30 % keeps cards (about 27 % of 0.99)
/// and holds back MobilePay, Klarna and PayPal until the price is bigger, e.g. the yearly one.
pub const FEE_CEILING_BPS: i64 = 3_000;

/// Below this share a fee is `low`, below [`FEE_MEDIUM_BPS`] `medium`, else `high`.
const FEE_LOW_BPS: i64 = 1_000;
const FEE_MEDIUM_BPS: i64 = 2_000;

/// A bank transfer is sold for this many months at least (the yearly plans).
pub const TRANSFER_MIN_MONTHS: i64 = 12;

/// The price ladder's method a registry method is sold as. The ladder knows a direct debit
/// (`sepa`), a bank transfer, and everything else a provider settles itself (`card`); its other
/// methods (Azlin's vouchers, cash by post, app stores) are not provider routes.
pub fn ladder_method(registry: &Registry, method: &str) -> Option<&'static str> {
    Some(match registry.method(method)?.family {
        Family::BankDebit => "sepa",
        Family::BankTransfer => "bank_transfer",
        _ => "card",
    })
}

/// Whether a ladder method may pay for `months` months.
pub fn months_allowed(ladder_method: &str, months: i64) -> bool {
    ladder_method != "bank_transfer" || months >= TRANSFER_MIN_MONTHS
}

/// Every method the configured providers can sell for `ctx`, grouped by provider in their
/// configured order, each provider's methods in the payer country's order. A method two providers
/// carry is in both offers, the cheaper marked `preferred`.
pub fn offers(providers: &Providers, ctx: &OfferCtx<'_>) -> Vec<ProviderOffer> {
    let registry = &providers.registry;
    let mut found: Vec<Found> = Vec::new();
    for (rank, method) in registry.methods_for(ctx.country).into_iter().enumerate() {
        for (at, p) in providers.list.iter().enumerate() {
            if let Some((offer, fee)) = method_offer(registry, p, method, rank, ctx) {
                found.push(Found { at, offer, fee });
            }
        }
    }
    mark_preferred(&mut found);
    let mut per: Vec<Vec<MethodOffer>> = vec![Vec::new(); providers.list.len()];
    for f in found {
        if let Some(list) = per.get_mut(f.at) {
            list.push(f.offer);
        }
    }
    providers
        .list
        .iter()
        .zip(per)
        .filter(|(_, methods)| !methods.is_empty())
        .map(|(p, methods)| ProviderOffer {
            provider: p.adapter.id(),
            kind: kind_of(registry, p),
            origins: origins_of(registry, p),
            fields_page: p.adapter.fields_page().map(String::from),
            methods,
        })
        .collect()
}

/// One sellable route, before the offers are grouped.
struct Found {
    /// The provider's place in the configured list.
    at: usize,
    offer: MethodOffer,
    /// The route's fee on the price; none when unknown (no tier asked, or a contract price).
    fee: Option<i64>,
}

/// The offer of `method` through provider `p`, with its fee, if Azlin can sell it there now.
fn method_offer(
    registry: &Registry,
    p: &Provider,
    method: &Method,
    rank: usize,
    ctx: &OfferCtx<'_>,
) -> Option<(MethodOffer, Option<i64>)> {
    let pid = p.adapter.routes_of()?;
    let route = registry.routes_of(&method.id).find(|r| r.provider == pid)?;
    let provider = registry.provider(pid)?;
    if !route.open_to(provider, MERCHANT_COUNTRY) || !activated(p, route) {
        return None;
    }
    let ladder = ladder_method(registry, &method.id)?;
    let tier_takes =
        ctx.ladder_methods.is_empty() || ctx.ladder_methods.iter().any(|m| m == ladder);
    // a monthly plan needs a route that recurs and an adapter that charges the later months
    let recurs = route.recurs() && p.adapter.recurs();
    if !tier_takes || !months_allowed(ladder, ctx.months) || (ctx.recurring && !recurs) {
        return None;
    }
    let (currency, converted) = charge_in(route, ctx)?;
    let charge = ctx.prices.iter().find(|a| a.currency == currency).cloned();
    if !ctx.prices.is_empty() && charge.is_none() {
        return None;
    }
    if charge.as_ref().is_some_and(|c| !route.amount_ok(c)) {
        return None;
    }
    // the providers' list prices are in euros: a fee is read on the ladder's own price, which
    // stands for the same money as the payer's
    let basis = ctx
        .prices
        .iter()
        .find(|a| a.currency == ctx.base)
        .or(charge.as_ref());
    let fee = basis.and_then(|b| route.fee(b));
    if let (Some(f), Some(b)) = (fee, basis) {
        if f.saturating_mul(10_000) > b.minor.saturating_mul(FEE_CEILING_BPS) {
            return None;
        }
    }
    let can: Vec<SurfaceKind> = route
        .surfaces
        .iter()
        .map(|s| SurfaceKind::from(*s))
        .filter(|s| p.adapter.can_show(*s))
        .collect();
    let surfaces = ctx.narrow(&can);
    if surfaces.is_empty() {
        return None;
    }
    let level = fee_level(fee, basis);
    let offer = MethodOffer {
        method: method.id.clone(),
        provider_type: route.provider_type.clone(),
        surfaces,
        settles: match route.settles {
            Settles::Days => "days",
            Settles::Instant | Settles::Minutes => "instant",
        },
        recurring: route.recurs(),
        flow: method.flow.name(),
        handoff: method.handoff.name(),
        rank,
        currency: currency.to_string(),
        charge,
        presented_in: if converted {
            route.currencies.iter().find(|c| *c != "*").cloned()
        } else {
            None
        },
        expires_minutes: route.expires_minutes,
        fee_level: level,
        preferred: false,
        needs_identity: route
            .needs_identity()
            .into_iter()
            .map(PayerData::name)
            .collect(),
        identity_in_app: route.request_data.iter().map(|d| d.name()).collect(),
    };
    Some((offer, fee))
}

/// The currency `route` charges this checkout in, and whether its provider converts it for the
/// payer: the first of the checkout's currencies the route takes (the payer's own first), else
/// the ladder's own currency where the provider converts it for this kind of plan; none when the
/// route can charge none of them.
fn charge_in<'c>(route: &Route, ctx: &'c OfferCtx<'_>) -> Option<(&'c str, bool)> {
    if let Some(c) = ctx.currencies.iter().find(|c| route.takes_currency(c)) {
        return Some((c.as_str(), false));
    }
    let base = ctx.currencies.iter().find(|c| *c == ctx.base)?;
    let converts = if ctx.recurring {
        route.adaptive_recurring
    } else {
        route.adaptive
    };
    converts.then_some((base.as_str(), true))
}

/// Whether the operator switched the route on at the provider: the activation list when there is
/// one, else every generally available route (a preview or a contract needs naming).
fn activated(p: &Provider, route: &Route) -> bool {
    if p.keys.methods.is_empty() {
        route.status == Status::Ga
    } else {
        p.keys.methods.contains(&route.method)
    }
}

fn fee_level(fee: Option<i64>, price: Option<&Amount>) -> &'static str {
    match (fee, price) {
        (Some(f), Some(p)) if p.minor > 0 => {
            let share = f.saturating_mul(10_000) / p.minor;
            if share < FEE_LOW_BPS {
                "low"
            } else if share < FEE_MEDIUM_BPS {
                "medium"
            } else {
                "high"
            }
        }
        _ => "unknown",
    }
}

/// Each offered method once, in the payer country's order, through its preferred (cheapest)
/// provider: the order an app shows the pills in, with the provider each one opens.
pub fn ordered(offers: &[ProviderOffer]) -> Vec<(&MethodOffer, &'static str)> {
    let mut out: Vec<(&MethodOffer, &'static str)> = offers
        .iter()
        .flat_map(|p| {
            p.methods
                .iter()
                .filter(|m| m.preferred)
                .map(move |m| (m, p.provider))
        })
        .collect();
    out.sort_by_key(|(m, _)| m.rank);
    out
}

/// Marks the cheapest route of each method; a known fee beats an unknown one, and a tie goes to
/// the provider configured first.
fn mark_preferred(found: &mut [Found]) {
    let mut best: BTreeMap<&str, (usize, Option<i64>)> = BTreeMap::new();
    for (k, f) in found.iter().enumerate() {
        let better = match best.get(f.offer.method.as_str()) {
            None => true,
            Some((_, b)) => cheaper(f.fee, *b),
        };
        if better {
            best.insert(f.offer.method.as_str(), (k, f.fee));
        }
    }
    let marked: Vec<usize> = best.values().map(|(k, _)| *k).collect();
    for k in marked {
        if let Some(f) = found.get_mut(k) {
            f.offer.preferred = true;
        }
    }
}

fn cheaper(a: Option<i64>, b: Option<i64>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x < y,
        (Some(_), None) => true,
        _ => false,
    }
}

/// `processor` (Azlin sells) or `merchant_of_record` (the provider sells), as the apps know them.
fn kind_of(registry: &Registry, p: &Provider) -> &'static str {
    let kind = p
        .adapter
        .routes_of()
        .and_then(|id| registry.provider(id))
        .map(|x| x.kind);
    match kind {
        Some(ProviderKind::MerchantOfRecord) => "merchant_of_record",
        _ => "processor",
    }
}

/// The hosts the provider's pages are on: a local stand-in's own, else the registry's.
fn origins_of(registry: &Registry, p: &Provider) -> Vec<String> {
    if let Some(own) = p.adapter.local_origin() {
        return vec![own];
    }
    p.adapter
        .routes_of()
        .and_then(|id| registry.provider(id))
        .map(|x| x.origins.clone())
        .unwrap_or_default()
}
