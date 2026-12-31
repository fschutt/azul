//! The page on which somebody pays: nobody orders without having seen the price and agreed, and nobody pays a second time for what is paid.

use azcloud_kit::{
    azlin_contract::{Currency, PriceLadder},
    devices::OrderStands,
    token::TokenError,
};
use serde_json::json;

use super::*;

const NOW: u64 = 1_798_700_000;

fn cents(amount: u64) -> Cents {
    Cents { amount, currency: Currency::parse("EUR").expect("a currency") }
}

/// 1 TB for 5 euros a month, 2 TB for 10, and 4 TB by the year only.
fn on_sale() -> OnSale {
    let plan = |name: &str, tb: u64, month: u64, year: u64| {
        json!({
            "id": name, "quota_bytes": tb * 1_000_000_000_000, "yearly_only": month == 0,
            "prices": {"EUR": {"month_cents": month, "year_cents": year}},
        })
    };
    let ladder: PriceLadder = serde_json::from_value(json!({
        "version": 7, "name": "default", "currency": "EUR",
        "tiers": [plan("1TB", 1, 500, 5000), plan("2TB", 2, 1000, 10_000), plan("4TB", 4, 0, 20_000)],
        "sell_limit_permille": 1000, "growth_alert_permille": 700, "fill_alert_permille": 800,
    }))
    .expect("a price list");
    OnSale::unsigned(ladder)
}

fn shop(paid: Option<PaidUntil>) -> Shop {
    Shop { site: String::from("pay.example.com"), on_sale: on_sale(), paid, repeats: Vec::new(), months: Vec::new(), stuck: Vec::new(), ended: None }
}

fn has(plan: &str, days: u64) -> PaidUntil {
    PaidUntil { until: (NOW / 86_400 + days) * 86_400, plan: Some(plan.to_string()) }
}

fn looked(paid: Option<PaidUntil>, stand: Stand, open: Option<OpenOrder>) -> PayDone {
    PayDone::Looked { shop: Box::new(shop(paid)), stand: Box::new(stand), open: open.map(Box::new) }
}

/// The page after its first answer.
fn page(is_new: bool, paid: Option<PaidUntil>) -> PayPage {
    let mut page = PayPage::new(is_new, Some("DE"));
    assert!(matches!(page.on(PayEvent::Look), Some(PayWork::Look)));
    let stand = Stand { paid: paid.clone(), ..Stand::default() };
    assert!(page.done(looked(paid, stand, None)).is_none());
    page
}

/// Cards, and a way that asks the person for her name first.
fn offer() -> Offer {
    let offer = json!({
        "country": "DE", "currency": "EUR",
        "offers": [{"provider": "stripe", "methods": [{"method": "card"}]}],
        "price": {"amount_cents": 500, "currency": "EUR"},
    });
    let site = OfferContext::of_site("pay.example.com").expect("a site");
    Offer::parse(&offer.to_string(), &site).expect("an offer")
}

/// Up to the ways to pay, for the chosen plan.
fn with_ways(page: &mut PayPage) {
    assert!(matches!(page.on(PayEvent::Continue), Some(PayWork::Ways { .. })));
    let mut offer = offer();
    let price = page.list_price(&page.plan).expect("a price").0;
    for method in offer.providers.iter_mut().flat_map(|provider| provider.methods.iter_mut()) {
        method.charge = Some(price.clone());
    }
    assert!(page.done(PayDone::Ways(Box::new(offer))).is_none());
}

fn open_order(number: &str) -> OpenOrder {
    serde_json::from_value(json!({
        "checkout_id": number, "claim": "", "tier": "1TB", "months": 1,
        "charge": {"amount": 500, "currency": "EUR"}, "placed_at": NOW, "ladder_version": 7,
    }))
    .expect("an order")
}

fn link() -> SecretUrl {
    SecretUrl::new(azul_pay::url::WebUrl::parse("https://checkout.stripe.com/c/pay/1").expect("an address"))
}

/// The person has ordered, and her browser shows the page of the payment company.
fn ordered(page: &mut PayPage) {
    with_ways(page);
    page.on(PayEvent::Consent);
    let Some(PayWork::Order(ordered)) = page.on(PayEvent::Order) else {
        panic!("an order: {:?}", page.error);
    };
    let waiting = Waiting { order: String::from("chk_1"), plan: ordered.price.tier.clone(), costs: ordered.price.price.clone(), choice: Some(ordered.choice.clone()) };
    let next = page.done(PayDone::Ordered(Box::new(waiting), link()));
    assert!(matches!(next, Some(Next::Work(PayWork::Wait))), "the page asks whether it is paid");
}

fn stands(is: OrderIs) -> Stand {
    Stand { orders: vec![OrderStands { order: open_order("chk_1"), is }], ..Stand::default() }
}

#[test]
fn a_new_account_is_opened_when_somebody_has_paid() {
    let mut page = page(true, None);
    assert_eq!(page.plans(), ["1TB", "2TB", "4TB"]);
    assert_eq!(page.plan, "1TB");
    ordered(&mut page);
    assert!(page.link.take().is_some(), "the browser opens");
    let next = page.done(PayDone::Stands(Box::new(stands(OrderIs::Unpaid))));
    assert!(matches!(next, Some(Next::Work(PayWork::Wait))));
    assert!(!page.busy, "she can cancel the order while the page waits");
    let paid = Stand { paid: Some(has("1TB", 31)), storage: Some(StorageHas::It), ..stands(OrderIs::Paid) };
    assert!(matches!(page.done(PayDone::Stands(Box::new(paid))), Some(Next::OpenAccount)));
    assert!(matches!(page.step, Step::Opening));
}

/// Example: the laptop was in a drawer for two months. RED when the page says that the bank or the storage has refused the payment, or when it does
/// not offer to pay again.
#[test]
fn an_order_whose_month_nobody_fetched_shows_the_prices_and_says_why() {
    let mut page = page(true, None);
    ordered(&mut page);
    let ended = EndedOrder { order: String::from("chk_1"), plan: String::from("1TB"), why: WhyEnded::NobodyFetched };
    let stand = Stand { ended: Some(ended.clone()), ..stands(OrderIs::Paid) };
    assert!(matches!(page.done(PayDone::Stands(Box::new(stand.clone()))), Some(Next::Work(PayWork::Look))));
    let shop = Shop { ended: Some(ended.clone()), ..shop(None) };
    assert!(page.done(PayDone::Looked { shop: Box::new(shop), stand: Box::new(stand), open: None }).is_none());
    assert!(matches!(page.step, Step::Plans));
    assert!(page.error.is_empty());
    assert_eq!(says_end(&ended), Text::key("azdrive-paying-nobody-fetched"));
    assert!(matches!(page.on(PayEvent::Continue), Some(PayWork::Ways { .. })));
}

/// Example: the order is paid, and the site cannot sign a month at this moment. The page does not show the prices again: the person would think that
/// she has to pay once more.
#[test]
fn a_paid_order_whose_month_is_late_shows_no_prices() {
    let mut page = page(true, None);
    ordered(&mut page);
    let late = Stand {
        months_to_come: true,
        troubles: vec![NotPaid::Site(TokenError::Connect(String::from("no route")))],
        ..stands(OrderIs::Paid)
    };
    assert!(matches!(page.done(PayDone::Stands(Box::new(late.clone()))), Some(Next::Work(PayWork::Wait))));
    assert!(matches!(page.step, Step::Coming));
    assert!(page.on(PayEvent::Continue).is_none());

    // The window was closed, and the page opens again.
    let mut again = PayPage::new(true, Some("DE"));
    again.on(PayEvent::Look);
    let known = Stand { months_to_come: true, ..Stand::default() };
    assert!(matches!(again.done(looked(None, known, None)), Some(Next::Work(PayWork::Wait))));
    assert!(matches!(again.step, Step::Coming));

    let heard_by_nobody = Stand { paid: Some(has("1TB", 31)), storage: Some(StorageHas::NotYet(NotPaid::NoSuchOrder)), ..Stand::default() };
    assert!(matches!(again.done(PayDone::Stands(Box::new(heard_by_nobody))), Some(Next::Work(PayWork::Wait))));
    let heard = Stand { paid: Some(has("1TB", 31)), ..Stand::default() };
    assert!(matches!(again.done(PayDone::Stands(Box::new(heard))), Some(Next::OpenAccount)));
}

#[test]
fn a_storage_that_takes_no_money_opens_the_account_at_once() {
    let mut page = PayPage::new(true, None);
    page.on(PayEvent::Look);
    assert!(matches!(page.done(PayDone::NothingToPay), Some(Next::OpenAccount)));
    page.not_opened(Text::key("azdrive-storage-silent"));
    assert!(!page.error.is_empty() && !page.busy);
}

#[test]
fn nobody_orders_without_a_country_or_her_consent_or_twice() {
    let mut page = page(true, None);
    page.on(PayEvent::Country(None));
    assert!(page.on(PayEvent::Continue).is_none());
    page.on(PayEvent::Country(Some("DE")));
    with_ways(&mut page);
    assert!(page.on(PayEvent::Order).is_none());
    assert_eq!(page.error.keys(), ["azdrive-paying-consent-first"]);
    page.on(PayEvent::Consent);
    assert!(matches!(page.on(PayEvent::Order), Some(PayWork::Order(_))));
    assert!(page.on(PayEvent::Order).is_none(), "the second press of a double click");
}

/// The button shows the price of the signed list, and the order names the same one.
#[test]
fn the_order_costs_what_the_button_says() {
    let mut page = page(true, None);
    page.on(PayEvent::Yearly);
    page.on(PayEvent::Plan(String::from("2TB")));
    with_ways(&mut page);
    let quote = page.price().expect("a price");
    assert_eq!((quote.price, quote.months, quote.tier.as_str()), (cents(10_000), 12, "2TB"));
    page.on(PayEvent::Back);
    page.on(PayEvent::Yearly);
    page.on(PayEvent::Plan(String::from("4TB")));
    assert_eq!(page.list_price("4TB").map(|(price, months)| (price, months.get())), Some((cents(20_000), 12)), "it is sold by the year only");
}

/// Example: Anna has ordered in the evening and closed the window. The next day the page shows the order. It takes no second one, and she can cancel
/// the first.
#[test]
fn an_open_order_is_shown_again_and_can_be_cancelled() {
    let mut page = PayPage::new(true, Some("DE"));
    page.on(PayEvent::Look);
    assert!(matches!(page.done(looked(None, Stand::default(), Some(open_order("chk_1")))), Some(Next::Work(PayWork::Wait))));
    assert!(page.on(PayEvent::Order).is_none());
    assert!(page.on(PayEvent::OpenAgain).is_none(), "nobody can check the page of this order any more");
    assert!(matches!(page.on(PayEvent::GiveUp), Some(PayWork::GiveUp(order)) if order == "chk_1"));
    assert!(matches!(page.done(PayDone::GivenUp(GivenUp::OnItsWay)), Some(Next::Work(PayWork::Wait))));
    page.on(PayEvent::GiveUp);
    assert!(page.done(PayDone::GivenUp(GivenUp::Over)).is_none());
    assert!(matches!(page.step, Step::Plans));
}

#[test]
fn an_order_that_is_over_says_why_and_shows_the_prices() {
    let mut page = page(true, None);
    ordered(&mut page);
    assert!(page.done(PayDone::Stands(Box::new(stands(OrderIs::Over(String::from("declined")))))).is_none());
    assert!(matches!(page.step, Step::Plans));
    assert_eq!(page.error.keys(), ["azdrive-paying-over"]);
}

/// 40 days of 1 TB for 5 euros are 20 days of 2 TB for 10 euros, and the page says so before she orders.
#[test]
fn the_days_that_are_left_are_said_before_a_bigger_plan() {
    let mut page = page(false, Some(has("1TB", 40)));
    assert_eq!((page.plan.as_str(), page.days_left(NOW)), ("1TB", None));
    page.on(PayEvent::Plan(String::from("2TB")));
    assert_eq!(page.days_left(NOW), Some((40, "1TB", 20)));
    assert_eq!(page.months_for(), MonthsFor::BiggerPlan);
    ordered(&mut page);
    let paid = Stand { paid: Some(has("2TB", 50)), credited_days: Some(20), ..stands(OrderIs::Paid) };
    assert!(matches!(page.done(PayDone::Stands(Box::new(paid))), Some(Next::Work(PayWork::Look))));
    assert_eq!(page.note.keys(), ["azdrive-paying-credited"]);
}

#[test]
fn an_open_account_gets_no_smaller_plan() {
    let mut page = page(false, Some(has("2TB", 5)));
    assert_eq!(page.plans(), ["2TB", "4TB"]);
    page.on(PayEvent::Plan(String::from("1TB")));
    assert_eq!((page.plan.as_str(), page.months_for()), ("2TB", MonthsFor::SamePlan));
}

/// The storage has not heard of the voucher yet. It stays in its field, so the person sends the same one again.
#[test]
fn a_voucher_opens_the_account_or_stays_in_its_field() {
    let mut page = page(true, None);
    assert!(page.on(PayEvent::Redeem).is_none());
    page.on(PayEvent::Voucher(String::from(" ABCD-1234 ")));
    assert!(matches!(page.on(PayEvent::Redeem), Some(PayWork::Redeem(code)) if code == "ABCD-1234"));
    let later = Stand { paid: Some(has("1TB", 31)), storage: Some(StorageHas::NotYet(NotPaid::NoSuchOrder)), ..Stand::default() };
    assert!(page.done(PayDone::Redeemed(Box::new(later))).is_none());
    assert_eq!((page.voucher.trim(), page.note.keys()), ("ABCD-1234", vec!["azdrive-paying-voucher-again"]));
    let good = Stand { paid: Some(has("1TB", 31)), storage: Some(StorageHas::It), ..Stand::default() };
    assert!(matches!(page.done(PayDone::Redeemed(Box::new(good))), Some(Next::OpenAccount)));
    assert!(page.voucher.is_empty());
}

#[test]
fn the_size_of_a_plan_reads_like_a_size() {
    let _words = crate::l10n::in_english();
    assert_eq!(crate::ui_pay_page::size("1TB"), "1 TB");
    assert_eq!(crate::ui_pay_page::size("100GB"), "100 GB");
    assert_eq!(crate::ui_pay_page::size("team"), "team");
}
