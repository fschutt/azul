//! Paying for an account: for a new one, for its next months, and for more storage.
//!
//! | step | what | when the program ends in the middle |
//! |---|---|---|
//! | [`Paying::on_sale`] | the storage sends the signed list, and this computer checks it | the same again |
//! | [`Paying::ways`] | the site says how somebody in this country can pay | the same again |
//! | [`Paying::order`] | the site takes the order | nobody has seen the page to pay, so nobody has paid |
//! | | the order is written down, and only then the person gets the page | [`Paying::open`] has it, and it goes on |
//! | [`Paying::go_on`] | the person has paid: the site signs a month, the account gets it, the storage hears of it | each part is asked again and answered as before |
//!
//! Example: Anna wants 1 TB. She pays on the page of the bank, and the power goes out. The next morning the app finds her order in its folder,
//! asks the site, and has the month for her account. While that order is open it takes no second one ([`NotPaid::StillOpen`]), so she cannot
//! pay twice by pressing the button again.
//!
//! **The site does not learn who has paid for which account.** An order says nothing of an account. What the payment brings are months that the
//! site signs without seeing them, and it gets one back with the number of an account ([`crate::period`]). When the account is paid for some more
//! days anyway, the first month goes there hours after the payment, so that the two do not follow each other.
//!
//! **Where the money goes** says the signed map of the storage ([`SoldBy`]). Neither a server nor the line of an invitation can name another site.

use std::{fmt, sync::Arc, time::Duration};

use azlin_client::{first::AccountAddress, Client};
use azlin_cluster_map::{keys::Issuer, names::HostName, pay_at::PayAt};
use azlin_contract::{
    AbandonAnswer, ActionAnswer, Cents, Currency, IssueRefusal, LadderTier, Months, PriceLadder,
    RedeemRefusal, RenewalSignup, VatId,
};
use azlin_seams::AccountKind;
use azlin_wire::verbs::{EntitlementTaken, WhyNever};
use azul_storage::{runtime::block_on, Drive, Transport};
use serde_json::Value;

use super::{
    fault::Fault,
    folder::{here, Account, AccountFolder, Here},
    months::months_of,
    this_device::ThisDevice,
};
use crate::{
    claim::ClaimKey,
    period::{
        asks_again, first_look_delay_from, holds_months, issue_for, issue_next, known_expired,
        spend_settled, Issued, PeriodToken, DOUBTS_PER_LOOK, FIRST_LOOK_MAX_SECS, MAX_ROUNDS,
        REDEEM_AHEAD_SECS,
    },
    prices::{SeenSigners, Seller},
    token::{
        AccountHas, Checkout, CheckoutFor, CheckoutStatus, CheckoutVia, Doubt, OptionsQuery,
        PriceChanged, Quote, Site, TokenError, TokenServer,
    },
    vault::{DriveTokens, GivenMonth, OpenOrder, RenewalLock, VaultGrant, VaultState, WaitsFor},
};

/// Who sells the storage, and at which site he takes the money. Both come out of the signed map that the client has checked, and out of nothing
/// else. The app shows the name of the site before the person pays there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoldBy {
    pub issuer: Issuer,
    pub site: HostName,
}

impl SoldBy {
    /// Who sells in the storage of `client`. `None`: this storage takes no money, or this computer has not heard yet who runs it.
    ///
    /// Somebody who has no account yet gets it too, as soon as she has accepted the storage: until the first sign-in the client goes by the
    /// signed list with the first servers.
    #[must_use]
    pub fn of(client: &Client) -> Option<SoldBy> {
        let seller = client.seller()?;
        match seller.pay_at {
            PayAt::Site { host } => Some(SoldBy {
                issuer: seller.issuer,
                site: host,
            }),
            PayAt::Nobody => None,
        }
    }
}

/// The kind of the account that somebody gets with this plan.
///
/// So far everybody who pays gets an account for one person: the price list says how big a plan is and nothing about seats.
#[must_use]
pub const fn kind_of(_plan: &LadderTier) -> AccountKind {
    AccountKind::Personal
}

/// The signed list of what is sold today.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnSale {
    ladder: PriceLadder,
}

impl OnSale {
    /// The plans with their prices.
    #[must_use]
    pub fn plans(&self) -> &[LadderTier] {
        &self.ladder.tiers
    }

    /// The plan with this name, for example `1TB`. `None`: it is not sold any more.
    #[must_use]
    pub fn plan(&self, name: &str) -> Option<&LadderTier> {
        self.ladder.tiers.iter().find(|plan| plan.id == name)
    }

    /// The currency in which the operator has made his prices. The site can take another one, by the country of the person.
    #[must_use]
    pub fn currency(&self) -> Option<Currency> {
        Currency::parse(&self.ladder.currency).ok()
    }

    /// A list that nobody has signed, for the test of a page.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub const fn unsigned(ladder: PriceLadder) -> OnSale {
        OnSale { ladder }
    }

    /// The price of `months` months, for the button that orders them. `None`: the plan is not sold like that.
    #[must_use]
    pub fn price(&self, plan: &str, months: Months, currency: &Currency) -> Option<Quote> {
        let months = months.get();
        let amount = self.ladder.charge(plan, months, currency.as_str())?;
        Some(Quote {
            list: self.ladder.version,
            price: Cents {
                amount,
                currency: currency.clone(),
            },
            tier: plan.to_string(),
            months,
            at_most: false,
        })
    }

    /// How many days of the plan `to` somebody gets for `days` that are left of `from`. The app asks her before she takes a bigger plan.
    ///
    /// Example: Anna has 40 days left of 1 TB for 5 euros and takes 2 TB for 10 euros. She has 20 days of 2 TB, and then her new month.
    ///
    /// The site counts the same way. When it changes its prices in between, its answer is another one ([`Stand::credited_days`]).
    #[must_use]
    pub fn days_in(&self, days: u32, from: &str, to: &str) -> u32 {
        let month = |name: &str| {
            let price = self.plan(name)?.prices.get(&self.ladder.currency)?;
            let cents = if price.month_cents > 0 {
                price.month_cents
            } else {
                price.year_cents / 12
            };
            u64::try_from(cents).ok().filter(|cents| *cents > 0)
        };
        let worths = month(from)
            .zip(month(to))
            .or_else(|| size_of(from).zip(size_of(to)));
        let Some((old, new)) = worths else {
            return 0;
        };
        u32::try_from(u64::from(days).saturating_mul(old) / new.max(1)).unwrap_or(u32::MAX)
    }
}

/// How big a plan is in GB, by its name: `100GB` or `1TB`. A plan that is not sold any more has no price, and then the sizes are compared.
fn size_of(name: &str) -> Option<u64> {
    let (number, times) = match name.strip_suffix("TB") {
        Some(number) => (number, 1000),
        None => (name.strip_suffix("GB")?, 1),
    };
    number.parse::<u64>().ok()?.checked_mul(times)
}

/// What the months are for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonthsFor {
    /// An account that nobody has paid for yet.
    NewAccount,
    /// The next months of the plan that the account has.
    SamePlan,
    /// More storage. The account changes its plan with the first month, and the days that are left are counted in the new one
    /// ([`OnSale::days_in`]).
    BiggerPlan,
}

impl MonthsFor {
    /// Whether the site looks first if the storage has room for it. Whoever pays for the same size again has his place already.
    const fn takes_room(self) -> bool {
        match self {
            MonthsFor::NewAccount | MonthsFor::BiggerPlan => true,
            MonthsFor::SamePlan => false,
        }
    }

    const fn changes_the_plan(self) -> bool {
        match self {
            MonthsFor::BiggerPlan => true,
            MonthsFor::NewAccount | MonthsFor::SamePlan => false,
        }
    }
}

/// How somebody pays.
#[derive(Clone, Copy, Debug)]
pub enum With<'a> {
    /// One of the [`Paying::ways`].
    Online(CheckoutVia<'a>),
    /// A letter with cash.
    Cash {
        vat_country: &'a str,
        business_vat_id: Option<&'a VatId>,
        withdrawal_consent: bool,
    },
}

/// An order that the site has taken and that this computer has written down. Now the person can pay.
pub struct ToPay {
    /// Its number, for [`Paying::page`] and [`Paying::give_up`].
    pub order: String,
    /// What it costs. For more months under an earlier order it can be less than the price that was shown, and never more.
    pub costs: Cents,
    /// The answer of the site, for azlin-pay: the page to pay on, or the code and the address of a letter. It can hold a secret of the payment
    /// company.
    pub answer: Value,
}

impl fmt::Debug for ToPay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToPay")
            .field("order", &self.order)
            .field("costs", &self.costs)
            .finish_non_exhaustive()
    }
}

/// What became of an order that the person does not want any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GivenUp {
    /// Nobody can pay it now.
    Over,
    /// It is paid already. [`Paying::go_on`] fetches the months.
    IsPaid,
    /// The site cannot stop it: a letter with cash is in the post. The order stays.
    OnItsWay,
}

/// How an order stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderIs {
    /// Nobody has paid it yet, or the payment company has not said so.
    Unpaid,
    /// It is paid, and its months are written down here. The order is not asked about again.
    Paid,
    /// Nobody can pay it any more, and why. It is not asked about again.
    Over(String),
    /// It was paid, and the money went back. The order stays: a payment that was taken back by mistake comes again.
    TakenBack(String),
    /// It is paid, and no program can fetch what the payment brought ([`WaitsFor::Operator`]). Only the operator can help, with the number of the
    /// order. The person can place another order in the meantime.
    NeedsHelp(String),
    /// The site did not say.
    NotKnown(TokenError),
}

/// An order and how it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderStands {
    pub order: OpenOrder,
    pub is: OrderIs,
}

/// Until when an account is paid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaidUntil {
    /// In seconds since 1970.
    pub until: u64,
    /// Its plan, for example `1TB`. `None`: the site did not name it.
    pub plan: Option<String>,
}

impl PaidUntil {
    /// How many days are left at `now`, today included, for [`OnSale::days_in`]. An account ends at midnight, and the site counts the days in the
    /// same way.
    #[must_use]
    pub fn days_left(&self, now: u64) -> u32 {
        const DAY: u64 = 86_400;
        let days = (self.until / DAY).saturating_sub(now / DAY);
        u32::try_from(days).unwrap_or(u32::MAX)
    }
}

/// Whether the storage has heard what the account paid for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageHas {
    /// It has.
    It,
    /// This computer could not bring it. The program of the operator brings it, usually within a minute, and the next [`Paying::go_on`] of a new
    /// account tries again.
    NotYet(NotPaid),
    /// What was paid will never count. The person has to write to the operator.
    Never(NeverCounts),
}

/// Why the storage never takes what an account has paid for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeverCounts {
    /// The storage says so.
    Said(WhyNever),
    /// The site has signed two different papers with one number.
    AnotherWithThisNumber,
}

/// A paid order that brings no more months, and nobody has paid for the account since then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EndedOrder {
    pub order: String,
    /// Its plan, for example `1TB`.
    pub plan: String,
    pub why: WhyEnded,
}

/// Why a paid order brings no more months.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhyEnded {
    /// No computer of the person has fetched a month for 25 days, so the site has ended the monthly payment. It gives the money for that month
    /// back. The payments themselves were in order, so no app may say that the bank refused one.
    NobodyFetched,
    /// The money went back, for example because the bank has reversed the payment. When that was a mistake, the months come again.
    TakenBack,
    /// The money went back more than once, so the site does not take the monthly payment any more.
    PaymentsStopped,
    /// Only the operator can help, with the number of the order.
    NeedsHelp,
}

impl WhyEnded {
    /// `None`: this end is no loss, or none at all.
    fn of(refusal: &IssueRefusal) -> Option<WhyEnded> {
        match refusal {
            IssueRefusal::NobodyFetched => Some(WhyEnded::NobodyFetched),
            IssueRefusal::NotPaid => Some(WhyEnded::TakenBack),
            IssueRefusal::MandateStopped => Some(WhyEnded::PaymentsStopped),
            IssueRefusal::IssueKeyWrong | IssueRefusal::NoSuchCheckout => Some(WhyEnded::NeedsHelp),
            // Another computer of the person has fetched the months, and the account has them.
            IssueRefusal::AlreadyIssued => None,
            // These end no order.
            IssueRefusal::BadRequest
            | IssueRefusal::IssueKeyRequired
            | IssueRefusal::KeyIdRequired
            | IssueRefusal::NotDue { .. }
            | IssueRefusal::KeyChanged { .. }
            | IssueRefusal::IssuerKeyMissing
            | IssueRefusal::TryAgain
            | IssueRefusal::Unavailable
            | IssueRefusal::Unknown => None,
        }
    }
}

/// The order that ended last, as long as nobody has paid for the account since then.
fn last_end(state: &VaultState) -> Option<EndedOrder> {
    let ends = state.grants.iter().filter_map(|grant| {
        let why = WhyEnded::of(grant.ended_by.as_ref()?)?;
        Some((grant.ended_at?, grant, why))
    });
    let (at, grant, why) = ends.max_by_key(|(at, ..)| *at)?;
    let paid_since = state.locks.iter().any(|lock| lock.kept_at > at)
        || state.given.iter().any(|month| month.at > at);
    (!paid_since).then(|| EndedOrder {
        order: grant.checkout_id.clone(),
        plan: grant.tier.clone(),
        why,
    })
}

/// What one [`Paying::go_on`] has found and done.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stand {
    pub orders: Vec<OrderStands>,
    /// `None`: nobody has paid for the account yet, as far as this computer knows.
    pub paid: Option<PaidUntil>,
    /// The account has changed its plan now, and so many days of the old one were counted in the new one. The site says it once: when that answer is
    /// lost, this stays empty, and [`Stand::paid`] has the new plan and its end.
    pub credited_days: Option<u32>,
    /// `None`: there was nothing to bring, so an account that is paid can be opened.
    pub storage: Option<StorageHas>,
    /// Somebody has paid for months that the account has not got yet. As long as a new account is not paid and this is set, nobody orders again: its
    /// first month is on the way.
    pub months_to_come: bool,
    /// A paid order brings no more months, and nobody has paid since then. The app says why and offers to pay again.
    pub ended: Option<EndedOrder>,
    /// When the next month is to be fetched, in seconds since 1970. An app that shows an unpaid order asks every few seconds anyway.
    pub look_again: Option<u64>,
    /// What did not work. The next call tries it again.
    pub troubles: Vec<NotPaid>,
}

/// Why something with a payment did not work. No money was lost by any of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotPaid {
    /// The account of this computer, or its folder.
    Account(Fault),
    /// This storage sells nothing.
    NothingOnSale,
    /// The site gave no answer, or said no.
    Site(TokenError),
    /// The site did not take a month that was paid. The month stays here for the next time.
    Month(RedeemRefusal),
    /// An earlier order is still open. The person pays that one, or gives it up.
    StillOpen(Box<OpenOrder>),
    /// There is no such order here.
    NoSuchOrder,
    /// The site wanted another price than the one that was shown. The order was given up, and nobody has paid it.
    OtherPrice(PriceChanged),
    /// This computer could not write the order down. The order was given up, and nobody has paid it.
    NotWrittenDown(Fault),
}

impl fmt::Display for NotPaid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotPaid::Account(why) => why.fmt(f),
            NotPaid::NothingOnSale => f.write_str("this storage sells nothing"),
            NotPaid::Site(TokenError::Connect(why)) => {
                write!(f, "the site that takes the payment does not answer: {why}")
            }
            NotPaid::Site(
                TokenError::Refused { code, message, .. } | TokenError::Busy { code, message, .. },
            ) => {
                let said = if message.is_empty() { code } else { message };
                write!(f, "the site that takes the payment says: {said}")
            }
            NotPaid::Site(
                TokenError::SignIn(why) | TokenError::Protocol(why) | TokenError::Config(why),
            ) => f.write_str(why),
            NotPaid::Month(why) => write!(
                f,
                "the site did not take a month that was paid ({}); it is kept for the next time",
                why.as_str()
            ),
            NotPaid::StillOpen(order) => write!(
                f,
                "an order for {} is still open; pay it or give it up first",
                order.tier
            ),
            NotPaid::NoSuchOrder => f.write_str("this order is not on this computer"),
            NotPaid::OtherPrice(why) => write!(f, "the price has changed, and nothing was paid: {why}"),
            NotPaid::NotWrittenDown(why) => write!(
                f,
                "this computer could not write the order down, so it was given up and nothing was paid: {why}"
            ),
        }
    }
}

impl std::error::Error for NotPaid {}

impl From<Fault> for NotPaid {
    fn from(why: Fault) -> NotPaid {
        NotPaid::Account(why)
    }
}

impl From<TokenError> for NotPaid {
    fn from(why: TokenError) -> NotPaid {
        NotPaid::Site(why)
    }
}

/// Who takes the signed paper that says what an account has paid for. That is the storage; a test has one in memory.
pub trait TakesPaper {
    /// # Errors
    ///
    /// The storage does not answer, or the paper is not signed by its payment service.
    fn takes(&self, paper: Vec<u8>) -> Result<EntitlementTaken, Fault>;
}

impl TakesPaper for Client {
    fn takes(&self, paper: Vec<u8>) -> Result<EntitlementTaken, Fault> {
        // The word of one server. It only decides what the person reads: when the account is not paid after all, the storage does not open it.
        Ok(*block_on(self.entitlement_put(paper))??.to_ask_next())
    }
}

/// What a [`Paying`] is made of.
pub struct PayingParts<'a> {
    pub folder: &'a AccountFolder,
    pub sold_by: SoldBy,
    /// The way to the site.
    pub http: Arc<dyn Transport>,
    /// The drive of the first space ([`SpaceDrive::files`](crate::space::SpaceDrive::files)), once the account is open. What was paid for is kept
    /// there as well, so the other computers of the person go on with it.
    pub files: Option<Arc<dyn Drive>>,
    /// The language of the texts that a buyer agrees to, for example `de`.
    pub language: String,
}

/// The payments for the account in one folder.
pub struct Paying {
    folder: AccountFolder,
    address: AccountAddress,
    /// The servers may not have the account yet.
    is_new: bool,
    sold_by: SoldBy,
    http: Arc<dyn Transport>,
    months: DriveTokens,
    language: String,
    /// The pauses between two tries, in a test.
    pause: Option<Duration>,
}

impl fmt::Debug for Paying {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Paying")
            .field("account", &self.address.account)
            .field("sold_by", &self.sold_by)
            .finish_non_exhaustive()
    }
}

impl Paying {
    /// The signed list of what the storage sells today. It needs no account, so a window can show it before somebody begins one. Which key has
    /// signed the last one is written down among the keys of `folder`.
    ///
    /// # Errors
    ///
    /// The storage does not answer or sells nothing, or the list is not the operator's.
    pub fn on_sale(
        folder: &AccountFolder,
        client: &Client,
        issuer: Issuer,
        now: i64,
    ) -> Result<OnSale, NotPaid> {
        let prices = block_on(client.price_list())
            .map_err(Fault::from)?
            .map_err(Fault::from)?
            .to_check();
        let (_, signed) = prices.lists.ok_or(NotPaid::NothingOnSale)?;
        let seller = Seller::storage(issuer);
        let seen = SeenSigners::new(Arc::clone(folder.keys()));
        let last = seen.last(&issuer)?;
        let shown = crate::prices::on_sale(&signed, &seller, last, now)?;
        if last != Some(shown.signer) {
            seen.keep(&issuer, shown.signer)?;
        }
        Ok(OnSale {
            ladder: shown.ladder,
        })
    }

    /// The payments for an account that was begun in `folder` ([`SignUp::begin`](super::SignUp::begin)) and is not open yet. `None`: its storage
    /// takes no money, so there is nothing to pay.
    ///
    /// `to_site` gives the way to the site with this name.
    ///
    /// # Errors
    ///
    /// As [`Paying::new`].
    pub fn of_new(
        folder: &AccountFolder,
        client: &Client,
        to_site: &dyn Fn(&HostName) -> Arc<dyn Transport>,
        language: &str,
    ) -> Result<Option<Paying>, Fault> {
        let Some(sold_by) = SoldBy::of(client) else {
            return Ok(None);
        };
        Paying::new(PayingParts {
            folder,
            http: to_site(&sold_by.site),
            sold_by,
            files: None,
            language: language.to_string(),
        })
        .map(Some)
    }

    /// The payments for the account that this computer is in: its next months, and more storage. `None`: its storage takes no money.
    ///
    /// # Errors
    ///
    /// The first space of the account cannot be opened. Without it this computer would not know what the others have paid.
    pub fn of_device(
        device: &ThisDevice,
        to_site: &dyn Fn(&HostName) -> Arc<dyn Transport>,
        language: &str,
    ) -> Result<Option<Paying>, Fault> {
        let Some(sold_by) = SoldBy::of(device.client()) else {
            return Ok(None);
        };
        let space = device.first_space()?;
        let drive = device
            .drive(space, "payments", None)
            .map_err(Fault::Drive)?;
        Paying::new(PayingParts {
            folder: device.folder(),
            http: to_site(&sold_by.site),
            sold_by,
            files: Some(Arc::clone(drive.files()) as Arc<dyn Drive>),
            language: language.to_string(),
        })
        .map(Some)
    }

    /// The payments for the account of this folder: one that was begun, or one that is open.
    ///
    /// # Errors
    ///
    /// [`Fault::NoAccount`]: the months would belong to nobody. A new account is begun first ([`SignUp::begin`](super::SignUp::begin)).
    pub fn new(parts: PayingParts<'_>) -> Result<Paying, Fault> {
        let (address, is_new) = match here(parts.folder)? {
            Here::Opening(address) => (address, true),
            Here::In(Account { address, .. }) => (address, false),
            Here::Nobody | Here::Coming(_) | Here::LetIn(_) | Here::Back(_) => {
                return Err(Fault::NoAccount)
            }
        };
        Ok(Paying {
            folder: parts.folder.clone(),
            address,
            is_new,
            sold_by: parts.sold_by,
            http: parts.http,
            months: months_of(parts.folder, &address, parts.files),
            language: parts.language,
            pause: None,
        })
    }

    /// What this storage sells today ([`Paying::on_sale`]).
    ///
    /// # Errors
    ///
    /// As [`Paying::on_sale`].
    pub fn prices(&self, client: &Client, now: i64) -> Result<OnSale, NotPaid> {
        Paying::on_sale(&self.folder, client, self.sold_by.issuer, now)
    }

    /// The name of the site, to be shown before the person pays: "You pay at pay.example.com".
    #[must_use]
    pub const fn site(&self) -> &HostName {
        &self.sold_by.site
    }

    /// Asks the site something. The connection lasts as long as `ask`.
    fn at_the_site<T>(
        &self,
        ask: impl FnOnce(&TokenServer<'_>) -> Result<T, NotPaid>,
    ) -> Result<T, NotPaid> {
        let site = Site::new(self.sold_by.site.as_str(), self.http.as_ref())?;
        let mut server = TokenServer::of_site(&site).in_language(&self.language);
        if let Some(pause) = self.pause {
            server = server.with_retry_pause(pause);
        }
        ask(&server)
    }

    fn state(&self) -> Result<VaultState, NotPaid> {
        self.months.state().map_err(|why| Fault::from(why).into())
    }

    fn keep(&self, change: &VaultState) -> Result<(), NotPaid> {
        let kept = self.months.join(change);
        kept.map(|_| ()).map_err(|why| Fault::from(why).into())
    }

    /// The ways to pay for `query`, as the text that azlin-pay reads. Every amount in it is the one of the signed list.
    ///
    /// # Errors
    ///
    /// The site does not answer, does not sell to this country, or names a price that is not the signed one.
    pub fn ways(&self, on_sale: &OnSale, query: &OptionsQuery<'_>) -> Result<String, NotPaid> {
        self.at_the_site(|server| Ok(server.offers(query, &on_sale.ladder)?))
    }

    /// The orders that somebody can still pay, or whose months are not here yet. It asks nobody, so an app begins with it.
    ///
    /// # Errors
    ///
    /// What was written down cannot be read.
    pub fn open(&self) -> Result<Vec<OpenOrder>, NotPaid> {
        Ok(self.state()?.orders)
    }

    /// The months that the account got, the first one first. The person shows their numbers to the operator when she wants her money back: he
    /// counts a month whose number he does not get as used.
    ///
    /// # Errors
    ///
    /// What was written down cannot be read.
    pub fn months(&self) -> Result<Vec<GivenMonth>, NotPaid> {
        let mut given = self.state()?.given;
        given.sort_by_key(|month| (month.at, month.until));
        Ok(given)
    }

    /// Orders what the person was shown in `price`. She pays when this has returned, and not before: from then on the order is written down.
    ///
    /// Whoever pays for the same plan again gets the price of his earlier order when that is lower.
    ///
    /// # Errors
    ///
    /// [`NotPaid::StillOpen`], another price than the one that was shown, or the site does not take the order. Nobody has paid in any of these.
    pub fn order(
        &self,
        price: &Quote,
        months_for: MonthsFor,
        with: With<'_>,
        now: u64,
    ) -> Result<ToPay, NotPaid> {
        let _alone = self.folder.alone_with_months()?;
        let state = self.state()?;
        let mut open = state.orders.iter();
        if let Some(open) = open.find(|order| order.waits_for == WaitsFor::Payment) {
            return Err(NotPaid::StillOpen(Box::new(open.clone())));
        }
        let earlier = match months_for {
            MonthsFor::SamePlan => state.renewal_lock(&price.tier),
            MonthsFor::NewAccount | MonthsFor::BiggerPlan => None,
        };
        let claim = ClaimKey::generate()
            .map_err(|why| NotPaid::Site(TokenError::Config(why.to_string())))?;
        self.at_the_site(|server| {
            let first = placed(server, price, months_for, with, &claim, earlier);
            let (quote, earlier, (checkout, answer)) = match first {
                // The earlier order does not count any more, for example because it was used on another computer. The price that was shown does.
                Err(why) if earlier.is_some() && why.is_lock_refused() => {
                    let (quote, placed) = placed(server, price, months_for, with, &claim, None)?;
                    (quote, None, placed)
                }
                Err(why) => return Err(why.into()),
                Ok((quote, placed)) => (quote, earlier, placed),
            };
            let give_up = || {
                // drop: nobody has seen the page of this order, and the site forgets an order that nobody pays
                drop(server.abandon_checkout(&checkout.checkout_id));
            };
            if let Err(why) = quote.check_checkout(&checkout) {
                give_up();
                return Err(NotPaid::OtherPrice(why));
            }
            let costs = checkout.charge.cents().clone();
            let order = OpenOrder {
                checkout_id: checkout.checkout_id.clone(),
                claim: claim.to_base64(),
                tier: price.tier.clone(),
                months: price.months,
                charge: costs.clone(),
                placed_at: now,
                change_tier: months_for.changes_the_plan(),
                renews: earlier.map(|lock| lock.checkout_id.clone()),
                ladder_version: checkout.ladder_version,
                waits_for: WaitsFor::Payment,
                letter: match with {
                    With::Cash { .. } => Some(answer.to_string()),
                    With::Online(_) => None,
                },
            };
            if let Err(why) = self.months.join(&VaultState::with_order(order)) {
                give_up();
                return Err(NotPaid::NotWrittenDown(why.into()));
            }
            Ok(ToPay {
                order: checkout.checkout_id,
                costs,
                answer,
            })
        })
    }

    /// Another page for an open order, `kind` as azlin-pay names it: after a restart, or when the first one does not show.
    ///
    /// # Errors
    ///
    /// [`NotPaid::NoSuchOrder`], or the site gives none: the order is paid or over, and [`Paying::go_on`] says which.
    pub fn page(&self, order: &str, kind: &str) -> Result<Value, NotPaid> {
        self.is_open(order)?;
        self.at_the_site(|server| Ok(server.checkout_surface(order, kind)?))
    }

    fn is_open(&self, order: &str) -> Result<(), NotPaid> {
        let open = self.state()?.orders;
        if open.iter().any(|open| open.checkout_id == order) {
            Ok(())
        } else {
            Err(NotPaid::NoSuchOrder)
        }
    }

    /// Gives up an order. The site ends it at the payment company, so a page that is still open somewhere takes no money.
    ///
    /// # Errors
    ///
    /// The site or the payment company does not answer. Somebody could still pay the order, so it stays here.
    pub fn give_up(&self, order: &str) -> Result<GivenUp, NotPaid> {
        let _alone = self.folder.alone_with_months()?;
        self.is_open(order)?;
        self.at_the_site(|server| match server.abandon_checkout(order) {
            Ok(AbandonAnswer::StillPending) => Ok(GivenUp::OnItsWay),
            Ok(
                AbandonAnswer::Expired
                | AbandonAnswer::Declined
                | AbandonAnswer::Reversed
                | AbandonAnswer::Rejected,
            ) => {
                self.keep(&VaultState::with_settled(order))?;
                Ok(GivenUp::Over)
            }
            Ok(AbandonAnswer::Unknown) => Err(TokenError::Protocol(String::from(
                "the site does not say what became of the order",
            ))
            .into()),
            Err(why) if why.is_checkout_paid() => Ok(GivenUp::IsPaid),
            Err(why) if why.is_no_such_checkout() => {
                self.keep(&VaultState::with_settled(order))?;
                Ok(GivenUp::Over)
            }
            Err(why) => Err(why.into()),
        })
    }

    /// The orders that the payment company charges again each month, by number and plan.
    ///
    /// # Errors
    ///
    /// What was written down cannot be read.
    pub fn repeats(&self) -> Result<Vec<(String, String)>, NotPaid> {
        let grants = self.state()?.grants;
        let repeats = grants.into_iter().filter(|g| g.recurring && !g.is_ended());
        Ok(repeats.map(|g| (g.checkout_id, g.tier)).collect())
    }

    /// Ends the monthly payments of an order. The months that are paid stay.
    ///
    /// # Errors
    ///
    /// [`NotPaid::NoSuchOrder`], or the site does not answer: the payments go on.
    pub fn end_repeats(&self, order: &str) -> Result<(), NotPaid> {
        let key = self.issue_key(order)?;
        self.at_the_site(|server| Ok(server.cancel_plan(order, &key)?))
    }

    /// Whether the bank wants the person to confirm a monthly payment.
    ///
    /// # Errors
    ///
    /// As [`Paying::end_repeats`].
    pub fn waits_for_payer(&self, order: &str) -> Result<ActionAnswer, NotPaid> {
        let key = self.issue_key(order)?;
        self.at_the_site(|server| Ok(server.plan_action(order, &key)?))
    }

    fn issue_key(&self, order: &str) -> Result<String, NotPaid> {
        let state = self.state()?;
        let grant = state.grant(order).ok_or(NotPaid::NoSuchOrder)?;
        Ok(grant.issue_key.clone())
    }

    /// Does everything that can be done now: asks how the orders stand, fetches a month when it is time, gives it to the account, and tells the
    /// storage. An app calls it while the person pays, when it starts, and at [`Stand::look_again`].
    ///
    /// Each part writes down what it has before the next one begins, and the site answers a repeated question as before. So it can end at any
    /// moment and be called again.
    ///
    /// # Errors
    ///
    /// What was written down cannot be read or written, or another program does the same just now. Whatever else goes wrong stands in
    /// [`Stand::troubles`].
    pub fn go_on(&self, storage: &dyn TakesPaper, now: u64) -> Result<Stand, NotPaid> {
        let _alone = self.folder.alone_with_months()?;
        let mut stand = Stand::default();
        self.at_the_site(|server| {
            for order in self.state()?.orders {
                let is = self.order_is(server, &order, now)?;
                stand.orders.push(OrderStands { order, is });
            }
            if let Some(paper) = self.gives_months(server, now, &mut stand)? {
                stand.storage = Some(brings(server, storage, &paper));
            }
            let state = self.state()?;
            stand.months_to_come = holds_months(&state);
            stand.ended = last_end(&state);
            Ok(())
        })?;
        Ok(stand)
    }

    /// Gives the account what a voucher is worth. A new account gets the plan of the voucher.
    ///
    /// # Errors
    ///
    /// The voucher is not valid, or the site does not answer. The same voucher can be sent again for the same account.
    pub fn voucher(&self, storage: &dyn TakesPaper, code: &str) -> Result<Stand, NotPaid> {
        let _alone = self.folder.alone_with_months()?;
        self.at_the_site(|server| {
            let has = server.give_voucher(&self.address.account.to_string(), code)?;
            Ok(Stand {
                paid: Some(paid_until(&has)),
                storage: has.paper.map(|paper| brings(server, storage, &paper)),
                ..Stand::default()
            })
        })
    }

    /// Asks how an order stands, and writes down what a payment has brought.
    fn order_is(
        &self,
        server: &TokenServer<'_>,
        order: &OpenOrder,
        now: u64,
    ) -> Result<OrderIs, NotPaid> {
        let claim = match ClaimKey::from_base64(&order.claim) {
            Ok(claim) => claim,
            // Another computer of the person has a newer program, and that one can read it.
            Err(why) => return Ok(OrderIs::NotKnown(TokenError::Config(why.to_string()))),
        };
        Ok(match server.checkout_status(&order.checkout_id, &claim) {
            Err(why) => OrderIs::NotKnown(why),
            Ok(CheckoutStatus::Pending) => OrderIs::Unpaid,
            Ok(CheckoutStatus::Renewal(brought, _)) => {
                if brought.period_tokens.checkout_id != order.checkout_id
                    || brought.period_tokens.months == 0
                    || brought.period_tokens.issue_key.trim().is_empty()
                {
                    return self.needs_help(
                        order,
                        String::from("the payment brought no months for this order"),
                    );
                }
                self.keep(&self.brought(order, &brought, now)?)?;
                OrderIs::Paid
            }
            Ok(CheckoutStatus::Declined(why) | CheckoutStatus::Gone(why)) => {
                self.keep(&VaultState::with_settled(&order.checkout_id))?;
                OrderIs::Over(why)
            }
            Ok(CheckoutStatus::Reversed(why)) => OrderIs::TakenBack(why),
            Ok(CheckoutStatus::HandoverGone) => self.needs_help(
                order,
                String::from(
                    "it was paid more than 30 days ago, and the site does not keep its months so long",
                ),
            )?,
            Ok(CheckoutStatus::Approved(..)) => self.needs_help(
                order,
                String::from("the payment brought a drive, and this order was for months"),
            )?,
            Ok(CheckoutStatus::Unopenable(why)) => self.needs_help(order, why)?,
            // A damaged answer, or a word that this program does not know. Nobody can say from it that the order is paid.
            Ok(CheckoutStatus::Unreadable(why) | CheckoutStatus::Unknown(why)) => {
                OrderIs::NotKnown(TokenError::Protocol(why))
            }
        })
    }

    /// Writes down that only the operator can help with a paid order, so that it does not stand in the way of another one.
    fn needs_help(&self, order: &OpenOrder, why: String) -> Result<OrderIs, NotPaid> {
        self.keep(&VaultState::with_order(OpenOrder {
            waits_for: WaitsFor::Operator,
            ..order.clone()
        }))?;
        Ok(OrderIs::NeedsHelp(why))
    }

    /// What is written down of a paid order: its months, the order as the price of the next one, and that it is settled. All of it in one step, so
    /// there is no moment at which an order is gone and its months are not here.
    fn brought(
        &self,
        order: &OpenOrder,
        brought: &RenewalSignup,
        now: u64,
    ) -> Result<VaultState, NotPaid> {
        let owed = &brought.period_tokens;
        let mut grant = VaultGrant::new(
            &order.checkout_id,
            &brought.tier,
            owed.months,
            &owed.issue_key,
        );
        grant.recurring = owed.recurring;
        grant.change_tier = order.change_tier;
        let mut change = VaultState::with_settled(&order.checkout_id);
        change.grants.push(grant);
        change.locks.push(RenewalLock {
            checkout_id: order.checkout_id.clone(),
            tier: brought.tier.clone(),
            issue_key: owed.issue_key.clone(),
            ladder_version: order.ladder_version,
            kept_at: now,
            used_by: None,
        });
        if let Some(renews) = &order.renews {
            let mut locks = self.state()?.locks.into_iter();
            if let Some(mut used) = locks.find(|lock| lock.checkout_id == *renews) {
                used.used_by = Some(order.checkout_id.clone());
                change.locks.push(used);
            }
        }
        Ok(change)
    }

    /// Gives the account the months that are due, and says what the storage has to hear. `None`: it has heard everything.
    fn gives_months(
        &self,
        server: &TokenServer<'_>,
        now: u64,
        stand: &mut Stand,
    ) -> Result<Option<String>, NotPaid> {
        let state = self.state()?;
        let known = state.last_given().map(|month| PaidUntil {
            until: month.until,
            plan: Some(month.own_tier.clone()),
        });
        stand.paid.clone_from(&known);
        let can_come = holds_months(&state) || asks_again(&state, now);
        // The account is not open yet, so the storage may not have heard of the month that it got.
        let is_waiting = self.is_new && known.is_some();
        if !can_come && !is_waiting {
            return Ok(None);
        }
        let changes = state.grants.iter().any(VaultGrant::changes_tier);
        if let (Some(paid), false, false) = (&known, changes, is_waiting) {
            if let Some(later) = not_before(&state, paid.until, now) {
                stand.look_again = Some(later);
                return Ok(None);
            }
        }
        let account = self.address.account.to_string();
        let mut has = match server.account_has(&account) {
            Ok(has) => has,
            Err(why) => {
                stand.troubles.push(why.into());
                return Ok(None);
            }
        };
        let mut paper = has.as_mut().and_then(|has| has.paper.take());
        // Months that the site refused for a reason that may be its own fault, and those that it took in this round.
        let mut doubted: Vec<(PeriodToken, Doubt)> = Vec::new();
        let mut taken: Vec<PeriodToken> = Vec::new();
        let mut last_doubt = None;
        for _ in 0..MAX_ROUNDS {
            let state = self.state()?;
            let own = has.as_ref().and_then(|has| has.tier.clone());
            let own = own.unwrap_or_default();
            let is_due = has
                .as_ref()
                .is_none_or(|has| has.until <= now.saturating_add(REDEEM_AHEAD_SECS));
            let Some((month, change)) = next_month(&state, &own, is_due, &doubted) else {
                match self.fetches(server, &state, &own, is_due, now) {
                    Ok(true) => continue,
                    Ok(false) => break,
                    Err(why) => {
                        stand.troubles.push(why.into());
                        break;
                    }
                }
            };
            self.keep(&VaultState::with_sent(&month.nonce))?;
            match server.give_month(&account, &month, change.is_some()) {
                Ok(Ok(mut now_has)) => {
                    let mut note = VaultState::with_spent(&month.nonce);
                    note.given.push(GivenMonth {
                        nonce: month.nonce.clone(),
                        tier: month.tier.clone(),
                        at: now,
                        until: now_has.until,
                        own_tier: now_has.tier.clone().unwrap_or_else(|| month.tier.clone()),
                    });
                    note.grants.extend(change.map(|grant| VaultGrant {
                        changed: true,
                        ..grant
                    }));
                    self.keep(&note)?;
                    spend_settled(&self.months, &mut doubted, &month);
                    taken.push(month);
                    stand.credited_days = now_has.credited_days.or(stand.credited_days);
                    paper = now_has.paper.take().or(paper);
                    has = Some(now_has);
                }
                // Such a month can never be given. Or the site says that of every month, because it has lost a key: then none is thrown away.
                Ok(Err(refused)) if refused.is_useless() => match Doubt::of(&refused) {
                    Some(doubt)
                        if !known_expired(doubt, &month, now)
                            && !taken.iter().any(|good| doubt.is_settled_by(&month, good)) =>
                    {
                        doubted.push((month, doubt));
                        last_doubt = Some(refused);
                        if doubted.len() >= DOUBTS_PER_LOOK {
                            break;
                        }
                    }
                    Some(_) | None => self.keep(&VaultState::with_spent(&month.nonce))?,
                },
                Ok(Err(refused)) => {
                    stand.troubles.push(NotPaid::Month(refused));
                    break;
                }
                Err(why) => {
                    stand.troubles.push(why.into());
                    break;
                }
            }
        }
        if let Some(refused) = last_doubt.filter(|_| !doubted.is_empty()) {
            stand.troubles.push(NotPaid::Month(refused));
        }
        if let Some(has) = &has {
            stand.paid = Some(paid_until(has));
        }
        stand.look_again = self.next_look(stand.paid.as_ref(), now)?;
        Ok(paper)
    }

    /// Has the next month signed by the site. `false`: none is due.
    fn fetches(
        &self,
        server: &TokenServer<'_>,
        state: &VaultState,
        own: &str,
        is_due: bool,
        now: u64,
    ) -> Result<bool, TokenError> {
        for grant in state.grants.iter().filter(|grant| grant.changes_tier()) {
            match issue_next(server, &self.months, &grant.checkout_id, now)? {
                Issued::Tokens(months) if !months.is_empty() => return Ok(true),
                Issued::Tokens(_) | Issued::NotDue { .. } | Issued::Ended(_) => {}
            }
        }
        if is_due {
            issue_for(server, &self.months, state, own, now)
        } else {
            Ok(false)
        }
    }

    /// When the next month is to be fetched. `None`: no order brings one.
    fn next_look(&self, paid: Option<&PaidUntil>, now: u64) -> Result<Option<u64>, NotPaid> {
        let state = self.state()?;
        if !holds_months(&state) {
            return Ok(None);
        }
        let due = paid.map_or(0, |paid| paid.until.saturating_sub(REDEEM_AHEAD_SECS));
        if due > now {
            return Ok(Some(due));
        }
        let open = state.grants.iter().filter(|grant| grant.is_open());
        Ok(open.filter_map(|grant| grant.next_issue_at).min())
    }
}

fn paid_until(has: &AccountHas) -> PaidUntil {
    PaidUntil {
        until: has.until,
        plan: has.tier.clone(),
    }
}

/// An order that the site has taken: the price it has to keep to, and its answer.
type Placed = (Quote, (Checkout, Value));

/// Orders what `price` shows. `earlier` is the order whose price counts when it is lower.
fn placed(
    server: &TokenServer<'_>,
    price: &Quote,
    months_for: MonthsFor,
    with: With<'_>,
    claim: &ClaimKey,
    earlier: Option<&RenewalLock>,
) -> Result<Placed, TokenError> {
    let quote = Quote {
        at_most: earlier.is_some(),
        ..price.clone()
    };
    let what = match earlier {
        Some(lock) => CheckoutFor::Renewal(lock),
        None => CheckoutFor::PeriodTokens {
            upgrade: months_for.takes_room(),
        },
    };
    let answer = match with {
        With::Online(via) => server.checkout_via(&quote, &via, claim, what),
        With::Cash {
            vat_country,
            business_vat_id,
            withdrawal_consent,
        } => server.checkout_cash(
            &quote,
            vat_country,
            business_vat_id,
            withdrawal_consent,
            claim,
            what,
        ),
    };
    Ok((quote, answer?))
}

/// Until when an account that is paid until `until` waits for its next month. `None`: it gets it now.
///
/// It gets one a week before the end. When an order was paid some hours ago and there is time, it waits a little longer: otherwise the site would
/// see an order and an account right after each other each time.
fn not_before(state: &VaultState, until: u64, now: u64) -> Option<u64> {
    let due = until.saturating_sub(REDEEM_AHEAD_SECS);
    if due > now {
        return Some(due);
    }
    if until <= now.saturating_add(FIRST_LOOK_MAX_SECS) {
        return None;
    }
    let quiet = |lock: &RenewalLock| {
        // The same number at each look, and nobody else knows it.
        let drawn = azul_crypto::kdf::blake3_derive_key(
            "azlin wait between an order and an account v1",
            lock.issue_key.as_bytes(),
        );
        let mut number = [0_u8; 8];
        number.copy_from_slice(&drawn[..8]);
        lock.kept_at
            .saturating_add(first_look_delay_from(u64::from_le_bytes(number)))
    };
    let locks = state.locks.iter().filter(|lock| lock.used_by.is_none());
    locks.map(quiet).max().filter(|quiet| *quiet > now)
}

/// The month that the account gets next, and the order whose plan it takes with it. A month for a bigger plan comes first, then one that went to
/// the site already.
fn next_month(
    state: &VaultState,
    own: &str,
    is_due: bool,
    doubted: &[(PeriodToken, Doubt)],
) -> Option<(PeriodToken, Option<VaultGrant>)> {
    let good = |month: &&PeriodToken| !doubted.iter().any(|(bad, _)| bad.nonce == month.nonce);
    let months = || state.tokens.iter().filter(good);
    let changes: Vec<&VaultGrant> = state.grants.iter().filter(|g| g.changes_tier()).collect();
    for grant in &changes {
        if let Some(month) = months().find(|month| month.tier == grant.tier) {
            return Some((month.clone(), Some((*grant).clone())));
        }
    }
    // The answer to this one was lost. The site gives the same answer again, and then its number is written down.
    if let Some(month) = months().find(|month| state.was_sent(&month.nonce)) {
        return Some((month.clone(), None));
    }
    if !is_due {
        return None;
    }
    // A month of another plan becomes days of the plan that the account has.
    let month = months()
        .find(|month| month.tier == own)
        .or_else(|| months().next())?;
    Some((month.clone(), None))
}

/// Has the site sign `paper`, and brings it to the storage.
fn brings(server: &TokenServer<'_>, storage: &dyn TakesPaper, paper: &str) -> StorageHas {
    let signed = match server.signed_paper(paper) {
        Ok(signed) => signed,
        Err(why) => return StorageHas::NotYet(why.into()),
    };
    match storage.takes(signed) {
        Ok(
            EntitlementTaken::Now { .. }
            | EntitlementTaken::Already
            | EntitlementTaken::Older { .. },
        ) => StorageHas::It,
        Ok(EntitlementTaken::AnotherWithThisNumber) => {
            StorageHas::Never(NeverCounts::AnotherWithThisNumber)
        }
        Ok(EntitlementTaken::Never { why }) => StorageHas::Never(NeverCounts::Said(why)),
        Err(why) => StorageHas::NotYet(why.into()),
    }
}

#[cfg(test)]
#[path = "paying_test.rs"]
mod tests;
