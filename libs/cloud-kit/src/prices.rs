//! The prices of a storage operator, checked with what this computer knows of the operator before anything is shown.
//!
//! A token server sells from a ladder its operator signed (`azctl prices apply`). It hands out the signed ladder with
//! the tier list ([`TiersAnswer::signed`]), and an app takes the prices for the operator's only when that signature
//! is right and every tier on sale is the signed one: whoever can change the answer or the server's database can
//! close a tier, and cannot sell it for another price.
//!
//! One wrong tier spoils the list. A list with a hole would look like an offer.
//!
//! **Whose signature counts.** The build (Azlin) or the operator's card names the root key, the cluster and the lowest
//! generation of a map key that still signs ([`PriceAnchor`]). The answer brings the root key's word for the map key that signed.
//! So the operator replaces his map key, and no app needs an update or a new card. This computer keeps which map key it saw last
//! ([`SeenSigners`]): after map key 2, it takes no price by map key 1 any more.
//!
//! What the signature does not say: which ladder is the newest. A server can answer an older one the operator signed, when
//! that one names no end. Nor does it cover the free month and the retention add-ons. The payment options are held to the
//! same ladder ([`check_options`]), and what a checkout charges to the price that was shown ([`crate::token::Quote`]).

use std::{fmt, sync::Arc};

use azlin_cluster_map::{
    keys::Issuer,
    prices::{PriceAnchor, SignedList, SignedPrices, SignerSeen, Signers},
};
use azlin_contract::{PriceLadder, TiersAnswer, MAX_LADDER_BODY};
use azul_appkit_config::anchors;
use azul_storage::{keyring::KeyringStore, operator::OperatorTrust};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::Value;

use crate::token::TokenError;

/// The most ladders of announced changes that are read.
const MAX_COMING: usize = 32;

/// Whose prices a list must be: the name the person knows, and who signs for him.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seller {
    name: String,
    anchor: PriceAnchor,
}

impl Seller {
    /// Azlin, for a shipped build that says who signs its prices ([`anchors::PRICES_SIGNED_BY`]); `None` while it does not,
    /// and in a test build, whose stack signs with a key of its own.
    ///
    /// # Errors
    ///
    /// A line in the build that names nobody: nothing is shown on a broken anchor.
    pub fn azlin() -> Result<Option<Seller>, TokenError> {
        Seller::azlin_with(anchors::PRICES_SIGNED_BY, anchors::layers_honoured())
    }

    /// [`Seller::azlin`] of the line `signed_by`, in a build that is one for tests or is not.
    pub(crate) fn azlin_with(
        signed_by: Option<&str>,
        test_build: bool,
    ) -> Result<Option<Seller>, TokenError> {
        match signed_by {
            Some(text) if !test_build => {
                let anchor = PriceAnchor::parse(text).map_err(|why| {
                    TokenError::Config(format!(
                        "This build does not say who signs the prices: {why}."
                    ))
                })?;
                Ok(Some(Seller {
                    name: String::from("Azlin"),
                    anchor,
                }))
            }
            Some(_) | None => Ok(None),
        }
    }

    /// The operator of a card.
    ///
    /// # Errors
    ///
    /// The card does not say who signs its prices: no price of this operator is shown.
    pub fn operator(operator: &OperatorTrust) -> Result<Seller, TokenError> {
        let unknown = |why: &str| {
            TokenError::Config(format!(
                "The prices are not shown: the card of {} does not say who signs them{why}.",
                operator.name()
            ))
        };
        let text = operator.prices().ok_or_else(|| unknown(""))?;
        let anchor = PriceAnchor::parse(text).map_err(|why| unknown(&format!(" ({why})")))?;
        Ok(Seller {
            name: operator.name().to_string(),
            anchor,
        })
    }

    /// The operator of a storage, whose signed map this app has checked: whoever signs that map signs the prices as well.
    #[must_use]
    pub fn storage(issuer: Issuer) -> Seller {
        Seller {
            name: issuer.cluster.to_string(),
            anchor: PriceAnchor { issuer, lowest: 1 },
        }
    }

    /// The root key and the cluster its prices are signed for.
    #[must_use]
    pub const fn issuer(&self) -> &Issuer {
        &self.anchor.issuer
    }
}

/// Which map key signed the prices this computer saw last: one keyring entry for each root key with its cluster. Whoever can change
/// the files of the user cannot change it, so he cannot bring back a key that was replaced.
#[derive(Clone)]
pub struct SeenSigners {
    keyring: Arc<dyn KeyringStore>,
}

impl fmt::Debug for SeenSigners {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeenSigners").finish_non_exhaustive()
    }
}

/// The keyring entry about `issuer`.
fn entry_of(issuer: &Issuer) -> String {
    format!("azcloud/price-signer/{}/{}", issuer.root, issuer.cluster)
}

impl SeenSigners {
    #[must_use]
    pub fn new(keyring: Arc<dyn KeyringStore>) -> SeenSigners {
        SeenSigners { keyring }
    }

    /// The map key by which this computer was shown prices of `issuer` last; `None`: never.
    ///
    /// # Errors
    ///
    /// The keyring does not answer, or the entry does not read. This is not "never": no price is shown then.
    pub fn last(&self, issuer: &Issuer) -> Result<Option<SignerSeen>, TokenError> {
        let kept = self
            .keyring
            .get(&entry_of(issuer))
            .map_err(|why| not_known(&why))?;
        kept.map(|text| SignerSeen::parse(&text).map_err(|why| not_known(&why)))
            .transpose()
    }

    /// Keeps `signer`, whose prices were right as a whole. The number only rises, also when two programs keep one at the same time.
    ///
    /// # Errors
    ///
    /// The keyring does not take it, or another program has seen a later key meanwhile, or another key with this number.
    pub fn keep(&self, issuer: &Issuer, signer: SignerSeen) -> Result<(), TokenError> {
        let entry = entry_of(issuer);
        let _held = self.keyring.hold(&entry).map_err(|why| not_known(&why))?;
        match self.last(issuer)? {
            Some(last) if last == signer => Ok(()),
            Some(last) if last.gen >= signer.gen => Err(TokenError::Protocol(format!(
                "The prices are not shown: they are signed with map key {}, and this computer has seen {} meanwhile.",
                signer.gen,
                if last.gen == signer.gen {
                    String::from("another key with this number")
                } else {
                    format!("map key {}", last.gen)
                }
            ))),
            Some(_) | None => self
                .keyring
                .set(&entry, &signer.to_string())
                .map_err(|why| not_known(&why)),
        }
    }
}

fn not_known(why: &dyn fmt::Display) -> TokenError {
    TokenError::Config(format!(
        "The prices are not shown: the keyring of this computer does not say which key signed the last ones ({why})."
    ))
}

/// The prices of an answer that was right as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The ladder that new customers buy from.
    pub ladder: PriceLadder,
    /// What to keep of it ([`SeenSigners::keep`]).
    pub signer: SignerSeen,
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

/// Checks the tier list `answer` (`GET /v1/tiers`) at `now` (seconds since 1970), on a computer that was shown prices of
/// `seller` by the map key `last` before; `None` for an answer that sells nothing: there is no price in it.
///
/// # Errors
///
/// [`TokenError::Protocol`] with why the prices are not shown: no signature, one of another key or of one that was replaced, a ladder
/// that is not on sale today, a tier or a price that is not the signed one.
pub fn check(
    answer: &Value,
    seller: &Seller,
    last: Option<SignerSeen>,
    now: i64,
) -> Result<Option<Shown>, TokenError> {
    let refused = |why: &str| {
        TokenError::Protocol(format!(
            "The prices are not shown: {why} (signed by {}).",
            seller.name
        ))
    };
    let Ok(answer) = serde_json::from_value::<TiersAnswer>(answer.clone()) else {
        return Err(refused("the list does not read as one"));
    };
    if answer.tiers.is_empty()
        && answer.unavailable.is_empty()
        && answer.scheduled_changes.is_empty()
    {
        return Ok(None);
    }
    let (Some(reference), Some(signed)) = (&answer.ladder, &answer.signed) else {
        return Err(refused("they carry no signature"));
    };
    let signed = STANDARD
        .decode(signed)
        .map_err(|_| refused("the signed prices do not read"))?;
    let signed = SignedPrices::from_bytes(&signed).map_err(|why| refused(&why.to_string()))?;
    let mut signers = Signers::new(&seller.anchor, last, &signed.keys);
    let mut lists = signed.lists.iter().take(1 + MAX_COMING);
    let on_sale = lists
        .next()
        .ok_or_else(|| refused("they carry no signature"))?;
    let ladder = signed_by(&mut signers, on_sale, now).map_err(|why| refused(&why))?;
    if ladder.version != reference.version || !ladder.is_active(now) {
        return Err(refused("they are not the prices of today"));
    }
    if let Some(why) = answer
        .tiers
        .iter()
        .chain(&answer.unavailable)
        .find_map(|offer| ladder.differs(offer))
    {
        return Err(refused(why));
    }
    // The announced prices are prices too: each comes with the ladder it moves to.
    let coming = lists
        .map(|list| signed_by(&mut signers, list, now))
        .collect::<Result<Vec<PriceLadder>, String>>()
        .map_err(|why| refused(&why))?;
    for change in &answer.scheduled_changes {
        let Some(to) = coming.iter().find(|to| to.version == change.to_version) else {
            return Err(refused("an announced price carries no signature"));
        };
        if !change
            .prices
            .iter()
            .all(|(id, prices)| to.moves_to(id.as_str(), prices.as_ref()))
        {
            return Err(refused("an announced price is not the signed one"));
        }
    }
    let signer = signers
        .seen()
        .ok_or_else(|| refused("they carry no signature"))?;
    Ok(Some(Shown { ladder, signer }))
}

/// The list that new customers of `seller` buy from at `now` (seconds since 1970), out of what his storage sent. `last` is the map key that
/// signed the prices this computer saw before.
///
/// A storage hands out the lists as the operator has put them there, so on the day of an announced change the new one is still the second.
///
/// # Errors
///
/// [`TokenError::Protocol`] with why the prices are not shown: a list that the seller did not sign, or none for today.
pub fn on_sale(
    signed: &SignedPrices,
    seller: &Seller,
    last: Option<SignerSeen>,
    now: i64,
) -> Result<Shown, TokenError> {
    let refused = |why: &str| {
        TokenError::Protocol(format!(
            "The prices are not shown: {why} (signed by {}).",
            seller.name
        ))
    };
    let mut signers = Signers::new(&seller.anchor, last, &signed.keys);
    let ladders = signed
        .lists
        .iter()
        .take(1 + MAX_COMING)
        .map(|list| signed_by(&mut signers, list, now))
        .collect::<Result<Vec<PriceLadder>, String>>()
        .map_err(|why| refused(&why))?;
    let counts = |ladder: &&PriceLadder| {
        ladder.active_from.is_some_and(|from| from <= now)
            && ladder.active_until.is_none_or(|until| now < until)
    };
    let newest = |good: &dyn Fn(&&PriceLadder) -> bool| {
        ladders
            .iter()
            .filter(good)
            .max_by_key(|ladder| ladder.version)
            .cloned()
    };
    // A clock that is a few hours off still finds the list of the day.
    let ladder = newest(&counts)
        .or_else(|| newest(&|ladder| ladder.is_active(now)))
        .ok_or_else(|| refused("nothing is on sale today"))?;
    let signer = signers
        .seen()
        .ok_or_else(|| refused("they carry no signature"))?;
    Ok(Shown { ladder, signer })
}

/// The ladder of `list`, when a key that counts signed exactly it.
fn signed_by(signers: &mut Signers, list: &SignedList, now: i64) -> Result<PriceLadder, String> {
    if list.body.len() > MAX_LADDER_BODY {
        return Err(String::from("the signed list is too long"));
    }
    let ladder: PriceLadder = serde_json::from_str(&list.body)
        .map_err(|_| String::from("the signed list does not read"))?;
    signers
        .check(list.key_gen, &ladder.canonical(), &list.sig, now)
        .map_err(|why| why.to_string())?;
    Ok(ladder)
}
