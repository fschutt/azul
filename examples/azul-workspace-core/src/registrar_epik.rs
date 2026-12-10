//! Epik as a registrar: look for a name, and buy it with the user's own Epik account and key. This
//! is the second place where the app can spend money, and it answers to the same rules as the
//! Cloudflare Registrar ([`crate::registrar`]): one confirmation buys one name for one year, the
//! call is made once and never again, the intent is in the journal before the call, a cap per
//! purchase and per day, a receipt that is saved, and a look (never a second call) after a crash.
//! The journal, the caps, the order and the receipt are the types of that module.
//!
//! Written from the public OpenAPI text of the v2 API (`usersapiv2.epik.com/v2/openapi.json`,
//! read 2026-12-09):
//!
//! - `GET /domains/check?DOMAINS=a.com,b.com` answers `data.<name>`: `supported`, `available`
//!   (1 or 0), `available_reason`, `premium`, `price`, `renewal_price`. Each name counts against
//!   the quota of the key.
//! - `POST /domains/{DOMAIN}/create` takes `PERIOD` (years) and charges the BALANCE of the Epik
//!   account (the user's own money, which the user put there at Epik); it queues the registration.
//!   A balance that is too low is refused ("Error API - Payment error"). Premium names cannot be
//!   registered through the API.
//! - `GET /users/balance` answers `balance.in-store`, a text with two decimals.
//! - `GET /domains/{DOMAIN}/info` answers the registration and the expiration date of a domain of
//!   the account; for another domain it answers `400`, code 3 ("You are not owner of this domain").
//!
//! The app takes no payment. It asks the balance before it buys, and when the balance is too low
//! it says so and buys nothing: the user adds money at Epik.
//!
//! Where the real service may differ: the prices have no currency in the answer; the app takes
//! them to be US dollars, as Epik's own page shows them. The dates have no format in the text; the
//! app reads `2027-12-09 10:00:00` as well as the ISO form. How long the queue takes is not said:
//! the app asks for up to ten minutes (the poll of the Cloudflare Registrar), then looks again at
//! every start.

use azul_storage::transport::{HttpReply, Method};
use serde_json::{json, Value};

use crate::{
    providers::{number_of, Link, ProviderId, SavedKey, Site},
    registrar::{cap_refusal, record_success_of, registrable_name, settle_state, Buy, BuySettings, Confirmed, Followed, Intent, IntentState, Journal, Looked, Money, Price, Quote, RegState, Registration, Verdict, MAX_CHECK_NAMES, PERIOD_YEARS, POLL_EVERY_SECS, POLL_FOR_SECS},
    stalwart_plan::Secret,
    timing::Pace,
    words::{Outcome, Words},
};

/// The currency of Epik's prices. The answer names none.
pub const EPIK_CURRENCY: &str = "USD";

/// The Epik words for what the shared rules of the Registrar say in the words of Cloudflare.
fn epik_words(words: Words) -> Words {
    match words.key.as_str() {
        "azworkspace-reg-currency" => Words::new("azworkspace-epik-currency").arg("currency", words.get("currency").unwrap_or_default()).arg("cap_currency", words.get("cap_currency").unwrap_or_default()),
        "azworkspace-reg-pending" => Words::new("azworkspace-epik-pending").arg("name", words.get("name").unwrap_or_default()),
        _ => words,
    }
}

/// The words of a verdict that Epik shows (the ones that name Cloudflare are not used).
#[must_use]
pub fn verdict_words(verdict: &Verdict) -> Words {
    match verdict {
        Verdict::NotSupported | Verdict::NotViaApi => Words::new("azworkspace-epik-verdict-no"),
        other => other.words(),
    }
}

/// The words of a state of a registration at Epik.
#[must_use]
pub fn state_words(state: &RegState, name: &str) -> Words {
    match state {
        RegState::InProgress => Words::new("azworkspace-epik-state-progress").arg("name", name),
        RegState::Failed { message, .. } => Words::new("azworkspace-epik-state-failed").arg("name", name).arg("message", message),
        RegState::ActionRequired | RegState::Blocked | RegState::NotFound => Words::new("azworkspace-epik-state-unknown").arg("name", name),
        RegState::Succeeded(_) => state.words(name),
    }
}

/// What the user is told at the confirmation, word for word.
#[must_use]
pub fn confirm_words(price: &Price) -> Words {
    Words::new("azworkspace-epik-confirm").arg("price", price.registration).arg("currency", &price.currency)
}

/// A date as the registrar module reads it: `2027-12-09T10:00:00Z`.
fn iso(text: &str) -> Option<String> {
    let text = text.trim();
    if text.len() < 10 || !text.is_char_boundary(10) {
        return None;
    }
    let (date, rest) = text.split_at(10);
    let time = rest.trim_start_matches(['T', ' ']);
    if date.matches('-').count() != 2 {
        return None;
    }
    if time.is_empty() {
        return Some(format!("{date}T00:00:00Z"));
    }
    let clean: String = time.chars().take(8).collect();
    Some(format!("{date}T{clean}Z"))
}

/// The registrar of one Epik account.
pub struct EpikRegistrar<'a> {
    link: Link<'a>,
    key: Secret,
    settings: BuySettings,
}

impl<'a> EpikRegistrar<'a> {
    /// The registrar behind `link` (a link to Epik) with the key in `saved` and the caps in `settings`.
    ///
    /// # Errors
    ///
    /// The saved key has no `api_key`.
    pub fn new(link: Link<'a>, saved: &SavedKey, settings: BuySettings) -> Outcome<EpikRegistrar<'a>> {
        let (settings, _) = settings.clamped();
        Ok(EpikRegistrar { link, key: saved.secret("api_key")?, settings })
    }

    /// The settings in force, after their limits were applied.
    #[must_use]
    pub fn settings(&self) -> &BuySettings {
        &self.settings
    }

    fn headers(&self) -> [(&'static str, String); 1] {
        [("Authorization", format!("Bearer {}", self.key.expose()))]
    }

    fn get(&self, path: &str, query: &[(&str, String)]) -> Outcome<HttpReply> {
        self.link.send(Method::Get, path, query, &self.headers(), None)
    }

    fn unreadable() -> Words {
        Words::new("azworkspace-epik-answer-unreadable")
    }

    /// The good JSON of a reply, or the words of why not.
    fn read(&self, reply: &HttpReply) -> Outcome<Value> {
        self.link.expect(reply, &crate::provider_epik::EPIK_RULES)
    }

    /// Asks for the price and the state of up to [`MAX_CHECK_NAMES`] names. It buys nothing.
    ///
    /// # Errors
    ///
    /// A name that is no domain name, too many names, the key is refused, or Epik cannot be reached.
    pub fn check(&self, names: &[String]) -> Outcome<Vec<Quote>> {
        let mut asked: Vec<String> = Vec::new();
        for name in names {
            let clean = registrable_name(name, self.link.limits())?;
            if !asked.contains(&clean) {
                asked.push(clean);
            }
        }
        if asked.is_empty() {
            return Ok(Vec::new());
        }
        if asked.len() > MAX_CHECK_NAMES {
            return Err(Words::new("azworkspace-reg-too-many").arg("max", MAX_CHECK_NAMES));
        }
        let reply = self.get("/domains/check", &[("DOMAINS", asked.join(","))])?;
        let value = self.read(&reply)?;
        let data = value.get("data").and_then(Value::as_object).ok_or_else(Self::unreadable)?;
        Ok(asked
            .iter()
            .map(|name| match data.get(name) {
                Some(item) => quote_of(name, item),
                // a name the answer left out is "cannot tell", never "free"
                None => Quote { name: name.clone(), verdict: Verdict::Other("no answer".to_string()), price: None },
            })
            .collect())
    }

    /// The balance of the account, in dollars.
    ///
    /// # Errors
    ///
    /// The key is refused, Epik cannot be reached, or the answer is not a balance.
    pub fn balance(&self) -> Outcome<Money> {
        let reply = self.get("/users/balance", &[])?;
        let value = self.read(&reply)?;
        value
            .get("balance")
            .and_then(|b| b.get("in-store"))
            .and_then(|b| match b {
                Value::String(text) => Money::parse(text),
                Value::Number(number) => Money::parse(&number.to_string()),
                _ => None,
            })
            .ok_or_else(|| Words::new("azworkspace-epik-balance-unreadable"))
    }

    /// Buys the name of a confirmed order. The call is made at most once; whatever happens, no
    /// second call is made by this function, not even after a rate limit.
    #[must_use]
    pub fn buy(&self, confirmed: &Confirmed, journal: &Journal<'_>, now: i64) -> Buy {
        let order = confirmed.order();
        let name = order.name().to_string();
        if order.is_premium() {
            return Buy::Refused(Words::new("azworkspace-epik-premium-api").arg("name", &name));
        }
        let file = match journal.read() {
            Ok(file) => file,
            Err(words) => return Buy::Refused(words),
        };
        if file.receipts.iter().any(|r| r.name == name) {
            return Buy::Refused(Words::new("azworkspace-reg-already").arg("name", &name));
        }
        if file.intents.iter().any(|i| i.name == name && i.state.open()) {
            return Buy::Refused(Words::new("azworkspace-epik-pending").arg("name", &name));
        }
        if let Some(words) = cap_refusal(&self.settings, order, &file, now) {
            return Buy::Refused(epik_words(words));
        }
        // the price, asked again just before the call
        let fresh = match self.check(std::slice::from_ref(&name)) {
            Ok(mut quotes) => quotes.pop(),
            Err(words) => return Buy::Refused(words),
        };
        let Some(fresh) = fresh else { return Buy::NotAvailable(Verdict::Other("no answer".to_string())) };
        if fresh.verdict != Verdict::CanBuy {
            return Buy::NotAvailable(fresh.verdict);
        }
        let same_price = fresh.price.as_ref().is_some_and(|p| p.currency == order.price().currency && p.registration == order.price().registration);
        if !same_price {
            return Buy::PriceChanged(fresh);
        }
        // Epik charges the balance: when it is too low, nothing is sent and the user adds money at Epik
        match self.balance() {
            Ok(balance) if balance >= order.price().registration => {}
            Ok(balance) => {
                return Buy::Refused(Words::new("azworkspace-epik-balance-low").arg("name", &name).arg("balance", balance).arg("price", order.price().registration).arg("currency", EPIK_CURRENCY));
            }
            Err(words) => return Buy::Refused(words),
        }
        // the intent first: when it cannot be saved, nothing is sent
        let seq = match journal.begin(&name, order.price().registration, &order.price().currency, now) {
            Ok(seq) => seq,
            Err(words) => return Buy::Refused(words),
        };
        let body = json!({ "PERIOD": PERIOD_YEARS });
        let path = format!("/domains/{name}/create");
        let sent = match crate::providers::safe_segment(&name) {
            Ok(_) => self.link.send_once(Method::Post, &path, &[], &self.headers(), Some(&body)),
            Err(words) => Err(words),
        };
        let reply = match sent {
            Ok(reply) => reply,
            Err(words) if words.key == "azworkspace-prov-url-refused" || words.key == "azworkspace-prov-name-refused" => {
                // nothing left this computer
                let _ = journal.set_state(seq, IntentState::Failed);
                return Buy::Refused(words);
            }
            Err(_) => {
                let _ = journal.set_state(seq, IntentState::Unknown);
                return Buy::Unknown(Words::new("azworkspace-epik-unknown").arg("name", &name));
            }
        };
        self.after_create(&reply, &name, seq, journal, now)
    }

    /// What the answer to the create call means. Never sends the call again.
    fn after_create(&self, reply: &HttpReply, name: &str, seq: u64, journal: &Journal<'_>, now: i64) -> Buy {
        let unknown = |journal: &Journal<'_>| {
            let _ = journal.set_state(seq, IntentState::Unknown);
            Buy::Unknown(Words::new("azworkspace-epik-unknown").arg("name", name))
        };
        let refused = |journal: &Journal<'_>, words: Words| {
            let _ = journal.set_state(seq, IntentState::Failed);
            Buy::Failed(words)
        };
        if reply.status == 429 {
            // not done, and not tried again: the user looks again later
            return refused(journal, Words::new("azworkspace-prov-rate-limited").arg("provider", ProviderId::Epik.name()).arg("seconds", crate::providers::retry_after(reply)));
        }
        if matches!(reply.status, 401 | 403) {
            return refused(journal, Words::new("azworkspace-prov-key-denied").arg("provider", ProviderId::Epik.name()));
        }
        let body: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        if (400..500).contains(&reply.status) {
            // Epik refused the call: nothing was bought
            let text = self.link.redact(&(crate::provider_epik::EPIK_RULES.message)(&body));
            let (text, _) = crate::limits::cap_text(&text, 120, "azworkspace-limit-name");
            return refused(journal, Words::new("azworkspace-epik-refused").arg("name", name).arg("message", text));
        }
        if !(200..300).contains(&reply.status) || body.is_null() {
            return unknown(journal);
        }
        let item = body.get("data").and_then(|d| d.get(name));
        let total_ok = body.get("total").and_then(|t| t.get("success")).and_then(Value::as_bool);
        let paid = item.and_then(|i| i.get("paymentStatus")).and_then(Value::as_bool);
        match (total_ok, paid) {
            (Some(true), Some(true)) => {}
            (Some(false), _) | (_, Some(false)) => {
                let text = item.and_then(|i| i.get("message")).and_then(Value::as_str).or_else(|| body.get("total").and_then(|t| t.get("message")).and_then(Value::as_str)).unwrap_or("payment");
                let text = self.link.redact(text);
                let (text, _) = crate::limits::cap_text(&text, 120, "azworkspace-limit-name");
                return refused(journal, Words::new("azworkspace-epik-refused").arg("name", name).arg("message", text));
            }
            _ => return unknown(journal),
        }
        // paid and queued: look once; the rest is the poll
        match self.status(name) {
            Ok(RegState::Succeeded(registration)) => match journal.finish(seq, &registration, now) {
                Ok(receipt) => Buy::Registered(receipt),
                Err(_) => Buy::Waiting(RegState::Succeeded(registration)),
            },
            Ok(RegState::Failed { code, message }) => refused(journal, state_words(&RegState::Failed { code, message }, name)),
            _ => {
                let _ = journal.set_state(seq, IntentState::Pending);
                Buy::Waiting(RegState::InProgress)
            }
        }
    }

    /// The state of a registration, from the domain's info (`GET .../info`). `NotFound` when the
    /// account does not hold the name (yet).
    ///
    /// # Errors
    ///
    /// The name is no domain name, the key is refused, or Epik cannot be reached.
    pub fn status(&self, name: &str) -> Outcome<RegState> {
        let name = registrable_name(name, self.link.limits())?;
        let reply = self.get(&format!("/domains/{name}/info"), &[])?;
        if reply.status == 400 {
            let body: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
            let code = body.get("errors").and_then(Value::as_array).and_then(|e| e.first()).and_then(|e| e.get("code")).and_then(number_of);
            if code == Some(3) {
                return Ok(RegState::NotFound);
            }
        }
        let value = self.read(&reply)?;
        let data = value.get("data").ok_or_else(Self::unreadable)?;
        let created = data.get("registration_date").and_then(Value::as_str).and_then(iso);
        let expires = data.get("expiration_date").and_then(Value::as_str).and_then(iso);
        if created.is_none() && expires.is_none() {
            return Ok(RegState::InProgress);
        }
        Ok(RegState::Succeeded(Registration { name, created_at: created, expires_at: expires }))
    }

    /// One look of the polling, for a caller that has its own timer: asks the info of the domain
    /// once, writes what it means into the journal, and answers `Some` when the polling can stop
    /// and `None` while the name is still queued. It sends only a `GET`. It never sleeps and never
    /// buys.
    ///
    /// # Errors
    ///
    /// The name is no domain name, the key is refused, or Epik cannot be reached. The caller counts
    /// these and stops after three in a row, as [`EpikRegistrar::follow`] does.
    pub fn poll_once(&self, name: &str, journal: &Journal<'_>, now: i64) -> Outcome<Option<Followed>> {
        let state = self.status(name)?;
        Ok(settle_state(name, &state, journal, now))
    }

    /// Asks for the state of a purchase that Epik queued, every [`POLL_EVERY_SECS`] seconds for at
    /// most [`POLL_FOR_SECS`]. It sends only GET calls. Call it from a worker thread.
    pub fn follow(&self, name: &str, journal: &Journal<'_>, pace: &dyn Pace) -> Followed {
        let polls = POLL_FOR_SECS / POLL_EVERY_SECS;
        let mut misses = 0;
        for round in 0..=polls {
            match self.status(name) {
                Ok(state) => {
                    misses = 0;
                    match settle_state(name, &state, journal, pace.now()) {
                        Some(done) => return done,
                        None => {
                            if round < polls {
                                pace.sleep(POLL_EVERY_SECS);
                            }
                        }
                    }
                }
                Err(words) => {
                    misses += 1;
                    if misses >= 3 {
                        return Followed::Unreachable(words);
                    }
                    pace.sleep(POLL_EVERY_SECS);
                }
            }
        }
        Followed::TimedOut(Words::new("azworkspace-epik-poll-timeout").arg("name", name))
    }

    /// Looks at every open intent of the journal (after a crash, at every start) and writes what it
    /// finds. It only asks: it never buys. An intent whose name Epik does not show stays open: only
    /// the user can close it ([`Journal::dismiss`]) after looking at the Epik account.
    pub fn recover(&self, journal: &Journal<'_>, now: i64) -> Vec<(Intent, Looked)> {
        let Ok(file) = journal.read() else { return Vec::new() };
        let mut out = Vec::new();
        for intent in file.intents.iter().filter(|i| i.state.open()) {
            let looked = match self.status(&intent.name) {
                Err(words) => Looked::Unreachable(words),
                Ok(RegState::Succeeded(registration)) => record_success_of(journal, intent, &registration, now),
                Ok(RegState::NotFound) => {
                    let _ = journal.set_state(intent.seq, IntentState::Unknown);
                    Looked::DoNotKnow(Words::new("azworkspace-epik-unknown").arg("name", &intent.name))
                }
                Ok(other) => {
                    let _ = journal.set_state(intent.seq, IntentState::Pending);
                    Looked::Waiting(other)
                }
            };
            out.push((intent.clone(), looked));
        }
        out
    }
}

/// The key of Epik in a link, for the registrar: the same key as the DNS writer.
///
/// # Errors
///
/// The saved key has no `api_key`.
pub fn registrar<'a>(
    saved: &SavedKey,
    site: &Site,
    transport: &'a dyn azul_storage::transport::Transport,
    pace: &'a dyn Pace,
    limits: crate::limits::Limits,
    settings: BuySettings,
) -> Outcome<EpikRegistrar<'a>> {
    let secret = saved.secret("api_key")?;
    let link = Link::new(ProviderId::Epik, site, transport, pace, limits, &[&secret]);
    EpikRegistrar::new(link, saved, settings)
}

/// One name of the answer of a check.
fn quote_of(name: &str, item: &Value) -> Quote {
    let flag = |key: &str| item.get(key).and_then(number_of);
    let verdict_of = |verdict: Verdict| Quote { name: name.to_string(), verdict, price: None };
    if flag("supported") == Some(0) {
        return verdict_of(Verdict::NotSupported);
    }
    let money = |key: &str| match item.get(key) {
        Some(Value::String(text)) => Money::parse(text),
        Some(Value::Number(number)) => Money::parse(&number.to_string()),
        _ => None,
    };
    if flag("available") == Some(1) {
        let Some(registration) = money("price") else { return verdict_of(Verdict::Other("no price".to_string())) };
        let price = Some(Price { currency: EPIK_CURRENCY.to_string(), registration, renewal: money("renewal_price") });
        let verdict = if flag("premium") == Some(1) { Verdict::Premium } else { Verdict::CanBuy };
        return Quote { name: name.to_string(), verdict, price };
    }
    // not available: "in use" is the usual reason; any other is kept (cut) and shown as "cannot tell"
    let reason = item.get("available_reason").and_then(Value::as_str).unwrap_or_default().to_ascii_lowercase();
    if reason.is_empty() || reason.contains("use") || reason.contains("regist") || reason.contains("taken") {
        verdict_of(Verdict::Taken)
    } else {
        verdict_of(Verdict::Other(reason.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ' | '.')).take(40).collect()))
    }
}
