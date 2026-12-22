//! Ordering a server: the one place where the app can start a bill at a provider, so the rules
//! are in the types and in the tests, as the purchase of a domain name is ([`crate::registrar`]).
//!
//! **The rules (they are tests, not wishes):**
//!
//! 1. Nothing is made without a [`Confirmed`] order. The only way to make one is
//!    [`Confirmed::press`], which takes what the screen showed ([`Shown`]: provider, place, size,
//!    price and currency) and refuses when that is not what the order says. A `Confirmed` is used
//!    up by [`Orderer::place`]: one confirmation makes one server.
//! 2. Only one order is open at a time. While an earlier one is sent, waiting or unknown, no new
//!    one is placed, whoever asks and however often the button is pressed. This is what stops a
//!    second server after a double click or a crash.
//! 3. The create call is sent ONCE. The intent is written to the journal (and saved) before the
//!    call; when that fails, the call is not made. A lost answer, a timeout or a failure on the
//!    provider's side is never retried: the app looks for the server by its name
//!    ([`Orderer::recover`]) and says what it knows.
//! 4. Just before the call the price and the stock are asked again. A different price or no stock
//!    makes nothing ([`Placed::PriceChanged`], [`Placed::NotAvailable`]).
//! 5. A cap per server and a cap for all servers the app made ([`OrderSettings`]) are checked
//!    first, per currency. A price in a currency with no cap is refused.
//! 6. The token is a [`Secret`](crate::stalwart_plan::Secret) of the client: it is in the
//!    `Authorization` header only. The journal and the receipts hold no secret.
//! 7. Deleting is a separate, confirmed action ([`ConfirmedDelete`]) and only deletes a server
//!    that is in the journal, that is, one this app made.
//! 8. The receipt is saved: provider, id, name, place, size, price, address, time.
//!
//! The journal is one file under the header every record of the Workspace has
//! ([`crate::record`]); it holds no secret, so its suite is the plain one.

use std::{
    fmt,
    sync::{Mutex, MutexGuard, PoisonError},
};

use serde::{Deserialize, Serialize};

use super::{
    model::{CreateRequest, Deleted, ImageWish, Offer, OfferKey, ProviderId, RdnsState, ServerState, ServerView, Stock, Tax},
    provider::{Created, VmProvider},
};
use crate::{
    registrar::{JournalStore, Money},
    ssh_keys,
    stalwart_ssh::Reach,
    timing::Pace,
    record::{Header, Kind as RecordKind, SUITE_PLAIN},
    words::{Outcome, Words},
};

/// The state is asked every this many seconds.
pub const POLL_EVERY_SECS: u64 = 5;
/// The state is asked for at most this long, in seconds (fifteen minutes).
pub const POLL_FOR_SECS: u64 = 900;
/// After the server is up, the SSH port is waited for this long, in seconds.
pub const SSH_WAIT_SECS: u64 = 240;
/// The port of SSH.
pub const SSH_PORT: u16 = 22;
/// The journal keeps at most this many orders; the oldest finished ones go first.
pub const MAX_JOURNAL_ORDERS: usize = 200;
/// The layout of the journal file.
pub const JOURNAL_VERSION: u8 = 1;
/// The most a cap may be set to, in whole units: no small mail server costs more.
pub const MAX_CAP_UNITS: u64 = 1000;
/// The most caps (one per currency) the settings hold.
pub const MAX_CAPS: usize = 8;
/// The name of every server the app makes starts with this.
pub const NAME_PREFIX: &str = "azlin-";
/// The poll gives up when the provider cannot be asked this many times in a row.
const MAX_MISSES: u32 = 3;

/// The two caps of one currency.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cap {
    /// Three capital letters.
    pub currency: String,
    /// The most one server may cost per month.
    pub per_server: Money,
    /// The most all servers the app made and did not delete may cost per month together.
    pub total: Money,
}

/// The caps of an order, per currency. The app keeps them in its settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderSettings {
    pub caps: Vec<Cap>,
}

impl Default for OrderSettings {
    fn default() -> OrderSettings {
        let cap = |currency: &str| Cap { currency: currency.to_string(), per_server: Money::from_units(25), total: Money::from_units(50) };
        OrderSettings { caps: vec![cap("EUR"), cap("USD"), cap("GBP")] }
    }
}

impl OrderSettings {
    /// The cap of `currency`, if there is one.
    #[must_use]
    pub fn cap_for(&self, currency: &str) -> Option<&Cap> {
        self.caps.iter().find(|cap| cap.currency == currency)
    }

    /// The settings with every value inside its range, and the words that say what was changed. A
    /// cap of zero or above [`MAX_CAP_UNITS`] is cut, the total is never below the cap per server,
    /// a currency is three capital letters and is there once, and there are at most [`MAX_CAPS`].
    #[must_use]
    pub fn clamped(self) -> (OrderSettings, Vec<Words>) {
        let mut said = Vec::new();
        let low = Money::parse("1.00").unwrap_or(Money::from_units(1));
        let high = Money::from_units(MAX_CAP_UNITS);
        let mut caps: Vec<Cap> = Vec::new();
        for mut cap in self.caps {
            let currency = cap.currency.trim().to_ascii_uppercase();
            if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
                said.push(Words::new("azworkspace-vm-cap-currency-bad").arg("currency", &cap.currency));
                continue;
            }
            if caps.iter().any(|c| c.currency == currency) {
                continue;
            }
            if caps.len() >= MAX_CAPS {
                said.push(Words::new("azworkspace-vm-cap-too-many").arg("max", MAX_CAPS));
                break;
            }
            let per_server = cap.per_server.clamp(low, high);
            if per_server != cap.per_server {
                said.push(Words::new("azworkspace-vm-cap-changed").arg("was", cap.per_server).arg("now", per_server).arg("currency", &currency));
            }
            let total = cap.total.clamp(per_server, high.max(per_server));
            if total != cap.total {
                said.push(Words::new("azworkspace-vm-cap-changed").arg("was", cap.total).arg("now", total).arg("currency", &currency));
            }
            cap.currency = currency;
            cap.per_server = per_server;
            cap.total = total;
            caps.push(cap);
        }
        (OrderSettings { caps }, said)
    }
}

/// The text the screen shows before the user confirms, word for word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub provider: String,
    /// `Falkenstein (DE)`.
    pub place: String,
    /// `2 CPU, 4 GB RAM, 40 GB disk`.
    pub size: String,
    /// The system: `Debian 12`.
    pub system: String,
    /// The price per month, `3.79`.
    pub price: String,
    pub currency: String,
}

/// `1024` MB as `1`, `512` MB as `0.5`: for a line of text only.
fn gigabytes(megabytes: u32) -> String {
    if megabytes.is_multiple_of(1024) {
        (megabytes / 1024).to_string()
    } else {
        format!("{:.1}", f64::from(megabytes) / 1024.0)
    }
}

/// An order: this size at this place at this price, with this system. It is not a purchase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    offer: Offer,
    image: ImageWish,
}

impl Order {
    /// An order from an offer.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-order-out-of-stock` for an offer with no stock, `azworkspace-vm-order-no-price` for a
    /// price of zero, `azworkspace-vm-cap-none` when no cap is set for the currency, and
    /// `azworkspace-vm-over-cap` when the price is over the cap of one server.
    pub fn from_offer(offer: &Offer, image: ImageWish, settings: &OrderSettings) -> Outcome<Order> {
        if offer.stock == Stock::OutOfStock {
            return Err(Words::new("azworkspace-vm-order-out-of-stock").arg("provider", offer.provider.display()).arg("place", &offer.region.city));
        }
        if offer.price.monthly.micros() == 0 {
            return Err(Words::new("azworkspace-vm-order-no-price").arg("provider", offer.provider.display()));
        }
        let Some(cap) = settings.cap_for(&offer.price.currency) else {
            return Err(Words::new("azworkspace-vm-cap-none").arg("currency", &offer.price.currency));
        };
        if offer.price.monthly > cap.per_server {
            return Err(Words::new("azworkspace-vm-over-cap").arg("price", offer.price.monthly).arg("currency", &offer.price.currency).arg("cap", cap.per_server));
        }
        Ok(Order { offer: offer.clone(), image })
    }

    /// The offer.
    #[must_use]
    pub fn offer(&self) -> &Offer {
        &self.offer
    }

    /// The system the server starts with.
    #[must_use]
    pub fn image(&self) -> ImageWish {
        self.image
    }

    /// What the confirmation screen shows. The screen draws these strings and hands them back to
    /// [`Confirmed::press`].
    #[must_use]
    pub fn shown(&self) -> Shown {
        let size = &self.offer.size;
        Shown {
            provider: self.offer.provider.display().to_string(),
            place: self.offer.region.place(),
            size: format!("{} CPU, {} GB RAM, {} GB disk", size.cpus, gigabytes(size.memory_mb), size.disk_gb),
            system: self.image.display().to_string(),
            price: self.offer.price.monthly.to_string(),
            currency: self.offer.price.currency.clone(),
        }
    }

    /// The sentence of the confirmation screen: "This starts a bill at your Hetzner account ...".
    #[must_use]
    pub fn confirm_words(&self) -> Words {
        let key = if self.offer.price.tax == Tax::Excluded { "azworkspace-vm-confirm-tax" } else { "azworkspace-vm-confirm" };
        let shown = self.shown();
        Words::new(key).arg("provider", &shown.provider).arg("place", &shown.place).arg("size", &shown.size).arg("system", &shown.system).arg("price", &shown.price).arg("currency", &shown.currency)
    }

    /// The label of the button: "Order for 3.79 EUR a month".
    #[must_use]
    pub fn button_words(&self) -> Words {
        Words::new("azworkspace-vm-order-button").arg("price", self.offer.price.monthly).arg("currency", &self.offer.price.currency)
    }
}

/// An order the user confirmed, with the provider, place, size, price and currency on the screen.
/// The only way to order. It is used up by [`Orderer::place`].
#[derive(Debug, PartialEq, Eq)]
pub struct Confirmed {
    order: Order,
}

impl Confirmed {
    /// The user pressed the button of the confirmation screen, which showed `shown`.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-confirm-mismatch`: what the screen showed is not what the order says.
    pub fn press(order: &Order, shown: &Shown) -> Outcome<Confirmed> {
        if *shown != order.shown() {
            return Err(Words::new("azworkspace-vm-confirm-mismatch").arg("provider", order.offer.provider.display()));
        }
        Ok(Confirmed { order: order.clone() })
    }

    /// The order.
    #[must_use]
    pub fn order(&self) -> &Order {
        &self.order
    }
}

/// Where an order stands in the journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VmState {
    /// Written, and the call is made (or about to be): nobody knows yet.
    Sent,
    /// The provider took it and the server is being made, or is up and the app has not finished
    /// with it.
    Pending,
    /// The answer was lost. Looking decides.
    Unknown,
    /// The server is up, the address is known, the receipt is saved.
    Ready,
    /// The provider said no. Nothing was made.
    Failed,
    /// The user looked at the account and said it did not go through.
    Dismissed,
    /// The delete was asked and is not confirmed yet.
    Deleting,
    /// The server is gone.
    Deleted,
}

impl VmState {
    /// An order that may still be going on, or may have happened: no new one while it is open.
    #[must_use]
    pub const fn open(self) -> bool {
        matches!(self, VmState::Sent | VmState::Pending | VmState::Unknown)
    }

    /// The person ends the server, or has ended it: no look at the provider changes that.
    #[must_use]
    pub const fn ending(self) -> bool {
        matches!(self, VmState::Deleting | VmState::Deleted)
    }

    /// A server that may exist and be billed: its price counts against the cap.
    #[must_use]
    pub const fn bills(self) -> bool {
        matches!(self, VmState::Sent | VmState::Pending | VmState::Unknown | VmState::Ready | VmState::Deleting)
    }
}

/// What the app meant to do, written before it did it, and what came of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmIntent {
    /// A counter: one more than the largest before.
    pub seq: u64,
    pub provider: ProviderId,
    /// The server's name at the provider.
    pub name: String,
    pub region: String,
    pub size: String,
    pub image: ImageWish,
    /// The monthly price the user confirmed.
    pub price: Money,
    pub currency: String,
    /// Seconds since 1970 when the intent was written.
    pub at: i64,
    pub state: VmState,
    pub server_id: Option<String>,
    /// The key the app registered at the provider for this server.
    pub key_id: Option<String>,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub rdns: RdnsState,
    /// The public line of the host key the order carried ([`super::cloud_init`]): the first
    /// connection has to show it. `None`: the provider took no user data, the user confirms the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key: Option<String>,
    /// The answer of the last delete was lost: the provider may have done it. Only then "there is no such server" means that it is gone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delete_lost: bool,
}

/// What stays after an order: what was made, where, at what price.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmReceipt {
    pub intent: u64,
    pub provider: ProviderId,
    pub server_id: String,
    pub name: String,
    pub region: String,
    pub size: String,
    pub ipv4: String,
    pub ipv6: Option<String>,
    pub monthly: Money,
    pub currency: String,
    /// Seconds since 1970 when the app saw the server up.
    pub ready_at: i64,
}

/// The journal file: the header, the orders, the receipts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmJournalFile {
    pub header: Header,
    pub intents: Vec<VmIntent>,
    pub receipts: Vec<VmReceipt>,
}

impl VmJournalFile {
    /// An empty journal.
    #[must_use]
    pub fn new() -> VmJournalFile {
        VmJournalFile { header: Header::plain(RecordKind::File, JOURNAL_VERSION), intents: Vec::new(), receipts: Vec::new() }
    }

    /// The monthly price of everything that may exist and be billed, in one currency.
    #[must_use]
    pub fn committed(&self, currency: &str) -> Money {
        let micros: u64 = self.intents.iter().filter(|i| i.state.bills() && i.currency == currency).map(|i| i.price.micros()).fold(0u64, u64::saturating_add);
        Money::parse(&format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000)).unwrap_or(Money::from_units(0))
    }

    /// The orders that have a server, newest last: what the Servers page lists.
    #[must_use]
    pub fn servers(&self) -> Vec<&VmIntent> {
        self.intents.iter().filter(|i| i.server_id.is_some() && i.state.bills()).collect()
    }
}

impl Default for VmJournalFile {
    fn default() -> VmJournalFile {
        VmJournalFile::new()
    }
}

/// The journal: reads and writes the file, one change at a time. The bytes live in a
/// [`JournalStore`]: a file in the app, a map in a test.
pub struct VmJournal<'a> {
    store: &'a dyn JournalStore,
    /// Held from the reading of the file to its writing: two workers of the window share one journal.
    lock: Option<&'a Mutex<()>>,
}

impl<'a> VmJournal<'a> {
    /// A journal over `store`.
    #[must_use]
    pub fn new(store: &'a dyn JournalStore) -> VmJournal<'a> {
        VmJournal { store, lock: None }
    }

    /// The same for a journal that several workers change: each change holds `lock`.
    #[must_use]
    pub fn with_lock(self, lock: &'a Mutex<()>) -> VmJournal<'a> {
        VmJournal { lock: Some(lock), ..self }
    }

    fn hold(&self) -> Option<MutexGuard<'a, ()>> {
        self.lock.map(|lock| lock.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The journal as saved. An empty store is an empty journal. A file that cannot be read is an
    /// ERROR, never an empty journal: an empty one would allow a blind second server.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-journal-unreadable`, or the header is not a journal of this version.
    pub fn read(&self) -> Outcome<VmJournalFile> {
        let unreadable = || Words::new("azworkspace-vm-journal-unreadable");
        let loaded = self.store.load().map_err(|_| unreadable())?;
        let Some(bytes) = loaded else { return Ok(VmJournalFile::new()) };
        let file: VmJournalFile = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
        file.header.accepted(RecordKind::File, JOURNAL_VERSION, &[SUITE_PLAIN]).map_err(|_| unreadable())?;
        Ok(file)
    }

    fn write(&self, file: &mut VmJournalFile) -> Outcome<()> {
        while file.intents.len() > MAX_JOURNAL_ORDERS {
            match file.intents.iter().position(|i| !i.state.bills()) {
                Some(at) => {
                    file.intents.remove(at);
                }
                None => break,
            }
        }
        let bytes = serde_json::to_vec_pretty(file).map_err(|_| Words::new("azworkspace-vm-journal-write"))?;
        self.store.save(&bytes).map_err(|_| Words::new("azworkspace-vm-journal-write"))
    }

    /// Writes an intent in state `Sent`. Returns its number.
    ///
    /// # Errors
    ///
    /// The journal cannot be read or saved: nothing may be ordered then.
    fn begin(&self, request: &CreateRequest, host_key: Option<&str>, provider: ProviderId, price: Money, currency: &str, now: i64) -> Outcome<u64> {
        let _held = self.hold();
        let mut file = self.read()?;
        let seq = file.intents.iter().map(|i| i.seq).max().unwrap_or(0) + 1;
        file.intents.push(VmIntent {
            seq,
            provider,
            name: request.name.clone(),
            region: request.region.clone(),
            size: request.size.clone(),
            image: request.image,
            price,
            currency: currency.to_string(),
            at: now,
            state: VmState::Sent,
            server_id: None,
            key_id: None,
            ipv4: None,
            ipv6: None,
            rdns: RdnsState::Open,
            host_key: host_key.map(str::to_string),
            delete_lost: false,
        });
        self.write(&mut file)?;
        Ok(seq)
    }

    /// Changes intent `seq` with `change`, and saves.
    ///
    /// # Errors
    ///
    /// The journal cannot be read or saved, or has no such order (`azworkspace-vm-journal-unreadable`).
    fn change(&self, seq: u64, change: impl FnOnce(&mut VmIntent)) -> Outcome<VmIntent> {
        let _held = self.hold();
        let mut file = self.read()?;
        let Some(intent) = file.intents.iter_mut().find(|i| i.seq == seq) else {
            return Err(Words::new("azworkspace-vm-journal-unreadable"));
        };
        change(intent);
        let after = intent.clone();
        self.write(&mut file)?;
        Ok(after)
    }

    /// The same for what a look at the provider found: an order that the person is ending, or has ended, stays as it is. `None` then.
    fn seen(&self, seq: u64, change: impl FnOnce(&mut VmIntent)) -> Outcome<Option<VmIntent>> {
        let after = self.change(seq, |i| {
            if !i.state.ending() {
                change(i);
            }
        })?;
        Ok((!after.state.ending()).then_some(after))
    }

    /// The person looked at the account and the server is gone there: the order is closed. Whether there was such an order.
    ///
    /// # Errors
    ///
    /// The journal cannot be read or saved.
    pub fn gone(&self, seq: u64) -> Outcome<bool> {
        let mut closed = false;
        self.change(seq, |i| {
            if i.server_id.is_some() && i.state.bills() {
                i.state = VmState::Deleted;
                closed = true;
            }
        })?;
        Ok(closed)
    }

    /// The order `seq`.
    ///
    /// # Errors
    ///
    /// The journal cannot be read or has no such order.
    pub fn intent(&self, seq: u64) -> Outcome<VmIntent> {
        self.read()?.intents.into_iter().find(|i| i.seq == seq).ok_or_else(|| Words::new("azworkspace-vm-journal-unreadable"))
    }

    /// The server is up: the state and the receipt, in one save.
    fn finish(&self, seq: u64, view: &ServerView, now: i64) -> Outcome<Option<VmReceipt>> {
        let _held = self.hold();
        let mut file = self.read()?;
        let Some(intent) = file.intents.iter_mut().find(|i| i.seq == seq) else {
            return Err(Words::new("azworkspace-vm-journal-unreadable"));
        };
        if intent.state.ending() {
            return Ok(None);
        }
        intent.state = VmState::Ready;
        intent.server_id = Some(view.id.clone());
        intent.ipv4 = view.ipv4.map(|a| a.to_string());
        intent.ipv6 = view.ipv6.map(|a| a.to_string());
        let receipt = VmReceipt {
            intent: seq,
            provider: intent.provider,
            server_id: view.id.clone(),
            name: intent.name.clone(),
            region: intent.region.clone(),
            size: intent.size.clone(),
            ipv4: intent.ipv4.clone().unwrap_or_default(),
            ipv6: intent.ipv6.clone(),
            monthly: intent.price,
            currency: intent.currency.clone(),
            ready_at: now,
        };
        if !file.receipts.iter().any(|r| r.intent == seq) {
            file.receipts.push(receipt.clone());
        }
        self.write(&mut file)?;
        Ok(Some(receipt))
    }

    /// The user looked at the provider's account and the server is not there: the open orders are
    /// closed, so that a new order is possible (it still needs its own confirmation).
    ///
    /// # Errors
    ///
    /// The journal cannot be read or saved.
    pub fn dismiss(&self, seq: u64) -> Outcome<bool> {
        let _held = self.hold();
        let mut file = self.read()?;
        let mut closed = false;
        for intent in file.intents.iter_mut().filter(|i| i.seq == seq && i.state.open() && i.server_id.is_none()) {
            intent.state = VmState::Dismissed;
            closed = true;
        }
        self.write(&mut file)?;
        Ok(closed)
    }
}

/// What placing an order came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placed {
    /// The provider took the order: the server exists and costs money. [`Orderer::follow`] waits
    /// for it. The number is the order's.
    Accepted(u64),
    /// The price changed since the order. Nothing was made. Show the new offer and ask again.
    PriceChanged(Box<Offer>),
    /// The size cannot be had any more. Nothing was made.
    NotAvailable(Words),
    /// Nothing was sent: a cap, an open order, a journal that cannot be written, a key that is no
    /// key, a list that could not be read. The words say why.
    Refused(Words),
    /// The provider said no to the call. Nothing was made.
    Failed(Words),
    /// The call was sent and no answer is known. The app does NOT send it again. It looks
    /// ([`Orderer::recover`]) and says "We do not know yet".
    Unknown(Words),
}

/// What the waiting for a server came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Followed {
    /// The person ends the server, or has ended it: the waiting is over.
    Ended,
    /// The server is up and has an address. The receipt is saved. `ssh_up` is whether the SSH
    /// port already answers (when not, the install tries again by itself).
    Ready { receipt: Box<VmReceipt>, ssh_up: bool },
    /// The provider says the server went wrong. The order stays open; the user can delete the
    /// server.
    NeedsYou(Words),
    /// Fifteen minutes passed. The order stays open; every start looks again.
    TimedOut(Words),
    /// The provider could not be asked three times in a row.
    Unreachable(Words),
    /// The provider knows no such server any more.
    Gone(Words),
}

/// What looking at an open order found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Looked {
    /// The server is there. The order is `Pending` with its id: [`Orderer::follow`] goes on.
    Found(ServerView),
    /// The provider knows no server of this name, and cannot say it never happened: "We do not
    /// know yet if this went through. Look at your account."
    DoNotKnow(Words),
    /// The provider could not be asked. The order stays as it was.
    Unreachable(Words),
}

/// The caps and the provider: what places an order.
pub struct Orderer<'a> {
    provider: &'a dyn VmProvider,
    settings: OrderSettings,
}

/// Six hexadecimal digits from the system's random numbers.
fn random_hex() -> Outcome<String> {
    let mut bytes = [0u8; 3];
    getrandom::getrandom(&mut bytes).map_err(|_| Words::new("azworkspace-vm-random-failed"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl<'a> Orderer<'a> {
    /// An orderer for `provider`, with the caps of `settings` after their limits were applied.
    #[must_use]
    pub fn new(provider: &'a dyn VmProvider, settings: OrderSettings) -> Orderer<'a> {
        let (settings, _) = settings.clamped();
        Orderer { provider, settings }
    }

    /// The settings in force.
    #[must_use]
    pub fn settings(&self) -> &OrderSettings {
        &self.settings
    }

    /// The cap that stops this offer, as words, or `None`.
    fn over_cap(&self, offer: &Offer, file: &VmJournalFile) -> Option<Words> {
        let currency = &offer.price.currency;
        let Some(cap) = self.settings.cap_for(currency) else {
            return Some(Words::new("azworkspace-vm-cap-none").arg("currency", currency));
        };
        if offer.price.monthly > cap.per_server {
            return Some(Words::new("azworkspace-vm-over-cap").arg("price", offer.price.monthly).arg("currency", currency).arg("cap", cap.per_server));
        }
        let committed = file.committed(currency);
        let total = committed.micros().saturating_add(offer.price.monthly.micros());
        if total > cap.total.micros() {
            return Some(Words::new("azworkspace-vm-over-total").arg("committed", committed).arg("price", offer.price.monthly).arg("currency", currency).arg("cap", cap.total));
        }
        None
    }

    /// Orders the server of a confirmed order. See the rules at the top of this module. The call
    /// is made at most once, and whatever happens no second call is made by this function.
    #[must_use]
    pub fn place(&self, confirmed: Confirmed, ssh_public_key: &str, journal: &VmJournal<'_>, now: i64) -> Placed {
        let order = confirmed.order;
        let offer = &order.offer;
        let file = match journal.read() {
            Ok(file) => file,
            Err(words) => return Placed::Refused(words),
        };
        if let Some(open) = file.intents.iter().find(|i| i.state.open()) {
            return Placed::Refused(Words::new("azworkspace-vm-order-open").arg("name", &open.name).arg("provider", open.provider.display()));
        }
        if let Some(words) = self.over_cap(offer, &file) {
            return Placed::Refused(words);
        }
        let key = ssh_public_key.trim();
        if key.contains(['\n', '\r']) || key.len() > 2048 || ssh_keys::blob_of_line(key).is_err() {
            return Placed::Refused(Words::new("azworkspace-vm-key-bad"));
        }
        // the price and the stock, asked again just before the call
        let list = match self.provider.catalog() {
            Ok(list) => list,
            Err(words) => return Placed::Refused(words),
        };
        let wanted: OfferKey = offer.key();
        let Some(fresh) = list.into_iter().find(|o| o.key() == wanted) else {
            return Placed::NotAvailable(Words::new("azworkspace-vm-order-gone").arg("provider", offer.provider.display()).arg("place", &offer.region.city));
        };
        if fresh.stock == Stock::OutOfStock {
            return Placed::NotAvailable(Words::new("azworkspace-vm-order-out-of-stock").arg("provider", fresh.provider.display()).arg("place", &fresh.region.city));
        }
        if fresh.price.currency != offer.price.currency || fresh.price.monthly != offer.price.monthly {
            return Placed::PriceChanged(Box::new(fresh));
        }
        let name = match random_hex() {
            Ok(hex) => format!("{NAME_PREFIX}{hex}"),
            Err(words) => return Placed::Refused(words),
        };
        // the host key of the server, made here and sent with the order; its public half goes into
        // the journal before the call
        let seed = if self.provider.takes_user_data() {
            match super::cloud_init::host_key_seed() {
                Ok(seed) => Some(seed),
                Err(words) => return Placed::Refused(words),
            }
        } else {
            None
        };
        let request = CreateRequest {
            name,
            region: offer.region.id.clone(),
            size: offer.size.id.clone(),
            image: order.image,
            ssh_public_key: key.to_string(),
            user_data: seed.as_ref().map(|s| s.user_data().clone()),
        };
        // the intent first: when it cannot be saved, nothing is sent
        let seq = match journal.begin(&request, seed.as_ref().map(super::cloud_init::HostKeySeed::public_line), offer.provider, offer.price.monthly, &offer.price.currency, now) {
            Ok(seq) => seq,
            Err(words) => return Placed::Refused(words),
        };
        match self.provider.create(&request) {
            Created::Accepted { server, key_id } => {
                // when this save fails the order stays `Sent` and the server is found again by its name
                let _ = journal.change(seq, |intent| {
                    intent.state = VmState::Pending;
                    intent.server_id = Some(server.id.clone());
                    intent.key_id = key_id.clone();
                    intent.ipv4 = server.ipv4.map(|a| a.to_string());
                    intent.ipv6 = server.ipv6.map(|a| a.to_string());
                });
                Placed::Accepted(seq)
            }
            Created::Refused(words) => {
                let _ = journal.change(seq, |intent| intent.state = VmState::Failed);
                Placed::Failed(words)
            }
            Created::Unknown(words) => {
                let _ = journal.change(seq, |intent| intent.state = VmState::Unknown);
                Placed::Unknown(words)
            }
        }
    }

    /// The server of an intent as the provider shows it now: by its id, or by its name while the
    /// id is not known.
    fn look(&self, intent: &VmIntent) -> Outcome<Option<ServerView>> {
        match &intent.server_id {
            Some(id) => self.provider.view(id),
            None => self.provider.find(&intent.name),
        }
    }

    /// Waits for the server of order `seq`: asks every [`POLL_EVERY_SECS`] seconds for at most
    /// [`POLL_FOR_SECS`], writes the id and the address into the journal, and when the server is up
    /// waits for its SSH port for at most [`SSH_WAIT_SECS`]. It sends only reading calls. With a
    /// `mail_host` it then sets the reverse name of the address. Call it from a worker thread.
    pub fn follow(&self, seq: u64, journal: &VmJournal<'_>, pace: &dyn Pace, reach: &dyn Reach, mail_host: Option<&str>) -> Followed {
        let rounds = POLL_FOR_SECS / POLL_EVERY_SECS;
        let mut misses = 0;
        for round in 0..=rounds {
            let intent = match journal.intent(seq) {
                Ok(intent) => intent,
                Err(words) => return Followed::Unreachable(words),
            };
            if intent.state.ending() {
                return Followed::Ended;
            }
            match self.look(&intent) {
                Err(words) => {
                    misses += 1;
                    if misses >= MAX_MISSES {
                        return Followed::Unreachable(words);
                    }
                }
                Ok(None) if intent.server_id.is_some() => {
                    return Followed::Gone(Words::new("azworkspace-vm-gone").arg("name", &intent.name).arg("provider", intent.provider.display()));
                }
                Ok(None) => misses = 0,
                Ok(Some(view)) => {
                    misses = 0;
                    let seen = journal.seen(seq, |i| {
                        i.state = if i.state == VmState::Ready { VmState::Ready } else { VmState::Pending };
                        i.server_id = Some(view.id.clone());
                        i.ipv4 = view.ipv4.map(|a| a.to_string());
                        i.ipv6 = view.ipv6.map(|a| a.to_string());
                    });
                    match seen {
                        Ok(Some(_)) => {}
                        Ok(None) => return Followed::Ended,
                        Err(words) => return Followed::Unreachable(words),
                    }
                    match &view.state {
                        ServerState::Broken(why) => {
                            return Followed::NeedsYou(Words::new("azworkspace-vm-broken").arg("name", &intent.name).arg("provider", intent.provider.display()).arg("why", why));
                        }
                        _ if view.is_ready() => return self.finish(seq, &view, journal, pace, reach, mail_host),
                        _ => {}
                    }
                }
            }
            if round < rounds {
                pace.sleep(POLL_EVERY_SECS);
            }
        }
        Followed::TimedOut(Words::new("azworkspace-vm-poll-timeout").arg("minutes", POLL_FOR_SECS / 60))
    }

    /// The server is up: wait for SSH, save the receipt, set the reverse name.
    fn finish(&self, seq: u64, view: &ServerView, journal: &VmJournal<'_>, pace: &dyn Pace, reach: &dyn Reach, mail_host: Option<&str>) -> Followed {
        let mut ssh_up = false;
        if let Some(address) = view.ipv4 {
            let host = address.to_string();
            let tries = SSH_WAIT_SECS / POLL_EVERY_SECS;
            for round in 0..=tries {
                if reach.can_connect(&host, SSH_PORT) {
                    ssh_up = true;
                    break;
                }
                if round < tries {
                    pace.sleep(POLL_EVERY_SECS);
                }
            }
        }
        let receipt = match journal.finish(seq, view, pace.now()) {
            Ok(Some(receipt)) => receipt,
            Ok(None) => return Followed::Ended,
            Err(words) => return Followed::Unreachable(words),
        };
        if let Some(name) = mail_host {
            let _ = self.set_reverse(seq, name, journal);
        }
        Followed::Ready { receipt: Box::new(receipt), ssh_up }
    }

    /// Sets the reverse name of the server of order `seq` to `name` where the provider's interface
    /// allows it, and saves what came of it. A provider with no call for it is [`RdnsState::Manual`]:
    /// the check list shows the one-line fix. A provider that wants the address record first is
    /// [`RdnsState::NeedsForwardRecord`]: the app tries again when the lines are written.
    ///
    /// # Errors
    ///
    /// The journal cannot be read or saved, or the order has no server.
    pub fn set_reverse(&self, seq: u64, name: &str, journal: &VmJournal<'_>) -> Outcome<RdnsState> {
        let intent = journal.intent(seq)?;
        let (Some(id), Some(address)) = (intent.server_id.clone(), intent.ipv4.as_deref().and_then(|a| a.parse().ok())) else {
            return Err(Words::new("azworkspace-vm-rdns-no-server"));
        };
        let view = ServerView { id, name: intent.name.clone(), state: ServerState::Running, ipv4: Some(address), ipv6: None };
        let state = match self.provider.set_rdns(&view, name) {
            Ok(super::model::Rdns::Set) => RdnsState::Set(name.to_string()),
            Ok(super::model::Rdns::NeedsForwardRecord) => RdnsState::NeedsForwardRecord,
            Ok(super::model::Rdns::NotByApi) => RdnsState::Manual,
            Err(words) => RdnsState::Refused(crate::limits::cap_text(&words.to_string(), 120, "azworkspace-limit-name").0),
        };
        journal.change(seq, |i| i.rdns = state.clone())?;
        Ok(state)
    }

    /// Looks at every open order of the journal (after a crash, at every start) and writes what
    /// it finds. It only asks: it never orders. An order whose server the provider does not know
    /// stays open: the answer is [`Looked::DoNotKnow`], and only the user can close it
    /// ([`VmJournal::dismiss`]) after looking at the provider's account.
    pub fn recover(&self, journal: &VmJournal<'_>) -> Vec<(VmIntent, Looked)> {
        let Ok(file) = journal.read() else { return Vec::new() };
        let mut out = Vec::new();
        for intent in file.intents.iter().filter(|i| i.state.open() && i.provider == self.provider.id()) {
            let looked = match self.look(intent) {
                Err(words) => Looked::Unreachable(words),
                Ok(Some(view)) => {
                    let _ = journal.seen(intent.seq, |i| {
                        i.state = VmState::Pending;
                        i.server_id = Some(view.id.clone());
                        i.ipv4 = view.ipv4.map(|a| a.to_string());
                        i.ipv6 = view.ipv6.map(|a| a.to_string());
                    });
                    Looked::Found(view)
                }
                Ok(None) => {
                    let _ = journal.seen(intent.seq, |i| i.state = VmState::Unknown);
                    Looked::DoNotKnow(Words::new("azworkspace-vm-unknown").arg("name", &intent.name).arg("provider", intent.provider.display()))
                }
            };
            out.push((intent.clone(), looked));
        }
        out
    }
}

/// What the confirmation screen of a delete shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownDelete {
    pub provider: String,
    pub name: String,
    /// The IPv4 address, or empty while it is not known.
    pub address: String,
}

/// A delete: this server of the journal. It is not a deletion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteOrder {
    intent: VmIntent,
}

impl DeleteOrder {
    /// A delete of the server of `intent`.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-delete-no-server` when the order has no server, or it is deleted already.
    pub fn from_intent(intent: &VmIntent) -> Outcome<DeleteOrder> {
        let deletable = intent.server_id.is_some() && matches!(intent.state, VmState::Pending | VmState::Ready | VmState::Unknown | VmState::Deleting);
        if !deletable {
            return Err(Words::new("azworkspace-vm-delete-no-server").arg("name", &intent.name));
        }
        Ok(DeleteOrder { intent: intent.clone() })
    }

    /// What the confirmation screen shows.
    #[must_use]
    pub fn shown(&self) -> ShownDelete {
        ShownDelete { provider: self.intent.provider.display().to_string(), name: self.intent.name.clone(), address: self.intent.ipv4.clone().unwrap_or_default() }
    }

    /// The sentence of the confirmation screen.
    #[must_use]
    pub fn confirm_words(&self) -> Words {
        let shown = self.shown();
        Words::new("azworkspace-vm-delete-confirm").arg("name", &shown.name).arg("provider", &shown.provider).arg("address", &shown.address)
    }
}

/// A delete the user confirmed, with the provider, the name and the address on the screen.
#[derive(Debug, PartialEq, Eq)]
pub struct ConfirmedDelete {
    order: DeleteOrder,
}

impl ConfirmedDelete {
    /// The user pressed the button of the delete screen, which showed `shown`.
    ///
    /// # Errors
    ///
    /// `azworkspace-vm-end-mismatch`.
    pub fn press(order: &DeleteOrder, shown: &ShownDelete) -> Outcome<ConfirmedDelete> {
        if *shown != order.shown() {
            return Err(Words::new("azworkspace-vm-end-mismatch").arg("name", &order.intent.name));
        }
        Ok(ConfirmedDelete { order: order.clone() })
    }
}

/// What a delete came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Deletion {
    /// The server is gone.
    Deleted,
    /// The provider knows no such server with this token, and nothing says that an earlier delete did it: a token of another project or
    /// account gives the same answer. The order stays as it was, and the person looks at the account.
    NotKnown(Words),
    /// Nothing was sent: the order is not in the journal, or the journal cannot be saved.
    Refused(Words),
    /// The provider said no. The order is `Deleting`; the user may try again.
    Failed(Words),
}

/// Whether the provider answered that it did nothing. Every other failure may be an answer that was lost.
fn refused_for_sure(words: &Words) -> bool {
    ["token", "permission", "account-step", "quota", "rate", "invalid", "duplicate", "unavailable"].iter().any(|kind| words.key == format!("azworkspace-vm-err-{kind}"))
}

impl Orderer<'_> {
    /// Deletes the server of a confirmed delete, and the key the app registered for it. Only a
    /// server of the journal can be deleted: one this app made. The state `Deleting` is written
    /// before the call. A server the provider does not know counts as deleted only when the
    /// answer of the delete before was lost.
    #[must_use]
    pub fn delete(&self, confirmed: ConfirmedDelete, journal: &VmJournal<'_>) -> Deletion {
        let wanted = confirmed.order.intent;
        let file = match journal.read() {
            Ok(file) => file,
            Err(words) => return Deletion::Refused(words),
        };
        let ours = file.intents.iter().find(|i| i.seq == wanted.seq && i.name == wanted.name && i.server_id == wanted.server_id && i.provider == self.provider.id());
        let Some(ours) = ours else {
            return Deletion::Refused(Words::new("azworkspace-vm-delete-not-ours").arg("name", &wanted.name));
        };
        let Some(id) = ours.server_id.clone() else {
            return Deletion::Refused(Words::new("azworkspace-vm-delete-no-server").arg("name", &ours.name));
        };
        if ours.state == VmState::Deleted {
            return Deletion::Deleted;
        }
        let (key_id, before, lost) = (ours.key_id.clone(), ours.state, ours.delete_lost);
        // what is written now holds when the answer never comes
        if let Err(words) = journal.change(ours.seq, |i| {
            i.state = VmState::Deleting;
            i.delete_lost = true;
        }) {
            return Deletion::Refused(words);
        }
        match self.provider.delete(&id, key_id.as_deref()) {
            Ok(answer) if answer == Deleted::Done || lost => {
                // a journal that cannot be saved says `Deleting` with a lost answer: the next try finds the server gone and closes the order
                let _ = journal.change(wanted.seq, |i| i.state = VmState::Deleted);
                Deletion::Deleted
            }
            Ok(_) => {
                let _ = journal.change(wanted.seq, |i| (i.state, i.delete_lost) = (before, false));
                Deletion::NotKnown(Words::new("azworkspace-vm-end-not-known").arg("name", &ours.name).arg("provider", ours.provider.display()))
            }
            Err(words) => {
                if refused_for_sure(&words) {
                    let _ = journal.change(wanted.seq, |i| i.delete_lost = false);
                }
                Deletion::Failed(words)
            }
        }
    }
}

impl fmt::Debug for Orderer<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Orderer").field("provider", &self.provider.id()).field("settings", &self.settings).finish()
    }
}

#[cfg(test)]
#[path = "order_test.rs"]
mod order_test;
