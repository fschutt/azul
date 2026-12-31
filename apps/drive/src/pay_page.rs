//! Paying for an account: a page of Add drive > Other storage before a new account is opened, and the dialog "Plan and payments" of an account
//! that is open.
//!
//! ```text
//! the prices --Continue--> how to pay --Order--> the browser opens, and the page waits --paid--> a new account is opened
//!                                                          `-- Cancel the order --> the prices
//! ```
//!
//! What happens with the money, with the site and with the servers is [`Paying`]'s: it writes down each step before the next one, so whoever
//! closes the window in the middle has lost nothing. Here is only what the page shows, what a button starts, and what a worker does for it.
//!
//! Example: Anna has 1 TB and chooses 2 TB. The page says that her 40 days of 1 TB become 20 days of 2 TB. She picks how to pay, orders, and
//! her browser opens. Two minutes later the payment company has her money, and the page shows until when the 2 TB are paid.
//!
//! On stdout, for scripts: `AZDRIVE_PAY_ORDER <plan>`, `AZDRIVE_PAY_PAID`, `AZDRIVE_PAY_FAILED <why>`.

use std::{
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::Duration,
};

use azcloud_kit::{
    azlin_contract::{Cents, Months},
    devices::{
        AccountFolder, EndedOrder, Fault, GivenUp, MonthsFor, NotPaid, OnSale, OrderIs, PaidUntil, Paying, Stand, StorageHas, ThisDevice, WhyEnded,
        With,
    },
    token::{CheckoutVia, OptionsQuery, Quote},
    vault::{GivenMonth, OpenOrder, WaitsFor},
};
use azlin_client::Client;
use azul::prelude::*;
use azul_appkit::l10n::{Phrase, Text};
use azul_pay::{
    pills::{default_pill, pills},
    Choice, Created, Look, Method, Offer, OfferContext, Payer, PayerField, Pill, PillContext, SecretUrl, Surface, SurfaceKind,
};
use azul_storage::{keyring::KeyringStore, Transport, TrustClass};
use azul_storage_azul::azul_transport::AzulTransport;

use crate::{
    accounts::{Accounts, NotOpen},
    actions::now_secs,
    jobs::Job,
    links::class_of,
    spawn, DriveState, Popup, USER_AGENT,
};

/// The page opens in the browser of the person: its address bar says whose page it is, and her password manager works there.
const SHOWS: &[SurfaceKind] = &[SurfaceKind::SystemBrowser];

/// How long the page waits between two questions whether an order is paid.
const ASKS_EVERY: Duration = Duration::from_secs(3);

/// What the storage sells, and what the account has.
#[derive(Clone, Debug)]
pub(crate) struct Shop {
    /// The site that takes the money. The signed map names it.
    pub site: String,
    pub on_sale: OnSale,
    /// `None`: nobody has paid yet, as far as this computer knows.
    pub paid: Option<PaidUntil>,
    /// The orders that are paid again every month, by number and plan.
    pub repeats: Vec<(String, String)>,
    /// The months that the account got.
    pub months: Vec<GivenMonth>,
    /// Orders that are paid and that only the operator can help with.
    pub stuck: Vec<String>,
    /// The order that brings no more months, until somebody pays again.
    pub ended: Option<EndedOrder>,
}

/// Why a paid order brings no more months, for the person who can pay again on the same page.
pub(crate) fn says_end(ended: &EndedOrder) -> Text {
    match ended.why {
        // The bank has refused nothing, so this one does not say that a payment was taken back.
        WhyEnded::NobodyFetched => Text::key("azdrive-paying-nobody-fetched"),
        WhyEnded::TakenBack => Text::key("azdrive-paying-ended-taken-back"),
        WhyEnded::PaymentsStopped => Text::key("azdrive-paying-ended-stopped"),
        WhyEnded::NeedsHelp => Phrase::new("azdrive-paying-stuck").arg("order", ended.order.as_str()).into(),
    }
}

/// How to pay.
#[derive(Debug)]
pub(crate) struct Ways {
    pub offer: Offer,
    /// The way that is chosen.
    pub method: Option<Method>,
    /// What the payment company wants to know of the person before she pays. Few of them ask.
    pub payer: Payer,
    pub consent: bool,
}

/// An order that somebody can pay.
#[derive(Debug)]
pub(crate) struct Waiting {
    pub order: String,
    pub plan: String,
    pub costs: Cents,
    /// `None` after a restart. Then the page of the order cannot be checked any more, so it is not opened again.
    pub choice: Option<Choice>,
}

impl Waiting {
    /// An order of an earlier day.
    fn earlier(order: OpenOrder) -> Waiting {
        Waiting {
            order: order.checkout_id,
            plan: order.tier,
            costs: order.charge,
            choice: None,
        }
    }
}

/// Where the page is.
#[derive(Debug, Default)]
pub(crate) enum Step {
    /// The site and the storage are asked what is sold, and what the account has.
    #[default]
    Asking,
    Plans,
    Ways(Box<Ways>),
    Waiting(Box<Waiting>),
    /// A new account is paid. Its first month, or the word of the storage that it has heard of it, is on the way.
    Coming,
    /// It is paid, or its storage takes no money. It is opened now.
    Opening,
}

/// What the person does.
#[derive(Clone, Debug)]
pub(crate) enum PayEvent {
    /// The page opens, or "Try again".
    Look,
    Plan(String),
    /// "Pay yearly", on or off.
    Yearly,
    /// Where she lives. `None`: she has not said it.
    Country(Option<&'static str>),
    /// From the prices to the ways to pay.
    Continue,
    Way(Method),
    /// Something that the payment company wants to know.
    Payer(PayerField, String),
    Consent,
    Order,
    /// The page of the payment company once more.
    OpenAgain,
    /// "Cancel the order".
    GiveUp,
    /// Ends the monthly payments of an order.
    EndRepeats(String),
    /// The voucher is typed.
    Voucher(String),
    Redeem,
    /// From the ways to pay to the prices.
    Back,
}

/// What the person orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ordered {
    price: Quote,
    months_for: MonthsFor,
    choice: Choice,
    country: String,
    payer: Option<Payer>,
    consent: bool,
}

/// What a worker does for the page.
#[derive(Debug)]
pub(crate) enum PayWork {
    Look,
    Ways { on_sale: OnSale, plan: String, months: Months, country: String },
    Order(Box<Ordered>),
    Page { order: String, choice: Box<Choice> },
    /// Asks once how everything stands, after a short pause.
    Wait,
    GiveUp(String),
    EndRepeats(String),
    Redeem(String),
}

/// What came of it.
pub(crate) enum PayDone {
    /// The storage takes no money.
    NothingToPay,
    Looked { shop: Box<Shop>, stand: Box<Stand>, open: Option<Box<OpenOrder>> },
    Ways(Box<Offer>),
    /// The order is written down, and the person pays it on this page.
    Ordered(Box<Waiting>, SecretUrl),
    Page(SecretUrl),
    Stands(Box<Stand>),
    /// The voucher was good.
    Redeemed(Box<Stand>),
    GivenUp(GivenUp),
    /// The site has other prices by now. Nobody has paid.
    OtherPrice(Text),
    Failed(Text),
}

/// What the page does by itself after an answer.
#[derive(Debug)]
pub(crate) enum Next {
    Work(PayWork),
    /// Now the new account can be opened.
    OpenAccount,
}

/// The page.
#[derive(Debug)]
pub(crate) struct PayPage {
    /// The account is not open yet.
    pub is_new: bool,
    pub step: Step,
    pub shop: Option<Shop>,
    /// The plan that is chosen.
    pub plan: String,
    pub yearly: bool,
    /// Where the person lives. The prices, the tax and the ways to pay go by it.
    pub country: Option<&'static str>,
    pub voucher: String,
    /// A worker does something that the person waits for. The questions whether an order is paid do not count.
    pub busy: bool,
    /// What went well.
    pub note: Text,
    pub error: Text,
    /// The page to be opened in the browser.
    link: Option<SecretUrl>,
}

impl PayPage {
    /// The page for a new account, or for one that is open. [`PayEvent::Look`] fills it.
    pub(crate) fn new(is_new: bool, country: Option<&'static str>) -> PayPage {
        PayPage {
            is_new,
            step: Step::Asking,
            shop: None,
            plan: String::new(),
            yearly: false,
            country,
            voucher: String::new(),
            busy: false,
            note: Text::default(),
            error: Text::default(),
            link: None,
        }
    }

    /// The plan that the account has.
    pub(crate) fn has_plan(&self) -> Option<&str> {
        self.shop.as_ref()?.paid.as_ref()?.plan.as_deref()
    }

    /// The names of the plans that the page offers. An account that is open keeps its size or gets a bigger one: with a smaller one its files
    /// could have no room.
    pub(crate) fn plans(&self) -> Vec<&str> {
        let Some(shop) = &self.shop else {
            return Vec::new();
        };
        let now = self.has_plan().and_then(|plan| shop.on_sale.plan(plan)).map_or(0, |plan| plan.quota_bytes);
        shop.on_sale.plans().iter().filter(|plan| plan.quota_bytes >= now).map(|plan| plan.id.as_str()).collect()
    }

    /// How many months are paid at once.
    pub(crate) fn months(&self) -> Option<Months> {
        let shop = self.shop.as_ref()?;
        let yearly = self.yearly || shop.on_sale.plan(&self.plan).is_some_and(|plan| plan.yearly_only);
        Months::try_from(if yearly { 12 } else { 1 }).ok()
    }

    /// What `plan` costs, in the currency of the price list.
    pub(crate) fn list_price(&self, plan: &str) -> Option<(Cents, Months)> {
        let on_sale = &self.shop.as_ref()?.on_sale;
        let yearly = self.yearly || on_sale.plan(plan)?.yearly_only;
        let months = Months::try_from(if yearly { 12 } else { 1 }).ok()?;
        Some((on_sale.price(plan, months, &on_sale.currency()?)?.price, months))
    }

    /// What the months of the chosen plan are for.
    fn months_for(&self) -> MonthsFor {
        match (self.is_new, self.has_plan()) {
            (true, _) => MonthsFor::NewAccount,
            (false, Some(plan)) if plan == self.plan => MonthsFor::SamePlan,
            // Nobody on this computer knows the plan of an account that somebody else has paid. It gets the one that is chosen here.
            (false, _) => MonthsFor::BiggerPlan,
        }
    }

    /// What becomes of the days that are left when the account gets the chosen plan: so many of the old one, its name, and so many of the new one.
    pub(crate) fn days_left(&self, now: u64) -> Option<(u32, &str, u32)> {
        if self.months_for() != MonthsFor::BiggerPlan {
            return None;
        }
        let shop = self.shop.as_ref()?;
        let days = shop.paid.as_ref()?.days_left(now);
        let from = self.has_plan()?;
        (days > 0).then(|| (days, from, shop.on_sale.days_in(days, from, &self.plan)))
    }

    /// The ways to pay, the one that the country uses most first.
    pub(crate) fn pills(&self) -> Vec<Pill> {
        match &self.step {
            Step::Ways(ways) => pills(&ways.offer, &self.context(&ways.offer)),
            Step::Asking | Step::Plans | Step::Waiting(_) | Step::Coming | Step::Opening => Vec::new(),
        }
    }

    fn context<'a>(&'a self, offer: &'a Offer) -> PillContext<'a> {
        PillContext {
            country: self.country.unwrap_or_default(),
            // A site that names none has no way to pay that this page could show.
            currency: offer.currency.as_deref().map_or("", str::trim),
            months: self.months().map_or(1, Months::get),
            recurring: false,
            surfaces: SHOWS,
        }
    }

    /// The way `pill`, as the order names it.
    pub(crate) fn choice_of(&self, pill: &Pill) -> Option<Choice> {
        match &self.step {
            Step::Ways(ways) => Choice::of(&ways.offer, pill, &self.context(&ways.offer)),
            Step::Asking | Step::Plans | Step::Waiting(_) | Step::Coming | Step::Opening => None,
        }
    }

    /// The way that is chosen, or the first one.
    pub(crate) fn choice(&self) -> Option<Choice> {
        let Step::Ways(ways) = &self.step else {
            return None;
        };
        let shown = self.pills();
        let chosen = ways.method.and_then(|method| shown.iter().find(|pill| pill.method == method));
        self.choice_of(chosen.or_else(|| shown.get(default_pill(&shown)))?)
    }

    /// What the button "Order" orders, and what it costs: the price of the signed list in the currency in which this way charges. The site makes no
    /// order at another one.
    pub(crate) fn price(&self) -> Option<Quote> {
        let Step::Ways(ways) = &self.step else {
            return None;
        };
        let on_sale = &self.shop.as_ref()?.on_sale;
        let of_way = self.choice().and_then(|choice| choice.method.charge);
        let of_offer = || ways.offer.price.as_ref().map(|price| price.amount.clone());
        let currency = of_way.or_else(of_offer)?.currency;
        on_sale.price(&self.plan, self.months()?, &currency)
    }

    /// Why nothing can be ordered yet, as a key of the words.
    pub(crate) fn why_no_order(&self) -> Option<&'static str> {
        let Step::Ways(ways) = &self.step else {
            return Some("azdrive-add-wait-step");
        };
        let choice = self.choice();
        let missing = choice.as_ref().is_some_and(|choice| !ways.payer.missing(&choice.method.identity).is_empty());
        match (choice, self.price()) {
            (None, _) | (_, None) => Some("azdrive-paying-no-way"),
            (Some(_), Some(_)) if missing => Some("azdrive-paying-details-first"),
            (Some(_), Some(_)) if !ways.consent => Some("azdrive-paying-consent-first"),
            (Some(_), Some(_)) => None,
        }
    }

    /// Takes `event`; the work it starts, if any. While work is under way only typing counts.
    pub(crate) fn on(&mut self, event: PayEvent) -> Option<PayWork> {
        match event {
            PayEvent::Voucher(text) => {
                self.voucher = text;
                return None;
            }
            PayEvent::Payer(field, text) => {
                if let Step::Ways(ways) = &mut self.step {
                    ways.payer.set(field, &text);
                }
                return None;
            }
            _ if self.busy => return None,
            PayEvent::Look
            | PayEvent::Plan(_)
            | PayEvent::Yearly
            | PayEvent::Country(_)
            | PayEvent::Continue
            | PayEvent::Way(_)
            | PayEvent::Consent
            | PayEvent::Order
            | PayEvent::OpenAgain
            | PayEvent::GiveUp
            | PayEvent::EndRepeats(_)
            | PayEvent::Redeem
            | PayEvent::Back => {}
        }
        (self.note, self.error) = (Text::default(), Text::default());
        let work = self.does(event);
        self.busy = work.is_some();
        work
    }

    fn does(&mut self, event: PayEvent) -> Option<PayWork> {
        match event {
            // Typing was handled before.
            PayEvent::Voucher(_) | PayEvent::Payer(..) => None,
            PayEvent::Look => {
                self.step = Step::Asking;
                Some(PayWork::Look)
            }
            PayEvent::Plan(plan) => {
                if self.plans().contains(&plan.as_str()) {
                    self.plan = plan;
                }
                None
            }
            PayEvent::Yearly => {
                self.yearly = !self.yearly;
                None
            }
            PayEvent::Country(country) => {
                self.country = country;
                None
            }
            PayEvent::Continue => match (&self.step, &self.shop, self.country, self.months()) {
                (Step::Plans, Some(shop), Some(country), Some(months)) => Some(PayWork::Ways {
                    on_sale: shop.on_sale.clone(),
                    plan: self.plan.clone(),
                    months,
                    country: country.to_string(),
                }),
                _ => None,
            },
            PayEvent::Way(method) => {
                if let Step::Ways(ways) = &mut self.step {
                    ways.method = Some(method);
                }
                None
            }
            PayEvent::Consent => {
                if let Step::Ways(ways) = &mut self.step {
                    ways.consent = !ways.consent;
                }
                None
            }
            PayEvent::Order => self.orders(),
            PayEvent::OpenAgain => match &self.step {
                Step::Waiting(waiting) => waiting.choice.clone().map(|choice| PayWork::Page {
                    order: waiting.order.clone(),
                    choice: Box::new(choice),
                }),
                Step::Asking | Step::Plans | Step::Ways(_) | Step::Coming | Step::Opening => None,
            },
            PayEvent::GiveUp => match &self.step {
                Step::Waiting(waiting) => Some(PayWork::GiveUp(waiting.order.clone())),
                Step::Asking | Step::Plans | Step::Ways(_) | Step::Coming | Step::Opening => None,
            },
            PayEvent::EndRepeats(order) => Some(PayWork::EndRepeats(order)),
            PayEvent::Redeem => {
                let code = self.voucher.trim();
                (!code.is_empty()).then(|| PayWork::Redeem(code.to_string()))
            }
            PayEvent::Back => {
                if let Step::Ways(_) = self.step {
                    self.step = Step::Plans;
                }
                None
            }
        }
    }

    fn orders(&mut self) -> Option<PayWork> {
        if let Some(why) = self.why_no_order() {
            self.fails(Text::key(why));
            return None;
        }
        let Step::Ways(ways) = &self.step else {
            return None;
        };
        let choice = self.choice()?;
        println!("AZDRIVE_PAY_ORDER {}", self.plan);
        Some(PayWork::Order(Box::new(Ordered {
            price: self.price()?,
            months_for: self.months_for(),
            country: self.country?.to_string(),
            payer: ways.payer.for_checkout(&choice.method.identity),
            consent: ways.consent,
            choice,
        })))
    }

    /// Takes what came of the work, and says what the page does next by itself. As long as an order is open, it asks again whether it is paid.
    pub(crate) fn done(&mut self, done: PayDone) -> Option<Next> {
        self.busy = false;
        let next = self.takes(done);
        let next = next.or_else(|| self.waits().then_some(Next::Work(PayWork::Wait)));
        self.busy = match &next {
            // The person can cancel the order or open its page again in the meantime.
            None | Some(Next::Work(PayWork::Wait)) => false,
            Some(Next::Work(_) | Next::OpenAccount) => true,
        };
        next
    }

    /// Whether the page goes on by itself, as soon as somebody has paid or the storage has heard of it.
    const fn waits(&self) -> bool {
        match self.step {
            Step::Waiting(_) | Step::Coming => true,
            Step::Asking | Step::Plans | Step::Ways(_) | Step::Opening => false,
        }
    }

    fn takes(&mut self, done: PayDone) -> Option<Next> {
        match done {
            PayDone::NothingToPay => {
                self.step = Step::Opening;
                return Some(Next::OpenAccount);
            }
            PayDone::Looked { shop, stand, open } => return self.looked(*shop, &stand, open),
            PayDone::Ways(offer) => {
                let ways = Ways { offer: *offer, method: None, payer: Payer::default(), consent: false };
                self.step = Step::Ways(Box::new(ways));
            }
            PayDone::Ordered(waiting, link) => {
                self.step = Step::Waiting(waiting);
                self.link = Some(link);
            }
            PayDone::Page(link) => self.link = Some(link),
            PayDone::Stands(stand) => return self.stands(&stand),
            PayDone::Redeemed(stand) => return self.redeemed(&stand),
            PayDone::OtherPrice(why) => {
                self.fails(why);
                return Some(self.looks());
            }
            PayDone::GivenUp(GivenUp::Over) => {
                self.step = Step::Plans;
                self.note = Text::key("azdrive-paying-given-up");
            }
            // The next question brings the months.
            PayDone::GivenUp(GivenUp::IsPaid) => self.note = Text::key("azdrive-paying-is-paid"),
            PayDone::GivenUp(GivenUp::OnItsWay) => self.note = Text::key("azdrive-paying-on-its-way"),
            PayDone::Failed(why) => {
                if matches!(self.step, Step::Asking) {
                    self.step = Step::Plans;
                }
                self.fails(why);
            }
        }
        None
    }

    fn fails(&mut self, why: Text) {
        println!("AZDRIVE_PAY_FAILED {why}");
        self.error = why;
    }

    fn looked(&mut self, shop: Shop, stand: &Stand, open: Option<Box<OpenOrder>>) -> Option<Next> {
        self.shop = Some(shop);
        let plans = self.plans();
        if !plans.contains(&self.plan.as_str()) {
            let first = self.has_plan().filter(|plan| plans.contains(plan)).or_else(|| plans.first().copied());
            self.plan = first.unwrap_or_default().to_string();
        }
        if let Some(order) = open {
            self.step = Step::Waiting(Box::new(Waiting::earlier(*order)));
            return None;
        }
        self.step = Step::Plans;
        if let Some(why) = stand.troubles.first() {
            self.fails(says(why));
        }
        if self.is_new && (stand.paid.is_some() || stand.months_to_come) {
            return self.is_paid(stand);
        }
        None
    }

    /// How the order stands that the page waits for.
    fn stands(&mut self, stand: &Stand) -> Option<Next> {
        let Step::Waiting(waiting) = &self.step else {
            return self.is_paid(stand);
        };
        let order = waiting.order.clone();
        let Some(of_order) = stand.orders.iter().find(|stands| stands.order.checkout_id == order) else {
            // Another window has seen before that it is paid or over.
            return Some(self.looks());
        };
        match &of_order.is {
            OrderIs::Unpaid => {
                self.error = Text::default();
                None
            }
            OrderIs::NotKnown(why) => {
                self.error = says(&NotPaid::Site(why.clone()));
                None
            }
            OrderIs::Paid => self.is_paid(stand),
            OrderIs::Over(why) => {
                self.step = Step::Plans;
                self.fails(Phrase::new("azdrive-paying-over").arg("why", why.as_str()).into());
                None
            }
            OrderIs::TakenBack(why) => {
                self.step = Step::Plans;
                self.fails(Phrase::new("azdrive-paying-taken-back").arg("why", why.as_str()).into());
                None
            }
            OrderIs::NeedsHelp(why) => {
                self.step = Step::Plans;
                self.fails(Phrase::new("azdrive-paying-needs-help").arg("order", order).arg("why", why.as_str()).into());
                None
            }
        }
    }

    fn looks(&mut self) -> Next {
        self.step = Step::Asking;
        Next::Work(PayWork::Look)
    }

    /// Somebody has paid.
    fn is_paid(&mut self, stand: &Stand) -> Option<Next> {
        println!("AZDRIVE_PAY_PAID");
        if let Some(StorageHas::Never(_)) = stand.storage {
            return self.never_counts();
        }
        if !self.is_new {
            return Some(self.is_paid_longer(stand));
        }
        // It was paid, and no month will come of it.
        if stand.paid.is_none() && !stand.months_to_come {
            // The page with the prices says why.
            return if stand.ended.is_some() { Some(self.looks()) } else { self.never_counts() };
        }
        // The account cannot be opened before its month is here and the storage has heard of it. The page asks again until then.
        if stand.paid.is_none() || matches!(stand.storage, Some(StorageHas::NotYet(_))) {
            self.step = Step::Coming;
            self.error = stand.troubles.first().map(says).unwrap_or_default();
            return None;
        }
        self.step = Step::Opening;
        Some(Next::OpenAccount)
    }

    /// An account that is open got its months, or it gets them when they are due.
    fn is_paid_longer(&mut self, stand: &Stand) -> Next {
        self.note = match stand.credited_days {
            Some(days) => Phrase::new("azdrive-paying-credited").arg("days", days).into(),
            None => Text::key("azdrive-paying-thanks"),
        };
        self.looks()
    }

    fn never_counts(&mut self) -> Option<Next> {
        self.step = Step::Plans;
        self.fails(Text::key("azdrive-paying-never"));
        None
    }

    fn redeemed(&mut self, stand: &Stand) -> Option<Next> {
        match &stand.storage {
            Some(StorageHas::Never(_)) => self.never_counts(),
            // The same voucher can be sent again for the same account, so it stays in its field.
            Some(StorageHas::NotYet(_)) if self.is_new => {
                self.note = Text::key("azdrive-paying-voucher-again");
                None
            }
            Some(StorageHas::NotYet(_) | StorageHas::It) | None => {
                self.voucher.clear();
                if self.is_new {
                    self.step = Step::Opening;
                    Some(Next::OpenAccount)
                } else {
                    Some(self.is_paid_longer(stand))
                }
            }
        }
    }

    /// Opens the page of the payment company in the browser, when there is a new one.
    pub(crate) fn opens_browser(&mut self) {
        let Some(link) = self.link.take() else {
            return;
        };
        if azul_appkit::files::open_link(&link.reveal()).is_err() {
            self.error = Text::key("azdrive-paying-no-browser");
        }
    }

    /// "Open the account" once more, after the servers did not do it. `false`: it is not time for that.
    pub(crate) fn opens_again(&mut self) -> bool {
        let is_time = !self.busy && matches!(self.step, Step::Opening);
        if is_time {
            self.busy = true;
            self.error = Text::default();
        }
        is_time
    }

    /// The new account was not opened. The reason is shown, and the person can try again.
    pub(crate) fn not_opened(&mut self, why: Text) {
        self.busy = false;
        self.fails(why);
    }
}

/// What the person reads.
fn says(why: &NotPaid) -> Text {
    match why {
        NotPaid::Account(why) => crate::storage_page::says(&NotOpen::from(why.clone())),
        NotPaid::NothingOnSale => Text::key("azdrive-paying-nothing-on-sale"),
        NotPaid::Site(why) => crate::l10n::token_error_text(why),
        NotPaid::Month(_) => Text::key("azdrive-paying-month-later"),
        NotPaid::StillOpen(order) => Phrase::new("azdrive-paying-still-open").arg("order", order.checkout_id.as_str()).into(),
        NotPaid::NoSuchOrder => Text::key("azdrive-paying-no-order"),
        NotPaid::OtherPrice(why) => Phrase::new("azdrive-order-price-changed")
            .arg("shown", crate::pay_words::show(&why.shown))
            .arg("charged", crate::pay_words::show(&why.charged))
            .into(),
        NotPaid::NotWrittenDown(_) => Text::key("azdrive-paying-not-written"),
    }
}

/// The payments for one account, and the way to its storage. The workers of one page share it.
pub(crate) struct Till {
    paying: Paying,
    client: Arc<Client>,
}

impl std::fmt::Debug for Till {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Till")
    }
}

/// The way to the site `host`. A transport for our own hosts refuses all others, and the other way round.
fn way_to(host: &str) -> Arc<dyn Transport> {
    match class_of(&format!("https://{host}")) {
        TrustClass::Azlin => Arc::new(AzulTransport::azlin(USER_AGENT)),
        TrustClass::Foreign | TrustClass::Operator => Arc::new(AzulTransport::foreign(USER_AGENT)),
    }
}

impl Till {
    /// For an account that was begun in `folder` and is not open yet. `None`: its storage takes no money.
    pub(crate) fn of_new(folder: &AccountFolder, client: Arc<Client>, language: &str) -> Result<Option<Till>, Fault> {
        let paying = Paying::of_new(folder, &client, &|host| way_to(host.as_str()), language)?;
        Ok(paying.map(|paying| Till { paying, client }))
    }

    /// For the account that this computer is in. `None`: its storage takes no money.
    pub(crate) fn of_device(device: &ThisDevice, language: &str) -> Result<Option<Till>, Fault> {
        let paying = Paying::of_device(device, &|host| way_to(host.as_str()), language)?;
        let client = Arc::clone(device.client());
        Ok(paying.map(|paying| Till { paying, client }))
    }
}

/// How often the program looks after the months of an open account when nobody knows a better time.
const LOOKS_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// How soon it looks again after it did not work.
const LOOKS_SOON: Duration = Duration::from_secs(60 * 60);

/// Gives an open account the month that is due, without a window. The answer: when to do it again.
///
/// Example: Anna has paid for a year. In the last week of each month the account gets the next one. Without this it would end after the first
/// month, although all twelve are paid.
pub(crate) fn looks_after(device: &ThisDevice) -> Duration {
    // Nobody reads a text here, so its language does not matter.
    let till = match Till::of_device(device, "en") {
        Ok(Some(till)) => till,
        Ok(None) => return LOOKS_AFTER,
        Err(_) => return LOOKS_SOON,
    };
    let now = now_secs();
    match till.paying.go_on(till.client.as_ref(), now) {
        Ok(stand) if stand.troubles.is_empty() && stand.orders.is_empty() => {
            let next = stand.look_again.map(|at| Duration::from_secs(at.saturating_sub(now)));
            // Another computer of the person can have paid in the meantime.
            next.map_or(LOOKS_AFTER, |next| next.clamp(LOOKS_SOON, LOOKS_AFTER))
        }
        // An order is open, or something did not work. It goes on there the next time.
        Ok(_) | Err(_) => LOOKS_SOON,
    }
}

impl PayWork {
    /// Whether a close that cut it off would leave a change half done.
    pub(crate) const fn cuts_data(&self) -> bool {
        match self {
            // The person would not see the page of an order that the site has taken.
            PayWork::Order(_) => true,
            PayWork::Look
            | PayWork::Ways { .. }
            | PayWork::Page { .. }
            | PayWork::Wait
            | PayWork::GiveUp(_)
            | PayWork::EndRepeats(_)
            | PayWork::Redeem(_) => false,
        }
    }

    /// Waits before the next question whether an order is paid. The worker calls it before it takes the till, so that "Cancel the order" does not wait
    /// for it.
    pub(crate) fn pauses(&self) {
        match self {
            PayWork::Wait => thread::sleep(ASKS_EVERY),
            PayWork::Look
            | PayWork::Ways { .. }
            | PayWork::Order(_)
            | PayWork::Page { .. }
            | PayWork::GiveUp(_)
            | PayWork::EndRepeats(_)
            | PayWork::Redeem(_) => {}
        }
    }

    /// Does it. Blocking: the disk, the site and the storage. Without a till the storage takes no money.
    pub(crate) fn run(self, till: Option<&Till>) -> PayDone {
        let Some(till) = till else {
            return PayDone::NothingToPay;
        };
        self.try_run(till).unwrap_or_else(PayDone::Failed)
    }

    fn try_run(self, till: &Till) -> Result<PayDone, Text> {
        let Till { paying, client } = till;
        let now = now_secs();
        let no = |why: NotPaid| says(&why);
        Ok(match self {
            PayWork::Look => look(till, now).map_err(no)?,
            PayWork::Ways { on_sale, plan, months, country } => {
                let surfaces: Vec<&str> = SHOWS.iter().map(|kind| kind.as_str()).collect();
                let query = OptionsQuery {
                    tier: &plan,
                    months: months.get(),
                    country: &country,
                    // The site takes the one of the country.
                    currency: "",
                    surfaces: &surfaces,
                };
                let text = paying.ways(&on_sale, &query).map_err(no)?;
                let site = OfferContext::of_site(paying.site().as_str()).ok_or_else(|| Text::key("azdrive-paying-no-way"))?;
                PayDone::Ways(Box::new(Offer::parse(&text, &site).map_err(|why| Text::plain(why.to_string()))?))
            }
            PayWork::Order(ordered) => order(till, *ordered, now)?,
            PayWork::Page { order, choice } => {
                let answer = paying.page(&order, SurfaceKind::SystemBrowser.as_str()).map_err(no)?;
                let page = Surface::parse(&answer["surface"], &choice, &look_of_page()).map_err(|why| Text::plain(why.to_string()))?;
                PayDone::Page(page.url)
            }
            PayWork::Wait => PayDone::Stands(Box::new(paying.go_on(client.as_ref(), now).map_err(no)?)),
            PayWork::GiveUp(order) => PayDone::GivenUp(paying.give_up(&order).map_err(no)?),
            PayWork::EndRepeats(order) => {
                paying.end_repeats(&order).map_err(no)?;
                look(till, now).map_err(no)?
            }
            PayWork::Redeem(code) => PayDone::Redeemed(Box::new(paying.voucher(client.as_ref(), &code).map_err(no)?)),
        })
    }
}

/// A page in the browser has a look of its own.
fn look_of_page() -> Look {
    Look { locale: String::from("en"), look: String::new() }
}

/// First what was begun goes on, and then the page shows how it stands.
fn look(till: &Till, now: u64) -> Result<PayDone, NotPaid> {
    let Till { paying, client } = till;
    let stand = paying.go_on(client.as_ref(), now)?;
    let (stuck, open): (Vec<_>, Vec<_>) = paying.open()?.into_iter().partition(|order| order.waits_for == WaitsFor::Operator);
    let shop = Shop {
        site: paying.site().to_string(),
        on_sale: paying.prices(client, i64::try_from(now).unwrap_or(i64::MAX))?,
        paid: stand.paid.clone(),
        repeats: paying.repeats()?,
        months: paying.months()?,
        stuck: stuck.into_iter().map(|order| order.checkout_id).collect(),
        ended: stand.ended.clone(),
    };
    Ok(PayDone::Looked { shop: Box::new(shop), stand: Box::new(stand), open: open.into_iter().next().map(Box::new) })
}

fn order(till: &Till, ordered: Ordered, now: u64) -> Result<PayDone, Text> {
    let paying = &till.paying;
    let Ordered { price, months_for, choice, country, payer, consent } = ordered;
    let details: Vec<(&str, &str)> = match &payer {
        Some(payer) => choice.method.identity.app_fields().iter().map(|field| (field.as_str(), payer.get(*field))).collect(),
        None => Vec::new(),
    };
    let via = CheckoutVia {
        provider: choice.provider.spec.id,
        method: choice.method.method.as_str(),
        surface: SurfaceKind::SystemBrowser.as_str(),
        vat_country: &country,
        business_vat_id: None,
        withdrawal_consent: consent,
        payer: &details,
    };
    let to_pay = match paying.order(&price, months_for, With::Online(via), now) {
        Ok(to_pay) => to_pay,
        // Another window or another computer of the person was faster. The page shows that order.
        Err(NotPaid::StillOpen(_)) => return look(till, now).map_err(|why| says(&why)),
        Err(why @ NotPaid::OtherPrice(_)) => return Ok(PayDone::OtherPrice(says(&why))),
        Err(why) => return Err(says(&why)),
    };
    match Created::parse(&to_pay.answer, &choice, &look_of_page()) {
        Ok(created) => {
            let waiting = Waiting { order: to_pay.order, plan: price.tier, costs: to_pay.costs, choice: Some(choice) };
            Ok(PayDone::Ordered(Box::new(waiting), created.surface.url))
        }
        Err(why) => {
            // The person cannot pay on a page that is not the payment company's, so the order goes. When that does not work either, the page shows
            // it as an open order the next time.
            // drop: the reason that she reads is the one of the page
            drop(paying.give_up(&to_pay.order));
            Err(Text::plain(why.to_string()))
        }
    }
}

// ==== The dialog of an open account ====

/// "Plan and payments" of an account that is open.
#[derive(Debug)]
pub(crate) struct Dialog {
    /// The number of the work that runs, or ran last: its answer is this dialog's.
    serial: u64,
    account: String,
    language: String,
    pub page: PayPage,
    till: Arc<Mutex<Option<Till>>>,
}

pub(crate) struct PayJob {
    serial: u64,
    account: String,
    language: String,
    work: PayWork,
    till: Arc<Mutex<Option<Till>>>,
}

/// The answer for the window.
pub(crate) struct PayOutcome {
    serial: u64,
    done: PayDone,
}

/// Opens the dialog for the account of drive `drive_id`.
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    let Some(account) = s.slot_index(drive_id).and_then(|index| Some(s.slots[index].entry.space()?.0.to_string())) else {
        return;
    };
    s.popup.open(Popup::Plan(Box::new(Dialog {
        serial: 0,
        account,
        language: azul_appkit::l10n::locale(),
        page: PayPage::new(false, lives_in(s)),
        till: Arc::default(),
    })));
    press(info, app, s, PayEvent::Look);
}

/// Where the person lives, when she has said it before.
pub(crate) fn lives_in(s: &DriveState) -> Option<&'static str> {
    let code = crate::countries::declared_country(s.settings.residence_country.as_deref())?;
    crate::countries::listed(&code)
}

/// Keeps where the person lives on this computer, so that no other page asks for it again.
pub(crate) fn keeps_country(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, event: &PayEvent) {
    if let PayEvent::Country(Some(code)) = event {
        if s.settings.residence_country.as_deref() != Some(*code) {
            s.settings.residence_country = Some((*code).to_string());
            crate::save_settings(info, app, s);
        }
    }
}

pub(crate) fn press(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, event: PayEvent) {
    keeps_country(info, app, s, &event);
    let Some(Popup::Plan(d)) = s.popup.as_mut() else {
        return;
    };
    if let Some(work) = d.page.on(event) {
        starts(info, app, s, work);
    }
}

fn starts(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, work: PayWork) {
    s.popups_opened += 1;
    let serial = s.popups_opened;
    let Some(Popup::Plan(d)) = s.popup.as_mut() else {
        return;
    };
    d.serial = serial;
    let job = PayJob {
        serial,
        account: d.account.clone(),
        language: d.language.clone(),
        work,
        till: Arc::clone(&d.till),
    };
    spawn(info, app, s, Job::Plan(job));
}

impl PayJob {
    pub(crate) const fn cuts_data(&self) -> bool {
        self.work.cuts_data()
    }

    /// Does it. Blocking.
    pub(crate) fn run(self, accounts: &Accounts, keys: &Arc<dyn KeyringStore>) -> PayOutcome {
        let PayJob { serial, account, language, work, till } = self;
        work.pauses();
        // Each till is put in as a whole, so it is whole after a panic too.
        let mut till = till.lock().unwrap_or_else(PoisonError::into_inner);
        let opened = match till.take() {
            Some(open) => Ok(Some(open)),
            None => accounts.device(&account, keys).and_then(|(device, _)| {
                device.ready()?;
                Ok(Till::of_device(&device, &language)?)
            }),
        };
        let done = match opened {
            Ok(open) => {
                let done = work.run(open.as_ref());
                *till = open;
                done
            }
            Err(why) => PayDone::Failed(crate::storage_page::says(&why)),
        };
        PayOutcome { serial, done }
    }
}

/// An answer came. One that belongs to an earlier press is passed over, and the dialog has asked again by then. When the dialog is closed, what was
/// paid is written down, and [`looks_after`] goes on with it.
pub(crate) fn done(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, outcome: PayOutcome) {
    let Some(Popup::Plan(d)) = s.popup.as_mut() else {
        return;
    };
    if d.serial != outcome.serial {
        return;
    }
    let next = match outcome.done {
        // The account is open, and there is only this to say.
        PayDone::NothingToPay => d.page.done(PayDone::Failed(Text::key("azdrive-paying-nothing-on-sale"))),
        done => d.page.done(done),
    };
    d.page.opens_browser();
    match next {
        Some(Next::Work(work)) => starts(info, app, s, work),
        // Only a new account is opened.
        Some(Next::OpenAccount) | None => {}
    }
}

#[cfg(test)]
#[path = "pay_page_test.rs"]
mod tests;
