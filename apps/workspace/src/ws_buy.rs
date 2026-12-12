//! "Get a domain": the user has no domain and buys one with their own account at a seller
//! (Cloudflare or Epik). This file is the state of the flow and what its buttons do; the cards are
//! `ws_buy_page`, the confirmation sheet is `ws_buy_sheets`, the work that waits for the outside
//! world is `ws_buy_jobs`, and the rules of a purchase are the core crate's
//! (`azworkspace_core::registrar` and `registrar_epik`).
//!
//! **What the buttons never do.** A button never sends the call that buys a name. The one press that
//! can is "Buy ..." on the confirmation sheet: the sheet shows the exact name, the price with its
//! currency and the period, and that the account of the seller is charged; the press hands back what
//! was shown and the worker makes the confirmation from it. The core asks the seller for the price
//! again right before the call, writes the intent into the journal before the call, and sends the
//! call once. While a purchase is sent, waiting or not known, no other purchase can be made. A
//! lost answer is looked at by the name and is never bought again. A `202` is followed by a timer
//! that looks once every few seconds (no thread sleeps), and a look sends only a `GET`.
//!
//! The app takes no payment: the seller charges the user's own account. The key is the user's own
//! and is kept in the key store only; what is typed is in `BuyDrafts` (its `Debug` blanks it) until
//! a button takes it.

use std::fmt;

use azul_appkit::l10n::t;
use azworkspace_core::{
    admin_model::Action,
    checks::Level,
    providers::MAX_KEY_CHARS,
    registrar::{
        Buy, BuySettings, Followed, Intent, Looked, Money, Order, Quote, Receipt, RegState, Shown, EXPIRY_RED_DAYS, EXPIRY_YELLOW_DAYS, POLL_EVERY_SECS, POLL_FOR_SECS,
    },
    registrar_epik,
    stalwart_plan::Secret,
    timing::unix_from_iso,
    words::{Outcome, Words},
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{Act, Effect},
    ws_buy_jobs::{Answer, Env, Job, Keep},
    ws_jobs::{Next, WsJob},
    ws_lines::{Line, Place},
    ws_picker::Mode,
};

/// How often the names of the workspace are asked at the registry for their expiry: twice a day.
const EXPIRY_EVERY_SECS: i64 = 12 * 3600;

/// How many names of the workspace are asked for their expiry in one round.
const EXPIRY_NAMES: usize = 20;

/// The sellers the app buys from, in the order the page lists them.
pub(crate) static SELLERS: [Seller; 2] = [Seller::Cloudflare, Seller::Epik];

/// Who sells the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seller {
    Cloudflare,
    Epik,
}

impl Seller {
    /// The place of the seller in the arrays of the state.
    pub(crate) const fn index(self) -> usize {
        match self {
            Seller::Cloudflare => 0,
            Seller::Epik => 1,
        }
    }

    /// The name as the seller writes it. A name is not translated.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Seller::Cloudflare => "Cloudflare",
            Seller::Epik => "Epik",
        }
    }

    /// The short name in the ids of the page and in the state op.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            Seller::Cloudflare => "cloudflare",
            Seller::Epik => "epik",
        }
    }

    /// The file, in the folder of the workspace, that holds the journal of this seller.
    pub(crate) const fn journal_file(self) -> &'static str {
        match self {
            Seller::Cloudflare => "registrar-cloudflare.json",
            Seller::Epik => "registrar-epik.json",
        }
    }

    /// The page of the seller where the user looks at the account (it opens in the browser).
    pub(crate) const fn page_url(self) -> &'static str {
        match self {
            Seller::Cloudflare => "https://dash.cloudflare.com/",
            Seller::Epik => "https://www.epik.com/",
        }
    }
}

/// What is known of the key of a seller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeyState {
    /// Not looked at yet.
    Unknown,
    /// No key is kept.
    Missing,
    /// A key is kept and it may buy.
    Kept,
    /// The key that was typed can change DNS only. It was not kept.
    DnsOnly,
}

impl KeyState {
    /// What the state op calls it.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            KeyState::Unknown => "unknown",
            KeyState::Missing => "missing",
            KeyState::Kept => "kept",
            KeyState::DnsOnly => "dns-only",
        }
    }
}

/// The field that holds a text of this flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuyField {
    /// The key typed for the seller. In memory only.
    Key,
    /// The most one purchase may cost.
    PerPurchase,
    /// The most that may be spent in one day.
    PerDay,
}

/// The texts typed in this flow. `Debug` prints the key as `***`, whether it is filled or not.
#[derive(Clone, Default)]
pub(crate) struct BuyDrafts {
    pub(crate) key: String,
    /// The limit for one purchase, as typed.
    pub(crate) per_purchase: String,
    /// The limit for one day, as typed.
    pub(crate) per_day: String,
}

impl fmt::Debug for BuyDrafts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BuyDrafts").field("key", &"***").finish()
    }
}

impl BuyDrafts {
    /// The text of `field`.
    #[cfg(test)]
    pub(crate) fn get(&self, field: BuyField) -> &str {
        match field {
            BuyField::Key => &self.key,
            BuyField::PerPurchase => &self.per_purchase,
            BuyField::PerDay => &self.per_day,
        }
    }

    /// Keeps `text` as the text of `field`.
    pub(crate) fn set(&mut self, field: BuyField, text: &str) {
        match field {
            BuyField::Key => self.key = text.to_string(),
            BuyField::PerPurchase => self.per_purchase = text.to_string(),
            BuyField::PerDay => self.per_day = text.to_string(),
        }
    }
}

/// What lies over the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BuySheet {
    /// The confirmation of the purchase that is shown (`BuyUi::confirm`).
    Confirm,
}

/// What the state op calls the sheet.
pub(crate) fn name(sheet: &BuySheet) -> &'static str {
    match sheet {
        BuySheet::Confirm => "buy-confirm",
    }
}

/// The purchase the timer looks at: the seller accepted it and works on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Following {
    pub(crate) seller: Seller,
    pub(crate) name: String,
    /// When the looking began (seconds since 1970).
    pub(crate) since: i64,
    /// When the last look was made.
    pub(crate) last_poll: i64,
    /// How many looks in a row could not reach the seller.
    pub(crate) misses: u8,
}

/// One journal as read: what the app wrote down, and what it kept as a receipt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Books {
    pub(crate) intents: Vec<Intent>,
    pub(crate) receipts: Vec<Receipt>,
}

/// The day a name of the workspace runs out, as the registry or the seller says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Expiry {
    pub(crate) name: String,
    /// `2027-10-27T10:00:00Z`.
    pub(crate) expires: String,
    /// Who sold it, as the registry names the seller.
    pub(crate) seller: Option<String>,
}

/// What the flow holds while the window runs. Nothing of it is saved but what the core saves in
/// its journals.
#[derive(Clone, Debug)]
pub(crate) struct BuyUi {
    pub(crate) seller: Seller,
    pub(crate) keys: [KeyState; 2],
    /// The keys were looked for in the key store.
    pub(crate) keys_read: bool,
    /// The name that is asked at the seller.
    pub(crate) name: String,
    /// What the seller said about the name.
    pub(crate) quote: Option<(Seller, Quote)>,
    /// The purchase the confirmation shows.
    pub(crate) confirm: Option<(Seller, Order)>,
    /// The call that buys is on its way.
    pub(crate) sending: bool,
    pub(crate) following: Option<Following>,
    /// The journals, one for each seller, in the order of [`SELLERS`].
    pub(crate) books: [Books; 2],
    /// What the last purchase or look said, in words.
    pub(crate) said: Option<Words>,
    /// The journals were read since the window started.
    pub(crate) loaded: bool,
    pub(crate) settings: BuySettings,
    /// A key the key store would not keep, held for this run.
    pub(crate) session: Option<(Seller, Secret)>,
    /// The receipt shown at the top of the page: the purchase that ended in this run or in a look.
    pub(crate) receipt: Option<(Seller, Receipt)>,
    /// What the registry says about the names of the workspace.
    pub(crate) expiry: Vec<Expiry>,
    /// When the registry was asked last (seconds since 1970; 0: never).
    pub(crate) expiry_at: i64,
}

impl Default for BuyUi {
    fn default() -> BuyUi {
        BuyUi {
            seller: Seller::Cloudflare,
            keys: [KeyState::Unknown; 2],
            keys_read: false,
            name: String::new(),
            quote: None,
            confirm: None,
            sending: false,
            following: None,
            books: [Books::default(), Books::default()],
            said: None,
            loaded: false,
            settings: BuySettings::default(),
            session: None,
            receipt: None,
            expiry: Vec::new(),
            expiry_at: 0,
        }
    }
}

impl BuyUi {
    /// The purchase that is sent, waiting or not known, if there is one in a journal.
    pub(crate) fn open_intent(&self) -> Option<(Seller, &Intent)> {
        SELLERS.iter().find_map(|seller| self.books[seller.index()].intents.iter().find(|intent| intent.state.open()).map(|intent| (*seller, intent)))
    }

    /// How many purchases are open.
    pub(crate) fn open_count(&self) -> usize {
        self.books.iter().map(|books| books.intents.iter().filter(|intent| intent.state.open()).count()).sum()
    }

    /// Every receipt of the journals.
    pub(crate) fn receipts(&self) -> Vec<(Seller, &Receipt)> {
        SELLERS.iter().flat_map(|seller| self.books[seller.index()].receipts.iter().map(move |receipt| (*seller, receipt))).collect()
    }
}

/// What the buttons of "Get a domain" do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BuyAct {
    /// The window started: the journals are read and the purchases that may or may not have gone
    /// through are looked at.
    Load,
    /// The key store is asked which keys are kept.
    ReadKeys,
    /// A seller was chosen.
    Seller(Seller),
    /// The name that looks free is asked at the seller: its price and its state.
    Pick(String),
    /// The key typed is checked and kept.
    KeySave,
    /// The key of the seller is taken out of the key store.
    KeyForget(Seller),
    /// "Review and buy": the confirmation opens for the price on the page.
    Review,
    /// The button of the confirmation, with what the sheet showed.
    Buy(Shown),
    /// The confirmation is left.
    Cancel,
    /// One look at the purchase that waits (the timer, or "Look now").
    Poll,
    /// The purchases that may or may not have gone through are looked at again.
    LookAgain,
    /// The user looked at the account and the name is not there: the open purchase is closed.
    Dismiss(Seller, String),
    /// The page of the seller opens in the browser.
    OpenSeller(Seller),
    /// The name of a receipt goes into the workspace.
    UseName(String),
    /// The receipt is put away.
    CloseReceipt,
    /// The registry is asked when the names of the workspace run out.
    LookExpiry,
    /// The two limits as typed are cut into their range and kept in the folder of the workspace.
    LimitsSave,
}

impl BuyAct {
    /// The timer and the first look are no word of the user: they leave the last notice where it is.
    pub(crate) fn by_timer(&self) -> bool {
        matches!(self, BuyAct::Load | BuyAct::ReadKeys | BuyAct::Poll | BuyAct::LookExpiry)
    }
}

fn now_secs() -> i64 {
    i64::try_from(azul_appkit::update::unix_now()).unwrap_or(0)
}

fn env(ws: &Ws) -> Env {
    Env {
        http: ws.services.http.clone(),
        buy: ws.services.buy.clone(),
        keyring: ws.services.keyring.clone(),
        dir: ws.dir.clone(),
        settings: ws.buy.settings.clone(),
        session: ws.buy.session.clone(),
    }
}

/// The job as work for a worker.
fn job_of(job: Job) -> WsJob {
    WsJob::Buy(Box::new(job))
}

/// Starts `job` on a worker; `words` is the line that says what it is doing.
fn start(ws: &mut Ws, words: &str, job: Job, out: &mut Vec<Effect>) {
    crate::ws_actions::work(ws, words, job_of(job), out);
}

/// Starts `job` on a worker without a line at the foot: the timer's looks are not work the user asked for.
fn start_quietly(ws: &mut Ws, job: Job, out: &mut Vec<Effect>) {
    ws.running += 1;
    out.push(Effect::Job(Box::new(job_of(job))));
}

/// Why this person may not buy, when they may not. Somebody who is not in the workspace yet is the
/// first owner.
fn refused(ws: &Ws) -> Option<Words> {
    match ws.actor_role() {
        Some(role) if !role.allows(Action::ManageServers) => Some(Words::new("azworkspace-buy-not-allowed")),
        _ => None,
    }
}

/// The words that say a purchase is open or on its way, when it is.
fn open_words(ws: &Ws) -> Option<Words> {
    if let Some((seller, intent)) = ws.buy.open_intent() {
        return Some(Words::new("azworkspace-buy-open").arg("name", &intent.name).arg("seller", seller.name()));
    }
    (ws.buy.sending || ws.buy.following.is_some()).then(|| Words::new("azworkspace-buy-sending"))
}

/// The words of a state of a registration at `seller`.
pub(crate) fn state_words(seller: Seller, state: &RegState, name: &str) -> Words {
    match seller {
        Seller::Cloudflare => state.words(name),
        Seller::Epik => registrar_epik::state_words(state, name),
    }
}

/// The words that say the seller does not sell a premium name through the app.
pub(crate) fn premium_words(seller: Seller, name: &str) -> Words {
    Words::new(match seller {
        Seller::Cloudflare => "azworkspace-reg-premium-off",
        Seller::Epik => "azworkspace-epik-premium-api",
    })
    .arg("name", name)
}

/// The words that say the seller is still working after the time ran out.
fn timeout_words(seller: Seller, name: &str) -> Words {
    Words::new(match seller {
        Seller::Cloudflare => "azworkspace-reg-poll-timeout",
        Seller::Epik => "azworkspace-epik-poll-timeout",
    })
    .arg("name", name)
}

/// The text typed as a key, as a secret, or the words that say why it cannot be one.
///
/// # Errors
///
/// `azworkspace-buy-key-shape`: nothing, too long, or with a space or a control character in it.
pub(crate) fn typed_key(text: String) -> Outcome<Secret> {
    let secret = Secret::from_string(text);
    let trimmed = secret.expose().trim();
    if trimmed.is_empty() || trimmed.chars().count() > MAX_KEY_CHARS || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Words::new("azworkspace-buy-key-shape"));
    }
    if trimmed.len() == secret.expose().len() {
        Ok(secret)
    } else {
        Ok(Secret::new(trimmed))
    }
}

/// What the buttons of "Get a domain" do.
pub(crate) fn reduce(ws: &mut Ws, act: BuyAct, out: &mut Vec<Effect>) {
    match act {
        BuyAct::Load => load(ws, out),
        BuyAct::ReadKeys => {
            ws.buy.keys_read = true;
            start_quietly(ws, Job::Keys { env: env(ws) }, out);
        }
        BuyAct::Seller(seller) => {
            ws.buy.seller = seller;
            ws.buy.quote = None;
            ws.buy.said = None;
        }
        BuyAct::Pick(name) => pick(ws, &name, out),
        BuyAct::KeySave => key_save(ws, out),
        BuyAct::KeyForget(seller) => start(ws, "azworkspace-buy-busy-key", Job::Forget { env: env(ws), seller }, out),
        BuyAct::Review => review(ws),
        BuyAct::Buy(shown) => place(ws, shown, out),
        BuyAct::Cancel => {
            if matches!(ws.sheet, Sheet::Buy(_)) {
                ws.sheet = Sheet::None;
            }
            ws.buy.confirm = None;
        }
        BuyAct::Poll => {
            if let (Some(following), false) = (ws.buy.following.clone(), ws.buy.sending) {
                start_quietly(ws, Job::Poll { env: env(ws), seller: following.seller, name: following.name }, out);
            }
        }
        BuyAct::LookAgain => start(ws, "azworkspace-buy-busy-look", Job::Look { env: env(ws) }, out),
        BuyAct::Dismiss(seller, name) => start(ws, "azworkspace-buy-busy-look", Job::Dismiss { env: env(ws), seller, name }, out),
        BuyAct::OpenSeller(seller) => out.push(Effect::OpenUrl(seller.page_url().to_string())),
        BuyAct::UseName(name) => use_name(ws, &name, out),
        BuyAct::CloseReceipt => ws.buy.receipt = None,
        BuyAct::LookExpiry => look_expiry(ws, out),
        BuyAct::LimitsSave => limits_save(ws, out),
    }
}

/// What the Enter key does in a field of this flow.
pub(crate) fn enter(field: BuyField) -> Option<Act> {
    Some(Act::Buy(match field {
        BuyField::Key => BuyAct::KeySave,
        BuyField::PerPurchase | BuyField::PerDay => BuyAct::LimitsSave,
    }))
}

/// The limits as typed are checked, cut into their range (`BuySettings::clamped`), and kept. The
/// premium switch stays off: the app does not sell premium names.
fn limits_save(ws: &mut Ws, out: &mut Vec<Effect>) {
    if let Some(words) = refused(ws) {
        ws.notice = Some(words);
        return;
    }
    let typed = (Money::parse(ws.drafts.buy.per_purchase.trim()), Money::parse(ws.drafts.buy.per_day.trim()));
    let (Some(per_purchase), Some(per_day)) = typed else {
        ws.notice = Some(Words::new("azworkspace-buy-limit-shape"));
        return;
    };
    let wanted = BuySettings { currency: ws.buy.settings.currency.clone(), per_purchase, per_day, premium: false };
    let (settings, said) = wanted.clamped();
    let job = Job::Limits { env: env(ws), settings, said: said.into_iter().next() };
    start(ws, "azworkspace-buy-busy-limits", job, out);
}

/// The limits are kept: they are what the next purchase is held to, and what the fields show.
fn limits_apply(ws: &mut Ws, settings: BuySettings) {
    ws.drafts.buy.per_purchase = settings.per_purchase.to_string();
    ws.drafts.buy.per_day = settings.per_day.to_string();
    ws.buy.settings = settings;
}

/// The limits as read from the folder of the workspace. The fields show the limits in force unless
/// the user is typing in them.
fn limits_loaded(ws: &mut Ws, read: Outcome<Option<BuySettings>>) {
    match read {
        Ok(Some(settings)) => ws.buy.settings = settings,
        Ok(None) => {}
        Err(words) => ws.notice = Some(words),
    }
    if ws.drafts.buy.per_purchase.is_empty() {
        ws.drafts.buy.per_purchase = ws.buy.settings.per_purchase.to_string();
    }
    if ws.drafts.buy.per_day.is_empty() {
        ws.drafts.buy.per_day = ws.buy.settings.per_day.to_string();
    }
}

/// The journals are read, and the purchases that are open are looked at (by name; nothing is bought).
fn load(ws: &mut Ws, out: &mut Vec<Effect>) {
    ws.buy.loaded = true;
    start_quietly(ws, Job::Load { env: env(ws) }, out);
}

/// The name that looks free is asked at the chosen seller, when its key is kept. Without a key the
/// page asks for one.
fn pick(ws: &mut Ws, name: &str, out: &mut Vec<Effect>) {
    if let Some(words) = refused(ws) {
        ws.notice = Some(words);
        return;
    }
    ws.buy.name = name.trim().to_ascii_lowercase();
    ws.buy.quote = None;
    ws.buy.said = None;
    let seller = ws.buy.seller;
    if ws.buy.keys[seller.index()] != KeyState::Kept || ws.buy.name.is_empty() {
        return;
    }
    let job = Job::Check { env: env(ws), seller, name: ws.buy.name.clone() };
    start(ws, "azworkspace-buy-busy-check", job, out);
}

/// The key typed is checked at the seller and kept in the key store. The text leaves the draft at once.
fn key_save(ws: &mut Ws, out: &mut Vec<Effect>) {
    let seller = ws.buy.seller;
    let typed = std::mem::take(&mut ws.drafts.buy.key);
    match typed_key(typed) {
        Ok(key) => {
            ws.notice = None;
            start(ws, "azworkspace-buy-busy-key", Job::Key { env: env(ws), seller, key }, out);
        }
        Err(words) => ws.notice = Some(words),
    }
}

/// "Review and buy": the confirmation opens for the price the seller gave, when the seller would sell it.
fn review(ws: &mut Ws) {
    if let Some(words) = refused(ws).or_else(|| open_words(ws)) {
        ws.notice = Some(words);
        return;
    }
    let Some((seller, quote)) = ws.buy.quote.clone() else { return };
    match Order::from_quote(&quote, &ws.buy.settings) {
        Ok(order) => {
            ws.buy.confirm = Some((seller, order));
            ws.sheet = Sheet::Buy(BuySheet::Confirm);
        }
        // the core's words for a premium name are Cloudflare's: Epik has its own
        Err(words) if words.key == "azworkspace-reg-premium-off" => ws.buy.said = Some(premium_words(seller, &quote.name)),
        Err(words) => ws.buy.said = Some(words),
    }
}

/// The button of the confirmation sheet. Nothing is sent unless the sheet is open, a purchase is on
/// it, nobody's purchase is open, and what was on the screen is what the order says.
fn place(ws: &mut Ws, shown: Shown, out: &mut Vec<Effect>) {
    if !matches!(ws.sheet, Sheet::Buy(BuySheet::Confirm)) {
        return;
    }
    let Some((seller, order)) = ws.buy.confirm.clone() else { return };
    if let Some(words) = refused(ws).or_else(|| open_words(ws)) {
        ws.notice = Some(words);
        return;
    }
    if shown != order.shown() {
        ws.notice = Some(Words::new("azworkspace-buy-mismatch").arg("name", order.name()));
        return;
    }
    // from here on there is no second press: the sheet is gone and the purchase is sent
    ws.buy.sending = true;
    ws.buy.confirm = None;
    // whatever comes back, the price is asked again before the next try
    ws.buy.quote = None;
    ws.buy.said = None;
    ws.buy.receipt = None;
    ws.notice = None;
    ws.sheet = Sheet::None;
    let job = Job::Place { env: env(ws), seller, order: Box::new(order), shown };
    start(ws, "azworkspace-buy-busy-buy", job, out);
}

/// The name of a receipt goes into the workspace: on the first setup the page looks up who keeps
/// its DNS, elsewhere the domain is added as if it was typed.
fn use_name(ws: &mut Ws, name: &str, out: &mut Vec<Effect>) {
    if !ws.buy.receipts().iter().any(|(_, receipt)| receipt.name == name) {
        return;
    }
    ws.drafts.domain = name.to_string();
    ws.buy.receipt = None;
    if ws.onboarding_open {
        ws.onboard.picker.mode = Mode::List;
        out.extend(crate::ws_actions::reduce(ws, Act::QuickAddress));
    } else {
        out.extend(crate::ws_actions::reduce(ws, Act::AddDomain));
    }
}

/// The registry is asked when the names of the workspace run out.
fn look_expiry(ws: &mut Ws, out: &mut Vec<Effect>) {
    ws.buy.expiry_at = now_secs();
    let names: Vec<String> = ws.workspace.domains.iter().take(EXPIRY_NAMES).map(|domain| domain.name.clone()).collect();
    if !names.is_empty() {
        start_quietly(ws, Job::Expiry { env: env(ws), names }, out);
    }
}

/// Whether the buy cards are on a page that is open now.
pub(crate) fn offer_visible(ws: &Ws) -> bool {
    if ws.onboarding_open {
        return ws.workspace.onboarding.page == azworkspace_core::admin_model::Page::WebAddress && ws.onboard.picker.mode == Mode::NoDomain;
    }
    ws.section == crate::ws_nav::Section::Domains
}

/// What the window asks for by itself: the journals once, the keys when the cards are on the page,
/// a look at the purchase that waits every few seconds, the expiry twice a day. A sample run never
/// does any of it by itself.
pub(crate) fn due(ws: &Ws, now: u64) -> Option<BuyAct> {
    if ws.services.sample_dns.is_some() || ws.running > 0 {
        return None;
    }
    // The first look reads the keys of the sellers for a purchase that is open: it waits for the person.
    if !ws.services.keys_ready() {
        return None;
    }
    if !ws.buy.loaded {
        return Some(BuyAct::Load);
    }
    let now = i64::try_from(now).unwrap_or(i64::MAX);
    if let Some(following) = &ws.buy.following {
        let every = i64::try_from(POLL_EVERY_SECS).unwrap_or(i64::MAX);
        return (!ws.buy.sending && now.saturating_sub(following.last_poll) >= every).then_some(BuyAct::Poll);
    }
    if offer_visible(ws) && !ws.buy.keys_read {
        return Some(BuyAct::ReadKeys);
    }
    let due_expiry = !ws.onboarding_open && !ws.workspace.domains.is_empty() && now.saturating_sub(ws.buy.expiry_at) >= EXPIRY_EVERY_SECS;
    due_expiry.then_some(BuyAct::LookExpiry)
}

// ---- the answers ----

/// The purchase of `name` at `seller` is looked at by the timer from now on, if it is not yet.
fn follow(ws: &mut Ws, seller: Seller, name: &str) {
    if ws.buy.following.is_none() {
        let now = now_secs();
        ws.buy.said = None;
        ws.buy.following = Some(Following { seller, name: name.to_string(), since: now, last_poll: now, misses: 0 });
    }
}

/// The purchase ended in a receipt.
fn bought(ws: &mut Ws, seller: Seller, receipt: Receipt) {
    ws.buy.said = None;
    ws.buy.following = None;
    ws.buy.quote = None;
    ws.notice = None;
    ws.log(azul_appkit::update::unix_now(), Words::new("azworkspace-buy-bought").arg("name", &receipt.name).arg("seller", seller.name()));
    ws.buy.receipt = Some((seller, receipt));
}

/// What looking at an open purchase found.
fn looked(ws: &mut Ws, seller: Seller, intent: &Intent, found: Looked) {
    match found {
        Looked::Registered(receipt) => bought(ws, seller, receipt),
        Looked::Waiting(state @ (RegState::ActionRequired | RegState::Blocked)) => ws.buy.said = Some(state_words(seller, &state, &intent.name)),
        Looked::Waiting(_) => follow(ws, seller, &intent.name),
        Looked::Failed(words) | Looked::DoNotKnow(words) | Looked::Unreachable(words) => ws.buy.said = Some(words),
    }
}

/// The journals as read, and what the look at the open purchases found.
fn loaded(ws: &mut Ws, books: [Result<Books, Words>; 2], found: Vec<(Seller, Intent, Looked)>, limits: Outcome<Option<BuySettings>>) {
    limits_loaded(ws, limits);
    for (index, read) in books.into_iter().enumerate() {
        match read {
            Ok(read) => ws.buy.books[index] = read,
            Err(words) => ws.buy.said = Some(words),
        }
    }
    for (seller, intent, result) in found {
        looked(ws, seller, &intent, result);
    }
}

/// What the check of the name at the seller found.
fn checked(ws: &mut Ws, seller: Seller, name: &str, result: Result<Quote, Words>) {
    if seller != ws.buy.seller || name != ws.buy.name {
        return;
    }
    match result {
        Ok(quote) => ws.buy.quote = Some((seller, quote)),
        Err(words) => ws.buy.said = Some(words),
    }
}

/// What the check of a typed key came to.
fn key_answer(ws: &mut Ws, seller: Seller, result: Result<KeyState, Words>, keep: Keep, next: &mut Next) {
    if let Keep::NotKept(words, secret) = keep {
        ws.buy.session = Some((seller, secret));
        ws.notice = Some(words);
    }
    match result {
        Ok(state) => {
            ws.buy.keys[seller.index()] = state;
            if state == KeyState::Kept && seller == ws.buy.seller && !ws.buy.name.is_empty() {
                next.jobs.push(job_of(Job::Check { env: env(ws), seller, name: ws.buy.name.clone() }));
            }
        }
        Err(words) => {
            ws.buy.keys[seller.index()] = KeyState::Missing;
            ws.notice = Some(words);
        }
    }
}

/// What the call that buys the name came to.
fn placed(ws: &mut Ws, seller: Seller, name: &str, buy: Buy, next: &mut Next) {
    ws.buy.sending = false;
    match buy {
        Buy::Registered(receipt) => bought(ws, seller, receipt),
        Buy::Waiting(state @ (RegState::ActionRequired | RegState::Blocked)) => ws.buy.said = Some(state_words(seller, &state, name)),
        // the seller took it: from here on the app only looks
        Buy::Waiting(_) => follow(ws, seller, name),
        Buy::PriceChanged(fresh) => price_changed(ws, seller, fresh),
        Buy::NotAvailable(_) => {
            ws.buy.quote = None;
            ws.buy.said = Some(Words::new("azworkspace-buy-gone").arg("name", name));
        }
        Buy::Refused(words) | Buy::Failed(words) => ws.buy.said = Some(words),
        Buy::Unknown(words) => {
            // the answer was lost: the name is looked at, and nothing is sent again
            ws.buy.said = Some(words);
            next.jobs.push(job_of(Job::Look { env: env(ws) }));
        }
    }
}

/// The seller changed the price after the page showed it: nothing was bought, the confirmation
/// opens again with the new price and the user is asked again.
fn price_changed(ws: &mut Ws, seller: Seller, fresh: Quote) {
    let (price, currency) = fresh.price.as_ref().map(|price| (price.registration.to_string(), price.currency.clone())).unwrap_or_default();
    let words = Words::new("azworkspace-buy-price-changed").arg("name", &fresh.name).arg("price", price).arg("currency", currency);
    ws.buy.quote = Some((seller, fresh.clone()));
    match Order::from_quote(&fresh, &ws.buy.settings) {
        Ok(order) => {
            ws.buy.confirm = Some((seller, order));
            ws.sheet = Sheet::Buy(BuySheet::Confirm);
            ws.notice = Some(words);
        }
        Err(refusal) => ws.buy.said = Some(refusal),
    }
}

/// What one look at the purchase that waits came to.
fn polled(ws: &mut Ws, seller: Seller, result: Outcome<Option<Followed>>) {
    let now = now_secs();
    match result {
        Ok(None) => {
            let waited = ws.buy.following.as_mut().map(|following| {
                following.last_poll = now;
                following.misses = 0;
                (following.name.clone(), now.saturating_sub(following.since))
            });
            let limit = i64::try_from(POLL_FOR_SECS).unwrap_or(i64::MAX);
            if let Some((name, _)) = waited.filter(|(_, seconds)| *seconds >= limit) {
                ws.buy.following = None;
                ws.buy.said = Some(timeout_words(seller, &name));
            }
        }
        Ok(Some(Followed::Registered(receipt))) => bought(ws, seller, receipt),
        Ok(Some(Followed::NeedsYou(state))) => {
            let name = ws.buy.following.take().map(|following| following.name).unwrap_or_default();
            ws.buy.said = Some(state_words(seller, &state, &name));
        }
        Ok(Some(Followed::Failed(words) | Followed::TimedOut(words) | Followed::Unreachable(words))) => {
            ws.buy.following = None;
            ws.buy.said = Some(words);
        }
        // the seller could not be asked: three looks in a row stop the timer, the intent stays open
        Err(words) => {
            let stop = ws.buy.following.as_mut().is_some_and(|following| {
                following.last_poll = now;
                following.misses = following.misses.saturating_add(1);
                following.misses >= 3
            });
            if stop {
                ws.buy.following = None;
                ws.buy.said = Some(words);
            }
        }
    }
}

/// Puts an answer into the state.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    let mut next = Next::default();
    match answer {
        Answer::Loaded { books, looked: found, limits } => loaded(ws, *books, found, limits),
        Answer::Keys { found } => {
            for (index, present) in found.into_iter().enumerate() {
                match present {
                    Ok(true) => ws.buy.keys[index] = KeyState::Kept,
                    Ok(false) => ws.buy.keys[index] = KeyState::Missing,
                    Err(words) => {
                        ws.buy.keys[index] = KeyState::Missing;
                        ws.notice = Some(words);
                    }
                }
            }
        }
        Answer::Key { seller, result, keep } => key_answer(ws, seller, result, keep, &mut next),
        Answer::Forgotten { seller, result } => match result {
            Ok(()) => {
                if ws.buy.session.as_ref().is_some_and(|(held, _)| *held == seller) {
                    ws.buy.session = None;
                }
                ws.buy.keys[seller.index()] = KeyState::Missing;
                ws.buy.quote = None;
                ws.notice = Some(Words::new("azworkspace-buy-key-forgotten").arg("seller", seller.name()));
            }
            Err(words) => ws.notice = Some(words),
        },
        Answer::Checked { seller, name, result } => checked(ws, seller, &name, result),
        Answer::Placed { seller, name, buy, books } => {
            if let Some(books) = books {
                ws.buy.books[seller.index()] = books;
            }
            placed(ws, seller, &name, *buy, &mut next);
        }
        Answer::Polled { seller, result, books } => {
            if let Some(books) = books {
                ws.buy.books[seller.index()] = books;
            }
            polled(ws, seller, result);
        }
        Answer::Dismissed { seller, result, books } => {
            if let Some(books) = books {
                ws.buy.books[seller.index()] = books;
            }
            match result {
                Ok(0) => ws.notice = Some(Words::new("azworkspace-buy-dismiss-none")),
                Ok(_) => {
                    ws.buy.said = None;
                    ws.notice = Some(Words::new("azworkspace-buy-dismissed"));
                }
                Err(words) => ws.notice = Some(words),
            }
        }
        Answer::Expiry { found } => ws.buy.expiry = found,
        Answer::Limits { settings, said, result } => match result {
            Ok(()) => {
                limits_apply(ws, settings);
                ws.notice = Some(said.unwrap_or_else(|| Words::new("azworkspace-buy-limits-saved")));
            }
            Err(words) => ws.notice = Some(words),
        },
    }
    next
}

// ---- the lines about the names that run out ----

/// The yellow line 60 days before a name runs out, the red one 14 days before and after (the same
/// days as the core's line for a receipt), for the name of a domain of the workspace. `None` while
/// the day is further away than 60 days or is not a date.
pub(crate) fn expiry_line(found: &Expiry, now: i64) -> Option<(Level, Words)> {
    let expires = unix_from_iso(&found.expires)?;
    let days = expires.saturating_sub(now).div_euclid(86_400);
    let date = found.expires.get(..10).unwrap_or_default();
    // the sentence ends with the name of the registrar: the full stop of "Inc." is the sentence's
    let seller = found.seller.as_deref().map(|name| name.trim().trim_end_matches('.').trim_end()).filter(|name| !name.is_empty()).map_or_else(|| t("azworkspace-buy-seller-unknown"), str::to_string);
    let words = |key: &str| Words::new(key).arg("name", &found.name).arg("days", days.max(0)).arg("date", date).arg("seller", &seller);
    if days < 0 {
        Some((Level::Fail, words("azworkspace-buy-expired")))
    } else if days <= EXPIRY_RED_DAYS {
        Some((Level::Fail, words("azworkspace-buy-expires-red")))
    } else if days <= EXPIRY_YELLOW_DAYS {
        Some((Level::Warn, words("azworkspace-buy-expires-yellow")))
    } else {
        None
    }
}

/// The days the registry or a receipt gives for each name of the workspace: the registry's answer
/// first, then the expiry of a receipt for a name that the registry did not give.
pub(crate) fn expiries(ws: &Ws) -> Vec<Expiry> {
    let mut found: Vec<Expiry> = ws.buy.expiry.iter().filter(|entry| ws.workspace.domain(&entry.name).is_some()).cloned().collect();
    for (seller, receipt) in ws.buy.receipts() {
        if found.iter().any(|entry| entry.name == receipt.name) || ws.workspace.domain(&receipt.name).is_none() {
            continue;
        }
        if let Some(expires) = &receipt.expires_at {
            found.push(Expiry { name: receipt.name.clone(), expires: expires.clone(), seller: Some(seller.name().to_string()) });
        }
    }
    found
}

/// The line about one name of the workspace, when it runs out soon (the row of the domain shows it).
pub(crate) fn expiry_of(ws: &Ws, domain: &str) -> Option<(Level, Words)> {
    let found = expiries(ws).into_iter().find(|entry| entry.name == domain)?;
    expiry_line(&found, now_secs())
}

/// The expiry of the names of the workspace, as lines to look at (the row of the domain turns
/// yellow or red with them).
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let now = now_secs();
    expiries(ws)
        .iter()
        .filter_map(|found| {
            let (level, words) = expiry_line(found, now)?;
            Some(Line { id: format!("domain:{}:expiry", found.name), level, source: found.name.clone(), words, fix: None, place: Place::Domain(found.name.clone()) })
        })
        .collect()
}

#[cfg(test)]
#[path = "ws_buy_test.rs"]
mod tests;
