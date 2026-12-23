//! The work of "Get a domain" that waits for the outside world: the key and the key store, the
//! price and the state of a name at the seller, the one call that buys it, the single look at a
//! purchase that waits, the look by name at a purchase that may or may not have gone through, and
//! the registry's date for the names of the workspace. Each job runs on a worker thread and ends
//! with one [`Answer`].
//!
//! **The money path.** The only job that starts a charge is [`Job::Place`]. It makes the confirmation
//! itself from what the screen showed (`Confirmed::press`) and hands it to the registrar of the core,
//! which asks the seller for the price again, writes the intent into the journal, and sends the call
//! once. This file never sends it again, whatever the answer is. Every other job only reads, and the
//! one look at a waiting purchase ([`Job::Poll`]) sends a `GET`. The key is read from the key store
//! in the worker; it is in no file, no log line and no command line (a `Secret` prints as `Secret(***)`).

use std::{path::PathBuf, sync::Arc};

use azul_storage::{keyring::KeyringStore, transport::Transport};
use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints},
    limits::Limits,
    providers::{ProviderId, SavedKey},
    rdap::{Answer as RdapAnswer, Bootstrap, Rdap},
    registrar::{accounts, Buy, BuySettings, Capability, Confirmed, Followed, Intent, IntentState, Journal, Looked, Order, Quote, Registrar, Shown},
    registrar_epik::{self, EpikRegistrar},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{
    ws_buy::{Books, Expiry, KeyState, Seller, SELLERS},
    ws_buy_fakes::BuyServices,
    ws_sign_out::Kind,
};

/// The entry of the key store that holds the key of Cloudflare for buying. The key of Epik is the
/// one the DNS writer of Epik uses (`ProviderId::Epik`).
pub(crate) const CLOUDFLARE_ENTRY: &str = "azworkspace.registrar.cloudflare";

/// What a job takes from the window: the outside world and the folder, copied.
#[derive(Clone)]
pub(crate) struct Env {
    pub(crate) http: Arc<dyn Transport>,
    pub(crate) buy: BuyServices,
    /// The key store of the system, where the keys are kept. Blocking: only a worker calls it.
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The folder of the workspace.
    pub(crate) dir: PathBuf,
    /// The caps of the spending.
    pub(crate) settings: BuySettings,
    /// A key the key store would not keep: held in memory for this run only.
    pub(crate) session: Option<(Seller, Secret)>,
}

/// One piece of work.
#[derive(Clone)]
pub(crate) enum Job {
    /// Reads the journals and looks, by name, at the purchases that may or may not have gone through.
    Load { env: Env },
    /// The same, when the user asks again.
    Look { env: Env },
    /// Asks the key store which keys are kept.
    Keys { env: Env },
    /// A typed key: it is checked at the seller and, when it may buy, kept in the key store.
    Key { env: Env, seller: Seller, key: Secret },
    /// Takes the key of a seller out of the key store.
    Forget { env: Env, seller: Seller },
    /// Asks the seller for the price and the state of a name.
    Check { env: Env, seller: Seller, name: String },
    /// Buys the name. The ONLY job that starts a charge; the call is sent once.
    Place { env: Env, seller: Seller, order: Box<Order>, shown: Shown },
    /// One look at a purchase the seller works on (reading calls only).
    Poll { env: Env, seller: Seller, name: String },
    /// The user looked at the account and the name is not there: the open purchase is closed.
    Dismiss { env: Env, seller: Seller, name: String },
    /// Asks the registry when the names run out.
    Expiry { env: Env, names: Vec<String> },
    /// Keeps the limits of the spending in the folder of the workspace; `said` is what the cut said.
    Limits { env: Env, settings: BuySettings, said: Option<Words> },
}

impl Job {
    /// What it does, as far as a sign-out goes.
    pub(crate) const fn kind(&self) -> Kind {
        match self {
            Job::Limits { .. } => Kind::Writes,
            Job::Load { .. } | Job::Look { .. } | Job::Keys { .. } | Job::Check { .. } | Job::Poll { .. } | Job::Expiry { .. } => Kind::Looks,
            Job::Key { .. } | Job::Forget { .. } | Job::Place { .. } | Job::Dismiss { .. } => Kind::Changes,
        }
    }
}

/// What became of a typed key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Keep {
    /// It is in the key store.
    Kept,
    /// The key store did not take it: it is held in memory for this run and the words say so.
    NotKept(Words, Secret),
    /// Nothing was kept (the key was no good, or it cannot buy).
    Nothing,
}

/// The answer of a job.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// The journals as read after the look at the open purchases, and what the look found.
    Loaded { books: Box<[Result<Books, Words>; 2]>, looked: Vec<(Seller, Intent, Looked)>, limits: Outcome<Option<BuySettings>> },
    /// Which keys the key store holds.
    Keys { found: [Outcome<bool>; 2] },
    Key { seller: Seller, result: Outcome<KeyState>, keep: Keep },
    Forgotten { seller: Seller, result: Outcome<()> },
    Checked { seller: Seller, name: String, result: Outcome<Quote> },
    Placed { seller: Seller, name: String, buy: Box<Buy>, books: Option<Books> },
    Polled { seller: Seller, result: Outcome<Option<Followed>>, books: Option<Books> },
    Dismissed { seller: Seller, result: Outcome<usize>, books: Option<Books> },
    Expiry { found: Vec<Expiry> },
    Limits { settings: BuySettings, said: Option<Words>, result: Outcome<()> },
}

/// What both registrars of the app can do, so that a job picks one and does not care which. The
/// rules of a purchase are the registrar's own.
trait Seat {
    /// The price and the state of one name.
    fn quote(&self, name: &str) -> Outcome<Quote>;
    /// The purchase of a confirmed order.
    fn purchase(&self, confirmed: &Confirmed, journal: &Journal<'_>, now: i64) -> Buy;
    /// One look at a purchase that waits.
    fn look_once(&self, name: &str, journal: &Journal<'_>, now: i64) -> Outcome<Option<Followed>>;
    /// A look, by name, at every open purchase of the journal.
    fn look_open(&self, journal: &Journal<'_>, now: i64) -> Vec<(Intent, Looked)>;
    /// Whether the key may buy.
    fn verify(&self) -> Outcome<KeyState>;
}

impl Seat for Registrar<'_> {
    fn quote(&self, name: &str) -> Outcome<Quote> {
        let mut quotes = self.check(&[name.to_string()])?;
        quotes.pop().ok_or_else(|| Words::new("azworkspace-buy-no-answer").arg("name", name))
    }

    fn purchase(&self, confirmed: &Confirmed, journal: &Journal<'_>, now: i64) -> Buy {
        self.buy(confirmed, journal, now)
    }

    fn look_once(&self, name: &str, journal: &Journal<'_>, now: i64) -> Outcome<Option<Followed>> {
        self.poll_once(name, journal, now)
    }

    fn look_open(&self, journal: &Journal<'_>, now: i64) -> Vec<(Intent, Looked)> {
        self.recover(journal, now)
    }

    fn verify(&self) -> Outcome<KeyState> {
        match self.capability()? {
            Capability::CanBuy => Ok(KeyState::Kept),
            Capability::DnsOnly => Ok(KeyState::DnsOnly),
        }
    }
}

impl Seat for EpikRegistrar<'_> {
    fn quote(&self, name: &str) -> Outcome<Quote> {
        let mut quotes = self.check(&[name.to_string()])?;
        quotes.pop().ok_or_else(|| Words::new("azworkspace-buy-no-answer").arg("name", name))
    }

    fn purchase(&self, confirmed: &Confirmed, journal: &Journal<'_>, now: i64) -> Buy {
        self.buy(confirmed, journal, now)
    }

    fn look_once(&self, name: &str, journal: &Journal<'_>, now: i64) -> Outcome<Option<Followed>> {
        self.poll_once(name, journal, now)
    }

    fn look_open(&self, journal: &Journal<'_>, now: i64) -> Vec<(Intent, Looked)> {
        self.recover(journal, now)
    }

    fn verify(&self) -> Outcome<KeyState> {
        // the balance can only be read with a key that works
        self.balance().map(|_| KeyState::Kept)
    }
}

fn keyring_words(seller: Seller) -> Words {
    Words::new("azworkspace-buy-keyring").arg("seller", seller.name())
}

fn no_key(seller: Seller) -> Words {
    Words::new("azworkspace-buy-no-key").arg("seller", seller.name())
}

/// The key of Cloudflare for buying: the one held for this run, else the one in the key store.
fn cloudflare_key(env: &Env) -> Outcome<Option<Secret>> {
    if let Some((Seller::Cloudflare, secret)) = &env.session {
        return Ok(Some(secret.clone()));
    }
    let read = env.keyring.get(CLOUDFLARE_ENTRY).map_err(|_| keyring_words(Seller::Cloudflare))?;
    Ok(read.filter(|text| !text.is_empty()).map(Secret::from_string))
}

/// The key of Epik: the one held for this run, else the one in the key store.
fn epik_key(env: &Env) -> Outcome<Option<SavedKey>> {
    if let Some((Seller::Epik, secret)) = &env.session {
        return SavedKey::new(ProviderId::Epik, &[("api_key", secret.expose())]).map(Some);
    }
    SavedKey::load(ProviderId::Epik, env.keyring.as_ref())
}

/// The one account of the key. A key that sees several accounts is refused: the user must know
/// which account is charged.
fn one_account(cf: &Cloudflare<'_>) -> Outcome<String> {
    let mut found = accounts(cf)?;
    match found.len() {
        0 => Err(Words::new("azworkspace-buy-no-account")),
        1 => Ok(found.remove(0).id),
        _ => Err(Words::new("azworkspace-buy-many-accounts")),
    }
}

/// Runs `f` with the registrar of `seller`, made with the key of the user.
fn with_seat<T>(env: &Env, seller: Seller, limits: &Limits, f: impl FnOnce(&dyn Seat) -> T) -> Outcome<T> {
    match seller {
        Seller::Cloudflare => {
            let token = cloudflare_key(env)?.ok_or_else(|| no_key(seller))?;
            let cf = Cloudflare::new(env.http.as_ref(), token, Endpoints::production(), limits.clone());
            let account = one_account(&cf)?;
            let registrar = Registrar::new(&cf, &account, env.settings.clone())?;
            Ok(f(&registrar))
        }
        Seller::Epik => {
            let saved = epik_key(env)?.ok_or_else(|| no_key(seller))?;
            let site = env.buy.epik_site();
            let registrar = registrar_epik::registrar(&saved, &site, env.http.as_ref(), env.buy.pace.as_ref(), limits.clone(), env.settings.clone())?;
            Ok(f(&registrar))
        }
    }
}

/// The result of a function that is run inside [`with_seat`] and may fail itself.
fn flat<T>(outer: Outcome<Outcome<T>>) -> Outcome<T> {
    match outer {
        Ok(inner) => inner,
        Err(words) => Err(words),
    }
}

/// One journal as read now.
fn read_books(env: &Env, seller: Seller) -> Result<Books, Words> {
    let store = env.buy.journal_in(&env.dir, seller);
    Journal::new(store.as_ref()).read().map(|file| Books { intents: file.intents, receipts: file.receipts })
}

/// Whether a key of `seller` is kept (or held for this run).
fn key_present(env: &Env, seller: Seller) -> Outcome<bool> {
    match seller {
        Seller::Cloudflare => cloudflare_key(env).map(|key| key.is_some()),
        Seller::Epik => epik_key(env).map(|key| key.is_some()),
    }
}

/// Puts the key into the key store.
fn save_key(env: &Env, seller: Seller, key: &Secret) -> Outcome<()> {
    match seller {
        Seller::Cloudflare => env.keyring.set(CLOUDFLARE_ENTRY, key.expose()).map_err(|_| keyring_words(seller)),
        Seller::Epik => SavedKey::new(ProviderId::Epik, &[("api_key", key.expose())])?.save(env.keyring.as_ref()),
    }
}

/// Takes the key out of the key store.
fn forget_key(env: &Env, seller: Seller) -> Outcome<()> {
    match seller {
        Seller::Cloudflare => env.keyring.delete(CLOUDFLARE_ENTRY).map_err(|_| keyring_words(seller)),
        Seller::Epik => SavedKey::forget(ProviderId::Epik, env.keyring.as_ref()),
    }
}

/// A typed key: proven at the seller first, kept only when it may buy.
fn keep_key(env: &Env, seller: Seller, key: &Secret, limits: &Limits) -> (Outcome<KeyState>, Keep) {
    let trial = Env { session: Some((seller, key.clone())), ..env.clone() };
    match flat(with_seat(&trial, seller, limits, |seat| seat.verify())) {
        Err(words) => (Err(words), Keep::Nothing),
        // a key that cannot buy is not kept: the app keeps what it needs and no more
        Ok(KeyState::DnsOnly) => (Ok(KeyState::DnsOnly), Keep::Nothing),
        Ok(state) => match save_key(env, seller, key) {
            Ok(()) => (Ok(state), Keep::Kept),
            Err(words) => (Ok(state), Keep::NotKept(words, key.clone())),
        },
    }
}

/// A look, by name, at every open purchase of `seller`. A seller that cannot be asked (no key, no
/// web) leaves each purchase as it was and says so.
fn look_open(env: &Env, seller: Seller, journal: &Journal<'_>, now: i64, limits: &Limits) -> Vec<(Intent, Looked)> {
    match with_seat(env, seller, limits, |seat| seat.look_open(journal, now)) {
        Ok(found) => found,
        Err(words) => journal
            .read()
            .map(|file| file.intents.into_iter().filter(|intent| intent.state.open()).map(|intent| (intent, Looked::Unreachable(words.clone()))).collect())
            .unwrap_or_default(),
    }
}

/// Reads the journals and looks at the open purchases first, then reads the journals again.
fn load(env: &Env, limits: &Limits) -> Answer {
    let now = env.buy.pace.now();
    let mut found = Vec::new();
    for seller in SELLERS.iter().copied() {
        let store = env.buy.journal_in(&env.dir, seller);
        let journal = Journal::new(store.as_ref());
        let open = journal.read().is_ok_and(|file| file.intents.iter().any(|intent| intent.state.open()));
        if open {
            found.extend(look_open(env, seller, &journal, now, limits).into_iter().map(|(intent, looked)| (seller, intent, looked)));
        }
    }
    Answer::Loaded { books: Box::new([read_books(env, Seller::Cloudflare), read_books(env, Seller::Epik)]), looked: found, limits: read_limits(env) }
}

/// The limits as saved, cut into their range. `None`: nothing was saved yet.
fn read_limits(env: &Env) -> Outcome<Option<BuySettings>> {
    let unreadable = || Words::new("azworkspace-buy-limits-unreadable");
    let Some(bytes) = env.buy.limits_in(&env.dir).load().map_err(|_| unreadable())? else { return Ok(None) };
    let saved: BuySettings = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
    // the premium switch is not the user's to turn on in this window
    let (settings, _said) = BuySettings { premium: false, ..saved }.clamped();
    Ok(Some(settings))
}

/// Keeps the limits.
fn write_limits(env: &Env, settings: &BuySettings) -> Outcome<()> {
    let failed = || Words::new("azworkspace-buy-limits-write");
    let bytes = serde_json::to_vec_pretty(settings).map_err(|_| failed())?;
    env.buy.limits_in(&env.dir).save(&bytes).map_err(|_| failed())
}

/// Makes the confirmation from what the screen showed and buys once.
fn place(env: &Env, seller: Seller, order: &Order, shown: &Shown, limits: &Limits) -> Buy {
    let confirmed = match Confirmed::press(order, shown) {
        Ok(confirmed) => confirmed,
        Err(words) => return Buy::Refused(words),
    };
    let store = env.buy.journal_in(&env.dir, seller);
    let journal = Journal::new(store.as_ref());
    let now = env.buy.pace.now();
    match with_seat(env, seller, limits, |seat| seat.purchase(&confirmed, &journal, now)) {
        Ok(buy) => buy,
        Err(words) => Buy::Refused(words),
    }
}

/// One look at the purchase of `name`.
fn poll(env: &Env, seller: Seller, name: &str, limits: &Limits) -> Outcome<Option<Followed>> {
    let store = env.buy.journal_in(&env.dir, seller);
    let journal = Journal::new(store.as_ref());
    let now = env.buy.pace.now();
    flat(with_seat(env, seller, limits, |seat| seat.look_once(name, &journal, now)))
}

/// Closes the open purchase of `name` when the seller does not know it. A purchase the seller works
/// on, or one that needs the user, stays open: closing it would let the user buy the name twice.
fn dismiss_unknown(journal: &Journal<'_>, name: &str) -> Outcome<usize> {
    let file = journal.read()?;
    if file.intents.iter().filter(|intent| intent.name == name && intent.state.open()).all(|intent| intent.state == IntentState::Unknown) {
        journal.dismiss(name)
    } else {
        Ok(0)
    }
}

/// The registry's day for each name that it knows. At most one question a second.
fn expiry(env: &Env, names: &[String], limits: &Limits) -> Vec<Expiry> {
    let bootstrap = Bootstrap::builtin();
    let rdap = Rdap::new(env.http.as_ref(), &bootstrap, limits.clone());
    let mut found = Vec::new();
    for (index, name) in names.iter().enumerate() {
        if index > 0 {
            env.buy.pace.sleep(1);
        }
        if let Ok(RdapAnswer::Registered(registration)) = rdap.domain(name) {
            if let Some(expires) = registration.expires {
                found.push(Expiry { name: name.clone(), expires, seller: registration.registrar.map(|registrar| registrar.name) });
            }
        }
    }
    found
}

/// Runs `job`. Blocking: a worker thread calls it.
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    match job {
        Job::Load { env } | Job::Look { env } => load(&env, limits),
        Job::Keys { env } => Answer::Keys { found: [key_present(&env, Seller::Cloudflare), key_present(&env, Seller::Epik)] },
        Job::Key { env, seller, key } => {
            let (result, keep) = keep_key(&env, seller, &key, limits);
            Answer::Key { seller, result, keep }
        }
        Job::Forget { env, seller } => Answer::Forgotten { seller, result: forget_key(&env, seller) },
        Job::Check { env, seller, name } => {
            let result = flat(with_seat(&env, seller, limits, |seat| seat.quote(&name)));
            Answer::Checked { seller, name, result }
        }
        Job::Place { env, seller, order, shown } => {
            let name = order.name().to_string();
            let buy = place(&env, seller, &order, &shown, limits);
            Answer::Placed { seller, name, buy: Box::new(buy), books: read_books(&env, seller).ok() }
        }
        Job::Poll { env, seller, name } => {
            let result = poll(&env, seller, &name, limits);
            Answer::Polled { seller, result, books: read_books(&env, seller).ok() }
        }
        Job::Dismiss { env, seller, name } => {
            let store = env.buy.journal_in(&env.dir, seller);
            let result = dismiss_unknown(&Journal::new(store.as_ref()), &name);
            Answer::Dismissed { seller, result, books: read_books(&env, seller).ok() }
        }
        Job::Expiry { env, names } => Answer::Expiry { found: expiry(&env, &names, limits) },
        Job::Limits { env, settings, said } => {
            let result = write_limits(&env, &settings);
            Answer::Limits { settings, said, result }
        }
    }
}

#[cfg(test)]
#[path = "ws_buy_jobs_test.rs"]
mod tests;
