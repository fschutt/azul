//! The "Add drive" dialog as data (no azul types: tested without a window). Two choices first:
//!
//! - **Buy storage**: first, while the buyer has declared none, "Where do you live?" (the
//!   country guessed from the locale, a searchable list; remembered on this computer only).
//!   Then Azlin's storage tiers from the token server (`GET /v1/tiers?country=`), each with its
//!   size and price in the country's currency, monthly or yearly; on a development token server
//!   "Create test drive" (a drive without payment), everywhere "Buy". With the token server's
//!   payment options (`GET /v1/checkout/options`, narrowed by azlin-pay's registry) Buy storage
//!   shows a pill per payment method the server offers for that country and period, in the
//!   country's order, each saying where the payer finishes; the chosen one's notes (what it
//!   tells about the payer) and the details its provider wants from the app; the consent the
//!   order needs; and Buy runs azlin-pay's checkout machine: the provider's hosted fields in a
//!   popover, its hosted page, or the system browser. Without them (an older token server) the v1 checkout's
//!   payment page opens in the browser. Either way the dialog waits for the drive (the claim).
//! - **Connect data source**: the sources of azlin-storage's catalog this build can open, in
//!   their groups (S3-compatible storage and a folder on this computer always; OpenDAL's
//!   services with the feature `opendal`; databases as tables with `sql`), then the chosen
//!   source's form - generated from its fields - with "Test connection" and "Add drive".
//!
//! The dialog's view is `ui_add_drive`; what its buttons start is in `actions`. `Debug` never
//! shows a typed secret.

use std::{
    fmt,
    sync::{atomic::AtomicBool, Arc},
};

use azcloud_kit::{
    azlin_contract::{Cents, NotAVatId, VatId},
    PendingCheckout, Quote, Tier, Tiers,
};
use azul_appkit::l10n::{t, t_args, Arg};
use azul_pay::{
    identity::{Payer, PayerField},
    offer::Offer,
    pills::{self, Choice, Pill, PillContext},
    registry::{Method, SurfaceKind},
    surface::Look,
    State as PayState,
};
use azul_storage::{
    catalog::{self, Backend, FieldKind, FormValues, NewDrive, ServiceGroup, ServiceSpec},
    config::{DriveEntry, DriveLocation},
    oauth::{self, OAuthProvider, Tokens},
};

use crate::{
    operators::{OperatorsPage, Row},
    sign_in::{PendingSignIn, SignInStep},
};

/// The name a bought drive gets unless the user types another.
pub(crate) const DEFAULT_CLOUD_NAME: &str = "Azlin Storage";

/// The dialog's pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AddPage {
    /// Buy storage or Connect data source.
    Choose,
    /// The tiers and their prices.
    Buy,
    /// The sources, in their groups.
    Sources,
    /// One source's form.
    Form,
    /// Buy storage's "Redeem voucher": its code, then the new drive it buys.
    Voucher,
    /// "Pick up a paid drive with a claim code" (cash by post, on another computer than the
    /// one that bought it): the code, the drive's name.
    ClaimCode,
    /// Buy storage's first question, "Where do you live?": the search and the country list.
    Country,
    /// The storage operators of this computer beside Azlin ([`crate::operators`]).
    Operators,
    /// A storage of azlin/1 by its address, and an account there ([`crate::storage_page`]).
    #[cfg(feature = "encryption")]
    Storage,
}

/// The tier list of Buy storage.
#[derive(Clone, Debug)]
pub(crate) enum TiersState {
    /// Not asked for yet.
    NotLoaded,
    /// Asked for; the answer is on its way.
    Loading,
    Loaded(Tiers),
    /// Why there is none (asked again with "Try again").
    Failed(String),
    /// The token server refused this buyer the tiers (a country Azlin does not sell to), in
    /// the window's language: asking again does not help, so nothing offers it.
    Refused(String),
}

/// The periods Buy storage offers for the chosen tier: a month or a year, as the tier is sold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Periods {
    /// A month or a year: the "Pay yearly" switch.
    MonthOrYear,
    /// Only by the year (a yearly-only tier): no switch, the year's price.
    YearOnly,
    /// Only by the month: no switch, the month's price.
    MonthOnly,
}

/// What Buy storage is doing.
#[derive(Clone, Debug)]
pub(crate) enum BuyStep {
    Idle,
    /// A development server signs up a test drive.
    Creating,
    /// The checkout is being made.
    StartingCheckout,
    /// The payment page is open in the browser; the dialog polls the checkout until the drive
    /// is there (`cancel` stops the polling).
    Paying {
        checkout_id: String,
        cancel: Arc<AtomicBool>,
    },
}

/// The dialog.
pub(crate) struct AddDialog {
    pub page: AddPage,
    /// The page for a code was opened for a join code (a drive whose keys this computer does not have): it says nothing of paid drives.
    pub join: bool,
    /// Which opening of a dialog this is: a job's answer for an older one is dropped.
    pub serial: u64,

    // ---- Connect data source ----
    /// The chosen source (a catalog id).
    pub service: Option<&'static str>,
    /// The drive's name.
    pub name: String,
    /// The form's values by field key (the secrets too, while typed).
    pub values: FormValues,
    /// The drive whose keys are typed in again (its keyring entry is gone).
    pub editing: Option<String>,
    /// A connection test is running.
    pub testing: bool,
    /// The last test's sentence: `Ok` it worked, `Err` why not.
    pub tested: Option<Result<String, String>>,
    /// What to fix before the drive can be added (shown under the form).
    pub error: String,

    // ---- Buy storage ----
    pub tiers: TiersState,
    /// The chosen tier, an index of the list.
    pub tier: usize,
    /// "Pay yearly" is on (else monthly) - for a tier sold both ways ([`AddDialog::periods`]);
    /// a tier sold one way only is bought that way whatever it says.
    pub yearly: bool,
    /// The bought drive's name.
    pub buy_name: String,
    pub step: BuyStep,
    /// Buy storage's status line: what it is doing, or why it stopped.
    pub notice: String,

    // ---- Buy storage's payment (azlin-pay) ----
    /// The token server's payment options.
    pub offer: OfferState,
    /// The pill chosen (by its method); `None`: the default pill.
    pub pill: Option<Method>,
    /// The provider chosen in a pill of two (an index of the offer's providers).
    pub pill_provider: Option<usize>,
    /// The buyer's declared country of residence (ISO alpha-2; empty until declared): the
    /// tiers' currency, the methods the server offers, the VAT country. Remembered on this
    /// computer only.
    pub country: String,
    /// The country picker's search, as typed.
    pub country_query: String,
    /// The country picked in the picker and not confirmed yet (first the guess from the locale).
    pub country_pick: Option<&'static str>,
    /// The VAT number of a business, as typed (empty: a person buys). It may be a person's number: never
    /// printed.
    pub vat_id: String,
    /// What the payer typed for a method whose provider wants the details from the app: sent
    /// once with the checkout ([`Self::take_payer`]), never printed.
    pub payer: Payer,
    /// The consent the order needs is ticked.
    pub consent: bool,
    /// The checkout's state machine.
    pub pay: PayState,
    /// The cardholder name typed in the popover (personal data: never printed).
    pub card_name: String,
    /// The checkout the machine runs, as the keyring's list keeps it (what the poll asks with).
    pub kept: Option<PendingCheckout>,
    /// What the checkout in hand charges, from its own answer: the popover says THIS, never a
    /// price from the offer or the tier list.
    pub charge: Option<Cents>,
    /// The order button the machine's last order came from was "Pay with cash by post" (else
    /// Buy): an order that waited for the checkout in flight goes on as it was asked.
    pub cash_order: bool,
    /// The look the fields page should take (`flora-light`, `flat-dark`).
    pub look_name: String,
    /// "Redeem voucher"'s code, as typed.
    pub voucher_code: String,
    /// "Pick up a paid drive with a claim code"'s code, as typed (a secret: never printed).
    pub claim_code: String,

    // ---- Connect data source: a consumer cloud's sign-in (`sign_in`) ----
    /// What the form shows of its sign-in.
    pub sign_in: SignInStep,
    /// The sign-in under way (its PKCE verifier and state: never printed).
    pub pending_sign_in: Option<PendingSignIn>,
    /// The token endpoint the drive keeps when it was signed in at another one than its
    /// provider's (a test's); `None`: the provider's own.
    pub token_url: Option<String>,
    /// Renew: the drive whose next months (or another tier) Buy storage orders; `None` for a
    /// new drive.
    pub renew: Option<crate::renewals::RenewFor>,
    /// The tiers closed for now (the list's `unavailable`): each with "Notify me".
    pub closed: Vec<String>,

    // ---- Storage operators ----
    pub operators: OperatorsPage,
    /// "Other storage".
    #[cfg(feature = "encryption")]
    pub storage: crate::storage_page::StoragePage,
    /// Whose storage Buy storage sells; `None`: Azlin's.
    pub operator: Option<Row>,
}

/// Whether the v1 payment page may stand in for the payment options: a token server on this
/// computer (the development server speaks it for its mock provider) and no other. A production
/// token server whose options call fails, or has no such route, is "Try again" - never a weaker
/// page (X-AR5b-19).
#[must_use]
pub(crate) fn v1_page_allowed(token_url: &str) -> bool {
    azul_pay::OfferContext::for_token_url(token_url).fakes
}

/// The surfaces AzDrive can show: the popover's hosted fields, a hosted page in the web view,
/// the system browser, paper (cash by post's pages: no native sheet, no native IBAN field yet).
pub(crate) const PAY_SURFACES: &[SurfaceKind] = &[
    SurfaceKind::PopoverFields,
    SurfaceKind::WebviewPage,
    SurfaceKind::SystemBrowser,
    SurfaceKind::Paper,
];

/// The token server's payment options for Buy storage.
// One of these lives in the open Add drive dialog and is replaced whole when the offer arrives; boxing the offer
// would only put a pointer in front of every reader.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub(crate) enum OfferState {
    NotLoaded,
    Loading,
    /// The token server on this computer has none: the v1 checkout, a payment page in the
    /// browser. A production token server without the route is [`OfferState::Failed`], not this
    /// (X-AR5b-19): the v1 page is a development server's.
    Legacy,
    Loaded(Offer),
    /// Why there are none: the call failed, or a production token server answered no such route.
    /// Buy storage asks again ("Try again"); it does not fall back to a weaker page.
    Failed(String),
    /// The token server refused this buyer, in its own sentence (a country it does not serve):
    /// nothing can be bought.
    Refused(String),
}

impl fmt::Debug for AddDialog {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secrets: Vec<&str> = self
            .spec()
            .map(|s| s.secret_keys().collect())
            .unwrap_or_default();
        let values: Vec<(&str, &str)> = self
            .values
            .iter()
            .map(|(k, v)| {
                let shown = if secrets.contains(&k.as_str()) {
                    "<hidden>"
                } else {
                    v.as_str()
                };
                (k.as_str(), shown)
            })
            .collect();
        f.debug_struct("AddDialog")
            .field("page", &self.page)
            .field("serial", &self.serial)
            .field("service", &self.service)
            .field("name", &self.name)
            .field("values", &values)
            .field("editing", &self.editing)
            .field("testing", &self.testing)
            .field("tested", &self.tested)
            .field("error", &self.error)
            .field("tiers", &self.tiers)
            .field("tier", &self.tier)
            .field("yearly", &self.yearly)
            .field("step", &self.step)
            .field("offer", &self.offer)
            .field("pill", &self.pill)
            .field("pill_provider", &self.pill_provider)
            .field("country", &self.country)
            .field("country_query", &self.country_query)
            .field("country_pick", &self.country_pick)
            .field("payer", &self.payer)
            .field("consent", &self.consent)
            .field("pay", &self.pay)
            .field("card_name", &"<hidden>")
            .field("claim_code", &"<hidden>")
            .field("sign_in", &self.sign_in)
            .field("pending_sign_in", &self.pending_sign_in)
            .field("token_url", &self.token_url)
            .field("renew", &self.renew)
            .field("operator", &self.operator)
            .finish_non_exhaustive()
    }
}

impl AddDialog {
    /// A new dialog on its two choices.
    #[must_use]
    pub(crate) fn new(serial: u64) -> Self {
        AddDialog {
            page: AddPage::Choose,
            serial,
            service: None,
            name: String::new(),
            values: FormValues::new(),
            editing: None,
            testing: false,
            tested: None,
            error: String::new(),
            tiers: TiersState::NotLoaded,
            tier: 0,
            yearly: false,
            buy_name: DEFAULT_CLOUD_NAME.to_string(),
            step: BuyStep::Idle,
            notice: String::new(),
            join: false,
            offer: OfferState::NotLoaded,
            pill: None,
            pill_provider: None,
            country: String::new(),
            country_query: String::new(),
            country_pick: None,
            vat_id: String::new(),
            payer: Payer::default(),
            consent: false,
            pay: PayState::Choosing,
            card_name: String::new(),
            kept: None,
            charge: None,
            cash_order: false,
            look_name: String::from("flat-light"),
            voucher_code: String::new(),
            claim_code: String::new(),
            sign_in: SignInStep::Idle,
            pending_sign_in: None,
            token_url: None,
            renew: None,
            closed: Vec::new(),
            operators: OperatorsPage::default(),
            #[cfg(feature = "encryption")]
            storage: crate::storage_page::StoragePage::default(),
            operator: None,
        }
    }

    /// The place of the token server Buy storage asks ([`crate::way`]): the chosen operator's, else `run`, the one of
    /// this run.
    #[must_use]
    pub(crate) fn place(&self, run: Option<&str>) -> Option<String> {
        match &self.operator {
            Some(operator) => Some(crate::way::place_of(&operator.id)),
            None => run.map(String::from),
        }
    }

    /// The address of that token server: its payment pages are on it.
    #[must_use]
    pub(crate) fn address<'a>(&'a self, run: Option<&'a str>) -> &'a str {
        match &self.operator {
            Some(operator) => &operator.address,
            None => run.unwrap_or_default(),
        }
    }

    /// Buy storage sells the storage of `operator` from now on (`None`: Azlin's): its own tiers, prices and payments.
    pub(crate) fn set_operator(&mut self, operator: Option<Row>) {
        if self.operator == operator {
            return;
        }
        self.operator = operator;
        self.tiers = TiersState::NotLoaded;
        self.tier = 0;
        self.closed.clear();
        self.offer = OfferState::NotLoaded;
        self.pill = None;
        self.pill_provider = None;
        self.payer = Payer::default();
        self.consent = false;
        // A voucher is one seller's, and so is the name a new drive gets.
        self.voucher_code.clear();
        if self.renew.is_none() {
            self.name_new_drive();
        }
    }

    /// The name a new drive gets when the person types none: its seller's.
    fn name_new_drive(&mut self) {
        self.buy_name = match &self.operator {
            Some(operator) => operator.name.clone(),
            None => DEFAULT_CLOUD_NAME.to_string(),
        };
    }

    /// Whether `order` was made at the seller of this dialog.
    #[must_use]
    pub(crate) fn sold(&self, order: &PendingCheckout) -> bool {
        order.operator() == self.operator.as_ref().map(|operator| operator.id.as_str())
    }

    /// A new order asks first about the one of `open` whose payment may be under way - at the same seller. An operator that
    /// does not answer any more stops no order at another one.
    pub(crate) fn take_open_order(&mut self, open: &[PendingCheckout]) {
        self.kept = open.iter().find(|order| self.sold(order)).cloned();
        self.pay = match &self.kept {
            Some(order) => PayState::InFlight { checkout_id: order.checkout_id.clone() },
            None => PayState::Choosing,
        };
    }

    /// The page "Other storage".
    #[cfg(feature = "encryption")]
    pub(crate) fn choose_storage(&mut self) {
        self.page = AddPage::Storage;
        self.notice.clear();
    }

    /// The page "Storage operators".
    pub(crate) fn choose_operators(&mut self) {
        self.page = AddPage::Operators;
        self.notice.clear();
    }

    /// "New drive" at the operator `operator`: Buy storage with its tiers. A new drive, whatever the dialog was opened for.
    pub(crate) fn buy_at(&mut self, operator: Row) {
        let renewed = self.renew.take().is_some();
        self.set_operator(Some(operator));
        if renewed {
            self.name_new_drive();
        }
        self.choose_buy();
    }

    /// Buy storage for the next months of the drive `renew` (Renew): on its tier once the list
    /// is in, any other tier a change of its tier.
    #[must_use]
    pub(crate) fn renewing(serial: u64, renew: crate::renewals::RenewFor) -> Self {
        let mut dialog = AddDialog::new(serial);
        dialog.buy_name = renew.name.clone();
        dialog.renew = Some(renew);
        dialog.choose_buy();
        dialog
    }

    /// The tier list is in: a Renew dialog chooses the drive's tier when it is on sale.
    pub(crate) fn tiers_loaded(&mut self, tiers: Tiers) {
        let own = self
            .renew
            .as_ref()
            .and_then(|r| tiers.tiers.iter().position(|t| t.id == r.tier));
        if let Some(own) = own {
            self.tier = own;
        } else if self.tier >= tiers.tiers.len() {
            self.tier = 0;
        }
        self.tiers = TiersState::Loaded(tiers);
    }

    /// What a Renew dialog's checkout buys for its drive: its next months on its tier, or the
    /// chosen tier for it (bigger: an upgrade, taken at once). `None` for a new drive.
    #[must_use]
    pub(crate) fn renew_order(&self) -> Option<crate::renewals::RenewOrder> {
        let renew = self.renew.as_ref()?;
        let chosen = self.chosen_tier()?;
        let change_tier = chosen.id != renew.tier;
        Some(crate::renewals::RenewOrder {
            drive_id: renew.drive_id.clone(),
            tier: renew.tier.clone(),
            change_tier,
            upgrade: change_tier && chosen.quota_bytes > renew.quota_bytes,
        })
    }

    /// The form of the drive `entry` again (its keyring entry is gone): its settings filled
    /// in, its secrets to type anew.
    #[must_use]
    pub(crate) fn editing(entry: &DriveEntry, serial: u64) -> Self {
        let mut dialog = AddDialog::new(serial);
        let (spec, values) = catalog::form_values(entry);
        if let Some(spec) = spec {
            let mut filled = spec.defaults();
            filled.extend(values);
            dialog.service = Some(spec.id);
            dialog.values = filled;
            dialog.page = AddPage::Form;
        }
        dialog.name = entry.name.clone();
        dialog.editing = Some(entry.id.clone());
        dialog
    }

    /// The chosen source.
    #[must_use]
    pub(crate) fn spec(&self) -> Option<&'static ServiceSpec> {
        self.service.and_then(catalog::service)
    }

    /// Buy storage: its first question, where the buyer lives, while no country is declared;
    /// else the tiers of the declared country.
    pub(crate) fn choose_buy(&mut self) {
        self.page = if self.country.is_empty() {
            AddPage::Country
        } else {
            AddPage::Buy
        };
        self.notice.clear();
    }

    /// Connect data source.
    pub(crate) fn choose_connect(&mut self) {
        self.page = AddPage::Sources;
    }

    /// Buy storage's "Redeem voucher".
    pub(crate) fn choose_voucher(&mut self) {
        self.page = AddPage::Voucher;
        self.notice.clear();
    }

    /// "Pick up a paid drive with a claim code".
    pub(crate) fn choose_claim_code(&mut self) {
        self.page = AddPage::ClaimCode;
        self.notice.clear();
    }

    /// The form of the source `id` at its defaults; `false` (and nothing changes) when this
    /// build cannot open it.
    pub(crate) fn open_service(&mut self, id: &str) -> bool {
        let Some(spec) = catalog::service(id).filter(|s| s.available()) else {
            return false;
        };
        self.service = Some(spec.id);
        self.values = spec.defaults();
        self.name = crate::source_words::name(spec);
        self.testing = false;
        self.tested = None;
        self.error.clear();
        self.page = AddPage::Form;
        self.sign_in = SignInStep::Idle;
        self.pending_sign_in = None;
        self.token_url = None;
        true
    }

    /// One page back: a form to the sources, the sources and Buy storage to the choices, the
    /// country picker to the tiers of the declared country (to the choices before one is). Buy
    /// storage of an operator goes back to the operators.
    pub(crate) fn back(&mut self) {
        self.page = match self.page {
            AddPage::Form if self.editing.is_none() => AddPage::Sources,
            AddPage::Form => AddPage::Form,
            AddPage::Country if !self.country.is_empty() => AddPage::Buy,
            AddPage::Buy | AddPage::Country if self.operator.is_some() && self.renew.is_none() => AddPage::Operators,
            AddPage::Sources
            | AddPage::Operators
            | AddPage::Buy
            | AddPage::Choose
            | AddPage::ClaimCode
            | AddPage::Country => AddPage::Choose,
            #[cfg(feature = "encryption")]
            AddPage::Storage => AddPage::Choose,
            AddPage::Voucher => AddPage::Buy,
        };
        self.error.clear();
    }

    /// A changed form is not the one tested, and its error is fixed or another.
    fn changed(&mut self) {
        self.tested = None;
        self.error.clear();
    }

    /// Field `key` now says `text`.
    pub(crate) fn set_value(&mut self, key: &str, text: &str) {
        self.values.insert(key.to_string(), text.to_string());
        self.changed();
    }

    /// The drive's name.
    pub(crate) fn set_name(&mut self, text: &str) {
        self.name = text.to_string();
        self.changed();
    }

    /// Flips the switch `key` (a field of kind Bool).
    pub(crate) fn toggle(&mut self, key: &str) {
        let on = !self.bool_value(key);
        self.set_value(key, if on { "true" } else { "false" });
    }

    /// The choice `key` takes its word number `index` (no such word: unchanged).
    pub(crate) fn choose(&mut self, key: &str, index: usize) {
        let word = self.spec().and_then(|s| s.field(key)).and_then(|f| match f.kind {
            FieldKind::Choice(words) => words.get(index).copied(),
            _ => None,
        });
        if let Some(word) = word {
            self.set_value(key, word);
        }
    }

    /// What field `key` says (`""` for nothing).
    #[must_use]
    pub(crate) fn value(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }

    /// Whether the switch `key` is on.
    #[must_use]
    pub(crate) fn bool_value(&self, key: &str) -> bool {
        self.value(key) == "true"
    }

    /// The form as it is: what to fix first, as a sentence.
    pub(crate) fn check(&self) -> Result<(), String> {
        let spec = self
            .spec()
            .ok_or_else(|| t("azdrive-add-choose-source-first"))?;
        catalog::problem(spec, &self.name, &self.values)
            .map_or(Ok(()), |problem| Err(crate::source_words::problem(problem)))
    }

    /// The drive the form describes, with the id `id`.
    pub(crate) fn build(&self, id: &str) -> Result<NewDrive, String> {
        let spec = self
            .spec()
            .ok_or_else(|| t("azdrive-add-choose-source-first"))?;
        let mut new = catalog::build_entry(spec, id, &self.name, &self.values)?;
        if let (Some(token_url), DriveLocation::Opendal { options, .. }) =
            (&self.token_url, &mut new.entry.location)
        {
            options.insert(oauth::TOKEN_URL.to_string(), token_url.clone());
        }
        Ok(new)
    }

    // ---- A consumer cloud's sign-in ----

    /// The provider the chosen source signs in at (Google Drive, Dropbox, OneDrive); `None` for
    /// every other source.
    #[must_use]
    pub(crate) fn sign_in_provider(&self) -> Option<&'static OAuthProvider> {
        match self.spec()?.backend {
            Backend::Opendal(scheme) => oauth::provider(scheme),
            _ => None,
        }
    }

    /// Whether a sign-in runs (the button waits).
    #[must_use]
    pub(crate) fn signing_in(&self) -> bool {
        matches!(self.sign_in, SignInStep::Waiting | SignInStep::Exchanging)
    }

    /// The browser is open for `pending`.
    pub(crate) fn sign_in_waiting(&mut self, pending: PendingSignIn) {
        self.pending_sign_in = Some(pending);
        self.sign_in = SignInStep::Waiting;
        self.error.clear();
    }

    /// The redirect brought a code: it is being exchanged.
    pub(crate) fn sign_in_exchanging(&mut self) {
        self.sign_in = SignInStep::Exchanging;
    }

    /// The sign-in ended without tokens: why.
    pub(crate) fn sign_in_failed(&mut self, why: &str) {
        self.pending_sign_in = None;
        self.sign_in = SignInStep::Failed(why.to_string());
    }

    /// The token endpoint answered with `tokens`: the refresh token and the client into the
    /// form, the token endpoint kept when it is not the provider's.
    pub(crate) fn signed_in(&mut self, tokens: &Tokens) -> Result<(), String> {
        let pending = self
            .pending_sign_in
            .take()
            .ok_or_else(|| t("azdrive-add-no-sign-in-waits"))?;
        let settings = match crate::sign_in::form_settings(&pending.plan, tokens) {
            Ok(settings) => settings,
            Err(why) => {
                self.sign_in = SignInStep::Failed(why.clone());
                return Err(why);
            }
        };
        for (key, value) in settings {
            self.values.insert(key.to_string(), value);
        }
        self.token_url = pending.plan.token_url_option().map(String::from);
        self.sign_in = SignInStep::SignedIn;
        self.changed();
        Ok(())
    }

    /// The page for scripts: `choose`, `buy`, `sources`, `form <source>`, `voucher`,
    /// `claim-code`.
    #[must_use]
    pub(crate) fn page_line(&self) -> String {
        match self.page {
            AddPage::Choose => String::from("choose"),
            AddPage::Buy => String::from("buy"),
            AddPage::Sources => String::from("sources"),
            AddPage::Form => format!("form {}", self.service.unwrap_or("-")),
            AddPage::Voucher => String::from("voucher"),
            AddPage::ClaimCode => String::from("claim-code"),
            AddPage::Country => String::from("country"),
            AddPage::Operators => String::from("operators"),
            #[cfg(feature = "encryption")]
            AddPage::Storage => String::from("storage"),
        }
    }

    /// The chosen tier, once the list is in.
    #[must_use]
    pub(crate) fn chosen_tier(&self) -> Option<&Tier> {
        match &self.tiers {
            TiersState::Loaded(tiers) => tiers.tiers.get(self.tier),
            _ => None,
        }
    }

    /// The periods the chosen tier is sold for (a month or a year when no tier is chosen yet).
    #[must_use]
    pub(crate) fn periods(&self) -> Periods {
        match self.chosen_tier() {
            Some(tier) => Self::periods_of(tier),
            None => Periods::MonthOrYear,
        }
    }

    /// The periods `tier` is sold for, as this dialog offers them (a month and a year; a tier
    /// sold for neither is offered by the year, which the token server then names).
    #[must_use]
    pub(crate) fn periods_of(tier: &Tier) -> Periods {
        match (tier.sells_monthly(), tier.sells_yearly()) {
            (true, true) => Periods::MonthOrYear,
            (true, false) => Periods::MonthOnly,
            (false, _) => Periods::YearOnly,
        }
    }

    /// Whether `tier` is bought by the year: the switch for a tier sold both ways, else how it
    /// is sold.
    #[must_use]
    pub(crate) fn yearly_for(&self, tier: &Tier) -> bool {
        match Self::periods_of(tier) {
            Periods::MonthOrYear => self.yearly,
            Periods::YearOnly => true,
            Periods::MonthOnly => false,
        }
    }

    /// Whether the chosen tier is bought by the year ([`Self::yearly_for`]).
    #[must_use]
    pub(crate) fn pays_yearly(&self) -> bool {
        self.chosen_tier()
            .map_or(self.yearly, |tier| self.yearly_for(tier))
    }

    /// Months paid at once: 12 by the year, else 1 - only periods the tier is sold for.
    #[must_use]
    pub(crate) fn months(&self) -> u32 {
        if self.pays_yearly() {
            12
        } else {
            1
        }
    }

    /// The Buy button's words: `Buy 100 GB - EUR 0.99 for 1 month`, `Renew ...`, `Move to ...`
    /// (in the window's language). The price is the one the order will be held to
    /// ([`Self::price_shown`]); without one the button names the tier only.
    #[must_use]
    pub(crate) fn buy_label(&self) -> String {
        // What is paid at once, never a rate: a prepay is no subscription.
        let key = match self.renew_order() {
            Some(order) if order.change_tier => "azdrive-add-move-tier-price",
            Some(_) => "azdrive-add-renew-tier-price",
            None => "azdrive-add-buy-tier-price",
        };
        let Some(tier) = self.chosen_tier() else {
            return t("azdrive-add-buy");
        };
        match self
            .price_shown()
            .map(|price| crate::pay_words::prepay_text(&price, self.months()))
        {
            Some(price) => t_args(
                key,
                &[
                    ("quota", Arg::from(crate::pay_words::quota(tier))),
                    ("price", Arg::from(price)),
                ],
            ),
            None => t_args(
                match self.renew_order() {
                    Some(order) if order.change_tier => "azdrive-add-move-tier",
                    Some(_) => "azdrive-add-renew-tier",
                    None => "azdrive-add-buy-tier",
                },
                &[("quota", Arg::from(crate::pay_words::quota(tier)))],
            ),
        }
    }

    /// The payment page is open and the dialog waits for the drive.
    #[must_use]
    pub(crate) fn paying(&self) -> bool {
        matches!(self.step, BuyStep::Paying { .. })
    }

    /// Something runs that the dialog waits for (a test, a sign-up, a checkout, a payment).
    #[must_use]
    pub(crate) fn busy(&self) -> bool {
        self.testing || !matches!(self.step, BuyStep::Idle) || self.pay.busy()
    }

    // ---- The payment (azlin-pay) ----

    /// The offer, once it is in.
    #[must_use]
    pub(crate) fn offer(&self) -> Option<&Offer> {
        match &self.offer {
            OfferState::Loaded(offer) => Some(offer),
            _ => None,
        }
    }

    /// The token server's offer is in (again, for another tier or period): the chosen pill
    /// stays while the offer has it ([`Self::chosen_pill`] falls back to the default), its
    /// provider switch does not.
    pub(crate) fn offer_loaded(&mut self, offer: Offer) {
        self.offer = OfferState::Loaded(offer);
        self.pill_provider = None;
    }

    /// Who pays what: this payer's country, the tier's currency, the months paid at once, what
    /// AzDrive can show.
    #[must_use]
    pub(crate) fn pill_context(&self) -> PillContext<'_> {
        PillContext {
            country: &self.country,
            // No tier chosen: no offer to show either, and no currency to guess.
            currency: self.chosen_tier().map_or("", |t| t.currency.as_str()),
            months: self.months(),
            recurring: false,
            surfaces: PAY_SURFACES,
        }
    }

    /// The pills to show (none without an offer).
    #[must_use]
    pub(crate) fn pills(&self) -> Vec<Pill> {
        self.offer()
            .map(|offer| pills::pills(offer, &self.pill_context()))
            .unwrap_or_default()
    }

    /// Buy storage pays through the offer's pills (else on the v1 payment page).
    #[must_use]
    pub(crate) fn pays_with_pills(&self) -> bool {
        !self.pills().is_empty()
    }

    /// The options call failed (or a production token server has no such route): the reason.
    /// Nothing is bought through a weaker page then; the buyer asks again.
    #[must_use]
    pub(crate) fn options_failed(&self) -> Option<&str> {
        match &self.offer {
            OfferState::Failed(why) => Some(why),
            OfferState::NotLoaded
            | OfferState::Loading
            | OfferState::Legacy
            | OfferState::Loaded(_)
            | OfferState::Refused(_) => None,
        }
    }

    /// Whether the order form has a field for a VAT number: where businesses have one of the EU.
    #[must_use]
    pub(crate) fn asks_vat_id(&self) -> bool {
        VatId::exists_in(&self.country)
    }

    /// The VAT number the order names: none for a person.
    ///
    /// # Errors
    ///
    /// What was typed is no VAT number.
    pub(crate) fn business(&self) -> Result<Option<VatId>, NotAVatId> {
        if !self.asks_vat_id() || self.vat_id.trim().is_empty() {
            return Ok(None);
        }
        VatId::parse(&self.vat_id).map(Some)
    }

    /// Why the order button waits (a key of the resources), `None` when the order may start: the
    /// tier list and the payment options are in. Every state is named, none is "ready" by
    /// default (X-AR5b-10).
    #[must_use]
    pub(crate) fn order_waits_for(&self) -> Option<&'static str> {
        if self.business().is_err() {
            return Some("azdrive-add-vat-id-wrong");
        }
        // A renewal of a drive whose price lock could not be looked for: the lock may be in the
        // vault that was not read, and today's price is not what it charges.
        if self.renew_order().is_some_and(|order| !order.change_tier)
            && self
                .renew
                .as_ref()
                .is_some_and(|renew| renew.lock_unread.is_some())
        {
            return Some("azdrive-renew-lock-unread");
        }
        match &self.tiers {
            TiersState::Loaded(_) => {}
            TiersState::NotLoaded
            | TiersState::Loading
            | TiersState::Failed(_)
            | TiersState::Refused(_) => return Some("azdrive-add-tiers-not-loaded"),
        }
        match &self.offer {
            OfferState::Legacy | OfferState::Loaded(_) => None,
            OfferState::NotLoaded | OfferState::Loading => Some("azdrive-add-tiers-not-loaded"),
            OfferState::Failed(_) => Some("azdrive-add-options-failed-short"),
            // Its own sentence is the reason ([`Self::refused`]).
            OfferState::Refused(_) => None,
        }
    }

    /// What the order costs, as the dialog says it (the Buy button, the popover's first line) and
    /// as the token server is held to ([`Self::quote_for`]): the METHOD's own charge when the
    /// pills are shown - a payer in Poland whose direct debit takes euros only reads euros, not
    /// the ladder's zloty -, the offer's one price only when the method names none and it is in
    /// the tier's currency, else the tier's price (also on the v1 page). A renewal under a price
    /// lock reads the lock's price when this computer paid for the lock, else nothing: today's
    /// list price is not what a lock charges (X-AR5b-20), so it is not said.
    #[must_use]
    pub(crate) fn price_for(&self, choice: Option<&azul_pay::Choice>) -> Option<Cents> {
        let tier = self.chosen_tier()?;
        if let Some(lock) = self.price_lock() {
            return lock.price_for(self.months());
        }
        if self.pays_with_pills() {
            if let Some(charge) = choice.and_then(|c| c.method.charge.clone()) {
                return Some(charge);
            }
            // The method names none: the offer's price, when it is in the tier's currency.
            if let Some(price) = self
                .offer()
                .and_then(|offer| offer.price.as_ref())
                .filter(|price| price.amount.currency == tier.currency)
            {
                return Some(price.amount.clone());
            }
        }
        // Nothing better is said: the tier list's own price (the order is held to it all the same).
        tier.price(self.pays_yearly()).cloned()
    }

    /// [`Self::price_for`] the chosen pill.
    #[must_use]
    pub(crate) fn price_shown(&self) -> Option<Cents> {
        self.price_for(self.choice().as_ref())
    }

    /// The price lock a Renew order of the drive's own tier is under; `None` for a new drive, a
    /// change of tier and a drive without a lock (it pays today's price).
    fn price_lock(&self) -> Option<&crate::renewals::LockSeen> {
        let renew = self.renew.as_ref()?;
        if self.renew_order()?.change_tier {
            return None;
        }
        renew.lock.as_ref()
    }

    /// The token server said what the drive's next months cost: the button shows it, and the next order names it.
    pub(crate) fn renewal_costs(&mut self, price: crate::jobs::RenewalPrice) {
        let Some(renew) = self.renew.as_mut() else {
            return;
        };
        renew.lock = match price {
            crate::jobs::RenewalPrice::Locked(paid) => Some(crate::renewals::LockSeen { paid: Some(paid) }),
            crate::jobs::RenewalPrice::Todays => None,
        };
    }

    /// What the buyer is shown for the order, to hold the token server to it: the price
    /// ([`Self::price_for`]) for the chosen tier and months. `None` when nothing is said (no
    /// price to compare). An order under a price lock is a ceiling, not the price. The number of the price list goes with it: the
    /// order names all of it, and the token server makes none at another price.
    #[must_use]
    pub(crate) fn quote_for(&self, choice: Option<&azul_pay::Choice>) -> Option<Quote> {
        let tier = self.chosen_tier()?;
        let TiersState::Loaded(tiers) = &self.tiers else {
            return None;
        };
        Some(Quote {
            list: tiers.list,
            price: self.price_for(choice)?,
            tier: tier.id.clone(),
            months: self.months(),
            at_most: self.price_lock().is_some(),
        })
    }

    /// The token server's refusal of this buyer, its own sentence: nothing can be bought.
    #[must_use]
    pub(crate) fn refused(&self) -> Option<&str> {
        match &self.offer {
            OfferState::Refused(sentence) => Some(sentence),
            _ => None,
        }
    }

    /// The pill chosen - the default one when none is, or the chosen one went away - with the
    /// provider switched to in it.
    #[must_use]
    pub(crate) fn chosen_pill(&self) -> Option<Pill> {
        let shown = self.pills();
        let pill = self
            .pill
            .and_then(|m| shown.iter().find(|p| p.method == m))
            .or_else(|| shown.get(pills::default_pill(&shown)))?;
        Some(match self.pill_provider {
            Some(index) => pill.with_provider(index),
            None => pill.clone(),
        })
    }

    /// A pill was clicked: its method is chosen, with its default provider.
    pub(crate) fn choose_pill(&mut self, method: Method) {
        self.pill = Some(method);
        self.pill_provider = None;
        self.notice.clear();
    }

    /// The pill's other provider was chosen (an index of the offer's providers).
    pub(crate) fn choose_provider(&mut self, index: usize) {
        self.pill = self.chosen_pill().map(|p| p.method);
        self.pill_provider = Some(index);
    }

    /// Cash by post beside the payment page or the pills: the token server's tier list says it
    /// takes cash (`GET /v1/tiers`' methods) and no pill offers it; `None` otherwise.
    #[must_use]
    pub(crate) fn cash_choice(&self) -> Option<Choice> {
        if self.pills().iter().any(|p| p.method == Method::Cash) {
            return None;
        }
        let TiersState::Loaded(tiers) = &self.tiers else {
            return None;
        };
        // The server takes cash, and the chosen tier is sold for it.
        let tier_takes = self
            .chosen_tier()
            .is_none_or(|tier| tier.takes(azcloud_kit::cash::CASH_METHOD));
        if !tiers.takes_cash() || !tier_takes {
            return None;
        }
        azul_pay::cash::choice(&self.pill_context())
    }

    /// What the order button starts: the chosen pill's provider and method.
    #[must_use]
    pub(crate) fn choice(&self) -> Option<Choice> {
        let offer = self.offer()?;
        Choice::of(offer, &self.chosen_pill()?, &self.pill_context())
    }

    /// The buyer's country is `code` now: whether it changed (a listed country only). The tiers
    /// (priced in its currency) and the options are asked for again; a chosen pill and the
    /// payer's details typed for it are dropped.
    pub(crate) fn set_country(&mut self, code: &str) -> bool {
        let code = code.trim().to_ascii_uppercase();
        if code == self.country || !crate::countries::offered(&code) {
            return false;
        }
        self.country = code;
        self.tiers = TiersState::NotLoaded;
        self.offer = OfferState::NotLoaded;
        self.pill = None;
        self.pill_provider = None;
        self.payer = Payer::default();
        true
    }

    /// "Change" beside the country: the picker again, the declared country picked.
    pub(crate) fn change_country(&mut self) {
        self.country_pick = crate::countries::listed(&self.country).or(self.country_pick);
        self.country_query.clear();
        self.page = AddPage::Country;
        self.notice.clear();
    }

    /// The picker's search says `text` now (the pick stays).
    pub(crate) fn search_country(&mut self, text: &str) {
        self.country_query = text.to_string();
    }

    /// A country of the picker's list was clicked: whether it is one the picker lists.
    pub(crate) fn pick_country(&mut self, code: &str) -> bool {
        let Some(listed) = crate::countries::listed(code) else {
            return false;
        };
        self.country_pick = Some(listed);
        self.notice.clear();
        true
    }

    /// The picker's Continue: the picked country becomes the declared one and the tiers show;
    /// `false` (and a sentence) while nothing is picked.
    pub(crate) fn confirm_country(&mut self) -> bool {
        let Some(code) = self.country_pick else {
            self.notice = t("azdrive-add-country-pick-first");
            return false;
        };
        self.set_country(code);
        self.page = AddPage::Buy;
        self.notice.clear();
        true
    }

    /// The countries the picker lists for its search, best first.
    #[must_use]
    pub(crate) fn country_matches(&self) -> Vec<&'static str> {
        crate::countries::search(&self.country_query)
    }

    /// What the options are asked for: the tier, the months paid at once, the country
    /// (`1TB/12/PL`). An answer is taken only while it is still this.
    #[must_use]
    pub(crate) fn options_key(&self) -> String {
        let tier = self.chosen_tier().map_or("", |t| t.id.as_str());
        format!("{tier}/{}/{}", self.months(), self.country)
    }

    /// Whether an options answer asked for `key` is for the order as it is now.
    #[must_use]
    pub(crate) fn options_current(&self, key: &str) -> bool {
        self.options_key() == key
    }

    /// Whether a tier list asked for `country` is for the declared country now.
    #[must_use]
    pub(crate) fn tiers_current(&self, country: &str) -> bool {
        self.country == country
    }

    /// The details the chosen method's provider wants from the app (none where its own page
    /// asks, or the method needs nothing): the fields under the pills.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn asked_fields(&self) -> Vec<PayerField> {
        self.choice()
            .map(|c| c.method.identity.app_fields().to_vec())
            .unwrap_or_default()
    }

    /// The payer's detail `field` says `text` now.
    pub(crate) fn set_payer(&mut self, field: PayerField, text: &str) {
        self.payer.set(field, text);
        self.notice.clear();
    }

    /// The payer's details, for the order button's checkout: the dialog keeps none of them.
    pub(crate) fn take_payer(&mut self) -> Payer {
        std::mem::take(&mut self.payer)
    }

    /// For scripts: each pill's method and chosen provider, `sepa_debit:gocardless card:stripe`.
    #[must_use]
    pub(crate) fn pills_line(&self) -> String {
        let Some(offer) = self.offer() else {
            return String::new();
        };
        self.pills()
            .iter()
            .map(|p| format!("{}:{}", p.method.as_str(), p.provider(offer).spec.id))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// How the fields page should look.
    #[must_use]
    pub(crate) fn look(&self) -> Look {
        Look {
            locale: String::from("en"),
            look: self.look_name.clone(),
        }
    }
}

/// The sources the Sources page lists: every group that has a source this build can open, with
/// those sources in the catalog's order; and how many sources this build cannot open.
#[must_use]
pub(crate) fn source_groups() -> (Vec<(ServiceGroup, Vec<&'static ServiceSpec>)>, usize) {
    let mut groups = Vec::new();
    let mut unavailable = 0;
    for group in ServiceGroup::ALL {
        let (open, closed): (Vec<&'static ServiceSpec>, Vec<&'static ServiceSpec>) =
            catalog::services_in(group).partition(|s| s.available());
        unavailable += closed.len();
        if !open.is_empty() {
            groups.push((group, open));
        }
    }
    (groups, unavailable)
}
