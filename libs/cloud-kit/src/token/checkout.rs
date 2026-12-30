//! The tiers, a development sign-up, a checkout through the browser, a provider or cash, its
//! status and its abandon, and a voucher.

use azlin_contract::{
    AbandonAnswer, AbandonWire, Cents, CheckoutAnswer, CheckoutRefusal, CheckoutStatusWire, Currency,
    Months, Prepay, PriceLadder, ReceiptWire, TierOffer, TiersAnswer, VatId, BUSINESS_VAT_ID_FIELD,
    SHOWN_FIELD,
};

use super::*;
use crate::{claim::ClaimError, prices::Seller};

/// One storage tier: its size, its prices, the periods and the methods it is sold with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tier {
    /// `100GB`, `1TB`: what a sign-up or a checkout names.
    pub id: String,
    pub quota_bytes: u64,
    /// The price of a month, in the smallest unit of its currency; `None` when the server names
    /// none (a tier sold only by the year has none).
    pub price_month: Option<Cents>,
    /// The price of a year (paid yearly).
    pub price_year: Option<Cents>,
    /// The currency the tier is priced in (`EUR`); the currency of both prices.
    pub currency: Currency,
    /// The first month costs nothing.
    pub first_month_free: bool,
    /// Sold for 12 or 24 months only: an order of one month is refused (`bad_months`).
    pub yearly_only: bool,
    /// The periods a checkout of it may pay at once, shortest first (never empty): an app
    /// offers only these.
    pub prepay: Prepay,
    /// The payment methods it is sold with; empty: every one the token server takes.
    pub methods: Vec<String>,
}

impl Tier {
    /// The size as people read it: `100 GB`, `1 TB`, `12 TB` (decimal units, as the tiers are
    /// sold).
    #[must_use]
    pub fn quota_text(&self) -> String {
        const TB: u64 = 1_000_000_000_000;
        const GB: u64 = 1_000_000_000;
        let bytes = self.quota_bytes;
        if bytes >= TB && bytes % TB == 0 {
            format!("{} TB", bytes / TB)
        } else if bytes >= TB {
            format!("{:.1} TB", bytes as f64 / TB as f64)
        } else if bytes % GB == 0 {
            format!("{} GB", bytes / GB)
        } else {
            format!("{:.1} GB", bytes as f64 / GB as f64)
        }
    }

    /// The price of a month (or with `yearly` of a year); `None` when the server names none.
    #[must_use]
    pub fn price(&self, yearly: bool) -> Option<&Cents> {
        if yearly {
            self.price_year.as_ref()
        } else {
            self.price_month.as_ref()
        }
    }

    /// Whether a checkout of it may pay `months` months at once.
    #[must_use]
    pub fn sells_months(&self, months: u32) -> bool {
        Months::try_from(months).is_ok_and(|m| self.prepay.contains(m))
    }

    /// Whether it is sold a month at a time, with a monthly price.
    #[must_use]
    pub fn sells_monthly(&self) -> bool {
        !self.yearly_only && self.price_month.is_some() && self.sells_months(1)
    }

    /// Whether it is sold a year at a time.
    #[must_use]
    pub fn sells_yearly(&self) -> bool {
        self.sells_months(12)
    }

    /// Whether a checkout may pay it with `method` (`sepa`, `card`, `cash`).
    #[must_use]
    pub fn takes(&self, method: &str) -> bool {
        self.methods.is_empty() || self.methods.iter().any(|m| m.trim() == method.trim())
    }

    /// The method of a checkout without payment options (a payment page in the browser): a
    /// direct debit where the tier is sold with one, else its first method that is not cash.
    #[must_use]
    pub fn v1_method(&self) -> &str {
        if self.takes(DEFAULT_METHOD) {
            return DEFAULT_METHOD;
        }
        self.methods
            .iter()
            .map(|m| m.trim())
            .find(|m| *m != crate::cash::CASH_METHOD)
            .unwrap_or(DEFAULT_METHOD)
    }

    fn of_offer(offer: TierOffer) -> Result<Tier, TokenError> {
        if offer.quota.0 == 0 {
            return Err(TokenError::Protocol(format!("the tier {} has no size", offer.id)));
        }
        let currency = offer.currency;
        let priced = |amount| Cents {
            amount,
            currency: currency.clone(),
        };
        Ok(Tier {
            id: offer.id.as_str().to_string(),
            quota_bytes: offer.quota.0,
            price_month: offer
                .price_cents_month
                .filter(|_| !offer.yearly_only)
                .map(priced),
            price_year: offer.price_cents_year.map(priced),
            currency,
            first_month_free: offer.first_month_free,
            yearly_only: offer.yearly_only,
            prepay: offer.prepay,
            methods: offer.methods,
        })
    }
}

/// The token server's tier list (`GET /v1/tiers`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tiers {
    /// The number of the signed price list that these prices are from; an order names it ([`Quote::list`]). 0: nothing is on sale.
    pub list: u64,
    pub tiers: Vec<Tier>,
    /// The payment methods a checkout takes: `sepa`, `card`, ...
    pub methods: Vec<String>,
    /// The sentence a buyer agrees to: the service starts before the days to withdraw are over.
    pub withdrawal_consent: Option<String>,
}

impl Tiers {
    /// Whether the token server takes cash by post (its methods name `cash`: it has its cash key
    /// and the operator's address; cash contract v1).
    #[must_use]
    pub fn takes_cash(&self) -> bool {
        self.methods
            .iter()
            .any(|m| m.trim() == crate::cash::CASH_METHOD)
    }

    /// Reads the answer of `GET /v1/tiers` (the contract's [`TiersAnswer`]).
    pub fn parse(text: &str) -> Result<Tiers, TokenError> {
        let answer: TiersAnswer = serde_json::from_str(text).map_err(|e| {
            TokenError::Protocol(format!("the tier list does not read as one: {e}"))
        })?;
        let tiers = answer
            .tiers
            .into_iter()
            .map(Tier::of_offer)
            .collect::<Result<Vec<Tier>, TokenError>>()?;
        Ok(Tiers {
            list: answer.ladder.map_or(0, |ladder| ladder.version),
            tiers,
            methods: answer.methods,
            withdrawal_consent: answer.legal.withdrawal_consent,
        })
    }
}

/// What the tier list says besides the tiers on sale: the tiers closed for now (their ids) and
/// the announced price changes (PRICES.md section 7).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TierNews {
    pub tiers: Tiers,
    pub closed: Vec<String>,
    pub changes: Vec<azlin_contract::ScheduledChange>,
}

impl TierNews {
    /// The tier list `text` (`GET /v1/tiers`).
    ///
    /// # Errors
    ///
    /// It does not read as one, or a tier without a size.
    pub fn parse(text: &str) -> Result<TierNews, TokenError> {
        let answer: TiersAnswer = serde_json::from_str(text).map_err(|e| {
            TokenError::Protocol(format!("the tier list does not read as one: {e}"))
        })?;
        Ok(TierNews {
            tiers: Tiers::parse(text)?,
            closed: answer
                .unavailable
                .iter()
                .map(|t| t.id.as_str().to_string())
                .collect(),
            changes: answer.scheduled_changes,
        })
    }
}

// ==== The checkout ====

/// A checkout: where the browser pays for a tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub checkout_id: String,
    /// The payment page to open in the browser.
    pub pay_url: String,
    pub tier: String,
    pub months: u32,
    /// What the token server charges for it: the answer's amount and currency, both or no
    /// checkout at all.
    pub charge: Charge,
    /// The token server's own test provider takes the payment (a development server).
    pub mock: bool,
    /// The signed price ladder version it locks (the answer's `lock.version`), when said.
    pub ladder_version: Option<u64>,
}

/// What a checkout buys: a new drive, the next months of a drive under its price lock, or
/// period tokens only - for a drive without a lock, or to move a drive to another tier
/// (`upgrade`: a bigger one, which the token server sells only while its capacity has room).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckoutFor<'a> {
    NewDrive,
    Renewal(&'a crate::vault::RenewalLock),
    PeriodTokens { upgrade: bool },
}

impl CheckoutFor<'_> {
    /// Its fields of the checkout's body.
    fn add_to(&self, body: &mut Value) {
        match self {
            CheckoutFor::NewDrive => {}
            CheckoutFor::Renewal(lock) => {
                body["renews"] = json!({
                    "checkout_id": lock.checkout_id.trim(),
                    "issue_key": lock.issue_key.trim(),
                });
            }
            CheckoutFor::PeriodTokens { upgrade } => {
                body["grant"] = json!("period_tokens");
                body["upgrade"] = json!(upgrade);
            }
        }
    }
}

/// Names the business that buys in the order `body`. A person has none, and the field is left out then.
fn name_business(body: &mut Value, vat_id: Option<&VatId>) {
    if let Some(id) = vat_id {
        body[BUSINESS_VAT_ID_FIELD] = json!(id.as_str());
    }
}

/// What `GET /v1/checkout/options` is asked for (azul-apps/iso/docs/PRICES.md §12.10): the tier, the months
/// paid at once, the payer's country and currency, the surfaces this app can show (`fields`,
/// `page`, `browser`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionsQuery<'a> {
    pub tier: &'a str,
    pub months: u32,
    pub country: &'a str,
    pub currency: &'a str,
    pub surfaces: &'a [&'a str],
}

/// How a checkout is paid (claim contract v1, extended): the provider and method of the payer's
/// pill, the first surface to open, the VAT country (the buyer's declared country of residence),
/// the consent the order needs, and - only for a method whose provider wants them in the
/// merchant's request - the payer's details. `Debug` names those details, never their text.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CheckoutVia<'a> {
    pub provider: &'a str,
    pub method: &'a str,
    pub surface: &'a str,
    pub vat_country: &'a str,
    /// The VAT number of a business that buys.
    pub business_vat_id: Option<&'a VatId>,
    pub withdrawal_consent: bool,
    /// `(field, text)` pairs (`name`, `email`, `national_id`) sent once as `payer`; empty for
    /// every method that asks the app for nothing.
    pub payer: &'a [(&'a str, &'a str)],
}

impl fmt::Debug for CheckoutVia<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let payer: Vec<&str> = self.payer.iter().map(|(field, _)| *field).collect();
        f.debug_struct("CheckoutVia")
            .field("provider", &self.provider)
            .field("method", &self.method)
            .field("surface", &self.surface)
            .field("vat_country", &self.vat_country)
            .field("business_vat_id", &self.business_vat_id)
            .field("withdrawal_consent", &self.withdrawal_consent)
            .field("payer", &payer)
            .finish()
    }
}

/// What the answer of a paid checkout says of the payment: the sale the token server booked
/// (its receipt, when it books one) and the months paid. Kept with the drive it paid for
/// ([`crate::pending::PaidRecord`]): the customer's receipt is made from it, never from today's
/// tier list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Paid {
    pub receipt: Option<ReceiptWire>,
    /// The months it pays for, as the answer says (0: not said).
    pub months: u32,
    /// The months paid so far (a monthly plan's grow as they are paid).
    pub months_paid: Option<u32>,
    /// The tier the answer names (empty: it names none).
    pub tier: String,
}

impl Paid {
    /// What `answer` says of the payment.
    #[must_use]
    fn of(answer: &CheckoutAnswer) -> Paid {
        Paid {
            receipt: answer.receipt.clone(),
            months: answer.months,
            months_paid: answer.months_paid,
            tier: answer.tier.trim().to_string(),
        }
    }
}

/// Where a checkout stands (`GET /v1/checkout/{id}`), as this app can act on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutStatus {
    /// Not paid yet (a cash checkout: its letter is on its way).
    Pending,
    /// Paid: the new drive, opened from the sign-up the token server sealed to the checkout's
    /// claim key (it answers it to every poll for 30 days), and what the answer says of the
    /// payment.
    Approved(Box<DriveBundle>, Paid),
    /// The payment was declined, or the cash refused: why. Nothing was paid, or what was paid
    /// is not coming back: the checkout is over.
    Declined(String),
    /// Paid, then the money went back (a refund, a returned debit, a chargeback): why, as the
    /// token server said it. NOT an end: the token server's restore approves the checkout again
    /// when the refund failed at the provider, a dispute was won, or the operator's `payments
    /// restore` says so - and its drive is then there for whoever holds the claim key. A checkout
    /// that has not been claimed yet stays on the list with its secret
    /// ([`crate::pending::poll`], X-DELTA-MONEY5-1).
    Reversed(String),
    /// The token server no longer has the checkout (it expired, or it answered the contract's
    /// `no_such_checkout`): why. Made by [`TokenServer::checkout_status`] from those two words
    /// of the server and from nothing else.
    Gone(String),
    /// Paid, but the sealed sign-up is gone (purged 30 days after the payment, or a checkout
    /// from before the claim keys): no poll can bring this drive any more.
    HandoverGone,
    /// Paid, and the sealed sign-up does not OPEN with the claim key (sealed to another key, or
    /// for another checkout): why. The only answer the list counts a strike for
    /// ([`crate::pending::UNOPENABLE_AFTER`]).
    Unopenable(String),
    /// Paid, and the sealed sign-up opens - or is no sealed text at all - but does not read as a
    /// drive or a renewal this app knows (a newer token server's contract, a damaged answer): why.
    /// Never an end: the sealed text is kept 30 days, and an update may read it (AZ-P6).
    Unreadable(String),
    /// Paid, and the sign-up holds months for a drive that exists, no new drive (a renewal, a
    /// tier change): claimed for the drive its checkout was made for.
    Renewal(Box<azlin_contract::RenewalSignup>, Paid),
    /// A status this app does not know (a newer token server): the status word.
    Unknown(String),
}

/// What a voucher bought.
#[derive(Debug)]
pub enum VoucherRedeemed {
    /// The drive's period grew by `days_added` (its months and its value pro rata, AZLINSEC17
    /// F29), to `period_until` (seconds since 1970).
    /// The drive's credentials must follow: `grant` goes to its [`crate::AzlinAccount::apply`].
    Extended {
        days_added: u32,
        period_until: Option<u64>,
        grant: crate::period::GrantChanged,
    },
    /// A new drive of the voucher's tier (its sign-up: save it before its first refresh).
    NewDrive(Box<DriveBundle>),
}

/// The checkout an answer of `POST /v1/checkout` describes (`months`: asked for, when it names
/// none). Its id and payment page may be empty: the caller says which it needs. The amount and
/// the currency it charges must be there ([`Charge`]).
fn checkout_of(value: &Value, months: u32) -> Result<Checkout, TokenError> {
    let text = |key: &str| value[key].as_str().unwrap_or_default().trim().to_string();
    Ok(Checkout {
        checkout_id: text("checkout_id"),
        pay_url: text("pay_url"),
        tier: text("tier"),
        months: value["months"]
            .as_u64()
            .and_then(|m| u32::try_from(m).ok())
            .unwrap_or(months),
        charge: Charge::of_answer(value)?,
        mock: value["mock"].as_bool().unwrap_or(false),
        ladder_version: value["ladder_version"].as_u64(),
    })
}

impl<'a> TokenServer<'a> {
    /// The tier list `answer` once its prices are the operator's own ([`crate::prices::check`]):
    /// every reading of `GET /v1/tiers` goes through here, so no price reaches a screen that no
    /// map key of the operator signed.
    fn signed_prices(&self, answer: Value) -> Result<Value, TokenError> {
        if let Some(seller) = self.seller()? {
            self.shown_by(&seller, &answer, |_| Ok(()))?;
        }
        Ok(answer)
    }

    /// Whose signature this server's prices carry; `None`: nobody's (a test cluster, where nothing is paid and which the
    /// apps mark TEST, and Azlin while the build does not say who signs).
    fn seller(&self) -> Result<Option<Seller>, TokenError> {
        match &self.operator {
            Some(operator) if operator.is_test() => Ok(None),
            Some(operator) => Seller::operator(operator).map(Some),
            None => Seller::azlin(),
        }
    }

    /// Checks the prices in the tier list `list`, gives the ladder on sale to `then` (`None`: nothing is on sale), and keeps the map
    /// key that signed only when `then` is content as well: an answer that is wrong in one place says nothing about keys.
    fn shown_by(
        &self,
        seller: &Seller,
        list: &Value,
        then: impl FnOnce(Option<&PriceLadder>) -> Result<(), TokenError>,
    ) -> Result<(), TokenError> {
        let seen = self.signers.as_ref().ok_or_else(|| {
            TokenError::Config(String::from(
                "The prices are not shown: this program does not keep which key signed the last ones.",
            ))
        })?;
        let last = seen.last(seller.issuer())?;
        let shown = crate::prices::check(list, seller, last, crate::now())?;
        then(shown.as_ref().map(|shown| &shown.ladder))?;
        match shown {
            Some(shown) if last != Some(shown.signer) => seen.keep(seller.issuer(), shown.signer),
            Some(_) | None => Ok(()),
        }
    }

    /// The payment options `answer` to `query`, once every amount in them is the signed one: the tier list is asked for
    /// again, because the options carry no signature.
    fn signed_options(&self, answer: Value, query: &OptionsQuery<'_>) -> Result<Value, TokenError> {
        let Some(seller) = self.seller()? else {
            return Ok(answer);
        };
        let list = self.call(Method::Get, "/v1/tiers", None, None)?;
        self.shown_by(&seller, &list, |ladder| {
            let ladder = ladder.ok_or_else(|| {
                TokenError::Protocol(String::from(
                    "The payment options are not shown: nothing is on sale.",
                ))
            })?;
            crate::prices::check_options(&answer, ladder, query.tier.trim(), query.months)
        })?;
        Ok(answer)
    }

    /// The tier list of `value`, its consent in the language of the app.
    fn tier_list(&self, value: &Value) -> Result<TierNews, TokenError> {
        let mut news = TierNews::parse(&value.to_string())?;
        let legal = serde_json::from_value::<azlin_contract::Legal>(value["legal"].clone());
        if let Ok(legal) = legal {
            news.tiers.withdrawal_consent = legal.consent(&self.language).map(str::to_string);
        }
        Ok(news)
    }

    /// The storage tiers and their prices.
    pub fn tiers(&self) -> Result<Tiers, TokenError> {
        let value = self.signed_prices(self.call(Method::Get, "/v1/tiers", None, None)?)?;
        self.tier_list(&value).map(|news| news.tiers)
    }

    /// The storage tiers priced for a buyer in `country` (ISO alpha-2, any case): the signed
    /// ladder's row in that country's currency where it has one, else the ladder as it is. No
    /// country: [`Self::tiers`].
    pub fn tiers_in(&self, country: &str) -> Result<Tiers, TokenError> {
        let country = country.trim().to_ascii_uppercase();
        if country.is_empty() {
            return self.tiers();
        }
        let path = format!("/v1/tiers?country={}", uri_encode(&country, true));
        let value = self.signed_prices(self.call(Method::Get, &path, None, None)?)?;
        self.tier_list(&value).map(|news| news.tiers)
    }

    /// The tier list with its news ([`TierNews`]).
    ///
    /// # Errors
    ///
    /// No answer, a refusal, an answer that does not read.
    pub fn tier_news(&self) -> Result<TierNews, TokenError> {
        self.tier_news_in("")
    }

    /// [`Self::tier_news`] priced for a buyer in `country` (empty: the ladder as it is).
    ///
    /// # Errors
    ///
    /// As [`Self::tier_news`].
    pub fn tier_news_in(&self, country: &str) -> Result<TierNews, TokenError> {
        let country = country.trim().to_ascii_uppercase();
        let path = if country.is_empty() {
            String::from("/v1/tiers")
        } else {
            format!("/v1/tiers?country={}", uri_encode(&country, true))
        };
        let value = self.signed_prices(self.call(Method::Get, &path, None, None)?)?;
        self.tier_list(&value)
    }

    /// A drive named `name` of tier `tier` without payment - a development token server only;
    /// a production one answers [`TokenError::is_checkout_only`].
    pub fn create_dev_drive(&self, name: &str, tier: &str) -> Result<DriveBundle, TokenError> {
        let body = json!({ "name": name.trim(), "tier": tier.trim() });
        let value = self.call(Method::Post, "/v1/drives", None, Some(&body))?;
        self.bundle_of(&value)
    }

    /// A checkout of what the buyer was shown in `quote` (a tier for 1, 3, 6, 12 or 24 months), paid by `method` (`sepa`,
    /// `card`, ...): where the browser pays. Its sign-up is sealed to `claim` (the public half
    /// is sent, `claim_kem`, or `claim_key` for an X25519 key of before); the drive comes with
    /// [`Self::checkout_status`], opened with it.
    pub fn checkout(
        &self,
        quote: &Quote,
        method: &str,
        claim: &ClaimKey,
        grant: CheckoutFor<'_>,
    ) -> Result<Checkout, TokenError> {
        let mut body = json!({
            "tier": quote.tier.trim(),
            "months": quote.months,
            "method": method.trim(),
        });
        body[SHOWN_FIELD] = json!(quote.shown(grant));
        claim.add_to_request(&mut body);
        grant.add_to(&mut body);
        let value = self.order(claim, &body)?;
        let checkout = checkout_of(&value, quote.months)?;
        if checkout.checkout_id.is_empty() || checkout.pay_url.is_empty() {
            return Err(TokenError::Protocol(String::from(
                "the checkout has no id or no payment page",
            )));
        }
        Ok(checkout)
    }

    /// The payment options for `query` (`GET /v1/checkout/options`): the offer's JSON text, for
    /// azlin-pay to read and narrow; `None` from a token server without them (a 404: an older one,
    /// whose checkout is claim contract v1's - a payment page in the browser).
    pub fn checkout_options(&self, query: &OptionsQuery<'_>) -> Result<Option<String>, TokenError> {
        match self.unchecked_options(query) {
            Ok(value) => Ok(Some(self.signed_options(value, query)?.to_string())),
            // A route the server does not have: an older token server, whose checkout is the
            // v1 one. A failure of the call is no such answer (X-AR5b-19): the caller says so.
            Err(e) if e.is_route_missing() => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// The payment options for `query` as they came: nobody has compared their prices with the signed ones yet.
    pub(super) fn unchecked_options(&self, query: &OptionsQuery<'_>) -> Result<Value, TokenError> {
        let path = format!(
            "/v1/checkout/options?tier={}&months={}&country={}&currency={}&surfaces={}",
            uri_encode(query.tier.trim(), true),
            query.months,
            uri_encode(&query.country.trim().to_ascii_uppercase(), true),
            uri_encode(query.currency.trim(), true),
            uri_encode(&query.surfaces.join(","), true),
        );
        self.call(Method::Get, &path, None, None)
    }

    /// A checkout of what the buyer was shown in `quote`, paid through `via` (claim contract v1,
    /// extended): its sign-up sealed to `claim` (the public half is sent), and the whole answer -
    /// its `surface` (a fields page with a client secret, a hosted page, a page for the browser)
    /// and `return` pages, for azlin-pay to check. The answer holds a client secret: never print
    /// or `Debug` it.
    ///
    /// # Errors
    ///
    /// No answer, a refusal, or an answer without a checkout id.
    pub fn checkout_via(
        &self,
        quote: &Quote,
        via: &CheckoutVia<'_>,
        claim: &ClaimKey,
        grant: CheckoutFor<'_>,
    ) -> Result<(Checkout, Value), TokenError> {
        let mut body = json!({
            "tier": quote.tier.trim(),
            "months": quote.months,
            "provider": via.provider.trim(),
            "method": via.method.trim(),
            "surface": via.surface.trim(),
            "vat_country": via.vat_country.trim().to_ascii_uppercase(),
            "withdrawal_consent": via.withdrawal_consent,
        });
        body[SHOWN_FIELD] = json!(quote.shown(grant));
        // The payer's details go only where the method's provider wants them in this request;
        // the token server passes them on and keeps none.
        if !via.payer.is_empty() {
            let payer: serde_json::Map<String, Value> = via
                .payer
                .iter()
                .map(|(field, text)| ((*field).to_string(), Value::from(text.trim())))
                .collect();
            body["payer"] = Value::Object(payer);
        }
        name_business(&mut body, via.business_vat_id);
        claim.add_to_request(&mut body);
        grant.add_to(&mut body);
        let value = self.order(claim, &body)?;
        let checkout = checkout_of(&value, quote.months)?;
        if checkout.checkout_id.is_empty() {
            return Err(TokenError::Protocol(String::from("the checkout has no id")));
        }
        Ok((checkout, value))
    }

    /// A cash checkout of what the buyer was shown in `quote` (cash contract v1): `POST /v1/checkout
    /// {"method": "cash"}` with the VAT country and the order's consent, its sign-up sealed to
    /// `claim` - no provider, no surface: the token server answers the activation code, the
    /// address to post the cash to and the checkout's end, all in the answer for azlin-pay to
    /// read. 400 `cash_unavailable` from a server that takes no cash.
    ///
    /// # Errors
    ///
    /// No answer, a refusal, or an answer without a checkout id.
    pub fn checkout_cash(
        &self,
        quote: &Quote,
        vat_country: &str,
        business_vat_id: Option<&VatId>,
        withdrawal_consent: bool,
        claim: &ClaimKey,
        grant: CheckoutFor<'_>,
    ) -> Result<(Checkout, Value), TokenError> {
        let mut body = json!({
            "tier": quote.tier.trim(),
            "months": quote.months,
            "method": crate::cash::CASH_METHOD,
            "vat_country": vat_country.trim().to_ascii_uppercase(),
            "withdrawal_consent": withdrawal_consent,
        });
        body[SHOWN_FIELD] = json!(quote.shown(grant));
        name_business(&mut body, business_vat_id);
        claim.add_to_request(&mut body);
        grant.add_to(&mut body);
        let value = self.order(claim, &body)?;
        let checkout = checkout_of(&value, quote.months)?;
        if checkout.checkout_id.is_empty() {
            return Err(TokenError::Protocol(String::from("the checkout has no id")));
        }
        Ok((checkout, value))
    }

    /// What `months` months of `tier` cost under the price lock `lock` now, for a computer that does not know the price of the lock
    /// (another one paid for it). It sends an order that names no price: the token server makes none and answers what it costs. The
    /// buyer sees that price, and the order that he then places names it as the most he pays.
    ///
    /// # Errors
    ///
    /// No answer, or another refusal ([`TokenError::is_lock_refused`]: the lock counts no more).
    pub fn renewal_price(
        &self,
        tier: &str,
        months: u32,
        method: &str,
        lock: &crate::vault::RenewalLock,
    ) -> Result<Cents, TokenError> {
        let claim = ClaimKey::generate().map_err(|e| TokenError::Config(e.to_string()))?;
        let mut body = json!({
            "tier": tier.trim(),
            "months": months,
            "method": method.trim(),
        });
        claim.add_to_request(&mut body);
        CheckoutFor::Renewal(lock).add_to(&mut body);
        let reply = self.exchange(Method::Post, "/v1/checkout", None, Some(&body))?;
        if reply.is_success() {
            return Err(TokenError::Protocol(String::from(
                "the token server took an order that names no price",
            )));
        }
        match serde_json::from_slice::<CheckoutRefusal>(&reply.body) {
            Ok(CheckoutRefusal::PriceChanged { now: Some(price) }) => Ok(price),
            Ok(_) | Err(_) => Err(super::refusal(&reply, false)),
        }
    }

    /// `POST /v1/checkout` of the order `body`, named by one key per attempt: the attempt is its
    /// claim key's, so the order asked again after a lost answer gets its first answer instead
    /// of being a second checkout ([`IdempotentScope::Checkout`]).
    fn order(&self, claim: &ClaimKey, body: &Value) -> Result<Value, TokenError> {
        self.named(IdempotentScope::Checkout, "", &claim.public_base64(), |key| {
            self.grant(Method::Post, "/v1/checkout", None, Some(body), key)
        })
    }

    /// Ends the monthly plan of `checkout_id` (`POST /v1/checkout/{id}/cancel {"issue_key"}`,
    /// the cancel button of § 312k BGB): no more payments; the months paid stay and are still
    /// issued.
    ///
    /// # Errors
    ///
    /// No answer, or the token server's refusal (`not_recurring`, `issue_key_wrong`).
    pub fn cancel_plan(&self, checkout_id: &str, issue_key: &str) -> Result<(), TokenError> {
        let path = format!("/v1/checkout/{}/cancel", check_id(checkout_id.trim())?);
        let body = json!({ "issue_key": issue_key.trim() });
        self.call_or_null(Method::Post, &path, None, Some(&body))?;
        Ok(())
    }

    /// The checkout `checkout_id` on another surface (`POST /v1/checkout/{id}/surface`, the
    /// fallback chain: the hosted page, the browser): the answer, its `surface` for azlin-pay to
    /// check. It holds a client secret: never print it.
    pub fn checkout_surface(&self, checkout_id: &str, kind: &str) -> Result<Value, TokenError> {
        let path = format!("/v1/checkout/{}/surface", check_id(checkout_id.trim())?);
        self.call_or_null(Method::Post, &path, None, Some(&json!({ "kind": kind.trim() })))
    }

    /// Abandons the checkout `checkout_id` (`POST /v1/checkout/{id}/abandon`): the provider
    /// session expires, so a forgotten browser tab can never take money for it - unless it
    /// was paid meanwhile, which the token server refuses as `checkout_paid` (409). Only an
    /// answer whose [`AbandonAnswer::is_over`] lets the checkout's claim key go
    /// ([`crate::pending::abandon`]). Named by its key ([`IdempotentScope::Abandon`]): an
    /// abandon whose answer was lost is asked again and gets its first answer.
    ///
    /// # Errors
    ///
    /// No answer, a refusal (`checkout_paid`, `provider_unavailable`: the session may still
    /// be paid), an answer that is not one.
    pub fn abandon_checkout(&self, checkout_id: &str) -> Result<AbandonAnswer, TokenError> {
        let id = check_id(checkout_id.trim())?;
        let path = format!("/v1/checkout/{id}/abandon");
        let body = json!({});
        let value = self.named(IdempotentScope::Abandon, id, "", |key| {
            self.grant(Method::Post, &path, None, Some(&body), key)
        })?;
        let wire: AbandonWire = serde_json::from_value(value).map_err(|e| {
            TokenError::Protocol(format!("the abandon's answer does not read as one: {e}"))
        })?;
        if wire.checkout_id.as_str() != checkout_id.trim() {
            return Err(TokenError::Protocol(String::from(
                "the abandon's answer is about another checkout",
            )));
        }
        Ok(wire.answer)
    }

    /// Where the checkout `checkout_id` stands; once it is paid, the new drive - its sign-up
    /// opened with `claim`, the key the checkout named (every poll for 30 days answers it).
    /// An approved checkout whose sign-up is gone or does not open is said as such
    /// ([`CheckoutStatus::HandoverGone`], [`CheckoutStatus::Unopenable`]): asking again
    /// changes neither.
    ///
    /// # Errors
    ///
    /// No answer, a refusal other than `no_such_checkout` (a 404 without that word included),
    /// an answer that does not read as the contract's [`CheckoutAnswer`].
    pub fn checkout_status(
        &self,
        checkout_id: &str,
        claim: &ClaimKey,
    ) -> Result<CheckoutStatus, TokenError> {
        let id = checkout_id.trim();
        let answer = match self.checkout_answer(id) {
            Ok(answer) => answer,
            // The token server's own word, `no_such_checkout`, is the end of the checkout. A
            // bare 404 (a route missing in a rollback, a proxy's page) and a 404 of another word
            // are not: the checkout may be paid, so it is asked again (AZ-P1).
            Err(e) if e.is_no_such_checkout() => return Ok(CheckoutStatus::Gone(e.said())),
            Err(e) => return Err(e),
        };
        let paid = Paid::of(&answer);
        let said = |reason: Option<String>, default: &str| {
            reason
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty())
                .unwrap_or_else(|| default.to_string())
        };
        Ok(match answer.status {
            // A cash checkout waits for its letter like any unpaid one (cash contract v1).
            CheckoutStatusWire::Pending { .. } | CheckoutStatusWire::AwaitingCash { .. } => {
                CheckoutStatus::Pending
            }
            // The plaintext `signup` of a token server without claims is never taken: anyone
            // who knew the checkout id could have read it.
            CheckoutStatusWire::Approved {
                sealed_signup: None,
            } => CheckoutStatus::HandoverGone,
            CheckoutStatusWire::Approved {
                sealed_signup: Some(sealed),
            } if sealed.trim().is_empty() => CheckoutStatus::HandoverGone,
            CheckoutStatusWire::Approved {
                sealed_signup: Some(sealed),
            } => self.opened(claim, id, &sealed, paid),
            CheckoutStatusWire::Declined { decline, reason } => {
                let text = decline.and_then(|d| d.text.or(d.reason));
                CheckoutStatus::Declined(said(reason.or(text), "the payment was declined"))
            }
            // Not the end of the checkout: the token server puts a reversed one back when the
            // refund failed or the dispute was won (X-DELTA-MONEY5-1).
            CheckoutStatusWire::Reversed { reason } => {
                CheckoutStatus::Reversed(said(reason, "a refund or a chargeback"))
            }
            // The operator did not take the letter's cash (the amount, the slip).
            CheckoutStatusWire::Rejected { reason } => {
                CheckoutStatus::Declined(said(reason, "the cash sent was not accepted"))
            }
            CheckoutStatusWire::Expired { reason } => {
                CheckoutStatus::Gone(said(reason, "the checkout expired at the token server"))
            }
            CheckoutStatusWire::Unknown => CheckoutStatus::Unknown(String::from(
                "the token server names a checkout status this app does not know",
            )),
        })
    }

    /// The answer of `GET /v1/checkout/{id}`, read as the contract's [`CheckoutAnswer`] and
    /// checked to be about the checkout asked for. The one read both [`Self::checkout_status`]
    /// and [`Self::checkout_paid`] make.
    fn checkout_answer(&self, id: &str) -> Result<CheckoutAnswer, TokenError> {
        if id.is_empty() {
            return Err(TokenError::Config(String::from(
                "There is no checkout to ask about.",
            )));
        }
        let path = format!("/v1/checkout/{}", uri_encode(id, true));
        let value = self.call(Method::Get, &path, None, None)?;
        let answer: CheckoutAnswer = serde_json::from_value(value).map_err(|e| {
            TokenError::Protocol(format!("the checkout's answer does not read as one: {e}"))
        })?;
        if answer.checkout_id.as_str() != id {
            return Err(TokenError::Protocol(String::from(
                "the answer is about another checkout",
            )));
        }
        Ok(answer)
    }

    /// What the payment of the checkout `checkout_id` is as the token server tells it NOW - its
    /// receipt, the months, the tier -, without opening the checkout's sign-up (no claim key is
    /// needed, and a sign-up that is gone or does not read changes nothing here): `Some` once the
    /// checkout is approved, `None` for any other status. What a paid checkout is asked again
    /// for, after its drive was delivered, when the first answer named no receipt: the token
    /// server books the sale a moment after the approval, and a sale in another currency waits
    /// for its euros ([`crate::pending::ReceiptDue`]).
    ///
    /// # Errors
    ///
    /// No answer, a refusal (`no_such_checkout` included: it is not read as an end here), an
    /// answer that does not read as the contract's [`CheckoutAnswer`].
    pub fn checkout_paid(&self, checkout_id: &str) -> Result<Option<Paid>, TokenError> {
        let answer = self.checkout_answer(checkout_id.trim())?;
        Ok(match answer.status {
            CheckoutStatusWire::Approved { .. } => Some(Paid::of(&answer)),
            CheckoutStatusWire::Pending { .. }
            | CheckoutStatusWire::AwaitingCash { .. }
            | CheckoutStatusWire::Declined { .. }
            | CheckoutStatusWire::Reversed { .. }
            | CheckoutStatusWire::Rejected { .. }
            | CheckoutStatusWire::Expired { .. }
            | CheckoutStatusWire::Unknown => None,
        })
    }

    /// A voucher `code` (`POST /v1/vouchers/redeem`), named by the call's idempotency `key` -
    /// the same on every try, so a lost answer is answered again instead of "not valid": on the
    /// drive `drive` (its id and this device's drive token, which it does not spend) the days it
    /// added; without one a new drive of `tier` (empty: the voucher's own, else the token
    /// server's default) - asked again, the same drive.
    ///
    /// # Errors
    ///
    /// [`TokenError::Config`] for an empty code (nothing is sent); the token server's refusals
    /// (`voucher_invalid`, `voucher_too_small`, `bad_tier`, `drive_banned`).
    pub fn redeem_voucher(
        &self,
        code: &str,
        drive: Option<(&str, &str)>,
        tier: &str,
        key: &IdempotencyKey,
    ) -> Result<VoucherRedeemed, TokenError> {
        let code = code.trim();
        if code.is_empty() {
            return Err(TokenError::Config(String::from("There is no voucher code.")));
        }
        let Some((drive_id, drive_token)) = drive else {
            let mut body = json!({ "code": code });
            if !tier.trim().is_empty() {
                body["tier"] = json!(tier.trim());
            }
            let value = self.grant(Method::Post, "/v1/vouchers/redeem", None, Some(&body), key)?;
            return Ok(VoucherRedeemed::NewDrive(Box::new(
                self.bundle_of(&value)?,
            )));
        };
        let body = json!({ "code": code, "drive_id": check_id(drive_id)? });
        let value = self.grant(
            Method::Post,
            "/v1/vouchers/redeem",
            Some(self.token_of(drive_token)?),
            Some(&body),
            key,
        )?;
        // An older token server answers whole months only.
        let days_added = value["days_added"]
            .as_u64()
            .or_else(|| value["months_added"].as_u64().map(|m| m.saturating_mul(30)))
            .and_then(|d| u32::try_from(d).ok())
            .unwrap_or(0);
        Ok(VoucherRedeemed::Extended {
            days_added,
            period_until: value["period_until"]
                .as_str()
                .and_then(azul_storage::time::parse_iso8601),
            grant: crate::period::GrantChanged::of(drive_id),
        })
    }
}

impl TokenServer<'_> {
    /// The sealed sign-up of the approved checkout `checkout_id` opened with `claim`: the new
    /// drive (as this device keeps it: [`TokenServer::bundle_of`]), a renewal's months, or why it
    /// does not open.
    fn opened(
        &self,
        claim: &ClaimKey,
        checkout_id: &str,
        sealed: &str,
        paid: Paid,
    ) -> CheckoutStatus {
        let signup = match claim.open(checkout_id, sealed) {
            Ok(signup) => signup,
            // It does not open with this checkout's key: another key, another checkout, a changed
            // byte. Asked once more (the first answer may have been damaged), then given up.
            Err(ClaimError::Open) => {
                return CheckoutStatus::Unopenable(ClaimError::Open.to_string())
            }
            // Not a sealed text (not base64, too short, not UTF-8): a damaged answer, asked again.
            Err(e) => return CheckoutStatus::Unreadable(e.to_string()),
        };
        // A renewal's or a tier change's sign-up adds months to a drive that exists: it holds no
        // drive to open.
        if let Ok(renewal) = serde_json::from_str::<azlin_contract::RenewalSignup>(&signup) {
            return CheckoutStatus::Renewal(Box::new(renewal), paid);
        }
        let bundle = serde_json::from_str::<Value>(&signup)
            .map_err(|_| TokenError::Protocol(String::from("the answer is not JSON")))
            .and_then(|value| self.bundle_of(&value));
        match bundle {
            Ok(bundle) => CheckoutStatus::Approved(Box::new(bundle), paid),
            Err(e) => CheckoutStatus::Unreadable(e.to_string()),
        }
    }
}
