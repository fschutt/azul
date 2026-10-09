//! The country evidence of a sale and how it resolves (TAX-PLAN.md §3; Art. 24b, 24f Implementing
//! Regulation 282/2011; the Commission's Explanatory Notes 2015, §9.5).
//!
//! Three items, each a country code only: the buyer's declared country of residence, the checkout
//! request's IP country, and the payment instrument's country. Two agreeing items decide; a third
//! that disagrees is a recorded conflict. Under our uniform gross prices the declared country is
//! the fallback when all differ. The instrument's country alone suffices under EUR 100,000 (the
//! one-item rule) when it is the only item.

use serde::{Deserialize, Serialize};

use crate::country::{self, Country, VatArea};

/// The items of one sale (TAX-PLAN.md §3, `tax_evidence`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Evidence {
    /// The buyer's own statement (Art. 24f (a) / (f)), from AzDrive's "Country of residence".
    pub declared: Option<Country>,
    /// The checkout request's IP country (Art. 24f (b)), `CF-IPCountry`; the IP is never kept.
    pub ip: Option<Country>,
    /// The payment instrument's country (Art. 24f (c)): the IBAN's or the card issuer's.
    pub instrument: Option<Country>,
}

/// How [`resolve`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// Two items agree (Art. 24b (d)).
    TwoItems,
    /// The instrument's country alone, under EUR 100,000 (Art. 24b second paragraph).
    OneItem,
    /// All items differ: the declared country (uniform prices make it reliable; for review).
    DeclaredFallback,
    /// One item that is not enough on its own (for review).
    SingleItem,
    /// Nothing at all (for review).
    NoEvidence,
}

impl Rule {
    /// Every rule.
    pub const ALL: [Rule; 5] = [
        Rule::TwoItems,
        Rule::OneItem,
        Rule::DeclaredFallback,
        Rule::SingleItem,
        Rule::NoEvidence,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Rule::TwoItems => "two_items",
            Rule::OneItem => "one_item",
            Rule::DeclaredFallback => "declared_fallback",
            Rule::SingleItem => "single_item",
            Rule::NoEvidence => "no_evidence",
        }
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Rule> {
        Rule::ALL.into_iter().find(|r| r.as_str() == s.trim())
    }

    /// The resolution needs the periodic check with the advisor (TAX-PLAN.md §3, §16 item 4).
    #[must_use]
    pub fn needs_review(self) -> bool {
        matches!(
            self,
            Rule::DeclaredFallback | Rule::SingleItem | Rule::NoEvidence
        )
    }
}

/// What [`resolve`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolution {
    /// The country whose rules apply: a member state (Monaco is France), or a third country;
    /// `None` without any evidence.
    pub country: Option<Country>,
    pub rule: Rule,
    /// An item names another country than the one decided.
    pub conflict: bool,
}

impl Evidence {
    /// `FR,FR,LT`: declared, ip, instrument; `-` for a missing item (`tax_journal.evidence`).
    #[must_use]
    pub fn encode(&self) -> String {
        let code = |c: Option<Country>| c.map_or_else(|| "-".to_string(), |c| c.to_string());
        let (d, i, n) = (code(self.declared), code(self.ip), code(self.instrument));
        format!("{d},{i},{n}")
    }

    /// The reverse of [`Evidence::encode`].
    #[must_use]
    pub fn decode(s: &str) -> Option<Evidence> {
        let parts: Vec<&str> = s.split(',').collect();
        if parts.len() != 3 {
            return None;
        }
        let item = |p: &str| -> Option<Option<Country>> {
            if p.trim() == "-" {
                Some(None)
            } else {
                Country::parse(p).map(Some)
            }
        };
        Some(Evidence {
            declared: item(parts[0])?,
            ip: item(parts[1])?,
            instrument: item(parts[2])?,
        })
    }

    /// How many items there are.
    #[must_use]
    pub fn items(&self) -> usize {
        [self.declared, self.ip, self.instrument]
            .iter()
            .flatten()
            .count()
    }
}

/// The code two items are compared by: the member state whose VAT applies (Monaco is France),
/// else the code itself.
#[must_use]
pub fn vat_key(c: Country) -> Country {
    match country::vat_area(c) {
        VatArea::Eu(ms) => ms,
        VatArea::Outside => c,
    }
}

/// Resolves `e` (TAX-PLAN.md §3); `one_item_allowed`: the year's cross-border supplies are still
/// under EUR 100,000 ([`crate::threshold::one_item_allowed`]).
#[must_use]
pub fn resolve(e: &Evidence, one_item_allowed: bool) -> Resolution {
    let declared = e.declared.map(vat_key);
    let ip = e.ip.map(vat_key);
    let instrument = e.instrument.map(vat_key);
    let present: Vec<Country> = [declared, ip, instrument].into_iter().flatten().collect();
    let differs = |c: Country| present.iter().any(|p| *p != c);
    // 1. two items agree (Art. 24b (d))
    for (a, b) in [(declared, ip), (declared, instrument), (ip, instrument)] {
        if let (Some(a), Some(b)) = (a, b) {
            if a == b {
                return resolution(Some(a), Rule::TwoItems, differs(a));
            }
        }
    }
    match (present.as_slice(), declared, instrument) {
        ([], _, _) => resolution(None, Rule::NoEvidence, false),
        // 2. the instrument's country alone, under EUR 100,000 (Art. 24b second paragraph)
        ([only], _, Some(_)) if one_item_allowed => resolution(Some(*only), Rule::OneItem, false),
        ([only], _, _) => resolution(Some(*only), Rule::SingleItem, false),
        // 3. the items differ: the declared country (uniform prices, Explanatory Notes §9.5.6)
        (_, Some(d), _) => resolution(Some(d), Rule::DeclaredFallback, true),
        // the IP and the instrument differ and nothing was declared: the provider's item
        (_, None, i) => resolution(i.or(ip), Rule::SingleItem, true),
    }
}

fn resolution(country: Option<Country>, rule: Rule, conflict: bool) -> Resolution {
    Resolution {
        country,
        rule,
        conflict,
    }
}

#[cfg(test)]
#[path = "tests/evidence_tests.rs"]
mod tests;
