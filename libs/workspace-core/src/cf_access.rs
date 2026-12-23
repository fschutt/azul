//! What a Cloudflare token may do in the zone of a domain, told without writing anything.
//!
//! - `GET /user/tokens/verify` says whether the token is active and until when. A token that belongs to an account and not to a
//!   person is not known there: it is asked for at the account of its zone (`/accounts/ID/tokens/verify`).
//! - `GET /zones?name=...` lists the zone only when the token has Zone / Zone / Read, with the field `permissions`: what the token
//!   may do in it (`#zone:read`, `#dns_records:read`, `#dns_records:edit`).
//! - `GET /zones/ID/dns_records` is refused (code 10000) without Zone / DNS / Read.
//!
//! The right to change records is told from `permissions` only. When that list says nothing about DNS although the records can be
//! read, the answer is [`Right::NotKnown`]: the first change shows it.

use azul_storage::transport::Method;
use serde_json::Value;

use crate::{
    cloudflare::{safe_id, AccountSays, Cloudflare, Fault, Zone},
    timing::unix_from_iso,
    words::Outcome,
};

/// The page of Cloudflare where a person makes and changes tokens.
pub const TOKENS_PAGE: &str = "https://dash.cloudflare.com/profile/api-tokens";

/// The longest token that is taken (a token of Cloudflare has 40 to 60 characters).
pub const MAX_TOKEN_CHARS: usize = 256;

/// The right that lists the zone, as the page of the tokens names it.
pub const RIGHT_ZONE_READ: &str = "Zone / Zone / Read";
/// The right to read the DNS records, as the page of the tokens names it.
pub const RIGHT_DNS_READ: &str = "Zone / DNS / Read";
/// The right to change the DNS records, as the page of the tokens names it.
pub const RIGHT_DNS_EDIT: &str = "Zone / DNS / Edit";

const DNS_READ: &str = "#dns_records:read";
const DNS_EDIT: &str = "#dns_records:edit";

/// The rights that the work on DNS records needs, in the names of the list.
const NEEDED: [&str; 3] = ["#zone:read", DNS_READ, DNS_EDIT];

/// The most rights beyond the needed ones that are named.
const MAX_NAMED_RIGHTS: usize = 12;

/// Until when a token is valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidUntil {
    /// This second (unix time).
    At(u64),
    /// Cloudflare names no day.
    NoEnd,
}

/// Why a known token does not work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inactive {
    Disabled,
    Expired,
    /// Cloudflare used a word that is not known here.
    Other,
}

/// Whether the token has one right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Right {
    Yes,
    No,
    /// Cloudflare does not say it, and only a change would show it.
    NotKnown,
}

/// What the token can do beyond the DNS records of this zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Extent {
    JustEnough,
    /// It opens `other_zones` more zones, or has these other rights in this one.
    More { other_zones: u64, rights: Vec<String> },
}

/// The zone of the domain, as the token sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZoneSeen {
    /// The token lists no zone that holds the domain: it lacks Zone / Zone / Read for it, or the domain is at another account.
    NotListed,
    Found { zone: Zone, read: Right, change: Right, extent: Extent },
}

/// What the check found.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum TokenCheck {
    /// Cloudflare does not know the token.
    Unknown,
    Inactive(Inactive),
    Active { until: ValidUntil, zone: ZoneSeen },
}

impl TokenCheck {
    /// The zone the token opens, when it can be worked with: the records can be read.
    #[must_use]
    pub fn usable_zone(&self) -> Option<&Zone> {
        match self {
            TokenCheck::Active { zone: ZoneSeen::Found { zone, read: Right::Yes, change: Right::Yes | Right::NotKnown, .. }, .. } => Some(zone),
            TokenCheck::Active { .. } | TokenCheck::Inactive(_) | TokenCheck::Unknown => None,
        }
    }
}

/// Why a typed text is not sent as a token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenText {
    Empty,
    /// Longer than [`MAX_TOKEN_CHARS`], or with a character that no token has.
    NotAToken,
}

/// The token in a pasted text: without the space around it and without the word `Bearer`.
///
/// # Errors
///
/// [`TokenText`].
pub fn token_of(text: &str) -> Result<&str, TokenText> {
    let text = text.trim();
    let text = text.strip_prefix("Bearer ").unwrap_or(text).trim();
    if text.is_empty() {
        return Err(TokenText::Empty);
    }
    if text.len() > MAX_TOKEN_CHARS || !text.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(TokenText::NotAToken);
    }
    Ok(text)
}

/// The two states of a token that `verify` knows.
enum Verified {
    Active(ValidUntil),
    Inactive(Inactive),
}

fn verified(value: &Value) -> Verified {
    let result = value.get("result");
    let word = |name: &str| result.and_then(|r| r.get(name)).and_then(Value::as_str);
    match word("status") {
        Some("active") => Verified::Active(word("expires_on").and_then(unix_from_iso).and_then(|at| u64::try_from(at).ok()).map_or(ValidUntil::NoEnd, ValidUntil::At)),
        Some("disabled") => Verified::Inactive(Inactive::Disabled),
        Some("expired") => Verified::Inactive(Inactive::Expired),
        Some(_) | None => Verified::Inactive(Inactive::Other),
    }
}

/// The answer to a text that has not the form of a token.
const NOT_THE_FORM: u64 = 6003;

/// Cloudflare does not take the token for this question.
fn not_taken(why: &Fault) -> bool {
    match why {
        Fault::Denied { .. } => true,
        Fault::Refused { code, .. } => *code == NOT_THE_FORM,
        Fault::NotSent | Fault::NoAnswer | Fault::RateLimited { .. } | Fault::Unreadable { .. } => false,
    }
}

/// What the token of `cf` may do with the DNS records of `domain`. Only questions are sent, nothing is written.
///
/// # Errors
///
/// Cloudflare cannot be reached, asks to wait, or answers something that cannot be read: nothing is known about the token then.
pub fn check_token(cf: &Cloudflare<'_>, domain: &str) -> Outcome<TokenCheck> {
    let known = match cf.ask(Method::Get, "/user/tokens/verify", &[], None) {
        Ok(value) => Some(verified(&value)),
        Err(why) if not_taken(&why) => None,
        Err(why) => return Err(why.words()),
    };
    if let Some(Verified::Inactive(why)) = known {
        return Ok(TokenCheck::Inactive(why));
    }
    let held = match cf.zone_holding(domain) {
        Ok(zone) => zone,
        Err(why) if not_taken(&why) => None,
        Err(why) => return Err(why.words()),
    };
    let until = match (known, &held) {
        (Some(Verified::Active(until)), _) => until,
        (Some(Verified::Inactive(why)), _) => return Ok(TokenCheck::Inactive(why)),
        // a token of an account: the zone it lists names the account that knows it
        (None, Some(zone)) => match account_token(cf, &zone.account_id)? {
            Verified::Active(until) => until,
            Verified::Inactive(why) => return Ok(TokenCheck::Inactive(why)),
        },
        (None, None) => return Ok(TokenCheck::Unknown),
    };
    let Some(zone) = held else {
        return Ok(TokenCheck::Active { until, zone: ZoneSeen::NotListed });
    };
    let read = match cf.ask(Method::Get, &format!("/zones/{}/dns_records", safe_id(&zone.id)?), &[("per_page", "5".to_string())], None) {
        Ok(_) => Right::Yes,
        Err(why) if not_taken(&why) => Right::No,
        Err(why) => return Err(why.words()),
    };
    let change = right_to_change(&zone.permissions, read);
    let extent = extent_of(&zone.permissions, other_zones(cf)?);
    Ok(TokenCheck::Active { until, zone: ZoneSeen::Found { zone, read, change, extent } })
}

/// The state of a token that belongs to the account `account`. An account that does not say it leaves the end open: the token
/// has just listed a zone, so it works.
fn account_token(cf: &Cloudflare<'_>, account: &str) -> Outcome<Verified> {
    Ok(match cf.verify_at(account).map_err(Fault::words)? {
        AccountSays::This(value) => verified(&value),
        AccountSays::Nothing => Verified::Active(ValidUntil::NoEnd),
    })
}

/// How many zones the token lists besides the one that is needed.
fn other_zones(cf: &Cloudflare<'_>) -> Outcome<u64> {
    let value = cf.ask(Method::Get, "/zones", &[("per_page", "5".to_string())], None).map_err(Fault::words)?;
    let listed = value.get("result").and_then(Value::as_array).map_or(0, |list| u64::try_from(list.len()).unwrap_or(u64::MAX));
    let all = value.get("result_info").and_then(|i| i.get("total_count")).and_then(Value::as_u64).unwrap_or(listed);
    Ok(all.max(listed).saturating_sub(1))
}

/// The right to change records, from the list of Cloudflare and from whether the records could be read.
fn right_to_change(permissions: &[String], read: Right) -> Right {
    let has = |name: &str| permissions.iter().any(|p| p == name);
    match read {
        Right::No => Right::No,
        Right::Yes | Right::NotKnown if has(DNS_EDIT) => Right::Yes,
        Right::Yes | Right::NotKnown if has(DNS_READ) => Right::No,
        Right::Yes | Right::NotKnown => Right::NotKnown,
    }
}

fn extent_of(permissions: &[String], other_zones: u64) -> Extent {
    let rights: Vec<String> = permissions
        .iter()
        .filter(|p| !NEEDED.contains(&p.as_str()))
        .filter(|p| p.len() <= 64 && p.bytes().all(|b| b.is_ascii_graphic()))
        .take(MAX_NAMED_RIGHTS)
        .cloned()
        .collect();
    if other_zones == 0 && rights.is_empty() {
        Extent::JustEnough
    } else {
        Extent::More { other_zones, rights }
    }
}

#[cfg(test)]
#[path = "cf_access_test.rs"]
mod cf_access_test;
