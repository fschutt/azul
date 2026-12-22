//! Withdrawing from an order in its first days: the page behind "Vertrag widerrufen" of a drive's menu and of the receipts
//! list. It shows the order, takes the name where the token server asks for one, and after "Widerruf bestätigen" shows the
//! confirmation with its date and time, which goes into a PDF at once.
//!
//! This file is the page's state and what its buttons do ([`WithdrawalPage::on`]), and the work a worker thread does for
//! it ([`WithdrawalWork::run`]). Which order can still be withdrawn from, until when and what goes back are the token
//! server's answers ([`azcloud_kit::azlin_contract::WithdrawalView`]). Nothing here ends a drive: it stays until its paid
//! time is over and is kept after that.

use azcloud_kit::{
    azlin_contract::{withdrawal_name, Rfc3339, WithdrawalView},
    token::OrderKey,
    TokenError, TokenServer,
};
use azul_appkit::l10n::{date_text, t, t_args, Arg, DateStyle, Phrase, Text};
use chrono::{DateTime, Datelike as _, Local, TimeZone, Utc};

use crate::pay_words::show;

/// One order on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Order {
    pub key: OrderKey,
    pub view: WithdrawalView,
}

/// What the page shows.
#[derive(Debug, Default)]
pub(crate) struct WithdrawalPage {
    /// The name of the drive the orders are for.
    pub drive: String,
    /// The orders that can be withdrawn from, and those that were.
    pub orders: Vec<Order>,
    /// The place in `orders` of the one the person chose.
    pub chosen: Option<usize>,
    pub name: String,
    pub error: Text,
    pub busy: bool,
}

/// What the person does on the page.
#[derive(Debug, Clone)]
pub(crate) enum WithdrawalEvent {
    /// The page opens for the drive of this name, whose orders these are.
    Open { drive: String, orders: Vec<OrderKey> },
    /// This order, by its place.
    Choose(usize),
    Name(String),
    /// "Widerruf bestätigen".
    Confirm,
    /// Back to the list of orders.
    Back,
}

/// What a worker thread does for the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WithdrawalWork {
    Look(Vec<OrderKey>),
    Withdraw { key: OrderKey, name: Option<String> },
}

/// What came of it.
#[derive(Debug)]
pub(crate) enum WithdrawalDone {
    Listed(Vec<Order>),
    Withdrawn(Box<WithdrawalView>),
    Failed(Text),
}

impl WithdrawalPage {
    /// The order the person chose.
    pub(crate) fn order(&self) -> Option<&Order> {
        self.orders.get(self.chosen?)
    }

    /// Takes `event`; the work it starts, if any. While work is under way only typing counts.
    pub(crate) fn on(&mut self, event: WithdrawalEvent) -> Option<WithdrawalWork> {
        if let WithdrawalEvent::Name(text) = event {
            self.name = text;
            self.error = Text::default();
            return None;
        }
        if self.busy {
            return None;
        }
        self.error = Text::default();
        let work = match event {
            WithdrawalEvent::Open { drive, orders } => {
                *self = WithdrawalPage { drive, ..WithdrawalPage::default() };
                WithdrawalWork::Look(orders)
            }
            WithdrawalEvent::Choose(at) => {
                self.chosen = (at < self.orders.len()).then_some(at);
                return None;
            }
            WithdrawalEvent::Back => {
                self.chosen = None;
                return None;
            }
            WithdrawalEvent::Name(_) => return None,
            WithdrawalEvent::Confirm => {
                let order = self.order()?;
                if !order.view.open {
                    return None;
                }
                let name = withdrawal_name(&self.name);
                if order.view.name_asked && name.is_none() {
                    self.error = Text::from(Phrase::new("azdrive-withdraw-name-missing"));
                    return None;
                }
                WithdrawalWork::Withdraw { key: order.key.clone(), name: name.filter(|_| order.view.name_asked) }
            }
        };
        self.busy = true;
        Some(work)
    }

    /// Takes what came of the work. One order is shown at once, without a list of one.
    pub(crate) fn done(&mut self, done: WithdrawalDone) {
        self.busy = false;
        match done {
            WithdrawalDone::Listed(orders) => {
                self.orders = orders;
                self.chosen = (self.orders.len() == 1).then_some(0);
            }
            WithdrawalDone::Withdrawn(view) => {
                if let Some(order) = self.orders.iter_mut().find(|order| order.view.checkout_id == view.checkout_id) {
                    order.view = *view;
                }
            }
            WithdrawalDone::Failed(why) => self.error = why,
        }
    }
}

impl WithdrawalWork {
    /// Asks the token server. An order it does not know, or whose time is over, is not on the list; when it answers nothing
    /// at all the page says so and shows no list.
    pub(crate) fn run(&self, server: &TokenServer<'_>) -> WithdrawalDone {
        match self {
            WithdrawalWork::Look(orders) => {
                let mut found = Vec::new();
                for key in orders {
                    match server.withdrawal(&key.checkout_id, Some(&key.issue_key)) {
                        Ok(view) if view.open || view.withdrawn.is_some() => {
                            found.push(Order { key: key.clone(), view });
                        }
                        Ok(_) | Err(TokenError::Refused { .. }) => {}
                        Err(why) => return failed(&why),
                    }
                }
                WithdrawalDone::Listed(found)
            }
            WithdrawalWork::Withdraw { key, name } => {
                match server.withdraw(&key.checkout_id, Some(&key.issue_key), name.as_deref()) {
                    Ok((view, _)) => WithdrawalDone::Withdrawn(Box::new(view)),
                    Err(TokenError::Refused { code, .. }) if code == "withdrawal_over" => {
                        WithdrawalDone::Failed(Text::from(Phrase::new("azdrive-withdraw-over")))
                    }
                    Err(why) => failed(&why),
                }
            }
        }
    }
}

fn failed(why: &TokenError) -> WithdrawalDone {
    WithdrawalDone::Failed(Text::from(Phrase::new("azdrive-withdraw-failed").arg("why", why.to_string())))
}

/// Whether an order this computer paid on `paid_at` (seconds since 1970) may still be withdrawn from, for the button of the
/// receipts list. The token server decides; it goes by its own day.
#[must_use]
pub(crate) fn may_offer(paid_at: i64, now: i64) -> bool {
    azcloud_kit::azlin_contract::withdrawal_in_time(paid_at.div_euclid(86_400), now)
}

/// `at` as a day in the window's language.
fn date<Tz: TimeZone>(at: &DateTime<Tz>) -> String {
    date_text(DateStyle::Date, at.year(), at.month(), at.day(), at.weekday().num_days_from_monday())
}

/// A day of the server (its midnight, UTC): that day everywhere.
fn day(at: &Rfc3339) -> String {
    DateTime::<Utc>::from_timestamp(at.unix(), 0).map_or_else(|| at.as_str().to_string(), |at| date(&at))
}

/// The moment a declaration was received, on this computer's clock face, with its distance from UTC: the time on the
/// paper stays right wherever it is read.
fn received<Tz: TimeZone>(at: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    t_args(
        "azdrive-withdraw-received-at",
        &[("day", Arg::from(date(at))), ("time", Arg::from(at.format("%H:%M:%S (UTC%:z)").to_string()))],
    )
}

/// What is withdrawn from: shown before the last button.
#[must_use]
pub(crate) fn lines(page: &WithdrawalPage, view: &WithdrawalView) -> Vec<(&'static str, String)> {
    let mut rows = vec![
        (
            "azdrive-withdraw-contract",
            t_args(
                "azdrive-withdraw-contract-says",
                &[
                    ("tier", Arg::from(view.tier.as_str())),
                    ("months", Arg::from(view.months)),
                    ("order", Arg::from(view.checkout_id.as_str())),
                ],
            ),
        ),
        ("azdrive-receipt-drive", page.drive.clone()),
        ("azdrive-withdraw-ordered", day(&view.ordered_at)),
    ];
    if view.withdrawn.is_none() {
        rows.push(("azdrive-withdraw-until", day(&view.last_day)));
    }
    rows.push(("azdrive-withdraw-refund", show(&view.refund)));
    rows
}

/// The confirmation's lines (§ 356a (4) BGB): the declaration, its date and time, who declared it, and the money.
#[must_use]
pub(crate) fn confirmation(page: &WithdrawalPage, view: &WithdrawalView) -> Vec<(&'static str, String)> {
    let Some(receipt) = &view.withdrawn else {
        return Vec::new();
    };
    let at = DateTime::<Utc>::from_timestamp(receipt.received_at.unix(), 0)
        .map_or_else(|| receipt.received_at.as_str().to_string(), |at| received(&at.with_timezone(&Local)));
    let mut rows = vec![("azdrive-withdraw-received", at)];
    if let Some(name) = &receipt.name {
        rows.push(("azdrive-withdraw-name", name.clone()));
    }
    rows.extend(lines(page, view));
    if view.refund.amount > 0 {
        rows.push(("azdrive-withdraw-refund-by", day(&receipt.refund_by)));
    }
    rows
}

/// The confirmation as a letter to oneself: an address for the person's own mail program, with the words in it.
#[must_use]
pub(crate) fn mail_link(page: &WithdrawalPage, view: &WithdrawalView) -> String {
    let mut text = format!("{}\n\n", t("azdrive-withdraw-declaration"));
    for (key, value) in confirmation(page, view) {
        text.push_str(&format!("{}: {value}\n", t(key)));
    }
    let coded = |text: &str| azul_storage::sigv4::uri_encode(&text.replace('\n', "\r\n"), true);
    format!("mailto:?subject={}&body={}", coded(&t("azdrive-withdraw-done-title")), coded(&text))
}

/// The file the confirmation is saved as: `Azlin Widerruf ck_x.pdf`.
#[must_use]
pub(crate) fn file_name(view: &WithdrawalView) -> String {
    let id: String =
        view.checkout_id.as_str().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    format!("{} {id}.pdf", t("azdrive-withdraw-file"))
}

#[cfg(test)]
#[path = "withdrawal_tests.rs"]
mod withdrawal_tests;
