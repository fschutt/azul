//! The prepaid credits of AzCI and the Azlin storage on the wire: what the token server answers
//! about an account's balance and limits, and what a client sends to top up, to redeem and to
//! change a limit. Amounts are millionths of the account's currency (`*_micros`); the ledger
//! itself is `azlin-credits`.
//!
//! | route | signed by | does |
//! |---|---|---|
//! | `POST /v1/credits/devices` | a member of the list | gives the server the network's signed member list; the first one makes the account |
//! | `GET /v1/credits/status?account=NET` | a member | the balance, the limits, the latest charged runs |
//! | `POST /v1/credits/limit` | a member; the owner to raise | [`LimitChange`] |
//! | `POST /v1/credits/topup`, `GET /v1/credits/topup/{id}` | a member | [`TopupOrder`], [`TopupAnswer`] |
//! | `POST /v1/credits/redeem` | a member | [`RedeemRequest`] |
//! | `POST /v1/credits/hold` | a member | [`HoldRequest`], [`HoldAnswer`] |
//! | `POST /v1/credits/start` | a node of Azlin | [`StartRequest`]: before the job runs |
//! | `POST /v1/credits/settle` | the node that started it | [`SettleRequest`] |
//! | `POST /v1/credits/release` | the node that started it; any node while none did | [`ReleaseRequest`] |
//! | `POST /v1/credits/storage` | Azlin's storage service | [`StorageReport`], [`StorageAnswer`] |
//! | `POST /v1/credits/refund` | the owner | [`RefundRequest`], [`RefundAnswer`] |
//! | `POST /v1/credits/auto` | the owner; a member to switch it off | [`AutoRequest`] |
//! | `GET /v1/credits/export?account=NET&after=SEQ` | a member | [`ExportPage`] |
//!
//! Every request carries the signature of the machine's device key in the headers
//! [`DEVICE_HEADER`], [`TIME_HEADER`] and [`SIGNATURE_HEADER`] over [`signed_message`], and counts
//! for [`MAX_SKEW_S`] seconds. The same request again (the same `key`, else the same signed
//! message) changes nothing and gets the same answer.
//!
//! **What a node owes the account.** It checks the ticket, asks `start` and runs the job only when
//! that is answered: a ticket is good for one node. It stops the job at the end of the lease, and
//! before the CPU time and the bytes sent come to the cap by the ticket's two prices. It sends the
//! receipt within an hour of the lease's end; a later one is refused, and Azlin bears the run.

use serde::{Deserialize, Serialize};

/// The device id (hex) of the machine that signs the request.
pub const DEVICE_HEADER: &str = "azlin-device";
/// Unix seconds of the request; the server takes [`MAX_SKEW_S`] seconds of skew.
pub const TIME_HEADER: &str = "azlin-time";
/// The signature set (hex) of [`signed_message`] in [`SIGN_DOMAIN`].
pub const SIGNATURE_HEADER: &str = "azlin-signature";
/// The signature domain of a credits request.
pub const SIGN_DOMAIN: &str = "azlin-credits-request-v1";

/// How far the time of a request may be from the server's clock, either way.
pub const MAX_SKEW_S: u64 = 300;
/// The signature domain of a hold ticket ([`HoldAnswer::ticket`]).
pub const TICKET_DOMAIN: &str = "azlin-credits-hold-v1";
/// The signature domain of a network's member list, as azci signs it.
pub const DEVICES_DOMAIN: &str = "azci-mesh-member-list-v1";
/// The currencies an account may have, fixed by its first top-up.
pub static CURRENCIES: [&str; 2] = ["EUR", "USD"];
/// The sizes a top-up comes in, in whole units of the account's currency.
pub static PACKS: [u64; 5] = [5, 10, 20, 50, 100];

/// What a device signs: method, path with query, time and body, one per line, the body last.
#[must_use]
pub fn signed_message(method: &str, path: &str, unix_s: u64, body: &[u8]) -> Vec<u8> {
    let mut out = format!("{method}\n{path}\n{unix_s}\n").into_bytes();
    out.extend_from_slice(body);
    out
}

/// One monthly limit and what the month used of it (spent plus open holds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitWire {
    pub monthly_micros: u64,
    pub on: bool,
    pub used_micros: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectLimitWire {
    pub name: String,
    #[serde(flatten)]
    pub limit: LimitWire,
}

/// The cost of one charged run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCostWire {
    pub job: String,
    pub project: String,
    pub cost_micros: u64,
    /// `YYYY-MM-DD`, UTC.
    pub day: String,
}

/// `GET /v1/credits/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreditsStatus {
    /// ISO 4217, fixed for the account's life.
    pub currency: String,
    /// `YYYY-MM`, UTC.
    pub month: String,
    pub balance_micros: u64,
    pub held_micros: u64,
    #[serde(default)]
    pub owed_micros: u64,
    pub available_micros: u64,
    pub account: LimitWire,
    #[serde(default)]
    pub projects: Vec<ProjectLimitWire>,
    pub storage_writable: bool,
    /// The latest charged runs, newest first, at most 20.
    #[serde(default)]
    pub last_runs: Vec<RunCostWire>,
    /// The limits of the members of the network, by device id. A member sees its own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<ProjectLimitWire>,
    /// What the account's owner has to know now: storage that is about to be archived, an
    /// automatic top-up that failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<NoticeWire>,
    /// The automatic top-up, once somebody set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<AutoWire>,
}

/// One notice of an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticeWire {
    /// `storage_read_only`, `storage_reminder`, `storage_archived`, `auto_off`.
    pub kind: String,
    /// The one line for a person.
    pub message: String,
    /// For storage: the days left before the metered namespaces go to offline storage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days_left: Option<u32>,
}

/// The automatic top-up of an account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoWire {
    pub on: bool,
    /// Tops up once less than this is available.
    pub below_micros: u64,
    /// One pack.
    pub amount_micros: u64,
    /// The most it charges in a calendar month (UTC), and what it charged in this one.
    pub month_max_micros: u64,
    pub month_micros: u64,
}

/// `POST /v1/credits/devices`: the member list of the network as its owner signed it. The first
/// list makes the account and fixes its owner; a later one counts with a higher epoch only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicesRequest {
    pub account: String,
    /// The JSON body of the signed list, byte for byte (azci keeps it as hex).
    pub list: String,
    /// The owner's signature set over it in [`DEVICES_DOMAIN`], hex.
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicesAnswer {
    pub account: String,
    pub epoch: u64,
    pub machines: usize,
}

/// `POST /v1/credits/limit`. `project` absent = the account's limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitRequest {
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub monthly_micros: u64,
    pub on: bool,
}

/// What the server reads at `POST /v1/credits/limit`: a [`LimitRequest`], or the limit of one
/// member of the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitChange {
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// A device id. Not together with `project`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    pub monthly_micros: u64,
    pub on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// `POST /v1/credits/topup`: one pack of [`PACKS`], paid by `method` (a method id
/// of the methods registry: `card`, `sepa`, `paypal`, `usdc`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopupRequest {
    pub account: String,
    pub amount_micros: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
}

/// What the server reads at `POST /v1/credits/topup`: a [`TopupRequest`] and what a client may
/// add to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopupOrder {
    pub account: String,
    pub amount_micros: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// One of [`CURRENCIES`]: the first top-up fixes the account's currency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// The payer's country (ISO 3166-1 alpha-2), for the VAT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    /// Names the order: the same key again gets the same top-up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The payer agrees that this way to pay is charged again by the automatic top-up.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_method: bool,
}

/// The answer to a top-up and to `GET /v1/credits/topup/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopupAnswer {
    pub id: String,
    /// The provider's hosted page, for the system browser.
    pub url: String,
    /// `open`, `paid`, `expired` or `failed`.
    pub state: String,
    /// When paid, and only for the machine that ordered it: the redeem code of the credit. It is no part
    /// of the id, which stands in addresses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// `POST /v1/credits/redeem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemRequest {
    pub account: String,
    pub code: String,
}

/// `POST /v1/credits/hold`: credit for one job, before it starts. A job has one hold: asked again
/// it is the same one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldRequest {
    pub account: String,
    pub project: String,
    /// The job's id, one for each run.
    pub job: String,
    /// The class of the node (`linux-x86-64`).
    pub class: String,
    /// What the job is expected to use.
    pub cpu_s: u64,
    #[serde(default)]
    pub egress_bytes: u64,
    /// Whether the estimate comes from earlier runs of the job.
    #[serde(default)]
    pub known: bool,
    /// How long the job may run on the clock, in seconds.
    pub lease_s: u64,
}

/// The hold and its ticket: a node of Azlin takes the job with the ticket only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldAnswer {
    pub hold: String,
    pub cap_micros: u64,
    /// The CPU seconds the cap buys when the job sends nothing out.
    pub cpu_s: u64,
    /// Unix seconds: the end of the lease. A receipt counts until an hour after it.
    pub expires_at: u64,
    /// What the ticket's signature covers. It names no account.
    pub ticket: String,
    /// The server's signature set over `ticket` in [`TICKET_DOMAIN`], hex.
    pub signature: String,
}

/// `POST /v1/credits/start`: the node takes the job. The first node that asks has it, and only it
/// settles; another one is answered 409 `hold_taken` and does not run the job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRequest {
    pub hold: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartAnswer {
    pub hold: String,
    /// Unix seconds: the job is stopped here at the latest.
    pub stop_at: u64,
}

/// `POST /v1/credits/settle`: the node's receipt. The server computes the cost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettleRequest {
    pub hold: String,
    pub cpu_s: u64,
    #[serde(default)]
    pub egress_bytes: u64,
}

/// What a hold came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettleAnswer {
    pub hold: String,
    pub currency: String,
    pub cost_micros: u64,
    pub released_micros: u64,
}

/// `POST /v1/credits/release`: the job did not run. While no node started it, any node may say so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRequest {
    pub hold: String,
}

/// `POST /v1/credits/storage`: what the storage service holds for a namespace now, by its own
/// count. The largest count of a day is the day's charge. A refused report means that nothing is
/// stored under the name: 409 `too_many_names` past a thousand names of an account, 409 `no_prices`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageReport {
    pub account: String,
    pub project: String,
    pub namespace: String,
    pub bytes: u64,
}

/// Whether the namespace takes writes: `writable`, `read_only` or `archived`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageAnswer {
    pub storage: String,
}

/// `POST /v1/credits/refund`: gives back what is left of one top-up, to the way it was paid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefundRequest {
    pub account: String,
    /// The top-up's id. A top-up is refunded once: the same signed request gets the same answer, and
    /// another one is told what went back (409 `refunded`). After a refund that was `returned`
    /// another one may be asked for.
    pub topup: String,
    /// At most what is available and what the top-up was worth.
    pub amount_micros: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefundAnswer {
    pub topup: String,
    /// What left the balance: `paid_micros` and `fee_micros` together.
    pub amount_micros: u64,
    /// What goes back to the payer.
    pub paid_micros: u64,
    /// What the provider keeps.
    pub fee_micros: u64,
    /// `sent`, `waiting` (the provider did not answer yet; the server goes on by itself) or
    /// `returned` (the provider refused; the amount is in the balance again).
    pub state: String,
}

/// `POST /v1/credits/auto`: the automatic top-up. Off unless switched on here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoRequest {
    pub account: String,
    pub on: bool,
    #[serde(default)]
    pub below_micros: u64,
    #[serde(default)]
    pub amount_micros: u64,
    #[serde(default)]
    pub month_max_micros: u64,
}

/// One row of an account's journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalWire {
    pub seq: u64,
    /// `YYYY-MM-DD`, UTC.
    pub day: String,
    /// `deposit`, `hold`, `settle`, `release`, `storage_day`, `limit`, `refund`, `returned`,
    /// `reversal`, `collected`, `auto_set`, `auto_start`, `auto_end`.
    pub kind: String,
    /// What the row is about: a job, a namespace, a project, a top-up.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subject: String,
    pub amount_micros: u64,
    /// After the row.
    pub balance_micros: u64,
    pub held_micros: u64,
    pub owed_micros: u64,
}

/// `GET /v1/credits/export`: the journal, oldest first, a page at a time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportPage {
    pub account: String,
    pub currency: String,
    pub rows: Vec<JournalWire>,
    /// The `after` of the next page; absent on the last one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<u64>,
}

/// A refusal of the credits routes: a code and the one line for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreditsRefusal {
    pub code: String,
    pub message: String,
}

#[cfg(test)]
#[path = "credits_test.rs"]
mod tests;
