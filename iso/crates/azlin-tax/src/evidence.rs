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
    #[must_use]
    pub fn as_str(self) -> &'static str {
        ""
    }

    #[must_use]
    pub fn parse(s: &str) -> Option<Rule> {
        let _ = s;
        None
    }

    /// The resolution needs the periodic check with the advisor (TAX-PLAN.md §3, §16 item 4).
    #[must_use]
    pub fn needs_review(self) -> bool {
        false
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
        String::new()
    }

    /// The reverse of [`Evidence::encode`].
    #[must_use]
    pub fn decode(s: &str) -> Option<Evidence> {
        let _ = s;
        None
    }

    /// How many items there are.
    #[must_use]
    pub fn items(&self) -> usize {
        0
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
    let _ = (e, one_item_allowed);
    Resolution {
        country: None,
        rule: Rule::NoEvidence,
        conflict: false,
    }
}

#[cfg(test)]
#[path = "tests/evidence_tests.rs"]
mod tests;
