//! The Cloudflare Registrar API: look for a name, and buy it with the user's own account. This is
//! the one place where the app can spend money, so the rules are in the types and the tests.
//!
//! Written from the public documentation of the Registrar API (beta), `developers.cloudflare.com/registrar/registrar-api`:
//! `domain-check` (up to 20 names, prices as strings), `registrations` (`201` when it finished in
//! the wait window, `202` when it did not, or at once with `Prefer: respond-async`), and the status
//! poll with the states `in_progress`, `succeeded`, `failed`, `action_required` and `blocked`. The
//! test server in `azlin-workspace-testbeds` follows the same text and says where it guesses.
//!
//! **The rules (they are tests, not wishes):**
//!
//! 1. Nothing is bought without a [`Confirmed`] order. The only way to make one is
//!    [`Confirmed::press`], which takes what the screen showed ([`Shown`]: the exact name, price,
//!    currency and period) and refuses when it is not what the order says.
//! 2. One confirmation buys one name, for one year. There is no basket.
//! 3. The register call is sent ONCE. A lost answer, a timeout or a `5xx` is never retried. The
//!    intent is written to the journal (and saved) before the call; when that fails the call is
//!    not made. After a crash the app only looks ([`Registrar::recover`]) and says what it knows.
//!    A new try needs a new confirmation and a journal with no open intent for that name.
//! 4. Just before the call the price is asked again. A different price buys nothing
//!    ([`Buy::PriceChanged`]).
//! 5. A cap per purchase and a cap per 24 hours ([`BuySettings`]) are checked first. A price in
//!    another currency than the cap is refused, because it cannot be compared.
//! 6. A premium name is not sold unless the premium switch is on. The switch stays off until the
//!    field of the fee acknowledgement is checked against a live answer (the documentation names
//!    no key: see [`PREMIUM_ACK_KEY`]).
//! 7. The token is a [`Secret`](crate::stalwart_plan::Secret) of the client: it is in the
//!    `Authorization` header only. The receipt and the journal hold no secret.
//! 8. A receipt is saved: the name, the price, the date, the expiry. Cloudflare's API has no
//!    renewals, so [`expiry_line`] gives a yellow line 60 days before and a red one 14 days before.
//!
//! The journal and the receipts are one file under the header every record of the Workspace has
//! ([`crate::record`]). The file holds no secret, so its suite is the plain one.

use std::{
    fmt, fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

use azul_storage::transport::Method;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    checks::Level,
    cloudflare::{safe_id, Cloudflare},
    dns::normalize_name,
    limits::{cap_text, Limits},
    record::{Header, Kind as RecordKind, SUITE_PLAIN},
    timing::{unix_from_iso, Pace},
    words::{Outcome, Words},
};

/// Names in one `domain-check` call (the API takes 20).
pub const MAX_CHECK_NAMES: usize = 20;
/// The period of every purchase, in years. One confirmation buys one year.
pub const PERIOD_YEARS: u8 = 1;
/// The status is asked every this many seconds.
pub const POLL_EVERY_SECS: u64 = 5;
/// The status is asked for at most this long, in seconds (ten minutes).
pub const POLL_FOR_SECS: u64 = 600;
/// A yellow line this many days before a name expires.
pub const EXPIRY_YELLOW_DAYS: i64 = 60;
/// A red line this many days before a name expires.
pub const EXPIRY_RED_DAYS: i64 = 14;
/// The key of the fee acknowledgement of a premium name. NOT VERIFIED: the documentation says the
/// keys come from the extension discovery call and names none. It is sent only when the premium
/// switch is on.
pub static PREMIUM_ACK_KEY: &str = "premium_fee";
/// The journal keeps at most this many intents; the oldest finished ones go first.
pub const MAX_JOURNAL_INTENTS: usize = 500;
/// The most a cap may be set to, in whole units: nobody buys a name for more through this window.
pub const MAX_CAP_UNITS: u64 = 5000;
/// The layout of the journal file.
pub const JOURNAL_VERSION: u8 = 1;

/// An amount of money, in millionths of a unit. Prices are parsed from the strings the API sends
/// and are never a float.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Money {
    micros: u64,
}

/// The most a parsed amount may be, in whole units.
const MAX_WHOLE_UNITS: u64 = 1_000_000;

impl Money {
    /// `10.46` as an amount. `None` for a negative or empty text, an exponent, more than six
    /// decimals, or more than a million units.
    #[must_use]
    pub fn parse(text: &str) -> Option<Money> {
        let text = text.trim();
        let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
        if whole.is_empty() || whole.len() > 7 || fraction.len() > 6 {
            return None;
        }
        if !whole.bytes().all(|b| b.is_ascii_digit()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let whole: u64 = whole.parse().ok()?;
        if whole > MAX_WHOLE_UNITS || (whole == MAX_WHOLE_UNITS && fraction.bytes().any(|b| b != b'0')) {
            return None;
        }
        let mut fraction_micros = 0u64;
        let mut place = 100_000u64;
        for digit in fraction.bytes() {
            fraction_micros += u64::from(digit - b'0') * place;
            place /= 10;
        }
        Some(Money { micros: whole * 1_000_000 + fraction_micros })
    }

    /// A whole number of units.
    #[must_use]
    pub const fn from_units(units: u64) -> Money {
        Money { micros: units * 1_000_000 }
    }

    /// Millionths of a unit.
    #[must_use]
    pub const fn micros(self) -> u64 {
        self.micros
    }

    /// The sum, `None` when it would overflow.
    #[must_use]
    pub fn checked_add(self, other: Money) -> Option<Money> {
        self.micros.checked_add(other.micros).map(|micros| Money { micros })
    }
}

impl fmt::Display for Money {
    /// `10.46`: at least two decimals, more only when the amount has them.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let whole = self.micros / 1_000_000;
        let mut digits = format!("{:06}", self.micros % 1_000_000);
        while digits.len() > 2 && digits.ends_with('0') {
            digits.pop();
        }
        write!(f, "{whole}.{digits}")
    }
}

impl From<Money> for String {
    fn from(money: Money) -> String {
        money.to_string()
    }
}

impl TryFrom<String> for Money {
    type Error = String;

    fn try_from(text: String) -> Result<Money, String> {
        Money::parse(&text).ok_or_else(|| "not an amount".to_string())
    }
}

/// The caps and the switch of a purchase. The app keeps them in its settings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuySettings {
    /// The currency the caps are in. A quote in another currency is refused.
    pub currency: String,
    /// The most one purchase may cost.
    pub per_purchase: Money,
    /// The most that may be spent (or be open) in 24 hours.
    pub per_day: Money,
    /// Premium names may be bought (the fee acknowledgement is sent). Off.
    pub premium: bool,
}

impl Default for BuySettings {
    fn default() -> BuySettings {
        BuySettings { currency: "USD".to_string(), per_purchase: Money::from_units(50), per_day: Money::from_units(100), premium: false }
    }
}

impl BuySettings {
    /// The settings with every value inside its realistic range, and the words that say what was
    /// changed. A cap of zero or above [`MAX_CAP_UNITS`] is cut, the day cap is never below the
    /// purchase cap, the currency is three capital letters.
    #[must_use]
    pub fn clamped(mut self) -> (BuySettings, Vec<Words>) {
        let mut said = Vec::new();
        let low = Money::parse("1.00").unwrap_or(Money::from_units(1));
        let high = Money::from_units(MAX_CAP_UNITS);
        if self.per_purchase < low || self.per_purchase > high {
            let fixed = self.per_purchase.clamp(low, high);
            said.push(Words::new("azworkspace-reg-cap-changed").arg("was", self.per_purchase).arg("now", fixed));
            self.per_purchase = fixed;
        }
        if self.per_day < self.per_purchase || self.per_day > high {
            let fixed = self.per_day.clamp(self.per_purchase, high.max(self.per_purchase));
            said.push(Words::new("azworkspace-reg-cap-changed").arg("was", self.per_day).arg("now", fixed));
            self.per_day = fixed;
        }
        let currency = self.currency.trim().to_ascii_uppercase();
        if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
            said.push(Words::new("azworkspace-reg-cap-currency").arg("currency", &self.currency));
            self.currency = "USD".to_string();
        } else {
            self.currency = currency;
        }
        (self, said)
    }
}

/// What kind of price the name has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tier {
    Standard,
    Premium,
    Other(String),
}

/// The price of a name, as `domain-check` says it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Price {
    /// Three capital letters (`USD`).
    pub currency: String,
    /// What the first period costs.
    pub registration: Money,
    /// What a renewal costs (not sold through the API).
    pub renewal: Option<Money>,
}

/// What the check says about one name, in the five states the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// "You can buy it."
    CanBuy,
    /// "Premium: a high price." Not sold in the app unless the premium switch is on.
    Premium,
    /// "Taken."
    Taken,
    /// "Cloudflare cannot sell this ending through its API. Open their page."
    NotViaApi,
    /// Cloudflare does not sell this ending at all.
    NotSupported,
    /// "Not allowed."
    NotAllowed,
    /// Anything the answer said that this version does not know (cut to 40 characters). Shown as
    /// "Cannot tell"; never bought.
    Other(String),
}

impl Verdict {
    /// The words of this state.
    #[must_use]
    pub fn words(&self) -> Words {
        match self {
            Verdict::CanBuy => Words::new("azworkspace-reg-verdict-buy"),
            Verdict::Premium => Words::new("azworkspace-reg-verdict-premium"),
            Verdict::Taken => Words::new("azworkspace-reg-verdict-taken"),
            Verdict::NotViaApi => Words::new("azworkspace-reg-verdict-not-api"),
            Verdict::NotSupported => Words::new("azworkspace-reg-verdict-not-supported"),
            Verdict::NotAllowed => Words::new("azworkspace-reg-verdict-not-allowed"),
            Verdict::Other(_) => Words::new("azworkspace-reg-verdict-unknown"),
        }
    }
}

/// One name of the answer of a check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quote {
    pub name: String,
    pub verdict: Verdict,
    /// The price; always there for [`Verdict::CanBuy`] and [`Verdict::Premium`].
    pub price: Option<Price>,
}

/// The name as the Registrar wants it: a registrable name of letters, digits and hyphens, with at
/// least two labels.
///
/// # Errors
///
/// `azworkspace-reg-name-invalid` with the name.
pub fn registrable_name(name: &str, limits: &Limits) -> Outcome<String> {
    let clean = normalize_name(name, limits).map_err(|_| Words::new("azworkspace-reg-name-invalid").arg("name", name.trim()))?;
    let labels: Vec<&str> = clean.split('.').collect();
    let fine = labels.len() >= 2
        && labels.iter().all(|label| !label.starts_with('-') && !label.ends_with('-') && !label.contains('_'))
        && labels.last().is_some_and(|tld| tld.len() >= 2);
    if fine {
        Ok(clean)
    } else {
        Err(Words::new("azworkspace-reg-name-invalid").arg("name", name.trim()))
    }
}

/// What the user is shown on the confirmation screen, word for word: the exact name, price,
/// currency and period.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub name: String,
    pub price: String,
    pub currency: String,
    pub years: u8,
}

/// An order: this name, at this price, for one year. It is not a purchase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    name: String,
    price: Price,
    premium: bool,
}

impl Order {
    /// An order from a quote.
    ///
    /// # Errors
    ///
    /// The quote is not for sale (the words of its verdict), a premium name while the premium
    /// switch is off (`azworkspace-reg-premium-off`), or it has no price.
    pub fn from_quote(quote: &Quote, settings: &BuySettings) -> Outcome<Order> {
        let premium = match quote.verdict {
            Verdict::CanBuy => false,
            Verdict::Premium if settings.premium => true,
            Verdict::Premium => return Err(Words::new("azworkspace-reg-premium-off").arg("name", &quote.name)),
            ref other => return Err(other.words().arg("name", &quote.name)),
        };
        let price = quote.price.clone().ok_or_else(|| Words::new("azworkspace-reg-no-price").arg("name", &quote.name))?;
        Ok(Order { name: quote.name.clone(), price, premium })
    }

    /// The name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The price of the first year.
    #[must_use]
    pub fn price(&self) -> &Price {
        &self.price
    }

    /// Whether this is a premium name.
    #[must_use]
    pub fn is_premium(&self) -> bool {
        self.premium
    }

    /// What the confirmation screen shows. The screen draws these strings and hands them back to
    /// [`Confirmed::press`].
    #[must_use]
    pub fn shown(&self) -> Shown {
        Shown { name: self.name.clone(), price: self.price.registration.to_string(), currency: self.price.currency.clone(), years: PERIOD_YEARS }
    }

    /// The sentence of the confirmation screen: "This charges your Cloudflare account ...".
    #[must_use]
    pub fn confirm_words(&self) -> Words {
        let key = if self.premium { "azworkspace-reg-confirm-premium" } else { "azworkspace-reg-confirm" };
        Words::new(key).arg("name", &self.name).arg("price", self.price.registration).arg("currency", &self.price.currency).arg("years", PERIOD_YEARS)
    }

    /// The label of the button: "Buy example.org for 10.46 USD".
    #[must_use]
    pub fn button_words(&self) -> Words {
        Words::new("azworkspace-reg-buy-button").arg("name", &self.name).arg("price", self.price.registration).arg("currency", &self.price.currency)
    }
}

/// An order the user confirmed, with the name, the price, the currency and the period on the
/// screen. The only way to buy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirmed {
    order: Order,
}

impl Confirmed {
    /// The user pressed the button of the confirmation screen, which showed `shown`.
    ///
    /// # Errors
    ///
    /// `azworkspace-reg-confirm-mismatch`: what the screen showed is not what the order says.
    pub fn press(order: &Order, shown: &Shown) -> Outcome<Confirmed> {
        if *shown != order.shown() {
            return Err(Words::new("azworkspace-reg-confirm-mismatch").arg("name", &order.name));
        }
        Ok(Confirmed { order: order.clone() })
    }

    /// The order.
    #[must_use]
    pub fn order(&self) -> &Order {
        &self.order
    }
}

/// Where a purchase stands in the journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentState {
    /// Written, and the call is made (or about to be): nobody knows yet.
    Sent,
    /// Cloudflare accepted it and works on it.
    Pending,
    /// The answer was lost. Looking decides.
    Unknown,
    /// Registered. There is a receipt.
    Done,
    /// Cloudflare said no. Nothing was bought.
    Failed,
    /// The user looked at the account and said it did not go through.
    Dismissed,
}

impl IntentState {
    /// A purchase that may still be going on, or may have happened: no new one for the name.
    #[must_use]
    pub const fn open(self) -> bool {
        matches!(self, IntentState::Sent | IntentState::Pending | IntentState::Unknown)
    }

    /// A purchase whose price counts against the cap of the day.
    #[must_use]
    pub const fn counts_as_spent(self) -> bool {
        matches!(self, IntentState::Sent | IntentState::Pending | IntentState::Unknown | IntentState::Done)
    }
}

/// What the app meant to do, written before it did it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intent {
    /// A counter: one more than the largest before.
    pub seq: u64,
    pub name: String,
    pub price: Money,
    pub currency: String,
    pub years: u8,
    /// Seconds since 1970 when the intent was written.
    pub at: i64,
    pub state: IntentState,
}

/// What stays after a purchase.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub name: String,
    pub price: Money,
    pub currency: String,
    pub years: u8,
    /// Seconds since 1970 when the app saw it registered.
    pub bought_at: i64,
    /// The registration date as Cloudflare wrote it.
    pub created_at: Option<String>,
    /// The expiry as Cloudflare wrote it (`2027-10-27T10:00:00Z`).
    pub expires_at: Option<String>,
    /// The intent it belongs to.
    pub intent: u64,
}

/// The journal file: the header, the intents, the receipts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalFile {
    pub header: Header,
    pub intents: Vec<Intent>,
    pub receipts: Vec<Receipt>,
}

impl JournalFile {
    /// An empty journal.
    #[must_use]
    pub fn new() -> JournalFile {
        JournalFile { header: Header::plain(RecordKind::File, JOURNAL_VERSION), intents: Vec::new(), receipts: Vec::new() }
    }
}

impl Default for JournalFile {
    fn default() -> JournalFile {
        JournalFile::new()
    }
}

/// Where the journal's bytes are kept: a file in the app, a map in a test.
pub trait JournalStore: Send + Sync {
    /// The bytes, or `None` when nothing was saved yet.
    ///
    /// # Errors
    ///
    /// The store cannot be read.
    fn load(&self) -> Outcome<Option<Vec<u8>>>;

    /// Saves the bytes so that they survive a crash of the app (the old ones stay until the new
    /// ones are complete).
    ///
    /// # Errors
    ///
    /// The store cannot be written.
    fn save(&self, bytes: &[u8]) -> Outcome<()>;
}

/// The journal in a file, replaced whole: the new bytes go into a file beside it, are flushed to
/// the disk, and take the old one's place. Only the owner can read it.
#[derive(Clone, Debug)]
pub struct FileJournal {
    path: PathBuf,
}

impl FileJournal {
    /// A journal in `path`.
    #[must_use]
    pub fn new(path: &Path) -> FileJournal {
        FileJournal { path: path.to_path_buf() }
    }
}

impl JournalStore for FileJournal {
    fn load(&self) -> Outcome<Option<Vec<u8>>> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(Words::new("azworkspace-reg-journal-unreadable")),
        }
    }

    fn save(&self, bytes: &[u8]) -> Outcome<()> {
        let failed = || Words::new("azworkspace-reg-journal-write");
        let mut side = self.path.clone().into_os_string();
        side.push(".new");
        let side = PathBuf::from(side);
        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            azul_storage::durable::create_private_dirs(parent).map_err(|_| failed())?;
        }
        let mut file = fs::File::create(&side).map_err(|_| failed())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&side, fs::Permissions::from_mode(0o600)).map_err(|_| failed())?;
        }
        file.write_all(bytes).map_err(|_| failed())?;
        file.sync_all().map_err(|_| failed())?;
        drop(file);
        fs::rename(&side, &self.path).map_err(|_| failed())
    }
}

/// The journal in memory, for tests and for a caller that keeps nothing. It can be told to refuse
/// its next saves, to play a full disk.
#[derive(Debug, Default)]
pub struct MemoryJournal {
    inner: Mutex<MemoryState>,
}

#[derive(Debug, Default)]
struct MemoryState {
    bytes: Option<Vec<u8>>,
    refuse_saves: u32,
    saves: u32,
}

impl MemoryJournal {
    /// An empty journal.
    #[must_use]
    pub fn new() -> MemoryJournal {
        MemoryJournal::default()
    }

    /// The next `n` saves fail.
    pub fn refuse_next_saves(&self, n: u32) {
        self.with(|state| state.refuse_saves = n);
    }

    /// How many saves went through.
    #[must_use]
    pub fn saves(&self) -> u32 {
        self.with(|state| state.saves)
    }

    /// Puts bytes there, as a file left by an older run.
    pub fn put(&self, bytes: &[u8]) {
        self.with(|state| state.bytes = Some(bytes.to_vec()));
    }

    fn with<T>(&self, f: impl FnOnce(&mut MemoryState) -> T) -> T {
        let mut guard = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }
}

impl JournalStore for MemoryJournal {
    fn load(&self) -> Outcome<Option<Vec<u8>>> {
        Ok(self.with(|state| state.bytes.clone()))
    }

    fn save(&self, bytes: &[u8]) -> Outcome<()> {
        self.with(|state| {
            if state.refuse_saves > 0 {
                state.refuse_saves -= 1;
                return Err(Words::new("azworkspace-reg-journal-write"));
            }
            state.bytes = Some(bytes.to_vec());
            state.saves += 1;
            Ok(())
        })
    }
}

/// The journal: reads and writes the file, one change at a time.
pub struct Journal<'a> {
    store: &'a dyn JournalStore,
}

impl<'a> Journal<'a> {
    /// A journal over `store`.
    #[must_use]
    pub fn new(store: &'a dyn JournalStore) -> Journal<'a> {
        Journal { store }
    }

    /// The journal as saved. An empty store is an empty journal. A file that cannot be read is an
    /// ERROR, never an empty journal: an empty one would allow a blind second purchase.
    ///
    /// # Errors
    ///
    /// `azworkspace-reg-journal-unreadable`, or the header is not a journal of this version.
    pub fn read(&self) -> Outcome<JournalFile> {
        let Some(bytes) = self.store.load()? else { return Ok(JournalFile::new()) };
        let unreadable = || Words::new("azworkspace-reg-journal-unreadable");
        let file: JournalFile = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
        file.header.accepted(RecordKind::File, JOURNAL_VERSION, &[SUITE_PLAIN]).map_err(|_| unreadable())?;
        Ok(file)
    }

    fn write(&self, file: &mut JournalFile) -> Outcome<()> {
        while file.intents.len() > MAX_JOURNAL_INTENTS {
            match file.intents.iter().position(|i| !i.state.open()) {
                Some(at) => {
                    file.intents.remove(at);
                }
                None => break,
            }
        }
        let bytes = serde_json::to_vec_pretty(file).map_err(|_| Words::new("azworkspace-reg-journal-write"))?;
        self.store.save(&bytes)
    }

    /// Writes an intent in state `Sent`. Returns its number.
    ///
    /// # Errors
    ///
    /// The journal cannot be read or saved: nothing may be bought then.
    pub fn begin(&self, name: &str, price: Money, currency: &str, now: i64) -> Outcome<u64> {
        let mut file = self.read()?;
        let seq = file.intents.iter().map(|i| i.seq).max().unwrap_or(0) + 1;
        file.intents.push(Intent { seq, name: name.to_string(), price, currency: currency.to_string(), years: PERIOD_YEARS, at: now, state: IntentState::Sent });
        self.write(&mut file)?;
        Ok(seq)
    }

    /// Moves intent `seq` to `state`.
    ///
    /// # Errors
    ///
    /// The journal cannot be read or saved.
    pub fn set_state(&self, seq: u64, state: IntentState) -> Outcome<()> {
        let mut file = self.read()?;
        if let Some(intent) = file.intents.iter_mut().find(|i| i.seq == seq) {
            intent.state = state;
        }
        self.write(&mut file)
    }

    /// Intent `seq` is done: its state and its receipt, in one save.
    ///
    /// # Errors
    ///
    /// The journal cannot be read or saved.
    pub fn finish(&self, seq: u64, registration: &Registration, now: i64) -> Outcome<Receipt> {
        let mut file = self.read()?;
        let Some(intent) = file.intents.iter_mut().find(|i| i.seq == seq) else {
            return Err(Words::new("azworkspace-reg-journal-unreadable"));
        };
        intent.state = IntentState::Done;
        let receipt = Receipt {
            name: intent.name.clone(),
            price: intent.price,
            currency: intent.currency.clone(),
            years: intent.years,
            bought_at: now,
            created_at: registration.created_at.clone(),
            expires_at: registration.expires_at.clone(),
            intent: seq,
        };
        if !file.receipts.iter().any(|r| r.intent == seq) {
            file.receipts.push(receipt.clone());
        }
        self.write(&mut file)?;
        Ok(receipt)
    }

    /// The user looked at the Cloudflare account and the name is not there: the open intent for
    /// `name` is closed, so that a new purchase is possible (it still needs its own confirmation).
    ///
    /// # Errors
    ///
    /// The journal cannot be read or saved.
    pub fn dismiss(&self, name: &str) -> Outcome<usize> {
        let mut file = self.read()?;
        let mut closed = 0;
        for intent in file.intents.iter_mut().filter(|i| i.name == name && i.state.open()) {
            intent.state = IntentState::Dismissed;
            closed += 1;
        }
        self.write(&mut file)?;
        Ok(closed)
    }
}

/// What Cloudflare holds about a registered name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    pub name: String,
    pub created_at: Option<String>,
    pub expires_at: Option<String>,
}

/// What the status of a registration says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegState {
    /// Cloudflare works on it.
    InProgress,
    /// Done.
    Succeeded(Registration),
    /// Cloudflare gave up. `code` and `message` are Cloudflare's, cut and blanked of secrets.
    Failed { code: String, message: String },
    /// The user has to do something at Cloudflare. The app stops asking.
    ActionRequired,
    /// Cloudflare blocked it. The app stops asking.
    Blocked,
    /// Cloudflare knows no registration of this name.
    NotFound,
}

impl RegState {
    /// The words of this state.
    #[must_use]
    pub fn words(&self, name: &str) -> Words {
        match self {
            RegState::InProgress => Words::new("azworkspace-reg-state-progress").arg("name", name),
            RegState::Succeeded(_) => Words::new("azworkspace-reg-state-done").arg("name", name),
            RegState::Failed { code, message } => Words::new("azworkspace-reg-state-failed").arg("name", name).arg("code", code).arg("message", message),
            RegState::ActionRequired => Words::new("azworkspace-reg-state-action").arg("name", name),
            RegState::Blocked => Words::new("azworkspace-reg-state-blocked").arg("name", name),
            RegState::NotFound => Words::new("azworkspace-reg-state-unknown").arg("name", name),
        }
    }
}

/// What a purchase came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Buy {
    /// Registered. The receipt is saved.
    Registered(Receipt),
    /// Cloudflare accepted it and works on it (`202`), or needs the user, or blocked it. The
    /// intent is `Pending`; [`Registrar::follow`] asks.
    Waiting(RegState),
    /// The price changed since the order. Nothing was bought. Show the new price and ask again.
    PriceChanged(Quote),
    /// The name cannot be bought any more. Nothing was bought.
    NotAvailable(Verdict),
    /// Nothing was sent: a cap, an open intent, a journal that cannot be written, a check that
    /// failed. The words say why.
    Refused(Words),
    /// Cloudflare said no to the call. Nothing was bought.
    Failed(Words),
    /// The call was sent and no answer is known (lost, timed out, `5xx`). The app does NOT send
    /// it again. It looks ([`Registrar::recover`]) and says "We do not know yet".
    Unknown(Words),
}

/// What looking at an open intent found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Looked {
    /// The name is registered. The receipt is saved.
    Registered(Receipt),
    /// Cloudflare works on it, or needs the user, or blocked it.
    Waiting(RegState),
    /// Cloudflare says it failed. Nothing was bought.
    Failed(Words),
    /// Cloudflare knows no such registration, and cannot say it never happened: "We do not know
    /// yet if this went through. Look at your Cloudflare account."
    DoNotKnow(Words),
    /// Cloudflare could not be asked. The intent stays as it was.
    Unreachable(Words),
}

/// What the polling came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Followed {
    Registered(Receipt),
    Failed(Words),
    /// `ActionRequired` or `Blocked`: the app stops asking and shows a button to Cloudflare.
    NeedsYou(RegState),
    /// Ten minutes passed. The intent stays `Pending`; every start looks again.
    TimedOut(Words),
    /// Cloudflare could not be asked three times in a row.
    Unreachable(Words),
}

/// What the token can do at the Registrar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    /// The token may use the Registrar: the buy button is shown.
    CanBuy,
    /// "This key can change DNS only": the buy button is left out.
    DnsOnly,
}

/// One account of the token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub name: String,
}

/// The accounts the token can see (`GET /accounts`).
///
/// # Errors
///
/// The token is refused, or Cloudflare cannot be reached.
pub fn accounts(cf: &Cloudflare<'_>) -> Outcome<Vec<Account>> {
    let value = cf.call(Method::Get, "/accounts", &[("per_page", "20".to_string())], None)?;
    let items = value.get("result").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for item in &items {
        let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        if safe_id(id).is_err() {
            continue;
        }
        let name = item.get("name").and_then(Value::as_str).unwrap_or_default();
        let (name, _) = cap_text(name, cf.limits().name_chars, "azworkspace-limit-name");
        out.push(Account { id: id.to_string(), name });
    }
    Ok(out)
}

/// The Registrar of one account.
pub struct Registrar<'a> {
    cf: &'a Cloudflare<'a>,
    account: String,
    settings: BuySettings,
}

impl<'a> Registrar<'a> {
    /// The Registrar of `account_id` (32 characters Cloudflare made).
    ///
    /// # Errors
    ///
    /// `azworkspace-reg-account-invalid`.
    pub fn new(cf: &'a Cloudflare<'a>, account_id: &str, settings: BuySettings) -> Outcome<Registrar<'a>> {
        let account = safe_id(account_id).map_err(|_| Words::new("azworkspace-reg-account-invalid"))?.to_string();
        let (settings, _) = settings.clamped();
        Ok(Registrar { cf, account, settings })
    }

    /// The settings in force, after their limits were applied.
    #[must_use]
    pub fn settings(&self) -> &BuySettings {
        &self.settings
    }

    fn path(&self, tail: &str) -> String {
        format!("/accounts/{}/registrar/{tail}", self.account)
    }

    /// Whether the token may use the Registrar at all, asked with a check of a harmless name. It
    /// buys nothing.
    ///
    /// # Errors
    ///
    /// Cloudflare cannot be reached, or the token is no good at all (not just for the Registrar).
    pub fn capability(&self) -> Outcome<Capability> {
        match self.check(&["example.com".to_string()]) {
            Ok(_) => Ok(Capability::CanBuy),
            Err(words) if words.key == "azworkspace-reg-token-denied" => Ok(Capability::DnsOnly),
            Err(words) => Err(words),
        }
    }

    /// Asks for the price and the state of up to [`MAX_CHECK_NAMES`] names (`domain-check`).
    ///
    /// # Errors
    ///
    /// A name that is no domain name, more than 20 names, the token is refused (it needs the
    /// Registrar), or Cloudflare cannot be reached.
    pub fn check(&self, names: &[String]) -> Outcome<Vec<Quote>> {
        let mut asked: Vec<String> = Vec::new();
        for name in names {
            let clean = registrable_name(name, self.cf.limits())?;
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
        let body = json!({ "domains": asked });
        let value = self.cf.call(Method::Post, &self.path("domain-check"), &[], Some(&body)).map_err(registrar_words)?;
        let items = value.get("result").and_then(|r| r.get("domains")).and_then(Value::as_array).ok_or_else(|| Words::new("azworkspace-reg-answer-unreadable"))?;
        let mut quotes: Vec<Quote> = items.iter().filter_map(quote_of).filter(|q| asked.contains(&q.name)).collect();
        // a name the answer left out is "cannot tell", never "free"
        for name in &asked {
            if !quotes.iter().any(|q| q.name == *name) {
                quotes.push(Quote { name: name.clone(), verdict: Verdict::Other("no answer".to_string()), price: None });
            }
        }
        quotes.sort_by_key(|q| asked.iter().position(|n| *n == q.name).unwrap_or(usize::MAX));
        Ok(quotes)
    }

    /// The cap that stops this order, as words, or `None`.
    fn over_cap(&self, order: &Order, file: &JournalFile, now: i64) -> Option<Words> {
        cap_refusal(&self.settings, order, file, now)
    }

    /// Buys the name of a confirmed order. See the rules at the top of this module.
    ///
    /// The call is made at most once. Whatever happens, no second call is made by this function.
    #[must_use]
    pub fn buy(&self, confirmed: &Confirmed, journal: &Journal<'_>, now: i64) -> Buy {
        let order = &confirmed.order;
        let file = match journal.read() {
            Ok(file) => file,
            Err(words) => return Buy::Refused(words),
        };
        if file.receipts.iter().any(|r| r.name == order.name) {
            return Buy::Refused(Words::new("azworkspace-reg-already").arg("name", &order.name));
        }
        if file.intents.iter().any(|i| i.name == order.name && i.state.open()) {
            return Buy::Refused(Words::new("azworkspace-reg-pending").arg("name", &order.name));
        }
        if let Some(words) = self.over_cap(order, &file, now) {
            return Buy::Refused(words);
        }
        // the price, asked again just before the call
        let fresh = match self.check(std::slice::from_ref(&order.name)) {
            Ok(mut quotes) => quotes.pop(),
            Err(words) => return Buy::Refused(words),
        };
        let Some(fresh) = fresh else { return Buy::NotAvailable(Verdict::Other("no answer".to_string())) };
        let still_for_sale = matches!((&fresh.verdict, order.premium), (Verdict::CanBuy, false) | (Verdict::Premium, true));
        if !still_for_sale {
            return Buy::NotAvailable(fresh.verdict);
        }
        let same_price = fresh.price.as_ref().is_some_and(|p| p.currency == order.price.currency && p.registration == order.price.registration);
        if !same_price {
            return Buy::PriceChanged(fresh);
        }
        // the intent first: when it cannot be saved, nothing is sent
        let seq = match journal.begin(&order.name, order.price.registration, &order.price.currency, now) {
            Ok(seq) => seq,
            Err(words) => return Buy::Refused(words),
        };
        let mut body = json!({ "domain_name": order.name, "years": PERIOD_YEARS, "auto_renew": false });
        if order.premium {
            let mut acknowledgements = serde_json::Map::new();
            acknowledgements.insert(PREMIUM_ACK_KEY.to_string(), Value::Bool(true));
            body["acknowledgements"] = Value::Object(acknowledgements);
        }
        let sent = self.cf.send_raw(Method::Post, &self.path("registrations"), &[], Some(&body), &[("Prefer", "respond-async")]);
        let reply = match sent {
            Ok(reply) => reply,
            Err(words) if words.key == "azworkspace-cf-url-refused" => {
                // nothing left this computer
                let _ = journal.set_state(seq, IntentState::Failed);
                return Buy::Refused(words);
            }
            Err(_) => {
                let _ = journal.set_state(seq, IntentState::Unknown);
                return Buy::Unknown(Words::new("azworkspace-reg-unknown").arg("name", &order.name));
            }
        };
        self.after_register(&reply, order, seq, journal, now)
    }

    /// What the answer to the register call means. Never sends anything.
    fn after_register(&self, reply: &azul_storage::transport::HttpReply, order: &Order, seq: u64, journal: &Journal<'_>, now: i64) -> Buy {
        let unknown = |journal: &Journal<'_>| {
            let _ = journal.set_state(seq, IntentState::Unknown);
            Buy::Unknown(Words::new("azworkspace-reg-unknown").arg("name", &order.name))
        };
        if (400..500).contains(&reply.status) {
            // Cloudflare refused the call: nothing was bought
            let _ = journal.set_state(seq, IntentState::Failed);
            return Buy::Failed(refusal_words(self.cf, reply, &order.name));
        }
        if !(200..300).contains(&reply.status) {
            return unknown(journal);
        }
        let Ok(value) = serde_json::from_slice::<Value>(&reply.body) else { return unknown(journal) };
        if value.get("success").and_then(Value::as_bool) != Some(true) {
            return unknown(journal);
        }
        let Some(state) = value.get("result").and_then(|r| state_of(r, &order.name)) else { return unknown(journal) };
        match state {
            RegState::Succeeded(registration) => match journal.finish(seq, &registration, now) {
                Ok(receipt) => Buy::Registered(receipt),
                // bought, and the receipt could not be saved: the intent stays open, a look finds it
                Err(_) => Buy::Waiting(RegState::Succeeded(registration)),
            },
            RegState::Failed { code, message } => {
                let _ = journal.set_state(seq, IntentState::Failed);
                Buy::Failed(RegState::Failed { code, message }.words(&order.name))
            }
            RegState::NotFound => unknown(journal),
            other => {
                let _ = journal.set_state(seq, IntentState::Pending);
                Buy::Waiting(other)
            }
        }
    }

    /// The status of a registration (`GET .../registration-status`). `NotFound` for a `404`.
    ///
    /// # Errors
    ///
    /// Cloudflare cannot be reached, or the answer is not one.
    pub fn status(&self, name: &str) -> Outcome<RegState> {
        let name = registrable_name(name, self.cf.limits())?;
        self.look_at(&format!("registrations/{name}/registration-status"), &name)
    }

    /// The registration resource of a name (`GET .../registrations/{name}`).
    fn registration(&self, name: &str) -> Outcome<RegState> {
        let name = registrable_name(name, self.cf.limits())?;
        self.look_at(&format!("registrations/{name}"), &name)
    }

    fn look_at(&self, tail: &str, name: &str) -> Outcome<RegState> {
        let reply = self.cf.send_raw(Method::Get, &self.path(tail), &[], None, &[])?;
        if reply.status == 404 {
            return Ok(RegState::NotFound);
        }
        let value = self.cf.read(&reply)?;
        let result = value.get("result").ok_or_else(|| Words::new("azworkspace-reg-answer-unreadable"))?;
        Ok(state_of(result, name).unwrap_or(RegState::InProgress))
    }

    /// Asks for the state of a purchase that Cloudflare accepted (`202`), every
    /// [`POLL_EVERY_SECS`] seconds for at most [`POLL_FOR_SECS`]. It sends only GET calls. It stops
    /// at a result, at a state that needs the user, after ten minutes, or when Cloudflare cannot be
    /// asked three times in a row. Call it from a worker thread.
    pub fn follow(&self, name: &str, journal: &Journal<'_>, pace: &dyn Pace) -> Followed {
        let polls = POLL_FOR_SECS / POLL_EVERY_SECS;
        let mut misses = 0;
        for round in 0..=polls {
            match self.status(name) {
                Ok(state) => {
                    misses = 0;
                    match self.settle(name, &state, journal, pace.now()) {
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
        Followed::TimedOut(Words::new("azworkspace-reg-poll-timeout").arg("name", name))
    }

    /// One look of the polling, for a caller that has its own timer: asks the status once, writes
    /// what it means into the journal, and answers `Some` when the polling can stop (a result, a
    /// state that needs the user) and `None` while Cloudflare still works on it. It sends only a
    /// `GET`. It never sleeps and never registers.
    ///
    /// # Errors
    ///
    /// Cloudflare cannot be reached, or the answer is not one. The caller counts these and stops
    /// after three in a row, as [`Registrar::follow`] does.
    pub fn poll_once(&self, name: &str, journal: &Journal<'_>, now: i64) -> Outcome<Option<Followed>> {
        let state = self.status(name)?;
        Ok(self.settle(name, &state, journal, now))
    }

    /// Writes what a state means into the journal; `Some` when the polling can stop.
    fn settle(&self, name: &str, state: &RegState, journal: &Journal<'_>, now: i64) -> Option<Followed> {
        settle_state(name, state, journal, now)
    }

    /// Looks at every open intent of the journal (after a crash, at every start) and writes what
    /// it finds. It only asks: it never registers. An intent whose name Cloudflare does not know
    /// stays open: the answer is [`Looked::DoNotKnow`], and only the user can close it
    /// ([`Journal::dismiss`]) after looking at the Cloudflare account.
    pub fn recover(&self, journal: &Journal<'_>, now: i64) -> Vec<(Intent, Looked)> {
        let Ok(file) = journal.read() else { return Vec::new() };
        let mut out = Vec::new();
        for intent in file.intents.iter().filter(|i| i.state.open()) {
            let looked = match self.status(&intent.name) {
                Err(words) => Looked::Unreachable(words),
                Ok(RegState::NotFound) => match self.registration(&intent.name) {
                    Ok(RegState::Succeeded(registration)) => self.record_success(journal, intent, &registration, now),
                    Ok(RegState::NotFound) => {
                        let _ = journal.set_state(intent.seq, IntentState::Unknown);
                        Looked::DoNotKnow(Words::new("azworkspace-reg-unknown").arg("name", &intent.name))
                    }
                    Ok(other) => Looked::Waiting(other),
                    Err(words) => Looked::Unreachable(words),
                },
                Ok(RegState::Succeeded(registration)) => self.record_success(journal, intent, &registration, now),
                Ok(RegState::Failed { code, message }) => {
                    let _ = journal.set_state(intent.seq, IntentState::Failed);
                    Looked::Failed(RegState::Failed { code, message }.words(&intent.name))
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

    fn record_success(&self, journal: &Journal<'_>, intent: &Intent, registration: &Registration, now: i64) -> Looked {
        record_success_of(journal, intent, registration, now)
    }
}

/// The cap that stops this order, as words, or `None`: the cap of one purchase, the cap of 24 hours
/// and the currency of the caps. Every registrar of the app answers to the same caps.
#[must_use]
pub(crate) fn cap_refusal(settings: &BuySettings, order: &Order, file: &JournalFile, now: i64) -> Option<Words> {
    let price = order.price.registration;
    if order.price.currency != settings.currency {
        return Some(Words::new("azworkspace-reg-currency").arg("currency", &order.price.currency).arg("cap_currency", &settings.currency));
    }
    if price > settings.per_purchase {
        return Some(Words::new("azworkspace-reg-over-cap").arg("price", price).arg("currency", &settings.currency).arg("cap", settings.per_purchase));
    }
    let spent: u64 = file
        .intents
        .iter()
        .filter(|i| i.state.counts_as_spent() && i.currency == settings.currency && now.saturating_sub(i.at) < 86_400)
        .map(|i| i.price.micros())
        .sum();
    let total = spent.saturating_add(price.micros());
    let cap = settings.per_day.micros();
    if total > cap {
        let spent = Money { micros: spent };
        return Some(Words::new("azworkspace-reg-over-day").arg("spent", spent).arg("price", price).arg("currency", &settings.currency).arg("cap", settings.per_day));
    }
    None
}

/// Writes what a state means into the journal; `Some` when the polling can stop.
pub(crate) fn settle_state(name: &str, state: &RegState, journal: &Journal<'_>, now: i64) -> Option<Followed> {
    let open = journal.read().ok().and_then(|f| f.intents.into_iter().rev().find(|i| i.name == name && i.state.open()));
    match state {
        RegState::Succeeded(registration) => {
            let receipt = open.and_then(|i| journal.finish(i.seq, registration, now).ok());
            match receipt {
                Some(receipt) => Some(Followed::Registered(receipt)),
                None => journal.read().ok().and_then(|f| f.receipts.into_iter().find(|r| r.name == name)).map(Followed::Registered),
            }
        }
        RegState::Failed { .. } => {
            if let Some(intent) = open {
                let _ = journal.set_state(intent.seq, IntentState::Failed);
            }
            Some(Followed::Failed(state.words(name)))
        }
        RegState::ActionRequired | RegState::Blocked => {
            if let Some(intent) = open {
                let _ = journal.set_state(intent.seq, IntentState::Pending);
            }
            Some(Followed::NeedsYou(state.clone()))
        }
        RegState::InProgress | RegState::NotFound => None,
    }
}

/// Closes an open intent whose name is registered, and keeps the receipt.
pub(crate) fn record_success_of(journal: &Journal<'_>, intent: &Intent, registration: &Registration, now: i64) -> Looked {
    match journal.finish(intent.seq, registration, now) {
        Ok(receipt) => Looked::Registered(receipt),
        Err(words) => Looked::Unreachable(words),
    }
}

/// The yellow and the red line of a name that will expire: 60 days before and 14 days before, and
/// after. `None` while it is further away than 60 days, or the date is not known.
#[must_use]
pub fn expiry_line(receipt: &Receipt, now: i64) -> Option<(Level, Words)> {
    let expires = unix_from_iso(receipt.expires_at.as_deref()?)?;
    let days = (expires - now).div_euclid(86_400);
    let words = |key: &str| Words::new(key).arg("name", &receipt.name).arg("days", days.max(0)).arg("date", receipt.expires_at.as_deref().unwrap_or_default().get(..10).unwrap_or_default());
    if days < 0 {
        Some((Level::Fail, words("azworkspace-reg-expired")))
    } else if days <= EXPIRY_RED_DAYS {
        Some((Level::Fail, words("azworkspace-reg-expires-red")))
    } else if days <= EXPIRY_YELLOW_DAYS {
        Some((Level::Warn, words("azworkspace-reg-expires-yellow")))
    } else {
        None
    }
}

/// A refused token at the Registrar says what the Registrar needs, not what the DNS needs.
fn registrar_words(words: Words) -> Words {
    if words.key == "azworkspace-cf-token-denied" {
        Words::new("azworkspace-reg-token-denied").arg("code", words.get("code").unwrap_or("0"))
    } else {
        words
    }
}

/// A cut piece of text from an answer: ASCII letters, digits and a few signs, 40 characters.
fn short_reason(text: &str) -> String {
    text.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ' ' | '.')).take(40).collect()
}

fn money_of(value: &Value) -> Option<Money> {
    match value {
        Value::String(text) => Money::parse(text),
        Value::Number(number) => Money::parse(&number.to_string()),
        _ => None,
    }
}

fn price_of(pricing: &Value) -> Option<Price> {
    let currency = pricing.get("currency")?.as_str()?.trim().to_ascii_uppercase();
    if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let registration = money_of(pricing.get("registration_cost")?)?;
    let renewal = pricing.get("renewal_cost").and_then(money_of);
    Some(Price { currency, registration, renewal })
}

fn quote_of(value: &Value) -> Option<Quote> {
    let name = value.get("name")?.as_str()?.trim().trim_end_matches('.').to_ascii_lowercase();
    let registrable = value.get("registrable").and_then(Value::as_bool).unwrap_or(false);
    let price = value.get("pricing").and_then(price_of);
    let verdict = if registrable {
        let tier = match value.get("tier").and_then(Value::as_str) {
            Some("standard") => Tier::Standard,
            Some("premium") => Tier::Premium,
            Some(other) => Tier::Other(short_reason(other)),
            None => Tier::Other("no tier".to_string()),
        };
        match (tier, &price) {
            (_, None) => Verdict::Other("no price".to_string()),
            (Tier::Standard, Some(_)) => Verdict::CanBuy,
            (Tier::Premium, Some(_)) => Verdict::Premium,
            (Tier::Other(other), Some(_)) => Verdict::Other(other),
        }
    } else {
        match value.get("reason").and_then(Value::as_str).unwrap_or_default() {
            "domain_unavailable" => Verdict::Taken,
            "extension_not_supported_via_api" => Verdict::NotViaApi,
            "extension_not_supported" => Verdict::NotSupported,
            "extension_disallows_registration" => Verdict::NotAllowed,
            other => Verdict::Other(short_reason(other)),
        }
    };
    Some(Quote { name, verdict, price })
}

fn registration_of(value: &Value, fallback_name: &str) -> Registration {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(short_date).filter(|s| !s.is_empty());
    Registration { name: value.get("domain_name").and_then(Value::as_str).unwrap_or(fallback_name).to_ascii_lowercase(), created_at: text("created_at"), expires_at: text("expires_at") }
}

/// A date from an answer, cut to 32 characters of the ISO alphabet.
fn short_date(text: &str) -> String {
    text.trim().chars().filter(|c| c.is_ascii_digit() || matches!(c, '-' | ':' | 'T' | 'Z' | '.' | '+')).take(32).collect()
}

/// The state out of the `result` of a registration or of its status.
fn state_of(result: &Value, name: &str) -> Option<RegState> {
    // the status endpoint has `state`; the registration resource has `status` (`active`)
    if let Some(state) = result.get("state").and_then(Value::as_str) {
        return Some(match state {
            "succeeded" => {
                let inner = result.get("context").and_then(|c| c.get("registration")).unwrap_or(result);
                let mut registration = registration_of(inner, name);
                if registration.created_at.is_none() {
                    registration.created_at = result.get("created_at").and_then(Value::as_str).map(short_date).filter(|s| !s.is_empty());
                }
                RegState::Succeeded(registration)
            }
            "failed" => {
                let error = result.get("error");
                let code = error.and_then(|e| e.get("code")).and_then(Value::as_str).unwrap_or("unknown");
                let message = error.and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or_default();
                RegState::Failed { code: short_reason(code), message: cap_text(&crate::words::redact_hex_runs(message), 160, "azworkspace-limit-name").0 }
            }
            "action_required" => RegState::ActionRequired,
            "blocked" => RegState::Blocked,
            // pending, in_progress, and a state this version does not know: it is still going on
            _ => RegState::InProgress,
        });
    }
    if result.get("status").and_then(Value::as_str).is_some() && result.get("domain_name").is_some() {
        return Some(RegState::Succeeded(registration_of(result, name)));
    }
    None
}

/// The words for a refused register call. Cloudflare's own message is shown, cut; the few causes
/// that the user can mend get their own sentence (matched on the message: the documentation names
/// no codes for them, so this is a guess that fails safe: an unknown cause shows Cloudflare's text).
/// The code `10000` is not taken for a refused token here: the documentation uses it for "Domain
/// limit reached" at the Registrar, and only a `401` or `403` means a refused token.
fn refusal_words(cf: &Cloudflare<'_>, reply: &azul_storage::transport::HttpReply, name: &str) -> Words {
    if matches!(reply.status, 401 | 403 | 429) {
        return match cf.read(reply) {
            Err(words) => registrar_words(words),
            Ok(_) => Words::new("azworkspace-reg-token-denied").arg("code", reply.status),
        };
    }
    let value: Option<Value> = serde_json::from_slice(&reply.body).ok();
    let first = value.as_ref().and_then(|v| v.get("errors")).and_then(Value::as_array).and_then(|e| e.first());
    let raw = first.and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or_default();
    let code = first.and_then(|e| e.get("code")).and_then(Value::as_u64).unwrap_or(0);
    let message = raw.to_ascii_lowercase();
    let named = |key: &str| Words::new(key).arg("name", name);
    if message.contains("payment") {
        named("azworkspace-reg-no-payment")
    } else if message.contains("contact") || message.contains("registrant") || message.contains("address book") {
        named("azworkspace-reg-no-contact")
    } else if message.contains("fund") || message.contains("balance") || message.contains("insufficient") {
        named("azworkspace-reg-no-funds")
    } else if message.contains("agreement") {
        named("azworkspace-reg-no-agreement")
    } else {
        let shown = cf.redact_secret(&crate::words::redact_hex_runs(raw));
        let (shown, _) = cap_text(&shown, 160, "azworkspace-limit-name");
        Words::new("azworkspace-cf-error").arg("code", code).arg("message", shown)
    }
}

#[cfg(test)]
#[path = "registrar_test.rs"]
mod registrar_test;
