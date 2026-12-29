//! The prices of a storage operator, checked with the operator's own key before anything is shown.
//!
//! A token server sells from a ladder its operator signed (`azctl prices apply`). It hands the signed row out with
//! the tier list ([`azlin_contract::LadderRef::signed`]), and an app takes the prices for the operator's only when that signature
//! is right and every tier on sale is the signed one: whoever can change the answer or the server's database can
//! close a tier, and cannot sell it for another price.
//!
//! One wrong tier spoils the list. A list with a hole would look like an offer.
//!
//! What the signature does not say: which ladder is the newest. A server can answer an older one the operator signed, when
//! that one names no end. Nor does it cover the free month and the retention add-ons. The payment options are held to the
//! same ladder ([`check_options`]), and what a checkout charges to the price that was shown ([`crate::token::Quote`]).

use azlin_contract::{PriceLadder, SignedLadderWire, TiersAnswer, MAX_LADDER_BODY};
use azul_appkit_config::anchors;
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    sig::{self, SigSet},
    Policy,
};
use azul_storage::operator::{OperatorTrust, PriceKey};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::Value;

use crate::token::TokenError;

/// What an operator signs its documents for, besides maps (`Purpose::Document` of azlin-cluster-map). The signature of a map never
/// counts for a price list, nor the other way round.
const DOCUMENT_DOMAIN: &str = "azlin-operator-document-v1";
/// The most ladders of announced changes that are read.
const MAX_COMING: usize = 32;

/// Whose prices a list must be.
pub enum Whose<'a> {
    /// A storage operator's: the price keys of its card.
    Operator(&'a OperatorTrust),
    /// Azlin's own: the keys of the build.
    Azlin(Vec<PriceKey>),
}

impl Whose<'_> {
    /// Azlin's, for a shipped build that carries its price keys ([`anchors::PRICE_KEYS`]); `None` while there are none,
    /// and in a test build, whose stack signs with a key of its own.
    ///
    /// # Errors
    ///
    /// A key in the build that is none: nothing is shown on a broken anchor.
    pub fn azlin() -> Result<Option<Whose<'static>>, TokenError> {
        Whose::azlin_with(anchors::PRICE_KEYS, anchors::layers_honoured())
    }

    /// [`Whose::azlin`] of the table `keys`, in a build that is one for tests or is not.
    pub(crate) fn azlin_with(
        keys: &[(u32, &str)],
        test_build: bool,
    ) -> Result<Option<Whose<'static>>, TokenError> {
        if test_build {
            return Ok(None);
        }
        let keys = keys_of(keys)?;
        Ok((!keys.is_empty()).then_some(Whose::Azlin(keys)))
    }

    fn keys(&self) -> &[PriceKey] {
        match self {
            Whose::Operator(operator) => operator.price_keys(),
            Whose::Azlin(keys) => keys,
        }
    }

    fn name(&self) -> &str {
        match self {
            Whose::Operator(operator) => operator.name(),
            Whose::Azlin(_) => "Azlin",
        }
    }
}

/// The keys of the build's table.
pub(crate) fn keys_of(table: &[(u32, &str)]) -> Result<Vec<PriceKey>, TokenError> {
    table
        .iter()
        .map(|(generation, key)| {
            PriceKey::read(*generation, key).map_err(|_| {
                TokenError::Config(format!(
                    "The price key {generation} of this build is damaged."
                ))
            })
        })
        .collect()
}

/// Checks the tier list `answer` (`GET /v1/tiers`) at `now` (seconds since 1970). An answer that sells nothing is as
/// it should be: there is no price in it.
///
/// # Errors
///
/// [`TokenError::Protocol`] with why the prices are not shown: no signature, one of another key, a ladder that is not
/// on sale today, a tier or a price that is not the signed one.
pub fn check(answer: &Value, whose: &Whose<'_>, now: i64) -> Result<(), TokenError> {
    ladder_of(answer, whose, now).map(|_| ())
}

/// Checks the payment options `options` (`GET /v1/checkout/options`) for `months` months of `tier` against the signed
/// ladder: every amount in them is the ladder's, in its own currency, and none is left out. The button that pays shows
/// one of these amounts, and the checkout is held to it.
///
/// # Errors
///
/// [`TokenError::Protocol`]: a price that is not the signed one, or none.
pub fn check_options(
    options: &Value,
    ladder: &PriceLadder,
    tier: &str,
    months: u32,
) -> Result<(), TokenError> {
    let signed = |of: &Value| {
        let amount = of["amount_cents"].as_u64();
        let currency = of["currency"].as_str();
        amount.is_some()
            && amount == currency.and_then(|currency| ladder.charge(tier, months, currency))
    };
    let none = |of: &Value| of["amount_cents"].is_null() && of["currency"].is_null();
    let price = &options["price"];
    let methods = options["offers"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|offer| offer["methods"].as_array().into_iter().flatten());
    let mut good = none(price) || signed(price);
    for method in methods {
        good &= signed(method) || (none(method) && signed(price));
    }
    if good {
        Ok(())
    } else {
        Err(TokenError::Protocol(String::from(
            "The payment options are not shown: a price in them is not the signed one.",
        )))
    }
}

/// [`check`], and the ladder that was signed; `None` for an answer that sells nothing.
pub fn ladder_of(
    answer: &Value,
    whose: &Whose<'_>,
    now: i64,
) -> Result<Option<PriceLadder>, TokenError> {
    let refused = |why: &str| {
        Err(TokenError::Protocol(format!(
            "The prices are not shown: {why} (signed by {}).",
            whose.name()
        )))
    };
    let Ok(answer) = serde_json::from_value::<TiersAnswer>(answer.clone()) else {
        return refused("the list does not read as one");
    };
    if answer.tiers.is_empty()
        && answer.unavailable.is_empty()
        && answer.scheduled_changes.is_empty()
    {
        return Ok(None);
    }
    let Some((reference, signed)) = answer
        .ladder
        .as_ref()
        .and_then(|l| l.signed.as_ref().map(|s| (l, s)))
    else {
        return refused("they carry no signature");
    };
    let ladder = match signed_by(whose, signed) {
        Ok(ladder) => ladder,
        Err(why) => return refused(why),
    };
    if ladder.version != reference.version || !ladder.is_active(now) {
        return refused("they are not the prices of today");
    }
    if let Some(why) = answer
        .tiers
        .iter()
        .chain(&answer.unavailable)
        .find_map(|offer| ladder.differs(offer))
    {
        return refused(why);
    }
    // The announced prices are prices too: each comes with the ladder it moves to.
    let mut coming = Vec::new();
    if !answer.scheduled_changes.is_empty() {
        for signed in answer.signed_changes.iter().take(MAX_COMING) {
            match signed_by(whose, signed) {
                Ok(ladder) => coming.push(ladder),
                Err(why) => return refused(why),
            }
        }
    }
    for change in &answer.scheduled_changes {
        let Some(to) = coming.iter().find(|to| to.version == change.to_version) else {
            return refused("an announced price carries no signature");
        };
        if !change
            .prices
            .iter()
            .all(|(id, prices)| to.moves_to(id.as_str(), prices.as_ref()))
        {
            return refused("an announced price is not the signed one");
        }
    }
    Ok(Some(ladder))
}

/// The ladder of `signed`, when one of the keys of `whose` signed exactly it.
fn signed_by(whose: &Whose<'_>, signed: &SignedLadderWire) -> Result<PriceLadder, &'static str> {
    let key = whose
        .keys()
        .iter()
        .find(|key| key.generation == signed.key_gen)
        .ok_or("they are signed with a key this computer does not know")?;
    if signed.body.len() > MAX_LADDER_BODY {
        return Err("the signed list is too long");
    }
    let ladder: PriceLadder =
        serde_json::from_str(&signed.body).map_err(|_| "the signed list does not read")?;
    if both_signed(key, &ladder.canonical(), &signed.sig) {
        Ok(ladder)
    } else {
        Err("the signature is wrong")
    }
}

/// Whether `sig` holds the signatures of both algorithms of `key` over `message`. One of the two is none: a list with it is shown to
/// nobody.
fn both_signed(key: &PriceKey, message: &[u8], sig: &str) -> bool {
    let policy = Policy::strongest();
    let Ok(bytes) = STANDARD.decode(sig.trim()) else {
        return false;
    };
    SigSet::from_bytes(&bytes, &policy.limits).is_ok_and(|set| {
        set.suite == SUITE_STRONG_1024
            && sig::verify(&policy, &key.key, DOCUMENT_DOMAIN, message, &set).is_verified()
    })
}
